//! Kratos reports a new account, `POST /internal/signup`.
//!
//! The test stack sends no digest of new accounts, so a report is taken and nothing is queued. The
//! queue is read with the test's own SQL, because no route shows it.

use rstest::rstest;
use serde_json::json;
use support::internal::{
  hook_secret, new_identity, post_hook, post_hook_as, post_hook_with, queued_sign_ups,
  terminator_secret,
};
use support::{Customer, Timed, shared_customer, timed};

/// An odd address is not refused either. Kratos may report an account twice.
#[rstest]
#[case::an_address("porch@example.com")]
#[case::nothing("")]
#[case::no_domain("porch-light")]
#[case::two_domains("porch@example.com@example.org")]
#[case::other_letters("véranda@例え.example")]
fn a_new_account_is_ignored_where_no_digest_is_sent(
  #[from(timed)] _timed: Timed,
  #[case] email: &str,
) {
  let identity = new_identity();

  for time in ["first", "second"] {
    let reply = post_hook(
      "signup",
      &json!({ "identity_id": identity, "email": email }),
    );
    assert_eq!(
      (reply.status, reply.text.as_str()),
      (200, "ignored"),
      "the {time} report"
    );
  }

  assert_eq!(queued_sign_ups(&identity), 0);
}

#[rstest]
#[case::no_json("porch@example.com")]
#[case::nothing("")]
#[case::a_list("[]")]
#[case::no_account(r#"{"email":"porch@example.com"}"#)]
#[case::no_address(r#"{"identity_id":"ID"}"#)]
#[case::an_account_that_is_no_id(r#"{"identity_id":"me","email":"porch@example.com"}"#)]
#[case::an_address_that_is_a_number(r#"{"identity_id":"ID","email":5}"#)]
#[case::an_address_that_is_null(r#"{"identity_id":"ID","email":null}"#)]
fn a_body_that_is_no_account_is_a_bad_request(#[from(timed)] _timed: Timed, #[case] body: &str) {
  let identity = new_identity();

  let body = body.replace("ID", &identity);
  let reply = post_hook_with("signup", Some(&hook_secret()), &body);

  assert_eq!(reply.status, 400);
  assert_eq!(queued_sign_ups(&identity), 0);
}

/// Who may not report an account.
enum Stranger {
  NoSecret,
  EmptySecret,
  WrongSecret,
  /// A terminator, with the secret it looks keys up with.
  Terminator,
  /// The right secret, in the header a terminator uses.
  SecretAsBearer,
  /// A customer, signed in.
  Customer,
}

/// 403 and never 401, which would sign the dashboard out.
#[rstest]
#[case::no_secret(Stranger::NoSecret)]
#[case::an_empty_secret(Stranger::EmptySecret)]
#[case::a_wrong_secret(Stranger::WrongSecret)]
#[case::a_terminator(Stranger::Terminator)]
#[case::the_secret_as_a_bearer(Stranger::SecretAsBearer)]
#[case::a_customer(Stranger::Customer)]
fn a_stranger_cannot_report_an_account(
  #[from(timed)] _timed: Timed,
  #[from(shared_customer)] customer: &Customer,
  #[case] stranger: Stranger,
) {
  let identity = new_identity();
  let account = json!({ "identity_id": identity, "email": "porch@example.com" });
  let body = account.to_string();

  let reply = match stranger {
    Stranger::NoSecret => post_hook_with("signup", None, &body),
    Stranger::EmptySecret => post_hook_with("signup", Some(""), &body),
    Stranger::WrongSecret => post_hook_with("signup", Some("never-a-secret"), &body),
    Stranger::Terminator => post_hook_with("signup", Some(&terminator_secret()), &body),
    Stranger::SecretAsBearer => {
      let bearer = format!("Bearer {}", hook_secret());
      post_hook_as("signup", &[("Authorization", &bearer)], &body)
    }
    Stranger::Customer => customer.send("POST", "/internal/signup", Some(&account)),
  };

  assert_eq!(reply.status, 403);
  assert_eq!(queued_sign_ups(&identity), 0);
}

#[rstest]
fn the_secret_is_checked_before_the_body(#[from(timed)] _timed: Timed) {
  let reply = post_hook_with("signup", Some("never-a-secret"), "porch@example.com");

  assert_eq!(reply.status, 403);
}
