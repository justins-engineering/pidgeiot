//! Set-up helpers for the API tests in `tests/api`.
//!
//! They drive the local stack: `infra/docker-compose.yml`, and `wrangler dev` as the root
//! `CLAUDE.md` starts it, its output kept in the file `API_LOG` names. Accounts come from the dev
//! Kratos's admin API, organizations, flocks and pigeons from the API itself, and memberships
//! from SQL. `wrangler dev` also takes `--test-scheduled`. With both up:
//! `API_LOG=<file> cargo test -p api-tests`.

use std::time::{Duration, Instant};

use postgres::{Client, NoTls};
use serde_json::{Value, json};
use ureq::Agent;
use uuid::Uuid;

const API: &str = "http://127.0.0.1:8787";
const KRATOS: &str = "http://127.0.0.1:4433";
const KRATOS_ADMIN: &str = "http://127.0.0.1:4434";
const STORE: &str = "postgres://kratos:secret@127.0.0.1:5432/dovecote";
/// The dashboard origin the dev backend answers.
const ORIGIN: &str = "http://localhost:4455";
/// Where `wrangler dev --test-scheduled` runs the five-minute sweeps on request.
const SCHEDULED: &str = "http://127.0.0.1:8787/__scheduled?cron=*/5+*+*+*+*";
/// The board of every pigeon and firmware image made here.
const BOARD: &str = "test_board";
/// How long two requests may take to reach a row held by a test.
const LOCK_WAIT: Duration = Duration::from_secs(10);
/// How long a mail may take to be captured.
const MAIL_WAIT: Duration = Duration::from_secs(10);
/// How long the outcome of a change may take to reach the record.
const RECORD_WAIT: Duration = Duration::from_secs(5);
/// How long a flock's config may take to reach a pigeon through the queue.
const FLOCK_WAIT: Duration = Duration::from_secs(20);

/// An answer: the status, and the body as raw JSON (a plain-text body is a JSON string).
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
  pub status: u16,
  pub body: Value,
  /// The cookies it set, as `name=value`.
  cookies: Vec<String>,
}

impl Answer {
  /// The body of an answer set-up cannot go on without.
  pub fn ok(self) -> Value {
    assert!(self.status < 300, "set-up was refused: {self:?}");
    self.body
  }
}

fn agent() -> Agent {
  Agent::config_builder()
    .http_status_as_error(false)
    .proxy(None)
    .timeout_global(Some(Duration::from_secs(30)))
    .build()
    .into()
}

/// Sends one request, with a JSON body when there is one.
fn send(
  agent: &Agent,
  method: &str,
  url: &str,
  headers: &[(&str, &str)],
  body: Option<&Value>,
) -> Answer {
  let mut request = ureq::http::Request::builder()
    .method(method)
    .uri(url)
    .header("Accept", "application/json");
  for (name, value) in headers {
    request = request.header(*name, *value);
  }
  let sent = match body {
    Some(body) => {
      let request = request.header("Content-Type", "application/json");
      agent.run(request.body(body.to_string()).expect("a valid request"))
    }
    None => agent.run(request.body(()).expect("a valid request")),
  };
  answer(sent.expect("the local stack is up"))
}

fn answer(mut answer: ureq::http::Response<ureq::Body>) -> Answer {
  let cookies = answer
    .headers()
    .get_all("Set-Cookie")
    .iter()
    .filter_map(|cookie| cookie.to_str().ok()?.split(';').next())
    .map(str::to_string)
    .collect();
  let text = answer.body_mut().read_to_string().expect("a readable body");
  Answer {
    status: answer.status().as_u16(),
    body: serde_json::from_str(&text).unwrap_or(Value::String(text)),
    cookies,
  }
}

/// A signed-in person with a verified address.
pub struct Person {
  pub id: String,
  pub email: String,
  cookie: String,
}

impl Person {
  /// Makes an account in the dev Kratos and signs it in.
  pub fn new(label: &str) -> Person {
    let email = format!("{label}-{}@example.com", Uuid::new_v4().simple());
    let password = Uuid::new_v4().to_string();
    let account = json!({
      "schema_id": "user",
      "traits": { "email": email },
      "credentials": { "password": { "config": { "password": password } } },
      "verifiable_addresses":
        [{ "value": email, "verified": true, "via": "email", "status": "completed" }],
    });
    let identity = send(
      &agent(),
      "POST",
      &format!("{KRATOS_ADMIN}/admin/identities"),
      &[],
      Some(&account),
    )
    .ok();

    let form = send(
      &agent(),
      "GET",
      &format!("{KRATOS}/self-service/login/browser"),
      &[],
      None,
    );
    let csrf = form.body["ui"]["nodes"]
      .as_array()
      .expect("form nodes")
      .iter()
      .find(|node| node["attributes"]["name"] == "csrf_token")
      .expect("a CSRF field")["attributes"]["value"]
      .clone();
    let signed_in = send(
      &agent(),
      "POST",
      form.body["ui"]["action"]
        .as_str()
        .expect("where the form goes"),
      &[("Cookie", &form.cookies.join("; "))],
      Some(&json!({
        "method": "password", "identifier": email, "password": password, "csrf_token": csrf,
      })),
    );
    let cookie = signed_in
      .cookies
      .iter()
      .find(|cookie| cookie.starts_with("ory_kratos_session="))
      .expect("a session cookie")
      .clone();

    Person {
      id: text(&identity["id"]),
      email,
      cookie,
    }
  }

  /// Sends one request to the API as this person.
  pub fn call(&self, method: &str, path: &str, body: Option<Value>) -> Answer {
    send(
      &agent(),
      method,
      &format!("{API}{path}"),
      &[("Cookie", &self.cookie), ("Origin", ORIGIN)],
      body.as_ref(),
    )
  }

  /// Makes a personal flock.
  pub fn new_flock(&self) -> String {
    let flock = self
      .call("POST", "/flocks", Some(json!({ "name": "Test flock" })))
      .ok();
    text(&flock["id"])
  }

  /// Uploads `bytes` as a firmware image for [`BOARD`], through `flock`.
  pub fn upload(&self, flock: &str, version: &str, bytes: &[u8]) -> Answer {
    self.upload_for(BOARD, flock, version, bytes)
  }

  /// Uploads `bytes` as a firmware image for `board`, through `flock`.
  pub fn upload_for(&self, board: &str, flock: &str, version: &str, bytes: &[u8]) -> Answer {
    let request = ureq::http::Request::builder()
      .method("POST")
      .uri(format!(
        "{API}/flocks/{flock}/firmware?version={version}&board={board}"
      ))
      .header("Cookie", &self.cookie)
      .header("Origin", ORIGIN)
      .body(bytes)
      .expect("a valid request");
    answer(agent().run(request).expect("the local stack is up"))
  }

  /// Registers an HTTPS pigeon of board [`BOARD`] in `flock`.
  pub fn new_pigeon(&self, flock: &str) -> Pigeon {
    let pigeon = self
      .call(
        "POST",
        "/flock/pigeons",
        Some(json!({
          "flock_id": flock,
          "name": "Test pigeon",
          "board": BOARD,
          "connector": { "Https": { "endpoint": "", "token": "" } },
        })),
      )
      .ok();
    Pigeon {
      id: text(&pigeon["pigeon"]["id"]),
      token: text(&pigeon["pigeon"]["connector"]["Https"]["token"]),
    }
  }
}

/// A pigeon, with the token its device holds.
pub struct Pigeon {
  pub id: String,
  token: String,
}

impl Pigeon {
  /// Reports readings as the device.
  pub fn report(&self, readings: Value) -> Answer {
    send(
      &agent(),
      "POST",
      &format!("{API}/device/pigeons/{}/telemetry", self.id),
      &[("Authorization", &format!("Bearer {}", self.token))],
      Some(&readings),
    )
  }
}

/// An organization on the Growth plan, granted by hand so its seats do not run out.
pub struct Org {
  pub id: String,
}

impl Org {
  /// Makes an organization that `founder` owns.
  pub fn new(founder: &Person) -> Org {
    let org = founder
      .call("POST", "/orgs", Some(json!({ "name": "Test org" })))
      .ok();
    let id = text(&org["id"]);
    store()
      .execute(
        "UPDATE organizations SET comp_plan = 'growth' WHERE id = $1::text::uuid",
        &[&id],
      )
      .expect("plan granted");
    Org { id }
  }

  /// Gives `person` a role, whether or not they had one.
  pub fn set_role(&self, person: &Person, role: &str) {
    store()
      .execute(
        "INSERT INTO organization_members (org_id, user_id, role, email)
         VALUES ($1::text::uuid, $2::text::uuid, $3, $4)
         ON CONFLICT (org_id, user_id) DO UPDATE SET role = EXCLUDED.role",
        &[&self.id, &person.id, &role, &person.email],
      )
      .expect("role set");
  }

  /// Removes `person` through the API, as an owner does.
  pub fn remove(&self, owner: &Person, person: &Person) {
    owner
      .call(
        "DELETE",
        &format!("/orgs/{}/members/{}", self.id, person.id),
        None,
      )
      .ok();
  }

  /// Moves `owner`'s personal flock into this organization.
  pub fn take(&self, owner: &Person, flock: &str) {
    owner
      .call(
        "POST",
        &format!("/flocks/{flock}/transfer"),
        Some(json!({ "org_id": self.id })),
      )
      .ok();
  }

  /// Makes a flock this organization owns.
  pub fn new_flock(&self, manager: &Person) -> String {
    let flock = manager.new_flock();
    self.take(manager, &flock);
    flock
  }
}

/// A connection to the dev store.
pub fn store() -> Client {
  Client::connect(STORE, NoTls).expect("the dev Postgres is up")
}

/// Runs both requests so that each has read the row of `flock` before either changes it.
pub fn race_for_flock<R: Send>(
  flock: &str,
  first: impl FnOnce() -> R + Send,
  second: impl FnOnce() -> R + Send,
) -> [R; 2] {
  let mut client = store();
  let mut held = client.transaction().expect("a transaction");
  held
    .execute(
      "SELECT 1 FROM flocks WHERE id = $1::text::uuid FOR UPDATE",
      &[&flock],
    )
    .expect("the flock held");
  std::thread::scope(|scope| {
    let running = [scope.spawn(first), scope.spawn(second)];
    let start = Instant::now();
    while waiting_on_a_flock() < 2 {
      assert!(start.elapsed() < LOCK_WAIT, "both requests never waited");
      std::thread::sleep(Duration::from_millis(20));
    }
    held.commit().expect("the flock released");
    running.map(|request| request.join().expect("an answer"))
  })
}

/// How many statements wait to change a flock's row.
fn waiting_on_a_flock() -> i64 {
  store()
    .query_one(
      "SELECT count(*) FROM pg_stat_activity
       WHERE wait_event_type = 'Lock' AND query LIKE 'UPDATE flocks SET org_id%'",
      &[],
    )
    .expect("the waiting statements")
    .get(0)
}

/// The organization recorded as the maker of `pigeon`, which no answer carries yet.
pub fn maker_of(pigeon: &Pigeon) -> Option<String> {
  store()
    .query_one(
      "SELECT maker_org_id::text FROM pigeons WHERE id = $1",
      &[&pigeon.id],
    )
    .expect("the maker")
    .get(0)
}

/// Records `maker` as the maker of `pigeon`, as a handover from it would leave the row.
pub fn set_maker(pigeon: &Pigeon, maker: &Org) {
  store()
    .execute(
      "UPDATE pigeons SET maker_org_id = $2::text::uuid WHERE id = $1",
      &[&pigeon.id, &maker.id],
    )
    .expect("maker set");
}

/// The config of `pigeon`, read by `person` once it took version `version` of its flock's.
pub fn config_of(person: &Person, pigeon: &Pigeon, version: i64) -> Value {
  let path = format!("/pigeons/{}/shadow", pigeon.id);
  let start = Instant::now();
  loop {
    let shadow = person.call("GET", &path, None).ok();
    if shadow["flock_version"].as_i64() >= Some(version) {
      return shadow;
    }
    assert!(
      start.elapsed() < FLOCK_WAIT,
      "the pigeon never took version {version}: {shadow}"
    );
    std::thread::sleep(Duration::from_millis(250));
  }
}

/// The newest page of an organization's activity record, newest first.
pub fn activity_of(reader: &Person, org: &Org) -> Vec<Value> {
  let path = format!("/orgs/{}/activity", org.id);
  let page = reader.call("GET", &path, None).ok();
  page["entries"].as_array().expect("a list").clone()
}

/// The newest entry for `action` in an organization's record, once it says how the change ended.
pub fn entry_of(reader: &Person, org: &Org, action: &str) -> Value {
  let start = Instant::now();
  loop {
    let entry = activity_of(reader, org)
      .into_iter()
      .find(|entry| entry["action"] == action);
    if let Some(entry) = &entry
      && !entry["went_through"].is_null()
    {
      return entry.clone();
    }
    assert!(
      start.elapsed() < RECORD_WAIT,
      "no finished {action} entry: {entry:?}"
    );
    std::thread::sleep(Duration::from_millis(100));
  }
}

/// Keeps the store from taking entries for one organization until it is dropped.
pub struct RecordsRefused {
  constraint: String,
}

/// Makes the store refuse every new entry in `org`'s activity record.
pub fn refuse_records_of(org: &Org) -> RecordsRefused {
  let constraint = format!("refuse_{}", org.id.replace('-', ""));
  store()
    .batch_execute(&format!(
      "ALTER TABLE organization_activity
       ADD CONSTRAINT {constraint} CHECK (org_id <> '{}') NOT VALID;",
      org.id
    ))
    .expect("entries refused");
  RecordsRefused { constraint }
}

impl Drop for RecordsRefused {
  fn drop(&mut self) {
    store()
      .batch_execute(&format!(
        "ALTER TABLE organization_activity DROP CONSTRAINT {};",
        self.constraint
      ))
      .expect("entries taken again");
  }
}

/// Runs the backend's five-minute sweeps now.
pub fn sweep() {
  let swept = send(&agent(), "GET", SCHEDULED, &[], None);
  assert_eq!(swept.status, 200, "the backend runs with --test-scheduled");
}

/// The addresses mailed about `subject`, sorted, once `count` mails are out or the wait is over.
///
/// The dev backend prints a mail's addressee and subject where it would have sent one, so this
/// reads its output, which `API_LOG` names.
pub fn mailed(subject: &str, count: usize) -> Vec<String> {
  let log = std::env::var("API_LOG").expect("API_LOG names the file wrangler dev's output goes to");
  let start = Instant::now();
  while addressees(&log, subject).len() < count && start.elapsed() < MAIL_WAIT {
    std::thread::sleep(Duration::from_millis(250));
  }
  // Long enough for a mail too many to show as well.
  std::thread::sleep(Duration::from_secs(1));
  addressees(&log, subject)
}

/// The `To:` of every mail in `log` whose subject, printed on the next line, holds `subject`.
fn addressees(log: &str, subject: &str) -> Vec<String> {
  let log = std::fs::read_to_string(log).expect("a readable log");
  let lines: Vec<&str> = log.lines().collect();
  let mut to: Vec<String> = lines
    .windows(2)
    .filter(|pair| pair[1].starts_with("Subject: ") && pair[1].contains(subject))
    .filter_map(|pair| pair[0].strip_prefix("To: "))
    .map(str::to_string)
    .collect();
  to.sort();
  to
}

fn text(value: &Value) -> String {
  value.as_str().expect("a JSON string").to_string()
}
