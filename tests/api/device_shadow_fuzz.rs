//! Rules for the route a device reports its shadow to, `POST /device/pigeons/:id/shadow`.
//!
//! Each rule has a customer of its own, because it creates pigeons and the free plan stops at ten.

use std::cell::Cell;
use std::io::Write;
use std::ops::Range;

use proptest::prelude::*;
use rstest::rstest;
use serde_json::{Map, Number, Value, json};
use support::{Customer, Pigeon, Timed, fuzz, new_customer, new_pigeon, timed};

/// The largest whole number JavaScript, and so the backend, holds exactly together with all below.
const LARGEST_WHOLE: i64 = 1 << 53;

/// Versions as small as a real device's, which the backend has no reason to refuse.
const SMALL_VERSIONS: Range<i64> = 0..1000;

/// Never a 5xx, a report with a small version is accepted, and what was accepted reads back as it
/// was sent.
#[rstest]
fn a_reported_config_reads_back_as_sent(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let pigeon = new_pigeon(&new_customer);
  let sent = Cell::new(0);
  let accepted = Cell::new(0);

  fuzz(&(json_object(), version()), |(config, version)| {
    sent.set(sent.get() + 1);
    let report = json!({ "current_config": config, "current_version": version });
    let reply = pigeon.send("POST", "/shadow", Some(&report));
    match reply.status {
      200..=299 => accepted.set(accepted.get() + 1),
      429 => prop_assert!(false, "the rate limiter answered, so nothing was checked"),
      // The documentation names no largest version, so only a large one may be called invalid.
      400 | 422 if !SMALL_VERSIONS.contains(&version) => return Ok(()),
      status => prop_assert!(false, "the report was answered with {status}"),
    }

    let shadow = read_shadow(&pigeon)?;
    let Some(kept) = shadow["current_config"]
      .as_str()
      .and_then(|text| serde_json::from_str::<Value>(text).ok())
    else {
      return Err(TestCaseError::fail("current_config is not JSON text"));
    };
    prop_assert!(same(&kept, &config), "the config reads back as {kept}");
    let kept = &shadow["current_version"];
    prop_assert!(
      same(kept, &json!(version)),
      "the version reads back as {kept}"
    );
    Ok(())
  });

  // Written straight to stderr, since the test runner hides what a passing test prints.
  let (sent, accepted) = (sent.get(), accepted.get());
  writeln!(
    std::io::stderr(),
    "{accepted} of {sent} reports were accepted and read back"
  )
  .expect("stderr is open");
  assert!(
    accepted > 0,
    "every report was refused, so nothing was read back"
  );
}

/// A token that is not this pigeon's is refused, and the refused report changes nothing.
#[rstest]
fn a_report_with_a_wrong_token_changes_nothing(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let pigeon = new_pigeon(&new_customer);
  let neighbour = new_pigeon(&new_customer);
  let own_report = json!({ "current_config": { "brightness": 40 }, "current_version": 1 });

  let input = (wrong_token(), json_object(), version());
  fuzz(&input, |(wrong, config, version)| {
    // Every input starts from the same state, so one that got through cannot fail those after it.
    let own = pigeon.send("POST", "/shadow", Some(&own_report));
    prop_assert_eq!(own.status, 200, "the status of the device's own report");
    let before = read_shadow(&pigeon)?;
    prop_assert_eq!(&before["current_config"], r#"{"brightness":40}"#);

    let token = wrong.token(&pigeon, &neighbour);
    let report = json!({ "current_config": config, "current_version": version });
    let reply = pigeon.send_with_token(token.as_deref(), "POST", "/shadow", Some(&report));
    prop_assert!(
      matches!(reply.status, 401 | 403),
      "the report was answered with {}",
      reply.status
    );

    let after = read_shadow(&pigeon)?;
    prop_assert!(
      after == before,
      "the shadow changed from {before} to {after}"
    );
    Ok(())
  });
}

/// The shadow as the device reads it, in raw JSON.
fn read_shadow(pigeon: &Pigeon) -> Result<Value, TestCaseError> {
  let reply = pigeon.send("GET", "/shadow", None);
  prop_assert_eq!(reply.status, 200, "the status of the device's own read");
  Ok(reply.json())
}

/// A request's token, by how it is wrong. It holds no token, so a failing input can be printed.
#[derive(Clone, Debug)]
enum WrongToken {
  /// No `Authorization` header at all.
  Missing,
  /// The valid token of another pigeon of the same customer.
  Neighbours,
  /// This pigeon's token with the character at this place exchanged for another.
  OneCharacterOff(prop::sample::Index),
  /// Text that never was a token.
  MadeUp(String),
}

impl WrongToken {
  fn token(&self, pigeon: &Pigeon, neighbour: &Pigeon) -> Option<String> {
    match self {
      Self::Missing => None,
      Self::Neighbours => Some(neighbour.token.clone()),
      Self::OneCharacterOff(place) => {
        let mut token = pigeon.token.clone().into_bytes();
        let place = place.index(token.len());
        token[place] = if token[place] == b'A' { b'B' } else { b'A' };
        Some(String::from_utf8(token).expect("a token is plain ASCII"))
      }
      Self::MadeUp(text) => Some(text.clone()),
    }
  }
}

fn wrong_token() -> impl Strategy<Value = WrongToken> {
  prop_oneof![
    1 => Just(WrongToken::Missing),
    1 => Just(WrongToken::Neighbours),
    3 => any::<prop::sample::Index>().prop_map(WrongToken::OneCharacterOff),
    3 => "[!-~]{1,120}".prop_map(WrongToken::MadeUp),
  ]
}

/// A reported version. Few are large, because a refused report leaves its config unchecked.
fn version() -> impl Strategy<Value = i64> {
  prop_oneof![7 => SMALL_VERSIONS, 1 => -LARGEST_WHOLE..=LARGEST_WHOLE]
}

/// Whole numbers the backend can hold exactly. Half are small.
fn whole_number() -> impl Strategy<Value = i64> {
  prop_oneof![0..1000i64, -LARGEST_WHOLE..=LARGEST_WHOLE]
}

/// Numbers with a fraction, of 15 significant digits at most: a double holds those exactly enough
/// to be written back as they were. Some come out whole, such as 5.0.
fn decimal() -> impl Strategy<Value = f64> {
  const FIFTEEN_DIGITS: i64 = 999_999_999_999_999;
  let written = (-FIFTEEN_DIGITS..=FIFTEEN_DIGITS, -30..=0i32).prop_map(|(digits, exponent)| {
    format!("{digits}e{exponent}")
      .parse()
      .expect("digits and an exponent are a number")
  });
  prop_oneof![8 => written, 1 => (-1000..1000i32).prop_map(f64::from), 1 => Just(-0.0)]
}

/// Text of any characters, control characters included.
fn text() -> impl Strategy<Value = String> {
  prop::collection::vec(any::<char>(), 0..12).prop_map(String::from_iter)
}

/// Any JSON object, nested a few levels deep.
pub fn json_object() -> impl Strategy<Value = Value> {
  let leaf = prop_oneof![
    Just(Value::Null),
    any::<bool>().prop_map(Value::from),
    whole_number().prop_map(Value::from),
    decimal().prop_map(|number| Number::from_f64(number).expect("a finite number").into()),
    text().prop_map(Value::from),
  ];
  let value = leaf.prop_recursive(3, 24, 4, |inner| {
    prop_oneof![
      prop::collection::vec(inner.clone(), 0..4).prop_map(Value::from),
      prop::collection::vec((text(), inner), 0..4).prop_map(object),
    ]
  });
  prop::collection::vec((text(), value), 0..5).prop_map(object)
}

fn object(entries: Vec<(String, Value)>) -> Value {
  Value::Object(Map::from_iter(entries))
}

/// Equal JSON, with numbers compared by value: 5.0 is 5, and -0.0 is 0.
pub fn same(left: &Value, right: &Value) -> bool {
  match (left, right) {
    (Value::Number(left), Value::Number(right)) => match (left.as_i64(), right.as_i64()) {
      (Some(left), Some(right)) => left == right,
      _ => left.as_f64() == right.as_f64(),
    },
    (Value::Array(left), Value::Array(right)) => {
      left.len() == right.len() && left.iter().zip(right).all(|(l, r)| same(l, r))
    }
    (Value::Object(left), Value::Object(right)) => {
      left.len() == right.len()
        && left
          .iter()
          .all(|(key, value)| right.get(key).is_some_and(|other| same(value, other)))
    }
    _ => left == right,
  }
}
