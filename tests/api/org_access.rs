//! Who may do what in an organization: its owner, its admins, its members, and nobody else.
//!
//! In a request, `OWNER`, `ADMIN`, `MEMBER` and `STRANGER` stand for the account ids of these
//! people, and `INVITE` for an invite that is still out.

use rstest::rstest;
use serde_json::{Value, json};
use support::db::db;
use support::flocks::{Caller, NO_FLOCK, Team, shared_team};
use support::orgs::{Org, stored_org};
use support::{Timed, timed};

#[rstest]
#[case::read("GET", "", None)]
#[case::change("PUT", "", Some(json!({ "name": "Taken Over Ltd", "timezone": "Asia/Tokyo" })))]
#[case::delete("DELETE", "", None)]
#[case::change_role("PUT", "/members/ADMIN", Some(json!({ "role": "member" })))]
#[case::remove("DELETE", "/members/MEMBER", None)]
#[case::remove_themselves("DELETE", "/members/STRANGER", None)]
#[case::invite("POST", "/invites", Some(json!({ "email": "a@example.com", "role": "member" })))]
#[case::read_invites("GET", "/invites", None)]
#[case::revoke("DELETE", "/invites/INVITE", None)]
fn nobody_outside_the_organization_uses_it(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[values(Caller::Stranger, Caller::SignedOut)] caller: Caller,
  #[case] method: &str,
  #[case] rest: &str,
  #[case] body: Option<Value>,
) {
  let refused = match caller {
    Caller::SignedOut => 401,
    _ => 403,
  };

  refuses(team, caller, method, rest, body, refused);
}

#[rstest]
#[case::list("GET", None)]
#[case::make("POST", Some(json!({ "name": "Nobody's Lights Ltd" })))]
fn someone_signed_out_has_no_organizations(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] method: &str,
  #[case] body: Option<Value>,
) {
  let reply = team.send(Caller::SignedOut, method, "/orgs", body.as_ref());

  assert_eq!(reply.status, 401);
  let made = db().query_one(
    "SELECT count(*) FROM organizations WHERE name = 'Nobody''s Lights Ltd'",
    &[],
  );
  let made = made.expect("the organizations can be counted");
  assert_eq!(made.get::<_, i64>(0), 0);
}

#[rstest]
#[case::change("PUT", "", Some(json!({ "name": "Taken Over Ltd" })))]
#[case::delete("DELETE", "", None)]
#[case::raise_themselves("PUT", "/members/MEMBER", Some(json!({ "role": "owner" })))]
#[case::lower_someone("PUT", "/members/ADMIN", Some(json!({ "role": "member" })))]
#[case::remove_an_admin("DELETE", "/members/ADMIN", None)]
#[case::remove_the_owner("DELETE", "/members/OWNER", None)]
#[case::invite("POST", "/invites", Some(json!({ "email": "a@example.com", "role": "member" })))]
#[case::read_invites("GET", "/invites", None)]
#[case::revoke("DELETE", "/invites/INVITE", None)]
fn a_plain_member_changes_nothing(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] method: &str,
  #[case] rest: &str,
  #[case] body: Option<Value>,
) {
  refuses(team, Caller::Member, method, rest, body, 403);
}

#[rstest]
#[case::delete("DELETE", "", None)]
#[case::raise_themselves("PUT", "/members/ADMIN", Some(json!({ "role": "owner" })))]
#[case::raise_a_member("PUT", "/members/MEMBER", Some(json!({ "role": "owner" })))]
#[case::lower_the_owner("PUT", "/members/OWNER", Some(json!({ "role": "member" })))]
#[case::remove_the_owner("DELETE", "/members/OWNER", None)]
#[case::invite_an_owner(
  "POST",
  "/invites",
  Some(json!({ "email": "a@example.com", "role": "owner" }))
)]
fn an_admin_does_not_do_what_only_an_owner_may(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] method: &str,
  #[case] rest: &str,
  #[case] body: Option<Value>,
) {
  refuses(team, Caller::Admin, method, rest, body, 403);
}

/// The document gives an admin these. What an owner does is in the tests of each route.
#[rstest]
fn an_admin_runs_the_organization(#[from(timed)] _timed: Timed, #[from(shared_team)] team: &Team) {
  let org = team.new_org();
  let admin = &team.admin;

  let change = json!({ "name": "Garden Lights Ltd", "timezone": "Asia/Tokyo" });
  let changed = org.send(Caller::Admin, "PUT", "", Some(&change));
  let invites = ["admin", "member"].map(|role| admin.invite(&org.id, "a@example.com", role));
  let listed = org.send(Caller::Admin, "GET", "/invites", None);
  let revoke = format!("/invites/{}", invites[0].id);
  let revoked = org.send(Caller::Admin, "DELETE", &revoke, None);

  assert_eq!(changed.status, 200);
  assert_eq!(listed.status, 200);
  assert_eq!(listed.json().as_array().map(Vec::len), Some(2));
  assert_eq!(revoked.status, 200);
  let detail = org.detail();
  assert_eq!(detail["organization"]["name"], "Garden Lights Ltd");
  assert_eq!(detail["organization"]["timezone"], "Asia/Tokyo");
  let left = detail["invites"]
    .as_array()
    .expect("the invites are a list");
  assert_eq!(left.len(), 1);
  assert_eq!(left[0]["id"], invites[1].id);
  assert_eq!(left[0]["created_by"], team.user_id(admin));
}

/// The stranger runs an organization, but not the one these belong to.
#[rstest]
fn a_manager_does_not_reach_into_another_organization_through_their_own(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org();
  let invite = org.invite("someone.new@example.com", "member");
  let member = team.user_id(&team.member);
  let theirs = &team.strangers_org;
  let before = (org.stored(), stored_org(theirs));
  let role = json!({ "role": "owner" });

  for (method, rest, body) in [
    ("PUT", format!("/members/{member}"), Some(&role)),
    ("DELETE", format!("/members/{member}"), None),
    ("DELETE", format!("/invites/{}", invite.id), None),
  ] {
    let route = format!("/orgs/{theirs}{rest}");
    let status = team.stranger.send(method, &route, body).status;
    // Revoking what is not there is no error, so only a crash would be wrong.
    assert!(status < 500, "{method} is answered {status}");
    assert_eq!(
      (org.stored(), stored_org(theirs)),
      before,
      "after a {method}"
    );
  }
}

#[rstest]
#[case("GET", "", None)]
#[case("PUT", "", Some(json!({ "name": "Garden Lights Ltd" })))]
#[case("DELETE", "", None)]
#[case("POST", "/invites", Some(json!({ "email": "a@example.com", "role": "member" })))]
#[case("GET", "/invites", None)]
fn an_organization_that_does_not_exist_is_refused(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] method: &str,
  #[case] rest: &str,
  #[case] body: Option<Value>,
) {
  let route = format!("/orgs/{NO_FLOCK}{rest}");

  let status = team.owner.send(method, &route, body.as_ref()).status;

  // The document does not say which of the two.
  assert!(matches!(status, 403 | 404), "it is answered {status}");
}

/// The request is refused with this status, and nothing of the organization has changed.
#[track_caller]
fn refuses(
  team: &Team,
  caller: Caller,
  method: &str,
  rest: &str,
  body: Option<Value>,
  refused: u16,
) {
  let org = team.new_org();
  let rest = filled_in(&org, rest);
  let before = org.stored();

  let reply = org.send(caller, method, &rest, body.as_ref());

  assert_eq!(reply.status, refused);
  assert_eq!(org.stored(), before);
  for private in [&team.owner.email, "someone.new@example.com", "Porch Lights"] {
    assert!(!reply.text.contains(private), "the refusal tells {private}");
  }
}

/// The route with ids in place of the names.
fn filled_in(org: &Org, rest: &str) -> String {
  let team = org.team;
  let mut rest = rest.to_owned();
  for (name, customer) in [
    ("OWNER", &team.owner),
    ("ADMIN", &team.admin),
    ("MEMBER", &team.member),
  ] {
    if rest.contains(name) {
      rest = rest.replace(name, &team.user_id(customer));
    }
  }
  if rest.contains("STRANGER") {
    rest = rest.replace("STRANGER", &team.stranger.account_id());
  }
  let invite = org.invite("someone.new@example.com", "member");
  rest.replace("INVITE", &invite.id)
}
