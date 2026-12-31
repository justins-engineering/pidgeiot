//! A customer who signed up the way the dashboard does it, and their pigeons.

use std::fs::File;
use std::io::Read;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use rstest::fixture;
use serde_json::{Value, json};

use crate::http::{HandWritten, Reply, send, send_bytes, send_text};
use crate::mail;
use crate::stack;

/// A signed-in customer. It has no `Debug`, because it holds a session.
pub struct Customer {
  /// The address they signed up with.
  pub email: String,
  cookies: Cookies,
}

impl Customer {
  /// Signs up, proves the address with the mailed code, signs in and accepts the terms.
  pub fn sign_up() -> Self {
    let email = format!("customer-{}@example.com", unique());
    let password = random_password();
    let mut cookies = Cookies::default();

    // Sign-up has two steps. Kratos answers 400 to the first and shows the next step's fields.
    let first = Flow::start("registration", &mut cookies);
    let reply = first.submit(
      json!({ "method": "profile", "traits": { "email": email } }),
      &mut cookies,
    );
    let second = Flow(reply.json());
    assert!(
      reply.status == 400 && second.field("password").is_some(),
      "sign-up did not go on to the password, status {}: {}",
      reply.status,
      mail::form_messages(&second.0)
    );
    let signed_up = second.finish(
      json!({ "method": "password", "password": password, "traits": { "email": email } }),
      &mut cookies,
    );

    let verification = signed_up["continue_with"]
      .as_array()
      .into_iter()
      .flatten()
      .find(|next| next["action"] == "show_verification_ui")
      .and_then(|next| next["flow"]["id"].as_str())
      .expect("sign-up goes on to the verification of the address");
    let verification = Flow::open("verification", verification, &mut cookies);
    let code = mail::verification_code(&email);
    let verified = verification.finish(json!({ "method": "code", "code": code }), &mut cookies);
    assert_eq!(
      verified["state"],
      "passed_challenge",
      "the mailed code did not verify the address: {}",
      mail::form_messages(&verified)
    );

    Flow::start("login", &mut cookies).finish(
      json!({ "method": "password", "identifier": email, "password": password }),
      &mut cookies,
    );
    assert!(
      cookies.has("ory_kratos_session"),
      "signing in gave no session cookie"
    );

    let customer = Self { email, cookies };
    customer
      .send("POST", "/account/terms", None)
      .expect_status(200);
    customer
  }

  /// Calls a backend route with this customer's session.
  pub fn send(&self, method: &str, route: &str, body: Option<&Value>) -> Reply {
    let cookies = self.cookies.header();
    send(method, &stack::api(route), &[("Cookie", &cookies)], body)
  }

  /// Calls a backend route with this customer's session and a body that need not be valid JSON.
  pub fn send_text(&self, method: &str, route: &str, body: Option<&str>) -> Reply {
    let cookies = self.cookies.header();
    send_text(method, &stack::api(route), &[("Cookie", &cookies)], body)
  }

  /// Calls a backend route with this customer's session and a body of raw bytes.
  pub fn send_bytes(&self, method: &str, route: &str, body: &[u8]) -> Reply {
    let cookies = self.cookies.header();
    send_bytes(method, &stack::api(route), &[("Cookie", &cookies)], body)
  }

  /// Calls a backend route with this customer's session, more headers and a body of raw bytes.
  pub fn send_with(
    &self,
    headers: &[(&str, &str)],
    method: &str,
    route: &str,
    body: &[u8],
  ) -> Reply {
    let cookies = self.cookies.header();
    let mut all = vec![("Cookie", cookies.as_str())];
    all.extend(headers);
    send_bytes(method, &stack::api(route), &all, body)
  }

  /// Starts a request by hand with this customer's session and exactly these more headers. The
  /// caller writes the body.
  pub fn start(&self, headers: &[(&str, &str)], method: &str, route: &str) -> HandWritten {
    let cookies = self.cookies.header();
    let mut all = vec![("Cookie", cookies.as_str())];
    all.extend(headers);
    HandWritten::start(method, &stack::api(route), &all)
  }

  /// Creates a flock and returns its id.
  pub fn new_flock(&self, name: &str) -> String {
    let reply = self.send("POST", "/flocks", Some(&json!({ "name": name })));
    reply.expect_status(201).json()["id"]
      .as_str()
      .expect("a new flock has an id")
      .to_owned()
  }
}

/// One customer for the whole run, for tests that only read or add a flock.
#[fixture]
#[once]
pub fn shared_customer() -> Customer {
  Customer::sign_up()
}

/// A customer of the test's own, for a test that creates pigeons or changes the account: the free
/// plan's limits would run out on a shared one.
#[fixture]
pub fn new_customer() -> Customer {
  Customer::sign_up()
}

/// A registered device. It has no `Debug`, because it holds its token.
pub struct Pigeon {
  /// The id its routes carry.
  pub id: String,
  /// What the device signs in with. Never print it.
  pub token: String,
}

impl Pigeon {
  /// Calls one of this pigeon's device routes with its own token.
  pub fn send(&self, method: &str, route: &str, body: Option<&Value>) -> Reply {
    self.send_with_token(Some(&self.token), method, route, body)
  }

  /// Calls one of this pigeon's device routes with another token, or with none.
  pub fn send_with_token(
    &self,
    token: Option<&str>,
    method: &str,
    route: &str,
    body: Option<&Value>,
  ) -> Reply {
    let address = stack::api(&format!("/device/pigeons/{}{route}", self.id));
    match token.map(|token| format!("Bearer {token}")) {
      Some(bearer) => send(method, &address, &[("Authorization", &bearer)], body),
      None => send(method, &address, &[], body),
    }
  }
}

/// Registers a device over HTTPS in a new flock.
///
/// The endpoint in the reply says `https`, which the local backend does not speak, so it is unused.
pub fn new_pigeon(customer: &Customer) -> Pigeon {
  let body = json!({
    "flock_id": customer.new_flock("Porch lights"),
    "name": "Porch light",
    "connector": { "Https": { "endpoint": "", "token": "" } },
  });
  let reply = customer.send("POST", "/flock/pigeons", Some(&body));
  let pigeon = &reply.expect_status(201).json()["pigeon"];
  let text = |value: &Value, what: &str| match value.as_str() {
    Some(text) if !text.is_empty() => text.to_owned(),
    _ => panic!("a new pigeon has no {what}"),
  };
  Pigeon {
    id: text(&pigeon["id"], "id"),
    token: text(&pigeon["connector"]["Https"]["token"], "token"),
  }
}

/// One of Kratos's forms, as its public API describes it.
struct Flow(Value);

impl Flow {
  /// Asks for a new form. Kratos's browser flow, since the backend takes only a session cookie.
  fn start(kind: &str, cookies: &mut Cookies) -> Self {
    Self::get(&format!("/self-service/{kind}/browser"), cookies)
  }

  /// Fetches a form Kratos has already made.
  fn open(kind: &str, id: &str, cookies: &mut Cookies) -> Self {
    Self::get(&format!("/self-service/{kind}/flows?id={id}"), cookies)
  }

  fn get(route: &str, cookies: &mut Cookies) -> Self {
    let address = stack::address("TEST_KRATOS_URL") + route;
    Self(
      cookies
        .send("GET", &address, None)
        .expect_status(200)
        .json(),
    )
  }

  /// The form field with this name.
  fn field(&self, name: &str) -> Option<&Value> {
    let nodes = self.0["ui"]["nodes"].as_array()?;
    nodes
      .iter()
      .map(|node| &node["attributes"])
      .find(|field| field["name"] == name)
  }

  /// Sends the filled-in fields with the form's own `csrf_token`.
  fn submit(&self, mut fields: Value, cookies: &mut Cookies) -> Reply {
    let csrf = self
      .field("csrf_token")
      .expect("a Kratos form has a csrf_token");
    fields["csrf_token"] = csrf["value"].clone();
    let action = self.0["ui"]["action"]
      .as_str()
      .expect("a Kratos form has an action");
    cookies.send("POST", action, Some(&fields))
  }

  /// Sends the form's last step, which Kratos answers with 200.
  fn finish(&self, fields: Value, cookies: &mut Cookies) -> Value {
    let reply = self.submit(fields, cookies);
    let body = reply.json();
    assert_eq!(
      reply.status,
      200,
      "Kratos refused a form: {}",
      mail::form_messages(&body)
    );
    body
  }
}

/// The cookies of one customer, by name.
#[derive(Default)]
struct Cookies(Vec<(String, String)>);

impl Cookies {
  /// Calls Kratos as a page script does, and keeps the cookies it sets.
  fn send(&mut self, method: &str, address: &str, body: Option<&Value>) -> Reply {
    let cookies = self.header();
    let mut headers = vec![("Accept", "application/json")];
    if !cookies.is_empty() {
      headers.push(("Cookie", &cookies));
    }
    let reply = send(method, address, &headers, body);
    for line in &reply.set_cookies {
      let pair = line.split(';').next().unwrap_or_default();
      if let Some((name, value)) = pair.split_once('=') {
        self.0.retain(|(kept, _)| kept != name);
        // Kratos takes a cookie back by setting it empty.
        if !value.is_empty() {
          self.0.push((name.to_owned(), value.to_owned()));
        }
      }
    }
    reply
  }

  fn has(&self, name: &str) -> bool {
    self.0.iter().any(|(kept, _)| kept == name)
  }

  fn header(&self) -> String {
    let pairs: Vec<_> = self.0.iter().map(|(n, v)| format!("{n}={v}")).collect();
    pairs.join("; ")
  }
}

/// A name no other test or run has used.
fn unique() -> String {
  static COUNT: AtomicU32 = AtomicU32::new(0);
  let now = SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .expect("the clock is past 1970");
  format!(
    "{}-{}-{}",
    now.as_nanos(),
    std::process::id(),
    COUNT.fetch_add(1, Ordering::Relaxed)
  )
}

/// A random password with the digit, the capital and the small letter the sign-up form asks for.
fn random_password() -> String {
  let mut bytes = [0u8; 16];
  File::open("/dev/urandom")
    .and_then(|mut source| source.read_exact(&mut bytes))
    .expect("the system gives random bytes");
  let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
  format!("Aa1{hex}")
}
