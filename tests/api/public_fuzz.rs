//! Rules for the routes anyone may call without an account: no input breaks them, a refused form
//! leaves nothing behind, and a form that is taken is kept as it was sent.
//!
//! No generator sends a NUL, which these routes refuse.

use proptest::prelude::*;
use rstest::rstest;
use serde_json::{Value, json};
use support::firmware::encoded;
use support::flocks::config;
use support::forms::{
  JSON, TEXT, enquiry, new_words, post_form, post_from_elsewhere, report, stored_enquiries,
  stored_reports, tables_with,
};
use support::http::send;
use support::internal::new_identity;
use support::pigeons::text;
use support::stack::{address, api};
use support::timing::now;
use support::{Customer, Timed, fuzz, new_customer, timed};

/// Never a 5xx. An enquiry within the limits is stored as it was sent. The document does not say
/// that blanks around a text are cut off, so they are not compared.
#[rstest]
fn an_enquiry_of_any_text_is_stored_as_sent(#[from(timed)] _timed: Timed) {
  let size = prop::sample::select(vec!["under_50", "1500_to_10000", "not_sure"]);
  let company = prop::option::of(visible(0..30));
  let about = prop::option::of("[a-z]{1,16}");
  let input = (
    visible(0..30),
    visible(0..200),
    company,
    prop::option::of(size),
    about,
  );
  fuzz(&input, |(name, message, company, size, about)| {
    let mark = new_identity();
    let mut sent = enquiry(&mark);
    sent["name"] = json!(name);
    sent["message"] = json!(format!("{message} {mark}"));
    for (field, value) in [
      ("company", json!(company)),
      ("fleet_size", json!(size)),
      ("about", json!(about)),
    ] {
      sent[field] = value;
    }

    let reply = post_from_elsewhere("/contact", JSON, sent.to_string().as_bytes());

    prop_assert_eq!(reply.status, 202);
    let stored = stored_enquiries(&mark);
    prop_assert_eq!(stored.len(), 1);
    for field in ["name", "email", "company", "fleet_size", "about", "message"] {
      prop_assert_eq!(
        trimmed(&stored[0][field]),
        trimmed(&sent[field]),
        "{}",
        field
      );
    }
    prop_assert_eq!(&stored[0]["user_id"], &Value::Null);
    Ok(())
  });
}

/// Never a 5xx. A plain address is always taken. Which odd ones are is not in the document, so for
/// those either answer is right, as long as the enquiry is then stored under this address or not at
/// all.
#[rstest]
fn an_enquiry_from_any_address_is_stored_or_refused(#[from(timed)] _timed: Timed) {
  let address = prop_oneof![
    text(0..40).prop_map(|odd| (odd, false)),
    "[!-~]{0,20}@[!-~]{0,20}".prop_map(|odd| (odd, false)),
    "[a-z]{1,20}@[a-z]{1,12}\\.[a-z]{2,6}".prop_map(|plain| (plain, true)),
  ];
  fuzz(&address, |(address, is_plain)| {
    let mark = new_identity();
    let mut sent = enquiry(&mark);
    sent["email"] = json!(address);

    let reply = post_from_elsewhere("/contact", JSON, sent.to_string().as_bytes());

    let stored = stored_enquiries(&mark);
    let found: Vec<_> = stored.iter().map(|one| trimmed(&one["email"])).collect();
    prop_assert!(reply.status == 202 || !is_plain, "refused");
    match reply.status {
      202 => prop_assert_eq!(found, [trimmed(&sent["email"])]),
      status => prop_assert_eq!((status, found.len()), (400, 0)),
    }
    Ok(())
  });
}

/// Never a 5xx, and only the message decides.
#[rstest]
fn feedback_of_any_text_is_taken(#[from(timed)] _timed: Timed) {
  let more = || prop::option::of(text(0..60));
  fuzz(
    &(visible(0..200), more(), more(), more()),
    |(message, contact, page, diagnostics)| {
      let body = json!({
        "message": message, "contact_email": contact, "page_context": page,
        "diagnostics": diagnostics,
      });

      let reply = post_from_elsewhere("/feedback", JSON, body.to_string().as_bytes());

      prop_assert_eq!(reply.status, 202);
      Ok(())
    },
  );
}

/// Never a 5xx. The message, the stack and the note are kept as they were sent, but for blanks
/// around the note. An id put into the message is never in the group, which is kept for good.
///
/// A time more than a day off is held to a day, give or take what the request itself takes.
///
/// The document does not say what becomes of control characters in the browser's name and in the
/// steps before the error, so those have none.
#[rstest]
fn a_report_of_any_text_is_stored_as_sent(#[from(timed)] _timed: Timed) {
  let input = (
    text(0..100),
    text(0..40),
    text(0..100),
    prop::option::of(visible(0..60)),
    text(0..40),
    "[ -~]{0,60}",
    prop::collection::vec((any::<u32>(), "[ -~]{0,60}"), 1..4),
    0..4_000_000_000_i64,
  );
  fuzz(&input, |input| {
    let (message, route, stack, note, location, browser, steps, claimed) = input;
    let (words, id) = (new_words(), new_identity());
    let mut sent = report(&format!("{message} {words} {id} "));
    sent["route"] = json!(route);
    sent["stack"] = json!(stack);
    sent["location"] = json!(location);
    sent["user_agent"] = json!(browser);
    let steps = steps.iter();
    let steps = steps.map(|(age, step)| json!({ "age_ms": age, "kind": "api", "detail": step }));
    sent["breadcrumbs"] = steps.collect();
    sent["occurred_at_ms"] = json!(claimed * 1000);

    let reply = match &note {
      None => post_from_elsewhere("/errors", TEXT, sent.to_string().as_bytes()),
      Some(note) => {
        let body = json!({ "note": note, "report": sent });
        post_from_elsewhere("/errors", JSON, body.to_string().as_bytes())
      }
    };

    prop_assert_eq!(reply.status, 202);
    let stored = stored_reports(&words);
    prop_assert_eq!(stored.len(), 1);
    prop_assert_eq!(&stored[0]["message"], &sent["message"]);
    for field in ["stack", "user_agent", "breadcrumbs"] {
      prop_assert_eq!(&stored[0][field], &sent[field], "{}", field);
    }
    let occurred = stored[0]["occurred_at"].as_f64().unwrap_or_default() as i64;
    let (day, now) = (24 * 60 * 60, now());
    let off = occurred - claimed.clamp(now - day, now + day);
    prop_assert!(off.abs() <= 30, "{} seconds off", off);
    prop_assert_eq!(trimmed(&stored[0]["note"]), trimmed(&json!(note)));
    prop_assert_eq!(&stored[0]["user_id"], &Value::Null);
    let kept = stored[0]["group"]["message"].as_str().unwrap_or_default();
    prop_assert!(kept.contains(&words) && !kept.contains(&id));
    Ok(())
  });
}

/// How a right form is broken.
#[derive(Clone, Debug)]
enum Broken {
  /// It ends before this place.
  CutOff(prop::sample::Index),
  /// Its message is not a text but this.
  WrongMessage(Value),
  /// It is another JSON object altogether.
  Another(Value),
  /// It is bytes that mean nothing, before the mark.
  Bytes(Vec<u8>),
}

/// Always a 400, and nothing is stored.
///
/// Every broken form carries the same mark, in fields that are right by themselves, so that one
/// look at the end finds whatever was stored of any. Only one cut off before it has none. Two right
/// forms show that the look finds it. A report has it twice, because its group keeps the location
/// and the report itself does not.
#[rstest]
fn a_broken_form_is_refused_and_not_stored(#[from(timed)] _timed: Timed) {
  let broken = prop_oneof![
    3 => any::<prop::sample::Index>().prop_map(Broken::CutOff),
    2 => config().prop_map(Broken::WrongMessage),
    2 => config().prop_map(Broken::Another),
    1 => prop::collection::vec(any::<u8>(), 0..60).prop_map(Broken::Bytes),
  ];
  let form = prop::sample::select(vec!["/feedback", "/contact", "/errors"]);
  let mark = new_identity();
  let right = |form: &str| {
    let (content_type, fields, mut body) = match form {
      "/feedback" => (
        JSON,
        ["contact_email"].as_slice(),
        json!({ "message": "Hello" }),
      ),
      "/contact" => (JSON, ["company"].as_slice(), enquiry(&new_identity())),
      _ => {
        let fields = ["client_event_id", "location"].as_slice();
        (TEXT, fields, report("called unwrap on nothing"))
      }
    };
    for field in fields {
      body[field] = json!(mark);
    }
    (content_type, fields, body)
  };
  fuzz(&(form, broken), |(form, broken)| {
    let (content_type, fields, mut right) = right(form);
    let body = match broken {
      Broken::CutOff(place) => {
        let whole = right.to_string();
        whole.as_bytes()[..place.index(whole.len())].to_vec()
      }
      Broken::WrongMessage(value) => {
        right["message"] = value;
        right.to_string().into_bytes()
      }
      Broken::Another(mut value) => {
        for field in fields {
          value[field] = json!(mark);
        }
        value.to_string().into_bytes()
      }
      Broken::Bytes(bytes) => [&bytes, mark.as_bytes()].concat(),
    };

    let reply = post_from_elsewhere(form, content_type, &body);

    prop_assert_eq!(reply.status, 400);
    Ok(())
  });

  assert_eq!(tables_with(&mark), [""; 0], "something was stored");
  for form in ["/contact", "/errors"] {
    let (content_type, _, body) = right(form);
    let reply = post_from_elsewhere(form, content_type, body.to_string().as_bytes());
    assert_eq!(reply.status, 202, "a right form to {form}");
  }
  let all = ["contact_submissions", "error_events", "error_groups"];
  assert_eq!(tables_with(&mark), all, "after two right forms");
}

/// Never a 5xx, and no made-up session takes back a customer's note.
#[rstest]
fn no_made_up_session_takes_a_note_back(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let words = new_words();
  let body = json!({ "note": "I opened a flock.", "report": report(&words) }).to_string();
  post_form(Some(&new_customer), "/errors", JSON, &body).expect_status(202);

  fuzz(&"[!#-+\\--:<-\\[\\]-~]{0,80}", |session| {
    let cookie = format!("ory_kratos_session={session}");
    let reply = send("DELETE", &api("/errors"), &[("Cookie", &cookie)], None);
    prop_assert_eq!(reply.status, 401);
    Ok(())
  });

  assert_eq!(stored_reports(&words).len(), 1);
}

/// Never a 5xx: the test stack has no demo pigeon, so nothing is one.
#[rstest]
fn no_id_opens_a_demo(#[from(timed)] _timed: Timed) {
  let id = prop_oneof![
    text(1..20),
    "[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-8[0-9a-f]{3}-[0-9a-f]{12}"
  ];
  let rest = prop::sample::select(vec!["/telemetry", "/telemetry/history", "/alerts"]);
  fuzz(&(id, rest, text(0..20)), |(id, rest, key)| {
    let route = format!("/demo/pigeons/{}{rest}?key={}", encoded(&id), encoded(&key));
    let reply = send("GET", &api(&route), &[], None);
    prop_assert_eq!(reply.status, 404);
    Ok(())
  });
}

/// Never a 5xx, and no page but the site's is ever let in.
#[rstest]
fn no_origin_is_named_but_the_sites(#[from(timed)] _timed: Timed) {
  let site = address("TEST_DASHBOARD_URL");
  let origin = prop_oneof!["[!-~]{1,60}", "https?://[a-z0-9.-]{1,30}(:[0-9]{1,5})?"];
  fuzz(&(origin, text(0..20)), |(origin, query)| {
    let route = format!("/.well-known/api-catalog?{}", encoded(&query));
    let reply = send("GET", &api(&route), &[("Origin", &origin)], None);
    prop_assert_eq!(reply.status, 200);
    let allowed = reply.header("access-control-allow-origin");
    prop_assert_eq!(allowed, Some(site.as_str()));
    Ok(())
  });
}

/// Text of any characters after a letter, so that it is never blank.
fn visible(length: std::ops::Range<usize>) -> impl Strategy<Value = String> {
  text(length).prop_map(|text| format!("A{text}"))
}

/// A text without the blanks around it. Anything else stays.
fn trimmed(value: &Value) -> Value {
  match value.as_str() {
    Some(text) => text.trim().into(),
    None => value.clone(),
  }
}
