//! A device that had its flock's firmware and went without it since: after its pigeon dropped a
//! `firmware` key of its own under another board, and once its flock's image comes back.
//!
//! Every flock here sets a brightness beside the image, so that the other settings can be seen to
//! stay. Nothing waits after a drop: its answer comes when the change is made.

use rstest::rstest;
use serde_json::{Value, json};
use support::firmware::{BOARD, new_pigeon_for};
use support::flock_firmware::{OTHER_BOARD, assert_skipped, tag, takes};
use support::flocks::{Team, inside, shared_team};
use support::org_firmware::assert_downloads;
use support::{Image, Timed, timed};

/// The version a flock's config got, from the answer to its write.
fn version_in(answer: &Value) -> i64 {
  let version = answer["config_version"].as_i64();
  version.expect("a version is a number")
}

/// Its pigeon is tagged with another board by then. The copy holds the same bytes, but another
/// version of them is another image.
#[rstest]
fn a_device_goes_without_its_flocks_firmware_when_its_own_copy_had_another_version(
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
  let copy = json!({ "firmware": image.target("1.0.1") });
  owner.configure(&pigeon, &copy).expect_status(200);
  let with_the_copy = json!({ "firmware": image.target("1.0.1"), "brightness": 40 });
  assert_eq!(pigeon.target(), with_the_copy);
  tag(owner, &pigeon, OTHER_BOARD).expect_status(200);

  let reply = owner.configure(&pigeon, &json!({}));

  assert_eq!(reply.status, 200);
  assert_skipped(owner, &pigeon, version, &json!({ "brightness": 40 }));
}

/// It took the image once, and that alone does not bring it back.
#[rstest]
fn a_device_that_went_without_its_flocks_firmware_gets_it_with_the_next_flock_write_only(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &flock, "Porch light", Some(BOARD));
  let [image, own] = [(); 2].map(|()| Image::new());
  owner.uploaded(&flock, &image);
  owner.uploaded(&flock, &own);
  let config = json!({ "firmware": image.target("1.0.0"), "brightness": 40 });
  let first = version_in(&owner.configure_flock(&flock, 0, &config));
  takes(owner, &pigeon, first);
  assert_eq!(pigeon.target(), config);
  let configure = |own| owner.configure(&pigeon, &own).expect_status(200);
  configure(json!({ "firmware": own.target("1.0.0") }));
  tag(owner, &pigeon, OTHER_BOARD).expect_status(200);
  configure(json!({}));
  let settings = json!({ "brightness": 40 });
  assert_skipped(owner, &pigeon, first, &settings);
  tag(owner, &pigeon, BOARD).expect_status(200);
  configure(json!({ "firmware": null }));

  configure(json!({}));

  assert_skipped(owner, &pigeon, first, &settings);

  let config = json!({ "firmware": image.target("1.0.0"), "brightness": 80 });
  let next = version_in(&owner.configure_flock(&flock, first, &config));

  takes(owner, &pigeon, next);
  assert_eq!(pigeon.target(), config, "what the device reads");
  assert_downloads(&pigeon, &image);
  let shadow = owner.shadow_of(&pigeon);
  assert_eq!(inside(&shadow["flock_config"]), config);
  assert_eq!(shadow.get("flock_apply_error"), None);
}
