//! What a device runs once its pigeon drops a `firmware` key of its own: its flock's image, or
//! none.
//!
//! Every flock here sets a brightness beside the image, so that the other settings can be seen to
//! stay. Nothing waits after a drop: its answer comes when the change is made.

use rstest::rstest;
use serde_json::{Value, json};
use support::firmware::{BOARD, new_pigeon_for};
use support::flock_firmware::{OTHER_BOARD, assert_skipped, tag, takes, uploaded_on};
use support::flocks::{Team, inside, shared_team};
use support::org_firmware::assert_downloads;
use support::{Customer, Image, Pigeon, Timed, timed};

/// The version a flock's config got, from the answer to its write.
fn version_in(answer: &Value) -> i64 {
  let version = answer["config_version"].as_i64();
  version.expect("a version is a number")
}

/// Stops the test unless a pigeon without a config of its own has all of its flock's config, its
/// device downloads this image, and its owner is told of no skip.
#[track_caller]
fn assert_runs(owner: &Customer, pigeon: &Pigeon, config: &Value, image: &Image) {
  assert_eq!(&pigeon.target(), config, "what the device reads");
  assert_downloads(pigeon, image);
  let shadow = owner.shadow_of(pigeon);
  assert_eq!(&inside(&shadow["flock_config"]), config);
  assert_eq!(shadow.get("flock_apply_error"), None);
}

#[rstest]
fn a_device_keeps_its_flocks_firmware_when_its_own_copy_is_dropped_under_another_board(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &flock, "Porch light", Some(BOARD));
  let image = Image::new();
  owner.uploaded(&flock, &image);
  let config = json!({ "firmware": image.target("1.0.0"), "brightness": 40 });
  let version = version_in(&owner.configure_flock(&flock, 0, &config));
  takes(owner, &pigeon, version);
  let copy = json!({ "firmware": image.target("1.0.0") });
  owner.configure(&pigeon, &copy).expect_status(200);
  tag(owner, &pigeon, OTHER_BOARD).expect_status(200);

  let reply = owner.configure(&pigeon, &json!({}));

  assert_eq!(reply.status, 200);
  assert_runs(owner, &pigeon, &config, &image);
}

/// The pigeon had the image before its flock named it, so the image it targets never changes and
/// its board is not checked again.
#[rstest]
fn a_device_keeps_an_image_its_flock_names_later_when_its_own_copy_is_dropped(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &flock, "Porch light", Some(BOARD));
  let image = Image::new();
  owner.uploaded(&flock, &image);
  let own = json!({ "firmware": image.target("1.0.0") });
  owner.configure(&pigeon, &own).expect_status(200);
  tag(owner, &pigeon, OTHER_BOARD).expect_status(200);
  let config = json!({ "firmware": image.target("1.0.0"), "brightness": 40 });
  let version = version_in(&owner.configure_flock(&flock, 0, &config));
  takes(owner, &pigeon, version);

  let reply = owner.configure(&pigeon, &json!({}));

  assert_eq!(reply.status, 200);
  assert_runs(owner, &pigeon, &config, &image);
}

#[rstest]
#[case::its_own_image(false)]
#[case::opted_out(true)]
fn a_device_that_skipped_under_its_own_firmware_gets_its_flocks_with_the_next_flock_write(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] opted_out: bool,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &flock, "Porch light", Some(OTHER_BOARD));
  let own = if opted_out {
    Value::Null
  } else {
    let own = Image::new();
    uploaded_on(owner, &flock, &own, OTHER_BOARD);
    own.target("1.0.0")
  };
  let own = json!({ "firmware": own });
  owner.configure(&pigeon, &own).expect_status(200);
  let image = Image::new();
  owner.uploaded(&flock, &image);
  let config = json!({ "firmware": image.target("1.0.0"), "brightness": 40 });
  let first = version_in(&owner.configure_flock(&flock, 0, &config));
  takes(owner, &pigeon, first);
  tag(owner, &pigeon, BOARD).expect_status(200);

  let reply = owner.configure(&pigeon, &json!({}));

  assert_eq!(reply.status, 200);
  assert_skipped(owner, &pigeon, first, &json!({ "brightness": 40 }));

  let config = json!({ "firmware": image.target("1.0.0"), "brightness": 80 });
  let next = version_in(&owner.configure_flock(&flock, first, &config));

  takes(owner, &pigeon, next);
  assert_runs(owner, &pigeon, &config, &image);
}

#[rstest]
fn a_device_that_skipped_does_not_get_its_flocks_firmware_by_dropping_an_image_set_since(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &flock, "Porch light", Some(OTHER_BOARD));
  let image = Image::new();
  owner.uploaded(&flock, &image);
  let config = json!({ "firmware": image.target("1.0.0"), "brightness": 40 });
  let version = version_in(&owner.configure_flock(&flock, 0, &config));
  takes(owner, &pigeon, version);
  tag(owner, &pigeon, BOARD).expect_status(200);
  let own = Image::new();
  owner.uploaded(&flock, &own);
  let own = json!({ "firmware": own.target("1.0.0") });
  owner.configure(&pigeon, &own).expect_status(200);
  assert_eq!(pigeon.target()["firmware"], own["firmware"]);

  let reply = owner.configure(&pigeon, &json!({}));

  assert_eq!(reply.status, 200);
  assert_skipped(owner, &pigeon, version, &json!({ "brightness": 40 }));
}

/// Uploading the same bytes again with another board changes the board the image is for.
#[rstest]
fn a_device_goes_back_to_its_flocks_firmware_by_the_board_the_image_has_then(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let [stays, retagged] =
    ["Porch light", "Garden light"].map(|name| new_pigeon_for(owner, &flock, name, Some(BOARD)));
  let image = Image::new();
  owner.uploaded(&flock, &image);
  let config = json!({ "firmware": image.target("1.0.0"), "brightness": 40 });
  let version = version_in(&owner.configure_flock(&flock, 0, &config));
  let opt_out = json!({ "firmware": null });
  for pigeon in [&stays, &retagged] {
    takes(owner, pigeon, version);
    owner.configure(pigeon, &opt_out).expect_status(200);
  }
  tag(owner, &retagged, OTHER_BOARD).expect_status(200);
  uploaded_on(owner, &flock, &image, OTHER_BOARD);

  for pigeon in [&stays, &retagged] {
    let reply = owner.configure(pigeon, &json!({}));
    assert_eq!(reply.status, 200);
  }

  assert_skipped(owner, &stays, version, &json!({ "brightness": 40 }));
  assert_runs(owner, &retagged, &config, &image);
}
