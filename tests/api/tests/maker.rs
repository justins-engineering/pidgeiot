//! The organization recorded as the maker of a pigeon.

use support::{Org, Person, maker_of, set_maker};

#[test]
fn a_pigeon_records_the_organization_it_is_registered_in() {
  let owner = Person::new("owner");
  let org = Org::new(&owner);
  let flock = org.new_flock(&owner);
  let pigeon = owner.new_pigeon(&flock);
  assert_eq!(maker_of(&pigeon), Some(org.id));
}

#[test]
fn a_personal_flock_gives_its_pigeons_no_maker_until_an_organization_takes_it() {
  let owner = Person::new("owner");
  let org = Org::new(&owner);
  let flock = owner.new_flock();
  let pigeon = owner.new_pigeon(&flock);
  assert_eq!(maker_of(&pigeon), None);
  org.take(&owner, &flock);
  assert_eq!(maker_of(&pigeon), Some(org.id));
}

#[test]
fn a_recorded_maker_outlasts_a_change_of_flock() {
  let owner = Person::new("owner");
  let maker = Org::new(&owner);
  let holder = Org::new(&owner);
  let flock = holder.new_flock(&owner);
  let other = holder.new_flock(&owner);
  let pigeon = owner.new_pigeon(&flock);
  set_maker(&pigeon, &maker);

  let path = format!("/pigeons/{}/flock", pigeon.id);
  let body = serde_json::json!({ "flock_id": other });
  owner.call("PUT", &path, Some(body)).ok();
  assert_eq!(maker_of(&pigeon), Some(maker.id));
}

#[test]
fn the_holder_becomes_the_maker_when_the_makers_organization_is_deleted() {
  let owner = Person::new("owner");
  let maker = Org::new(&owner);
  let holder = Org::new(&owner);
  let flock = holder.new_flock(&owner);
  let pigeon = owner.new_pigeon(&flock);
  set_maker(&pigeon, &maker);

  let path = format!("/orgs/{}", maker.id);
  owner.call("DELETE", &path, None).ok();
  assert_eq!(maker_of(&pigeon), Some(holder.id));
}
