//! The people of an organization: `PUT` and `DELETE /orgs/:org_id/members/:user_id`.
//!
//! Who is refused which of it is in `org_access.rs`.
//!
//! A change of role may take a while to count: the document allows 75 seconds in production, where
//! the database's answers are cached.

use rstest::rstest;
use serde_json::json;
use support::flocks::{Caller, NO_FLOCK, Team, shared_team};
use support::http::Reply;
use support::orgs::Org;
use support::timing::wait_until;
use support::{Customer, Timed, timed};

#[rstest]
#[case::member_to_admin(Caller::Member, "admin")]
#[case::member_to_owner(Caller::Member, "owner")]
#[case::admin_to_member(Caller::Admin, "member")]
#[case::to_the_role_they_have(Caller::Member, "member")]
fn an_owner_gives_someone_another_role(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] whose: Caller,
  #[case] role: &str,
) {
  let org = team.new_org();
  let customer = team.customer(whose).expect("they are signed in");
  let user = team.user_id(customer);
  let mut expected = org.stored();
  expected["members"][&user]["role"] = json!(role);

  let reply = set_role(&org, &team.owner, customer, role);

  assert_eq!(reply.status, 200);
  let person = reply.json();
  assert_eq!(person["user_id"], user);
  assert_eq!(person["role"], role);
  assert_eq!(org.stored(), expected);
  let detail = org.detail();
  let people = detail["members"].as_array().expect("the people are a list");
  assert!(people.contains(&person), "{person} is not in {people:?}");
  let entry = customer
    .membership(&org.id)
    .expect("they are still in the organization");
  assert_eq!(entry["role"], role);
}

#[rstest]
fn a_new_role_is_what_counts_from_then_on(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org();
  let sees_invites = |caller| org.send(caller, "GET", "/invites", None).status;
  assert_eq!(sees_invites(Caller::Member), 403);
  assert_eq!(sees_invites(Caller::Admin), 200);

  set_role(&org, &team.owner, &team.member, "admin").expect_status(200);
  set_role(&org, &team.owner, &team.admin, "member").expect_status(200);

  wait_until("the new admin sees the invites", || {
    sees_invites(Caller::Member) == 200
  });
  wait_until("the former admin does not see them", || {
    sees_invites(Caller::Admin) == 403
  });
}

#[rstest]
#[case::nothing("")]
#[case::no_role("{}")]
#[case::null(r#"{"role":null}"#)]
#[case::a_number(r#"{"role":1}"#)]
#[case::unknown(r#"{"role":"boss"}"#)]
#[case::empty(r#"{"role":""}"#)]
#[case::cut_off(r#"{"role":"admin""#)]
fn a_role_that_does_not_exist_is_not_given(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] body: &str,
) {
  let org = team.new_org();
  let route = org.route(&member_route(&org, &team.member));
  let before = org.stored();

  let reply = team.owner.send_text("PUT", &route, Some(body));

  assert_eq!(reply.status, 400);
  assert_eq!(org.stored(), before);
}

/// Neither someone who has an account nor someone who has none gets in this way.
#[rstest]
fn someone_who_is_not_in_the_organization_has_no_role_to_change(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org();
  let before = org.stored();
  let role = json!({ "role": "member" });

  for user in [team.stranger.account_id(), NO_FLOCK.to_owned()] {
    for (method, body) in [("PUT", Some(&role)), ("DELETE", None)] {
      let route = format!("/members/{user}");
      let status = org.send(Caller::Owner, method, &route, body).status;
      assert!(
        (400..500).contains(&status),
        "{method} is answered {status}"
      );
      assert_eq!(org.stored(), before);
    }
  }
}

/// Whoever is removed or leaves loses the organization, its flock and the pigeon in it. The others
/// lose nothing.
#[rstest]
#[case::owner_removes_an_admin(Caller::Owner, Caller::Admin)]
#[case::owner_removes_a_member(Caller::Owner, Caller::Member)]
#[case::admin_removes_a_member(Caller::Admin, Caller::Member)]
#[case::admin_leaves(Caller::Admin, Caller::Admin)]
#[case::member_leaves(Caller::Member, Caller::Member)]
fn someone_removed_loses_what_the_organization_shared(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] caller: Caller,
  #[case] whose: Caller,
) {
  let org = team.new_org();
  let flock = team.owner.new_flock("Porch lights");
  team.owner.transfer(&flock, &org.id).expect_status(200);
  let pigeon = team.new_pigeon(&flock);
  let customer = team.customer(whose).expect("they are signed in");
  let reads = || customer.send("GET", &pigeon.route(""), None).status;
  assert!(customer.listed(&flock).is_some());
  assert_eq!(reads(), 200);
  let route = member_route(&org, customer);
  let user = team.user_id(customer);
  let mut expected = org.stored();
  let people = expected["members"].as_object_mut().expect("the people");
  people.remove(&user).expect("they were in the organization");

  let reply = org.send(caller, "DELETE", &route, None);

  assert_eq!(reply.status, 200);
  assert_eq!(org.stored(), expected);
  assert_eq!(customer.membership(&org.id), None);
  wait_until("the flock is gone from their list", || {
    customer.listed(&flock).is_none()
  });
  wait_until("the pigeon is refused to them", || reads() == 403);
  wait_until("the organization is refused to them", || {
    org.send(whose, "GET", "", None).status == 403
  });
  assert!(team.owner.listed(&flock).is_some());
}

/// Another admin, since the team has only one.
#[rstest]
fn an_admin_removes_another_admin(#[from(timed)] _timed: Timed, #[from(shared_team)] team: &Team) {
  let org = team.new_org();
  set_role(&org, &team.owner, &team.member, "admin").expect_status(200);
  let route = member_route(&org, &team.member);

  let reply = org.send(Caller::Admin, "DELETE", &route, None);

  assert_eq!(reply.status, 200);
  assert_eq!(team.member.membership(&org.id), None);
}

#[rstest]
#[case::to_admin("PUT", Some("admin"))]
#[case::to_member("PUT", Some("member"))]
#[case::leaving("DELETE", None)]
fn the_only_owner_stays_the_owner(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] method: &str,
  #[case] role: Option<&str>,
) {
  let org = team.new_org();
  let route = member_route(&org, &team.owner);
  let body = role.map(|role| json!({ "role": role }));
  let before = org.stored();

  let reply = org.send(Caller::Owner, method, &route, body.as_ref());

  assert_eq!(reply.status, 409);
  assert_eq!(org.stored(), before);
}

/// With a second owner the first can go, and then the second is the only one.
#[rstest]
#[case::lowered(Some("member"))]
#[case::removed(None)]
fn one_of_two_owners_can_go(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[values(Caller::Owner, Caller::Member)] who_asks: Caller,
  #[case] role: Option<&str>,
) {
  let org = team.new_org();
  set_role(&org, &team.owner, &team.member, "owner").expect_status(200);
  let routes = [&team.owner, &team.member].map(|one| member_route(&org, one));
  let body = role.map(|role| json!({ "role": role }));
  let method = if role.is_some() { "PUT" } else { "DELETE" };
  // The new owner has to be known as one before they ask.
  wait_until("the member's new role counts", || {
    org.send(Caller::Member, "GET", "/invites", None).status == 200
  });

  let first = org.send(who_asks, method, &routes[0], body.as_ref());
  let second = org.send(Caller::Member, method, &routes[1], body.as_ref());

  assert_eq!((first.status, second.status), (200, 409));
  let stored = org.stored();
  let people = stored["members"].as_object().expect("the people");
  let owners = people.values().filter(|one| one["role"] == "owner");
  let owners: Vec<_> = owners.map(|one| &one["email"]).collect();
  assert_eq!(owners, [&json!(team.member.email)]);
}

fn set_role(org: &Org, caller: &Customer, whose: &Customer, role: &str) -> Reply {
  let route = org.route(&member_route(org, whose));
  caller.send("PUT", &route, Some(&json!({ "role": role })))
}

fn member_route(org: &Org, customer: &Customer) -> String {
  format!("/members/{}", org.team.user_id(customer))
}
