//! What an entry of an organization's activity record says of a flock's image that stays away from
//! a pigeon, `GET /orgs/:org_id/activity`.
//!
//! The document gives no wording for a `detail`, so the test asks only whether a key or a version
//! stands in it.

use rstest::rstest;
use serde_json::{Value, json};
use support::firmware::{BOARD, new_pigeon_for};
use support::flock_firmware::{OTHER_BOARD, tag, takes};
use support::flocks::{Team, shared_team};
use support::{Customer, Image, Timed, timed};

/// The version of the flock's image. No name or key holds it.
const VERSION: &str = "4.7.2";

/// A pigeon goes back to its flock's image only if it is tagged with that image's board then.
/// Whether the version that went is named is not said, nor whether the key is after an opt-out,
/// where the pigeon has no image before or after.
#[rstest]
#[case::after_opting_out(opted_out, &["poll_secs"])]
#[case::after_its_own_image(its_own_image, &["poll_secs", "firmware"])]
fn an_entry_does_not_name_an_image_of_the_flock_that_the_pigeon_did_not_get(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] own: fn(&Customer, &str) -> Value,
  #[case] changed: &[&str],
) {
  let org = team.new_org_of_the_owner();
  let owner = &team.owner;
  let flock = org.new_flock("Porch lights");
  let image = Image::new();
  let query = [("version", VERSION), ("board", BOARD)];
  let reply = owner.upload(&flock, &query, &image.bytes);
  reply.expect_status(200);
  let config = json!({ "firmware": image.target(VERSION), "lamp_level": 40 });
  owner.configure_flock(&flock, 0, &config);
  let pigeon = new_pigeon_for(owner, &flock, "Alder", Some(BOARD));
  takes(owner, &pigeon, 1);
  let own = own(owner, &flock);
  owner.configure(&pigeon, &own).expect_status(200);
  tag(owner, &pigeon, OTHER_BOARD).expect_status(200);
  let noted = org.newest_entry();

  let own = json!({ "poll_secs": 60 });
  owner.configure(&pigeon, &own).expect_status(200);

  let without_an_image = json!({ "lamp_level": 40, "poll_secs": 60 });
  assert_eq!(pigeon.target(), without_an_image, "what the device reads");
  let entries = org.entries_after(noted.as_deref(), 1);
  let entry = &entries[0];
  let detail = entry["detail"].as_str().unwrap_or_default();
  let named: Vec<_> = changed
    .iter()
    .filter(|key| detail.contains(**key))
    .collect();
  let seen = json!({
    "subject_id": entry["subject_id"],
    "went_through": entry["went_through"],
    "changed keys named": named,
    "the flock's version named": detail.contains(VERSION),
  });
  let expected = json!({
    "subject_id": pigeon.id,
    "went_through": true,
    "changed keys named": changed,
    "the flock's version named": false,
  });
  assert_eq!(seen, expected, "the detail is {detail:?}");
}

/// The config of a pigeon that opts out of its flock's image.
fn opted_out(_: &Customer, _: &str) -> Value {
  json!({ "firmware": null })
}

/// The config of a pigeon with an image of its own.
fn its_own_image(owner: &Customer, flock: &str) -> Value {
  let image = Image::new();
  owner.uploaded(flock, &image);
  json!({ "firmware": image.target("1.0.0") })
}
