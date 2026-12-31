//! What becomes of an image and of the device that runs it when a flock joins an organization, or a
//! pigeon moves between two of its flocks.
//!
//! The catalog itself is in `org_firmware_catalog.rs`.

use rstest::rstest;
use serde_json::json;
use support::firmware::{BOARD, new_pigeon_for};
use support::flocks::{Team, shared_team};
use support::org_firmware::{assert_downloads, assign, row_of};
use support::{Image, Timed, timed};

#[rstest]
fn a_transferred_flock_brings_its_images_and_its_devices_keep_them(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let garden = team.new_flock("Garden lights");
  let joins = owner.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &joins, "Porch light", Some(BOARD));
  let image = Image::new();
  owner.uploaded(&joins, &image);
  assign(owner, &pigeon, &image).expect_status(200);

  owner.transfer(&joins, &team.org).expect_status(200);

  let listed = row_of(&owner.catalog(&garden), &image).expect("the other flock lists the image");
  assert_eq!(listed["version"], "1.0.0");
  assert_eq!(listed["board"], BOARD);
  let mut config = json!({ "firmware": image.target("1.0.0") });
  assert_eq!(pigeon.target(), config);
  assert_downloads(&pigeon, &image);

  config["brightness"] = json!(40);
  assert_eq!(owner.configure(&pigeon, &config).status, 200);
  assert_eq!(pigeon.target(), config);
}

/// Both label the bytes for one board: the document does not say whether the organization's board
/// stands as its version does.
#[rstest]
fn bytes_the_organization_already_has_stay_one_image_as_it_labelled_them(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let garden = team.new_flock("Garden lights");
  let joins = owner.new_flock("Porch lights");
  let image = Image::new();
  let query = [("version", "2.0.0"), ("board", BOARD)];
  let kept = owner.upload(&garden, &query, &image.bytes);
  kept.expect_status(200);
  owner.uploaded(&joins, &image);

  owner.transfer(&joins, &team.org).expect_status(200);

  for flock in [&garden, &joins] {
    let catalog = owner.catalog(flock);
    let rows = catalog.as_array().expect("the images are a list").iter();
    let ours = rows.filter(|row| row["sha256"] == image.sha256);
    let labels: Vec<_> = ours
      .map(|row| json!([row["version"], row["board"]]))
      .collect();
    assert_eq!(labels, [json!(["2.0.0", BOARD])]);
  }
}

#[rstest]
fn a_pigeon_moved_inside_its_organization_keeps_its_image_and_can_still_be_configured(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let porch = team.new_flock("Porch lights");
  let garden = team.new_flock("Garden lights");
  let pigeon = new_pigeon_for(owner, &porch, "Porch light", Some(BOARD));
  let image = Image::new();
  owner.uploaded(&porch, &image);
  assign(owner, &pigeon, &image).expect_status(200);

  let body = json!({ "flock_id": garden });
  let moved = owner.send("PUT", &pigeon.route("/flock"), Some(&body));

  assert_eq!(moved.status, 200);
  assert_eq!(owner.read(&pigeon.route(""))["flock_id"], garden.as_str());
  let mut config = json!({ "firmware": image.target("1.0.0") });
  assert_eq!(pigeon.target(), config);
  config["brightness"] = json!(40);
  assert_eq!(owner.configure(&pigeon, &config).status, 200);
  assert_eq!(pigeon.target(), config);
  assert_downloads(&pigeon, &image);
}
