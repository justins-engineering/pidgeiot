//! Accepting the Terms of Service: `GET` and `POST /account/terms`.
//!
//! The helpers accept them for every customer they sign up, so a test that needs an account which
//! has not takes that out of the record again, and has a customer of its own.

use proptest::prelude::*;
use rstest::rstest;
use serde_json::{Value, json};
use support::db::{db, unix_seconds};
use support::http::send;
use support::internal::consent_record;
use support::pigeons::text;
use support::stack::{address, api};
use support::timing::now;
use support::{Customer, Timed, fuzz, new_customer, shared_customer, timed};

const ROUTE: &str = "/account/terms";

#[rstest]
fn a_new_account_accepts_the_published_terms(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let account = forget_the_terms(&new_customer);
  let published = published_terms();
  assert_eq!(
    new_customer.read(ROUTE),
    json!({ "current_version": published, "accepted_version": null, "accepted_at": null })
  );

  let reply = new_customer.send("POST", ROUTE, None);

  assert_eq!(reply.status, 200);
  let accepted = reply.json();
  assert_eq!(accepted["current_version"], published);
  assert_eq!(accepted["accepted_version"], published);
  let at = accepted["accepted_at"].as_str().expect("a time is text");
  assert!((now() - unix_seconds(at)).abs() < 60, "it was just now");
  assert_eq!(new_customer.read(ROUTE), accepted);
  assert_eq!(consent_record(&account), json!([assent(&published)]));
}

#[rstest]
fn accepting_twice_is_recorded_once(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let account = new_customer.account_id();
  let before = (new_customer.read(ROUTE), consent_record(&account));

  let reply = new_customer.send("POST", ROUTE, None);

  assert_eq!(reply.status, 200);
  assert_eq!(reply.json(), before.0);
  assert_eq!((new_customer.read(ROUTE), consent_record(&account)), before);
}

/// Whoever accepted an older version is told which, and what they accepted then stays on record.
#[rstest]
fn new_terms_are_accepted_beside_the_old_ones(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let account = new_customer.account_id();
  let aged = db().execute(
    "UPDATE consent_events SET notice_version = '2020-02-29', at = '2020-03-01T12:00:00Z'
     WHERE identity_id = $1::text::uuid AND purpose = 'terms_of_service'",
    &[&account],
  );
  assert_eq!(aged.expect("the record can be aged"), 1);
  let published = published_terms();

  let before = new_customer.read(ROUTE);
  let after = new_customer.send("POST", ROUTE, None).expect_status(200);

  assert_eq!(before["current_version"], published);
  assert_eq!(before["accepted_version"], "2020-02-29");
  let at = before["accepted_at"].as_str().expect("a time is text");
  // 2020-03-01T12:00:00Z
  assert_eq!(unix_seconds(at), 1_583_064_000);
  assert_eq!(after.json()["accepted_version"], published);
  assert_eq!(
    consent_record(&account),
    json!([assent("2020-02-29"), assent(&published)])
  );
}

/// What someone accepted, when and where is the server's to say.
#[rstest]
fn a_client_does_not_say_what_it_accepted(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let account = forget_the_terms(&new_customer);
  let published = published_terms();
  let claim = json!({
    "version": "2020-02-29", "current_version": "2020-02-29", "accepted_version": "2020-02-29",
    "accepted_at": "2020-03-01T12:00:00Z", "notice_version": "2020-02-29", "source": "checkout",
    "purpose": "marketing"
  });

  let reply = new_customer.send("POST", ROUTE, Some(&claim));

  assert_eq!(reply.status, 200);
  assert_eq!(reply.json()["accepted_version"], published);
  let at = reply.json()["accepted_at"].clone();
  let at = unix_seconds(at.as_str().expect("a time is text"));
  assert!((now() - at).abs() < 60, "it was just now");
  assert_eq!(consent_record(&account), json!([assent(&published)]));
}

#[rstest]
#[case("GET")]
#[case("POST")]
fn someone_signed_out_has_no_terms(#[from(timed)] _timed: Timed, #[case] method: &str) {
  let reply = send(method, &api(ROUTE), &[], None);

  assert_eq!(reply.status, 401);
}

#[rstest]
fn nobody_accepts_for_someone_else(
  #[from(timed)] _timed: Timed,
  #[from(shared_customer)] other: &Customer,
  new_customer: Customer,
) {
  let account = forget_the_terms(&new_customer);

  let claim = json!({ "identity_id": account, "user_id": account });
  other.send("POST", ROUTE, Some(&claim)).expect_status(200);

  assert_eq!(consent_record(&account), json!([]));
  assert_eq!(new_customer.read(ROUTE)["accepted_version"], Value::Null);
}

/// Never a 5xx, and no body of any kind adds to the record.
#[rstest]
fn no_body_changes_what_was_accepted(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let account = new_customer.account_id();
  let status = new_customer.read(ROUTE);
  let record = consent_record(&account);

  let body = prop_oneof![
    text(0..40),
    (text(0..10), text(0..10)).prop_map(|(key, value)| json!({ key: value }).to_string()),
    text(0..10).prop_map(|version| json!({ "version": version }).to_string()),
  ];
  fuzz(&body, |body| {
    let reply = new_customer.send_text("POST", ROUTE, Some(&body));
    prop_assert_eq!(reply.status, 200);
    prop_assert_eq!(&reply.json(), &status);
    Ok(())
  });

  assert_eq!(consent_record(&account), record);
}

/// Takes the acceptance out of a new customer's record, and returns their account's id.
fn forget_the_terms(customer: &Customer) -> String {
  let account = customer.account_id();
  let taken = db().execute(
    "DELETE FROM consent_events
     WHERE identity_id = $1::text::uuid AND purpose = 'terms_of_service'",
    &[&account],
  );
  assert_eq!(taken.expect("the record can be changed"), 1);
  account
}

/// What the record says of terms accepted on the page that asks for it.
fn assent(version: &str) -> Value {
  json!({
    "purpose": "terms_of_service", "kind": "granted", "source": "gate",
    "notice_version": version, "flow_id": null, "org_id": null, "ip": null, "user_agent": null
  })
}

/// The date the public Terms page shows, which is their version.
fn published_terms() -> String {
  let page = address("TEST_DASHBOARD_URL") + "/terms/";
  let page = send("GET", &page, &[], None).expect_status(200).text;
  let (_, after) = page
    .split_once("Last updated: ")
    .expect("the Terms page says when it was last updated");
  after.chars().take("2026-01-01".len()).collect()
}
