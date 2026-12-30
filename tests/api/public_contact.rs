//! The contact form. What it stores is read with the test's own SQL, because no route shows it.
//!
//! The test stack has no Turnstile secret, and without one the backend asks Cloudflare nothing. So
//! an enquiry needs no token here, and the refusals that are about the token are not tested.

use rstest::rstest;
use serde_json::{Value, json};
use support::db::db;
use support::forms::{JSON, enquiry, post_form, stored_enquiries};
use support::http::send_bytes;
use support::internal::new_identity;
use support::stack::api;
use support::{Customer, Timed, shared_customer, timed};

/// The test stack names nobody to mail, so no enquiry may be marked as mailed.
#[rstest]
fn a_visitors_enquiry_is_stored_as_sent(#[from(timed)] _timed: Timed) {
  let mark = new_identity();
  let sent = with(
    &mark,
    &json!({ "company": "Meterworks", "fleet_size": "250_to_1500", "about": "fleet" }),
  );

  let reply = post_form(None, "/contact", JSON, &sent.to_string());

  assert_eq!(reply.status, 202);
  assert_eq!(reply.json(), json!({}));
  let expected = json!({
    "name": "Ada", "email": format!("{mark}@example.com"), "company": "Meterworks",
    "fleet_size": "250_to_1500", "about": "fleet",
    "message": format!("Do you ship to Ghent? {mark}"), "user_id": null, "mailed": false,
  });
  assert_eq!(stored_enquiries(&mark), [expected]);
}

/// Whoever is signed in is recognised by the session. An account the body names is not believed;
/// the document does not say whether such a body is refused.
#[rstest]
fn an_enquiry_carries_the_account_of_the_session_only(
  #[from(timed)] _timed: Timed,
  shared_customer: &Customer,
) {
  let account = shared_customer.account_id();
  let claimed = new_identity();
  let (signed_in, claims, signed_out) = (new_identity(), new_identity(), new_identity());

  let body = enquiry(&signed_in).to_string();
  post_form(Some(shared_customer), "/contact", JSON, &body).expect_status(202);
  let body = with(&claims, &json!({ "user_id": claimed })).to_string();
  let claimed_in = post_form(Some(shared_customer), "/contact", JSON, &body);
  let body = with(&signed_out, &json!({ "user_id": claimed })).to_string();
  let claimed_out = post_form(None, "/contact", JSON, &body);

  assert_eq!(accounts(&signed_in), [json!(account)]);
  for (reply, mark, account) in [
    (claimed_in, claims, json!(account)),
    (claimed_out, signed_out, json!(null)),
  ] {
    match reply.status {
      400 => assert_eq!(accounts(&mark), [] as [Value; 0], "a refused claim"),
      status => assert_eq!((status, accounts(&mark)), (202, vec![account])),
    }
  }
}

/// A session that is over does not stop the form, and is never a 401.
#[rstest]
fn a_visitor_with_a_dead_session_is_taken_as_signed_out(#[from(timed)] _timed: Timed) {
  let mark = new_identity();
  let headers = [
    ("Content-Type", JSON),
    ("Cookie", "ory_kratos_session=long-gone"),
  ];
  let body = enquiry(&mark).to_string();

  let reply = send_bytes("POST", &api("/contact"), &headers, body.as_bytes());

  assert_eq!(reply.status, 202);
  assert_eq!(accounts(&mark), [json!(null)]);
}

/// The browser sends its Turnstile token along whether or not the backend asks Cloudflare about it.
#[rstest]
fn the_token_of_the_check_for_a_person_is_not_stored(#[from(timed)] _timed: Timed) {
  let (mark, token) = (new_identity(), new_identity());

  let body = with(&mark, &json!({ "turnstile_token": token })).to_string();
  let reply = post_form(None, "/contact", JSON, &body);

  assert_eq!(reply.status, 202);
  let rows_with = |text: &str| -> i64 {
    let query = "SELECT count(*) FROM contact_submissions c
                 WHERE strpos(email, $1) > 0 AND strpos(to_jsonb(c)::text, $2) > 0";
    let row = db().query_one(query, &[&mark, &text]);
    row.expect("the enquiries can be counted").get(0)
  };
  assert_eq!(rows_with("Do you ship to Ghent?"), 1, "the enquiry");
  assert_eq!(rows_with(&token), 0, "the token");
}

#[rstest]
fn every_fleet_size_is_kept(
  #[from(timed)] _timed: Timed,
  #[values(
    "under_50",
    "50_to_250",
    "250_to_1500",
    "1500_to_10000",
    "over_10000",
    "not_sure"
  )]
  size: &str,
) {
  let mark = new_identity();

  let body = with(&mark, &json!({ "fleet_size": size })).to_string();
  let reply = post_form(None, "/contact", JSON, &body);

  assert_eq!(reply.status, 202);
  assert_eq!(stored_enquiries(&mark)[0]["fleet_size"], size);
}

/// The caps are in bytes, so a letter of two counts twice.
#[rstest]
#[case::name(json!({ "name": "a".repeat(128) }))]
#[case::name_of_wide_letters(json!({ "name": "é".repeat(64) }))]
#[case::address(json!({ "email": address(254) }))]
#[case::company(json!({ "company": "c".repeat(128) }))]
#[case::about(json!({ "about": "s".repeat(32) }))]
#[case::message(json!({ "message": "m".repeat(4096) }))]
#[case::shortest_message(json!({ "message": "LoRaWAN ok" }))]
#[case::quickest_visitor(json!({ "elapsed_ms": 2000 }))]
fn an_enquiry_at_a_limit_is_stored_whole(#[from(timed)] _timed: Timed, #[case] change: Value) {
  let mark = new_identity();
  // One of the two always keeps the mark that finds the enquiry.
  let mut change = change;
  if let Some(email) = change["email"].as_str() {
    change["email"] = (mark.clone() + &email[mark.len()..]).into();
  }

  let reply = post_form(None, "/contact", JSON, &with(&mark, &change).to_string());

  assert_eq!(reply.status, 202);
  let stored = stored_enquiries(&mark);
  assert_eq!(stored.len(), 1);
  let sent = change.as_object().expect("a change is an object");
  for (field, value) in sent.iter().filter(|(field, _)| *field != "elapsed_ms") {
    assert_eq!(&stored[0][field], value, "{field}");
  }
}

/// A `null` takes the field out of the enquiry.
#[rstest]
#[case::no_name(json!({ "name": null }), 400)]
#[case::an_empty_name(json!({ "name": "" }), 400)]
#[case::a_long_name(json!({ "name": "a".repeat(129) }), 400)]
#[case::a_long_name_of_wide_letters(json!({ "name": "é".repeat(65) }), 400)]
#[case::no_address(json!({ "email": null }), 400)]
#[case::an_empty_address(json!({ "email": "" }), 400)]
#[case::no_address_at_all(json!({ "email": "call me" }), 400)]
#[case::an_address_without_a_host(json!({ "email": "ada@" }), 400)]
#[case::an_address_without_a_name(json!({ "email": "@example.com" }), 400)]
#[case::a_long_address(json!({ "email": address(255) }), 400)]
#[case::a_long_company(json!({ "company": "c".repeat(129) }), 400)]
#[case::an_unknown_fleet_size(json!({ "fleet_size": "a_few" }), 400)]
#[case::a_long_about(json!({ "about": "s".repeat(33) }), 400)]
#[case::an_about_in_capitals(json!({ "about": "Fleet" }), 400)]
#[case::an_about_with_blanks(json!({ "about": "the fleet" }), 400)]
#[case::no_time_on_the_form(json!({ "elapsed_ms": null }), 400)]
#[case::too_little_time_on_the_form(json!({ "elapsed_ms": 1999 }), 400)]
fn an_enquiry_that_breaks_a_rule_is_not_stored(
  #[from(timed)] _timed: Timed,
  #[case] change: Value,
  #[case] status: u16,
) {
  let mark = new_identity();

  let reply = post_form(None, "/contact", JSON, &with(&mark, &change).to_string());

  assert_eq!(reply.status, status);
  assert_ne!(reply.text, "", "the form shows the visitor what is wrong");
  assert_eq!(stored_enquiries(&mark).len(), 0);
}

/// The message holds no mark where it is what is wrong; the address does.
#[rstest]
#[case::none(json!(null), 400)]
#[case::one_byte_short("m".repeat(9).into(), 400)]
#[case::one_byte_over("m".repeat(4097).into(), 413)]
#[case::over_in_wide_letters("é".repeat(2049).into(), 413)]
fn an_enquiry_whose_message_has_a_wrong_length_is_not_stored(
  #[from(timed)] _timed: Timed,
  #[case] message: Value,
  #[case] status: u16,
) {
  let mark = new_identity();

  let body = with(&mark, &json!({ "message": message })).to_string();
  let reply = post_form(None, "/contact", JSON, &body);

  assert_eq!(reply.status, status);
  assert_eq!(stored_enquiries(&mark).len(), 0);
}

/// Blanks after the JSON fill the body up to its cap, so that no field is over its own.
#[rstest]
#[case::at_the_cap(8192, 202, 1)]
#[case::one_byte_over(8193, 413, 0)]
fn the_whole_body_has_a_cap(
  #[from(timed)] _timed: Timed,
  #[case] length: usize,
  #[case] status: u16,
  #[case] stored: usize,
) {
  let mark = new_identity();
  let body = enquiry(&mark).to_string();

  let reply = post_form(None, "/contact", JSON, &format!("{body:length$}"));

  assert_eq!(reply.status, status);
  assert_eq!(stored_enquiries(&mark).len(), stored);
}

/// A script that fills in the field no person sees is told what everyone is told.
#[rstest]
#[case::by_itself(json!({ "website": "https://spam.example.com" }))]
#[case::in_no_time(json!({ "website": "https://spam.example.com", "elapsed_ms": 3 }))]
fn a_script_that_fills_in_the_hidden_field_is_dropped_in_silence(
  #[from(timed)] _timed: Timed,
  #[case] change: Value,
) {
  let (mark, persons) = (new_identity(), new_identity());

  let reply = post_form(None, "/contact", JSON, &with(&mark, &change).to_string());
  // The form sends the field empty for a person.
  let person = with(&persons, &json!({ "website": "" })).to_string();
  let taken = post_form(None, "/contact", JSON, &person);

  assert_eq!(taken.status, 202);
  assert_eq!(stored_enquiries(&persons).len(), 1);
  assert_eq!((reply.status, reply.text), (taken.status, taken.text));
  assert_eq!(stored_enquiries(&mark).len(), 0);
}

#[rstest]
#[case::broken_off(1)]
#[case::nothing(usize::MAX)]
fn an_enquiry_that_is_not_json_is_not_stored(#[from(timed)] _timed: Timed, #[case] missing: usize) {
  let mark = new_identity();
  let body = enquiry(&mark).to_string();

  let sent = &body[..body.len().saturating_sub(missing)];
  let reply = post_form(None, "/contact", JSON, sent);

  assert_eq!(reply.status, 400);
  assert_eq!(stored_enquiries(&mark).len(), 0);
}

#[rstest]
#[case::as_plain_text("text/plain")]
#[case::as_a_form("application/x-www-form-urlencoded")]
fn an_enquiry_not_sent_as_json_is_not_stored(
  #[from(timed)] _timed: Timed,
  #[case] content_type: &str,
) {
  let mark = new_identity();

  let reply = post_form(None, "/contact", content_type, &enquiry(&mark).to_string());

  assert_eq!(reply.status, 400);
  assert_eq!(stored_enquiries(&mark).len(), 0);
}

/// A right enquiry with these fields changed. A `null` takes one out.
fn with(mark: &str, change: &Value) -> Value {
  let mut body = enquiry(mark);
  let fields = body.as_object_mut().expect("an enquiry is an object");
  for (field, value) in change.as_object().expect("a change is an object") {
    match value {
      Value::Null => fields.remove(field),
      value => fields.insert(field.clone(), value.clone()),
    };
  }
  body
}

/// The accounts the enquiries with this mark carry.
fn accounts(mark: &str) -> Vec<Value> {
  let stored = stored_enquiries(mark);
  stored.iter().map(|one| one["user_id"].clone()).collect()
}

/// An address of this many bytes.
fn address(length: usize) -> String {
  let host = "@example.com";
  "a".repeat(length - host.len()) + host
}
