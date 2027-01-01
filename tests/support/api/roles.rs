//! An organization with someone in every role, the viewer among them, and changes of role.

use rstest::fixture;
use serde_json::json;

use crate::customer::Customer;
use crate::flocks::{Team, shared_team};
use crate::orgs::Org;
use crate::timing::wait_until;

/// An organization the shared team is in, and a fourth person who may only read there.
pub struct Roles {
  /// The organization. Its owner, admin and member are those of the shared team.
  pub org: Org<'static>,
  /// Who joined as a viewer.
  pub viewer: Customer,
}

/// One organization with a viewer for the whole run. Each test makes the flocks it changes.
#[fixture]
#[once]
pub fn shared_roles(#[from(shared_team)] team: &'static Team) -> Roles {
  let org = team.new_org();
  let viewer = Customer::sign_up();
  org.join(&viewer, "viewer");
  Roles { org, viewer }
}

impl Org<'_> {
  /// Makes a flock that belongs to this organization.
  pub fn new_flock(&self, name: &str) -> String {
    let owner = &self.team.owner;
    let flock = owner.new_flock(name);
    owner.transfer(&flock, &self.id).expect_status(200);
    flock
  }

  /// Lets anyone in with any role and waits until it counts. `let_in` waits for rights a viewer
  /// does not have.
  pub fn join(&self, customer: &Customer, role: &str) {
    let invite = self.invite(&customer.email, role);
    customer.accept(&invite.token).expect_status(201);
    self.wait_until_read_as(customer, role);
  }

  /// Gives anyone in this organization another role, as its owner, and waits until it counts.
  pub fn change_role(&self, customer: &Customer, role: &str) {
    let detail = self.detail();
    let mut members = detail["members"].as_array().into_iter().flatten();
    let person = members.find(|one| one["email"] == customer.email);
    let person = person.expect("the customer is in the organization");
    let id = person["user_id"].as_str().expect("a member has a user id");
    let route = self.route(&format!("/members/{id}"));
    let body = json!({ "role": role });
    let given = self.team.owner.send("PUT", &route, Some(&body));
    given.expect_status(200);
    self.wait_until_read_as(customer, role);
  }

  /// Asks the organization's own route, so that a test of its pigeons sees their first answer.
  fn wait_until_read_as(&self, customer: &Customer, role: &str) {
    wait_until("the role counts", || {
      let reply = customer.send("GET", &self.route(""), None);
      reply.status == 200 && reply.json()["caller_role"] == role
    });
  }
}
