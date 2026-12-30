//! How a person has set their pages up, saved with their account: `/dashboard-state/:scope_key`.
//!
//! A test whose cases save under one key side by side, or that counts what an account holds, has a
//! customer of its own.

use rstest::rstest;
use serde_json::{Value, json};
use support::dashboards::{STATES_PER_ACCOUNT, assert_refused, state};
use support::db::unix_seconds;
use support::flocks::{Caller, Team, inside, shared_team};
use support::timing::now;
use support::{Customer, Timed, db, new_customer, shared_customer, timed};

const LARGEST_DOCUMENT: usize = 16 * 1024;

#[rstest]
fn a_saved_document_is_there_until_it_is_deleted(
  #[from(timed)] _timed: Timed,
  #[from(shared_customer)] customer: &Customer,
) {
  let route = state("graphs.v1.flock.porch");
  assert_refused(&customer.send("GET", &route, None), 404);
  let document = json!({ "graphs": [{ "keys": ["temp"], "range": "Last24h" }] });
  let before = now();

  let saved = customer.send("PUT", &route, Some(&document));

  let saved = saved.expect_status(200).json();
  let updated = saved["updated_at"].as_str().expect("a time");
  assert!((before..=now()).contains(&unix_seconds(updated)));
  assert_eq!(
    saved,
    json!({
      "scope_key": "graphs.v1.flock.porch", "value": saved["value"], "updated_at": updated
    })
  );
  assert_eq!(inside(&saved["value"]), document);
  assert_eq!(customer.read(&route), saved);

  let deleted = customer.send("DELETE", &route, None);
  assert_eq!((deleted.status, deleted.text.as_str()), (204, ""));
  assert_refused(&customer.send("GET", &route, None), 404);
  let again = customer.send("DELETE", &route, None);
  assert_eq!(again.status, 204, "deleting what is not there");
}

/// The platform never reads inside a document, so any JSON is one.
#[rstest]
#[case::empty_object("{}")]
#[case::list(r#"[1,"two",null,[3.5]]"#)]
#[case::text(r#""graphs""#)]
#[case::number("-12.75")]
#[case::truth("false")]
#[case::null("null")]
#[case::odd_text(r#"{"":"a\"b\\c\n\u001fé🐦"}"#)]
fn a_document_is_any_json(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] document: &str,
) {
  let route = state("graphs.v1.porch");

  let saved = new_customer.send_text("PUT", &route, Some(document));

  saved.expect_status(200);
  let expected: Value = serde_json::from_str(document).expect("a document is JSON");
  assert_eq!(inside(&new_customer.read(&route)["value"]), expected);
}

#[rstest]
fn a_save_replaces_the_whole_document_and_no_other(
  #[from(timed)] _timed: Timed,
  #[from(shared_customer)] customer: &Customer,
) {
  let (route, other) = (state("graphs.v1.replaced"), state("graphs.v1.kept"));
  let put = |route: &str, document: Value| {
    let saved = customer.send("PUT", route, Some(&document));
    saved.expect_status(200).json()
  };
  let first = put(&route, json!({ "graphs": [1], "range": "Last1h" }));
  let kept = put(&other, json!({ "graphs": [2] }));

  let second = put(&route, json!({ "graphs": [3] }));

  assert_eq!(inside(&second["value"]), json!({ "graphs": [3] }));
  assert_ne!(second["updated_at"], first["updated_at"]);
  assert_eq!(customer.read(&route), second);
  assert_eq!(customer.read(&other), kept);
}

/// A document belongs to a person, never to their organization.
#[rstest]
fn two_people_of_an_organization_keep_their_own(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let route = state("graphs.v1.two-people");
  let put = |customer: &Customer, document: Value| {
    let saved = customer.send("PUT", &route, Some(&document));
    saved.expect_status(200).json()
  };
  let owners = put(&team.owner, json!({ "by": "owner" }));

  assert_refused(&team.member.send("GET", &route, None), 404);
  let members = put(&team.member, json!({ "by": "member" }));
  let strangers = team.stranger.send("DELETE", &route, None);
  assert_eq!(strangers.status, 204);

  assert_eq!(team.owner.read(&route), owners);
  assert_eq!(team.member.read(&route), members);
  let deleted = team.member.send("DELETE", &route, None);
  assert_eq!(deleted.status, 204);
  assert_eq!(team.owner.read(&route), owners);
}

#[rstest]
#[case::one_letter("a")]
#[case::every_mark_allowed("AZaz09._-")]
#[case::a_pigeons(&format!("graphs.v1.pigeon.{}", "0a".repeat(32)))]
#[case::the_longest(&"k".repeat(128))]
fn a_scope_key_within_the_rules_is_taken(
  #[from(timed)] _timed: Timed,
  #[from(shared_customer)] customer: &Customer,
  #[case] scope: &str,
) {
  let saved = customer.send("PUT", &state(scope), Some(&json!({})));

  assert_eq!(saved.status, 200);
  assert_eq!(customer.read(&state(scope))["scope_key"], scope);
}

#[rstest]
#[case::too_long(&"k".repeat(129))]
#[case::a_blank("graphs%20v1")]
#[case::a_slash("graphs%2Fv1")]
#[case::a_colon("graphs:v1")]
#[case::a_letter_outside_ascii("graphs%C3%A9")]
#[case::a_nul("graphs%00v1")]
fn a_scope_key_outside_the_rules_is_refused(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] scope: &str,
) {
  let account = new_customer.account_id();

  assert_refused(&new_customer.send("GET", &state(scope), None), 400);
  let saved = new_customer.send("PUT", &state(scope), Some(&json!({})));
  assert_refused(&saved, 400);
  assert_refused(&new_customer.send("DELETE", &state(scope), None), 400);

  assert_eq!(saved_documents(&account), 0);
}

#[rstest]
#[case::nothing(None)]
#[case::cut_off(Some(r#"{"graphs":["#))]
#[case::single_quotes(Some("{'graphs':[]}"))]
#[case::a_word(Some("graphs"))]
#[case::two_documents(Some("{} {}"))]
#[case::a_comma_too_many(Some("[1,]"))]
fn a_body_that_is_not_json_changes_nothing(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] body: Option<&str>,
) {
  let route = state("graphs.v1.porch");
  let saved = new_customer.send("PUT", &route, Some(&json!({ "graphs": [1] })));
  let saved = saved.expect_status(200).json();

  let refused = new_customer.send_text("PUT", &route, body);

  assert_refused(&refused, 400);
  assert_eq!(new_customer.read(&route), saved);
}

/// Counted in bytes: a letter outside ASCII is two or more.
#[rstest]
#[case::plain_letters("a")]
#[case::letters_of_two_bytes("é")]
fn a_document_is_at_most_16_kib(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] letter: &str,
) {
  let route = state("graphs.v1.porch");
  let largest = format!(
    "\"{}\"",
    letter.repeat((LARGEST_DOCUMENT - 2) / letter.len())
  );
  assert_eq!(largest.len(), LARGEST_DOCUMENT);
  let saved = new_customer.send_text("PUT", &route, Some(&largest));
  let saved = saved.expect_status(200).json();

  let refused = new_customer.send_text("PUT", &route, Some(&format!("{largest} ")));

  assert_refused(&refused, 413);
  assert_eq!(saved["value"], largest);
  assert_eq!(new_customer.read(&route), saved);
}

#[rstest]
fn an_account_keeps_256_documents(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let account = new_customer.account_id();
  let put = |scope: &str, document: Value| new_customer.send("PUT", &state(scope), Some(&document));
  for number in 0..STATES_PER_ACCOUNT {
    put(&format!("graphs.{number}"), json!([])).expect_status(200);
  }

  assert_refused(&put("graphs.one-more", json!([])), 400);
  let refused = new_customer.send("GET", &state("graphs.one-more"), None);
  assert_eq!(refused.status, 404);
  assert_eq!(saved_documents(&account), 256);

  let replaced = put("graphs.7", json!(["new"])).expect_status(200).json();
  assert_eq!(inside(&replaced["value"]), json!(["new"]));

  let deleted = new_customer.send("DELETE", &state("graphs.8"), None);
  deleted.expect_status(204);
  assert_eq!(put("graphs.one-more", json!([])).status, 200);
}

#[rstest]
#[case::read("GET", None)]
#[case::save("PUT", Some(json!({ "by": "nobody" })))]
#[case::delete("DELETE", None)]
fn someone_signed_out_is_refused(
  #[from(timed)] _timed: Timed,
  #[from(shared_customer)] customer: &Customer,
  #[from(shared_team)] team: &Team,
  #[case] method: &str,
  #[case] body: Option<Value>,
) {
  let route = state(&format!("graphs.v1.signed-out.{method}"));
  let saved = customer.send("PUT", &route, Some(&json!({ "graphs": [1] })));
  let saved = saved.expect_status(200).json();

  let refused = team.send(Caller::SignedOut, method, &route, body.as_ref());

  assert_refused(&refused, 401);
  assert_eq!(customer.read(&route), saved);
}

fn saved_documents(account: &str) -> i64 {
  let count = db().query_one(
    "SELECT count(*) FROM dashboard_state WHERE user_id = $1::text::uuid",
    &[&account],
  );
  count.expect("the documents can be counted").get(0)
}
