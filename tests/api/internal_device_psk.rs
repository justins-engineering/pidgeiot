//! A terminator looks up a device's pre-shared key, `GET /internal/device-psk/:pigeon_id`.
//!
//! The route has an older name, `coap-psk`, which deployed terminators still use. Every refusal is
//! tested under both.
//!
//! Each test that creates a pigeon has a customer of its own, because the free plan stops at ten.
//!
//! No message here may hold a key, a token or a secret, so they are compared with `assert!`.

use rstest::rstest;
use serde_json::json;
use support::http::send;
use support::internal::{
  KeyedPigeon, hook_secret, look_up_key, look_up_key_as, new_keyed_pigeon, terminator_secret,
};
use support::stack::api;
use support::{Customer, Timed, new_customer, new_pigeon, timed};

/// Under the route's two names alike, whichever transport the device was registered for.
#[rstest]
fn a_terminator_finds_the_key_and_the_token(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[values("Coap", "Mqtt")] transport: &str,
) {
  let device = new_keyed_pigeon(&new_customer, transport);
  let bearer = format!("Bearer {}", terminator_secret());

  for name in ["device-psk", "coap-psk"] {
    let address = api(&format!("/internal/{name}/{}", device.pigeon.id));
    let reply = send("GET", &address, &[("Authorization", &bearer)], None);

    assert_eq!(reply.status, 200, "{name}");
    let answered = reply.json();
    let fields = answered.as_object().expect("the answer is an object");
    let mut names: Vec<_> = fields.keys().map(String::as_str).collect();
    names.sort_unstable();
    assert_eq!(names, ["identity", "secret", "token"], "{name}");
    assert_eq!(answered["identity"], json!(device.pigeon.id), "{name}");
    assert!(
      answered["secret"] == json!(device.key),
      "{name}: the key is not the one the owner was shown"
    );
    assert!(
      answered["token"] == json!(device.pigeon.token),
      "{name}: the token is not the one the owner was shown"
    );
  }
}

#[rstest]
fn each_device_has_a_key_of_its_own(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let one = new_keyed_pigeon(&new_customer, "Coap");
  let other = new_keyed_pigeon(&new_customer, "Coap");

  assert!(one.key != other.key, "two devices have the same key");
  assert!(finds(&one), "the first device's own key and token");
  assert!(finds(&other), "the second device's own key and token");
}

#[rstest]
fn a_device_over_https_has_no_key(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[values("device-psk", "coap-psk")] name: &str,
) {
  let pigeon = new_pigeon(&new_customer);

  let reply = look_up_key(name, &pigeon.id);

  assert_eq!(reply.status, 404);
  assert!(
    !reply.text.contains(&pigeon.token),
    "the refusal shows the token"
  );
}

#[rstest]
fn a_deleted_device_is_no_longer_found(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[values("device-psk", "coap-psk")] name: &str,
) {
  let device = new_keyed_pigeon(&new_customer, "Coap");
  assert!(finds(&device), "the key before");
  new_customer
    .send("DELETE", &format!("/pigeons/{}", device.pigeon.id), None)
    .expect_status(200);

  let reply = look_up_key(name, &device.pigeon.id);

  assert_eq!(reply.status, 404);
  assert!(
    !device.is_shown_in(&reply.text),
    "the refusal shows a secret"
  );
}

#[rstest]
#[case::a_name("porch-light")]
#[case::too_short("0123abcd")]
#[case::an_id_never_given_out("0000000000000000000000000000000000000000000000000000000000000000")]
#[case::an_id_of_another_kind("c84932d0-160e-4007-bd72-0235d74a8033")]
fn an_id_no_pigeon_can_have_is_a_bad_request(
  #[from(timed)] _timed: Timed,
  #[case] id: &str,
  #[values("device-psk", "coap-psk")] name: &str,
) {
  assert_eq!(look_up_key(name, id).status, 400);
}

/// Who may not look a key up.
enum Stranger {
  Nobody,
  WrongSecret,
  /// Kratos, with the secret of its own hooks.
  Kratos,
  /// The device itself, with its own token.
  Device,
  /// The customer who owns the device, signed in.
  Owner,
  AnotherCustomer,
}

/// 401 where the bearer is missing and 403 where it is wrong.
#[rstest]
#[case::nobody(Stranger::Nobody, 401)]
#[case::a_wrong_secret(Stranger::WrongSecret, 403)]
#[case::kratos(Stranger::Kratos, 403)]
#[case::the_device(Stranger::Device, 403)]
#[case::the_owner(Stranger::Owner, 401)]
#[case::another_customer(Stranger::AnotherCustomer, 401)]
fn a_stranger_cannot_look_a_key_up(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[from(support::shared_customer)] other: &Customer,
  #[case] stranger: Stranger,
  #[case] status: u16,
  #[values("device-psk", "coap-psk")] name: &str,
) {
  let device = new_keyed_pigeon(&new_customer, "Mqtt");
  let id = &device.pigeon.id;
  let with =
    |bearer: &str| look_up_key_as(name, &[("Authorization", &format!("Bearer {bearer}"))], id);
  let route = format!("/internal/{name}/{id}");

  let reply = match stranger {
    Stranger::Nobody => look_up_key_as(name, &[], id),
    Stranger::WrongSecret => with("never-a-secret"),
    Stranger::Kratos => with(&hook_secret()),
    Stranger::Device => with(&device.pigeon.token),
    Stranger::Owner => new_customer.send("GET", &route, None),
    Stranger::AnotherCustomer => other.send("GET", &route, None),
  };

  assert_eq!(reply.status, status);
  assert!(
    !device.is_shown_in(&reply.text),
    "the refusal shows a secret"
  );
  assert!(finds(&device), "the key and the token are as they were");
}

/// The right secret is half the gate. In production the edge writes this header over whatever a
/// caller sends. The local stack has no edge and lets the test say where it calls from.
#[rstest]
#[case::the_terminator("127.0.0.1", 200)]
#[case::the_terminator_over_ipv6("::1", 200)]
#[case::somewhere_else("203.0.113.9", 403)]
#[case::somewhere_else_over_ipv6("2001:db8::9", 403)]
fn the_secret_works_only_from_the_terminators_address(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] caller: &str,
  #[case] status: u16,
  #[values("device-psk", "coap-psk")] name: &str,
) {
  let device = new_keyed_pigeon(&new_customer, "Coap");
  let bearer = format!("Bearer {}", terminator_secret());
  let headers = [
    ("Authorization", bearer.as_str()),
    ("CF-Connecting-IP", caller),
  ];

  let reply = look_up_key_as(name, &headers, &device.pigeon.id);

  assert_eq!(reply.status, status);
  assert_eq!(
    device.is_shown_in(&reply.text),
    status == 200,
    "shows the key"
  );
}

/// Whether the right secret finds this device's own key and token.
fn finds(device: &KeyedPigeon) -> bool {
  let found = look_up_key("device-psk", &device.pigeon.id)
    .expect_status(200)
    .json();
  found["identity"] == json!(device.pigeon.id)
    && found["secret"] == json!(device.key)
    && found["token"] == json!(device.pigeon.token)
}
