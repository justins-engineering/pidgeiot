//! More ways to call a device's routes, and more kinds of pigeon to call them for.

use proptest::prelude::*;
use serde_json::{Value, json};

use crate::customer::{Customer, Pigeon};
use crate::http::{Reply, send_text};
use crate::stack;

impl Pigeon {
  /// Calls one of this pigeon's device routes with exactly these headers and this body.
  pub fn send_as(
    &self,
    headers: &[(&str, &str)],
    method: &str,
    route: &str,
    body: Option<&str>,
  ) -> Reply {
    let address = stack::api(&format!("/device/pigeons/{}{route}", self.id));
    send_text(method, &address, headers, body)
  }

  /// The `Authorization` header of a device that sends its token as a bearer. Never print it.
  pub fn bearer(&self) -> String {
    format!("Bearer {}", self.token)
  }
}

/// Registers a device in a flock that exists, over the transport of this name, such as `Coap`.
pub fn new_pigeon_in(customer: &Customer, flock: &str, transport: &str) -> Pigeon {
  let body = json!({
    "flock_id": flock,
    "name": "Porch light",
    "connector": { transport: { "endpoint": "", "token": "" } },
  });
  let reply = customer.send("POST", "/flock/pigeons", Some(&body));
  let pigeon = &reply.expect_status(201).json()["pigeon"];
  Pigeon {
    id: filled(&pigeon["id"], "id"),
    token: token_in(pigeon, transport),
  }
}

/// The token in a pigeon the backend answered with. The failure message does not hold the reply.
pub fn token_in(pigeon: &Value, transport: &str) -> String {
  filled(&pigeon["connector"][transport]["token"], "token")
}

fn filled(value: &Value, what: &str) -> String {
  match value.as_str() {
    Some(text) if !text.is_empty() => text.to_owned(),
    _ => panic!("the pigeon has no {what}"),
  }
}

/// Creates an organization with a flock in it, and returns their ids. Usage is shown only for an
/// organization. A free account may own one.
pub fn new_organization(customer: &Customer) -> (String, String) {
  let org = customer.send(
    "POST",
    "/orgs",
    Some(&json!({ "name": "Porch Lights Ltd" })),
  );
  let org = filled(&org.expect_status(201).json()["id"], "organization id");
  let flock = customer.new_flock("Porch lights");
  customer
    .send(
      "POST",
      &format!("/flocks/{flock}/transfer"),
      Some(&json!({ "org_id": org })),
    )
    .expect_status(200);
  (org, flock)
}

/// The `Authorization` header of a client that signs in with a user name and a password.
pub fn basic(user: &str, password: &str) -> String {
  format!("Basic {}", base64(format!("{user}:{password}").as_bytes()))
}

/// Base64 with padding, as RFC 4648 section 4 writes it.
pub fn base64(bytes: &[u8]) -> String {
  const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
  for three in bytes.chunks(3) {
    let byte = |place: usize| u32::from(three.get(place).copied().unwrap_or(0));
    let bits = byte(0) << 16 | byte(1) << 8 | byte(2);
    for place in 0..4 {
      if place <= three.len() {
        text.push(char::from(
          LETTERS[(bits >> (18 - 6 * place) & 63) as usize],
        ));
      } else {
        text.push('=');
      }
    }
  }
  text
}

/// A request's token, by how it is wrong. It holds no token, so a failing input can be printed.
#[derive(Clone, Debug)]
pub enum WrongToken {
  /// No token at all.
  Missing,
  /// The valid token of another pigeon of the same customer.
  Neighbours,
  /// This pigeon's token with the character at this place exchanged for another.
  OneCharacterOff(prop::sample::Index),
  /// Text that never was a token.
  MadeUp(String),
}

impl WrongToken {
  /// The token to send. Never print it.
  pub fn token(&self, pigeon: &Pigeon, neighbour: &Pigeon) -> Option<String> {
    match self {
      Self::Missing => None,
      Self::Neighbours => Some(neighbour.token.clone()),
      Self::OneCharacterOff(place) => {
        let mut token = pigeon.token.clone().into_bytes();
        let place = place.index(token.len());
        token[place] = if token[place] == b'A' { b'B' } else { b'A' };
        Some(String::from_utf8(token).expect("a token is plain ASCII"))
      }
      Self::MadeUp(text) => Some(text.clone()),
    }
  }
}

/// Every kind of wrong token.
pub fn wrong_token() -> impl Strategy<Value = WrongToken> {
  prop_oneof![
    1 => Just(WrongToken::Missing),
    1 => Just(WrongToken::Neighbours),
    3 => any::<prop::sample::Index>().prop_map(WrongToken::OneCharacterOff),
    3 => "[!-~]{1,120}".prop_map(WrongToken::MadeUp),
  ]
}
