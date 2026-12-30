//! Reading many pigeons at once: `POST /pigeons/batch` and `POST /pigeons/batch/telemetry`.
//!
//! What a bad id does to the answer is in `batch_bad_ids.rs`.

use rstest::{fixture, rstest};
use serde_json::{Value, json};
use support::flocks::{Caller, Team, shared_team};
use support::pigeons::NOWHERE;
use support::timing::wait_until;
use support::{Pigeon, Timed, timed};

const LISTS: [&str; 2] = ["/pigeons/batch", "/pigeons/batch/telemetry"];

#[rstest]
fn each_pigeon_asked_for_comes_as_its_own_route_shows_it(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  home: &Home,
) {
  let ids = json!([home.talks.id, home.silent.id]);

  let reply = team.owner.send("POST", LISTS[0], Some(&ids));

  let mut many = entries(&reply.expect_status(200).json());
  many.sort_by_key(|one| one["id"] != home.talks.id.as_str());
  let each = [&home.talks, &home.silent].map(|one| team.owner.read(&one.route("")));
  assert!(
    many == each,
    "a pigeon in the list differs from its own route"
  );
  assert_eq!(many[0]["name"], "Porch light");
}

/// A pigeon that has sent nothing yet is there with nothing to show, and is not missing.
#[rstest]
#[case::no_keys(None, json!([["hum", "40"], ["stop", "Elm Street"], ["temp_c", "21.5"]]))]
#[case::an_empty_list(
  Some(json!([])),
  json!([["hum", "40"], ["stop", "Elm Street"], ["temp_c", "21.5"]])
)]
#[case::one(Some(json!(["temp_c"])), json!([["temp_c", "21.5"]]))]
#[case::one_it_lacks(Some(json!(["hum", "wind"])), json!([["hum", "40"]]))]
#[case::only_one_it_lacks(Some(json!(["wind"])), json!([]))]
fn the_readings_of_many_pigeons_are_the_ones_asked_for(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  home: &Home,
  #[case] keys: Option<Value>,
  #[case] expected: Value,
) {
  let mut body = json!({ "ids": [home.talks.id, home.silent.id] });
  if let Some(keys) = keys {
    body["keys"] = keys;
  }

  let reply = team.owner.send("POST", LISTS[1], Some(&body));

  let mut many = entries(&reply.expect_status(200).json());
  many.sort_by_key(|one| one["pigeon_id"] != home.talks.id.as_str());
  assert_eq!(many.len(), 2);
  assert_eq!(many[0]["pigeon_id"], home.talks.id.as_str());
  assert_eq!(readings(&many[0]["telemetry"]), expected);
  assert_eq!(
    many[1],
    json!({ "pigeon_id": home.silent.id, "telemetry": [] })
  );
}

/// The time of a reading is there too, as the pigeon's own route has it.
#[rstest]
fn a_reading_in_the_list_is_the_one_of_the_pigeons_own_route(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  home: &Home,
) {
  let body = json!({ "ids": [home.talks.id], "keys": ["temp_c"] });

  let reply = team.owner.send("POST", LISTS[1], Some(&body));

  let list = reply.expect_status(200).json();
  let own = entries(&team.owner.read(&home.talks.route("/telemetry")));
  let own = own.iter().find(|one| one["key"] == "temp_c");
  let own = own.expect("the pigeon has a temperature");
  assert!(own["reported_at"].is_string(), "a reading has a time");
  assert_eq!(list[0]["telemetry"], json!([own]));
}

/// The document takes at most 48 pigeons. The others here are no pigeons, which are only left out.
#[rstest]
#[case::pigeons(LISTS[0], 48, 200)]
#[case::one_pigeon_more(LISTS[0], 49, 400)]
#[case::pigeons_read(LISTS[1], 48, 200)]
#[case::one_pigeon_read_more(LISTS[1], 49, 400)]
fn at_most_48_pigeons_are_read_at_once(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  home: &Home,
  #[case] list: &str,
  #[case] count: usize,
  #[case] status: u16,
) {
  let mut ids = vec![home.talks.id.clone()];
  ids.extend((1..count).map(|n| format!("nobody-{n}")));
  let body = if list == LISTS[0] {
    json!(ids)
  } else {
    json!({ "ids": ids })
  };

  let reply = team.owner.send("POST", list, Some(&body));

  assert_eq!(reply.status, status);
  if status == 200 {
    assert_eq!(entries(&reply.json()).len(), 1);
  }
}

/// The document takes at most 128 keys of at most 128 bytes, and an é has two.
#[rstest]
#[case::keys(128, "k", 200)]
#[case::one_key_more(129, "k", 400)]
#[case::a_long_key(1, &"k".repeat(127), 200)]
#[case::a_key_of_one_byte_more(1, &"k".repeat(128), 400)]
#[case::a_key_of_fewer_letters_but_as_many_bytes(1, &"é".repeat(64), 400)]
fn at_most_128_keys_of_128_bytes_are_read_at_once(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  home: &Home,
  #[case] count: usize,
  #[case] key: &str,
  #[case] status: u16,
) {
  // The number makes the keys differ, and is the last byte of a lone one.
  let keys: Vec<_> = (0..count).map(|n| format!("{key}{n}")).collect();
  let body = json!({ "ids": [home.talks.id], "keys": keys });

  let reply = team.owner.send("POST", LISTS[1], Some(&body));

  assert_eq!(reply.status, status);
}

#[rstest]
#[case(Caller::Owner, true)]
#[case(Caller::Admin, true)]
#[case(Caller::Member, true)]
#[case(Caller::Stranger, false)]
fn a_pigeon_of_someone_else_is_only_missing(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  home: &Home,
  #[case] caller: Caller,
  #[case] sees: bool,
) {
  let customer = team.customer(caller).expect("the caller is signed in");
  let own = support::new_pigeon(customer);
  let ids = json!([home.talks.id, own.id]);

  let pigeons = team.send(caller, "POST", LISTS[0], Some(&ids));
  let telemetry = team.send(caller, "POST", LISTS[1], Some(&json!({ "ids": ids })));
  let gone = customer.send("DELETE", &own.route(""), None);
  gone.expect_status(200);

  let mut expected = vec![own.id.as_str()];
  if sees {
    expected.push(&home.talks.id);
  }
  expected.sort_unstable();
  for (reply, field) in [(pigeons, "id"), (telemetry, "pigeon_id")] {
    let list = entries(&reply.expect_status(200).json());
    let mut ids: Vec<_> = list.iter().filter_map(|one| one[field].as_str()).collect();
    ids.sort_unstable();
    assert_eq!(ids, expected);
  }
}

#[rstest]
fn someone_signed_out_reads_no_list(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  home: &Home,
) {
  let ids = json!([home.talks.id]);

  let pigeons = team.send(Caller::SignedOut, "POST", LISTS[0], Some(&ids));
  let body = json!({ "ids": ids });
  let telemetry = team.send(Caller::SignedOut, "POST", LISTS[1], Some(&body));

  assert_eq!((pigeons.status, telemetry.status), (401, 401));
}

#[rstest]
#[case::an_object(LISTS[0], r#"{"ids":["ID"]}"#)]
#[case::an_id_alone(LISTS[0], r#""ID""#)]
#[case::a_number_among_the_ids(LISTS[0], r#"["ID",7]"#)]
#[case::cut_off(LISTS[0], r#"["ID""#)]
#[case::nothing(LISTS[0], "")]
#[case::no_ids(LISTS[1], r#"{"keys":["temp_c"]}"#)]
#[case::ids_alone(LISTS[1], r#"["ID"]"#)]
#[case::ids_as_text(LISTS[1], r#"{"ids":"ID"}"#)]
#[case::keys_as_text(LISTS[1], r#"{"ids":["ID"],"keys":"temp_c"}"#)]
#[case::a_number_among_the_keys(LISTS[1], r#"{"ids":["ID"],"keys":["temp_c",7]}"#)]
#[case::telemetry_cut_off(LISTS[1], r#"{"ids":["ID"]"#)]
#[case::telemetry_nothing(LISTS[1], "")]
fn a_malformed_request_for_many_is_refused(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  home: &Home,
  #[case] list: &str,
  #[case] body: &str,
) {
  let body = body.replace("ID", &home.talks.id);

  let reply = team.owner.send_text("POST", list, Some(&body));

  assert_eq!(reply.status, 400);
}

/// A pigeon that sends its history elsewhere still has its newest readings here. It reported before
/// the address was set, so nothing is sent there.
#[rstest]
fn a_pigeon_that_forwards_its_history_is_read_like_any_other(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));
  report(team, &pigeon, &json!({ "temp_c": "21.5" }));
  let endpoint = json!({ "telemetry_endpoint": { "url": NOWHERE } });
  let set = team
    .owner
    .send("PUT", &pigeon.route("/telemetry-endpoint"), Some(&endpoint));
  set.expect_status(200);

  let body = json!({ "ids": [pigeon.id] });
  let reply = team.owner.send("POST", LISTS[1], Some(&body));

  let list = reply.expect_status(200).json();
  assert_eq!(readings(&list[0]["telemetry"]), json!([["temp_c", "21.5"]]));
}

/// Two pigeons of the organization, of which one has reported. The tests here only read them.
struct Home {
  talks: Pigeon,
  silent: Pigeon,
}

#[fixture]
#[once]
fn home(#[from(shared_team)] team: &Team) -> Home {
  let flock = team.new_flock("Porch lights");
  let home = Home {
    talks: team.owner.labelled_pigeon(&flock),
    silent: team.owner.labelled_pigeon(&flock),
  };
  let reading = json!({ "temp_c": "21.5", "hum": "40", "stop": "Elm Street" });
  report(team, &home.talks, &reading);
  home
}

/// Sends a reading and waits until the owner can read it.
fn report(team: &Team, pigeon: &Pigeon, reading: &Value) {
  let sent = pigeon.send("POST", "/telemetry", Some(reading));
  sent.expect_status(202);
  wait_until("the reading is stored", || {
    team.owner.read(&pigeon.route("/telemetry")) != json!([])
  });
}

fn entries(list: &Value) -> Vec<Value> {
  list.as_array().expect("the answer is a list").clone()
}

/// The keys and values of some readings, by key: the document promises no order.
fn readings(list: &Value) -> Value {
  let mut pairs: Vec<_> = entries(list)
    .iter()
    .map(|one| json!([one["key"], one["value"]]))
    .collect();
  pairs.sort_by_key(Value::to_string);
  pairs.into()
}
