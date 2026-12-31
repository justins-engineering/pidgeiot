//! When a device goes back to its flock's firmware, and when it keeps it: after its pigeon's own
//! firmware is dropped, and after its board tag is changed.
//!
//! Every flock here sets a brightness beside the image, so that the other settings can be seen to
//! stay.

use rstest::rstest;
use serde_json::{Value, json};
use support::firmware::{BOARD, new_pigeon_for};
use support::flock_firmware::{OTHER_BOARD, assert_skipped, tag, takes};
use support::flocks::{Team, shared_team};
use support::org_firmware::assert_downloads;
use support::{Customer, Image, Pigeon, Timed, timed};

/// A flock with an image and a brightness, and its one pigeon, which has taken both.
struct Lit {
  flock: String,
  pigeon: Pigeon,
  image: Image,
  config: Value,
  version: i64,
}

impl Lit {
  fn new(team: &Team) -> Self {
    let owner = &team.owner;
    let flock = team.new_flock("Porch lights");
    let pigeon = new_pigeon_for(owner, &flock, "Porch light", Some(BOARD));
    let image = Image::new();
    owner.uploaded(&flock, &image);
    let config = json!({ "firmware": image.target("1.0.0"), "brightness": 40 });
    let version = version_in(&owner.configure_flock(&flock, 0, &config));
    takes(owner, &pigeon, version);
    assert_eq!(pigeon.target(), config);
    Self {
      flock,
      pigeon,
      image,
      config,
      version,
    }
  }
}

/// The version a flock's config got, from the answer to its write.
fn version_in(answer: &Value) -> i64 {
  let version = answer["config_version"].as_i64();
  version.expect("a version is a number")
}

/// Stops the test unless the device is sent this config, downloads this image, and its owner is
/// told of no skip.
#[track_caller]
fn assert_runs(owner: &Customer, pigeon: &Pigeon, config: &Value, image: &Image) {
  assert_eq!(&pigeon.target(), config, "what the device reads");
  assert_downloads(pigeon, image);
  assert_eq!(owner.shadow_of(pigeon).get("flock_apply_error"), None);
}

#[rstest]
fn a_device_goes_back_to_its_flocks_firmware_when_its_own_is_dropped(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let lit = Lit::new(team);
  let own = Image::new();
  owner.uploaded(&lit.flock, &own);
  let own = json!({ "firmware": own.target("1.0.0") });
  owner.configure(&lit.pigeon, &own).expect_status(200);
  assert_eq!(lit.pigeon.target()["firmware"], own["firmware"]);

  let reply = owner.configure(&lit.pigeon, &json!({}));

  assert_eq!(reply.status, 200);
  assert_runs(owner, &lit.pigeon, &lit.config, &lit.image);
}

/// The board tag at the moment of the drop decides, not the one before it.
#[rstest]
fn a_device_tagged_back_before_its_opt_out_is_dropped_gets_its_flocks_firmware(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let lit = Lit::new(team);
  let opt_out = json!({ "firmware": null });
  owner.configure(&lit.pigeon, &opt_out).expect_status(200);
  assert_eq!(lit.pigeon.target(), json!({ "brightness": 40 }));
  tag(owner, &lit.pigeon, OTHER_BOARD).expect_status(200);
  tag(owner, &lit.pigeon, BOARD).expect_status(200);

  let reply = owner.configure(&lit.pigeon, &json!({}));

  assert_eq!(reply.status, 200);
  assert_runs(owner, &lit.pigeon, &lit.config, &lit.image);
}

/// The board is checked when the image changes, and a write of another key does not change it.
#[rstest]
fn a_device_tagged_with_another_board_keeps_its_flocks_firmware_when_a_setting_is_changed(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let lit = Lit::new(team);
  tag(owner, &lit.pigeon, OTHER_BOARD).expect_status(200);

  let reply = owner.configure(&lit.pigeon, &json!({ "brightness": 10 }));

  assert_eq!(reply.status, 200);
  let config = json!({ "firmware": lit.image.target("1.0.0"), "brightness": 10 });
  assert_runs(owner, &lit.pigeon, &config, &lit.image);
}

#[rstest]
fn a_device_that_went_without_its_flocks_firmware_gets_it_with_the_resync_after_the_right_tag(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let lit = Lit::new(team);
  let opt_out = json!({ "firmware": null });
  owner.configure(&lit.pigeon, &opt_out).expect_status(200);
  tag(owner, &lit.pigeon, OTHER_BOARD).expect_status(200);
  let dropped = owner.configure(&lit.pigeon, &json!({}));
  dropped.expect_status(200);
  let settings = json!({ "brightness": 40 });
  assert_skipped(owner, &lit.pigeon, lit.version, &settings);

  tag(owner, &lit.pigeon, BOARD).expect_status(200);

  assert_eq!(lit.pigeon.target(), settings);
  assert_eq!(lit.pigeon.download().0, 404);

  let answer = owner.configure_flock(&lit.flock, lit.version, &lit.config);

  takes(owner, &lit.pigeon, version_in(&answer));
  assert_runs(owner, &lit.pigeon, &lit.config, &lit.image);
}
