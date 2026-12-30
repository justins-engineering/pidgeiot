//! The note a person adds on the crash screen, and taking one's notes back.

use rstest::rstest;
use serde_json::{Value, json};
use support::db::db;
use support::forms::{JSON, TEXT, new_words, post_form, report, stored_report, stored_reports};
use support::http::{send, send_bytes};
use support::internal::new_identity;
use support::stack::api;
use support::{Customer, Timed, new_customer, shared_customer, timed};

const NOTE: &str = "I opened a flock.";

/// The note joins the report the browser has already sent: both have the same id and one group.
#[rstest]
#[case::signed_in(true)]
#[case::signed_out(false)]
fn a_note_is_stored_with_the_account_of_the_session(
  #[from(timed)] _timed: Timed,
  shared_customer: &Customer,
  #[case] signed_in: bool,
) {
  let (words, event) = (new_words(), new_identity());
  let mut crash = report(&words);
  crash["client_event_id"] = json!(event);
  let from = signed_in.then_some(shared_customer);
  post_form(from, "/errors", TEXT, &crash.to_string()).expect_status(202);

  let body = json!({ "note": NOTE, "report": crash }).to_string();
  let reply = post_form(from, "/errors", JSON, &body);

  assert_eq!(reply.status, 202);
  assert_eq!(reply.json(), json!({}));
  let account = signed_in.then(|| shared_customer.account_id());
  let stored = stored_reports(&words);
  let seen: Vec<_> = stored
    .iter()
    .map(|one| json!([one["note"], one["user_id"], one["client_event_id"]]))
    .collect();
  assert_eq!(
    seen,
    [json!([null, null, event]), json!([NOTE, account, event])]
  );
  assert_eq!(stored[0]["group"], stored[1]["group"]);
  assert_eq!(stored[1]["group"]["occurrences"], 2);
}

/// The document does not say whether a body that names an account is refused, only that it is never
/// believed. So it is refused and not stored, or stored with the account of the session.
#[rstest]
#[case::beside_the_note(false)]
#[case::in_the_report(true)]
fn an_account_the_body_names_is_not_believed(
  #[from(timed)] _timed: Timed,
  shared_customer: &Customer,
  #[case] in_the_report: bool,
) {
  for from in [None, Some(shared_customer)] {
    let words = new_words();
    let mut body = json!({ "note": NOTE, "report": report(&words) });
    let place = if in_the_report {
      &mut body["report"]
    } else {
      &mut body
    };
    place["user_id"] = json!(new_identity());

    let reply = post_form(from, "/errors", JSON, &body.to_string());

    let stored = stored_reports(&words);
    let accounts: Vec<_> = stored.iter().map(|one| one["user_id"].clone()).collect();
    let account = json!(from.map(Customer::account_id));
    match reply.status {
      400 => assert_eq!(accounts, [] as [Value; 0], "a refused claim"),
      status => assert_eq!((status, accounts), (202, vec![account])),
    }
  }
}

/// A 401 would sign the dashboard out in the middle of a note.
#[rstest]
fn a_note_with_a_dead_session_is_stored_without_an_account(#[from(timed)] _timed: Timed) {
  let words = new_words();
  let headers = [
    ("Content-Type", JSON),
    ("Cookie", "ory_kratos_session=long-gone"),
  ];
  let body = json!({ "note": NOTE, "report": report(&words) }).to_string();

  let reply = send_bytes("POST", &api("/errors"), &headers, body.as_bytes());

  assert_eq!(reply.status, 202);
  let stored = stored_report(&words);
  assert_eq!(
    json!([stored["note"], stored["user_id"]]),
    json!([NOTE, null])
  );
}

/// A `null` leaves the note out. The cap is in bytes, so a letter of two counts twice.
#[rstest]
#[case::the_longest("n".repeat(4096).into(), 202)]
#[case::one_byte_over("n".repeat(4097).into(), 413)]
#[case::over_in_wide_letters("é".repeat(2049).into(), 413)]
#[case::an_empty_one(json!(""), 400)]
#[case::none(json!(null), 400)]
fn a_note_has_to_hold_something_and_not_too_much(
  #[from(timed)] _timed: Timed,
  #[case] note: Value,
  #[case] status: u16,
) {
  let words = new_words();
  let mut body = json!({ "report": report(&words) });
  if !note.is_null() {
    body["note"] = note.clone();
  }

  let reply = post_form(None, "/errors", JSON, &body.to_string());

  assert_eq!(reply.status, status);
  let notes: Vec<_> = stored_reports(&words)
    .iter()
    .map(|one| one["note"].clone())
    .collect();
  let expected = if status == 202 { vec![note] } else { vec![] };
  assert_eq!(notes, expected);
}

#[rstest]
fn a_note_without_a_report_is_refused(#[from(timed)] _timed: Timed) {
  let body = json!({ "note": NOTE }).to_string();

  let reply = post_form(None, "/errors", JSON, &body);

  assert_eq!(reply.status, 400);
}

/// What the browser sends by itself is not a note, and a note is not what it sends by itself.
#[rstest]
#[case::a_bare_report_as_a_note(JSON, false)]
#[case::a_note_as_a_bare_report(TEXT, true)]
fn each_way_of_reporting_takes_its_own_form_only(
  #[from(timed)] _timed: Timed,
  #[case] content_type: &str,
  #[case] with_a_note: bool,
) {
  let words = new_words();
  let mut body = report(&words);
  if with_a_note {
    body = json!({ "note": NOTE, "report": body });
  }

  let reply = post_form(None, "/errors", content_type, &body.to_string());

  assert_eq!(reply.status, 400);
  assert_eq!(stored_reports(&words).len(), 0);
}

/// Blanks after the JSON fill the body up to its cap. A negative length is what is broken off.
#[rstest]
#[case::at_the_cap(16384, 202, 1)]
#[case::one_byte_over(16385, 413, 0)]
#[case::broken_off(-1, 400, 0)]
fn a_note_is_read_whole_or_not_at_all(
  #[from(timed)] _timed: Timed,
  #[case] length: isize,
  #[case] status: u16,
  #[case] stored: usize,
) {
  let words = new_words();
  let whole = json!({ "note": NOTE, "report": report(&words) }).to_string();
  let body = match usize::try_from(length) {
    Ok(length) => format!("{whole:length$}"),
    Err(_) => whole[..whole.len() - length.unsigned_abs()].to_owned(),
  };

  let reply = post_form(None, "/errors", JSON, &body);

  assert_eq!(reply.status, status);
  assert_eq!(stored_reports(&words).len(), stored);
}

/// The customer is new, so that the count is of this test's notes only.
#[rstest]
fn a_customer_takes_back_their_notes_and_no_one_elses(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  shared_customer: &Customer,
) {
  let account = new_customer.account_id();
  let [first, second, automatic, others] = [(); 4].map(|()| new_words());
  let with_note = |words: &str| json!({ "note": NOTE, "report": report(words) }).to_string();
  for (from, content_type, body) in [
    (&new_customer, JSON, with_note(&first)),
    (&new_customer, JSON, with_note(&second)),
    (&new_customer, TEXT, report(&automatic).to_string()),
    (shared_customer, JSON, with_note(&others)),
  ] {
    post_form(Some(from), "/errors", content_type, &body).expect_status(202);
  }
  assert_eq!(notes_of(&account), 2, "before they are taken back");
  let kept = [stored_report(&automatic), stored_report(&others)];

  let refused = send("DELETE", &api("/errors"), &[], None);
  assert_eq!(refused.status, 401, "signed out");
  assert_eq!(notes_of(&account), 2, "after a caller who is signed out");

  let reply = new_customer.send("DELETE", "/errors", None);
  assert_eq!(reply.status, 200);
  assert_eq!(reply.json(), json!({ "deleted": 2 }));
  assert_eq!(notes_of(&account), 0);
  for words in [&first, &second] {
    assert_eq!(stored_reports(words).len(), 0, "a note taken back");
  }
  assert_eq!([stored_report(&automatic), stored_report(&others)], kept);

  let again = new_customer.send("DELETE", "/errors", None);
  assert_eq!(again.status, 200);
  assert_eq!(again.json(), json!({ "deleted": 0 }), "a second time");
}

/// How many reports carry this account.
fn notes_of(account: &str) -> i64 {
  let row = db().query_one(
    "SELECT count(*) FROM error_events WHERE user_id = $1::text::uuid",
    &[&account],
  );
  row.expect("the reports can be counted").get(0)
}
