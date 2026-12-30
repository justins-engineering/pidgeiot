//! A pigeon's access list, `GET` and `POST /pigeons/:pigeon_id/acl`.
//!
//! What a role lets its holder do is in `pigeon_access.rs`.

use rstest::rstest;
use serde_json::{Value, json};
use support::flocks::{Team, shared_team};
use support::internal::new_identity;
use support::pigeons::{Kept, stored_pigeon};
use support::{Timed, timed};

#[rstest]
fn a_grant_is_listed_and_a_second_one_replaces_it(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));
  let first = team.owner.access_list(&pigeon);
  assert_eq!(first.len(), 2, "its maker and the organization");
  let (friend, other) = (new_identity(), new_identity());

  let grants = [
    (&friend, "member"),
    (&other, " night \"shift\" №7 🐦 "),
    (&friend, "owner"),
  ];
  for (account, role) in grants {
    let reply = team.owner.grant(&pigeon, account, role);
    assert_eq!(reply.status, 200);
    assert_eq!(reply.json(), json!({ "entity_id": account, "role": role }));
  }

  let mut expected = first;
  expected.push(json!({ "entity_id": friend, "role": "owner" }));
  expected.push(json!({ "entity_id": other, "role": " night \"shift\" №7 🐦 " }));
  expected.sort_by_key(Value::to_string);
  assert_eq!(team.owner.access_list(&pigeon), expected);
  let stored = stored_pigeon(&pigeon.id).expect("the pigeon is stored");
  for row in &expected {
    let account = row["entity_id"].as_str().expect("an id is text");
    assert_eq!(stored["access"][account], row["role"], "the copy");
  }
}

#[rstest]
fn an_owner_made_a_member_no_longer_runs_the_pigeon(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let friend = &team.stranger;
  let account = friend.account_id();
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));
  let access = || friend.send("GET", &pigeon.route("/acl"), None).status;
  team
    .owner
    .grant(&pigeon, &account, "owner")
    .expect_status(200);
  assert_eq!(access(), 200);

  let demoted = team.owner.grant(&pigeon, &account, "member");

  assert_eq!(demoted.status, 200);
  assert_eq!(access(), 403);
  let read = friend.send("GET", &pigeon.route(""), None);
  assert_eq!(read.status, 200, "they still have access");
}

#[rstest]
#[case::no_account(r#"{"role":"member"}"#)]
#[case::an_account_that_is_no_id(r#"{"entity_id":"porch","role":"member"}"#)]
#[case::a_number_as_account(r#"{"entity_id":7,"role":"member"}"#)]
#[case::no_role(r#"{"entity_id":"ACCOUNT"}"#)]
#[case::null_role(r#"{"entity_id":"ACCOUNT","role":null}"#)]
#[case::a_role_in_a_list(r#"{"entity_id":"ACCOUNT","role":["member"]}"#)]
#[case::cut_off(r#"{"entity_id":"ACCOUNT","role":"member""#)]
#[case::nothing("")]
fn a_malformed_grant_changes_nothing(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] body: &str,
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));
  let before = Kept::of(&team.owner, &pigeon);
  let body = body.replace("ACCOUNT", &new_identity());

  let reply = team
    .owner
    .send_text("POST", &pigeon.route("/acl"), Some(&body));

  assert_eq!(reply.status, 400);
  assert_eq!(before.changed(&Kept::of(&team.owner, &pigeon)), None);
}
