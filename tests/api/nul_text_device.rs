//! A device whose report holds a NUL character is told so with a 400, and nothing of the report is
//! kept.
//!
//! Each test has a customer of its own, because it creates a pigeon and the free plan stops at ten.

use std::iter::repeat_n;

use rstest::rstest;
use serde_json::{Value, json};
use support::db::stored_shadow;
use support::device::{new_organization, new_pigeon_in};
use support::http::Reply;
use support::nul::{IN_JSON, refuses_and_keeps, with};
use support::timing::wait_until;
use support::{Customer, Pigeon, Timed, new_customer, new_pigeon, timed};

/// The device's read, the owner's read and the stored copy all stay as they were.
#[rstest]
#[case::in_a_value(r#"{"brightness":"40␀"}"#)]
#[case::in_a_key(r#"{"bright␀ness":40}"#)]
#[case::as_the_whole_value(r#"{"brightness":40,"note":"␀"}"#)]
#[case::in_a_list(r#"{"lamps":[1,["left","right␀"]]}"#)]
#[case::in_an_inner_key(r#"{"lamps":[{"left␀":1}]}"#)]
#[case::after_an_escaped_backslash(r#"{"note":"\\␀"}"#)]
#[case::after_text_that_only_looks_like_one(r#"{"note":"\\u0000␀"}"#)]
fn a_shadow_report_is_refused_and_not_kept(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] config: &str,
) {
  let pigeon = new_pigeon(&new_customer);
  report(
    &pigeon,
    r#"{"current_config":{"brightness":10},"current_version":1}"#,
  )
  .expect_status(200);

  refuses_and_keeps(
    &format!(r#"{{"current_config":{config},"current_version":2}}"#),
    IN_JSON,
    200,
    |body| report(&pigeon, body),
    || {
      (
        pigeon.shadow(),
        owners_read(&new_customer, &pigeon, "/shadow"),
        stored_shadow(&pigeon.id),
      )
    },
  );
}

/// The route takes a report nested this deep, so the NUL is looked for this deep.
#[rstest]
fn a_deeply_nested_shadow_report_is_refused_and_not_kept(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let pigeon = new_pigeon(&new_customer);
  let open: String = repeat_n(r#"{"a":"#, 200).collect();
  let close = "}".repeat(200);

  refuses_and_keeps(
    &format!(r#"{{"current_config":{open}"deep␀"{close},"current_version":1}}"#),
    IN_JSON,
    200,
    |body| report(&pigeon, body),
    || pigeon.send("GET", "/shadow", None).expect_status(200).text,
  );
}

/// Only an accepted report is a message the account pays for.
#[rstest]
fn a_refused_shadow_report_is_not_counted(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let (org, flock) = new_organization(&new_customer);
  let pigeon = new_pigeon_in(&new_customer, &flock, "Https");
  let messages = || {
    let billing = new_customer.send("GET", &format!("/orgs/{org}/billing"), None);
    billing.expect_status(200).json()["billable_messages"].clone()
  };

  refuses_and_keeps(
    r#"{"current_config":{"note":"porch␀"},"current_version":1}"#,
    IN_JSON,
    200,
    |body| report(&pigeon, body),
    messages,
  );
}

/// A report is stored after it is answered, so a last one is sent and waited for before looking.
#[rstest]
#[case::in_a_value(r#"{"temp":"21␀","status":"ok"}"#)]
#[case::in_a_key(r#"{"temp␀":"21","status":"ok"}"#)]
#[case::in_a_batched_value(
  r#"{"reports":[{"age_secs":9,"metrics":{"status":"ok"}},{"metrics":{"temp":"21␀"}}]}"#
)]
#[case::in_a_batched_key(
  r#"{"reports":[{"age_secs":9,"metrics":{"status":"ok"}},{"metrics":{"temp␀":"21"}}]}"#
)]
fn telemetry_is_refused_whole_and_not_kept(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] body: &str,
) {
  let pigeon = new_pigeon(&new_customer);
  let send = |body: &str| {
    let bearer = pigeon.bearer();
    let headers = [("Authorization", bearer.as_str())];
    pigeon.send_as(&headers, "POST", "/telemetry", Some(body))
  };
  let latest = || {
    let list = owners_read(&new_customer, &pigeon, "/telemetry");
    let entries = list.as_array().expect("a list").iter();
    let mut pairs: Vec<_> = entries
      .map(|entry| (entry["key"].clone(), entry["value"].clone()))
      .collect();
    pairs.sort_by_key(|(key, _)| key.to_string());
    pairs
  };

  let refused = send(&with(body, IN_JSON));
  send(r#"{"last":"1"}"#).expect_status(202);
  wait_until("the last report is stored", || {
    latest().iter().any(|(key, _)| key == "last")
  });

  assert_eq!(
    (refused.status, latest()),
    (400, vec![(json!("last"), json!("1"))]),
    "the status of the report with a NUL, and the values after it"
  );
  assert!(
    !refused.text.is_empty() && serde_json::from_str::<Value>(&refused.text).is_err(),
    "an error is plain text, not JSON"
  );

  let taken = send(&with(body, "")).status;
  assert_eq!(taken, 202, "the status of the report without the NUL");
}

fn report(pigeon: &Pigeon, body: &str) -> Reply {
  let bearer = pigeon.bearer();
  let headers = [("Authorization", bearer.as_str())];
  pigeon.send_as(&headers, "POST", "/shadow", Some(body))
}

fn owners_read(customer: &Customer, pigeon: &Pigeon, route: &str) -> Value {
  let reply = customer.send("GET", &format!("/pigeons/{}{route}", pigeon.id), None);
  reply.expect_status(200).json()
}
