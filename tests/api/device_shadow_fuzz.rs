//! Rules for the route a device reports its shadow to, `POST /device/pigeons/:id/shadow`.
//!
//! Each rule has a customer of its own, because it creates pigeons and the free plan stops at ten.

use std::cell::Cell;
use std::io::Write;
use std::ops::Range;

use proptest::prelude::*;
use rstest::rstest;
use serde_json::{Value, json};
use support::fuzz::{LARGEST_WHOLE, json_object, same, without_nul};
use support::{Customer, Pigeon, Timed, fuzz, new_customer, new_pigeon, timed};

/// Versions a device can count up to in 32 bits, which the backend has no reason to refuse.
const REAL_VERSIONS: Range<i64> = 0..1 << 31;

/// Never a 5xx, a report with a real device's version is accepted, and what was accepted reads back
/// as it was sent.
#[rstest]
fn a_reported_config_reads_back_as_sent(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let pigeon = new_pigeon(&new_customer);
  let sent = Cell::new(0);
  let accepted = Cell::new(0);

  let input = (json_object().prop_map(without_nul), version());
  fuzz(&input, |(config, version)| {
    sent.set(sent.get() + 1);
    let report = json!({ "current_config": config, "current_version": version });
    let reply = pigeon.send("POST", "/shadow", Some(&report));
    match reply.status {
      200..=299 => accepted.set(accepted.get() + 1),
      429 => prop_assert!(false, "the rate limiter answered, so nothing was checked"),
      // The documentation names no largest version, so only one past 32 bits may be called invalid.
      400 | 422 if !REAL_VERSIONS.contains(&version) => return Ok(()),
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

/// A reported version. Few are past 32 bits, because a refused report leaves its config unchecked.
fn version() -> impl Strategy<Value = i64> {
  prop_oneof![5 => 0..1000i64, 2 => REAL_VERSIONS, 1 => -LARGEST_WHOLE..=LARGEST_WHOLE]
}
