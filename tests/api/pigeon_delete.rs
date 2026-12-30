//! Deleting a pigeon, `DELETE /pigeons/:pigeon_id`, and what is answered about it afterwards.
//!
//! That its token no longer reads the shadow or the values, and that its key is no longer found, is
//! in `device_shadow_answers.rs`, `device_values.rs` and `internal_device_psk.rs`.

use rstest::rstest;
use serde_json::{Value, json};
use support::flocks::{Caller, Team, shared_team};
use support::http::send_bytes;
use support::pigeons::{Kept, NOWHERE, stored_pigeon};
use support::stack::api;
use support::{Pigeon, Timed, timed};

#[rstest]
fn a_deleted_pigeon_leaves_its_flock_and_its_neighbour_stays(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = team.owner.labelled_pigeon(&flock);
  let neighbour = team.owner.labelled_pigeon(&flock);
  let before = Kept::of(&team.owner, &neighbour);

  let reply = team.owner.send("DELETE", &pigeon.route(""), None);

  assert_eq!((reply.status, reply.text.as_str()), (200, ""));
  let listed = team.owner.listed(&flock).expect("the flock is listed");
  assert_eq!(listed["pigeon_ids"], json!([neighbour.id]));
  assert_eq!(stored_pigeon(&pigeon.id), None);
  assert_eq!(before.changed(&Kept::of(&team.owner, &neighbour)), None);
  let both = json!([pigeon.id, neighbour.id]);
  let many = team.owner.send("POST", "/pigeons/batch", Some(&both));
  let many = many.expect_status(200).json();
  let ids: Vec<_> = many
    .as_array()
    .expect("a list")
    .iter()
    .map(|one| &one["id"])
    .collect();
  assert_eq!(ids, [neighbour.id.as_str()]);
}

/// 403 and not 404: nobody is left with access, and it looks like any pigeon of someone else.
#[rstest]
#[case::read("GET", "", None)]
#[case::detail("GET", "/detail", None)]
#[case::edit("PUT", "", Some(json!({ "name": "Garden light" })))]
#[case::move_to("PUT", "/flock", Some(json!({ "flock_id": "FLOCK" })))]
#[case::suspend("PUT", "/suspension", Some(json!({ "suspended": true })))]
#[case::resume("PUT", "/suspension", Some(json!({ "suspended": false })))]
#[case::delete("DELETE", "", None)]
#[case::access("GET", "/acl", None)]
#[case::grant("POST", "/acl", Some(json!({ "entity_id": "FLOCK", "role": "owner" })))]
#[case::shadow("GET", "/shadow", None)]
#[case::configure("PUT", "/shadow", Some(json!({ "target_config": {} })))]
#[case::command("POST", "/shell", Some(json!({ "cmd": "help" })))]
#[case::endpoint(
  "PUT",
  "/telemetry-endpoint",
  Some(json!({ "telemetry_endpoint": { "url": NOWHERE } }))
)]
#[case::logs("GET", "/logs", None)]
#[case::read_dictionary("GET", "/log-dictionary", None)]
#[case::write_dictionary("PUT", "/log-dictionary", Some(json!({ "version": 3 })))]
#[case::delete_dictionary("DELETE", "/log-dictionary", None)]
fn a_deleted_pigeon_is_closed_to_its_owners(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] method: &str,
  #[case] rest: &str,
  #[case] body: Option<Value>,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = deleted_pigeon(team, &flock);
  let body = body.map(|body| body.to_string().replace("FLOCK", &flock));

  for caller in [Caller::Owner, Caller::Admin] {
    let customer = team.customer(caller).expect("the caller is signed in");
    let reply = customer.send_text(method, &pigeon.route(rest), body.as_deref());
    assert_eq!(reply.status, 403, "the {caller:?}");
    assert!(!reply.text.contains("Porch"), "the refusal shows its name");
  }

  assert_eq!(stored_pigeon(&pigeon.id), None);
}

/// 401 and not 500, so that the device takes it as final and does not try for ever.
#[rstest]
#[case::telemetry("POST", "/telemetry", br#"{"temp_c":"21.5"}"#)]
#[case::a_log("POST", "/logs", b"porch")]
#[case::its_image("GET", "/firmware", b"")]
fn a_deleted_pigeons_device_is_refused(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] method: &str,
  #[case] rest: &str,
  #[case] body: &[u8],
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));
  let address = api(&format!("/device/pigeons/{}{rest}", pigeon.id));
  let ask = || {
    let headers = [("Authorization", &*pigeon.bearer())];
    send_bytes(method, &address, &headers, body).status
  };
  // No image is assigned, which only a device with a good token is told.
  let known = match rest {
    "/telemetry" => 202,
    "/logs" => 200,
    _ => 404,
  };
  assert_eq!(ask(), known, "before the deletion");
  let gone = team.owner.send("DELETE", &pigeon.route(""), None);
  gone.expect_status(200);

  assert_eq!(ask(), 401);
}

fn deleted_pigeon(team: &Team, flock: &str) -> Pigeon {
  let pigeon = team.owner.labelled_pigeon(flock);
  let gone = team.owner.send("DELETE", &pigeon.route(""), None);
  gone.expect_status(200);
  pigeon
}
