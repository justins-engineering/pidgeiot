//! The forms anyone may send without an account, and what is stored of them.

use std::sync::LazyLock;
use std::sync::atomic::{AtomicU16, Ordering};

use serde_json::{Value, json};

use crate::customer::Customer;
use crate::db::db;
use crate::http::{Reply, send_bytes};
use crate::internal::new_identity;
use crate::stack;

/// How a page script sends a form.
pub const JSON: &str = "application/json";

/// How a browser sends an error report by itself, from a page that may be closing.
pub const TEXT: &str = "text/plain;charset=UTF-8";

/// Sends a form as this customer, or as a visitor who is signed out.
pub fn post_form(from: Option<&Customer>, route: &str, content_type: &str, body: &str) -> Reply {
  let headers = [("Content-Type", content_type)];
  match from {
    Some(customer) => customer.send_with(&headers, "POST", route, body.as_bytes()),
    None => send_bytes("POST", &stack::api(route), &headers, body.as_bytes()),
  }
}

/// Sends a form as a visitor from an address of their own. The limiters count forms by address, so
/// many sent this way neither meet the limit nor use up another test's.
pub fn post_from_elsewhere(route: &str, content_type: &str, body: &[u8]) -> Reply {
  let address = unused_address();
  let headers = [
    ("CF-Connecting-IP", address.as_str()),
    ("Content-Type", content_type),
  ];
  send_bytes("POST", &stack::api(route), &headers, body)
}

/// An address no other test or run has used, from the range kept for documentation (RFC 3849).
///
/// The run is told by one part, and the next part counts up, because a fuzz rule needs thousands
/// and asking the database for each would take most of its time.
pub fn unused_address() -> String {
  static RUN: LazyLock<String> = LazyLock::new(|| new_identity()[..4].to_owned());
  static NEXT: AtomicU16 = AtomicU16::new(0);
  let next = NEXT.fetch_add(1, Ordering::Relaxed);
  format!("2001:db8:{}:{next:x}::1", *RUN)
}

/// Eight words no other test or run uses, to find a record by. They hold no digit and are short,
/// because the backend blanks out numbers and long runs of letters in an error's message.
pub fn new_words() -> String {
  let id = new_identity().replace('-', "");
  let letters: String = id
    .bytes()
    .map(|digit| match digit {
      b'0'..=b'9' => char::from(digit - b'0' + b'g'),
      _ => char::from(digit - b'a' + b'q'),
    })
    .collect();
  let words: Vec<_> = (0..8)
    .map(|word| &letters[word * 4..word * 4 + 4])
    .collect();
  words.join(" ")
}

/// A right enquiry with only what the form asks for. Its address and its message hold this mark.
pub fn enquiry(mark: &str) -> Value {
  json!({
    "name": "Ada",
    "email": format!("{mark}@example.com"),
    "message": format!("Do you ship to Ghent? {mark}"),
    "elapsed_ms": 9000,
  })
}

/// Every stored enquiry whose address or message holds this mark, oldest first.
pub fn stored_enquiries(mark: &str) -> Vec<Value> {
  rows(
    "SELECT coalesce(jsonb_agg(jsonb_build_object(
       'name', name, 'email', email, 'company', company, 'fleet_size', fleet_size,
       'about', about, 'message', message, 'user_id', user_id, 'mailed', notified_at IS NOT NULL
     ) ORDER BY received_at), '[]')::text
     FROM contact_submissions WHERE strpos(email, $1) > 0 OR strpos(message, $1) > 0",
    mark,
  )
}

/// A right error report whose message is this.
pub fn report(message: &str) -> Value {
  json!({
    "kind": "rust_panic",
    "message": message,
    "location": "src/porch.rs:4:2",
    "route": "/flocks",
    "session_kind": "anonymous",
    "occurred_at_ms": 1_798_600_000_000_i64,
  })
}

/// Every stored report whose message holds these words, oldest first, each with its group.
pub fn stored_reports(words: &str) -> Vec<Value> {
  rows(
    "SELECT coalesce(jsonb_agg(jsonb_build_object(
       'message', e.message, 'route', e.route, 'build', e.build, 'user_agent', e.user_agent,
       'stack', e.stack, 'breadcrumbs', e.breadcrumbs, 'client_event_id', e.client_event_id,
       'user_id', e.user_id, 'note', e.report_note,
       'occurred_at', extract(epoch FROM e.occurred_at)::float8,
       'group', jsonb_build_object(
         'signature', g.signature, 'kind', g.kind, 'message', g.message, 'location', g.location,
         'occurrences', g.occurrences
       )
     ) ORDER BY e.received_at), '[]')::text
     FROM error_events e JOIN error_groups g USING (signature)
     WHERE strpos(e.message, $1) > 0",
    words,
  )
}

/// The tables a form can leave a record in that hold this mark in any column.
pub fn tables_with(mark: &str) -> Vec<String> {
  let query = "SELECT coalesce(array_agg(DISTINCT name ORDER BY name), '{}') FROM (
      SELECT 'contact_submissions', to_jsonb(c)::text FROM contact_submissions c
      UNION ALL SELECT 'error_events', to_jsonb(e)::text FROM error_events e
      UNION ALL SELECT 'error_groups', to_jsonb(g)::text FROM error_groups g
    ) AS records (name, kept) WHERE strpos(kept, $1) > 0";
  let row = db().query_one(query, &[&mark]);
  row.expect("the records can be read").get(0)
}

/// The one stored report whose message holds these words.
#[track_caller]
pub fn stored_report(words: &str) -> Value {
  let mut reports = stored_reports(words);
  assert_eq!(reports.len(), 1, "how many reports are stored");
  reports.remove(0)
}

fn rows(query: &str, mark: &str) -> Vec<Value> {
  let row = db().query_one(query, &[&mark]);
  let row = row.expect("the records can be read");
  serde_json::from_str(row.get(0)).expect("Postgres writes JSON")
}
