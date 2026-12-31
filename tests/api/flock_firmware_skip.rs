//! A flock's firmware on a pigeon it was not built for: the pigeon goes without the image, which
//! could stop its device, and takes the flock's other settings.
//!
//! Every flock here sets a brightness beside the image, so that the other settings can be seen to
//! arrive.

use rstest::rstest;
use serde_json::{Value, json};
use support::firmware::{BOARD, new_pigeon_for};
use support::flock_firmware::{
  OTHER_BOARD, assert_skipped, move_to, tag, takes, target_version, uploaded_on,
};
use support::flocks::{Team, shared_team};
use support::org_firmware::assert_downloads;
use support::{Image, Timed, timed};

#[rstest]
#[case::another_board(Some(OTHER_BOARD))]
#[case::no_board(None)]
fn a_device_on_another_board_gets_its_flocks_settings_without_the_firmware(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] board: Option<&str>,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let fits = new_pigeon_for(owner, &flock, "Porch light", Some(BOARD));
  let skips = new_pigeon_for(owner, &flock, "Garden light", board);
  let image = Image::new();
  owner.uploaded(&flock, &image);
  let config = json!({ "firmware": image.target("1.0.0"), "brightness": 40 });

  let answer = owner.configure_flock(&flock, 0, &config);

  assert_eq!(answer["queued"], 2);
  assert_eq!(answer["other_board"], 1);
  takes(owner, &fits, 1);
  takes(owner, &skips, 1);
  assert_eq!(fits.target(), config);
  assert_downloads(&fits, &image);
  assert_skipped(owner, &skips, 1, &json!({ "brightness": 40 }));
  let read = skips.shadow();
  assert_eq!(read.get("flock_apply_error"), None);
  assert_eq!(read.get("flock_config"), None);
}

/// The move brings the new flock's config itself, so nothing here waits for it.
#[rstest]
#[case::another_board(Some(OTHER_BOARD))]
#[case::no_board(None)]
fn a_pigeon_moves_into_a_flock_whose_firmware_is_for_another_board(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] board: Option<&str>,
) {
  let owner = &team.owner;
  let from = team.new_flock("Porch lights");
  let to = team.new_flock("Garden lights");
  let image = Image::new();
  owner.uploaded(&to, &image);
  let config = json!({ "firmware": image.target("1.0.0"), "brightness": 40 });
  owner.configure_flock(&to, 0, &config);
  let pigeon = new_pigeon_for(owner, &from, "Porch light", board);
  let before = target_version(&pigeon);

  let reply = move_to(owner, &pigeon, &to);

  assert_eq!(reply.status, 200);
  assert_eq!(reply.json()["id"], pigeon.id.as_str());
  assert_skipped(owner, &pigeon, 1, &json!({ "brightness": 40 }));
  let new_versions = target_version(&pigeon) - before;
  assert!(new_versions <= 1, "{new_versions} new versions");
  let pigeons =
    |flock: &str| owner.listed(flock).expect("the flock is listed")["pigeon_ids"].clone();
  assert_eq!(pigeons(&to), json!([pigeon.id]));
  assert_eq!(pigeons(&from), json!([]));
}

#[rstest]
#[case::another_board(Some(OTHER_BOARD))]
#[case::no_board(None)]
fn a_pigeon_registered_into_a_flock_with_firmware_for_another_board_takes_its_settings(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] board: Option<&str>,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let image = Image::new();
  owner.uploaded(&flock, &image);
  let config = json!({ "firmware": image.target("1.0.0"), "brightness": 40 });
  owner.configure_flock(&flock, 0, &config);

  let pigeon = new_pigeon_for(owner, &flock, "Garden light", board);

  takes(owner, &pigeon, 1);
  assert_skipped(owner, &pigeon, 1, &json!({ "brightness": 40 }));
}

#[rstest]
#[case::its_own_image(false)]
#[case::opted_out(true)]
fn a_pigeon_that_drops_its_own_image_is_not_given_one_for_another_board(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] opted_out: bool,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &flock, "Garden light", Some(OTHER_BOARD));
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
  owner.configure_flock(&flock, 0, &config);
  takes(owner, &pigeon, 1);

  let reply = owner.configure(&pigeon, &json!({}));

  assert_eq!(reply.status, 200);
  assert_eq!(pigeon.target(), json!({ "brightness": 40 }));
  assert_eq!(pigeon.download().0, 404);
}

#[rstest]
fn a_pigeon_given_the_right_board_gets_the_flocks_firmware_with_the_next_resync(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &flock, "Porch light", None);
  let image = Image::new();
  owner.uploaded(&flock, &image);
  let config = json!({ "firmware": image.target("1.0.0"), "brightness": 40 });
  owner.configure_flock(&flock, 0, &config);
  takes(owner, &pigeon, 1);
  assert_skipped(owner, &pigeon, 1, &json!({ "brightness": 40 }));
  let before = target_version(&pigeon);

  tag(owner, &pigeon, BOARD).expect_status(200);

  assert_eq!(pigeon.target(), json!({ "brightness": 40 }));
  assert_eq!(target_version(&pigeon), before);
  assert_eq!(pigeon.download().0, 404);

  let answer = owner.configure_flock(&flock, 1, &config);

  assert_eq!(answer["config_version"], 2);
  takes(owner, &pigeon, 2);
  assert_eq!(pigeon.target(), config);
  assert_downloads(&pigeon, &image);
  assert_eq!(owner.shadow_of(&pigeon).get("flock_apply_error"), None);
}

#[rstest]
fn a_pigeon_with_its_own_image_keeps_it_when_its_flock_gets_one_for_another_board(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &flock, "Garden light", Some(OTHER_BOARD));
  let own = Image::new();
  uploaded_on(owner, &flock, &own, OTHER_BOARD);
  let own_config = json!({ "firmware": own.target("1.0.0") });
  owner.configure(&pigeon, &own_config).expect_status(200);
  let image = Image::new();
  owner.uploaded(&flock, &image);
  let config = json!({ "firmware": image.target("1.0.0"), "brightness": 40 });

  owner.configure_flock(&flock, 0, &config);
  takes(owner, &pigeon, 1);

  assert_eq!(
    pigeon.target(),
    json!({ "firmware": own.target("1.0.0"), "brightness": 40 })
  );
  assert_downloads(&pigeon, &own);
}

/// The document does not say whether the first image stays in the pigeon's config, so nothing here
/// decides it.
#[rstest]
fn a_flock_that_changes_to_an_image_for_another_board_never_gives_it_to_its_old_pigeons(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &flock, "Porch light", Some(BOARD));
  let first = Image::new();
  owner.uploaded(&flock, &first);
  let config = json!({ "firmware": first.target("1.0.0"), "brightness": 40 });
  owner.configure_flock(&flock, 0, &config);
  takes(owner, &pigeon, 1);
  assert_downloads(&pigeon, &first);
  let second = Image::new();
  uploaded_on(owner, &flock, &second, OTHER_BOARD);
  let config = json!({ "firmware": second.target("1.0.0"), "brightness": 80 });

  owner.configure_flock(&flock, 1, &config);
  takes(owner, &pigeon, 2);

  let target = pigeon.target();
  assert_eq!(target["brightness"], 80);
  assert_ne!(target["firmware"]["sha256"], second.sha256.as_str());
  let (_, bytes) = pigeon.download();
  assert!(bytes != second.bytes, "the device got the other board's");
}
