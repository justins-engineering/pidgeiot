//! The organization itself by role: a viewer changes nothing in it and sees nobody else, an admin
//! gives every role but the owner's, and only its managers read its plan.
//!
//! The billing routes that reach the payment provider are not here.

use rstest::{fixture, rstest};
use serde_json::{Value, json};
use support::flocks::{Team, shared_team};
use support::orgs::Org;
use support::roles::{Roles, shared_roles};
use support::timing::wait_until;
use support::{Customer, Timed, timed};

const INVITED: &str = "someone.new@example.com";

/// The shared organization with a viewer, and an invitation to it that nobody accepts.
struct Invited {
  roles: &'static Roles,
  invite: String,
}

#[fixture]
#[once]
fn invited(#[from(shared_roles)] roles: &'static Roles) -> Invited {
  let invite = roles.org.invite(INVITED, "member").id;
  Invited { roles, invite }
}

/// In a route, `MEMBER` and `VIEWER` stand for the account ids of these two, and `INVITE` for the
/// invitation that is still out.
#[rstest]
#[case::rename("PUT", "", Some(json!({ "name": "Taken Over Ltd" })))]
#[case::delete("DELETE", "", None)]
#[case::invite("POST", "/invites", Some(json!({ "email": "a@example.com", "role": "viewer" })))]
#[case::revoke("DELETE", "/invites/INVITE", None)]
#[case::change_a_role("PUT", "/members/MEMBER", Some(json!({ "role": "viewer" })))]
#[case::raise_themselves("PUT", "/members/VIEWER", Some(json!({ "role": "member" })))]
#[case::remove_someone("DELETE", "/members/MEMBER", None)]
#[case::business_details(
  "PUT",
  "/business-details",
  Some(json!({ "business_name": "Taken Over Ltd", "tax_id_type": "none" }))
)]
fn a_viewer_changes_nothing_in_the_organization(
  #[from(timed)] _timed: Timed,
  invited: &Invited,
  #[case] method: &str,
  #[case] rest: &str,
  #[case] body: Option<Value>,
) {
  let Roles { org, viewer } = invited.roles;
  let mut rest = rest.replace("INVITE", &invited.invite);
  for (name, person) in [("MEMBER", &org.team.member), ("VIEWER", viewer)] {
    if rest.contains(name) {
      let id = listed(org, person)["user_id"].clone();
      rest = rest.replace(name, id.as_str().expect("a member has a user id"));
    }
  }
  let kept = || {
    let details = org.team.owner.read(&org.route("/business-details"));
    (org.stored(), details)
  };
  let before = kept();

  let reply = viewer.send(method, &org.route(&rest), body.as_ref());

  assert_eq!(reply.status, 403);
  assert_eq!(kept(), before);
}

/// The organization was granted its plan and pays for none.
#[rstest]
fn the_plan_is_for_owners_and_admins(
  #[from(timed)] _timed: Timed,
  #[from(shared_roles)] roles: &Roles,
) {
  let Roles { org, viewer } = roles;
  let team = org.team;
  let route = org.route("/billing");

  let everyone = [&team.owner, &team.admin, &team.member, viewer];
  let replies = everyone.map(|person| person.send("GET", &route, None));

  let statuses = replies.each_ref().map(|reply| reply.status);
  assert_eq!(statuses, [200, 200, 403, 403]);
  for reply in &replies[..2] {
    let billing = reply.json();
    assert_eq!(billing["effective_plan"], "scale");
    assert_eq!(billing["comp_plan"], "scale");
  }
}

/// One person goes through the roles so that each of the three follows each other one. They end as
/// a second owner, so that lowering either owner would still leave one.
#[rstest]
fn an_admin_changes_every_role_but_an_owners(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org();
  let person = team.user_id(&team.member);
  let give = |id: &str, role: &str| {
    let body = json!({ "role": role });
    let route = org.route(&format!("/members/{id}"));
    team.admin.send("PUT", &route, Some(&body)).status
  };

  // They start as a member.
  for role in ["admin", "member", "viewer", "admin", "viewer", "member"] {
    assert_eq!(give(&person, role), 200, "to {role}");
    assert_eq!(listed(&org, &team.member)["role"], role);

    let before = org.stored();
    assert_eq!(give(&person, "owner"), 403, "from {role} to owner");
    assert_eq!(org.stored(), before, "from {role} to owner");
  }

  org.give_role(&team.member, "owner");
  let before = org.stored();
  for owner in [&person, &team.user_id(&team.owner)] {
    for role in ["owner", "admin", "member", "viewer"] {
      assert_eq!(give(owner, role), 403, "an owner to {role}");
      assert_eq!(org.stored(), before, "an owner to {role}");
    }
  }
}

#[rstest]
fn a_viewer_sees_nobody_else(#[from(timed)] _timed: Timed, invited: &Invited) {
  let Roles { org, viewer } = invited.roles;
  let team = org.team;
  let others = [&team.owner, &team.admin, &team.member];
  let [owner, admin, member] = others.map(|person| person.email.as_str());

  let to_the_viewer = viewer.send("GET", &org.route(""), None).expect_status(200);
  let to_a_member = team.member.read(&org.route(""));

  let shown = to_the_viewer.json();
  assert_eq!(shown["members"], json!([listed(org, viewer)]));
  assert_eq!(shown["invites"], json!([]));
  let text = to_the_viewer.text.to_lowercase();
  let seen = [owner, admin, member, INVITED].map(|address| text.contains(address));
  assert_eq!(seen, [false; 4], "whose address is in the answer");
  let invites = viewer.send("GET", &org.route("/invites"), None);
  assert_eq!(invites.status, 403);

  let mut everyone = [owner, admin, member, &viewer.email];
  everyone.sort_unstable();
  let people = to_a_member["members"].as_array().into_iter().flatten();
  let mut people: Vec<_> = people.filter_map(|one| one["email"].as_str()).collect();
  people.sort_unstable();
  assert_eq!(people, everyone, "to a member");
}

/// The dashboard's name for the role is not the role's own.
#[rstest]
fn an_invitation_can_be_view_only(#[from(timed)] _timed: Timed, #[from(shared_team)] team: &Team) {
  let org = team.new_org_of_the_owner();
  let before = org.stored();
  for unknown in ["view-only", "guest"] {
    let refused = team.owner.ask_to_invite(&org.id, INVITED, unknown);
    assert_eq!(refused.status, 400, "as {unknown}");
    assert_eq!(org.stored(), before, "as {unknown}");
  }

  let guest = &team.member;
  let invite = org.invite(&guest.email, "viewer");

  let invites = org.detail()["invites"].clone();
  assert_eq!(invites.as_array().map(Vec::len), Some(1));
  assert_eq!(invites[0]["id"], invite.id);
  assert_eq!(invites[0]["email"], guest.email);
  assert_eq!(invites[0]["role"], "viewer");

  let joined = guest.accept(&invite.token);

  assert_eq!(joined.status, 201);
  assert_eq!(joined.json()["role"], "viewer");
  assert_eq!(listed(&org, guest)["role"], "viewer");
  assert_eq!(org.detail()["invites"], json!([]));
  wait_until("the organization opens to them", || {
    guest.send("GET", &org.route(""), None).status == 200
  });
  assert_eq!(guest.read(&org.route(""))["caller_role"], "viewer");
}

/// Someone's row in the member list, as the owner reads it.
fn listed(org: &Org, person: &Customer) -> Value {
  let detail = org.detail();
  let mut people = detail["members"].as_array().into_iter().flatten();
  let row = people.find(|one| one["email"] == person.email);
  row.expect("they are in the organization").clone()
}
