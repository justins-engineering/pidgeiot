//! A flock's firmware image and a pigeon tagged for another board: it never gets the image, and
//! its shadow says why.

use rstest::rstest;
use serde_json::{Value, json};
use support::firmware::{BOARD, new_pigeon_for};
use support::flocks::{Team, inside, shared_team};
use support::timing::wait_until;
use support::{Image, Pigeon, Timed, timed};

const OTHER_BOARD: &str = "garden_light/nrf9151/ns";

/// The pigeon took the image for its first board. What it sets in place of the image is all that
/// keeps it away once the pigeon has another board.
#[rstest]
#[case::an_opt_out(false)]
#[case::its_own_image(true)]
fn a_retagged_pigeon_does_not_get_its_flocks_old_image_back(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] has_its_own: bool,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(&team.owner, &flock, "Porch light", Some(BOARD));
  let image = image_for(team, &flock, BOARD);
  let config = json!({ "firmware": image.target("1.0.0"), "interval": 60 });
  configure_flock(team, &flock, &pigeon, &config);
  assert_eq!(pigeon.target(), config);

  retag(team, &pigeon, OTHER_BOARD);
  let own = if has_its_own {
    image_for(team, &flock, OTHER_BOARD).target("2.0.0")
  } else {
    Value::Null
  };
  let own = json!({ "firmware": own });
  team.owner.configure(&pigeon, &own).expect_status(200);
  let reply = team.owner.configure(&pigeon, &json!({}));

  assert_eq!(reply.status, 200);
  assert_eq!(pigeon.target(), json!({ "interval": 60 }));
  assert!(pigeon.download().1 != image.bytes, "it downloads the image");
  let shadow = team.owner.shadow_of(&pigeon);
  assert_eq!(inside(&shadow["flock_config"]), json!({ "interval": 60 }));
  assert!(shadow["flock_apply_error"].is_string(), "{shadow}");
}

#[rstest]
fn a_pigeon_with_the_images_board_gets_it_back(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(&team.owner, &flock, "Porch light", Some(BOARD));
  let config = json!({ "firmware": image_for(team, &flock, BOARD).target("1.0.0") });
  configure_flock(team, &flock, &pigeon, &config);
  let out = json!({ "firmware": null });
  team.owner.configure(&pigeon, &out).expect_status(200);
  assert_eq!(pigeon.target(), json!({}));

  let reply = team.owner.configure(&pigeon, &json!({}));

  assert_eq!(reply.status, 200);
  assert_eq!(pigeon.target(), config);
  assert_eq!(
    team.owner.shadow_of(&pigeon)["flock_apply_error"],
    Value::Null
  );
}

#[rstest]
fn a_pigeon_with_its_own_image_says_that_it_skips_its_flocks(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(&team.owner, &flock, "Porch light", Some(OTHER_BOARD));
  let own = json!({ "firmware": image_for(team, &flock, OTHER_BOARD).target("2.0.0") });
  team.owner.configure(&pigeon, &own).expect_status(200);

  let config = json!({ "firmware": image_for(team, &flock, BOARD).target("1.0.0") });
  configure_flock(team, &flock, &pigeon, &config);

  let shadow = team.owner.shadow_of(&pigeon);
  assert_eq!(pigeon.target(), own);
  assert_eq!(inside(&shadow["flock_config"]), json!({}));
  assert!(shadow["flock_apply_error"].is_string(), "{shadow}");
}

/// A new image in the flock's catalog, built for this board.
fn image_for(team: &Team, flock: &str, board: &str) -> Image {
  let image = Image::new();
  let query = [("version", "1.0.0"), ("board", board)];
  let reply = team.owner.upload(flock, &query, &image.bytes);
  reply.expect_status(200);
  image
}

/// Gives the flock its first config and waits until the pigeon has it.
fn configure_flock(team: &Team, flock: &str, pigeon: &Pigeon, config: &Value) {
  team.owner.configure_flock(flock, 0, config);
  wait_until("the pigeon took its flock's config", || {
    team.owner.shadow_of(pigeon)["flock_version"] == 1
  });
}

fn retag(team: &Team, pigeon: &Pigeon, board: &str) {
  let body = json!({ "board": board });
  let reply = team.owner.send("PUT", &pigeon.route(""), Some(&body));
  reply.expect_status(200);
}
