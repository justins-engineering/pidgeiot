//! The owner gives a device a new token, `POST /pigeons/:id/token/refresh`.
//!
//! Each test that creates a pigeon has a customer of its own, because the free plan stops at ten.
//!
//! No message here may hold a token, so tokens and secrets are compared with `assert!`.

use rstest::rstest;
use serde_json::{Value, json};
use support::db::unix_seconds;
use support::device::{new_pigeon_in, token_in};
use support::http::{Reply, send};
use support::stack::{api, variable};
use support::timing::now;
use support::{Customer, Pigeon, Timed, new_customer, new_pigeon, shared_customer, timed};

#[rstest]
fn a_new_token_works_and_the_old_one_stops(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let old = new_pigeon(&new_customer);
  new_customer
    .send(
      "PUT",
      &format!("/pigeons/{}/shadow", old.id),
      Some(&json!({ "target_config": { "item.status": "FULL" } })),
    )
    .expect_status(200);
  assert_eq!(statuses(&old), [200, 200, 200], "the old token before");

  let reply = refresh(&new_customer, &old);

  assert_eq!(reply.status, 200);
  let answered = reply.json();
  assert_eq!(answered["id"], json!(old.id));
  assert_eq!(answered["name"], json!("Porch light"));
  let new = Pigeon {
    id: old.id.clone(),
    token: token_in(&answered, "Https"),
  };
  assert!(new.token != old.token, "the token is the old one");
  assert_eq!(statuses(&new), [200, 200, 200], "the new token");
  assert_eq!(statuses(&old), [401, 401, 401], "the old token after");
  let values = new.send("GET", "/values", None).json();
  assert_eq!(values, json!({ "status": "FULL" }), "the config is kept");
}

/// 69 bytes in unpadded base64url: a version, the expiry in little-endian seconds, a signature.
#[rstest]
fn a_new_token_expires_when_the_answer_says(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let pigeon = new_pigeon(&new_customer);

  let answered = refresh(&new_customer, &pigeon).expect_status(200).json();

  let token = from_base64url(&token_in(&answered, "Https"));
  assert_eq!(token.len(), 69);
  assert_eq!(token[0], 1, "the version");
  let expiry = u32::from_le_bytes([token[1], token[2], token[3], token[4]]);
  let shown = answered["token_expires_at"]
    .as_str()
    .expect("the answer has the expiry");
  assert_eq!(i64::from(expiry), unix_seconds(shown));
  assert!(i64::from(expiry) > now(), "the new token has expired");
}

#[rstest]
fn a_new_token_is_shown_only_once(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let pigeon = new_pigeon(&new_customer);
  let answered = refresh(&new_customer, &pigeon).expect_status(200).json();
  let token = token_in(&answered, "Https");

  let batch = json!([pigeon.id]);
  let reads = [
    ("GET", format!("/pigeons/{}", pigeon.id), None),
    ("GET", format!("/pigeons/{}/detail", pigeon.id), None),
    ("POST", String::from("/pigeons/batch"), Some(&batch)),
  ];
  for (method, route, body) in reads {
    let reply = new_customer.send(method, &route, body).expect_status(200);
    assert!(reply.text.contains(&pigeon.id), "{route} shows the pigeon");
    assert!(!reply.text.contains(&token), "{route} shows the token");
  }
}

/// Who may not give a pigeon a new token.
enum Stranger {
  NoSession,
  MadeUpSession,
  /// The device itself, with its own token.
  Device,
  AnotherCustomer,
  /// Another customer the owner let in, but not as an owner.
  Member,
}

#[rstest]
#[case::nobody(Stranger::NoSession, 401)]
#[case::a_made_up_session(Stranger::MadeUpSession, 401)]
#[case::the_device(Stranger::Device, 401)]
#[case::another_customer(Stranger::AnotherCustomer, 403)]
#[case::a_member(Stranger::Member, 403)]
fn a_stranger_cannot_refresh_a_token(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[from(shared_customer)] other: &Customer,
  #[case] stranger: Stranger,
  #[case] status: u16,
) {
  let pigeon = new_pigeon(&new_customer);
  let address = api(&format!("/pigeons/{}/token/refresh", pigeon.id));

  let reply = match stranger {
    Stranger::NoSession => send("POST", &address, &[], None),
    Stranger::MadeUpSession => {
      let headers = [("Cookie", "ory_kratos_session=never-a-session")];
      send("POST", &address, &headers, None)
    }
    Stranger::Device => {
      let bearer = pigeon.bearer();
      send("POST", &address, &[("Authorization", &bearer)], None)
    }
    Stranger::AnotherCustomer => refresh(other, &pigeon),
    Stranger::Member => {
      let entry = json!({ "entity_id": user_id(other), "role": "member" });
      new_customer
        .send("POST", &format!("/pigeons/{}/acl", pigeon.id), Some(&entry))
        .expect_status(200);
      other
        .send("GET", &format!("/pigeons/{}", pigeon.id), None)
        .expect_status(200);
      refresh(other, &pigeon)
    }
  };

  assert_eq!(reply.status, status);
  assert_eq!(statuses(&pigeon), [200, 200, 200], "the device's own token");
}

/// 403 and not 404: a deleted pigeon has no owner left.
#[rstest]
fn a_deleted_pigeon_gets_no_new_token(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let pigeon = new_pigeon(&new_customer);
  new_customer
    .send("DELETE", &format!("/pigeons/{}", pigeon.id), None)
    .expect_status(200);

  assert_eq!(refresh(&new_customer, &pigeon).status, 403);
}

#[rstest]
fn a_malformed_pigeon_id_is_a_bad_request(
  #[from(timed)] _timed: Timed,
  #[from(shared_customer)] customer: &Customer,
  #[values("porch-light", "0123abcd")] id: &str,
) {
  let reply = customer.send("POST", &format!("/pigeons/{id}/token/refresh"), None);

  assert_eq!(reply.status, 400);
}

/// A device over CoAP or MQTT also signs in with a pre-shared key, which the services in front of
/// the backend look up. The refresh changes both.
#[rstest]
fn a_refresh_also_changes_the_pre_shared_key(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[values("Coap", "Mqtt")] transport: &str,
) {
  let flock = new_customer.new_flock("Porch lights");
  let pigeon = new_pigeon_in(&new_customer, &flock, transport);
  let before = look_up_key(&pigeon);
  assert!(before["token"] == json!(pigeon.token), "the first token");

  let answered = refresh(&new_customer, &pigeon).expect_status(200).json();

  let shown = &answered["connector"][transport];
  assert_eq!(shown["tls_psk_identity"], json!(pigeon.id));
  let key = shown["tls_psk_secret"].as_str().expect("a key is text");
  assert!(
    key.len() == 32 && key.bytes().all(|byte| byte.is_ascii_hexdigit()),
    "the key is not 32 hex digits"
  );
  assert!(before["secret"] != json!(key), "the key is the old one");
  let after = look_up_key(&pigeon);
  assert!(after["secret"] == json!(key), "the old key is still found");
  assert!(after["token"] == shown["token"], "the old token is found");
}

fn refresh(customer: &Customer, pigeon: &Pigeon) -> Reply {
  customer.send(
    "POST",
    &format!("/pigeons/{}/token/refresh", pigeon.id),
    None,
  )
}

/// What a device is answered with this token when it reads its shadow, reports it and polls its
/// values.
fn statuses(pigeon: &Pigeon) -> [u16; 3] {
  let report = json!({ "current_config": {}, "current_version": 0 });
  [
    pigeon.send("GET", "/shadow", None).status,
    pigeon.send("POST", "/shadow", Some(&report)).status,
    pigeon.send("GET", "/values", None).status,
  ]
}

fn user_id(customer: &Customer) -> Value {
  let flock = customer.send("POST", "/flocks", Some(&json!({ "name": "Porch lights" })));
  flock.expect_status(201).json()["user_id"].clone()
}

fn look_up_key(pigeon: &Pigeon) -> Value {
  let bearer = format!("Bearer {}", variable("TEST_COAP_SERVICE_SECRET"));
  let address = api(&format!("/internal/device-psk/{}", pigeon.id));
  send("GET", &address, &[("Authorization", &bearer)], None)
    .expect_status(200)
    .json()
}

/// Decodes unpadded base64url (RFC 4648 section 5). The failure message does not hold the text.
fn from_base64url(text: &str) -> Vec<u8> {
  let mut bytes = Vec::with_capacity(text.len() * 3 / 4);
  let (mut bits, mut held) = (0u32, 0);
  for letter in text.bytes() {
    let value = match letter {
      b'A'..=b'Z' => letter - b'A',
      b'a'..=b'z' => letter - b'a' + 26,
      b'0'..=b'9' => letter - b'0' + 52,
      b'-' => 62,
      b'_' => 63,
      _ => panic!("the token is not base64url"),
    };
    bits = bits << 6 | u32::from(value);
    held += 6;
    if held >= 8 {
      held -= 8;
      bytes.push((bits >> held & 0xff) as u8);
    }
  }
  bytes
}
