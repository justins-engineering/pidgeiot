//! The device's shadow, both ways.

use rstest::rstest;
use serde_json::{Value, json};
use support::{Customer, Timed, new_customer, new_pigeon, timed};

/// A customer of its own, because it creates a pigeon and the free plan stops at ten.
#[rstest]
fn a_shadow_the_owner_sends_reaches_the_device(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let pigeon = new_pigeon(&new_customer);

  let sent = new_customer.send(
    "PUT",
    &format!("/pigeons/{}/shadow", pigeon.id),
    Some(&json!({ "target_config": { "brightness": 40 } })),
  );
  assert_eq!(sent.status, 200);

  let read = pigeon.send("GET", "/shadow", None);
  assert_eq!(read.status, 200);
  // The config comes back as JSON text inside the JSON, so it is parsed a second time.
  let shadow = read.json();
  let target = shadow["target_config"]
    .as_str()
    .expect("target_config is text");
  let target: Value = serde_json::from_str(target).expect("target_config holds JSON");
  assert_eq!(target, json!({ "brightness": 40 }));
}
