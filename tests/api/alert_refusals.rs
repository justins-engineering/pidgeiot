//! Alerts that cannot be used: what is refused, and that nothing is stored of it.
//!
//! That a NUL is refused is in `nul_text_flocks.rs`.

use rstest::rstest;
use serde_json::{Value, json};
use support::alerts::{
  add_address, alert, alerts_around, flock_alerts, mail_to, stored_alert, too_hot,
};
use support::firmware::id_of;
use support::flocks::{Team, shared_team};
use support::http::Reply;
use support::{Timed, timed};

/// The body is a good one but for the field named, which the case replaces, or takes out if empty.
#[rstest]
#[case::no_name("name", "")]
#[case::a_number_as_name("name", "7")]
#[case::no_condition("condition", "")]
#[case::no_kind("condition", "{}")]
#[case::an_unknown_kind("condition", r#"{"Sunrise":{"key":"temp"}}"#)]
#[case::a_kind_in_a_field("condition", r#"{"type":"MissingReport","max_silence_secs":600}"#)]
#[case::two_kinds(
  "condition",
  r#"{"MissingReport":{"max_silence_secs":600},"DeviceState":{"state":"Stale"}}"#
)]
#[case::no_key("condition", r#"{"Threshold":{"comparator":"Gt","value":30.0}}"#)]
#[case::no_value("condition", r#"{"Threshold":{"key":"temp","comparator":"Gt"}}"#)]
#[case::text_as_value(
  "condition",
  r#"{"Threshold":{"key":"temp","comparator":"Gt","value":"30"}}"#
)]
#[case::an_unknown_comparator(
  "condition",
  r#"{"Threshold":{"key":"temp","comparator":">","value":30.0}}"#
)]
#[case::a_hold_below_zero(
  "condition",
  r#"{"Threshold":{"key":"temp","comparator":"Gt","value":30.0,"hold_secs":-1}}"#
)]
#[case::a_hold_over_a_day(
  "condition",
  r#"{"Threshold":{"key":"temp","comparator":"Gt","value":30.0,"hold_secs":86401}}"#
)]
#[case::an_unknown_state("condition", r#"{"DeviceState":{"state":"Online"}}"#)]
#[case::no_state("condition", r#"{"DeviceState":{"min_duration_secs":300}}"#)]
#[case::no_silence("condition", r#"{"MissingReport":{}}"#)]
#[case::text_as_silence("condition", r#"{"MissingReport":{"max_silence_secs":"600"}}"#)]
#[case::no_delta("condition", r#"{"RateOfChange":{"key":"temp"}}"#)]
#[case::an_unknown_severity("severity", r#""Info""#)]
#[case::no_channel("channel", "")]
#[case::an_unknown_channel("channel", r#"{"Pager":{"to":[]}}"#)]
#[case::a_number_as_address("channel", r#"{"Email":{"to":[7]}}"#)]
#[case::a_number_as_notes("notes", "7")]
fn a_malformed_alert_is_not_made(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[values(true, false)] for_a_flock: bool,
  #[case] field: &str,
  #[case] value: &str,
) {
  let flock = team.new_flock("Porch lights");
  let route = if for_a_flock {
    flock_alerts(&flock)
  } else {
    team.new_pigeon(&flock).route("/alerts")
  };
  let mut body = alert(&too_hot());
  if value.is_empty() {
    body.as_object_mut().expect("an object").remove(field);
  } else {
    body[field] = serde_json::from_str(value).expect("the case is JSON");
  }

  let refused = team.owner.send("POST", &route, Some(&body));

  assert_refused(&refused);
  assert_eq!(alerts_around(&flock), 0);
}

/// Each of them would have changed the name as well, had it been taken.
#[rstest]
#[case::a_hold_below_zero(json!({ "condition": held(-1) }))]
#[case::a_hold_over_a_day(json!({ "condition": held(86401) }))]
#[case::an_unknown_kind(json!({ "condition": { "Sunrise": {} } }))]
#[case::an_unknown_severity(json!({ "severity": "Info" }))]
#[case::a_strangers_address(json!({ "channel": mail_to(&["nobody@example.com"]) }))]
#[case::no_address(json!({ "channel": mail_to(&["not an address"]) }))]
#[case::notes_too_long(json!({ "notes": "n".repeat(1025) }))]
#[case::text_as_a_switch(json!({ "enabled": "false" }))]
fn a_change_that_cannot_be_used_changes_nothing(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] mut change: Value,
) {
  let route = flock_alerts(&team.new_flock("Porch lights"));
  let made = team.owner.new_alert(&route, &alert(&too_hot()));
  let before = stored_alert(id_of(&made));
  change["name"] = json!("Freezing");

  let refused = team.owner.change_alert(id_of(&made), &change);

  assert_refused(&refused);
  assert_eq!(stored_alert(id_of(&made)), before);
}

#[rstest]
#[case::cut_off(r#"{"name":"Freezing""#)]
#[case::nothing("")]
#[case::text(r#""Freezing""#)]
fn a_body_that_is_no_alert_changes_nothing(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] body: &str,
) {
  let flock = team.new_flock("Porch lights");
  let route = flock_alerts(&flock);
  let made = team.owner.new_alert(&route, &alert(&too_hot()));
  let before = stored_alert(id_of(&made));

  let new = team.owner.send_text("POST", &route, Some(body));
  let change = format!("/alerts/{}", id_of(&made));
  let change = team.owner.send_text("PUT", &change, Some(body));

  assert_refused(&new);
  assert_refused(&change);
  assert_eq!(alerts_around(&flock), 1);
  assert_eq!(stored_alert(id_of(&made)), before);
}

/// The limit is on bytes: `é` has two.
#[rstest]
#[case::letters("n".repeat(1024), "n")]
#[case::letters_of_two_bytes("é".repeat(512), "n")]
fn notes_have_room_for_1024_bytes(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] notes: String,
  #[case] more: &str,
) {
  let flock = team.new_flock("Porch lights");
  let route = flock_alerts(&flock);
  let mut body = alert(&too_hot());

  body["notes"] = json!(format!("{notes}{more}"));
  let refused = team.owner.send("POST", &route, Some(&body));
  assert_refused(&refused);
  assert_eq!(alerts_around(&flock), 0);

  body["notes"] = json!(notes);
  team.owner.new_alert(&route, &body);
  assert_eq!(team.owner.read(&route)[0]["notes"], notes);
}

/// Up to eight addresses. The test puts nine people into an organization of its own.
#[rstest]
fn an_alert_goes_to_eight_addresses_at_most(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let flock = team.owner.new_flock("Porch lights");
  team.owner.transfer(&flock, &org.id).expect_status(200);
  let nine = [(); 9].map(|()| add_address(&org.id));
  let nine = nine.each_ref().map(String::as_str);
  let route = flock_alerts(&flock);
  let mut body = alert(&too_hot());

  body["channel"] = mail_to(&nine);
  assert_refused(&team.owner.send("POST", &route, Some(&body)));
  assert_eq!(alerts_around(&flock), 0);

  body["channel"] = mail_to(&nine[..8]);
  let made = team.owner.new_alert(&route, &body);
  let change = json!({ "channel": mail_to(&nine) });
  assert_refused(&team.owner.change_alert(id_of(&made), &change));
  let kept = team.owner.read(&route)[0]["channel"].clone();
  assert_eq!(kept, mail_to(&nine[..8]));
}

fn held(seconds: i64) -> Value {
  let mut condition = too_hot();
  condition["Threshold"]["hold_secs"] = json!(seconds);
  condition
}

/// A 400 in plain text.
#[track_caller]
fn assert_refused(reply: &Reply) {
  assert_eq!(reply.status, 400);
  let json = serde_json::from_str::<Value>(&reply.text).is_ok();
  assert!(!reply.text.is_empty() && !json, "an error is plain text");
}
