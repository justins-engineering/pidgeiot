//! Dashboards stored by a server that knew more than this one. No route stores one, so the tests
//! put it there themselves. Each has a customer of its own, whose list shows that no copy was made.

use rstest::rstest;
use serde_json::{Value, json};
use support::dashboards::{assert_refused, dashboard, id_in, layout, note, stored_dashboard};
use support::{Customer, Timed, db, new_customer, timed};

/// What it holds is never replaced by an empty page.
#[rstest]
#[case::widgets_of_another_shape(json!({ "v": 2, "widgets": 7 }))]
#[case::a_size_of_later(json!({
  "v": 2, "widgets": [{ "id": "w1", "kind": "text", "size": "quarter", "text": "a" }]
}))]
fn a_layout_that_cannot_be_read_is_kept_as_it_is(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] later: Value,
) {
  let made = new_customer.new_dashboard("Depot 3", None, &layout(&[note("w1", "a")]));
  let id = id_in(&made);
  let revision = made["revision"].as_i64().expect("a revision");
  store_layout(id, &later);
  let before = stored_dashboard(id);

  let read = new_customer.read(&dashboard(id));
  let save = new_customer.save_dashboard(id, "Depot 4", &layout(&[]), revision);
  let copy = new_customer.send("POST", &format!("/dashboards/{id}/copy"), None);

  assert_eq!(read["layout"]["widgets"], json!([]));
  assert_eq!(
    (&read["unreadable"], &read["can_edit"]),
    (&json!(true), &json!(false))
  );
  assert_refused(&save, 500);
  assert_refused(&copy, 500);
  assert_eq!(stored_dashboard(id), before);
  let list = new_customer.read("/dashboards");
  assert_eq!(list.as_array().map(Vec::len), Some(1), "no copy was made");

  let deleted = new_customer.send("DELETE", &dashboard(id), None);
  assert_eq!(deleted.status, 204);
  assert_eq!(stored_dashboard(id), None);
}

/// The page can be read, but neither saved nor copied: the widget would be lost.
#[rstest]
fn a_widget_of_a_later_kind_reads_back_as_unknown(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let made = new_customer.new_dashboard("Depot 3", None, &layout(&[]));
  let id = id_in(&made);
  let revision = made["revision"].as_i64().expect("a revision");
  let map = json!({ "id": "w2", "kind": "map", "size": "full", "title": "Where", "zoom": 7 });
  store_layout(id, &layout(&[note("w1", "a"), map]));
  let before = stored_dashboard(id);

  let read = new_customer.read(&dashboard(id));

  let widgets = &read["layout"]["widgets"];
  assert_eq!(widgets[0], note("w1", "a"));
  assert_eq!(widgets[1]["kind"], "unknown");
  assert_eq!(read["unreadable"], false);

  let save = new_customer.save_dashboard(id, "Depot 3", &read["layout"], revision);
  let copy = new_customer.send("POST", &format!("/dashboards/{id}/copy"), None);
  assert_refused(&save, 400);
  assert_refused(&copy, 500);
  assert_eq!(stored_dashboard(id), before);
  let list = new_customer.read("/dashboards");
  assert_eq!(list.as_array().map(Vec::len), Some(1), "no copy was made");
}

fn store_layout(id: &str, layout: &Value) {
  let stored = db().execute(
    "UPDATE dashboards SET layout = $2::text::jsonb WHERE id = $1::text::uuid",
    &[&id, &layout.to_string()],
  );
  assert_eq!(stored.expect("a layout can be stored"), 1);
}
