//! The one firmware catalog all flocks of an organization share, and who it is closed to.
//!
//! What a flock brings along when it joins is in `org_firmware_transfer.rs`.

use rstest::rstest;
use serde_json::{Value, json};
use support::db::stored_shadow;
use support::firmware::{BOARD, id_of, new_pigeon_for};
use support::flocks::{Team, shared_team};
use support::org_firmware::{
  assert_downloads, assign, bind, images_of, release, row_of, stored_images, uploaded_for,
};
use support::timing::wait_until;
use support::{Customer, Image, Timed, db, timed};

const OTHER_BOARD: &str = "garden_light/esp32c6/hpcore";

#[rstest]
fn a_device_gets_an_image_uploaded_through_another_flock_of_its_organization(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let [porch, garden] = two_flocks(team);
  let pigeon = new_pigeon_for(owner, &garden, "Garden light", Some(BOARD));
  let image = Image::new();

  let uploaded = owner.uploaded(&porch, &image);

  let listed = row_of(&owner.catalog(&garden), &image).expect("the other flock lists the image");
  assert_eq!(listed["id"], uploaded["id"]);
  assert_eq!(listed["flock_id"], garden.as_str());
  let offered = row_of(&images_of(owner, &pigeon), &image).expect("the pigeon may take the image");
  assert_eq!(offered["id"], uploaded["id"]);
  assert_eq!(assign(owner, &pigeon, &image).status, 200);
  assert_downloads(&pigeon, &image);
}

#[rstest]
fn a_flocks_config_gives_its_pigeons_an_image_uploaded_through_another_flock(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let [porch, garden] = two_flocks(team);
  let pigeon = new_pigeon_for(owner, &garden, "Garden light", Some(BOARD));
  let image = Image::new();
  owner.uploaded(&porch, &image);
  let config = json!({ "firmware": image.target("1.0.0") });

  let body = json!({ "target_config": config, "config_version": 0 });
  let reply = owner.put_flock_config(&garden, &body);

  assert_eq!(reply.status, 200);
  wait_until("the device reads the image as its target", || {
    pigeon.target() == config
  });
  assert_downloads(&pigeon, &image);
}

/// The same bytes also lie in a personal flock, so it is not the last copy that is kept.
#[rstest]
fn an_image_another_flocks_pigeon_is_to_run_is_not_deleted(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let [porch, garden] = two_flocks(team);
  let pigeon = new_pigeon_for(owner, &garden, "Alder", Some(BOARD));
  let image = Image::new();
  owner.uploaded(&owner.new_flock("Shed lights"), &image);
  let row = owner.uploaded(&porch, &image);
  assign(owner, &pigeon, &image).expect_status(200);

  let refused = owner.delete_image(&porch, &row);

  assert_eq!(refused.status, 409);
  assert_names(&refused.text, &[("Alder", &pigeon.id)]);
  assert_eq!(row_of(&owner.catalog(&porch), &image), Some(row.clone()));
  assert_downloads(&pigeon, &image);

  owner.configure(&pigeon, &json!({})).expect_status(200);
  wait_until("the stored target names no image", || {
    let target = &stored_shadow(&pigeon.id)["target_config"];
    !target.to_string().contains(&image.sha256)
  });
  assert_eq!(owner.delete_image(&porch, &row).status, 200);
  for flock in [&porch, &garden] {
    assert_eq!(row_of(&owner.catalog(flock), &image), None);
  }
}

#[rstest]
fn an_image_another_flocks_config_names_is_neither_deleted_nor_bound(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let porch = team.new_flock("Porch lights");
  let garden = team.new_flock("Rowan");
  let beside = new_pigeon_for(owner, &porch, "Porch light", Some(BOARD));
  let pigeon = new_pigeon_for(owner, &garden, "Alder", Some(BOARD));
  let image = Image::new();
  let row = owner.uploaded(&porch, &image);
  let config = json!({ "firmware": image.target("1.0.0") });
  owner.configure_flock(&garden, 0, &config);
  wait_until("the device reads the image as its target", || {
    pigeon.target() == config
  });

  let deleted = owner.delete_image(&porch, &row);

  assert_eq!(deleted.status, 409);
  assert_names(&deleted.text, &[("Rowan", &garden)]);
  assert_eq!(row_of(&owner.catalog(&porch), &image), Some(row.clone()));

  let bound = bind(owner, &porch, &row, &beside);

  assert_eq!(bound.status, 409);
  assert_names(&bound.text, &[("Rowan", &garden), ("Alder", &pigeon.id)]);
  let after = row_of(&owner.catalog(&porch), &image).expect("the image is still listed");
  assert_eq!(after["bound_pigeon_id"], Value::Null);
  assert_eq!(after, row);
  assert_downloads(&pigeon, &image);
}

/// An organization of its own, because it reads a whole catalog and its order. The document does
/// not say whether bytes uploaded again count as the newest, so the test's own SQL sets the times.
#[rstest]
fn the_same_bytes_through_another_flock_update_the_one_image(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let org = team.new_org_of_the_owner();
  let [porch, garden] = ["Porch lights", "Garden lights"].map(|name| org.new_flock(name));
  let image = Image::new();
  let first = owner.uploaded(&porch, &image);

  let query = [("version", "2.0.0"), ("board", OTHER_BOARD)];
  let again = owner.upload(&garden, &query, &image.bytes);

  assert_eq!(again.status, 200);
  let again = again.json();
  assert_eq!(again["id"], first["id"]);
  assert_eq!(again["flock_id"], garden.as_str());
  let labels = |row: &Value| json!([row["sha256"], row["version"], row["board"]]);
  let relabelled = json!([image.sha256, "2.0.0", OTHER_BOARD]);
  assert_eq!(labels(&again), relabelled);
  let listed = |flock: &str| -> Vec<Value> {
    let catalog = owner.catalog(flock);
    let rows = catalog.as_array().expect("the images are a list");
    rows.iter().map(labels).collect()
  };
  assert_eq!(listed(&porch), std::slice::from_ref(&relabelled));

  let newer = Image::new();
  let second = owner.uploaded(&garden, &newer);
  let newer_row = json!([newer.sha256, "1.0.0", BOARD]);
  let age = |row: &Value, age: &str| {
    let aged = db().execute(
      "UPDATE flock_firmware SET uploaded_at = now() - $2::text::interval
       WHERE id = $1::text::uuid",
      &[&id_of(row), &age],
    );
    assert_eq!(aged.expect("an image can be aged"), 1);
  };
  // The newest is once the row written last and once not, so the order of writing gives neither.
  age(&first, "1 hour");
  age(&second, "1 minute");
  for flock in [&porch, &garden] {
    assert_eq!(listed(flock), [newer_row.clone(), relabelled.clone()]);
  }
  age(&second, "2 hours");
  for flock in [&porch, &garden] {
    assert_eq!(listed(flock), [relabelled.clone(), newer_row.clone()]);
  }
}

/// A personal flock has a catalog of its own, which goes with it.
#[rstest]
fn a_deleted_organization_flock_leaves_its_images(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let [porch, garden] = two_flocks(team);
  let pigeon = new_pigeon_for(owner, &garden, "Garden light", Some(BOARD));
  let image = Image::new();
  let row = owner.uploaded(&porch, &image);

  assert_eq!(delete_flock(owner, &porch), 200);

  let listed = row_of(&owner.catalog(&garden), &image).expect("the image is still listed");
  assert_eq!(listed["id"], row["id"]);
  assert_eq!(assign(owner, &pigeon, &image).status, 200);
  assert_downloads(&pigeon, &image);

  let personal = owner.new_flock("Shed lights");
  owner.uploaded(&personal, &Image::new());
  assert_eq!(stored_images(&personal).len(), 1);
  assert_eq!(delete_flock(owner, &personal), 200);
  assert_eq!(stored_images(&personal).len(), 0);
}

#[rstest]
fn an_image_built_for_one_pigeon_is_shown_to_the_organization_and_offered_to_nobody_else(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let [porch, garden] = two_flocks(team);
  let its_own = new_pigeon_for(owner, &porch, "Porch light", Some(BOARD));
  let other = new_pigeon_for(owner, &garden, "Garden light", Some(BOARD));
  let config = json!({ "brightness": 40 });
  owner.configure(&other, &config).expect_status(200);
  let image = Image::new();

  uploaded_for(owner, &porch, &image, &its_own);

  let listed = row_of(&owner.catalog(&garden), &image).expect("the other flock lists the image");
  assert_eq!(listed["bound_pigeon_id"], its_own.id.as_str());
  assert_eq!(row_of(&images_of(owner, &other), &image), None);
  assert_eq!(assign(owner, &other, &image).status, 409);
  assert_eq!(other.target(), config);
  assert_eq!(assign(owner, &its_own, &image).status, 200);
  assert_downloads(&its_own, &image);

  // The catalog is shared, but a binding goes through the flock the pigeon is in.
  let unbound = Image::new();
  let row = owner.uploaded(&porch, &unbound);
  assert_eq!(bind(owner, &garden, &row, &its_own).status, 400);
  assert_eq!(row_of(&owner.catalog(&porch), &unbound), Some(row.clone()));
  assert_eq!(row["bound_pigeon_id"], Value::Null);
  let bound = bind(owner, &porch, &row, &its_own).expect_status(200);
  assert_eq!(bound.json()["bound_pigeon_id"], its_own.id.as_str());
}

/// The caller manages both flocks and the pigeon has the image's board, so only the catalog is in
/// the way. The same release through a flock that shares the catalog is taken.
#[rstest]
#[case::a_flock_of_another_organization(true)]
#[case::their_own_flock(false)]
fn an_image_stays_inside_its_organization(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] in_organization: bool,
) {
  let owner = &team.owner;
  let [porch, garden] = two_flocks(team);
  let outside = if in_organization {
    team.new_org_of_the_owner().new_flock("Shed lights")
  } else {
    owner.new_flock("Shed lights")
  };
  let pigeon = new_pigeon_for(owner, &outside, "Shed light", Some(BOARD));
  let config = json!({ "brightness": 40 });
  owner.configure(&pigeon, &config).expect_status(200);
  let image = Image::new();
  let row = owner.uploaded(&porch, &image);

  assert_eq!(row_of(&owner.catalog(&outside), &image), None);
  assert_eq!(assign(owner, &pigeon, &image).status, 400);
  assert_eq!(release(owner, &outside, &row, true).status, 404);
  assert_eq!(bind(owner, &outside, &row, &pigeon).status, 404);
  assert_eq!(owner.delete_image(&outside, &row).status, 404);

  assert_eq!(pigeon.target(), config);
  assert_eq!(row_of(&owner.catalog(&porch), &image), Some(row.clone()));
  let shared = release(owner, &garden, &row, true);
  assert_eq!(shared.status, 200, "through a flock of the organization");
  assert_eq!(shared.json()["released"], true);
  // The owner's own account has room for ten, and the whole run shares it.
  let gone = owner.send("DELETE", &pigeon.route(""), None);
  gone.expect_status(200);
}

#[rstest]
fn an_image_deleted_here_is_still_served_to_another_organization(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let here = team.new_flock("Porch lights");
  let there = team.new_org_of_the_owner().new_flock("Garden lights");
  let pigeon = new_pigeon_for(owner, &there, "Garden light", Some(BOARD));
  let image = Image::new();
  let ours = owner.uploaded(&here, &image);
  let theirs = owner.uploaded(&there, &image);
  assign(owner, &pigeon, &image).expect_status(200);

  let deleted = owner.delete_image(&here, &ours);

  assert_eq!(deleted.status, 200);
  assert_eq!(row_of(&owner.catalog(&here), &image), None);
  assert_eq!(row_of(&owner.catalog(&there), &image), Some(theirs));
  assert_downloads(&pigeon, &image);
}

fn two_flocks(team: &Team) -> [String; 2] {
  ["Porch lights", "Garden lights"].map(|name| team.new_flock(name))
}

fn delete_flock(owner: &Customer, flock: &str) -> u16 {
  owner
    .send("DELETE", &format!("/flocks/{flock}"), None)
    .status
}

/// A refusal names one of these pigeons or flocks, each given by its name and its id. The document
/// does not say which of the two it names them by.
#[track_caller]
fn assert_names(refusal: &str, any_of: &[(&str, &str)]) {
  let named = |(name, id): &(&str, &str)| refusal.contains(name) || refusal.contains(id);
  assert!(any_of.iter().any(named), "it names none of them: {refusal}");
}
