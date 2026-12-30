//! Alerts, the readings that fire them, and what is stored and mailed of them.

use serde_json::{Value, json};

use crate::customer::{Customer, Pigeon};
use crate::db::{db, unix_seconds};
use crate::firmware::id_of;
use crate::flocks::Team;
use crate::http::Reply;
use crate::internal::new_identity;
use crate::orgs::Org;
use crate::timing::{now, wait_until};

/// The id of an alert that does not exist.
pub const NO_ALERT: &str = "00000000-0000-4000-8000-000000000000";

/// The route of one alert.
pub fn alert_route(id: &str) -> String {
  format!("/alerts/{id}")
}

/// The alerts of a flock, or with more after it, another route below them.
pub fn flock_alerts(flock: &str) -> String {
  format!("/flocks/{flock}/alerts")
}

/// The condition that the temperature is above 30.
pub fn too_hot() -> Value {
  json!({ "Threshold": { "key": "temp", "comparator": "Gt", "value": 30.0 } })
}

/// A new alert with nothing in it but what one needs. It is mailed to the flock's owner.
pub fn alert(condition: &Value) -> Value {
  json!({ "name": "Too hot", "condition": condition, "channel": mail_to(&[]) })
}

/// The channel that mails to these addresses.
pub fn mail_to(addresses: &[&str]) -> Value {
  json!({ "Email": { "to": addresses } })
}

/// A condition as it was read, without the two parts that may read back as `null` or not at all
/// where they were left out: the document does not say which.
pub fn without_absent(mut condition: Value) -> Value {
  for (kind, part) in [
    ("DeviceState", "min_duration_secs"),
    ("RateOfChange", "window_secs"),
  ] {
    let fields = condition.get_mut(kind).and_then(Value::as_object_mut);
    if let Some(fields) = fields
      && fields.get(part) == Some(&Value::Null)
    {
      fields.remove(part);
    }
  }
  condition
}

impl Customer {
  /// Makes an alert at one of the two routes and returns the answer.
  pub fn new_alert(&self, route: &str, body: &Value) -> Value {
    let reply = self.send("POST", route, Some(body));
    reply.expect_status(201).json()
  }

  /// Asks to change an alert.
  pub fn change_alert(&self, id: &str, body: &Value) -> Reply {
    self.send("PUT", &alert_route(id), Some(body))
  }
}

/// What is stored of an alert, with how many pigeons it has a state for, or nothing if it is gone.
pub fn stored_alert(id: &str) -> Option<Value> {
  let row = db()
    .query_opt(
      "SELECT jsonb_build_object(
         'user_id', user_id, 'flock_id', flock_id, 'pigeon_id', pigeon_id, 'name', name,
         'condition', condition, 'severity', severity, 'channel', channel, 'notes', notes,
         'enabled', enabled, 'updated_at', updated_at,
         'states', (SELECT count(*) FROM alert_state WHERE alert_definition_id = id)
       )::text
       FROM alert_definitions WHERE id = $1::text::uuid",
      &[&id],
    )
    .expect("the alerts can be read");
  row.map(|row| serde_json::from_str(row.get(0)).expect("Postgres writes JSON"))
}

/// How many alerts there are for a flock and the pigeons in it.
pub fn alerts_around(flock: &str) -> i64 {
  let row = db().query_one(
    "SELECT count(*) FROM alert_definitions
     WHERE flock_id = $1::text::uuid
       OR pigeon_id IN (SELECT id FROM pigeons WHERE flock_id = $1::text::uuid)",
    &[&flock],
  );
  row.expect("the alerts can be counted").get(0)
}

/// Writes this many alerts for a flock, for a test that needs a plan nearly full.
pub fn write_alerts(flock: &str, count: i32) {
  let written = db().execute(
    "INSERT INTO alert_definitions (user_id, flock_id, name, condition, channel)
     SELECT gen_random_uuid(), $1::text::uuid, 'Silent',
       '{\"MissingReport\":{\"max_silence_secs\":86400}}', '{\"Email\":{\"to\":[]}}'
     FROM generate_series(1, $2::int)",
    &[&flock, &count],
  );
  let written = written.expect("the alerts are written");
  assert_eq!(i64::try_from(written), Ok(i64::from(count)));
}

/// Adds someone to an organization who has an address and nothing else, and returns the address. No
/// other test or run mails to it.
pub fn add_address(org: &str) -> String {
  let user = new_identity();
  let address = format!("on-call-{user}@example.com");
  let added = db().execute(
    "INSERT INTO organization_members (org_id, user_id, role, email)
     VALUES ($1::text::uuid, $2::text::uuid, 'member', $3)",
    &[&org, &user, &address],
  );
  assert_eq!(added.expect("a member can be added"), 1);
  address
}

/// Takes whoever has this address out of an organization.
pub fn remove_address(org: &str, address: &str) {
  let removed = db().execute(
    "DELETE FROM organization_members WHERE org_id = $1::text::uuid AND email = $2",
    &[&org, &address],
  );
  assert_eq!(removed.expect("a member can be removed"), 1);
}

/// A device in an organization of the test's own, and someone there who gets its alerts by mail.
pub struct Watched<'a> {
  /// The organization, with no limit on alerts.
  pub org: Org<'a>,
  /// The device's flock.
  pub flock: String,
  /// The device.
  pub pigeon: Pigeon,
  /// Who is mailed.
  pub address: String,
  /// Reports after the device, to show that the backend is done with what the device sent.
  last: Pigeon,
}

impl Team {
  /// Registers a device whose alerts a test may let fire.
  pub fn watched(&self) -> Watched<'_> {
    let org = self.new_org_of_the_owner();
    let [flock, other] = ["Porch lights", "Bench"].map(|name| {
      let flock = self.owner.new_flock(name);
      self.owner.transfer(&flock, &org.id).expect_status(200);
      flock
    });
    Watched {
      pigeon: self.new_pigeon(&flock),
      last: self.new_pigeon(&other),
      address: add_address(&org.id),
      flock,
      org,
    }
  }
}

impl Watched<'_> {
  /// Makes an alert with this condition for the device and returns its id.
  pub fn alert(&self, condition: &Value) -> String {
    self.alert_at(&self.pigeon.route("/alerts"), condition)
  }

  /// Makes an alert with this condition at one of the two routes and returns its id.
  pub fn alert_at(&self, route: &str, condition: &Value) -> String {
    let mut body = alert(condition);
    body["channel"] = mail_to(&[&self.address]);
    id_of(&self.org.team.owner.new_alert(route, &body)).to_owned()
  }

  /// Sends readings, each with the Unix time it was taken at, and waits until all that follows from
  /// them has been done.
  pub fn report(&self, readings: &[(i64, Value)]) {
    self.report_from(&self.pigeon, readings);
    self.settle();
  }

  /// Sends readings of any device as one report, and waits until they are stored.
  pub fn report_from(&self, pigeon: &Pigeon, readings: &[(i64, Value)]) {
    let tick = new_identity();
    let mut reports: Vec<_> = readings
      .iter()
      .map(|(at, metrics)| json!({ "at": at, "metrics": metrics }))
      .collect();
    let last = reports.last_mut().expect("there is a reading");
    last["metrics"]["tick"] = json!(tick);
    let body = json!({ "reports": reports });
    pigeon
      .send("POST", "/telemetry", Some(&body))
      .expect_status(202);

    wait_until("the report is stored", || {
      let latest = self.org.team.owner.read(&pigeon.route("/telemetry"));
      let mut latest = latest.as_array().into_iter().flatten();
      latest.any(|one| one["key"] == "tick" && one["value"] == tick.as_str())
    });
  }

  /// Waits until the backend is done with every report sent before.
  ///
  /// It takes reports from its queue in their order, and mails before it takes the next. So once an
  /// alert on another device's later report fires, nothing more comes of the earlier ones.
  pub fn settle(&self) {
    let owner = &self.org.team.owner;
    let key = new_identity();
    let condition =
      json!({ "Threshold": { "key": key, "comparator": "Gt", "value": 0.0, "hold_secs": 0 } });
    let route = self.last.route("/alerts");
    // Its mail goes to the shared owner, so that `address` has only what the test asked for.
    let id = id_of(&owner.new_alert(&route, &alert(&condition))).to_owned();
    let reading = json!({ key: "1" });
    let sent = self.last.send("POST", "/telemetry", Some(&reading));
    sent.expect_status(202);

    wait_until("the backend is done with the reports", || {
      let states = owner.read(&self.last.route("/alerts/state"));
      state_in(&states, &id, &self.last.id).0 == "Firing"
    });
  }

  /// Where the alert stands for the device, as the state route of either kind gives it.
  pub fn state(&self, route: &str, id: &str) -> State {
    let states = self.org.team.owner.read(&format!("{route}/state"));
    state_in(&states, id, &self.pigeon.id)
  }
}

/// `Ok` or `Firing`, since when the condition is true, and when the last mail was sent.
pub type State = (String, Option<i64>, Option<i64>);

/// Checks where an alert stands, given the reading its last mail tells of.
///
/// The document calls the last time that of the last mail sent. That can be read as when the mail
/// went or as the time of its reading, which a report may bring later, so both are right.
#[track_caller]
pub fn assert_stands(state: &State, (status, since, reading): &State) {
  assert_eq!((&state.0, state.1), (status, *since));
  let right = match (state.2, *reading) {
    (Some(mailed), Some(reading)) => (reading..=now()).contains(&mailed),
    (mailed, reading) => mailed == reading,
  };
  let mailed = state.2;
  assert!(
    right,
    "the last mail is given as {mailed:?}, for a reading at {reading:?}"
  );
}

/// The state of an alert for a pigeon in a state route's answer. An alert the answer leaves out has
/// never fired, which the document calls the same as `Ok`.
pub fn state_in(states: &Value, alert: &str, pigeon: &str) -> State {
  let states = states.as_array().expect("the states are a list");
  let mut found = states
    .iter()
    .filter(|one| one["alert_definition_id"] == alert && one["pigeon_id"] == pigeon);
  let Some(state) = found.next() else {
    return (String::from("Ok"), None, None);
  };
  assert!(found.next().is_none(), "a pigeon has one state per alert");
  let time = |name: &str| state[name].as_str().map(unix_seconds);
  let status = state["status"].as_str().expect("a state has a status");
  (
    status.to_owned(),
    time("first_true_at"),
    time("last_notified_at"),
  )
}
