//! Kratos reports that someone allowed or stopped marketing mail, `POST /internal/consent`.
//!
//! The record is read with the test's own SQL, because no route shows it. Each test makes up an
//! account id of its own, since what is recorded depends on what the account chose before.

use rstest::rstest;
use serde_json::{Value, json};
use support::http::send;
use support::internal::{
  consent_record, granted_identity, hook_secret, new_identity, post_hook, post_hook_as,
  post_hook_with, terminator_secret,
};
use support::stack::address;
use support::{Customer, Timed, db, shared_customer, timed};

#[rstest]
fn a_grant_is_recorded(
  #[from(timed)] _timed: Timed,
  #[values("registration", "settings", "import")] source: &str,
) {
  let (identity, flow) = (new_identity(), new_identity());
  let before = database_time();

  let reply = post_hook(
    "consent",
    &json!({ "identity_id": identity, "granted": true, "source": source, "flow_id": flow }),
  );

  assert_eq!((reply.status, reply.text.as_str()), (200, "recorded"));
  let expected = json!([{
    "purpose": "marketing_emails",
    "kind": "granted",
    "source": source,
    "notice_version": published_notice(),
    "flow_id": flow,
    "org_id": null,
    "ip": null,
    "user_agent": null,
  }]);
  assert_eq!(consent_record(&identity), expected);
  assert!(
    recorded_since(&identity, &before),
    "the time is not the time of the call"
  );
}

/// Only a change is recorded. Someone who never allowed the mail has nothing to withdraw.
#[rstest]
fn only_a_change_of_mind_is_recorded(#[from(timed)] _timed: Timed) {
  let identity = new_identity();
  let steps = [
    (false, "registration", "unchanged"),
    (true, "settings", "recorded"),
    (true, "settings", "unchanged"),
    (true, "import", "unchanged"),
    (false, "settings", "recorded"),
    (false, "settings", "unchanged"),
    (true, "settings", "recorded"),
  ];

  for (step, (granted, source, answer)) in steps.into_iter().enumerate() {
    let body = json!({ "identity_id": identity, "granted": granted, "source": source });
    let reply = post_hook("consent", &body);
    assert_eq!(
      (reply.status, reply.text.as_str()),
      (200, answer),
      "step {step}"
    );
  }

  assert_eq!(kinds(&identity), ["granted", "withdrawn", "granted"]);
}

/// The version and the time are evidence, so what the caller says of them does not count.
#[rstest]
fn a_callers_own_version_and_time_are_not_recorded(#[from(timed)] _timed: Timed) {
  let identity = new_identity();
  let before = database_time();

  let reply = post_hook(
    "consent",
    &json!({
      "identity_id": identity,
      "granted": true,
      "source": "registration",
      "notice_version": "1999-01-01",
      "at": "1999-01-01T00:00:00Z",
    }),
  );

  assert_eq!((reply.status, reply.text.as_str()), (200, "recorded"));
  let record = consent_record(&identity);
  assert_eq!(record[0]["notice_version"], json!(published_notice()));
  assert!(
    recorded_since(&identity, &before),
    "the time is not the time of the call"
  );
}

/// The longest way to write an address and a browser's usual name for itself are kept whole.
#[rstest]
fn an_address_and_a_browser_are_kept(#[from(timed)] _timed: Timed) {
  let identity = new_identity();
  let ip = "2001:0db8:0000:0000:0000:ffff:192.168.100.200";
  let browser = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 \
    (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

  let body = json!({
    "identity_id": identity, "granted": true, "source": "settings",
    "ip": ip, "user_agent": browser,
  });
  post_hook("consent", &body).expect_status(200);

  let record = consent_record(&identity);
  assert_eq!(record[0]["ip"], json!(ip));
  assert_eq!(record[0]["user_agent"], json!(browser));
}

/// Two bytes a letter, with and without one byte before them, so that a cut can fall inside one.
#[rstest]
#[case("")]
#[case("x")]
fn an_overlong_address_and_browser_are_cut_short(
  #[from(timed)] _timed: Timed,
  #[case] start: &str,
) {
  let identity = new_identity();
  let long = format!("{start}{}", "é".repeat(5_000));

  let body = json!({
    "identity_id": identity, "granted": true, "source": "settings",
    "ip": long, "user_agent": long,
  });
  let reply = post_hook("consent", &body);

  assert_eq!((reply.status, reply.text.as_str()), (200, "recorded"));
  let record = consent_record(&identity);
  for column in ["ip", "user_agent"] {
    let kept = record[0][column].as_str().expect("a start of it is kept");
    assert!(
      kept.len() > 1 && kept.len() < long.len() && long.starts_with(kept),
      "{column} was not cut short"
    );
  }
}

#[rstest]
#[case::no_json("granted")]
#[case::nothing("")]
#[case::a_list("[]")]
#[case::no_account(r#"{"granted":false,"source":"settings"}"#)]
#[case::no_choice(r#"{"identity_id":"ID","source":"settings"}"#)]
#[case::no_source(r#"{"identity_id":"ID","granted":false}"#)]
#[case::an_account_that_is_no_id(r#"{"identity_id":"me","granted":false,"source":"settings"}"#)]
#[case::a_choice_as_text(r#"{"identity_id":"ID","granted":"false","source":"settings"}"#)]
#[case::a_choice_as_a_number(r#"{"identity_id":"ID","granted":0,"source":"settings"}"#)]
#[case::an_unknown_source(r#"{"identity_id":"ID","granted":false,"source":"newsletter"}"#)]
#[case::the_terms_gate(r#"{"identity_id":"ID","granted":false,"source":"gate"}"#)]
#[case::the_checkout(r#"{"identity_id":"ID","granted":false,"source":"checkout"}"#)]
#[case::a_flow_that_is_no_id(
  r#"{"identity_id":"ID","granted":false,"source":"settings","flow_id":"x"}"#
)]
fn a_body_that_is_no_choice_changes_nothing(#[from(timed)] _timed: Timed, #[case] body: &str) {
  let identity = granted_identity();
  let before = consent_record(&identity);

  let body = body.replace("ID", &identity);
  let reply = post_hook_with("consent", Some(&hook_secret()), &body);

  assert_eq!(reply.status, 400);
  assert_eq!(consent_record(&identity), before);
}

/// Who may not report a choice.
enum Stranger {
  NoSecret,
  EmptySecret,
  WrongSecret,
  /// A terminator, with the secret it looks keys up with.
  Terminator,
  /// The right secret, in the header a terminator uses.
  SecretAsBearer,
  /// The very person the choice is about, signed in.
  Themselves,
}

/// 403 and never 401, which would sign the dashboard out.
#[rstest]
#[case::no_secret(Stranger::NoSecret)]
#[case::an_empty_secret(Stranger::EmptySecret)]
#[case::a_wrong_secret(Stranger::WrongSecret)]
#[case::a_terminator(Stranger::Terminator)]
#[case::the_secret_as_a_bearer(Stranger::SecretAsBearer)]
#[case::the_person_themselves(Stranger::Themselves)]
fn a_stranger_cannot_report_a_choice(
  #[from(timed)] _timed: Timed,
  #[from(shared_customer)] customer: &Customer,
  #[case] stranger: Stranger,
) {
  let identity = match stranger {
    Stranger::Themselves => user_id(customer),
    _ => granted_identity(),
  };
  let before = consent_record(&identity);
  // The opposite of what is on record, so that a call let through would show.
  let granted = matches!(stranger, Stranger::Themselves);
  let choice = json!({ "identity_id": identity, "granted": granted, "source": "settings" });
  let body = choice.to_string();

  let reply = match stranger {
    Stranger::NoSecret => post_hook_with("consent", None, &body),
    Stranger::EmptySecret => post_hook_with("consent", Some(""), &body),
    Stranger::WrongSecret => post_hook_with("consent", Some("never-a-secret"), &body),
    Stranger::Terminator => post_hook_with("consent", Some(&terminator_secret()), &body),
    Stranger::SecretAsBearer => {
      let bearer = format!("Bearer {}", hook_secret());
      post_hook_as("consent", &[("Authorization", &bearer)], &body)
    }
    Stranger::Themselves => customer.send("POST", "/internal/consent", Some(&choice)),
  };

  assert_eq!(reply.status, 403);
  assert_eq!(consent_record(&identity), before);
}

#[rstest]
fn the_secret_is_checked_before_the_body(#[from(timed)] _timed: Timed) {
  let reply = post_hook_with("consent", Some("never-a-secret"), "granted");

  assert_eq!(reply.status, 403);
}

/// Accepting the terms is no consent to marketing mail, and a choice about the mail leaves the
/// terms accepted. Nor does it touch anyone else's record.
#[rstest]
fn a_choice_changes_nothing_but_itself(
  #[from(timed)] _timed: Timed,
  // Its own, because the shared customer's record has to stay without a choice.
  #[from(support::new_customer)] customer: Customer,
) {
  let identity = user_id(&customer);
  let neighbour = granted_identity();
  let others = consent_record(&neighbour);
  let terms = || {
    let reply = customer.send("GET", "/account/terms", None);
    reply.expect_status(200).json()
  };
  let accepted = terms();
  assert_eq!(accepted["accepted_version"], accepted["current_version"]);

  for (granted, answer) in [
    (false, "unchanged"),
    (true, "recorded"),
    (false, "recorded"),
  ] {
    let choice = json!({ "identity_id": identity, "granted": granted, "source": "settings" });
    let reply = post_hook("consent", &choice);
    assert_eq!((reply.status, reply.text.as_str()), (200, answer));
  }

  assert_eq!(terms(), accepted);
  assert_eq!(consent_record(&neighbour), others);
}

fn kinds(identity: &str) -> Vec<String> {
  let record = consent_record(identity);
  let rows = record.as_array().expect("the record is a list");
  rows
    .iter()
    .map(|row| row["kind"].as_str().expect("a kind is text").to_owned())
    .collect()
}

/// The date the public privacy page shows, which is the version of the notice.
fn published_notice() -> String {
  let page = address("TEST_DASHBOARD_URL") + "/privacy/";
  let page = send("GET", &page, &[], None).expect_status(200).text;
  let (_, after) = page
    .split_once("Last updated: ")
    .expect("the privacy page says when it was last updated");
  after.chars().take("2026-01-01".len()).collect()
}

fn user_id(customer: &Customer) -> String {
  let flock = customer.send("POST", "/flocks", Some(&json!({ "name": "Porch lights" })));
  let flock: Value = flock.expect_status(201).json();
  flock["user_id"]
    .as_str()
    .expect("a flock names its owner")
    .to_owned()
}

fn database_time() -> String {
  let row = db()
    .query_one("SELECT clock_timestamp()::text", &[])
    .expect("the database tells the time");
  row.get(0)
}

/// Whether all of this account's record was made between this time and now.
fn recorded_since(identity: &str, before: &str) -> bool {
  let row = db()
    .query_one(
      "SELECT bool_and(at BETWEEN $2::text::timestamptz AND clock_timestamp())
       FROM consent_events WHERE identity_id = $1::text::uuid",
      &[&identity, &before],
    )
    .expect("the consent record can be read");
  row.get::<_, Option<bool>>(0) == Some(true)
}
