//! An organization's pigeon of which one half is gone: the pigeon is deleted while the database
//! still lists it, or the database has lost its row.
//!
//! Only a failed write to the database leaves either behind, and no test can cause one, so the
//! tests write and delete the row with their own SQL.

use rstest::rstest;
use serde_json::{Value, json};
use support::alerts::{alert, alerts_around, too_hot};
use support::db::db;
use support::flocks::{NO_FLOCK, Team, shared_team};
use support::pigeons::{NOWHERE, stored_pigeon};
use support::{Pigeon, Timed, timed};

/// 403 and not 404, as for any deleted pigeon. `OTHER` stands for a second flock of the
/// organization, so that only the pigeon is in the way of a move.
#[rstest]
#[case::read("GET", "", None)]
#[case::detail("GET", "/detail", None)]
#[case::access("GET", "/acl", None)]
#[case::shadow("GET", "/shadow", None)]
#[case::telemetry("GET", "/telemetry", None)]
#[case::history("GET", "/telemetry/history", None)]
#[case::logs("GET", "/logs", None)]
#[case::read_dictionary("GET", "/log-dictionary", None)]
#[case::firmware("GET", "/firmware", None)]
#[case::alerts("GET", "/alerts", None)]
#[case::alert_states("GET", "/alerts/state", None)]
#[case::edit("PUT", "", Some(json!({ "name": "Garden light" })))]
#[case::configure("PUT", "/shadow", Some(json!({ "target_config": { "a": 1 } })))]
#[case::move_to("PUT", "/flock", Some(json!({ "flock_id": "OTHER" })))]
#[case::suspend("PUT", "/suspension", Some(json!({ "suspended": true })))]
#[case::resume("PUT", "/suspension", Some(json!({ "suspended": false })))]
#[case::endpoint(
  "PUT",
  "/telemetry-endpoint",
  Some(json!({ "telemetry_endpoint": { "url": NOWHERE } }))
)]
#[case::write_dictionary("PUT", "/log-dictionary", Some(json!({ "version": 3 })))]
#[case::grant("POST", "/acl", Some(json!({ "entity_id": NO_FLOCK, "role": "member" })))]
#[case::command("POST", "/shell", Some(json!({ "cmd": "help" })))]
#[case::refresh("POST", "/token/refresh", None)]
#[case::make_an_alert("POST", "/alerts", Some(alert(&too_hot())))]
#[case::delete("DELETE", "", None)]
#[case::delete_dictionary("DELETE", "/log-dictionary", None)]
fn a_deleted_pigeon_is_closed_while_its_row_is_still_there(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] method: &str,
  #[case] rest: &str,
  #[case] mut body: Option<Value>,
) {
  let flock = team.new_flock("Porch lights");
  if rest == "/flock" {
    body = Some(json!({ "flock_id": team.new_flock("Garden lights") }));
  }
  let pigeon = deleted_but_listed(team, &flock);
  let kept = || (stored_pigeon(&pigeon.id), alerts_around(&flock));
  let before = kept();

  let people = [&team.owner, &team.admin, &team.member];
  let statuses = people.map(|who| who.send(method, &pigeon.route(rest), body.as_ref()).status);
  let after = kept();
  delete_row(&pigeon);

  assert_eq!(statuses, [403; 3], "the owner, the admin and the member");
  assert_eq!(before, after, "the row and the number of alerts");
}

/// Missing, and not there with no readings, which would look like a pigeon that is only silent.
#[rstest]
fn a_deleted_pigeon_has_no_readings_in_a_list_while_its_row_is_still_there(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let live = team.new_pigeon(&flock);
  let deleted = deleted_but_listed(team, &flock);
  let ids = json!({ "ids": [deleted.id, live.id] });

  let reply = team
    .owner
    .send("POST", "/pigeons/batch/telemetry", Some(&ids));
  delete_row(&deleted);

  let list = reply.expect_status(200).json();
  let list = list.as_array().expect("the answer is a list");
  let found: Vec<_> = list.iter().map(|one| &one["pigeon_id"]).collect();
  assert_eq!(found, [live.id.as_str()]);
}

/// The owner registered it, and is let in by their role like the others: their own row in the
/// access list is not the only one.
#[rstest]
fn an_organizations_pigeon_without_its_row_opens_by_role(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));
  assert_eq!(delete_row(&pigeon), 1, "the row was there and is gone");

  let people = [&team.owner, &team.admin, &team.member];
  let read = people.map(|who| who.send("GET", &pigeon.route(""), None).status);
  assert_eq!(read, [200; 3], "the owner, the admin and the member");

  let refresh = pigeon.route("/token/refresh");
  let old_token = || pigeon.send("GET", "/shadow", None).status;
  let by_the_member = team.member.send("POST", &refresh, None).status;
  assert_eq!((by_the_member, old_token()), (403, 200));
  let by_the_admin = team.admin.send("POST", &refresh, None).status;
  assert_eq!((by_the_admin, old_token()), (200, 401));
}

/// A pigeon deleted by its owner, whose row the test writes again.
fn deleted_but_listed(team: &Team, flock: &str) -> Pigeon {
  let pigeon = team.new_pigeon(flock);
  let gone = team.owner.send("DELETE", &pigeon.route(""), None);
  gone.expect_status(200);
  let written = db().execute(
    "INSERT INTO pigeons (id, flock_id, connector, created_at, updated_at)
     VALUES ($1, $2::text::uuid, '{\"Https\":{\"endpoint\":\"\",\"token\":\"\"}}', now(), now())",
    &[&pigeon.id, &flock],
  );
  assert_eq!(written.expect("a row can be written"), 1);
  pigeon
}

/// The number of rows deleted. After a request it is 0 if a route wrongly took the row out itself,
/// which is left to the test's own assertion.
fn delete_row(pigeon: &Pigeon) -> u64 {
  let deleted = db().execute("DELETE FROM pigeons WHERE id = $1", &[&pigeon.id]);
  deleted.expect("a row can be deleted")
}
