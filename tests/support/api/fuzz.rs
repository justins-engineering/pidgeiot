//! Runs one rule over many generated inputs, and makes and compares the JSON in them.

use proptest::prelude::*;
use proptest::test_runner::{Config, RngAlgorithm, RngSeed, TestCaseResult, TestError, TestRunner};
use serde_json::{Map, Number, Value};

/// The largest whole number JavaScript, and so the backend, holds exactly together with all below.
pub const LARGEST_WHOLE: i64 = 1 << 53;

/// Checks a rule with the number of inputs and the seed the run asks for.
///
/// `TEST_FUZZ_CASES` and `TEST_FUZZ_SEED` set them. With neither set, every run sends the same 64
/// inputs. Inputs go one at a time, and a failing one is cut down before it is printed.
pub fn fuzz<S: Strategy>(strategy: &S, rule: impl Fn(S::Value) -> TestCaseResult) {
  let cases = std::env::var("TEST_FUZZ_CASES").ok();
  let seed = std::env::var("TEST_FUZZ_SEED").ok();
  run(settings(cases.as_deref(), seed.as_deref()), strategy, rule);
}

/// Turns the two variables into proptest's settings.
pub fn settings(cases: Option<&str>, seed: Option<&str>) -> Config {
  let cases = cases.map_or(64, |text| {
    text
      .parse()
      .expect("TEST_FUZZ_CASES must be a whole number")
  });
  assert!(cases > 0, "TEST_FUZZ_CASES is 0, which would check nothing");
  let rng_seed = match seed {
    None => RngSeed::Fixed(20261229),
    Some("random") => RngSeed::Random,
    Some(text) => RngSeed::Fixed(
      text
        .parse()
        .expect("TEST_FUZZ_SEED must be a whole number or `random`"),
    ),
  };
  Config {
    cases,
    rng_seed,
    // Set here because proptest's own defaults read the environment.
    rng_algorithm: RngAlgorithm::default(),
    failure_persistence: None,
    max_shrink_iters: 500,
    ..Config::default()
  }
}

/// Checks a rule with the given settings.
pub fn run<S: Strategy>(config: Config, strategy: &S, rule: impl Fn(S::Value) -> TestCaseResult) {
  match TestRunner::new(config).run(strategy, rule) {
    Ok(()) => {}
    Err(TestError::Fail(reason, input)) => {
      panic!("the rule is broken: {reason}\nthe smallest input that breaks it: {input:#?}")
    }
    Err(TestError::Abort(reason)) => panic!("the rule was given up on: {reason}"),
  }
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

/// The same JSON with every NUL character taken out of its text and its keys, for a rule whose input
/// must be accepted: the backend refuses the character, and has tests of its own for that.
pub fn without_nul(value: Value) -> Value {
  let clean = |text: String| text.replace('\0', "");
  match value {
    Value::String(text) => clean(text).into(),
    Value::Array(items) => items.into_iter().map(without_nul).collect(),
    Value::Object(entries) => {
      let entries = entries.into_iter();
      object(entries.map(|(k, v)| (clean(k), without_nul(v))).collect())
    }
    other => other,
  }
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
