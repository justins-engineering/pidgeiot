//! The service-internal routes, called the way a terminator and Kratos call them.
//!
//! No message here may hold a secret, a key or a token.

use proptest::prelude::*;
use serde_json::{Value, json};

use crate::customer::{Customer, Pigeon};
use crate::db::db;
use crate::device::token_in;
use crate::http::{Reply, send, send_text};
use crate::stack;

/// A registered device that also has a pre-shared key. It has no `Debug`, because it holds both.
pub struct KeyedPigeon {
  /// The device and its token.
  pub pigeon: Pigeon,
  /// The key its handshake uses. Never print it.
  pub key: String,
}

impl KeyedPigeon {
  /// Whether this text gives away the key or the token.
  pub fn is_shown_in(&self, text: &str) -> bool {
    text.contains(&self.key) || text.contains(&self.pigeon.token)
  }
}

/// Registers a device over `Coap` or `Mqtt`, the transports that give it a pre-shared key.
pub fn new_keyed_pigeon(customer: &Customer, transport: &str) -> KeyedPigeon {
  let body = json!({
    "flock_id": customer.new_flock("Porch lights"),
    "name": "Porch light",
    "connector": { transport: { "endpoint": "", "token": "" } },
  });
  let reply = customer.send("POST", "/flock/pigeons", Some(&body));
  let pigeon = &reply.expect_status(201).json()["pigeon"];
  let key = pigeon["connector"][transport]["tls_psk_secret"].as_str();
  KeyedPigeon {
    pigeon: Pigeon {
      id: pigeon["id"]
        .as_str()
        .expect("a pigeon has an id")
        .to_owned(),
      token: token_in(pigeon, transport),
    },
    key: key
      .filter(|key| !key.is_empty())
      .expect("the pigeon has a key")
      .to_owned(),
  }
}

/// The secret a terminator looks keys up with. Never print it.
pub fn terminator_secret() -> String {
  stack::variable("TEST_COAP_SERVICE_SECRET")
}

/// The secret Kratos's hooks carry. Never print it.
pub fn hook_secret() -> String {
  stack::variable("TEST_KRATOS_HOOK_SECRET")
}

/// Looks up the key of a pigeon as a terminator does, with the right secret. The route has two
/// names, `device-psk` and `coap-psk`.
pub fn look_up_key(name: &str, id: &str) -> Reply {
  let bearer = format!("Bearer {}", terminator_secret());
  look_up_key_as(name, &[("Authorization", &bearer)], id)
}

/// Looks up the key of a pigeon under one of the route's names, with exactly these headers.
pub fn look_up_key_as(name: &str, headers: &[(&str, &str)], id: &str) -> Reply {
  let address = stack::api(&format!("/internal/{name}/{id}"));
  send("GET", &address, headers, None)
}

/// Posts to `/internal/consent` or `/internal/signup` as Kratos does, with the right secret.
pub fn post_hook(hook: &str, body: &Value) -> Reply {
  post_hook_with(hook, Some(&hook_secret()), &body.to_string())
}

/// Posts to one of Kratos's hooks with another secret, or with none, and a body of any text.
pub fn post_hook_with(hook: &str, secret: Option<&str>, body: &str) -> Reply {
  let headers: Vec<_> = secret
    .iter()
    .map(|secret| ("X-Kratos-Hook-Secret", *secret))
    .collect();
  post_hook_as(hook, &headers, body)
}

/// Posts to one of Kratos's hooks with exactly these headers.
pub fn post_hook_as(hook: &str, headers: &[(&str, &str)], body: &str) -> Reply {
  let address = stack::api(&format!("/internal/{hook}"));
  send_text("POST", &address, headers, Some(body))
}

/// A service secret, by how it is wrong. It holds no secret, so a failing input can be printed.
#[derive(Clone, Debug)]
pub enum WrongSecret {
  /// No secret at all.
  Missing,
  /// The right one, cut off at this place.
  CutOff(prop::sample::Index),
  /// The right one with the character at this place exchanged for another.
  OneCharacterOff(prop::sample::Index),
  /// The right one with this after it.
  WithMore(String),
  /// Text that never was a secret.
  MadeUp(String),
}

impl WrongSecret {
  /// The secret to send. Never print it.
  pub fn secret(&self, right: &str) -> Option<String> {
    match self {
      Self::Missing => None,
      Self::CutOff(place) => Some(right[..=place.index(right.len() - 1)].to_owned()),
      Self::OneCharacterOff(place) => {
        let mut secret = right.to_owned().into_bytes();
        let place = place.index(secret.len());
        secret[place] = if secret[place] == b'0' { b'1' } else { b'0' };
        Some(String::from_utf8(secret).expect("the run's secrets are plain ASCII"))
      }
      Self::WithMore(more) => Some(format!("{right}{more}")),
      Self::MadeUp(text) => Some(text.clone()),
    }
  }
}

/// Every kind of wrong service secret.
pub fn wrong_secret() -> impl Strategy<Value = WrongSecret> {
  let place = any::<prop::sample::Index>;
  prop_oneof![
    1 => Just(WrongSecret::Missing),
    2 => place().prop_map(WrongSecret::CutOff),
    3 => place().prop_map(WrongSecret::OneCharacterOff),
    2 => "[!-~]{1,20}".prop_map(WrongSecret::WithMore),
    3 => "[!-~]{1,120}".prop_map(WrongSecret::MadeUp),
  ]
}

/// The id of an account no test or run has used.
pub fn new_identity() -> String {
  let row = db()
    .query_one("SELECT gen_random_uuid()::text", &[])
    .expect("the database makes an id");
  row.get(0)
}

/// An account that has allowed marketing mail.
pub fn granted_identity() -> String {
  let identity = new_identity();
  let grant = json!({ "identity_id": identity, "granted": true, "source": "registration" });
  let reply = post_hook("consent", &grant).expect_status(200);
  assert_eq!(reply.text, "recorded", "the first grant of a new account");
  identity
}

/// What is on record about this account's consent, oldest first, for every purpose.
pub fn consent_record(identity: &str) -> Value {
  let row = db()
    .query_one(
      "SELECT coalesce(jsonb_agg(jsonb_build_object(
         'purpose', purpose, 'kind', kind, 'source', source, 'notice_version', notice_version,
         'flow_id', flow_id, 'org_id', org_id, 'ip', ip, 'user_agent', user_agent
       ) ORDER BY seq), '[]')::text
       FROM consent_events WHERE identity_id = $1::text::uuid",
      &[&identity],
    )
    .expect("the consent record can be read");
  serde_json::from_str(row.get(0)).expect("Postgres writes JSON")
}

/// How many times this account waits for the digest of new accounts.
pub fn queued_sign_ups(identity: &str) -> i64 {
  let row = db()
    .query_one(
      "SELECT count(*) FROM signup_events WHERE identity_id = $1::text::uuid",
      &[&identity],
    )
    .expect("the queue of new accounts can be read");
  row.get(0)
}
