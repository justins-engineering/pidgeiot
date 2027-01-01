//! A pigeon with firmware of its own, or with none by its own wish, in a flock whose firmware is
//! for another board.

use rstest::rstest;
use serde_json::{Value, json};
use support::firmware::{BOARD, new_pigeon_for};
use support::flock_firmware::{OTHER_BOARD, tag, takes, uploaded_on};
use support::flocks::{Team, shared_team};
use support::org_firmware::assert_downloads;
use support::{Image, Timed, timed};

#[rstest]
#[case::after_its_own_image(false)]
#[case::after_opting_out(true)]
fn a_pigeon_tagged_with_another_board_is_not_given_the_flocks_old_image(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] opted_out: bool,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &flock, "Porch light", Some(BOARD));
  let image = Image::new();
  owner.uploaded(&flock, &image);
  let config = json!({ "firmware": image.target("1.0.0"), "brightness": 40 });
  owner.configure_flock(&flock, 0, &config);
  takes(owner, &pigeon, 1);
  assert_downloads(&pigeon, &image);
  let own = Image::new();
  owner.uploaded(&flock, &own);
  let own = if opted_out {
    Value::Null
  } else {
    own.target("1.0.0")
  };
  let own = json!({ "firmware": own });
  owner.configure(&pigeon, &own).expect_status(200);
  tag(owner, &pigeon, OTHER_BOARD).expect_status(200);

  owner.configure(&pigeon, &json!({})).expect_status(200);

  assert_eq!(pigeon.target().get("firmware"), None);
  assert_eq!(pigeon.download().0, 404);
}

#[rstest]
#[case::its_own_image(false)]
#[case::opted_out(true)]
fn a_pigeon_with_its_own_image_says_that_it_skipped_its_flocks(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] opted_out: bool,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &flock, "Garden light", Some(OTHER_BOARD));
  let own = Image::new();
  uploaded_on(owner, &flock, &own, OTHER_BOARD);
  let own = if opted_out {
    Value::Null
  } else {
    own.target("1.0.0")
  };
  let own = json!({ "firmware": own });
  owner.configure(&pigeon, &own).expect_status(200);
  let image = Image::new();
  owner.uploaded(&flock, &image);
  let config = json!({ "firmware": image.target("1.0.0"), "brightness": 40 });

  owner.configure_flock(&flock, 0, &config);
  takes(owner, &pigeon, 1);

  let shadow = owner.shadow_of(&pigeon);
  let told = shadow["flock_apply_error"].as_str().unwrap_or_default();
  assert!(!told.is_empty(), "the owner is not told");
}
