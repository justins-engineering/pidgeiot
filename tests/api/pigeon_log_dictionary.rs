//! The file a pigeon's logs are read with, `PUT`, `GET` and `DELETE
//! /pigeons/:pigeon_id/log-dictionary`.

use rstest::rstest;
use serde_json::{Value, json};
use support::flocks::{Team, shared_team};
use support::http::Reply;
use support::{Pigeon, Timed, timed};

/// 4 MiB, the largest file the document allows.
const LARGEST: usize = 4 * 1024 * 1024;

/// The odd spacing is part of the file.
#[rstest]
#[case::with_both(
  "{ \"version\": 3,\n\t\"build_id\":\"v4.4.1\", \"ünï\": [1.50, 1e2] }\n",
  json!("v4.4.1"),
  json!(3)
)]
#[case::with_neither("{\"string_mappings\":{\"16\":\"porch\"}}", Value::Null, Value::Null)]
#[case::no_object("[]", Value::Null, Value::Null)]
fn a_dictionary_is_kept_byte_for_byte(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] file: &str,
  #[case] build_id: Value,
  #[case] version: Value,
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));

  let reply = upload(team, &pigeon, file.as_bytes());

  assert_eq!(reply.status, 200);
  assert_eq!(
    reply.json(),
    json!({ "size": file.len(), "build_id": build_id, "version": version })
  );
  let kept = read(team, &pigeon);
  assert_eq!((kept.status, kept.text.as_str()), (200, file));
  assert_eq!(kept.header("content-type"), Some("application/json"));
}

#[rstest]
fn a_dictionary_is_replaced_and_deleted_for_its_pigeon_alone(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = team.new_pigeon(&flock);
  let neighbour = team.new_pigeon(&flock);
  assert_eq!(read(team, &pigeon).status, 404, "a new pigeon has none");
  upload(team, &neighbour, b"{\"build_id\":\"neighbour\"}").expect_status(200);
  upload(team, &pigeon, b"{\"build_id\":\"first\"}").expect_status(200);

  upload(team, &pigeon, b"{\"version\":2}").expect_status(200);
  assert_eq!(read(team, &pigeon).text, "{\"version\":2}");

  // Deleting what is gone is no fault.
  for _ in 0..2 {
    let deleted = team
      .owner
      .send("DELETE", &pigeon.route("/log-dictionary"), None);
    assert_eq!((deleted.status, deleted.text.as_str()), (200, ""));
    assert_eq!(read(team, &pigeon).status, 404);
  }
  assert_eq!(read(team, &neighbour).text, "{\"build_id\":\"neighbour\"}");
}

#[rstest]
#[case::nothing(b"")]
#[case::cut_off(b"{\"version\":3")]
#[case::no_json(b"version 3")]
#[case::two_files(b"{\"version\":3}{\"version\":3}")]
#[case::bytes_that_are_no_text(b"{\"build_id\":\"\xff\"}")]
fn a_file_that_is_no_json_is_refused(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] file: &[u8],
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));
  upload(team, &pigeon, b"{\"version\":2}").expect_status(200);

  let reply = upload(team, &pigeon, file);

  assert_eq!(reply.status, 400);
  assert_eq!(read(team, &pigeon).text, "{\"version\":2}");
}

#[rstest]
fn the_largest_dictionary_is_taken_and_one_byte_more_is_refused(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));
  let of_size = |size: usize| format!("[\"{}\"]", "a".repeat(size - 4));
  let largest = of_size(LARGEST);

  let taken = upload(team, &pigeon, largest.as_bytes());
  let refused = upload(team, &pigeon, of_size(LARGEST + 1).as_bytes());

  assert_eq!((taken.status, refused.status), (200, 413));
  assert_eq!(taken.json()["size"], LARGEST);
  assert!(
    read(team, &pigeon).text == largest,
    "another file is kept than the one that was taken"
  );
}

fn upload(team: &Team, pigeon: &Pigeon, file: &[u8]) -> Reply {
  team
    .owner
    .send_bytes("PUT", &pigeon.route("/log-dictionary"), file)
}

fn read(team: &Team, pigeon: &Pigeon) -> Reply {
  team
    .owner
    .send("GET", &pigeon.route("/log-dictionary"), None)
}
