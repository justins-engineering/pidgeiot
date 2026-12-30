//! Organizations of a test's own, their invites, and the mail that carries one.

use std::sync::{Mutex, PoisonError};

use serde_json::{Value, json};

use crate::customer::Customer;
use crate::customer::Pigeon;
use crate::db::{db, unix_seconds};
use crate::firmware::encoded;
use crate::firmware::new_pigeon_for;
use crate::flocks::{Caller, Team, grant_plan, new_empty_organization};
use crate::http::{Reply, send};
use crate::stack;
use crate::timing::{now, wait_until};

/// An organization a test may change, run by the people of the shared team in the same roles.
pub struct Org<'a> {
  /// The organization's id.
  pub id: String,
  /// Its people, and the stranger who is not one of them.
  pub team: &'a Team,
}

/// An invite as its sender got it. It has no `Debug`, because it holds the token.
pub struct Invite {
  /// The id its sender can revoke it by.
  pub id: String,
  /// What lets someone in. Never print it.
  pub token: String,
  /// The whole answer. Never print it.
  pub answer: Value,
}

impl Team {
  /// Makes an organization with room for everyone. The owner, the admin and the member join it.
  pub fn new_org(&self) -> Org<'_> {
    let org = self.new_org_of_the_owner();
    for (customer, role) in [(&self.admin, "admin"), (&self.member, "member")] {
      let invite = org.invite(&customer.email, role);
      customer.accept(&invite.token).expect_status(201);
    }
    org
  }

  /// Makes an organization with room for everyone, but nobody in it except its owner.
  pub fn new_org_of_the_owner(&self) -> Org<'_> {
    // An account may own one organization without a plan, so two tests may not be at this at once.
    static WITHOUT_A_PLAN: Mutex<()> = Mutex::new(());
    let _alone = WITHOUT_A_PLAN
      .lock()
      .unwrap_or_else(PoisonError::into_inner);
    let id = new_empty_organization(&self.owner);
    grant_plan(&id, "scale");
    Org { id, team: self }
  }
}

impl Org<'_> {
  /// One of this organization's routes. An empty `rest` is the organization itself.
  pub fn route(&self, rest: &str) -> String {
    format!("/orgs/{}{rest}", self.id)
  }

  /// Calls one of this organization's routes as one of them.
  pub fn send(&self, caller: Caller, method: &str, rest: &str, body: Option<&Value>) -> Reply {
    self.team.send(caller, method, &self.route(rest), body)
  }

  /// The organization with its people and its invites, as its owner reads it.
  pub fn detail(&self) -> Value {
    self.team.owner.read(&self.route(""))
  }

  /// Invites an address as the owner.
  pub fn invite(&self, email: &str, role: &str) -> Invite {
    self.team.owner.invite(&self.id, email, role)
  }

  /// Everything stored of this organization.
  pub fn stored(&self) -> Value {
    stored_org(&self.id).expect("the organization is stored")
  }

  /// Lets someone in with this role and waits until it counts.
  pub fn let_in(&self, customer: &Customer, role: &str) {
    let invite = self.invite(&customer.email, role);
    customer.accept(&invite.token).expect_status(201);
    self.wait_for_role(customer, Some(role));
  }

  /// Gives someone of the shared team another role and waits until it counts.
  pub fn give_role(&self, customer: &Customer, role: &str) {
    let body = json!({ "role": role });
    let route = self.route(&format!("/members/{}", self.team.user_id(customer)));
    let given = self.team.owner.send("PUT", &route, Some(&body));
    given.expect_status(200);
    self.wait_for_role(customer, Some(role));
  }

  /// Takes someone of the shared team out and waits until it counts.
  pub fn remove(&self, customer: &Customer) {
    let route = self.route(&format!("/members/{}", self.team.user_id(customer)));
    let removed = self.team.owner.send("DELETE", &route, None);
    removed.expect_status(200);
    self.wait_for_role(customer, None);
  }

  /// Registers a device in a new flock of this organization, as one of its managers.
  pub fn new_pigeon_by(&self, maker: &Customer) -> Pigeon {
    let owner = &self.team.owner;
    let flock = owner.new_flock("Porch lights");
    owner.transfer(&flock, &self.id).expect_status(200);
    new_pigeon_for(maker, &flock, "Porch light", None)
  }

  /// Asks the organization's own routes, so that a test of its pigeons sees their first answer.
  fn wait_for_role(&self, customer: &Customer, role: Option<&str>) {
    let expected = match role {
      None => [403, 403],
      Some("member") => [200, 403],
      Some(_) => [200, 200],
    };
    wait_until("the role counts", || {
      let status = |rest| customer.send("GET", &self.route(rest), None).status;
      [status(""), status("/invites")] == expected
    });
  }
}

impl Customer {
  /// Asks for an invite to an organization.
  pub fn ask_to_invite(&self, org: &str, email: &str, role: &str) -> Reply {
    let body = json!({ "email": email, "role": role });
    self.send("POST", &format!("/orgs/{org}/invites"), Some(&body))
  }

  /// Invites an address to an organization.
  pub fn invite(&self, org: &str, email: &str, role: &str) -> Invite {
    let reply = self.ask_to_invite(org, email, role).expect_status(201);
    let answer = reply.json();
    Invite {
      id: filled(&answer["invite"]["id"], "id"),
      token: filled(&answer["token"], "token"),
      answer,
    }
  }

  /// Presents an invite's token.
  pub fn accept(&self, token: &str) -> Reply {
    let body = json!({ "token": token });
    self.send("POST", "/invites/accept", Some(&body))
  }

  /// This customer's own entry for an organization in their list, if they are in it.
  pub fn membership(&self, org: &str) -> Option<Value> {
    let list = self.read("/orgs");
    let list = list.as_array().expect("the organizations are a list");
    let mut found = list.iter().filter(|one| one["organization"]["id"] == org);
    let entry = found.next().cloned();
    assert!(found.next().is_none(), "an organization is listed once");
    entry
  }
}

/// What is stored of an organization, its people by account id and all its invites by id, or
/// nothing if it is gone.
pub fn stored_org(org: &str) -> Option<Value> {
  let row = db()
    .query_opt(
      "SELECT jsonb_build_object(
         'name', name, 'timezone', timezone, 'updated_at', updated_at,
         'members', (
           SELECT coalesce(jsonb_object_agg(user_id, jsonb_build_object(
             'role', role, 'email', email, 'invited_by', invited_by
           )), '{}') FROM organization_members WHERE org_id = organizations.id
         ),
         'invites', (
           SELECT coalesce(jsonb_object_agg(id, jsonb_build_object(
             'email', email, 'role', role, 'expires_at', expires_at, 'accepted_at', accepted_at,
             'created_by', created_by
           )), '{}') FROM organization_invites WHERE org_id = organizations.id
         )
       )::text
       FROM organizations WHERE id = $1::text::uuid",
      &[&org],
    )
    .expect("the organizations can be read");
  row.map(|row| serde_json::from_str(row.get(0)).expect("Postgres writes JSON"))
}

/// Moves the end of an invite to this many seconds from now, or before now if negative.
pub fn expire_in(invite: &Invite, seconds: i32) {
  let moved = db().execute(
    "UPDATE organization_invites SET expires_at = now() + make_interval(secs => $2::int)
     WHERE id = $1::text::uuid",
    &[&invite.id, &seconds],
  );
  assert_eq!(moved.expect("an invite can be aged"), 1);
}

/// A mail the backend sent. It has no `Debug`, because it can hold an invite's token.
pub struct Mail {
  /// Its subject.
  pub subject: String,
  /// Its plain text part.
  pub text: String,
  /// Its HTML part.
  pub html: String,
}

/// Waits for the one mail the backend sent to this address.
///
/// The backend's mail does not go to MailSlurper. Wrangler's local mail service keeps it and shows
/// it at an address of its own.
pub fn mail_sent_to(address: &str) -> Mail {
  wait_until("the mail arrived", || !mails_to(address).is_empty());
  let ids = mails_to(address);
  assert_eq!(ids.len(), 1, "how many mails went to the address");

  read_mail(&ids[0])
}

/// Every mail the backend sent to this address in the last five minutes, the oldest first. It does
/// not wait for one.
pub fn all_mail_to(address: &str) -> Vec<Mail> {
  let ids = mails_to(address);
  ids.iter().rev().map(|id| read_mail(id)).collect()
}

fn read_mail(id: &str) -> Mail {
  let mail = kept_mail(&format!("?email_id={}", encoded(id)));
  let part = |name: &str| filled(&mail["result"][name], name);
  Mail {
    subject: part("subject"),
    text: part("text"),
    html: part("html"),
  }
}

/// The ids of the mails the backend sent to this address in the last five minutes. The list has the
/// newest first and grows with every run, so older pages are not read.
pub fn mails_to(address: &str) -> Vec<String> {
  let mut ids = Vec::new();
  let mut page = String::from("?per_page=100");
  loop {
    let list = kept_mail(&page);
    let mails = list["result"].as_array().expect("the mails are a list");
    let ours = mails.iter().filter(|mail| mail["to"] == json!([address]));
    ids.extend(ours.map(|mail| filled(&mail["messageId"], "id")));
    let oldest = mails.last().and_then(|mail| mail["sentAt"].as_str());
    match (list["result_info"]["cursor"].as_str(), oldest) {
      (Some(cursor), Some(sent)) if now() - unix_seconds(sent) < 300 => {
        page = format!("?per_page=100&cursor={}", encoded(cursor));
      }
      _ => return ids,
    }
  }
}

fn kept_mail(query: &str) -> Value {
  let route = format!("/cdn-cgi/local/explorer/api/local/email/sending{query}");
  let reply = send("GET", &stack::api(&route), &[], None);
  reply.expect_status(200).json()
}

fn filled(value: &Value, what: &str) -> String {
  match value.as_str() {
    Some(text) if !text.is_empty() => text.to_owned(),
    _ => panic!("the answer has no {what}"),
  }
}
