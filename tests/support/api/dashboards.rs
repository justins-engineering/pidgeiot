//! Dashboards, their layouts, and the documents a customer's own view of the pages is saved in.

use serde_json::{Value, json};

use crate::customer::Customer;
use crate::db::db;
use crate::http::Reply;

/// A pigeon id a layout may name. A layout only refers to a pigeon, which need not exist.
pub const SOME_PIGEON: &str = "0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a";

/// A flock id a layout may name, of a flock that does not exist either.
pub const SOME_FLOCK: &str = "5b1f0c1e-7a52-4c1d-9b60-3f2f7f0c9a11";

/// How many dashboards one owner may hold.
pub const DASHBOARDS_PER_OWNER: usize = 50;

/// How many documents one account may save.
pub const STATES_PER_ACCOUNT: usize = 256;

impl Customer {
  /// Makes a dashboard, of an organization if one is named, and returns it as answered.
  pub fn new_dashboard(&self, name: &str, org: Option<&str>, layout: &Value) -> Value {
    let body = json!({ "name": name, "org_id": org, "layout": layout });
    let reply = self.send("POST", "/dashboards", Some(&body));
    reply.expect_status(201).json()
  }

  /// Asks to save a dashboard someone loaded at this revision.
  pub fn save_dashboard(&self, id: &str, name: &str, layout: &Value, revision: i64) -> Reply {
    let body = json!({ "name": name, "layout": layout, "revision": revision });
    self.send("PUT", &dashboard(id), Some(&body))
  }

  /// This customer's entry for a dashboard in their list, if it is there.
  pub fn listed_dashboard(&self, id: &str) -> Option<Value> {
    let list = self.read("/dashboards");
    let list = list.as_array().expect("the dashboards are a list");
    let mut found = list.iter().filter(|one| one["id"] == id);
    let entry = found.next().cloned();
    assert!(found.next().is_none(), "a dashboard is listed once");
    entry
  }
}

/// The route of a dashboard.
pub fn dashboard(id: &str) -> String {
  format!("/dashboards/{id}")
}

/// The route of a saved document.
pub fn state(scope: &str) -> String {
  format!("/dashboard-state/{scope}")
}

/// The id in an answer.
pub fn id_in(answer: &Value) -> &str {
  match answer["id"].as_str() {
    Some(id) if !id.is_empty() => id,
    _ => panic!("the answer has no id"),
  }
}

/// A layout of these widgets, in this order.
pub fn layout(widgets: &[Value]) -> Value {
  json!({ "v": 1, "widgets": widgets })
}

/// A note with every field a widget of its kind has.
pub fn note(id: &str, text: &str) -> Value {
  json!({ "id": id, "kind": "text", "size": "half", "title": "Hours", "text": text })
}

/// What is stored of a dashboard, or nothing if it is gone.
pub fn stored_dashboard(id: &str) -> Option<Value> {
  let row = db()
    .query_opt(
      "SELECT jsonb_build_object(
         'user_id', user_id, 'org_id', org_id, 'created_by', created_by, 'name', name,
         'layout', layout, 'revision', revision, 'created_at', created_at, 'updated_at', updated_at
       )::text
       FROM dashboards WHERE id = $1::text::uuid",
      &[&id],
    )
    .expect("the dashboards can be read");
  row.map(|row| serde_json::from_str(row.get(0)).expect("Postgres writes JSON"))
}

/// How many dashboards have this name, whoever they belong to.
pub fn dashboards_named(name: &str) -> i64 {
  let count = db().query_one("SELECT count(*) FROM dashboards WHERE name = $1", &[&name]);
  count.expect("the dashboards can be counted").get(0)
}

/// Checks an answer that refuses: its status, and that it is plain text and not JSON.
#[track_caller]
pub fn assert_refused(reply: &Reply, status: u16) {
  assert_eq!(reply.status, status, "the status of what must be refused");
  assert!(
    !reply.text.is_empty() && serde_json::from_str::<Value>(&reply.text).is_err(),
    "an error is plain text, not JSON"
  );
}
