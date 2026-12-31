//! What an organization is told when it has no room for another device and its month's messages are
//! spent as well: `GET /orgs/:org_id/notice`.
//!
//! Each limit alone, and who may read the notice, is in `org_notice.rs`.

use rstest::rstest;
use serde_json::json;
use support::flocks::{Caller, Team, grant_plan, shared_team};
use support::timing::wait_until;
use support::{Pigeon, Timed, db, timed};

/// The devices and the month's messages of the plan Builder.
const DEVICES: i32 = 50;
const MESSAGES: i64 = 1_500_000;

/// A granted plan bills nothing that goes over, so it stops at its limits.
#[rstest]
fn an_organization_full_of_devices_and_out_of_messages_reads_as_paused(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  grant_plan(&org.id, "builder");
  let pigeon = team.new_pigeon(&org.new_flock("Porch lights"));
  let spare = org.new_flock("Garden lights");
  let ask = || ["/billing", "/notice"].map(|rest| org.send(Caller::Owner, "GET", rest, None));
  // The first report starts the month's count.
  assert_eq!(report(&pigeon), 200, "the first report");
  wait_until("the report is counted", || messages(&org.id) == Some(1));

  // Nothing is judged before the written devices are out again.
  add_devices(&spare, DEVICES - 1);
  let full = ask();
  spend(&org.id, MESSAGES);
  let full_and_spent = ask();
  let refused = report(&pigeon);
  remove_devices(&spare);

  let [billing, notice] = full.map(|reply| reply.expect_status(200).json());
  let full = json!({ "notice": "at_limit" });
  assert_eq!(billing["device_count"], DEVICES, "the devices when full");
  assert_eq!(notice, full, "the notice when full");
  let [billing, notice] = full_and_spent.map(|reply| reply.expect_status(200).json());
  let paused = json!({ "notice": "paused" });
  assert_eq!(billing["device_count"], DEVICES, "devices at both limits");
  let spent = &billing["billable_messages"];
  assert_eq!(*spent, MESSAGES, "the messages at both limits");
  assert_eq!(notice, paused, "the notice at both limits");
  assert_eq!(refused, 429, "a report once the messages are spent");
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

/// Sets the messages stored for this month.
fn spend(org: &str, messages: i64) {
  let counted = db().execute(
    "UPDATE billing_usage_periods SET billable_messages = $2
     WHERE owner_id = $1::text::uuid AND period_start <= now() AND now() < period_end",
    &[&org, &messages],
  );
  assert_eq!(counted.expect("the month's use can be written"), 1);
}

/// Writes devices into a flock. They have no device and no object behind them.
fn add_devices(flock: &str, count: i32) {
  let added = db().execute(
    "INSERT INTO pigeons (id, flock_id, connector, created_at, updated_at)
     SELECT encode(sha256(convert_to($1 || n, 'UTF8')), 'hex'), $1::text::uuid,
       '{\"Https\":{\"endpoint\":\"\",\"token\":\"\"}}', now(), now()
     FROM generate_series(1, $2::int) AS n",
    &[&flock, &count],
  );
  added.expect("the devices are written");
}

/// Takes every device out of a flock.
fn remove_devices(flock: &str) {
  let deleted = db().execute(
    "DELETE FROM pigeons WHERE flock_id = $1::text::uuid",
    &[&flock],
  );
  deleted.expect("the devices are taken out");
}
