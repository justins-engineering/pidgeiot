//! A transfer that finds the flock taken or gone, `POST /flocks/:flock_id/transfer`.
//!
//! Each test sends one request. The other change is its own SQL, open in a transaction when the
//! request is sent, so the flock's row is locked and the order is certain.

use std::thread;

use postgres::types::ToSql;
use rstest::rstest;
use serde_json::json;
use support::firmware::new_pigeon_for;
use support::flocks::{Team, shared_team, stored_flock};
use support::http::Reply;
use support::org_firmware::{maker_of, stored_images};
use support::timing::wait_until;
use support::{Customer, Image, Timed, db, timed};

/// Nothing is asked about who may use the pigeon afterwards: the document does not say.
#[rstest]
fn a_flock_that_went_to_another_organization_meanwhile_stays_there(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let [winner, loser] = [(); 2].map(|()| team.new_org_of_the_owner());
  let flock = owner.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &flock, "Porch light", None);
  owner.uploaded(&flock, &Image::new());
  let mut expected = stored_flock(&flock).expect("the flock is stored");
  expected["org_id"] = json!(winner.id);

  let reply = transfer_meanwhile(
    owner,
    &flock,
    &loser.id,
    "UPDATE flocks SET org_id = $2::text::uuid WHERE id = $1::text::uuid",
    &[&flock, &winner.id],
  );

  assert_eq!(reply.status, 409);
  assert_eq!(stored_flock(&flock), Some(expected));
  // The SQL above records no maker and moves no image, so either would be the refused transfer's.
  assert_eq!(maker_of(&pigeon), None);
  assert_eq!(stored_images(&loser.id).len(), 0);
}

#[rstest]
fn a_flock_deleted_meanwhile_is_not_transferred(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let flock = owner.new_flock("Porch lights");
  assert!(owner.listed(&flock).is_some(), "the owner sees the flock");

  let reply = transfer_meanwhile(
    owner,
    &flock,
    &team.org,
    "DELETE FROM flocks WHERE id = $1::text::uuid",
    &[&flock],
  );

  assert_eq!(reply.status, 409);
  assert_eq!(owner.listed(&flock), None);
  assert_eq!(stored_flock(&flock), None);
}

/// Asks to move a flock while a change to it is open, and commits that change as soon as the
/// request is seen to wait for it.
#[track_caller]
fn transfer_meanwhile(
  customer: &Customer,
  flock: &str,
  org: &str,
  change: &str,
  values: &[&(dyn ToSql + Sync)],
) -> Reply {
  let mut client = db();
  let mut open = client.transaction().expect("a transaction opens");
  let row = open.query_one("SELECT pg_backend_pid()", &[]);
  let holder: i32 = row.expect("the connection has a pid").get(0);
  let changed = open.execute(change, values);
  assert_eq!(changed.expect("the flock can be changed"), 1);

  thread::scope(|scope| {
    let request = scope.spawn(|| customer.transfer(flock, org));
    wait_until("the transfer waits for the flock", || is_awaited(holder));
    open.commit().expect("the change is committed");
    request.join().expect("the transfer is answered")
  })
}

/// Whether another connection waits for a lock this one holds.
fn is_awaited(holder: i32) -> bool {
  let row = db().query_one(
    "SELECT EXISTS (SELECT FROM pg_stat_activity WHERE $1 = ANY(pg_blocking_pids(pid)))",
    &[&holder],
  );
  row.expect("the connections can be read").get(0)
}
