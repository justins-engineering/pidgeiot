//! A flock's config on its own: `GET` and `PUT /flocks/:flock_id/config`.
//!
//! What reaches the pigeons is in `flock_config_layers.rs`, and what is refused in
//! `flock_config_refusals.rs`.

use rstest::rstest;
use serde_json::{Value, json};
use support::flocks::{Team, inside, shared_team};
use support::timing::wait_until;
use support::{Customer, Timed, shared_customer, timed};

#[rstest]
fn a_new_flock_has_an_empty_config_at_version_0(
  #[from(timed)] _timed: Timed,
  #[from(shared_customer)] customer: &Customer,
) {
  let flock = customer.new_flock("Porch lights");

  let config = customer.flock_config(&flock);

  assert_eq!(config["flock_id"], flock);
  assert_eq!(inside(&config["target_config"]), json!({}));
  assert_eq!(config["config_version"], 0);
  assert_eq!(config["members"], 0);
  assert_eq!(config["members_on_version"], 0);
}

/// Each write replaces the whole config, and `{}` clears it.
#[rstest]
fn a_flocks_config_is_replaced_whole_and_counted(
  #[from(timed)] _timed: Timed,
  #[from(shared_customer)] customer: &Customer,
) {
  let flock = customer.new_flock("Porch lights");
  let writes = [
    json!({ "brightness": 40, "colour": "warm", "hours": [{ "on": 18.5, "off": 23 }] }),
    json!({ "brightness": 80 }),
    json!({}),
  ];

  for (version, config) in (0..).zip(&writes) {
    let answer = customer.configure_flock(&flock, version, config);
    let read = customer.flock_config(&flock);

    for seen in [&answer, &read] {
      assert_eq!(seen["flock_id"], flock);
      assert_eq!(&inside(&seen["target_config"]), config);
      assert_eq!(seen["config_version"], version + 1);
    }
  }
}

#[rstest]
fn a_write_is_queued_for_every_pigeon_and_counted_as_they_take_it(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let other = team.new_flock("Garden lights");
  for flock in [&flock, &flock, &flock, &other] {
    team.new_pigeon(flock);
  }

  let answer = team
    .owner
    .configure_flock(&flock, 0, &json!({ "brightness": 40 }));

  assert_eq!(answer["members"], 3);
  assert_eq!(answer["queued"], 3);
  assert_eq!(answer["members_on_version"], 0);
  wait_until("all three pigeons are on the version", || {
    let config = team.owner.flock_config(&flock);
    assert_eq!(config["members"], 3);
    config["members_on_version"] == 3
  });
  assert_eq!(
    team.owner.flock_config(&other)["config_version"],
    Value::from(0),
    "the other flock's version"
  );
}

/// The limit is 4096 bytes of JSON without spaces, however many characters those are.
#[rstest]
#[case::plain("a", 1)]
#[case::two_bytes_each("é", 2)]
#[case::escaped("\n", 2)]
fn a_config_of_4096_bytes_is_taken_and_one_byte_more_is_refused(
  #[from(timed)] _timed: Timed,
  #[from(shared_customer)] customer: &Customer,
  #[case] letter: &str,
  #[case] bytes: usize,
) {
  // {"notes":""} is 12 bytes.
  let fits = letter.repeat((4096 - 12) / bytes);
  let flock = customer.new_flock("Porch lights");

  let too_long = format!("{fits}x");
  let refused = customer.put_flock_config(
    &flock,
    &json!({ "target_config": { "notes": too_long }, "config_version": 0 }),
  );
  assert_eq!(refused.status, 413);
  let config = customer.flock_config(&flock);
  assert_eq!(inside(&config["target_config"]), json!({}));
  assert_eq!(config["config_version"], 0);

  customer.configure_flock(&flock, 0, &json!({ "notes": fits }));
  let config = customer.flock_config(&flock);
  assert!(
    inside(&config["target_config"]) == json!({ "notes": fits }),
    "the longest config reads back as it was sent"
  );
}
