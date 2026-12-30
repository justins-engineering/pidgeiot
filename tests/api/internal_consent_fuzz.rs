//! Rules for the hook that reports a choice about marketing mail, `POST /internal/consent`.
//!
//! Every input has an account id of its own, made by the database: the seed is fixed, so an id out
//! of the generator would come back in the next run with its record already there.

use proptest::prelude::*;
use rstest::rstest;
use serde_json::{Value, json};
use support::fuzz::json_object;
use support::internal::{
  consent_record, granted_identity, hook_secret, new_identity, post_hook, post_hook_with,
  wrong_secret,
};
use support::{Timed, fuzz, timed};

/// One report of Kratos's.
#[derive(Clone, Debug)]
struct Choice {
  granted: bool,
  source: &'static str,
  flow: Option<[u8; 16]>,
  ip: Option<String>,
  user_agent: Option<String>,
}

/// Whatever is reported in whatever order, exactly the changes are kept, each as it was sent.
#[rstest]
fn the_record_holds_exactly_the_changes(#[from(timed)] _timed: Timed) {
  fuzz(&prop::collection::vec(choice(), 1..6), |choices| {
    let identity = new_identity();
    let mut allowed = false;
    let mut expected = Vec::new();

    for choice in &choices {
      let mut body = json!({
        "identity_id": identity, "granted": choice.granted, "source": choice.source,
      });
      let optional = [
        ("flow_id", choice.flow.map(as_uuid)),
        ("ip", choice.ip.clone()),
        ("user_agent", choice.user_agent.clone()),
      ];
      for (name, value) in &optional {
        if let Some(value) = value {
          body[name] = json!(value);
        }
      }
      let reply = post_hook("consent", &body);
      let answer = if choice.granted == allowed {
        "unchanged"
      } else {
        "recorded"
      };
      prop_assert_eq!((reply.status, reply.text.as_str()), (200, answer));
      if choice.granted != allowed {
        allowed = choice.granted;
        let kind = if allowed { "granted" } else { "withdrawn" };
        let mut row = json!({ "kind": kind, "source": choice.source });
        for (name, value) in optional {
          row[name] = json!(value);
        }
        expected.push(row);
      }
    }

    let mut kept = consent_record(&identity);
    for row in kept.as_array_mut().expect("the record is a list") {
      let row = row.as_object_mut().expect("a row is an object");
      let purpose = row.remove("purpose");
      prop_assert_eq!(purpose, Some(json!("marketing_emails")));
      row.remove("notice_version");
      row.remove("org_id");
    }
    prop_assert_eq!(kept, Value::from(expected));
    Ok(())
  });
}

/// Whatever the body, one that is no choice is a 400 and leaves the record as it was.
#[rstest]
fn a_body_that_is_no_choice_is_never_recorded(#[from(timed)] _timed: Timed) {
  let identity = granted_identity();
  let before = consent_record(&identity);
  let secret = hook_secret();

  fuzz(&no_choice(), |body| {
    let body = body.replace("IDENTITY", &identity);
    let reply = post_hook_with("consent", Some(&secret), &body);
    prop_assert_eq!(reply.status, 400);
    prop_assert_eq!(&consent_record(&identity), &before);
    Ok(())
  });
}

/// A wrong secret is a 403, whatever the body, and leaves the record as it was.
#[rstest]
fn a_wrong_secret_never_changes_the_record(#[from(timed)] _timed: Timed) {
  let identity = granted_identity();
  let before = consent_record(&identity);
  let right = hook_secret();
  let withdrawal =
    json!({ "identity_id": identity, "granted": false, "source": "settings" }).to_string();
  let body = prop_oneof![
    2 => Just(withdrawal),
    1 => json_object().prop_map(|body| body.to_string()),
  ];

  fuzz(&(wrong_secret(), body), |(wrong, body)| {
    let reply = post_hook_with("consent", wrong.secret(&right).as_deref(), &body);
    prop_assert_eq!(reply.status, 403);
    prop_assert_eq!(&consent_record(&identity), &before);
    Ok(())
  });
}

fn choice() -> impl Strategy<Value = Choice> {
  (
    any::<bool>(),
    prop::sample::select(vec!["registration", "settings", "import"]),
    prop::option::of(any::<[u8; 16]>()),
    prop::option::of(kept_text()),
    prop::option::of(kept_text()),
  )
    .prop_map(|(granted, source, flow, ip, user_agent)| Choice {
      granted,
      source,
      flow,
      ip,
      user_agent,
    })
}

/// Text short enough to be kept whole. Without NUL, which the route answers with a known 500, and
/// never empty: the route keeps an empty text as null, and the documents do not say which is right.
fn kept_text() -> impl Strategy<Value = String> {
  let letter = any::<char>().prop_map(|letter| if letter == '\0' { ' ' } else { letter });
  prop::collection::vec(letter, 1..12).prop_map(String::from_iter)
}

/// Bodies that lack the account, the choice or its source, or are not JSON at all.
fn no_choice() -> impl Strategy<Value = String> {
  let no_id = prop::collection::vec(any::<char>(), 0..12).prop_map(String::from_iter);
  let no_bool = prop_oneof![
    Just(Value::Null),
    any::<i32>().prop_map(Value::from),
    "[a-z]{0,8}".prop_map(Value::from),
    json_object(),
  ];
  let no_source = prop_oneof![
    Just(String::from("gate")),
    Just(String::from("checkout")),
    // No source has fewer than six letters.
    "[a-z]{0,5}",
  ];
  let body = |identity: Value, granted: Value, source: Value| {
    json!({ "identity_id": identity, "granted": granted, "source": source }).to_string()
  };
  prop_oneof![
    // An opened object that never ends cannot be JSON, whatever follows.
    prop::collection::vec(any::<char>(), 0..40).prop_map(|text| {
      let mut body = String::from("{\"identity_id\":");
      body.extend(text.into_iter().filter(|letter| *letter != '}'));
      body
    }),
    json_object().prop_map(|body| body.to_string()),
    no_id.prop_map(move |id| body(json!(id), json!(false), json!("settings"))),
    no_bool.prop_map(move |granted| body(json!("IDENTITY"), granted, json!("settings"))),
    no_source.prop_map(move |source| body(json!("IDENTITY"), json!(false), json!(source))),
  ]
}

/// Sixteen bytes as RFC 9562 writes them.
fn as_uuid(bytes: [u8; 16]) -> String {
  let mut text = String::with_capacity(36);
  for (place, byte) in bytes.iter().enumerate() {
    if matches!(place, 4 | 6 | 8 | 10) {
      text.push('-');
    }
    text.push_str(&format!("{byte:02x}"));
  }
  text
}
