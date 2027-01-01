//! A member who leaves the image, its counter or an opt-out from the flock's image out of a
//! pigeon's config. The body replaces the whole config, so leaving one out changes it, and that
//! takes a manager of the organization, or the owner of a personal pigeon.
//!
//! What a member sends with both keys in it is in `org_roles_pigeon.rs` and `pigeon_member_row.rs`.

use rstest::rstest;
use serde_json::{Value, json};
use support::flocks::{Team, inside, shared_team};
use support::pigeons::Kept;
use support::timing::wait_until;
use support::{Customer, Image, Pigeon, Timed, timed};

/// The admin then sends the last body and is let through, so only the role decided.
#[rstest]
fn a_member_does_not_leave_out_the_image_or_its_counter(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = team.owner.labelled_pigeon(&flock);
  let image = Image::new();
  team.admin.uploaded(&flock, &image);
  let stored = json!({ "firmware": image.target("1.0.0"), "firmware_repush": 1, "brightness": 40 });
  team.admin.configure(&pigeon, &stored).expect_status(200);
  let before = Read::of(&team.owner, &pigeon);
  assert_eq!(before.own_config(), stored);
  assert_eq!(pigeon.target(), stored);
  let neither = json!({ "brightness": 70 });

  before.stays_when_refused(&team.member, &without(&stored, "firmware"));
  before.stays_when_refused(&team.member, &without(&stored, "firmware_repush"));
  before.stays_when_refused(&team.member, &neither);

  let by_the_admin = team.admin.configure(&pigeon, &neither);
  assert_eq!(by_the_admin.status, 200, "for the admin");
  let shadow = team.owner.shadow_of(&pigeon);
  assert_eq!(inside(&shadow["pigeon_config"]), neither);
  assert_eq!(pigeon.target(), neither);
}

/// Without its `null` the pigeon would take the flock's image, as it does when the admin sends the
/// same.
#[rstest]
fn a_member_does_not_lift_an_opt_out_from_the_flocks_image(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = team.owner.labelled_pigeon(&flock);
  let stored = json!({ "firmware": null, "interval": 60 });
  team.admin.configure(&pigeon, &stored).expect_status(200);
  let image = Image::new();
  team.admin.uploaded(&flock, &image);
  let flocks = json!({ "firmware": image.target("1.0.0") });
  team.admin.configure_flock(&flock, 0, &flocks);
  wait_until("the pigeon took its flock's config", || {
    team.owner.shadow_of(&pigeon)["flock_version"] == 1
  });
  let before = Read::of(&team.owner, &pigeon);
  assert_eq!(before.own_config(), stored);
  assert_eq!(pigeon.target(), json!({ "interval": 60 }));
  let lifted = without(&stored, "firmware");

  before.stays_when_refused(&team.member, &lifted);

  let by_the_admin = team.admin.configure(&pigeon, &lifted);
  assert_eq!(by_the_admin.status, 200, "for the admin");
  assert_eq!(
    pigeon.target(),
    json!({ "firmware": image.target("1.0.0"), "interval": 60 })
  );
}

/// The pigeon goes at the end: a free account has room for ten, and other tests use this one.
#[rstest]
fn a_friend_who_is_a_member_does_not_leave_out_the_image(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let (owner, friend) = (&team.stranger, &team.member);
  let flock = owner.new_flock("Garden lights");
  let pigeon = owner.labelled_pigeon(&flock);
  let granted = owner.grant(&pigeon, &team.user_id(friend), "member");
  granted.expect_status(200);
  let image = Image::new();
  owner.uploaded(&flock, &image);
  let stored = json!({ "firmware": image.target("1.0.0"), "firmware_repush": 1, "brightness": 40 });
  owner.configure(&pigeon, &stored).expect_status(200);
  let before = Read::of(owner, &pigeon);
  assert_eq!(before.own_config(), stored);
  assert_eq!(pigeon.target(), stored);
  let no_image = without(&stored, "firmware");

  before.stays_when_refused(friend, &no_image);
  before.stays_when_refused(friend, &without(&stored, "firmware_repush"));

  let by_the_owner = owner.configure(&pigeon, &no_image);
  assert_eq!(by_the_owner.status, 200, "for the owner");
  assert_eq!(
    pigeon.target(),
    json!({ "firmware_repush": 1, "brightness": 40 })
  );
  let gone = owner.send("DELETE", &pigeon.route(""), None);
  gone.expect_status(200);
}

/// What an owner and the device read of a pigeon at one time.
struct Read<'a> {
  owner: &'a Customer,
  pigeon: &'a Pigeon,
  /// The shadow with both layers.
  shadow: Value,
  /// The shadow the device is answered.
  device: Value,
  kept: Kept,
}

impl<'a> Read<'a> {
  fn of(owner: &'a Customer, pigeon: &'a Pigeon) -> Self {
    Self {
      owner,
      pigeon,
      shadow: owner.shadow_of(pigeon),
      device: pigeon.shadow(),
      kept: Kept::of(owner, pigeon),
    }
  }

  /// The pigeon's own layer.
  fn own_config(&self) -> Value {
    inside(&self.shadow["pigeon_config"])
  }

  /// Sends a config that has to be refused, and reads everything again.
  #[track_caller]
  fn stays_when_refused(&self, member: &Customer, config: &Value) {
    let reply = member.configure(self.pigeon, config);

    assert_eq!(reply.status, 403, "for {config}");
    let after = Self::of(self.owner, self.pigeon);
    assert_eq!(after.device, self.device, "for the device after {config}");
    assert_eq!(after.shadow, self.shadow, "for the owner after {config}");
    assert_eq!(self.kept.changed(&after.kept), None, "after {config}");
  }
}

/// A config less one of its keys.
fn without(config: &Value, key: &str) -> Value {
  let mut config = config.clone();
  let entries = config.as_object_mut().expect("a config is an object");
  entries.remove(key).expect("the key was in the config");
  config
}
