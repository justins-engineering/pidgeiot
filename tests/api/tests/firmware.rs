//! The firmware catalog an organization's flocks share, and the images it releases.

use rstest::rstest;
use serde_json::{Value, json};
use support::{Org, Person, race_for_flock};
use uuid::Uuid;

/// Bytes no other test uploads.
fn new_build() -> Vec<u8> {
  Uuid::new_v4().as_bytes().to_vec()
}

/// An organization with two flocks, and an image uploaded through the first.
struct Fleet {
  owner: Person,
  org: Org,
  first: String,
  second: String,
  build: Vec<u8>,
  image: Value,
}

impl Fleet {
  fn new() -> Fleet {
    let owner = Person::new("owner");
    let org = Org::new(&owner);
    let first = org.new_flock(&owner);
    let second = org.new_flock(&owner);
    let build = new_build();
    let image = owner.upload(&first, "1.0.0", &build).ok();
    Fleet {
      owner,
      org,
      first,
      second,
      build,
      image,
    }
  }
}

fn catalog(person: &Person, flock: &str) -> Vec<Value> {
  let images = person
    .call("GET", &format!("/flocks/{flock}/firmware"), None)
    .ok();
  images.as_array().expect("a list").clone()
}

/// The path of `image` in the catalog of `flock`.
fn path_of(flock: &str, image: &Value) -> String {
  let id = image["id"].as_str().expect("an id");
  format!("/flocks/{flock}/firmware/{id}")
}

/// A config that has its pigeons run `image`.
fn running(image: &Value) -> Value {
  json!({ "firmware": {
    "version": image["version"], "size": image["size"], "sha256": image["sha256"],
  }})
}

fn set_pigeon(person: &Person, pigeon: &str, config: Value) -> support::Answer {
  let body = json!({ "target_config": config });
  person.call("PUT", &format!("/pigeons/{pigeon}/shadow"), Some(body))
}

fn set_flock(person: &Person, flock: &str, config: Value, version: i32) -> support::Answer {
  let body = json!({ "target_config": config, "config_version": version });
  person.call("PUT", &format!("/flocks/{flock}/config"), Some(body))
}

fn release(person: &Person, flock: &str, image: &Value, released: bool) -> support::Answer {
  let path = format!("{}/release", path_of(flock, image));
  person.call("PUT", &path, Some(json!({ "released": released })))
}

fn bind(person: &Person, flock: &str, image: &Value, pigeon: &str) -> support::Answer {
  let path = format!("{}/binding", path_of(flock, image));
  person.call("PUT", &path, Some(json!({ "pigeon_id": pigeon })))
}

#[test]
fn an_image_is_in_the_catalog_of_every_flock_of_its_organization() {
  let fleet = Fleet::new();
  let seen = catalog(&fleet.owner, &fleet.second);
  assert_eq!(seen.len(), 1);
  assert_eq!(seen[0]["id"], fleet.image["id"]);
  assert_eq!(seen[0]["flock_id"], json!(fleet.second));
}

#[test]
fn a_pigeon_takes_an_image_uploaded_through_another_flock() {
  let fleet = Fleet::new();
  let pigeon = fleet.owner.new_pigeon(&fleet.second);
  let path = format!("/pigeons/{}/firmware", pigeon.id);
  let offered = fleet.owner.call("GET", &path, None).ok();
  assert_eq!(offered[0]["id"], fleet.image["id"]);

  let set = set_pigeon(&fleet.owner, &pigeon.id, running(&fleet.image));
  assert_eq!(set.status, 200, "{}", set.body);
}

#[test]
fn a_flock_takes_an_image_uploaded_through_another_flock() {
  let fleet = Fleet::new();
  fleet.owner.new_pigeon(&fleet.second);
  let set = set_flock(&fleet.owner, &fleet.second, running(&fleet.image), 0);
  assert_eq!(set.status, 200, "{}", set.body);
}

#[rstest]
#[case::another_organization(true)]
#[case::a_personal_flock(false)]
fn an_image_stays_inside_its_organization(#[case] in_an_organization: bool) {
  let fleet = Fleet::new();
  let flock = if in_an_organization {
    let other = Org::new(&fleet.owner);
    other.new_flock(&fleet.owner)
  } else {
    fleet.owner.new_flock()
  };
  assert_eq!(catalog(&fleet.owner, &flock), Vec::<Value>::new());
  let pigeon = fleet.owner.new_pigeon(&flock);
  let set = set_pigeon(&fleet.owner, &pigeon.id, running(&fleet.image));
  assert_eq!(set.status, 400, "{}", set.body);
}

#[test]
fn the_same_bytes_are_one_image_whichever_flock_they_come_through() {
  let fleet = Fleet::new();
  let again = fleet.owner.upload(&fleet.second, "1.0.1", &fleet.build);
  assert_eq!(again.ok()["id"], fleet.image["id"]);
  let seen = catalog(&fleet.owner, &fleet.first);
  assert_eq!(seen.len(), 1);
  assert_eq!(seen[0]["version"], json!("1.0.1"));
}

#[test]
fn an_image_a_pigeon_of_another_flock_runs_is_not_deleted() {
  let fleet = Fleet::new();
  let pigeon = fleet.owner.new_pigeon(&fleet.second);
  // A second catalog with the bytes, so they outlive this one's row.
  let personal = fleet.owner.new_flock();
  fleet.owner.upload(&personal, "1.0.0", &fleet.build).ok();
  set_pigeon(&fleet.owner, &pigeon.id, running(&fleet.image)).ok();

  let path = path_of(&fleet.first, &fleet.image);
  let refused = fleet.owner.call("DELETE", &path, None);
  assert_eq!(refused.status, 409, "{}", refused.body);
  set_pigeon(&fleet.owner, &pigeon.id, json!({})).ok();
  assert_eq!(fleet.owner.call("DELETE", &path, None).status, 200);
}

#[test]
fn an_image_another_flock_sets_is_not_deleted() {
  let fleet = Fleet::new();
  let personal = fleet.owner.new_flock();
  fleet.owner.upload(&personal, "1.0.0", &fleet.build).ok();
  set_flock(&fleet.owner, &fleet.second, running(&fleet.image), 0).ok();

  let path = path_of(&fleet.first, &fleet.image);
  let refused = fleet.owner.call("DELETE", &path, None);
  assert_eq!(refused.status, 409, "{}", refused.body);
  set_flock(&fleet.owner, &fleet.second, json!({}), 1).ok();
  assert_eq!(fleet.owner.call("DELETE", &path, None).status, 200);
}

#[test]
fn a_deleted_flock_leaves_the_images_uploaded_through_it() {
  let fleet = Fleet::new();
  let path = format!("/flocks/{}", fleet.first);
  fleet.owner.call("DELETE", &path, None).ok();
  let seen = catalog(&fleet.owner, &fleet.second);
  assert_eq!(seen.len(), 1);
  assert_eq!(seen[0]["id"], fleet.image["id"]);
}

#[test]
fn a_flock_brings_its_images_into_the_organization() {
  let fleet = Fleet::new();
  let joining = fleet.owner.new_flock();
  let own = fleet.owner.upload(&joining, "2.0.0", &new_build()).ok();
  // The organization already has these bytes.
  let shared = fleet.owner.upload(&joining, "1.0.0", &fleet.build).ok();
  let pigeon = fleet.owner.new_pigeon(&joining);
  set_pigeon(&fleet.owner, &pigeon.id, running(&shared)).ok();
  fleet.org.take(&fleet.owner, &joining);

  let mut hashes: Vec<Value> = catalog(&fleet.owner, &fleet.first)
    .iter()
    .map(|image| image["sha256"].clone())
    .collect();
  hashes.sort_by_key(Value::to_string);
  let mut expected = vec![own["sha256"].clone(), fleet.image["sha256"].clone()];
  expected.sort_by_key(Value::to_string);
  assert_eq!(hashes, expected);
  let kept = set_pigeon(&fleet.owner, &pigeon.id, running(&shared));
  assert_eq!(kept.status, 200, "{}", kept.body);
}

#[test]
fn a_flock_two_organizations_ask_for_at_once_stays_with_its_images() {
  let owner = Person::new("owner");
  let orgs = [Org::new(&owner), Org::new(&owner)];
  let flock = owner.new_flock();
  owner.upload(&flock, "1.0.0", &new_build()).ok();
  let ask = |org: &Org| {
    let body = json!({ "org_id": org.id });
    owner.call("POST", &format!("/flocks/{flock}/transfer"), Some(body))
  };
  let answers = race_for_flock(&flock, || ask(&orgs[0]), || ask(&orgs[1]));
  let mut statuses = answers.map(|answer| answer.status);
  statuses.sort_unstable();
  assert_eq!(statuses, [200, 409]);
  assert_eq!(catalog(&owner, &flock).len(), 1);
}

#[test]
fn an_image_is_released_and_withdrawn() {
  let fleet = Fleet::new();
  assert_eq!(fleet.image["released"], json!(false));

  let answer = release(&fleet.owner, &fleet.first, &fleet.image, true).ok();
  assert_eq!(answer["released"], json!(true));
  let seen = catalog(&fleet.owner, &fleet.second);
  assert_eq!(seen[0]["released"], json!(true));

  let answer = release(&fleet.owner, &fleet.second, &fleet.image, false).ok();
  assert_eq!(answer["released"], json!(false));
  let seen = catalog(&fleet.owner, &fleet.first);
  assert_eq!(seen[0]["released"], json!(false));
}

#[rstest]
#[case::admin("admin", 200)]
#[case::member("member", 403)]
#[case::viewer("viewer", 403)]
fn who_releases_an_image(#[case] role: &str, #[case] status: u16) {
  let fleet = Fleet::new();
  let person = Person::new(role);
  fleet.org.set_role(&person, role);
  let answer = release(&person, &fleet.first, &fleet.image, true);
  assert_eq!(answer.status, status, "{}", answer.body);
}

#[test]
fn only_an_image_of_this_catalog_is_released() {
  let fleet = Fleet::new();
  let elsewhere = fleet.owner.new_flock();
  let answer = release(&fleet.owner, &elsewhere, &fleet.image, true);
  assert_eq!(answer.status, 404, "{}", answer.body);
}

#[test]
fn an_image_built_for_one_pigeon_is_not_released() {
  let fleet = Fleet::new();
  let pigeon = fleet.owner.new_pigeon(&fleet.first);
  bind(&fleet.owner, &fleet.first, &fleet.image, &pigeon.id).ok();
  let refused = release(&fleet.owner, &fleet.first, &fleet.image, true);
  assert_eq!(refused.status, 409, "{}", refused.body);
}

#[test]
fn a_released_image_is_not_bound_to_one_pigeon() {
  let fleet = Fleet::new();
  let pigeon = fleet.owner.new_pigeon(&fleet.first);
  release(&fleet.owner, &fleet.first, &fleet.image, true).ok();
  let refused = bind(&fleet.owner, &fleet.first, &fleet.image, &pigeon.id);
  assert_eq!(refused.status, 409, "{}", refused.body);
}
