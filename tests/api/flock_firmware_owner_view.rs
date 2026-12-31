//! The config a pigeon is sent, as its owner reads it, when its flock's firmware is for another
//! board. What the device reads and downloads then is in `flock_firmware_skip.rs`.

use rstest::rstest;
use serde_json::json;
use support::firmware::{BOARD, new_pigeon_for};
use support::flock_firmware::{OTHER_BOARD, move_to, tag, takes, uploaded_on};
use support::flocks::{Team, inside, shared_team};
use support::{Image, Timed, timed};

#[rstest]
fn an_owner_reads_what_each_pigeon_of_a_flock_with_two_boards_is_sent(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let fits = new_pigeon_for(owner, &flock, "Porch light", Some(BOARD));
  let other_board = new_pigeon_for(owner, &flock, "Garden light", Some(OTHER_BOARD));
  let no_board = new_pigeon_for(owner, &flock, "Shed light", None);
  let image = Image::new();
  owner.uploaded(&flock, &image);
  let config = json!({ "firmware": image.target("1.0.0"), "brightness": 40 });

  let answer = owner.configure_flock(&flock, 0, &config);

  let version = answer["config_version"].as_i64().expect("a version");
  for pigeon in [&fits, &other_board, &no_board] {
    takes(owner, pigeon, version);
  }
  let shadow = owner.shadow_of(&fits);
  assert_eq!(inside(&shadow["target_config"]), config);
  assert_eq!(shadow.get("flock_apply_error"), None);
  for (pigeon, board) in [(&other_board, "another board"), (&no_board, "no board")] {
    let target = inside(&owner.shadow_of(pigeon)["target_config"]);
    assert_eq!(target, json!({ "brightness": 40 }), "with {board}");
  }
}

#[rstest]
fn an_owner_reads_a_pigeons_own_firmware_in_the_answer_and_none_once_it_is_dropped(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &flock, "Garden light", Some(OTHER_BOARD));
  let own = Image::new();
  uploaded_on(owner, &flock, &own, OTHER_BOARD);
  let own_config = json!({ "firmware": own.target("1.0.0") });

  let reply = owner.configure(&pigeon, &own_config);

  assert_eq!(reply.status, 200);
  assert_eq!(inside(&reply.json()["target_config"]), own_config);

  let image = Image::new();
  owner.uploaded(&flock, &image);
  let config = json!({ "firmware": image.target("1.0.0"), "brightness": 40 });
  let answer = owner.configure_flock(&flock, 0, &config);
  let version = answer["config_version"].as_i64().expect("a version");
  takes(owner, &pigeon, version);

  let reply = owner.configure(&pigeon, &json!({}));

  assert_eq!(reply.status, 200);
  let target = inside(&reply.json()["target_config"]);
  assert_eq!(target, json!({ "brightness": 40 }));
}

/// The board is checked when the image changes, and this image does not.
#[rstest]
fn an_owner_reads_the_flocks_firmware_on_a_pigeon_tagged_with_another_board_since(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &flock, "Porch light", Some(BOARD));
  let image = Image::new();
  owner.uploaded(&flock, &image);
  let config = json!({ "firmware": image.target("1.0.0"), "brightness": 40 });
  let answer = owner.configure_flock(&flock, 0, &config);
  let first = answer["config_version"].as_i64().expect("a version");
  takes(owner, &pigeon, first);
  tag(owner, &pigeon, OTHER_BOARD).expect_status(200);
  let config = json!({ "firmware": image.target("1.0.0"), "brightness": 80 });

  let answer = owner.configure_flock(&flock, first, &config);

  let second = answer["config_version"].as_i64().expect("a version");
  takes(owner, &pigeon, second);
  let target = inside(&owner.shadow_of(&pigeon)["target_config"]);
  assert_eq!(target, config);
}

/// The move brings the new flock's config itself, so nothing here waits for it.
#[rstest]
fn an_owner_reads_a_moved_pigeon_without_its_new_flocks_firmware(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let from = team.new_flock("Garden lights");
  let to = team.new_flock("Porch lights");
  let image = Image::new();
  owner.uploaded(&to, &image);
  let config = json!({ "firmware": image.target("1.0.0"), "brightness": 40 });
  owner.configure_flock(&to, 0, &config);
  let pigeon = new_pigeon_for(owner, &from, "Garden light", Some(OTHER_BOARD));

  let reply = move_to(owner, &pigeon, &to);

  assert_eq!(reply.status, 200);
  let target = inside(&owner.shadow_of(&pigeon)["target_config"]);
  assert_eq!(target, json!({ "brightness": 40 }));
}
