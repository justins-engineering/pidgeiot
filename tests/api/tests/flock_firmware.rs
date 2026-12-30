//! Which pigeons of a flock take the firmware image its config names.

use serde_json::{Value, json};
use support::{Answer, Org, Person, Pigeon, config_of};
use uuid::Uuid;

/// A board the images of `Fleet` are not built for.
const OTHER_BOARD: &str = "other_board";

/// An organization's flock, and an image for the board its pigeons are registered with.
struct Fleet {
  owner: Person,
  org: Org,
  flock: String,
  image: Value,
}

impl Fleet {
  fn new() -> Fleet {
    let owner = Person::new("owner");
    let org = Org::new(&owner);
    let flock = org.new_flock(&owner);
    let bytes = Uuid::new_v4();
    let image = firmware(&owner.upload(&flock, "1.0.0", bytes.as_bytes()).ok());
    Fleet {
      owner,
      org,
      flock,
      image,
    }
  }

  /// Replaces version `version` of the flock's config.
  fn set(&self, config: Value, version: i64) -> Answer {
    let body = json!({ "target_config": config, "config_version": version });
    let path = format!("/flocks/{}/config", self.flock);
    self.owner.call("PUT", &path, Some(body))
  }

  /// Registers a pigeon in `flock` and tags it with [`OTHER_BOARD`].
  fn new_other(&self, flock: &str) -> Pigeon {
    let pigeon = self.owner.new_pigeon(flock);
    self.tag(&pigeon, OTHER_BOARD);
    pigeon
  }

  fn tag(&self, pigeon: &Pigeon, board: &str) {
    let path = format!("/pigeons/{}", pigeon.id);
    let body = json!({ "board": board });
    self.owner.call("PUT", &path, Some(body)).ok();
  }

  /// Replaces the pigeon's own config and answers what the device is sent.
  fn set_own(&self, pigeon: &Pigeon, config: Value) -> Value {
    let path = format!("/pigeons/{}/shadow", pigeon.id);
    let body = json!({ "target_config": config });
    let shadow = self.owner.call("PUT", &path, Some(body)).ok();
    sent(&shadow)
  }
}

/// The config the device is sent, which the shadow carries as text.
fn sent(shadow: &Value) -> Value {
  let text = shadow["target_config"].as_str().expect("a config");
  serde_json::from_str(text).expect("a JSON config")
}

/// What a config says to run `image`.
fn firmware(image: &Value) -> Value {
  json!({
    "version": image["version"], "size": image["size"], "sha256": image["sha256"],
  })
}

#[test]
fn a_pigeon_the_image_is_not_built_for_takes_only_the_other_settings() {
  let fleet = Fleet::new();
  let fits = fleet.owner.new_pigeon(&fleet.flock);
  let other = fleet.new_other(&fleet.flock);
  let answer = fleet.set(json!({ "firmware": fleet.image, "interval": 60 }), 0);
  assert_eq!(answer.status, 200, "{}", answer.body);
  assert_eq!(answer.body["other_board"], json!(1));

  let taken = config_of(&fleet.owner, &fits, 1);
  assert_eq!(
    sent(&taken),
    json!({ "firmware": fleet.image, "interval": 60 })
  );
  assert_eq!(taken["flock_apply_error"], Value::Null);
  let skipped = config_of(&fleet.owner, &other, 1);
  assert_eq!(sent(&skipped), json!({ "interval": 60 }));
  assert!(skipped["flock_apply_error"].is_string(), "{skipped}");
}

#[test]
fn a_skipped_image_is_no_error_once_the_flock_names_none() {
  let fleet = Fleet::new();
  let other = fleet.new_other(&fleet.flock);
  fleet.set(json!({ "firmware": fleet.image }), 0).ok();
  config_of(&fleet.owner, &other, 1);
  fleet.set(json!({ "interval": 60 }), 1).ok();
  let config = config_of(&fleet.owner, &other, 2);
  assert_eq!(config["flock_apply_error"], Value::Null);
}

#[test]
fn a_pigeon_that_drops_its_own_image_does_not_get_one_for_another_board() {
  let fleet = Fleet::new();
  let other = fleet.new_other(&fleet.flock);
  let bytes = Uuid::new_v4();
  let own = fleet
    .owner
    .upload_for(OTHER_BOARD, &fleet.flock, "1.0.0", bytes.as_bytes())
    .ok();
  let own = json!({ "firmware": firmware(&own) });
  assert_eq!(fleet.set_own(&other, own.clone()), own);
  let set = fleet.set(json!({ "firmware": fleet.image }), 0);
  assert_eq!(set.status, 200, "{}", set.body);
  config_of(&fleet.owner, &other, 1);
  assert_eq!(fleet.set_own(&other, json!({})), json!({}));
}

#[test]
fn an_image_already_taken_is_not_checked_again() {
  let fleet = Fleet::new();
  let pigeon = fleet.owner.new_pigeon(&fleet.flock);
  fleet.set(json!({ "firmware": fleet.image }), 0).ok();
  config_of(&fleet.owner, &pigeon, 1);
  fleet.tag(&pigeon, OTHER_BOARD);

  let next = json!({ "firmware": fleet.image, "interval": 60 });
  let answer = fleet.set(next.clone(), 1);
  assert_eq!(answer.status, 200, "{}", answer.body);
  let config = config_of(&fleet.owner, &pigeon, 2);
  assert_eq!(sent(&config), next);
}

#[test]
fn a_pigeon_moves_into_a_flock_whose_image_it_cannot_take() {
  let fleet = Fleet::new();
  let config = json!({ "firmware": fleet.image, "interval": 60 });
  fleet.set(config, 0).ok();
  let elsewhere = fleet.org.new_flock(&fleet.owner);
  let other = fleet.new_other(&elsewhere);

  let path = format!("/pigeons/{}/flock", other.id);
  let body = json!({ "flock_id": fleet.flock });
  let moved = fleet.owner.call("PUT", &path, Some(body));
  assert_eq!(moved.status, 200, "{}", moved.body);
  let config = config_of(&fleet.owner, &other, 1);
  assert_eq!(sent(&config), json!({ "interval": 60 }));
}
