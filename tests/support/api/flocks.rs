//! Flocks, their configs, and an organization with someone in every role to call them.

use proptest::prelude::*;
use rstest::fixture;
use serde_json::{Map, Value, json};

use crate::customer::{Customer, Pigeon};
use crate::db::db;
use crate::firmware::new_pigeon_for;
use crate::fuzz::json_object;
use crate::http::{Reply, send};
use crate::stack;

/// The id of a flock that does not exist.
pub const NO_FLOCK: &str = "00000000-0000-4000-8000-000000000000";

/// An organization with one person in each role, and another customer who is not in it.
pub struct Team {
  /// The organization's id.
  pub org: String,
  /// Who made the organization.
  pub owner: Customer,
  /// Who joined as an admin.
  pub admin: Customer,
  /// Who joined as a plain member.
  pub member: Customer,
  /// A customer with an organization of their own and no part in this one.
  pub stranger: Customer,
  /// The stranger's organization.
  pub strangers_org: String,
}

/// Who calls a route.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Caller {
  /// The organization's owner.
  Owner,
  /// An admin of the organization.
  Admin,
  /// A plain member of the organization.
  Member,
  /// A signed-in customer from outside the organization.
  Stranger,
  /// Someone with no session at all.
  SignedOut,
}

impl Team {
  /// Calls a backend route as one of them.
  pub fn send(&self, caller: Caller, method: &str, route: &str, body: Option<&Value>) -> Reply {
    match self.customer(caller) {
      Some(customer) => customer.send(method, route, body),
      None => send(method, &stack::api(route), &[], body),
    }
  }

  /// The customer behind a caller. Someone signed out is nobody.
  pub fn customer(&self, caller: Caller) -> Option<&Customer> {
    match caller {
      Caller::Owner => Some(&self.owner),
      Caller::Admin => Some(&self.admin),
      Caller::Member => Some(&self.member),
      Caller::Stranger => Some(&self.stranger),
      Caller::SignedOut => None,
    }
  }

  /// Makes a flock that belongs to the organization.
  pub fn new_flock(&self, name: &str) -> String {
    let flock = self.owner.new_flock(name);
    let reply = self.owner.transfer(&flock, &self.org);
    reply.expect_status(200);
    flock
  }

  /// Registers a device in one of the organization's flocks.
  pub fn new_pigeon(&self, flock: &str) -> Pigeon {
    new_pigeon_for(&self.owner, flock, "Porch light", None)
  }

  /// The account id of someone in the organization, as its member list shows it.
  pub fn user_id(&self, customer: &Customer) -> String {
    let org = self
      .owner
      .send("GET", &format!("/orgs/{}", self.org), None)
      .expect_status(200)
      .json();
    let members = org["members"].as_array().expect("an organization's list");
    let member = members.iter().find(|one| one["email"] == customer.email);
    let member = member.expect("the customer is in the organization");
    text(&member["user_id"], "user id")
  }
}

/// One organization for the whole run. Each test makes the flocks it changes.
#[fixture]
#[once]
pub fn shared_team() -> Team {
  let owner = Customer::sign_up();
  let org = new_empty_organization(&owner);
  // The free plan has one seat, which the owner fills.
  grant_plan(&org, "scale");
  let admin = joined(&owner, &org, "admin");
  let member = joined(&owner, &org, "member");
  let stranger = Customer::sign_up();
  let strangers_org = new_empty_organization(&stranger);
  Team {
    org,
    owner,
    admin,
    member,
    stranger,
    strangers_org,
  }
}

/// Creates an organization without a flock and returns its id.
pub fn new_empty_organization(customer: &Customer) -> String {
  let body = json!({ "name": "Porch Lights Ltd" });
  let org = customer.send("POST", "/orgs", Some(&body));
  text(&org.expect_status(201).json()["id"], "organization id")
}

/// Grants an organization a paid plan for free, which is only ever done by hand in the database.
pub fn grant_plan(org: &str, plan: &str) {
  let granted = db().execute(
    "UPDATE organizations SET comp_plan = $2 WHERE id = $1::text::uuid",
    &[&org, &plan],
  );
  assert_eq!(granted.expect("a plan can be granted"), 1);
}

/// Signs a customer up who then accepts an invite to the organization.
fn joined(owner: &Customer, org: &str, role: &str) -> Customer {
  let customer = Customer::sign_up();
  let invite = json!({ "email": customer.email, "role": role });
  let invite = owner
    .send("POST", &format!("/orgs/{org}/invites"), Some(&invite))
    .expect_status(201)
    .json();
  customer
    .send(
      "POST",
      "/invites/accept",
      Some(&json!({ "token": invite["token"] })),
    )
    .expect_status(201);
  customer
}

impl Customer {
  /// Every flock this customer sees, by id, each with its pigeons by id: the document promises no
  /// order for either.
  pub fn flocks(&self) -> Vec<Value> {
    let list = self.send("GET", "/flocks", None).expect_status(200).json();
    let mut flocks = list.as_array().expect("the flocks are a list").clone();
    for flock in &mut flocks {
      let pigeons = flock["pigeon_ids"].as_array_mut();
      let pigeons = pigeons.expect("a flock lists its pigeons");
      pigeons.sort_by(|left, right| left.as_str().cmp(&right.as_str()));
    }
    flocks.sort_by(|left, right| left["id"].as_str().cmp(&right["id"].as_str()));
    flocks
  }

  /// The flock with this id, if this customer sees it.
  pub fn listed(&self, flock: &str) -> Option<Value> {
    self.flocks().into_iter().find(|one| one["id"] == flock)
  }

  /// Asks to move a flock into an organization.
  pub fn transfer(&self, flock: &str, org: &str) -> Reply {
    let body = json!({ "org_id": org });
    self.send("POST", &format!("/flocks/{flock}/transfer"), Some(&body))
  }

  /// A flock's config with its counts.
  pub fn flock_config(&self, flock: &str) -> Value {
    self
      .send("GET", &format!("/flocks/{flock}/config"), None)
      .expect_status(200)
      .json()
  }

  /// Asks to replace a flock's config.
  pub fn put_flock_config(&self, flock: &str, body: &Value) -> Reply {
    self.send("PUT", &format!("/flocks/{flock}/config"), Some(body))
  }

  /// Replaces the config a flock has at this version, and returns the answer.
  pub fn configure_flock(&self, flock: &str, version: i64, config: &Value) -> Value {
    let body = json!({ "target_config": config, "config_version": version });
    self
      .put_flock_config(flock, &body)
      .expect_status(200)
      .json()
  }

  /// A pigeon's shadow with its two layers, as the dashboard reads it.
  pub fn shadow_of(&self, pigeon: &Pigeon) -> Value {
    self
      .send("GET", &format!("/pigeons/{}/shadow", pigeon.id), None)
      .expect_status(200)
      .json()
  }
}

/// The JSON inside a config, which an answer carries as text.
pub fn inside(config: &Value) -> Value {
  let text = config.as_str().expect("a config is text");
  serde_json::from_str(text).expect("a config holds JSON")
}

/// What is stored of a flock, or nothing if it is gone.
pub fn stored_flock(flock: &str) -> Option<Value> {
  let row = db()
    .query_opt(
      "SELECT jsonb_build_object(
         'name', name, 'user_id', user_id, 'org_id', org_id,
         'target_config', target_config, 'config_version', config_version
       )::text
       FROM flocks WHERE id = $1::text::uuid",
      &[&flock],
    )
    .expect("the flocks can be read");
  row.map(|row| serde_json::from_str(row.get(0)).expect("Postgres writes JSON"))
}

/// Any config a request may hold: a JSON object without a NUL, which no request may.
///
/// A `null` stands only at the top level. The document can be read two ways about one below it, so
/// no test decides what becomes of that.
pub fn config() -> impl Strategy<Value = Value> {
  json_object().prop_map(|config| match without_nul(config) {
    Value::Object(entries) => {
      let entries = entries.into_iter();
      let entries: Map<_, _> = entries.map(|(k, v)| (k, without_null(v))).collect();
      entries.into()
    }
    other => other,
  })
}

/// Takes every `null` out from inside a value. A value that is `null` itself stays.
fn without_null(value: Value) -> Value {
  match value {
    Value::Array(items) => {
      let items = items.into_iter().filter(|item| !item.is_null());
      items.map(without_null).collect()
    }
    Value::Object(entries) => {
      let entries = entries.into_iter().filter(|(_, value)| !value.is_null());
      let entries: Map<_, _> = entries.map(|(k, v)| (k, without_null(v))).collect();
      entries.into()
    }
    other => other,
  }
}

fn without_nul(value: Value) -> Value {
  let clean = |text: String| text.replace('\0', "");
  match value {
    Value::String(text) => clean(text).into(),
    Value::Array(items) => items.into_iter().map(without_nul).collect(),
    Value::Object(entries) => {
      let entries = entries.into_iter();
      let entries: Map<_, _> = entries.map(|(k, v)| (clean(k), without_nul(v))).collect();
      entries.into()
    }
    other => other,
  }
}

fn text(value: &Value, what: &str) -> String {
  match value.as_str() {
    Some(text) if !text.is_empty() => text.to_owned(),
    _ => panic!("the answer has no {what}"),
  }
}
