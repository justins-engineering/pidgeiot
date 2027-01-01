//! The organization recorded as the maker of a pigeon. No answer carries it, so the tests read it
//! with their own SQL.

use rstest::rstest;
use serde_json::json;
use support::flocks::{Team, shared_team};
use support::org_firmware::{maker_of, stored_images};
use support::pigeons::stored_pigeon;
use support::roles::{Roles, shared_roles};
use support::timing::wait_until;
use support::{Customer, Image, Pigeon, Timed, db, timed};

#[rstest]
fn a_pigeon_registered_in_an_organization_has_it_as_its_maker(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let [porch, garden] = ["Porch lights", "Garden lights"].map(|name| team.new_flock(name));

  let pigeon = team.new_pigeon(&porch);

  assert_eq!(maker_of(&pigeon), Some(team.org.clone()));

  move_to(&team.owner, &pigeon, &garden);

  assert_eq!(maker_of(&pigeon), Some(team.org.clone()));
}

#[rstest]
fn a_personal_pigeon_has_no_maker_until_its_flock_is_transferred(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.owner.new_flock("Porch lights");
  let pigeon = team.new_pigeon(&flock);
  assert_eq!(maker_of(&pigeon), None);

  let reply = team.owner.transfer(&flock, &team.org);

  assert_eq!(reply.status, 200);
  assert_eq!(maker_of(&pigeon), Some(team.org.clone()));
}

/// Organizations of its own, because it deletes one. The move is between flocks of the holder, so
/// a maker taken from the new flock would be another one.
#[rstest]
fn a_pigeon_keeps_its_first_maker_and_the_holder_follows_when_that_is_deleted(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let [maker, holder] = [(); 2].map(|()| team.new_org_of_the_owner());
  let flock = maker.new_flock("Porch lights");
  let pigeon = team.new_pigeon(&flock);
  owner.uploaded(&flock, &Image::new());

  give(&flock, &holder.id);

  assert_eq!(maker_of(&pigeon), Some(maker.id.clone()));
  assert_eq!(stored_images(&maker.id).len(), 1);

  move_to(owner, &pigeon, &holder.new_flock("Garden lights"));

  assert_eq!(maker_of(&pigeon), Some(maker.id.clone()));

  let deleted = owner.send("DELETE", &maker.route(""), None);

  assert_eq!(deleted.status, 200);
  assert_eq!(maker_of(&pigeon), Some(holder.id.clone()));
  assert_eq!(stored_images(&maker.id).len(), 0);
}

/// The member reads another pigeon of the flock while their organization still holds it, so only
/// who holds the pigeon decides. Who that is may be remembered for a while, so nobody asks for the
/// pigeon itself before.
#[rstest]
fn the_maker_gives_no_access(#[from(timed)] _timed: Timed, #[from(shared_roles)] roles: &Roles) {
  let team = roles.org.team;
  let holder = team.new_org_of_the_owner();
  let flock = roles.org.new_flock("Porch lights");
  let [pigeon, beside] = [(); 2].map(|()| team.new_pigeon(&flock));
  team.member.read(&beside.route(""));

  give(&flock, &holder.id);

  assert_eq!(maker_of(&pigeon), Some(roles.org.id.clone()));
  let by_the_member = team.member.send("GET", &pigeon.route(""), None);
  assert_eq!(by_the_member.status, 403);
  let by_the_owner = team.owner.send("GET", &pigeon.route(""), None);
  assert_eq!(by_the_owner.status, 200, "for the owner of both");
}

/// Moves a pigeon to another flock and waits until the stored pigeon is there.
fn move_to(customer: &Customer, pigeon: &Pigeon, flock: &str) {
  let body = json!({ "flock_id": flock });
  let moved = customer.send("PUT", &pigeon.route("/flock"), Some(&body));
  assert_eq!(moved.status, 200);
  wait_until("the stored pigeon is in its new flock", || {
    stored_pigeon(&pigeon.id).expect("the pigeon is stored")["flock_id"] == flock
  });
}

/// Hands a flock from one organization to another. By SQL, because no route does it.
fn give(flock: &str, org: &str) {
  let given = db().execute(
    "UPDATE flocks SET org_id = $2::text::uuid WHERE id = $1::text::uuid",
    &[&flock, &org],
  );
  assert_eq!(given.expect("a flock can be handed over"), 1);
}
