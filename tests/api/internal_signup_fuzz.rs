//! Rules for the hook that reports a new account, `POST /internal/signup`.
//!
//! The test stack sends no digest of new accounts, so no report may leave anything in the queue.

use proptest::prelude::*;
use rstest::rstest;
use serde_json::{Value, json};
use support::fuzz::json_object;
use support::internal::{
  hook_secret, new_identity, post_hook, post_hook_with, queued_sign_ups, wrong_secret,
};
use support::{Timed, fuzz, timed};

/// No address is refused, however odd.
#[rstest]
fn any_address_is_taken_and_nothing_is_queued(#[from(timed)] _timed: Timed) {
  let identity = new_identity();

  fuzz(&address(), |email| {
    let reply = post_hook(
      "signup",
      &json!({ "identity_id": identity, "email": email }),
    );
    prop_assert_eq!((reply.status, reply.text.as_str()), (200, "ignored"));
    prop_assert_eq!(queued_sign_ups(&identity), 0);
    Ok(())
  });
}

/// Whatever the body, one that names no account is a 400.
#[rstest]
fn a_body_that_is_no_account_is_never_taken(#[from(timed)] _timed: Timed) {
  let identity = new_identity();
  let secret = hook_secret();

  fuzz(&no_account(), |body| {
    let body = body.replace("IDENTITY", &identity);
    let reply = post_hook_with("signup", Some(&secret), &body);
    prop_assert_eq!(reply.status, 400);
    prop_assert_eq!(queued_sign_ups(&identity), 0);
    Ok(())
  });
}

/// A wrong secret is a 403, whatever the body.
#[rstest]
fn a_wrong_secret_never_reports_an_account(#[from(timed)] _timed: Timed) {
  let identity = new_identity();
  let right = hook_secret();
  let account = json!({ "identity_id": identity, "email": "porch@example.com" }).to_string();
  let body = prop_oneof![
    2 => Just(account),
    1 => json_object().prop_map(|body| body.to_string()),
  ];

  fuzz(&(wrong_secret(), body), |(wrong, body)| {
    let reply = post_hook_with("signup", wrong.secret(&right).as_deref(), &body);
    prop_assert_eq!(reply.status, 403);
    prop_assert_eq!(queued_sign_ups(&identity), 0);
    Ok(())
  });
}

fn text() -> impl Strategy<Value = String> {
  prop::collection::vec(any::<char>(), 0..20).prop_map(String::from_iter)
}

/// Any text, and any text around an at sign. Never a NUL character, which the backend refuses.
fn address() -> impl Strategy<Value = String> {
  prop_oneof![
    text(),
    (text(), text()).prop_map(|(name, domain)| format!("{name}@{domain}")),
  ]
  .prop_map(|address| address.replace('\0', ""))
}

/// Bodies that lack the account or its address, or are not JSON at all.
fn no_account() -> impl Strategy<Value = String> {
  let no_text = prop_oneof![
    Just(Value::Null),
    any::<bool>().prop_map(Value::from),
    any::<i32>().prop_map(Value::from),
    json_object(),
  ];
  prop_oneof![
    // An opened object that never ends cannot be JSON, whatever follows.
    text().prop_map(|text| {
      let mut body = String::from("{\"identity_id\":");
      body.extend(text.chars().filter(|letter| *letter != '}'));
      body
    }),
    json_object().prop_map(|body| body.to_string()),
    text().prop_map(|id| json!({ "identity_id": id, "email": "porch@example.com" }).to_string()),
    no_text.prop_map(|email| json!({ "identity_id": "IDENTITY", "email": email }).to_string()),
  ]
}
