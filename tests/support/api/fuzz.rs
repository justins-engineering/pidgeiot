//! Runs one rule over many generated inputs.

use proptest::strategy::Strategy;
use proptest::test_runner::{Config, RngAlgorithm, RngSeed, TestCaseResult, TestError, TestRunner};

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
