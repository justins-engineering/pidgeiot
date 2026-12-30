//! How a flock's config reaches its pigeons: laid under each pigeon's own, one top-level key at a
//! time, as the dashboard and the device then read it.
//!
//! The pigeons are the organization's, whose plan has room for them.

use rstest::rstest;
use serde_json::{Value, json};
use support::flocks::{Team, inside, shared_team};
use support::timing::wait_until;
use support::{Pigeon, Timed, timed};

#[rstest]
#[case::different_keys(
  json!({ "interval": 60 }),
  json!({ "stop": "Elm Street" }),
  json!({ "interval": 60, "stop": "Elm Street" })
)]
#[case::the_pigeons_value_wins(
  json!({ "interval": 60, "brightness": 80 }),
  json!({ "brightness": 40 }),
  json!({ "interval": 60, "brightness": 40 })
)]
#[case::an_object_is_replaced_whole(
  json!({ "lamp": { "watts": 5, "colour": "warm" }, "interval": 60 }),
  json!({ "lamp": { "watts": 9 } }),
  json!({ "lamp": { "watts": 9 }, "interval": 60 })
)]
#[case::a_list_is_replaced_whole(
  json!({ "hours": [18, 19, 20] }),
  json!({ "hours": [7] }),
  json!({ "hours": [7] })
)]
#[case::null_takes_the_flocks_key_away(
  json!({ "interval": 60, "brightness": 80 }),
  json!({ "brightness": null, "stop": "Elm Street" }),
  json!({ "interval": 60, "stop": "Elm Street" })
)]
#[case::null_for_a_key_nobody_has(
  json!({ "interval": 60 }),
  json!({ "stop": null }),
  json!({ "interval": 60 })
)]
fn a_pigeons_own_config_lies_over_its_flocks(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[values(true, false)] flock_first: bool,
  #[case] flocks: Value,
  #[case] pigeons: Value,
  #[case] both: Value,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = team.new_pigeon(&flock);
  let set_flocks = || {
    team.owner.configure_flock(&flock, 0, &flocks);
    wait_until("the pigeon took its flock's config", || {
      team.owner.shadow_of(&pigeon)["flock_version"] == 1
    });
  };
  let set_pigeons = || {
    let reply = team.owner.configure(&pigeon, &pigeons);
    reply.expect_status(200);
  };

  if flock_first {
    set_flocks();
    set_pigeons();
  } else {
    set_pigeons();
    set_flocks();
  }

  assert_eq!(pigeon.target(), both, "what the device reads");
  let shadow = team.owner.shadow_of(&pigeon);
  assert_eq!(inside(&shadow["target_config"]), both);
  assert_eq!(inside(&shadow["flock_config"]), flocks);
  assert_eq!(inside(&shadow["pigeon_config"]), pigeons);
}

/// Its receive buffer has room for one copy of the config.
#[rstest]
fn a_device_never_reads_the_two_layers(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = team.new_pigeon(&flock);
  reaches(team, &flock, 0, json!({ "interval": 60 }), &pigeon);

  let shadow = pigeon.shadow();

  for layer in [
    "flock_config",
    "pigeon_config",
    "flock_version",
    "flock_apply_error",
  ] {
    assert_eq!(shadow.get(layer), None, "{layer}");
  }
}

#[rstest]
fn a_pigeon_sees_a_new_version_only_when_its_own_config_changes(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let follows = team.new_pigeon(&flock);
  let overrides = team.new_pigeon(&flock);
  let own = json!({ "brightness": 10 });
  team.owner.configure(&overrides, &own).expect_status(200);
  let config = json!({ "brightness": 40, "interval": 60 });
  reaches(team, &flock, 0, config, &follows);
  takes(team, &overrides, 1);
  let versions = || [&follows, &overrides].map(target_version);
  let [followed, overridden] = versions();

  team
    .owner
    .configure_flock(&flock, 1, &json!({ "brightness": 50, "interval": 60 }));
  takes(team, &follows, 2);
  takes(team, &overrides, 2);

  assert_eq!(versions(), [followed + 1, overridden]);
  assert_eq!(
    overrides.target(),
    json!({ "brightness": 10, "interval": 60 })
  );

  team
    .owner
    .configure_flock(&flock, 2, &json!({ "brightness": 50, "interval": 30 }));
  takes(team, &follows, 3);
  takes(team, &overrides, 3);

  assert_eq!(versions(), [followed + 2, overridden + 1]);
}

/// Writing the same config again sends it again, and a pigeon that has it notices nothing.
#[rstest]
fn a_resync_gives_no_pigeon_a_new_version(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = team.new_pigeon(&flock);
  let config = json!({ "brightness": 40, "hours": [18, 19] });
  reaches(team, &flock, 0, config.clone(), &pigeon);
  let before = target_version(&pigeon);

  let answer = team.owner.configure_flock(&flock, 1, &config);

  assert_eq!(answer["config_version"], 2);
  assert_eq!(answer["queued"], 1);
  takes(team, &pigeon, 2);
  assert_eq!(target_version(&pigeon), before);
  assert_eq!(pigeon.target(), config);
}

/// Without `adopt` a pigeon that already names a key keeps its value, and with it the flock's value
/// takes over for that key alone, in every pigeon.
#[rstest]
fn a_pigeon_keeps_its_own_value_until_the_flock_makes_it_adopt(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = team.new_pigeon(&flock);
  let own = json!({ "brightness": 10, "colour": "cold", "stop": "Elm Street" });
  team.owner.configure(&pigeon, &own).expect_status(200);
  let other = team.new_pigeon(&flock);
  let others = json!({ "brightness": 20 });
  team.owner.configure(&other, &others).expect_status(200);
  let before = target_version(&pigeon);
  let flocks = json!({ "brightness": 40, "colour": "warm" });

  team.owner.configure_flock(&flock, 0, &flocks);
  takes(team, &pigeon, 1);
  takes(team, &other, 1);
  assert_eq!(pigeon.target(), own);
  assert_eq!(target_version(&pigeon), before);
  assert_eq!(
    other.target(),
    json!({ "brightness": 20, "colour": "warm" })
  );

  let adopt = json!({
    "target_config": flocks, "adopt": ["brightness"], "config_version": 1
  });
  let reply = team.owner.put_flock_config(&flock, &adopt);
  reply.expect_status(200);
  takes(team, &pigeon, 2);
  takes(team, &other, 2);

  assert_eq!(
    pigeon.target(),
    json!({ "brightness": 40, "colour": "cold", "stop": "Elm Street" })
  );
  assert_eq!(other.target(), flocks);
  assert_eq!(target_version(&pigeon), before + 1);
  assert_eq!(
    inside(&team.owner.shadow_of(&pigeon)["pigeon_config"]),
    json!({ "colour": "cold", "stop": "Elm Street" })
  );

  // It follows the flock from then on.
  team
    .owner
    .configure_flock(&flock, 2, &json!({ "brightness": 70 }));
  takes(team, &pigeon, 3);
  assert_eq!(
    pigeon.target(),
    json!({ "brightness": 70, "colour": "cold", "stop": "Elm Street" })
  );
}

/// Adopting also ends a pigeon's `null`, which had taken the flock's key away.
#[rstest]
fn a_pigeon_that_had_removed_a_key_adopts_it(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = team.new_pigeon(&flock);
  let own = json!({ "brightness": null });
  team.owner.configure(&pigeon, &own).expect_status(200);
  team
    .owner
    .configure_flock(&flock, 0, &json!({ "brightness": 40 }));
  takes(team, &pigeon, 1);
  assert_eq!(pigeon.target(), json!({}));

  let adopt = json!({
    "target_config": { "brightness": 40 }, "adopt": ["brightness"], "config_version": 1
  });
  let reply = team.owner.put_flock_config(&flock, &adopt);
  reply.expect_status(200);
  takes(team, &pigeon, 2);

  assert_eq!(pigeon.target(), json!({ "brightness": 40 }));
}

#[rstest]
fn a_key_the_flock_drops_leaves_the_pigeons_config(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = team.new_pigeon(&flock);
  let own = json!({ "stop": "Elm Street" });
  team.owner.configure(&pigeon, &own).expect_status(200);
  team
    .owner
    .configure_flock(&flock, 0, &json!({ "brightness": 40, "interval": 60 }));
  takes(team, &pigeon, 1);
  assert_eq!(
    pigeon.target(),
    json!({ "brightness": 40, "interval": 60, "stop": "Elm Street" })
  );

  team
    .owner
    .configure_flock(&flock, 1, &json!({ "interval": 60 }));
  takes(team, &pigeon, 2);
  assert_eq!(
    pigeon.target(),
    json!({ "interval": 60, "stop": "Elm Street" })
  );

  team.owner.configure_flock(&flock, 2, &json!({}));
  takes(team, &pigeon, 3);
  assert_eq!(pigeon.target(), own);
}

#[rstest]
fn a_pigeon_made_in_a_configured_flock_takes_its_config(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let config = json!({ "brightness": 40, "hours": [18, 19] });
  team
    .owner
    .configure_flock(&flock, 0, &json!({ "old": true }));
  team.owner.configure_flock(&flock, 1, &config);

  let pigeon = team.new_pigeon(&flock);
  takes(team, &pigeon, 2);

  assert_eq!(pigeon.target(), config);
  let shadow = team.owner.shadow_of(&pigeon);
  assert_eq!(inside(&shadow["flock_config"]), config);
  assert_eq!(inside(&shadow["pigeon_config"]), json!({}));
}

#[rstest]
fn a_flocks_config_stays_out_of_other_flocks(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let other = team.new_flock("Garden lights");
  let pigeon = team.new_pigeon(&flock);
  let elsewhere = team.new_pigeon(&other);

  reaches(team, &other, 0, json!({ "brightness": 1 }), &elsewhere);
  reaches(team, &flock, 0, json!({ "brightness": 2 }), &pigeon);

  assert_eq!(elsewhere.target(), json!({ "brightness": 1 }));
  assert_eq!(team.owner.shadow_of(&elsewhere)["flock_version"], 1);
}

/// Sets the config of a flock at this version, and waits until a pigeon without one of its own
/// reads it.
#[track_caller]
fn reaches(team: &Team, flock: &str, version: i64, config: Value, pigeon: &Pigeon) {
  team.owner.configure_flock(flock, version, &config);
  takes(team, pigeon, version + 1);
  assert_eq!(pigeon.target(), config);
}

/// Waits until a pigeon has taken this version of its flock's config.
fn takes(team: &Team, pigeon: &Pigeon, version: i64) {
  wait_until("the pigeon took its flock's config", || {
    team.owner.shadow_of(pigeon)["flock_version"] == version
  });
}

fn target_version(pigeon: &Pigeon) -> i64 {
  let version = &pigeon.shadow()["target_version"];
  version.as_i64().expect("a version is a number")
}
