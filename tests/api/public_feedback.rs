//! The feedback form. Nothing of it is stored, and the test stack names nobody to mail it to, so
//! only the answers can be seen.

use rstest::rstest;
use serde_json::{Value, json};
use support::forms::{JSON, post_form};
use support::http::send_bytes;
use support::stack::api;
use support::{Customer, Timed, shared_customer, timed};

const MESSAGE: &str = "The shadow editor loses my edits.";

#[rstest]
#[case::a_message_alone(json!({ "message": MESSAGE }))]
#[case::a_bug(json!({ "message": MESSAGE, "category": "bug" }))]
#[case::a_wish(json!({ "message": MESSAGE, "category": "feature_request" }))]
#[case::general(json!({ "message": MESSAGE, "category": "general" }))]
#[case::a_problem(json!({
  "message": MESSAGE, "category": "problem", "contact_email": "ada@example.com",
  "page_context": "/flocks", "diagnostics": "GET /flocks 500",
}))]
#[case::the_longest_message(json!({ "message": "a".repeat(4096) }))]
#[case::the_longest_address(json!({ "message": MESSAGE, "contact_email": address(254) }))]
#[case::the_longest_page(json!({ "message": MESSAGE, "page_context": "p".repeat(512) }))]
#[case::the_longest_diagnostics(json!({ "message": MESSAGE, "diagnostics": "d".repeat(2048) }))]
fn feedback_is_taken_from_anyone(
  #[from(timed)] _timed: Timed,
  shared_customer: &Customer,
  #[case] feedback: Value,
) {
  for from in [None, Some(shared_customer)] {
    let reply = post_form(from, "/feedback", JSON, &feedback.to_string());

    assert_eq!(reply.status, 202, "signed in: {}", from.is_some());
    assert_eq!(reply.json(), json!({}));
  }
}

/// A 401 would sign the dashboard out in the middle of a message.
#[rstest]
fn feedback_with_a_dead_session_is_taken(#[from(timed)] _timed: Timed) {
  let headers = [
    ("Content-Type", JSON),
    ("Cookie", "ory_kratos_session=long-gone"),
  ];
  let body = json!({ "message": MESSAGE }).to_string();

  let reply = send_bytes("POST", &api("/feedback"), &headers, body.as_bytes());

  assert_eq!(reply.status, 202);
}

/// The caps are in bytes, so a letter of two counts twice.
#[rstest]
#[case::no_message(json!({ "category": "bug" }), 400)]
#[case::an_empty_message(json!({ "message": "" }), 400)]
#[case::an_unknown_category(json!({ "message": MESSAGE, "category": "praise" }), 400)]
#[case::a_long_address(json!({ "message": MESSAGE, "contact_email": address(255) }), 400)]
#[case::a_long_page(json!({ "message": MESSAGE, "page_context": "p".repeat(513) }), 400)]
#[case::long_diagnostics(json!({ "message": MESSAGE, "diagnostics": "d".repeat(2049) }), 400)]
#[case::a_long_message(json!({ "message": "a".repeat(4097) }), 413)]
#[case::a_long_message_of_wide_letters(json!({ "message": "é".repeat(2049) }), 413)]
fn feedback_that_breaks_a_rule_is_refused(
  #[from(timed)] _timed: Timed,
  #[case] feedback: Value,
  #[case] status: u16,
) {
  let reply = post_form(None, "/feedback", JSON, &feedback.to_string());

  assert_eq!(reply.status, status);
  assert_ne!(reply.text, "", "a refusal says why");
}

/// Blanks after the JSON fill the body up to its cap, so that no field is over its own.
#[rstest]
#[case::at_the_cap(8192, 202)]
#[case::one_byte_over(8193, 413)]
fn the_whole_body_has_a_cap(
  #[from(timed)] _timed: Timed,
  #[case] length: usize,
  #[case] status: u16,
) {
  let body = json!({ "message": MESSAGE }).to_string();

  let reply = post_form(None, "/feedback", JSON, &format!("{body:length$}"));

  assert_eq!(reply.status, status);
}

#[rstest]
#[case::broken_off(JSON, r#"{"message":"The shadow"#)]
#[case::nothing(JSON, "")]
#[case::as_plain_text("text/plain", r#"{"message":"The shadow editor loses my edits."}"#)]
#[case::as_a_form(
  "application/x-www-form-urlencoded",
  r#"{"message":"The shadow editor loses my edits."}"#
)]
fn feedback_that_is_not_json_is_refused(
  #[from(timed)] _timed: Timed,
  #[case] content_type: &str,
  #[case] body: &str,
) {
  let reply = post_form(None, "/feedback", content_type, body);

  assert_eq!(reply.status, 400);
}

/// An address of this many bytes.
fn address(length: usize) -> String {
  let host = "@example.com";
  "a".repeat(length - host.len()) + host
}
