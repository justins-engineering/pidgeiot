//! The helpers' own promises: they stay on this machine, and the short fuzz run never varies.
//! None of these needs the stack.

use std::cell::RefCell;

use rstest::rstest;
use serde_json::{Value, json};
use support::db::config;
use support::fuzz::{run, settings};
use support::http::send;
use support::stack::{refuse_unless_local, variable};
use support::{Timed, timed};

use crate::device_shadow_fuzz::{json_object, same};

#[rstest]
#[case("http://localhost:1/")]
#[case("http://127.0.0.1:1")]
#[case("http://[::1]:1")]
fn an_address_on_this_machine_is_taken(#[from(timed)] _timed: Timed, #[case] address: &str) {
  refuse_unless_local("TEST_EXAMPLE_URL", address);
}

#[rstest]
#[case::another_host("http://example.invalid/")]
#[case::a_local_looking_start("http://127.0.0.1.example.invalid/")]
#[case::a_local_looking_user("http://localhost@example.invalid/")]
#[case::another_address_of_the_same_network("http://127.0.0.2/")]
#[case::no_host("/flocks")]
#[should_panic(expected = "TEST_EXAMPLE_URL is not on this machine")]
fn an_address_elsewhere_is_refused(#[from(timed)] _timed: Timed, #[case] address: &str) {
  refuse_unless_local("TEST_EXAMPLE_URL", address);
}

#[rstest]
#[should_panic(expected = "the address of a request is not on this machine")]
fn a_request_elsewhere_is_never_sent(#[from(timed)] _timed: Timed) {
  send("GET", "http://example.invalid/", &[], None);
}

#[rstest]
fn a_database_on_this_machine_is_taken(#[from(timed)] _timed: Timed) {
  config("TEST_EXAMPLE_URL", "postgres://someone@127.0.0.1:1/some");
}

#[rstest]
#[case::another_host("postgres://someone@example.invalid/some")]
#[case::a_second_host("postgres://someone@localhost,example.invalid/some")]
#[case::a_host_in_the_query("postgres://someone@localhost/some?host=example.invalid")]
#[case::an_address_in_the_query("postgres://someone@localhost/some?hostaddr=192.0.2.1")]
#[case::no_host("postgres:///some")]
#[should_panic(expected = "TEST_EXAMPLE_URL is not on this machine")]
fn a_database_elsewhere_is_refused(#[from(timed)] _timed: Timed, #[case] address: &str) {
  config("TEST_EXAMPLE_URL", address);
}

#[rstest]
#[should_panic(expected = "TEST_NEVER_SET is not set: run scripts/test up")]
fn a_missing_variable_is_named(#[from(timed)] _timed: Timed) {
  variable("TEST_NEVER_SET");
}

#[rstest]
fn two_short_runs_send_the_same_64_inputs(#[from(timed)] _timed: Timed) {
  let inputs = || {
    let seen = RefCell::new(Vec::new());
    run(settings(None, None), &json_object(), |input| {
      seen.borrow_mut().push(input.to_string());
      Ok(())
    });
    seen.into_inner()
  };

  let first = inputs();

  assert_eq!(first.len(), 64);
  assert_eq!(first, inputs());
}

#[rstest]
#[case(json!(5.0), json!(5), true)]
#[case(json!(-0.0), json!(0), true)]
#[case(json!({ "a": [1.5, { "b": 2 }] }), json!({ "a": [1.5, { "b": 2.0 }] }), true)]
#[case(json!(9007199254740992i64), json!(9007199254740993i64), false)]
#[case(json!(0.1), json!(0.2), false)]
#[case(json!({ "a": null }), json!({}), false)]
#[case(json!({ "a": 1 }), json!({ "b": 1 }), false)]
#[case(json!([1, 2]), json!([2, 1]), false)]
#[case(json!("5"), json!(5), false)]
#[case(json!(false), json!(null), false)]
fn json_is_compared_by_value(
  #[from(timed)] _timed: Timed,
  #[case] left: Value,
  #[case] right: Value,
  #[case] equal: bool,
) {
  assert_eq!(same(&left, &right), equal);
}
