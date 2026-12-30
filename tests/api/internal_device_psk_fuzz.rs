//! Rules for a terminator's key lookup, `GET /internal/device-psk/:pigeon_id`,
//! under that name and the older `coap-psk`.
//!
//! Each rule has a customer of its own, because it creates pigeons and the free plan stops at ten.

use proptest::prelude::*;
use rstest::rstest;
use serde_json::json;
use support::internal::{
  look_up_key, look_up_key_as, new_keyed_pigeon, terminator_secret, wrong_secret,
};
use support::{Customer, Timed, fuzz, new_customer, timed};

/// A wrong secret is refused, shows nothing and leaves the device its key.
#[rstest]
fn a_wrong_secret_never_finds_a_key(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[values("device-psk", "coap-psk")] name: &str,
) {
  let device = new_keyed_pigeon(&new_customer, "Coap");
  let right = terminator_secret();

  fuzz(&wrong_secret(), |wrong| {
    let bearer = wrong
      .secret(&right)
      .map(|secret| format!("Bearer {secret}"));
    let headers: Vec<_> = bearer
      .iter()
      .map(|bearer| ("Authorization", bearer.as_str()))
      .collect();
    let reply = look_up_key_as(name, &headers, &device.pigeon.id);
    let expected = if bearer.is_none() { 401 } else { 403 };
    prop_assert_eq!(reply.status, expected);
    prop_assert!(
      !device.is_shown_in(&reply.text),
      "the refusal shows a secret"
    );
    Ok(())
  });

  assert!(
    look_up_key(name, &device.pigeon.id)
      .expect_status(200)
      .json()["secret"]
      == json!(device.key),
    "the key changed"
  );
}

/// What is asked for in place of a device's id.
#[derive(Clone, Debug)]
enum WrongId {
  /// The device's own id with the character at this place exchanged for another.
  OneCharacterOff(prop::sample::Index),
  Text(String),
}

/// Whatever is asked for, an id that is not the device's is unknown and never finds its key.
#[rstest]
fn a_wrong_id_never_finds_a_key(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[values("device-psk", "coap-psk")] name: &str,
) {
  let device = new_keyed_pigeon(&new_customer, "Mqtt");
  let id = prop_oneof![
    2 => any::<prop::sample::Index>().prop_map(WrongId::OneCharacterOff),
    1 => "[0-9a-f]{64}".prop_map(WrongId::Text),
    1 => "[0-9a-f]{1,130}".prop_map(WrongId::Text),
    2 => prop::collection::vec(any::<char>(), 1..40)
      .prop_map(|text| WrongId::Text(String::from_iter(text))),
  ];

  fuzz(&id, |wrong| {
    let id = match wrong {
      WrongId::OneCharacterOff(place) => {
        let mut id = device.pigeon.id.clone().into_bytes();
        let place = place.index(id.len());
        id[place] = if id[place] == b'0' { b'1' } else { b'0' };
        String::from_utf8(id).expect("an id is plain ASCII")
      }
      WrongId::Text(text) => percent_encoded(&text),
    };
    let reply = look_up_key(name, &id);
    prop_assert!(
      matches!(reply.status, 400 | 404),
      "the lookup was answered with {}",
      reply.status
    );
    prop_assert!(
      !device.is_shown_in(&reply.text),
      "the refusal shows a secret"
    );
    Ok(())
  });
}

/// Any text as one segment of a path (RFC 3986, section 2.1).
fn percent_encoded(text: &str) -> String {
  let mut segment = String::with_capacity(text.len() * 3);
  for byte in text.bytes() {
    match byte {
      b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
        segment.push(char::from(byte));
      }
      _ => segment.push_str(&format!("%{byte:02X}")),
    }
  }
  segment
}
