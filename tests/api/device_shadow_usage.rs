//! What a device's shadow and values cost its account in messages.
//!
//! Usage is shown for an organization, so each test has a customer of its own with one.

use std::cell::Cell;

use proptest::prelude::*;
use rstest::rstest;
use serde_json::{Value, json};
use support::device::{new_organization, new_pigeon_in};
use support::timing::wait_until;
use support::{Customer, Pigeon, Timed, db, fuzz, new_customer, timed};

/// The free plan's messages for one month.
const FREE_MESSAGES: i64 = 300_000;

/// One request a device or a stranger sends.
#[derive(Clone, Copy, Debug)]
enum Request {
  Report,
  ReportWithAWrongToken,
  MalformedReport,
  ShadowPoll,
  ValuesPoll,
}

/// Every accepted report is one message, and nothing else here is any.
#[rstest]
fn only_accepted_reports_are_counted(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let (org, flock) = new_organization(&new_customer);
  let pigeon = new_pigeon_in(&new_customer, &flock, "Https");
  let reported = Cell::new(false);

  let request = prop_oneof![
    2 => Just(Request::Report),
    1 => Just(Request::ReportWithAWrongToken),
    1 => Just(Request::MalformedReport),
    1 => Just(Request::ShadowPoll),
    1 => Just(Request::ValuesPoll),
  ];
  fuzz(&prop::collection::vec(request, 0..6), |requests| {
    // Read afresh for each input, so one that is miscounted cannot fail those after it.
    let mut expected_messages = messages(&new_customer, &org);
    for request in requests {
      let (status, expected) = match request {
        Request::Report => {
          reported.set(true);
          expected_messages += 1;
          (report(&pigeon, 40), 200)
        }
        Request::ReportWithAWrongToken => {
          let body = json!({ "current_config": {}, "current_version": 0 });
          let reply = pigeon.send_with_token(Some("never"), "POST", "/shadow", Some(&body));
          (reply.status, 401)
        }
        Request::MalformedReport => {
          let reply = pigeon.send("POST", "/shadow", Some(&json!({ "current_version": 0 })));
          (reply.status, 400)
        }
        Request::ShadowPoll => (pigeon.send("GET", "/shadow", None).status, 200),
        Request::ValuesPoll => (pigeon.send("GET", "/values", None).status, 200),
      };
      prop_assert_eq!(status, expected, "the status of {:?}", request);
    }
    prop_assert_eq!(messages(&new_customer, &org), expected_messages);
    Ok(())
  });
  assert!(reported.get(), "no input held a report");
}

/// The month's use is set in the database, since sending 300,000 reports would take hours.
#[rstest]
fn a_free_account_that_used_up_its_messages_can_read_but_not_report(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let (org, flock) = new_organization(&new_customer);
  let pigeon = new_pigeon_in(&new_customer, &flock, "Https");
  new_customer
    .send(
      "PUT",
      &format!("/pigeons/{}/shadow", pigeon.id),
      Some(&json!({ "target_config": { "item.status": "FULL" } })),
    )
    .expect_status(200);
  // The first report starts the month's count.
  assert_eq!(report(&pigeon, 10), 200);
  let changed = db()
    .execute(
      "UPDATE billing_usage_periods SET billable_messages = $1 WHERE owner_id = $2::text::uuid",
      &[&(FREE_MESSAGES - 1), &org],
    )
    .expect("the month's use can be set");
  assert_eq!(changed, 1, "the organization has one month's count");

  assert_eq!(report(&pigeon, 20), 200, "the last message of the month");
  assert_eq!(report(&pigeon, 30), 429, "one message more");

  let shadow = pigeon.send("GET", "/shadow", None);
  assert_eq!(shadow.status, 200, "the shadow can still be read");
  assert_eq!(
    shadow.json()["current_config"],
    json!(r#"{"brightness":20}"#),
    "the refused report is not kept"
  );
  let values = pigeon.send("GET", "/values", None);
  assert_eq!(values.status, 200, "a sign keeps its values");
  assert_eq!(values.json(), json!({ "status": "FULL" }));
  assert_eq!(
    messages(&new_customer, &org),
    FREE_MESSAGES,
    "the refused report is not counted"
  );
}

#[rstest]
fn a_sign_that_only_polls_its_values_is_a_connected_device(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let (org, flock) = new_organization(&new_customer);
  let sign = new_pigeon_in(&new_customer, &flock, "Https");
  let _never_polls = new_pigeon_in(&new_customer, &flock, "Https");
  let connected = || billing(&new_customer, &org)["connected_device_count"].clone();
  assert_eq!(connected(), json!(0), "before the first poll");

  sign.send("GET", "/values", None).expect_status(200);

  // The backend notes the contact after it has answered the poll.
  wait_until("one device is connected", || connected() == json!(1));
  assert_eq!(messages(&new_customer, &org), 0, "a poll is no message");
}

/// Reports a config and returns the status.
fn report(pigeon: &Pigeon, brightness: i32) -> u16 {
  let body = json!({ "current_config": { "brightness": brightness }, "current_version": 1 });
  pigeon.send("POST", "/shadow", Some(&body)).status
}

fn billing(customer: &Customer, org: &str) -> Value {
  let reply = customer.send("GET", &format!("/orgs/{org}/billing"), None);
  reply.expect_status(200).json()
}

/// The messages this month, as the owner is shown them.
fn messages(customer: &Customer, org: &str) -> i64 {
  billing(customer, org)["billable_messages"]
    .as_i64()
    .expect("the messages are a whole number")
}
