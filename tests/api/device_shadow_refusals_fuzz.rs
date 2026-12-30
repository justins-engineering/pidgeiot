//! Rules for what the device's shadow routes refuse, `GET` and `POST /device/pigeons/:id/shadow`.
//!
//! Each rule has a customer of its own, because it creates pigeons and the free plan stops at ten.

use proptest::prelude::*;
use rstest::rstest;
use serde_json::{Value, json};
use support::device::wrong_token;
use support::fuzz::json_object;
use support::{Customer, Pigeon, Timed, fuzz, new_customer, new_pigeon, timed};

/// A token that is not this pigeon's reads nothing. The report has the same rule beside its own.
#[rstest]
fn a_wrong_token_never_reads_the_shadow(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let pigeon = new_pigeon(&new_customer);
  let neighbour = new_pigeon(&new_customer);
  new_customer
    .send(
      "PUT",
      &format!("/pigeons/{}/shadow", pigeon.id),
      Some(&json!({ "target_config": { "secret_menu": "waffles" } })),
    )
    .expect_status(200);

  fuzz(&wrong_token(), |wrong| {
    let token = wrong.token(&pigeon, &neighbour);
    let reply = pigeon.send_with_token(token.as_deref(), "GET", "/shadow", None);
    prop_assert_eq!(reply.status, 401);
    prop_assert!(
      !reply.text.contains("waffles"),
      "the refusal shows the config"
    );
    Ok(())
  });

  let own = pigeon.send("GET", "/shadow", None);
  assert!(
    own.text.contains("waffles"),
    "the device's own read shows it"
  );
}

/// Whatever the body, one that is not a report is a 400 and changes nothing.
#[rstest]
fn a_body_that_is_no_report_changes_nothing(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let pigeon = new_pigeon(&new_customer);
  let report = json!({ "current_config": { "brightness": 40 }, "current_version": 1 });
  pigeon
    .send("POST", "/shadow", Some(&report))
    .expect_status(200);
  let before = read_shadow(&pigeon);
  let bearer = pigeon.bearer();

  fuzz(&no_report(), |body| {
    let headers = [("Authorization", bearer.as_str())];
    let reply = pigeon.send_as(&headers, "POST", "/shadow", Some(&body));
    prop_assert_eq!(reply.status, 400);
    let after = read_shadow(&pigeon);
    prop_assert!(
      after == before,
      "the shadow changed from {before} to {after}"
    );
    Ok(())
  });
}

fn read_shadow(pigeon: &Pigeon) -> Value {
  pigeon
    .send("GET", "/shadow", None)
    .expect_status(200)
    .json()
}

/// Bodies that lack a report's config or its version, or are not JSON at all. A config that is there
/// but is not an object is not among them.
fn no_report() -> impl Strategy<Value = String> {
  let no_number = prop_oneof![
    Just(Value::Null),
    any::<bool>().prop_map(Value::from),
    "[0-9a-z]{0,8}".prop_map(Value::from),
    json_object(),
  ];
  prop_oneof![
    // An opened object that never ends cannot be JSON, whatever follows.
    prop::collection::vec(any::<char>(), 0..40).prop_map(|text| {
      let mut body = String::from("{\"current_config\":");
      body.extend(text.into_iter().filter(|letter| *letter != '}'));
      body
    }),
    json_object().prop_map(|body| body.to_string()),
    json_object().prop_map(|config| json!({ "current_config": config }).to_string()),
    any::<i32>().prop_map(|version| json!({ "current_version": version }).to_string()),
    (json_object(), no_number).prop_map(|(config, version)| {
      json!({ "current_config": config, "current_version": version }).to_string()
    }),
  ]
}
