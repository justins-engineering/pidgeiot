//! Changing a pigeon's own fields, `PUT /pigeons/:pigeon_id`.

use rstest::rstest;
use serde_json::{Value, json};
use support::Timed;
use support::firmware::BOARD;
use support::flocks::{Team, shared_team};
use support::pigeons::{Kept, stored_pigeon};
use support::timed;

const FIELDS: [&str; 4] = ["name", "serial", "tags", "board"];

#[rstest]
#[case::nothing(json!({}))]
#[case::the_name(json!({ "name": " Garden \"light\" №7 🐦 " }))]
#[case::the_serial(json!({ "serial": "B-18" }))]
#[case::the_tags(json!({ "tags": "garden" }))]
#[case::the_board(json!({ "board": "garden_light/esp32c6" }))]
#[case::all_of_them(
  json!({ "name": "Garden light", "serial": "B-18", "tags": "garden", "board": "garden_light" })
)]
fn an_edit_changes_what_it_names_and_keeps_the_rest(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] edit: Value,
) {
  let pigeon = team.owner.labelled_pigeon(&team.new_flock("Porch lights"));
  let mut expected = json!({
    "name": "Porch light", "serial": "A-17", "tags": "porch,north", "board": BOARD
  });
  for (field, value) in edit.as_object().expect("an edit is an object") {
    expected[field] = value.clone();
  }

  let reply = team.owner.send("PUT", &pigeon.route(""), Some(&edit));

  let answer = reply.expect_status(200).json();
  let read = team.owner.read(&pigeon.route(""));
  let stored = stored_pigeon(&pigeon.id).expect("the pigeon is stored");
  for (reader, seen) in [
    ("the answer", answer),
    ("a read", read),
    ("the copy", stored),
  ] {
    for field in FIELDS {
      assert_eq!(seen[field], expected[field], "the {field} in {reader}");
    }
  }
}

/// A customer who could write these would choose a device's secrets, or put a pigeon into a flock
/// nobody checked.
#[rstest]
fn an_edit_never_touches_the_connector_or_the_flock(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[values("Https", "Coap")] transport: &str,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = team.owner.labelled_pigeon(&flock);
  let endpoint = || {
    let read = team.owner.read(&pigeon.route(""));
    read["connector"]["Https"]["endpoint"].clone()
  };
  let before = endpoint();
  let edit = json!({
    "name": "Garden light", "flock_id": team.new_flock("Garden lights"),
    "connector": { transport: {
      "endpoint": "https://example.com/mine", "token": "made-up", "tls_psk_secret": "made-up"
    } },
  });

  let reply = team.owner.send("PUT", &pigeon.route(""), Some(&edit));

  assert_eq!(reply.status, 200);
  let read = team.owner.read(&pigeon.route(""));
  assert_eq!(read["name"], "Garden light");
  assert_eq!(read["flock_id"], flock.as_str());
  assert!(before.is_string() && endpoint() == before);
  assert_eq!(pigeon.send("GET", "/shadow", None).status, 200);
  let stored = stored_pigeon(&pigeon.id).expect("the pigeon is stored");
  assert_eq!(stored["flock_id"], flock.as_str());
}

#[rstest]
#[case::a_name_that_is_a_number(r#"{"name":7}"#)]
#[case::tags_in_a_list(r#"{"tags":["garden"]}"#)]
#[case::one_good_field_and_one_bad(r#"{"name":"Garden light","board":true}"#)]
#[case::cut_off(r#"{"name":"Garden light""#)]
#[case::no_json("Garden light")]
#[case::nothing("")]
fn a_malformed_edit_changes_nothing(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] body: &str,
) {
  let pigeon = team.owner.labelled_pigeon(&team.new_flock("Porch lights"));
  let before = Kept::of(&team.owner, &pigeon);

  let reply = team.owner.send_text("PUT", &pigeon.route(""), Some(body));

  assert_eq!(reply.status, 400);
  assert_eq!(before.changed(&Kept::of(&team.owner, &pigeon)), None);
}
