//! What a visitor or Kratos sends without an account is a 400 if it holds a NUL character, and
//! nothing of it is stored.
//!
//! No route shows these records, so they are read with the test's own SQL.

use rstest::rstest;
use support::http::{Reply, send_bytes, send_text};
use support::internal::{
  consent_record, granted_identity, hook_secret, new_identity, post_hook_with,
};
use support::nul::{IN_JSON, refuses, refuses_and_keeps};
use support::stack::api;
use support::{Timed, db, timed};

/// `EMAIL` stands for an address of the test's own, which its enquiries are counted by.
#[rstest]
#[case::name(
  r#"{"name":"Ada␀","email":"EMAIL","message":"Do you ship to Ghent?","elapsed_ms":9000}"#
)]
#[case::company(
  r#"{"name":"Ada","email":"EMAIL","company":"Porch␀","message":"Do you ship to Ghent?",
    "elapsed_ms":9000}"#
)]
#[case::message(
  r#"{"name":"Ada","email":"EMAIL","message":"Do you ship␀ to Ghent?","elapsed_ms":9000}"#
)]
fn an_enquiry_is_refused_and_not_stored(#[from(timed)] _timed: Timed, #[case] body: &str) {
  let email = format!("visitor-{}@example.com", new_identity());

  refuses_and_keeps(
    &body.replace("EMAIL", &email),
    IN_JSON,
    202,
    |body| post("/contact", body),
    || {
      count(
        "SELECT count(*) FROM contact_submissions WHERE email = $1",
        &email,
      )
    },
  );
}

/// The site mails feedback and stores none, so there is nothing to read afterwards.
#[rstest]
#[case::message(r#"{"message":"The editor loses my edits.␀"}"#)]
#[case::address(r#"{"message":"It loses my edits.","contact_email":"ada␀@example.com"}"#)]
#[case::page(r#"{"message":"It loses my edits.","page_context":"/flocks␀"}"#)]
#[case::diagnostics(r#"{"message":"It loses my edits.","diagnostics":"GET /flocks 500␀"}"#)]
fn feedback_is_refused(#[from(timed)] _timed: Timed, #[case] body: &str) {
  refuses(body, IN_JSON, 202, |body| post("/feedback", body));
}

/// The two ways a report comes in.
#[derive(Clone, Copy)]
enum Report {
  /// By itself, as `text/plain`.
  Automatic,
  /// Inside a visitor's note about it, as `application/json`.
  WithANote,
}

/// `WORDS` stand for words of the test's own, which its reports are found by.
#[rstest]
#[case::message(r#""message":"WORDS␀","location":"src/porch.rs:4:2","route":"/flocks""#)]
#[case::location(r#""message":"WORDS","location":"src/porch.rs␀:4:2","route":"/flocks""#)]
#[case::route(r#""message":"WORDS","location":"src/porch.rs:4:2","route":"/flocks␀""#)]
#[case::stack(
  r#""message":"WORDS","location":"src/porch.rs:4:2","route":"/flocks","stack":"at porch␀""#
)]
#[case::browser(
  r#""message":"WORDS","location":"src/porch.rs:4:2","route":"/flocks","user_agent":"Porch␀/1""#
)]
fn an_error_report_is_refused_and_not_stored(
  #[from(timed)] _timed: Timed,
  #[values(Report::Automatic, Report::WithANote)] way: Report,
  #[case] fields: &str,
) {
  let words = words();
  let report = report(&fields.replace("WORDS", &words), "GET /flocks");
  let body = match way {
    Report::Automatic => report,
    Report::WithANote => format!(r#"{{"note":"I opened a flock.","report":{report}}}"#),
  };

  refuses_and_keeps(
    &body,
    IN_JSON,
    202,
    |body| match way {
      Report::Automatic => post_as_text("/errors", body),
      Report::WithANote => post("/errors", body),
    },
    || stored_reports(&words),
  );
}

#[rstest]
#[case::in_the_note("I opened a flock.␀", "GET /flocks")]
#[case::in_a_step_before_the_error("I opened a flock.", "GET /flocks␀")]
fn a_note_about_an_error_is_refused_and_not_stored(
  #[from(timed)] _timed: Timed,
  #[case] note: &str,
  #[case] step: &str,
) {
  let words = words();
  let report = report(&format!(r#""message":"{words}","route":"/flocks""#), step);

  refuses_and_keeps(
    &format!(r#"{{"note":"{note}","report":{report}}}"#),
    IN_JSON,
    202,
    |body| post("/errors", body),
    || stored_reports(&words),
  );
}

#[rstest]
#[case::in_the_address(r#""ip":"192.0.2.1␀""#)]
#[case::in_the_browser(r#""user_agent":"Porch␀/1""#)]
fn a_choice_about_mail_is_refused_and_not_recorded(
  #[from(timed)] _timed: Timed,
  #[case] field: &str,
) {
  let identity = granted_identity();
  let body =
    format!(r#"{{"identity_id":"{identity}","granted":false,"source":"settings",{field}}}"#);

  refuses_and_keeps(
    &body,
    IN_JSON,
    200,
    |body| post_hook_with("consent", Some(&hook_secret()), body),
    || consent_record(&identity),
  );
}

/// The test stack queues no new account at all, so only the refusal can be told apart.
#[rstest]
fn a_new_account_is_refused(#[from(timed)] _timed: Timed) {
  let identity = new_identity();

  refuses(
    &format!(r#"{{"identity_id":"{identity}","email":"porch␀@example.com"}}"#),
    IN_JSON,
    200,
    |body| post_hook_with("signup", Some(&hook_secret()), body),
  );
}

fn post(route: &str, body: &str) -> Reply {
  send_text("POST", &api(route), &[], Some(body))
}

fn post_as_text(route: &str, body: &str) -> Reply {
  let headers = [("Content-Type", "text/plain;charset=UTF-8")];
  send_bytes("POST", &api(route), &headers, body.as_bytes())
}

/// An error report with these fields and this one step before the error.
fn report(fields: &str, step: &str) -> String {
  format!(
    r#"{{"kind":"rust_panic",{fields},"session_kind":"anonymous","occurred_at_ms":1798600000000,
      "breadcrumbs":[{{"age_ms":1200,"kind":"api","detail":"{step}"}}]}}"#
  )
}

/// Eight words no other test uses. They hold no digit and are short, because the backend blanks out
/// numbers and long runs of letters.
fn words() -> String {
  let id = new_identity().replace('-', "");
  let letters: Vec<_> = id
    .chars()
    .map(|digit| {
      let value = digit.to_digit(16).expect("an id is hex");
      char::from_digit(value + 16, 36).expect("a letter from g to v")
    })
    .collect();
  let words: Vec<String> = letters.chunks(4).map(String::from_iter).collect();
  words.join(" ")
}

/// How many reports hold these words, and how often their group says they came.
fn stored_reports(words: &str) -> (i64, i64) {
  (
    count(
      "SELECT count(*) FROM error_events WHERE strpos(message, $1) > 0",
      words,
    ),
    count(
      "SELECT coalesce(sum(occurrences), 0)::bigint FROM error_groups
       WHERE strpos(message, $1) > 0",
      words,
    ),
  )
}

fn count(query: &str, value: &str) -> i64 {
  let row = db().query_one(query, &[&value]);
  row.expect("the records can be counted").get(0)
}
