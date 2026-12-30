//! What the device's shadow routes answer, and whom they refuse.
//!
//! Each test that creates a pigeon has a customer of its own, because the free plan stops at ten.

use rstest::rstest;
use serde_json::{Value, json};
use support::db::unix_seconds;
use support::device::basic;
use support::http::send;
use support::stack::api;
use support::timing::now;
use support::{Customer, Pigeon, Timed, new_customer, new_pigeon, timed};

/// The five fields and no others: the config layers are for the dashboard alone.
#[rstest]
fn a_new_device_reads_an_empty_shadow(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let before = now();
  let pigeon = new_pigeon(&new_customer);

  let mut shadow = read_shadow(&pigeon);

  let fields = shadow.as_object_mut().expect("a shadow is an object");
  let updated_at = fields.remove("updated_at").expect("a shadow has a time");
  let updated_at = updated_at.as_i64().expect("the time is a whole number");
  assert!(
    (before..=now()).contains(&updated_at),
    "updated_at is {updated_at}, not the time of the pigeon's creation"
  );
  assert_eq!(
    shadow,
    json!({
      "target_version": 0,
      "current_version": 0,
      "target_config": "{}",
      "current_config": "{}",
    })
  );
}

#[rstest]
fn only_a_changed_target_has_a_new_version(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let pigeon = new_pigeon(&new_customer);
  let steps = [
    (json!({ "brightness": 40 }), 1, "the first target"),
    (json!({ "brightness": 40 }), 1, "the same target again"),
    (json!({ "brightness": 41 }), 2, "another target"),
    (json!({ "brightness": 40 }), 3, "the first target once more"),
  ];

  for (target, version, step) in steps {
    set_target(&new_customer, &pigeon, &target);
    let shadow = read_shadow(&pigeon);
    assert_eq!(config(&shadow, "target_config"), target, "{step}");
    assert_eq!(shadow["target_version"], json!(version), "{step}");
  }
}

/// A device's JSON reader can fail on a `null`, so none is ever sent to it.
#[rstest]
fn a_key_the_owner_set_to_null_never_reaches_the_device(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let pigeon = new_pigeon(&new_customer);

  let target = json!({ "brightness": 40, "colour": null });
  set_target(&new_customer, &pigeon, &target);

  let shadow = read_shadow(&pigeon);
  assert_eq!(
    config(&shadow, "target_config"),
    json!({ "brightness": 40 })
  );
}

/// The device reports the version it applied, which may be behind the newest target.
#[rstest]
fn a_report_is_answered_with_the_shadow_and_shown_to_the_owner(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let pigeon = new_pigeon(&new_customer);
  set_target(&new_customer, &pigeon, &json!({ "brightness": 40 }));
  set_target(&new_customer, &pigeon, &json!({ "brightness": 80 }));

  let report = json!({ "current_config": { "brightness": 40 }, "current_version": 1 });
  let reply = pigeon.send("POST", "/shadow", Some(&report));

  assert_eq!(reply.status, 200);
  let answered = reply.json();
  let owners = new_customer
    .send("GET", &format!("/pigeons/{}/shadow", pigeon.id), None)
    .expect_status(200)
    .json();
  for (reader, shadow) in [
    ("the answer", &answered),
    ("the device's next read", &read_shadow(&pigeon)),
    ("the owner's read", &owners),
  ] {
    assert_eq!(
      config(shadow, "current_config"),
      json!({ "brightness": 40 }),
      "{reader}"
    );
    assert_eq!(shadow["current_version"], json!(1), "{reader}");
    assert_eq!(
      config(shadow, "target_config"),
      json!({ "brightness": 80 }),
      "{reader}"
    );
    assert_eq!(shadow["target_version"], json!(2), "{reader}");
  }
}

#[rstest]
#[case::nothing("")]
#[case::half_an_object(r#"{"current_config":{},"#)]
#[case::a_list("[]")]
#[case::no_version(r#"{"current_config":{"brightness":40}}"#)]
#[case::no_config(r#"{"current_version":1}"#)]
#[case::a_version_in_quotes(r#"{"current_config":{"brightness":40},"current_version":"1"}"#)]
#[case::half_a_version(r#"{"current_config":{"brightness":40},"current_version":1.5}"#)]
fn a_malformed_report_is_refused_and_not_kept(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] report: &str,
) {
  let pigeon = new_pigeon(&new_customer);
  let before = read_shadow(&pigeon);

  let bearer = pigeon.bearer();
  let headers = [("Authorization", bearer.as_str())];
  let reply = pigeon.send_as(&headers, "POST", "/shadow", Some(report));

  assert_eq!(reply.status, 400);
  assert!(
    serde_json::from_str::<Value>(&reply.text).is_err(),
    "an error is plain text, not JSON"
  );
  assert_eq!(read_shadow(&pigeon), before);
}

/// Who asks for a device's shadow without the device's own bearer token.
enum Stranger {
  NoToken,
  Malformed(&'static str),
  NeighboursToken,
  /// The right token, in the form only the values route takes.
  BasicPassword,
  /// The owner's session, which a device route does not look at.
  OwnersSession,
}

#[rstest]
#[case::with_no_token(Stranger::NoToken)]
#[case::with_an_empty_token(Stranger::Malformed("Bearer "))]
#[case::with_a_made_up_token(Stranger::Malformed("Bearer never-a-token"))]
#[case::with_another_scheme(Stranger::Malformed("Digest never-a-token"))]
#[case::with_another_pigeons_token(Stranger::NeighboursToken)]
#[case::with_the_token_as_a_basic_password(Stranger::BasicPassword)]
#[case::with_the_owners_session(Stranger::OwnersSession)]
fn a_stranger_cannot_use_a_devices_shadow(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] stranger: Stranger,
  #[values("GET", "POST")] method: &str,
) {
  let pigeon = new_pigeon(&new_customer);
  let before = read_shadow(&pigeon);
  let report = json!({ "current_config": { "brightness": 40 }, "current_version": 1 });
  let body = (method == "POST").then_some(&report);

  let with = |authorization: &str| {
    let headers = [("Authorization", authorization)];
    let body = body.map(Value::to_string);
    pigeon.send_as(&headers, method, "/shadow", body.as_deref())
  };
  let reply = match stranger {
    Stranger::NoToken => pigeon.send_with_token(None, method, "/shadow", body),
    Stranger::Malformed(authorization) => with(authorization),
    Stranger::NeighboursToken => with(&new_pigeon(&new_customer).bearer()),
    Stranger::BasicPassword => with(&basic("device", &pigeon.token)),
    Stranger::OwnersSession => new_customer.send(
      method,
      &format!("/device/pigeons/{}/shadow", pigeon.id),
      body,
    ),
  };

  assert_eq!(reply.status, 401);
  assert_eq!(read_shadow(&pigeon), before);
}

/// 401 and not 500, so that the device takes it as final and does not try for ever.
#[rstest]
#[case::that_reads("GET", None)]
#[case::that_reports("POST", Some(json!({ "current_config": {}, "current_version": 0 })))]
fn a_deleted_device_is_refused(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] method: &str,
  #[case] body: Option<Value>,
) {
  let pigeon = new_pigeon(&new_customer);
  let first = pigeon.send(method, "/shadow", body.as_ref());
  assert_eq!(first.status, 200, "the status before the deletion");
  new_customer
    .send("DELETE", &format!("/pigeons/{}", pigeon.id), None)
    .expect_status(200);

  let reply = pigeon.send(method, "/shadow", body.as_ref());

  assert_eq!(reply.status, 401);
}

#[rstest]
fn a_malformed_pigeon_id_is_a_bad_request(
  #[from(timed)] _timed: Timed,
  #[values("GET", "POST")] method: &str,
  #[values("porch-light", "0123abcd")] id: &str,
) {
  let address = api(&format!("/device/pigeons/{id}/shadow"));
  let report = json!({ "current_config": {}, "current_version": 0 });

  let headers = [("Authorization", "Bearer never-a-token")];
  let reply = send(
    method,
    &address,
    &headers,
    (method == "POST").then_some(&report),
  );

  assert_eq!(reply.status, 400);
}

/// The owner sees when the device last made contact. A report refused for its body is contact, since
/// it came with the right token.
#[rstest]
#[case::a_read("GET", None)]
#[case::a_report("POST", Some(r#"{"current_config":{},"current_version":0}"#))]
#[case::a_malformed_report("POST", Some("{"))]
fn a_device_with_its_own_token_is_seen(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] method: &str,
  #[case] body: Option<&str>,
) {
  let pigeon = new_pigeon(&new_customer);
  let last_seen = || {
    let pigeon = new_customer.send("GET", &format!("/pigeons/{}", pigeon.id), None);
    let pigeon = pigeon.expect_status(200).json();
    pigeon["last_seen_at"].as_str().map(unix_seconds)
  };

  let headers = [("Authorization", "Bearer never-a-token")];
  pigeon.send_as(&headers, method, "/shadow", body);
  assert_eq!(last_seen(), None, "after a request with a wrong token");

  let before = now();
  let bearer = pigeon.bearer();
  let headers = [("Authorization", bearer.as_str())];
  pigeon.send_as(&headers, method, "/shadow", body);
  let seen = last_seen().expect("the device was seen");
  assert!(
    (before..=now()).contains(&seen),
    "last seen at {seen}, not when it made contact"
  );
}

fn read_shadow(pigeon: &Pigeon) -> Value {
  pigeon
    .send("GET", "/shadow", None)
    .expect_status(200)
    .json()
}

fn set_target(owner: &Customer, pigeon: &Pigeon, target: &Value) {
  owner
    .send(
      "PUT",
      &format!("/pigeons/{}/shadow", pigeon.id),
      Some(&json!({ "target_config": target })),
    )
    .expect_status(200);
}

/// One of a shadow's two configs, which come as JSON text inside the JSON.
fn config(shadow: &Value, field: &str) -> Value {
  let text = shadow[field].as_str().expect("a config is text");
  serde_json::from_str(text).expect("a config holds JSON")
}
