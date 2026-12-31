//! What everyone in an organization is told about its plan: that its devices are paused, that it
//! has no room for another one, or nothing.
//!
//! The document does not say which of the two it is when both hold, so no test has both.

use std::sync::{Mutex, MutexGuard, PoisonError};

use rstest::{fixture, rstest};
use serde_json::{Value, json};
use support::firmware::new_pigeon_for;
use support::flocks::{Caller, grant_plan, new_empty_organization};
use support::roles::{Roles, shared_roles};
use support::timing::wait_until;
use support::{Customer, Pigeon, Timed, db, new_customer, timed};

/// An organization whose plan and use the tests set, with one real device. Its owner has no other,
/// because an account may own only one on the free plan.
struct Shop {
  org: String,
  owner: Customer,
  /// The shared organization, whose admin, member and viewer have the same roles here.
  roles: &'static Roles,
  pigeon: Pigeon,
  /// Holds the devices the tests write themselves.
  spare: String,
  turn: Mutex<()>,
}

/// What the payment service, a grant by hand and a month of reports would leave behind.
struct Use {
  plan: &'static str,
  subscription: &'static str,
  grant: Option<&'static str>,
  devices: i32,
  messages: i64,
}

const FREE: Use = Use {
  plan: "perch",
  subscription: "none",
  grant: None,
  devices: 1,
  messages: 1,
};
const GRANTED: Use = Use {
  grant: Some("builder"),
  ..FREE
};
const PAID: Use = Use {
  plan: "builder",
  subscription: "active",
  ..FREE
};
const CANCELLED: Use = Use {
  subscription: "canceled",
  ..PAID
};

/// Its last month was spent many times over, which must not count in this one.
#[fixture]
#[once]
fn shop(
  #[from(new_customer)] owner: Customer,
  #[from(shared_roles)] roles: &'static Roles,
) -> Shop {
  let org = new_empty_organization(&owner);
  // The free plan has one seat, which the owner fills.
  grant_plan(&org, "scale");
  let team = roles.org.team;
  let others = [
    (&team.admin, "admin"),
    (&team.member, "member"),
    (&roles.viewer, "viewer"),
  ];
  for (customer, role) in others {
    let invite = owner.invite(&org, &customer.email, role);
    customer.accept(&invite.token).expect_status(201);
    wait_until("the role counts", || {
      let reply = customer.send("GET", &format!("/orgs/{org}"), None);
      reply.status == 200 && reply.json()["caller_role"] == role
    });
  }

  let [flock, spare] = ["Porch lights", "Garden lights"].map(|name| {
    let flock = owner.new_flock(name);
    owner.transfer(&flock, &org).expect_status(200);
    flock
  });
  let pigeon = new_pigeon_for(&owner, &flock, "Porch light", None);
  // The first report starts the month's count.
  assert_eq!(report(&pigeon), 200);
  wait_until("the report is counted", || messages(&org) == Some(1));
  let written = db().execute(
    "INSERT INTO billing_usage_periods
       (owner_kind, owner_id, period_start, period_end, billable_messages)
     SELECT owner_kind, owner_id, period_start - interval '1 month', period_start, 9000000
     FROM billing_usage_periods WHERE owner_id = $1::text::uuid",
    &[&org],
  );
  assert_eq!(written.expect("last month's use can be written"), 1);

  Shop {
    org,
    owner,
    roles,
    pigeon,
    spare,
    turn: Mutex::new(()),
  }
}

/// Only a pause stops the devices' reports.
#[rstest]
#[case::free_with_room_for_one_device(Use { devices: 9, ..FREE }, None)]
#[case::free_with_every_device(Use { devices: 10, ..FREE }, Some("at_limit"))]
#[case::free_with_one_message_left(Use { messages: 299_999, ..FREE }, None)]
#[case::free_with_every_message_spent(Use { messages: 300_000, ..FREE }, Some("paused"))]
#[case::granted_with_room_for_one_device(Use { devices: 49, ..GRANTED }, None)]
#[case::granted_with_every_device(Use { devices: 50, ..GRANTED }, Some("at_limit"))]
#[case::granted_with_one_message_left(Use { messages: 1_499_999, ..GRANTED }, None)]
#[case::granted_with_every_message_spent(Use { messages: 1_500_000, ..GRANTED }, Some("paused"))]
#[case::cancelled_with_more_devices_than_free(Use { devices: 40, ..CANCELLED }, Some("at_limit"))]
#[case::cancelled_with_more_messages_than_free(
  Use { messages: 1_000_000, ..CANCELLED },
  Some("paused")
)]
#[case::paid_and_over_both(Use { devices: 60, messages: 2_000_000, ..PAID }, None)]
fn everyone_learns_that_the_organization_is_full_or_paused(
  #[from(timed)] _timed: Timed,
  shop: &Shop,
  #[case] used: Use,
  #[case] notice: Option<&str>,
) {
  let _turn = shop.set(&used);

  let told = shop.notices();
  let reported = shop.report();
  shop.empty();

  let answer = json!({ "notice": notice });
  assert_eq!(told, [(); 4].map(|()| answer.clone()));
  let expected = if notice == Some("paused") { 429 } else { 200 };
  assert_eq!(reported, expected, "the status of a device's report");
}

#[rstest]
fn the_notice_comes_with_the_last_device_and_goes_with_it(
  #[from(timed)] _timed: Timed,
  shop: &Shop,
) {
  let _turn = shop.set(&Use { devices: 9, ..FREE });
  let notice = || shop.owner.read(&shop.route());
  assert_eq!(notice(), json!({ "notice": null }));

  let last = new_pigeon_for(&shop.owner, &shop.spare, "Garden light", None);
  let full = notice();
  let deleted = shop.owner.send("DELETE", &last.route(""), None);
  deleted.expect_status(200);
  let with_room = notice();
  shop.empty();

  assert_eq!(full, json!({ "notice": "at_limit" }));
  assert_eq!(with_room, json!({ "notice": null }));
}

#[rstest]
fn the_notice_comes_with_the_last_message(#[from(timed)] _timed: Timed, shop: &Shop) {
  let _turn = shop.set(&Use {
    messages: 299_999,
    ..FREE
  });
  let notice = || shop.owner.read(&shop.route());
  assert_eq!(notice(), json!({ "notice": null }));

  assert_eq!(shop.report(), 200, "the last message of the month");

  assert_eq!(notice(), json!({ "notice": "paused" }));
  assert_eq!(shop.report(), 429, "one message more");
}

#[rstest]
fn a_new_organization_has_no_notice(
  #[from(timed)] _timed: Timed,
  #[from(shared_roles)] roles: &Roles,
) {
  let team = roles.org.team;
  let route = roles.org.route("/notice");

  let everyone = [&team.owner, &team.admin, &team.member, &roles.viewer];
  let told = everyone.map(|person| person.read(&route));

  assert_eq!(told, [(); 4].map(|()| json!({ "notice": null })));
}

#[rstest]
fn a_stranger_and_someone_signed_out_read_no_notice(
  #[from(timed)] _timed: Timed,
  #[from(shared_roles)] roles: &Roles,
) {
  let callers = [Caller::Stranger, Caller::SignedOut];

  let replies = callers.map(|caller| roles.org.send(caller, "GET", "/notice", None));

  assert_eq!(replies.each_ref().map(|reply| reply.status), [403, 401]);
  for reply in replies {
    assert!(
      serde_json::from_str::<Value>(&reply.text).is_err(),
      "a refusal is plain text: {}",
      reply.text
    );
  }
}

impl Shop {
  /// Gives the organization this plan and use, once no other test is at it.
  fn set(&self, used: &Use) -> MutexGuard<'_, ()> {
    let turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
    self.empty();
    let mut db = db();
    let planned = db.execute(
      "UPDATE organizations SET plan = $2, subscription_status = $3, comp_plan = $4
       WHERE id = $1::text::uuid",
      &[&self.org, &used.plan, &used.subscription, &used.grant],
    );
    assert_eq!(planned.expect("the plan can be written"), 1);
    let counted = db.execute(
      "UPDATE billing_usage_periods SET billable_messages = $2
       WHERE owner_id = $1::text::uuid AND period_start <= now() AND now() < period_end",
      &[&self.org, &used.messages],
    );
    assert_eq!(counted.expect("the month's use can be written"), 1);
    // These have no device and no object behind them.
    let added = db.execute(
      "INSERT INTO pigeons (id, flock_id, connector, created_at, updated_at)
       SELECT encode(sha256(convert_to($1 || n, 'UTF8')), 'hex'), $1::text::uuid,
         '{\"Https\":{\"endpoint\":\"\",\"token\":\"\"}}', now(), now()
       FROM generate_series(2, $2::int) AS n",
      &[&self.spare, &used.devices],
    );
    added.expect("the devices are written");

    let shown = self.owner.read(&format!("/orgs/{}/billing", self.org));
    assert_eq!(shown["device_count"], used.devices);
    assert_eq!(shown["billable_messages"], used.messages);
    turn
  }

  /// Takes the written devices out again.
  fn empty(&self) {
    let deleted = db().execute(
      "DELETE FROM pigeons WHERE flock_id = $1::text::uuid",
      &[&self.spare],
    );
    deleted.expect("the devices are taken out");
  }

  fn route(&self) -> String {
    format!("/orgs/{}/notice", self.org)
  }

  /// What the owner, the admin, the member and the viewer read.
  fn notices(&self) -> [Value; 4] {
    let team = self.roles.org.team;
    let everyone = [&self.owner, &team.admin, &team.member, &self.roles.viewer];
    everyone.map(|person| person.read(&self.route()))
  }

  /// Reports as the device. An accepted report is counted after its answer, so this waits for it:
  /// it would otherwise land in the use the next test sets.
  fn report(&self) -> u16 {
    let before = messages(&self.org).expect("the month has a count");
    let status = report(&self.pigeon);
    if status == 200 {
      wait_until("the report is counted", || {
        messages(&self.org) == Some(before + 1)
      });
    }
    status
  }
}

fn report(pigeon: &Pigeon) -> u16 {
  let body = json!({ "current_config": { "brightness": 40 }, "current_version": 1 });
  pigeon.send("POST", "/shadow", Some(&body)).status
}

/// The messages stored for this month, if there were any.
fn messages(org: &str) -> Option<i64> {
  let row = db().query_opt(
    "SELECT billable_messages FROM billing_usage_periods
     WHERE owner_id = $1::text::uuid AND period_start <= now() AND now() < period_end",
    &[&org],
  );
  row
    .expect("the month's use can be read")
    .map(|row| row.get(0))
}
