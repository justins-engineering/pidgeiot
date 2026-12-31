//! What a flock's config with firmware in it answers, what it is refused for, and what it leaves
//! behind on pigeons the image was not built for. What such a pigeon gets instead is in
//! `flock_firmware_skip.rs`.

use rstest::rstest;
use serde_json::json;
use support::firmware::{BOARD, id_of, new_pigeon_for};
use support::flock_firmware::{
  OTHER_BOARD, assert_skipped, move_to, tag, takes, target_version, uploaded_on,
};
use support::flocks::{Team, shared_team, stored_flock};
use support::org_firmware::{assert_downloads, row_of, uploaded_for};
use support::pigeons::Kept;
use support::{Image, Timed, db, timed};

/// The board is checked when the image changes, and this image does not.
#[rstest]
fn a_device_keeps_the_flocks_image_after_its_board_tag_is_changed(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &flock, "Porch light", Some(BOARD));
  let image = Image::new();
  owner.uploaded(&flock, &image);
  let config = json!({ "firmware": image.target("1.0.0"), "brightness": 40 });
  owner.configure_flock(&flock, 0, &config);
  takes(owner, &pigeon, 1);
  tag(owner, &pigeon, OTHER_BOARD).expect_status(200);
  let config = json!({ "firmware": image.target("1.0.0"), "brightness": 80 });

  owner.configure_flock(&flock, 1, &config);
  takes(owner, &pigeon, 2);

  assert_eq!(pigeon.target(), config);
  assert_downloads(&pigeon, &image);
  assert_eq!(owner.shadow_of(&pigeon).get("flock_apply_error"), None);
}

#[rstest]
#[case::no_firmware(&[Some(OTHER_BOARD)], false, None)]
#[case::every_pigeon_fits(&[Some(BOARD), Some(BOARD)], true, Some(0))]
#[case::one_of_three_does_not(&[Some(BOARD), Some(OTHER_BOARD), Some(BOARD)], true, Some(1))]
#[case::none_of_two_fits(&[Some(OTHER_BOARD), None], true, Some(2))]
#[case::an_empty_flock(&[], true, Some(0))]
fn the_flock_write_counts_the_pigeons_on_another_board(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] boards: &[Option<&str>],
  #[case] with_firmware: bool,
  #[case] on_another_board: Option<i64>,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  for board in boards {
    new_pigeon_for(owner, &flock, "Porch light", *board);
  }
  let mut config = json!({ "brightness": 40 });
  if with_firmware {
    let image = Image::new();
    owner.uploaded(&flock, &image);
    config["firmware"] = image.target("1.0.0");
  }

  let answer = owner.configure_flock(&flock, 0, &config);

  let on_another_board = on_another_board.map(|count| json!(count));
  assert_eq!(answer.get("other_board"), on_another_board.as_ref());
  assert_eq!(answer["queued"], boards.len());
}

/// The count is of the board tags, whatever image a pigeon has.
#[rstest]
fn the_flock_write_counts_a_pigeon_that_has_the_image_and_was_tagged_with_another_board(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &flock, "Porch light", Some(BOARD));
  let image = Image::new();
  owner.uploaded(&flock, &image);
  let config = json!({ "firmware": image.target("1.0.0") });
  owner.configure_flock(&flock, 0, &config);
  takes(owner, &pigeon, 1);
  tag(owner, &pigeon, OTHER_BOARD).expect_status(200);

  let answer = owner.configure_flock(&flock, 1, &config);

  assert_eq!(answer["other_board"], 1);
  assert_eq!(answer["queued"], 1);
}

#[rstest]
fn the_flock_write_counts_a_pigeon_with_its_own_image_for_another_board(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &flock, "Garden light", Some(OTHER_BOARD));
  let own = Image::new();
  uploaded_on(owner, &flock, &own, OTHER_BOARD);
  let own = json!({ "firmware": own.target("1.0.0") });
  owner.configure(&pigeon, &own).expect_status(200);
  let image = Image::new();
  owner.uploaded(&flock, &image);

  let answer = owner.configure_flock(&flock, 0, &json!({ "firmware": image.target("1.0.0") }));

  assert_eq!(answer["other_board"], 1);
  assert_eq!(answer["queued"], 1);
}

/// Why a flock may not name an image.
#[derive(Clone, Copy)]
enum Unfit {
  NotInTheCatalog,
  AnotherOrganizations,
  BoundToOnePigeon,
  WithoutABoard,
}

/// The pigeons would show a refused write that was sent on all the same: as a second new version,
/// or as the wrong config.
#[rstest]
#[case::not_in_the_catalog(Unfit::NotInTheCatalog, 400)]
#[case::another_organizations(Unfit::AnotherOrganizations, 400)]
#[case::bound_to_one_pigeon(Unfit::BoundToOnePigeon, 409)]
#[case::without_a_board(Unfit::WithoutABoard, 400)]
fn a_flock_does_not_name_an_image_it_may_not(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] unfit: Unfit,
  #[case] status: u16,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let pigeons =
    [BOARD, OTHER_BOARD].map(|board| new_pigeon_for(owner, &flock, "Porch light", Some(board)));
  let image = Image::new();
  match unfit {
    Unfit::NotInTheCatalog => {}
    Unfit::AnotherOrganizations => {
      let stranger = &team.stranger;
      let theirs = stranger.new_flock("Garden lights");
      let moved = stranger.transfer(&theirs, &team.strangers_org);
      moved.expect_status(200);
      stranger.uploaded(&theirs, &image);
    }
    Unfit::BoundToOnePigeon => {
      uploaded_for(owner, &flock, &image, &pigeons[0]);
    }
    // Every route asks for a board, but an image from before they did has none.
    Unfit::WithoutABoard => {
      let row = owner.uploaded(&flock, &image);
      let changed = db().execute(
        "UPDATE flock_firmware SET board = NULL WHERE id = $1::text::uuid",
        &[&id_of(&row)],
      );
      assert_eq!(changed.expect("the board is taken off"), 1);
    }
  }
  owner.configure_flock(&flock, 0, &json!({ "brightness": 40 }));
  for pigeon in &pigeons {
    takes(owner, pigeon, 1);
  }
  let stored = stored_flock(&flock);
  let kept = pigeons.each_ref().map(|pigeon| Kept::of(owner, pigeon));
  let versions = pigeons.each_ref().map(target_version);

  let config = json!({ "firmware": image.target("1.0.0"), "brightness": 99 });
  let body = json!({ "target_config": config, "config_version": 1 });
  let reply = owner.put_flock_config(&flock, &body);

  assert_eq!(reply.status, status);
  assert!(!reply.text.is_empty(), "the refusal says why");
  assert_eq!(stored_flock(&flock), stored);
  for (pigeon, before) in pigeons.iter().zip(&kept) {
    assert_eq!(before.changed(&Kept::of(owner, pigeon)), None);
  }
  owner.configure_flock(&flock, 1, &json!({ "brightness": 60 }));
  for (pigeon, before) in pigeons.iter().zip(versions) {
    takes(owner, pigeon, 2);
    assert_eq!(pigeon.target(), json!({ "brightness": 60 }));
    assert_eq!(target_version(pigeon), before + 1);
  }
}

#[rstest]
#[case::no_firmware(false)]
#[case::moves_away(true)]
fn the_skip_notice_goes_when_the_flock_names_no_firmware_or_the_pigeon_moves_away(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] moves_away: bool,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &flock, "Garden light", Some(OTHER_BOARD));
  let image = Image::new();
  owner.uploaded(&flock, &image);
  let config = json!({ "firmware": image.target("1.0.0"), "brightness": 40 });
  owner.configure_flock(&flock, 0, &config);
  takes(owner, &pigeon, 1);
  assert_skipped(owner, &pigeon, 1, &json!({ "brightness": 40 }));
  let plain = json!({ "brightness": 80 });

  if moves_away {
    let to = team.new_flock("Garden lights");
    owner.configure_flock(&to, 0, &plain);
    move_to(owner, &pigeon, &to).expect_status(200);
  } else {
    owner.configure_flock(&flock, 1, &plain);
    takes(owner, &pigeon, 2);
  }

  assert_eq!(owner.shadow_of(&pigeon).get("flock_apply_error"), None);
  assert_eq!(pigeon.target(), plain);
}

#[rstest]
fn a_resync_gives_a_skipping_pigeon_no_new_version(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &flock, "Garden light", Some(OTHER_BOARD));
  let image = Image::new();
  owner.uploaded(&flock, &image);
  let config = json!({ "firmware": image.target("1.0.0"), "brightness": 40 });
  owner.configure_flock(&flock, 0, &config);
  takes(owner, &pigeon, 1);
  assert_skipped(owner, &pigeon, 1, &json!({ "brightness": 40 }));
  let before = target_version(&pigeon);

  owner.configure_flock(&flock, 1, &config);
  takes(owner, &pigeon, 2);

  assert_eq!(target_version(&pigeon), before);
  assert_skipped(owner, &pigeon, 2, &json!({ "brightness": 40 }));
}

#[rstest]
fn a_flock_whose_image_nobody_takes_still_blocks_its_delete(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let pigeons =
    [Some(OTHER_BOARD), None].map(|board| new_pigeon_for(owner, &flock, "Garden light", board));
  let image = Image::new();
  let row = owner.uploaded(&flock, &image);
  let config = json!({ "firmware": image.target("1.0.0"), "brightness": 40 });
  owner.configure_flock(&flock, 0, &config);
  for pigeon in &pigeons {
    takes(owner, pigeon, 1);
    assert_skipped(owner, pigeon, 1, &json!({ "brightness": 40 }));
  }

  let reply = owner.delete_image(&flock, &row);

  assert_eq!(reply.status, 409);
  assert!(!reply.text.is_empty(), "the refusal says why");
  let kept = row_of(&owner.catalog(&flock), &image).expect("the image is still there");
  assert_eq!(id_of(&kept), id_of(&row));

  owner.configure_flock(&flock, 1, &json!({}));
  assert_eq!(owner.delete_image(&flock, &row).status, 200);
}

/// The document can be read two ways about the pigeon's own image, which it may keep or lose here,
/// so nothing in this test decides that.
#[rstest]
fn a_pigeon_told_to_adopt_firmware_for_another_board_is_not_given_it(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &flock, "Garden light", Some(OTHER_BOARD));
  let own = Image::new();
  uploaded_on(owner, &flock, &own, OTHER_BOARD);
  let own = json!({ "firmware": own.target("1.0.0") });
  owner.configure(&pigeon, &own).expect_status(200);
  let image = Image::new();
  owner.uploaded(&flock, &image);
  let adopt = json!({
    "target_config": { "firmware": image.target("1.0.0"), "brightness": 40 },
    "adopt": ["firmware"],
    "config_version": 0,
  });

  let reply = owner.put_flock_config(&flock, &adopt);

  assert_eq!(reply.status, 200);
  takes(owner, &pigeon, 1);
  let target = pigeon.target();
  assert_eq!(target["brightness"], 40);
  assert_ne!(target["firmware"]["sha256"], image.sha256.as_str());
  let (_, bytes) = pigeon.download();
  assert!(bytes != image.bytes, "the device got the other board's");
}
