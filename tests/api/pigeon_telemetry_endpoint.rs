//! Where a pigeon's readings are forwarded to, `PUT /pigeons/:pigeon_id/telemetry-endpoint`.
//!
//! No pigeon here ever reports a reading, so nothing is sent to the addresses.

use rstest::rstest;
use serde_json::{Value, json};
use support::flocks::{Team, shared_team};
use support::http::Reply;
use support::pigeons::{Kept, NOWHERE};
use support::{Pigeon, Timed, timed};

/// The key that goes with the address, made up for these tests.
const KEY: &str = "made-up-endpoint-key";

#[rstest]
#[case::all_of_it(json!({ "url": NOWHERE, "db": "porch", "auth_token": KEY }))]
#[case::without_a_key(json!({ "url": NOWHERE, "db": "porch" }))]
#[case::an_address_alone(json!({ "url": NOWHERE }))]
fn an_endpoint_is_shown_with_its_key_only_when_it_is_set(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] endpoint: Value,
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));

  let reply = set(team, &pigeon, &endpoint);

  assert_eq!(reply.status, 200);
  let answer = reply.json();
  for field in ["url", "db", "auth_token"] {
    assert_eq!(answer[field], endpoint[field], "{field}");
  }
  let edit = json!({ "name": "Garden light" });
  let hold = json!({ "suspended": true });
  let ids = json!([pigeon.id]);
  let reads = [
    ("GET", pigeon.route(""), None),
    ("GET", pigeon.route("/detail"), None),
    ("PUT", pigeon.route(""), Some(&edit)),
    ("PUT", pigeon.route("/suspension"), Some(&hold)),
    ("POST", String::from("/pigeons/batch"), Some(&ids)),
  ];
  for (method, route, body) in reads {
    let reply = team.owner.send(method, &route, body).expect_status(200);
    assert!(!reply.text.contains(KEY), "{method} {route} shows the key");
    let answer = reply.json();
    let pigeon = match route.as_str() {
      "/pigeons/batch" => &answer[0],
      _ if route.ends_with("/detail") => &answer["pigeon"],
      _ => &answer,
    };
    let shown = &pigeon["telemetry_endpoint"];
    assert_eq!(shown["url"], NOWHERE, "{method} {route}");
    assert_eq!(shown["db"], endpoint["db"], "{method} {route}");
    assert_eq!(shown["auth_token"], Value::Null, "{method} {route}");
  }
}

/// A part left out is not kept from the endpoint before.
#[rstest]
fn an_endpoint_is_replaced_whole_and_cleared(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));
  let shown = || team.owner.read(&pigeon.route(""))["telemetry_endpoint"].clone();
  assert_eq!(shown(), Value::Null, "a new pigeon has none");
  let first = json!({ "url": NOWHERE, "db": "porch", "auth_token": KEY });
  set(team, &pigeon, &first).expect_status(200);

  let second = json!({ "url": "http://127.0.0.1:9/other" });
  let answer = set(team, &pigeon, &second).expect_status(200).json();
  assert_eq!(answer["url"], second["url"]);
  assert_eq!(answer["auth_token"], Value::Null);
  assert_eq!(shown()["url"], second["url"]);
  assert_eq!(shown()["db"], Value::Null);

  let cleared = set(team, &pigeon, &Value::Null).expect_status(200);
  assert_eq!(cleared.json(), Value::Null);
  assert_eq!(shown(), Value::Null);
}

#[rstest]
#[case::no_address(r#"{"telemetry_endpoint":{"db":"garden"}}"#)]
#[case::null_address(r#"{"telemetry_endpoint":{"url":null}}"#)]
#[case::an_address_that_is_a_number(r#"{"telemetry_endpoint":{"url":7}}"#)]
#[case::the_address_alone(r#"{"telemetry_endpoint":"http://127.0.0.1:9/other"}"#)]
#[case::a_database_that_is_a_number(
  r#"{"telemetry_endpoint":{"url":"http://127.0.0.1:9/other","db":7}}"#
)]
#[case::a_key_in_a_list(
  r#"{"telemetry_endpoint":{"url":"http://127.0.0.1:9/other","auth_token":["a"]}}"#
)]
#[case::cut_off(r#"{"telemetry_endpoint":{"url":"http://127.0.0.1:9/other"}"#)]
#[case::nothing("")]
fn a_malformed_endpoint_changes_nothing(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] body: &str,
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));
  let endpoint = json!({ "url": NOWHERE, "db": "porch" });
  set(team, &pigeon, &endpoint).expect_status(200);
  let before = Kept::of(&team.owner, &pigeon);

  let route = pigeon.route("/telemetry-endpoint");
  let reply = team.owner.send_text("PUT", &route, Some(body));

  assert_eq!(reply.status, 400);
  assert_eq!(before.changed(&Kept::of(&team.owner, &pigeon)), None);
}

fn set(team: &Team, pigeon: &Pigeon, endpoint: &Value) -> Reply {
  let body = json!({ "telemetry_endpoint": endpoint });
  team
    .owner
    .send("PUT", &pigeon.route("/telemetry-endpoint"), Some(&body))
}
