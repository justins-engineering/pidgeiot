//! What a friend let into a personal pigeon with the role `member` may change, and what takes an
//! owner: the board, the image and where the readings go.
//!
//! No pigeon here ever reports a reading, so nothing is sent to the address.

use rstest::{fixture, rstest};
use serde_json::{Value, json};
use support::firmware::BOARD;
use support::flocks::inside;
use support::pigeons::{Kept, NOWHERE};
use support::{Customer, Image, Pigeon, Timed, timed};

const OTHER_BOARD: &str = "garden_light/esp32c6/hpcore";

/// The owner makes every pigeon of this file: five, and a free account has room for ten.
struct People {
  owner: Customer,
  friend: Customer,
  /// The friend's account id.
  account: String,
}

#[fixture]
#[once]
fn people() -> People {
  let friend = Customer::sign_up();
  People {
    owner: Customer::sign_up(),
    account: friend.account_id(),
    friend,
  }
}

/// A new name sent with another board is not taken either.
#[rstest]
fn a_friend_who_is_a_member_does_not_change_the_board(
  #[from(timed)] _timed: Timed,
  people: &People,
) {
  let (owner, friend) = (&people.owner, &people.friend);
  let pigeon = shared_pigeon(people, &owner.new_flock("Porch lights"));
  let route = pigeon.route("");
  let shown = || {
    let seen = owner.read(&route);
    json!([seen["name"], seen["board"]])
  };
  let another = json!({ "name": "Garden light", "board": OTHER_BOARD });
  let before = Kept::of(owner, &pigeon);

  let refused = friend.send("PUT", &route, Some(&another));

  assert_eq!(refused.status, 403);
  assert_eq!(before.changed(&Kept::of(owner, &pigeon)), None);

  let rename = json!({ "name": "Shed light", "board": BOARD });
  let renamed = friend.send("PUT", &route, Some(&rename));
  assert_eq!(renamed.status, 200);
  assert_eq!(shown(), json!(["Shed light", BOARD]));

  let by_the_owner = owner.send("PUT", &route, Some(&another));
  assert_eq!(by_the_owner.status, 200, "for the owner");
  assert_eq!(shown(), json!(["Garden light", OTHER_BOARD]));
}

/// The rest of the config goes back as stored. The owner then sends the same and is let through, so
/// the image fits the board and only the role decided. `OTHER` stands for the second image.
#[rstest]
#[case::another_image("firmware", json!("OTHER"))]
#[case::the_same_image_again("firmware_repush", json!(2))]
fn a_friend_who_is_a_member_does_not_choose_the_image(
  #[from(timed)] _timed: Timed,
  people: &People,
  #[case] key: &str,
  #[case] mut change: Value,
) {
  let (pigeon, stored, second) = pigeon_with_an_image(people);
  if change == "OTHER" {
    change = second.target("1.0.0");
  }
  let mut changed = stored.clone();
  changed[key] = change;
  let before = Kept::of(&people.owner, &pigeon);

  let reply = people.friend.configure(&pigeon, &changed);

  assert_eq!(reply.status, 403);
  assert_eq!(before.changed(&Kept::of(&people.owner, &pigeon)), None);
  assert_eq!(pigeon.target(), stored);
  let by_the_owner = people.owner.configure(&pigeon, &changed);
  assert_eq!(by_the_owner.status, 200, "for the owner");
  assert_eq!(pigeon.target(), changed);
}

#[rstest]
fn a_friend_who_is_a_member_changes_a_setting_beside_the_image(
  #[from(timed)] _timed: Timed,
  people: &People,
) {
  let (pigeon, stored, _) = pigeon_with_an_image(people);
  let mut brighter = stored;
  brighter["brightness"] = json!(70);

  let reply = people.friend.configure(&pigeon, &brighter);

  assert_eq!(reply.status, 200);
  let shadow = people.owner.shadow_of(&pigeon);
  assert_eq!(inside(&shadow["pigeon_config"]), brighter);
  assert_eq!(pigeon.target(), brighter);
}

#[rstest]
fn a_friend_who_is_a_member_does_not_set_where_readings_go(
  #[from(timed)] _timed: Timed,
  people: &People,
) {
  let owner = &people.owner;
  let pigeon = shared_pigeon(people, &owner.new_flock("Porch lights"));
  let route = pigeon.route("/telemetry-endpoint");
  let endpoint = json!({ "telemetry_endpoint": { "url": NOWHERE } });
  let before = Kept::of(owner, &pigeon);

  let reply = people.friend.send("PUT", &route, Some(&endpoint));

  assert_eq!(reply.status, 403);
  assert_eq!(before.changed(&Kept::of(owner, &pigeon)), None);
  let by_the_owner = owner.send("PUT", &route, Some(&endpoint));
  assert_eq!(by_the_owner.status, 200, "for the owner");
  let shown = &owner.read(&pigeon.route(""))["telemetry_endpoint"];
  assert_eq!(shown["url"], NOWHERE);
}

/// Registers a device for the usual board and lets the friend in as a member.
fn shared_pigeon(people: &People, flock: &str) -> Pigeon {
  let pigeon = people.owner.labelled_pigeon(flock);
  let granted = people.owner.grant(&pigeon, &people.account, "member");
  granted.expect_status(200);
  pigeon
}

/// A shared pigeon with an image assigned, its config, and a second image of the same flock.
fn pigeon_with_an_image(people: &People) -> (Pigeon, Value, Image) {
  let owner = &people.owner;
  let flock = owner.new_flock("Porch lights");
  let pigeon = shared_pigeon(people, &flock);
  let [first, second] = [Image::new(), Image::new()];
  for image in [&first, &second] {
    owner.uploaded(&flock, image);
  }
  let config = json!({ "firmware": first.target("1.0.0"), "firmware_repush": 1, "brightness": 40 });
  owner.configure(&pigeon, &config).expect_status(200);
  (pigeon, config, second)
}
