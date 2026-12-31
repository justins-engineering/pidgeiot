//! What an entry of an organization's activity record says of a pigeon's own config and of a
//! forwarding address, `GET /orgs/:org_id/activity`.
//!
//! The document gives no wording for a `detail`, so a test asks only whether a key or a version
//! stands in it.

use rstest::rstest;
use serde_json::{Value, json};
use support::activity::stored_texts;
use support::firmware::{BOARD, new_pigeon_for};
use support::flock_firmware::takes;
use support::flocks::{Team, shared_team};
use support::{Customer, Image, Timed, timed};

/// The version of the images here. No name or key holds it.
const VERSION: &str = "4.7.2";

#[rstest]
fn an_image_of_its_own_is_named_only_when_it_is_assigned(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let owner = &team.owner;
  let flock = org.new_flock("Porch lights");
  let image = Image::new();
  upload(owner, &flock, &image);
  let pigeon = new_pigeon_for(owner, &flock, "Alder", Some(BOARD));
  let noted = org.newest_entry();

  let firmware = image.target(VERSION);
  for secs in [60, 90] {
    let own = json!({ "firmware": firmware, "poll_secs": secs });
    owner.configure(&pigeon, &own).expect_status(200);
  }

  let entries = org.entries_after(noted.as_deref(), 2);
  let [second, first] = &entries[..] else {
    panic!("{} entries for two writes", entries.len());
  };
  assert_the_owner_changed(&entries, team, &pigeon.id);
  let named = |entry| [VERSION, "poll_secs"].map(|text| names(entry, text));
  assert_eq!(named(first), [true, true], "the image and a key are new");
  assert_eq!(named(second), [false, true], "only the key changed");
  assert!(!names_an_image(second), "the image stays");
}

/// What changes is a matter of the effective config: the flock's keys with the pigeon's own laid
/// over them.
#[rstest]
fn a_pigeons_entry_names_only_what_changes_on_it(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let owner = &team.owner;
  let flock = org.new_flock("Porch lights");
  let image = Image::new();
  upload(owner, &flock, &image);
  let firmware = image.target(VERSION);
  let inherited = json!({ "firmware": firmware, "lamp_level": 40, "poll_secs": 60 });
  owner.configure_flock(&flock, 0, &inherited);
  let pigeon = new_pigeon_for(owner, &flock, "Alder", Some(BOARD));
  takes(owner, &pigeon, 1);
  assert_eq!(pigeon.target(), inherited);
  let noted = org.newest_entry();

  let configure = |own| {
    owner.configure(&pigeon, &own).expect_status(200);
  };
  // The value it inherits already.
  configure(json!({ "poll_secs": 60 }));
  configure(json!({ "stop_name": "Elm Street" }));
  configure(json!({ "stop_name": "Elm Street", "lamp_level": 80 }));
  // The way a pigeon opts out of its flock's image.
  configure(json!({ "firmware": null }));
  let without_the_image = json!({ "lamp_level": 40, "poll_secs": 60 });
  assert_eq!(pigeon.target(), without_the_image, "after the opt-out");
  configure(json!({}));
  assert_eq!(pigeon.target(), inherited, "with no key of its own");

  // Whether the first write, which changes nothing, leaves an entry is not said.
  let entries = org.entries_after(noted.as_deref(), 4);
  assert_the_owner_changed(&entries, team, &pigeon.id);
  let [emptied, opted_out, brighter, earlier @ ..] = &entries[..] else {
    panic!("{} entries for five writes", entries.len());
  };
  let named = |entry| ["stop_name", "lamp_level", "poll_secs"].map(|key| names(entry, key));
  assert_eq!(named(brighter), [false, true, false], "one key changed");
  assert!(!names_an_image(brighter), "the image stays");
  // Whether the version stands beside the key it is taken away with is not said.
  assert_eq!(named(opted_out), [true, true, false], "the opt-out");
  assert!(names(opted_out, "firmware"), "the image is taken away");
  assert_eq!(named(emptied), [false; 3], "no setting changed");
  assert!(names(emptied, VERSION), "the flock's image is back");
  for entry in earlier {
    let [_, level, secs] = named(entry);
    assert_eq!([level, secs], [false; 2], "neither has changed yet");
    assert!(!names_an_image(entry), "the image has not changed yet");
  }
}

/// Nothing is ever sent to the address: only a pigeon's telemetry goes there, and this pigeon
/// reports none.
#[rstest]
fn a_forwarding_address_by_name_is_kept_as_its_host(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  const SECRETS: [&str; 5] = ["finch", "heron", "plover", "osprey", "merlin"];
  let org = team.new_org_of_the_owner();
  let owner = &team.owner;
  let pigeon = new_pigeon_for(owner, &org.new_flock("Porch lights"), "Alder", None);
  let noted = org.newest_entry();

  let endpoint = json!({
    "url": "https://finch:heron@collector.example.com/plover?key=osprey", "auth_token": "merlin",
  });
  let body = json!({ "telemetry_endpoint": endpoint });
  let set = owner.send("PUT", &pigeon.route("/telemetry-endpoint"), Some(&body));
  set.expect_status(200);

  let entries = org.entries_after(noted.as_deref(), 1);
  let [entry] = &entries[..] else {
    panic!("{} entries for one change", entries.len());
  };
  assert_the_owner_changed(&entries, team, &pigeon.id);
  // The document does not say which of the two fields holds the host.
  let host = "collector.example.com";
  let kept = ["subject", "detail"].map(|field| text_in(entry, field).contains(host));
  assert!(kept.contains(&true), "the host is not in the entry");
  for (record, text) in [
    ("as it is answered", entry.to_string()),
    ("as it is stored", stored_texts(&org.id)),
  ] {
    let told: Vec<_> = SECRETS.iter().filter(|one| text.contains(*one)).collect();
    assert_eq!(told, [&""; 0], "what the record tells, {record}");
  }
}

/// Uploads an image any pigeon on the usual board may take.
fn upload(owner: &Customer, flock: &str, image: &Image) {
  let query = [("version", VERSION), ("board", BOARD)];
  let reply = owner.upload(flock, &query, &image.bytes);
  reply.expect_status(200);
}

/// Checks that each entry gives the owner and the pigeon, and that the change was made.
#[track_caller]
fn assert_the_owner_changed(entries: &[Value], team: &Team, pigeon: &str) {
  let owner = team.user_id(&team.owner);
  for entry in entries {
    assert_eq!(entry["user_id"], owner, "who asked");
    assert_eq!(entry["subject_id"], pigeon, "what was changed");
    assert_eq!(entry["went_through"], true, "the change was made");
  }
}

/// Whether the `detail` of an entry holds this text.
fn names(entry: &Value, text: &str) -> bool {
  text_in(entry, "detail").contains(text)
}

/// Whether the `detail` of an entry speaks of firmware, by its key or by the version.
fn names_an_image(entry: &Value) -> bool {
  names(entry, "firmware") || names(entry, VERSION)
}

/// The text of a field, empty if there is none.
fn text_in<'a>(entry: &'a Value, field: &str) -> &'a str {
  entry[field].as_str().unwrap_or_default()
}
