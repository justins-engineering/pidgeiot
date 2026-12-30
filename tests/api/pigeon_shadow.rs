//! A pigeon's shadow as the dashboard reads and writes it, `GET` and `PUT
//! /pigeons/:pigeon_id/shadow`.
//!
//! How it merges with the flock's config is in `flock_config_layers.rs`, what the device reads in
//! `device_shadow_answers.rs`.

use rstest::rstest;
use serde_json::json;
use support::db::stored_shadow;
use support::flocks::{Team, inside, shared_team};
use support::pigeons::Kept;
use support::timing::now;
use support::{Timed, timed};

#[rstest]
fn a_write_answers_the_shadow_that_is_then_read(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));
  let own = json!({ "stop": "Elm Street", "hours": [18, 19], "colour": null, "ünï": { "a": 1.5 } });
  let before = now();

  let reply = team.owner.configure(&pigeon, &own);

  let answer = reply.expect_status(200).json();
  assert_eq!(answer["target_version"], 1);
  assert_eq!(answer["current_version"], 0);
  assert_eq!(answer["current_config"], "{}");
  assert_eq!(inside(&answer["pigeon_config"]), own);
  let effective = json!({ "stop": "Elm Street", "hours": [18, 19], "ünï": { "a": 1.5 } });
  assert_eq!(inside(&answer["target_config"]), effective);
  let updated = answer["updated_at"].as_i64();
  let updated = updated.expect("the time is a whole number");
  assert!((before..=now()).contains(&updated), "updated at {updated}");
  assert_eq!(answer.get("flock_apply_error"), None);
  assert_eq!(team.owner.shadow_of(&pigeon), answer);
  let stored = stored_shadow(&pigeon.id);
  assert_eq!(stored["target_config"], effective);
  assert_eq!(stored["target_version"], 1);
}

/// It replaces the pigeon's own part whole, and only a changed result is a new version.
#[rstest]
fn a_write_replaces_the_one_before(#[from(timed)] _timed: Timed, #[from(shared_team)] team: &Team) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));
  let steps = [
    (json!({ "brightness": 40, "stop": "Elm Street" }), 1),
    (json!({ "stop": "Oak Street" }), 2),
    (json!({ "stop": "Oak Street", "brightness": null }), 2),
    (json!({}), 3),
    (json!({ "brightness": null }), 3),
  ];

  for (own, version) in steps {
    let answer = team.owner.configure(&pigeon, &own).expect_status(200);
    let answer = answer.json();
    assert_eq!(inside(&answer["pigeon_config"]), own);
    assert_eq!(answer["target_version"], version, "after {own}");
  }
  assert_eq!(pigeon.target(), json!({}));
}

/// `firmware_repush` is only a counter, so advancing it is a new version with the rest unchanged. A
/// pigeon without an image may opt out of its flock's.
#[rstest]
fn a_counter_makes_a_new_version_and_an_opt_out_none(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));
  let steps = [
    (json!({ "stop": "Elm Street", "firmware_repush": 1 }), 1),
    (json!({ "stop": "Elm Street", "firmware_repush": 2 }), 2),
    (
      json!({ "stop": "Elm Street", "firmware_repush": 2, "firmware": null }),
      2,
    ),
  ];

  for (own, version) in steps {
    let reply = team.owner.configure(&pigeon, &own);
    assert_eq!(reply.expect_status(200).json()["target_version"], version);
  }
  assert_eq!(
    pigeon.target(),
    json!({ "stop": "Elm Street", "firmware_repush": 2 })
  );
}

/// The flock's counter means nothing below the top level.
#[rstest]
fn a_reserved_word_inside_a_value_is_taken(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));
  let config = json!({ "menu": { "flock_firmware_repush": 1 } });

  assert_eq!(team.owner.configure(&pigeon, &config).status, 200);

  assert_eq!(pigeon.target(), config);
}

#[rstest]
#[case::a_list(r#"{"target_config":["brightness"]}"#)]
#[case::text(r#"{"target_config":"{\"brightness\":80}"}"#)]
#[case::a_number(r#"{"target_config":80}"#)]
#[case::null(r#"{"target_config":null}"#)]
#[case::no_config("{}")]
#[case::the_config_alone(r#"{"brightness":80}"#)]
#[case::the_flocks_counter(r#"{"target_config":{"brightness":80,"flock_firmware_repush":1}}"#)]
#[case::the_flocks_counter_as_null(
  r#"{"target_config":{"brightness":80,"flock_firmware_repush":null}}"#
)]
#[case::cut_off(r#"{"target_config":{"brightness":80}"#)]
#[case::nothing("")]
fn a_config_no_pigeon_may_have_is_refused(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] body: &str,
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));
  let config = json!({ "brightness": 40 });
  team.owner.configure(&pigeon, &config).expect_status(200);
  let before = Kept::of(&team.owner, &pigeon);

  let route = pigeon.route("/shadow");
  let reply = team.owner.send_text("PUT", &route, Some(body));

  assert_eq!(reply.status, 400);
  assert_eq!(before.changed(&Kept::of(&team.owner, &pigeon)), None);
  assert_eq!(stored_shadow(&pigeon.id)["target_config"], config);
}
