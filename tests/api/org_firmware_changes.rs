//! What becomes of an image and its catalog when it is bound, let go by a config, or joined by a
//! flock's transfer.
//!
//! The shared catalog itself is in `org_firmware_catalog.rs`.

use rstest::rstest;
use serde_json::json;
use support::firmware::{BOARD, new_pigeon_for};
use support::flocks::{Team, shared_team};
use support::org_firmware::{assert_downloads, assign, bind, release, row_of};
use support::{Image, Timed, timed};

#[rstest]
fn an_image_bound_after_its_upload_is_not_released(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &flock, "Porch light", Some(BOARD));
  let image = Image::new();
  let row = owner.uploaded(&flock, &image);
  let listed = || row_of(&owner.catalog(&flock), &image).expect("the image is listed");
  let bound = bind(owner, &flock, &row, &pigeon);
  assert_eq!(bound.status, 200);
  assert_eq!(bound.json()["bound_pigeon_id"], pigeon.id.as_str());
  let before = listed();

  let refused = release(owner, &flock, &row, true);

  assert_eq!(refused.status, 409);
  let after = listed();
  assert_eq!(after["bound_pigeon_id"], pigeon.id.as_str());
  assert_eq!(after["released"], false);
  assert_eq!(after, before);
}

/// The garden has no pigeon, and the same bytes also lie in a personal flock, so its config is the
/// one thing that holds the image.
#[rstest]
fn an_image_is_deleted_once_no_flocks_config_names_it(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let [porch, garden] = ["Porch lights", "Garden lights"].map(|name| team.new_flock(name));
  let image = Image::new();
  owner.uploaded(&owner.new_flock("Shed lights"), &image);
  let row = owner.uploaded(&porch, &image);
  let config = json!({ "firmware": image.target("1.0.0") });
  let named = owner.configure_flock(&garden, 0, &config);

  let refused = owner.delete_image(&porch, &row);

  assert_eq!(refused.status, 409);
  assert_eq!(row_of(&owner.catalog(&porch), &image), Some(row.clone()));

  let version = named["config_version"].as_i64();
  let version = version.expect("the answer holds the config's version");
  owner.configure_flock(&garden, version, &json!({}));
  let deleted = owner.delete_image(&porch, &row);

  assert_eq!(deleted.status, 200);
  for flock in [&porch, &garden] {
    assert_eq!(row_of(&owner.catalog(flock), &image), None);
  }
}

/// An organization of its own, because it reads a whole catalog.
#[rstest]
fn a_joining_flock_adds_its_image_and_its_pigeon_stays_on_one_already_held(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let org = team.new_org_of_the_owner();
  let garden = org.new_flock("Garden lights");
  let joins = owner.new_flock("Porch lights");
  let [held, brought] = [Image::new(), Image::new()];
  owner.uploaded(&garden, &held);
  owner.uploaded(&joins, &held);
  owner.uploaded(&joins, &brought);
  let pigeon = new_pigeon_for(owner, &joins, "Porch light", Some(BOARD));
  assign(owner, &pigeon, &held).expect_status(200);

  owner.transfer(&joins, &org.id).expect_status(200);
  assert_eq!(pigeon.target(), json!({ "firmware": held.target("1.0.0") }));

  let config = json!({ "firmware": held.target("1.0.0"), "brightness": 40 });
  assert_eq!(owner.configure(&pigeon, &config).status, 200);
  assert_eq!(pigeon.target(), config);
  assert_downloads(&pigeon, &held);

  let mut both = [held.sha256, brought.sha256];
  both.sort();
  for flock in [&garden, &joins] {
    let catalog = owner.catalog(flock);
    let rows = catalog.as_array().expect("the images are a list").iter();
    let mut listed: Vec<_> = rows.map(|row| row["sha256"].as_str()).collect();
    listed.sort();
    assert_eq!(listed, both.each_ref().map(|sum| Some(sum.as_str())));
  }
}

#[rstest]
fn a_catalog_nothing_was_uploaded_to_lists_no_image(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let elsewhere = team.new_org_of_the_owner().new_flock("Garden lights");
  let personal = owner.new_flock("Shed lights");
  let image = Image::new();
  let row = owner.uploaded(&flock, &image);
  assert_eq!(row_of(&owner.catalog(&flock), &image), Some(row));

  assert_eq!(owner.catalog(&elsewhere), json!([]));
  assert_eq!(owner.catalog(&personal), json!([]));
}
