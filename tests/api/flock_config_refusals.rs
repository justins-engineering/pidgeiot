//! What a flock's config may not be, `PUT /flocks/:flock_id/config`. Nothing is written then.

use rstest::rstest;
use serde_json::json;
use support::flocks::{Team, shared_team, stored_flock};
use support::timing::wait_until;
use support::{Customer, Timed, shared_customer, timed};

#[rstest]
#[case::a_list(r#"{"target_config":["brightness"],"config_version":1}"#)]
#[case::text(r#"{"target_config":"{\"brightness\":80}","config_version":1}"#)]
#[case::a_number(r#"{"target_config":80,"config_version":1}"#)]
#[case::null(r#"{"target_config":null,"config_version":1}"#)]
#[case::no_config(r#"{"config_version":1}"#)]
#[case::a_null_value(r#"{"target_config":{"brightness":80,"colour":null},"config_version":1}"#)]
#[case::adopting_a_key_it_lacks(
  r#"{"target_config":{"brightness":80},"adopt":["brightness","colour"],"config_version":1}"#
)]
#[case::adopting_a_key_only_the_old_one_has(
  r#"{"target_config":{"colour":"cold"},"adopt":["brightness"],"config_version":1}"#
)]
#[case::adopting_an_inner_key(
  r#"{"target_config":{"lamp":{"watts":5}},"adopt":["watts"],"config_version":1}"#
)]
#[case::adopting_no_list(
  r#"{"target_config":{"brightness":80},"adopt":"brightness","config_version":1}"#
)]
#[case::a_reboot(r#"{"target_config":{"brightness":80,"reboot":true},"config_version":1}"#)]
#[case::a_pigeons_repush(
  r#"{"target_config":{"brightness":80,"firmware_repush":1},"config_version":1}"#
)]
#[case::no_version(r#"{"target_config":{"brightness":80}}"#)]
#[case::version_as_text(r#"{"target_config":{"brightness":80},"config_version":"1"}"#)]
#[case::version_with_a_fraction(r#"{"target_config":{"brightness":80},"config_version":1.5}"#)]
#[case::cut_off(r#"{"target_config":{"brightness":80},"config_version":1"#)]
#[case::nothing("")]
fn a_config_no_flock_may_have_is_refused(
  #[from(timed)] _timed: Timed,
  #[from(shared_customer)] customer: &Customer,
  #[case] body: &str,
) {
  let flock = customer.new_flock("Porch lights");
  customer.configure_flock(&flock, 0, &json!({ "brightness": 40 }));
  let before = stored_flock(&flock);

  let reply = customer.send_text("PUT", &format!("/flocks/{flock}/config"), Some(body));

  assert_eq!(reply.status, 400);
  assert!(!reply.text.is_empty(), "the refusal says why");
  assert_eq!(stored_flock(&flock), before);
}

/// The same words are fine below the top level, where they mean nothing to a device.
#[rstest]
fn a_reserved_word_inside_a_value_is_taken(
  #[from(timed)] _timed: Timed,
  #[from(shared_customer)] customer: &Customer,
) {
  let flock = customer.new_flock("Porch lights");
  let config = json!({ "menu": { "reboot": true, "firmware_repush": 1, "soup": "reboot" } });

  customer.configure_flock(&flock, 0, &config);

  let stored = stored_flock(&flock).expect("the flock is stored");
  assert_eq!(stored["target_config"], config);
}

/// The pigeon would show a refused write that was sent on all the same: as a second new version.
#[rstest]
#[case::the_one_before(1)]
#[case::the_first(0)]
#[case::one_to_come(3)]
#[case::below_zero(-1)]
fn a_write_from_another_version_is_refused_and_reaches_no_pigeon(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] version: i64,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = team.new_pigeon(&flock);
  let owner = &team.owner;
  owner.configure_flock(&flock, 0, &json!({ "brightness": 40 }));
  owner.configure_flock(&flock, 1, &json!({ "brightness": 50 }));
  wait_until("the pigeon has the second config", || {
    pigeon.target() == json!({ "brightness": 50 })
  });
  let target_version = || {
    let version = &pigeon.shadow()["target_version"];
    version.as_i64().expect("a version is a number")
  };
  let second = target_version();
  let before = stored_flock(&flock);

  let stale = json!({ "target_config": { "brightness": 99 }, "config_version": version });
  let reply = owner.put_flock_config(&flock, &stale);

  assert_eq!(reply.status, 409);
  assert_eq!(stored_flock(&flock), before);
  owner.configure_flock(&flock, 2, &json!({ "brightness": 60 }));
  wait_until("the pigeon has the next config", || {
    pigeon.target() == json!({ "brightness": 60 })
  });
  assert_eq!(target_version(), second + 1);
}
