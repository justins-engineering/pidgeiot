//! The rules for a dashboard's name and layout, on a new dashboard and on a save alike.
//!
//! Most tests have a customer of their own: a refusal is judged by a list that stays empty, and one
//! person holds fifty dashboards at most.

use rstest::rstest;
use serde_json::{Value, json};
use support::dashboards::{
  SOME_FLOCK, SOME_PIGEON, assert_refused, dashboard, id_in, layout, note, stored_dashboard,
};
use support::fuzz::same;
use support::{Customer, Timed, new_customer, shared_customer, timed};

/// The most a layout may come to, written as compact JSON.
const LARGEST_LAYOUT: usize = 32 * 1024;

/// One of every kind, with every field the document gives it. The pigeon and the flock do not
/// exist, and no route checks that.
#[rstest]
#[case::keys_of_a_pigeon(json!({
  "id": "w1", "kind": "time_series", "size": "full", "title": "Brightness",
  "scope": { "pigeon": SOME_PIGEON }, "keys": ["1", "2", "3", "4", "5", "6", "7", "8"],
  "range": "Last1h", "chart": "Line"
}))]
#[case::a_key_of_a_flock(json!({
  "id": "w1", "kind": "time_series", "size": "half", "title": "Brightness",
  "scope": { "flock": SOME_FLOCK }, "keys": ["brightness"], "range": "Last30d",
  "chart": "Scatter"
}))]
#[case::latest(json!({
  "id": "w1", "kind": "latest", "size": "small", "title": "Now", "pigeon": SOME_PIGEON,
  "key": "temp", "unit": "°C"
}))]
#[case::threshold(json!({
  "id": "w1", "kind": "threshold", "size": "small", "title": "", "pigeon": SOME_PIGEON,
  "key": "temp", "unit": "°C", "min": -12.5, "max": 40
}))]
#[case::a_status_table_without_keys(json!({
  "id": "w1", "kind": "status_table", "size": "full", "title": "All", "flock": SOME_FLOCK,
  "keys": []
}))]
#[case::a_status_table_with_eight_keys(json!({
  "id": "w1", "kind": "status_table", "size": "full", "title": "All", "flock": SOME_FLOCK,
  "keys": ["1", "2", "3", "4", "5", "6", "7", "8"]
}))]
#[case::shadow_key(json!({
  "id": "w1", "kind": "shadow_key", "size": "small", "title": "Set", "pigeon": SOME_PIGEON,
  "key": "brightness"
}))]
#[case::alerts(json!({
  "id": "w1", "kind": "alerts", "size": "half", "title": "Firing", "flock": SOME_FLOCK
}))]
#[case::the_longest_note(note("w1", &"é".repeat(2000)))]
#[case::markup_in_a_note(note("w1", "<b>Open</b> & \"shut\""))]
#[case::the_shortest_id(note("a", ""))]
#[case::the_longest_id(note("ABCDEFGHIJKLMNOPQRSTUVWXYZ_-0189", ""))]
#[case::six_hours_in_steps(with(series(), json!({ "range": "Last6h", "chart": "Step" })))]
#[case::a_day_as_an_area(with(series(), json!({ "range": "Last24h", "chart": "Area" })))]
#[case::a_week_in_bars(with(series(), json!({ "range": "Last7d", "chart": "Bar" })))]
fn a_widget_is_kept_as_it_was_sent(
  #[from(timed)] _timed: Timed,
  #[from(shared_customer)] customer: &Customer,
  #[case] widget: Value,
) {
  let page = layout(&[widget]);
  let made = customer.new_dashboard("Depot", None, &page);
  let empty = customer.new_dashboard("Depot", None, &layout(&[]));
  let revision = empty["revision"].as_i64().expect("a revision");

  let saved = customer.save_dashboard(id_in(&empty), "Depot", &page, revision);

  assert_eq!(saved.status, 200);
  for id in [id_in(&made), id_in(&empty)] {
    let kept = &customer.read(&dashboard(id))["layout"];
    // The customer is everyone's, and may hold fifty.
    let deleted = customer.send("DELETE", &dashboard(id), None);
    deleted.expect_status(204);
    assert!(same(kept, &page), "{kept}");
  }
}

#[rstest]
fn a_widget_needs_no_title(
  #[from(timed)] _timed: Timed,
  #[from(shared_customer)] customer: &Customer,
) {
  let widget = json!({ "id": "w1", "kind": "text", "size": "half", "text": "Open" });

  let made = customer.new_dashboard("Depot", None, &layout(std::slice::from_ref(&widget)));

  let deleted = customer.send("DELETE", &dashboard(id_in(&made)), None);
  deleted.expect_status(204);
  // Whether an answer leaves the title out or empty is not said.
  let mut kept = made["layout"]["widgets"][0].clone();
  let title = kept.as_object_mut().expect("a widget").remove("title");
  assert_eq!(kept, widget);
  assert!([None, Some(json!("")), Some(Value::Null)].contains(&title));
}

#[rstest]
#[case::another_version(json!({ "v": 2, "widgets": [] }))]
#[case::version_zero(json!({ "v": 0, "widgets": [] }))]
#[case::no_list(json!({ "v": 1, "widgets": {} }))]
#[case::an_empty_id(layout(&[note("", "a")]))]
#[case::a_long_id(layout(&[note("ABCDEFGHIJKLMNOPQRSTUVWXYZ_-01890", "a")]))]
#[case::a_blank_in_an_id(layout(&[note("w 1", "a")]))]
#[case::a_letter_outside_ascii_in_an_id(layout(&[note("wé", "a")]))]
#[case::an_id_twice(layout(&[note("w1", "a"), note("w2", "b"), note("w1", "c")]))]
#[case::no_id(layout(&[json!({ "kind": "text", "size": "half", "text": "a" })]))]
#[case::another_size(layout(&[with(note("w1", "a"), json!({ "size": "quarter" }))]))]
#[case::no_kind(layout(&[json!({ "id": "w1", "size": "half", "text": "a" })]))]
#[case::a_kind_nobody_knows(layout(&[json!({ "id": "w1", "kind": "map", "size": "half" })]))]
#[case::the_unknown_kind(layout(&[json!({ "id": "w1", "kind": "unknown", "size": "half" })]))]
#[case::a_good_widget_beside_a_bad_one(
  layout(&[note("w1", "a"), json!({ "id": "w2", "kind": "map", "size": "half" })])
)]
#[case::a_long_note(layout(&[note("w1", &"é".repeat(2001))]))]
#[case::no_keys_of_a_pigeon(layout(&[with(series(), json!({ "keys": [] }))]))]
#[case::nine_keys_of_a_pigeon(
  layout(&[with(series(), json!({ "keys": ["1", "2", "3", "4", "5", "6", "7", "8", "9"] }))])
)]
#[case::no_keys_of_a_flock(
  layout(&[with(series(), json!({ "scope": { "flock": SOME_FLOCK }, "keys": [] }))])
)]
#[case::two_keys_of_a_flock(
  layout(&[with(series(), json!({ "scope": { "flock": SOME_FLOCK }, "keys": ["1", "2"] }))])
)]
#[case::a_flock_that_is_no_id(
  layout(&[with(series(), json!({ "scope": { "flock": "depot-3" } }))])
)]
#[case::another_scope(layout(&[with(series(), json!({ "scope": { "org": SOME_FLOCK } }))]))]
#[case::another_range(layout(&[with(series(), json!({ "range": "Last2h" }))]))]
#[case::another_chart(layout(&[with(series(), json!({ "chart": "Pie" }))]))]
#[case::nine_keys_of_a_table(layout(&[json!({
  "id": "w1", "kind": "status_table", "size": "full", "flock": SOME_FLOCK,
  "keys": ["1", "2", "3", "4", "5", "6", "7", "8", "9"]
})]))]
#[case::a_value_without_its_pigeon(
  layout(&[json!({ "id": "w1", "kind": "latest", "size": "small", "key": "temp", "unit": "C" })])
)]
#[case::no_scope(layout(&[without(series(), "scope")]))]
#[case::a_series_without_keys(layout(&[without(series(), "keys")]))]
#[case::a_value_without_its_key(
  layout(&[json!({
    "id": "w1", "kind": "latest", "size": "small", "pigeon": SOME_PIGEON, "unit": "C"
  })])
)]
#[case::no_lower_end(layout(&[without(threshold(), "min")]))]
#[case::no_upper_end(layout(&[without(threshold(), "max")]))]
#[case::a_table_without_its_flock(
  layout(&[json!({ "id": "w1", "kind": "status_table", "size": "full", "keys": [] })])
)]
#[case::a_setting_without_its_pigeon(
  layout(&[json!({ "id": "w1", "kind": "shadow_key", "size": "small", "key": "brightness" })])
)]
#[case::a_setting_without_its_key(
  layout(&[json!({ "id": "w1", "kind": "shadow_key", "size": "small", "pigeon": SOME_PIGEON })])
)]
#[case::alerts_without_their_flock(
  layout(&[json!({ "id": "w1", "kind": "alerts", "size": "half" })])
)]
#[case::a_range_of_text(
  layout(&[with(threshold(), json!({ "min": "cold", "max": "hot" }))])
)]
fn a_layout_outside_the_rules_is_refused(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] page: Value,
) {
  assert_neither_made_nor_saved(
    &new_customer,
    &json!({ "name": "Depot", "layout": page }),
    400,
  );
}

#[rstest]
fn a_layout_holds_twenty_four_widgets(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let notes = |count| -> Vec<_> { (0..count).map(|n| note(&format!("w{n}"), "a")).collect() };

  let made = new_customer.new_dashboard("Depot", None, &layout(&notes(24)));
  assert_eq!(made["layout"], layout(&notes(24)));
  let refused = json!({ "name": "Depot", "layout": layout(&notes(25)) });
  let deleted = new_customer.send("DELETE", &dashboard(id_in(&made)), None);
  deleted.expect_status(204);

  assert_neither_made_nor_saved(&new_customer, &refused, 400);
}

/// Counted in bytes: a letter outside ASCII is two or more.
#[rstest]
#[case::plain_letters("a")]
#[case::letters_of_two_bytes("é")]
fn a_layout_is_at_most_32_kib(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] letter: &str,
) {
  let largest = page_of_bytes(LARGEST_LAYOUT, letter);
  let made = new_customer.new_dashboard("Depot", None, &largest);
  assert_eq!(made["layout"], largest);
  let deleted = new_customer.send("DELETE", &dashboard(id_in(&made)), None);
  deleted.expect_status(204);

  let page = page_of_bytes(LARGEST_LAYOUT + 1, letter);
  assert_neither_made_nor_saved(
    &new_customer,
    &json!({ "name": "Depot", "layout": page }),
    413,
  );
}

#[rstest]
#[case::one_letter("D", "D")]
#[case::blanks_around_it("  Depot 3\t", "Depot 3")]
#[case::eighty_letters(&"é".repeat(80), &"é".repeat(80))]
#[case::eighty_letters_and_blanks(&format!(" {} ", "é".repeat(80)), &"é".repeat(80))]
fn a_name_is_kept_without_the_blanks_around_it(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] sent: &str,
  #[case] kept: &str,
) {
  let made = new_customer.new_dashboard(sent, None, &layout(&[]));
  let other = new_customer.new_dashboard("Depot", None, &layout(&[]));
  let revision = other["revision"].as_i64().expect("a revision");
  let saved = new_customer.save_dashboard(id_in(&other), sent, &layout(&[]), revision);

  assert_eq!(saved.status, 200);
  for id in [id_in(&made), id_in(&other)] {
    assert_eq!(new_customer.read(&dashboard(id))["name"], kept);
  }
}

#[rstest]
#[case::empty(json!({ "name": "", "layout": { "v": 1, "widgets": [] } }))]
#[case::blank(json!({ "name": " \t ", "layout": { "v": 1, "widgets": [] } }))]
#[case::eighty_one_letters(json!({ "name": "a".repeat(81), "layout": { "v": 1, "widgets": [] } }))]
#[case::missing(json!({ "layout": { "v": 1, "widgets": [] } }))]
#[case::a_number(json!({ "name": 3, "layout": { "v": 1, "widgets": [] } }))]
#[case::not_an_object(json!("Depot"))]
fn a_dashboard_without_a_usable_name_is_refused(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] body: Value,
) {
  assert_neither_made_nor_saved(&new_customer, &body, 400);
}

#[rstest]
#[case::nothing(None)]
#[case::cut_off(Some(r#"{"name":"Depot""#))]
#[case::no_json(Some("Depot"))]
fn a_body_that_is_not_json_is_refused(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] body: Option<&str>,
) {
  let made = new_customer.new_dashboard("Garage", None, &layout(&[]));
  let route = dashboard(id_in(&made));

  let new = new_customer.send_text("POST", "/dashboards", body);
  let save = new_customer.send_text("PUT", &route, body);

  assert_refused(&new, 400);
  assert_refused(&save, 400);
  assert_eq!(new_customer.read(&route), made);
  let list = new_customer.read("/dashboards");
  assert_eq!(list.as_array().map(Vec::len), Some(1));
}

#[rstest]
#[case::no_revision(json!({ "name": "Depot", "layout": { "v": 1, "widgets": [] } }))]
#[case::a_revision_of_text(
  json!({ "name": "Depot", "layout": { "v": 1, "widgets": [] }, "revision": "1" })
)]
#[case::no_layout(json!({ "name": "Depot", "revision": 1 }))]
fn a_save_without_all_it_needs_is_refused(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] body: Value,
) {
  let made = new_customer.new_dashboard("Garage", None, &layout(&[]));
  let route = dashboard(id_in(&made));

  let reply = new_customer.send("PUT", &route, Some(&body));

  assert_refused(&reply, 400);
  assert_eq!(new_customer.read(&route), made);
}

/// Sends the body as a new dashboard and as a save of one that is there. The customer has no other
/// dashboard.
#[track_caller]
fn assert_neither_made_nor_saved(customer: &Customer, body: &Value, status: u16) {
  let new = customer.send("POST", "/dashboards", Some(body));
  assert_refused(&new, status);
  assert_eq!(customer.read("/dashboards"), json!([]));

  let made = customer.new_dashboard("Garage", None, &layout(&[note("w1", "a")]));
  let before = stored_dashboard(id_in(&made));
  let mut body = body.clone();
  if let Some(fields) = body.as_object_mut() {
    fields.insert("revision".to_owned(), made["revision"].clone());
  }
  let save = customer.send("PUT", &dashboard(id_in(&made)), Some(&body));
  assert_refused(&save, status);
  assert_eq!(stored_dashboard(id_in(&made)), before);
}

/// A graph of one key of a pigeon.
fn series() -> Value {
  json!({
    "id": "w1", "kind": "time_series", "size": "full", "title": "Brightness",
    "scope": { "pigeon": SOME_PIGEON }, "keys": ["brightness"], "range": "Last24h",
    "chart": "Line"
  })
}

/// One value of a pigeon against a range.
fn threshold() -> Value {
  json!({
    "id": "w1", "kind": "threshold", "size": "small", "title": "Now", "pigeon": SOME_PIGEON,
    "key": "temp", "unit": "C", "min": -5, "max": 40
  })
}

fn without(mut widget: Value, field: &str) -> Value {
  let own = widget.as_object_mut().expect("a widget is an object");
  own.remove(field).expect("the widget has the field");
  widget
}

/// The widget with these fields in place of its own.
fn with(mut widget: Value, fields: Value) -> Value {
  let own = widget.as_object_mut().expect("a widget is an object");
  own.extend(fields.as_object().expect("fields are an object").clone());
  widget
}

/// A layout of notes that comes to exactly this many bytes as compact JSON.
fn page_of_bytes(bytes: usize, letter: &str) -> Value {
  let mut notes = Vec::new();
  loop {
    notes.push(note(&format!("w{}", notes.len()), ""));
    let left = bytes - layout(&notes).to_string().len();
    // An odd byte cannot be filled with letters of two.
    let letters = (left / letter.len()).min(1999);
    let mut text = letter.repeat(letters);
    if left - text.len() < letter.len() {
      text.push_str(&"a".repeat(left - text.len()));
    }
    let place = notes.len() - 1;
    notes[place]["text"] = json!(text);
    let page = layout(&notes);
    if page.to_string().len() == bytes {
      return page;
    }
  }
}
