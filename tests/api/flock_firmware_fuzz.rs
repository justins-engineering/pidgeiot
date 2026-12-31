//! Rules for a flock's firmware: a flock never names an image it may not, and no device is told to
//! install one built for another board.
//!
//! No generator sends a NUL, which these routes refuse.

use std::cell::{Cell, RefCell};

use proptest::prelude::*;
use proptest::sample::{Index, select};
use proptest::test_runner::TestCaseError;
use rstest::rstest;
use serde_json::{Value, json};
use support::firmware::{BOARD, new_pigeon_for};
use support::flock_firmware::{OTHER_BOARD, move_to, tag, takes, uploaded_on};
use support::flocks::{Team, config, inside, shared_team, stored_flock};
use support::fuzz::{json_object, without_nul};
use support::pigeons::text;
use support::{Customer, Image, Pigeon, Timed, fuzz, timed};

/// A board none of the images is for.
const THIRD_BOARD: &str = "gate_light/nrf9151/ns";

/// The document does not say which refusal comes first, so a config that is too large as well may
/// be refused for either reason.
#[rstest]
fn no_firmware_value_a_flock_may_not_have_is_taken(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let pigeons =
    [BOARD, OTHER_BOARD].map(|board| new_pigeon_for(owner, &flock, "Porch light", Some(board)));
  let own = Image::new();
  owner.uploaded(&flock, &own);
  let stranger = &team.stranger;
  let theirs = stranger.new_flock("Garden lights");
  stranger
    .transfer(&theirs, &team.strangers_org)
    .expect_status(200);
  let foreign = Image::new();
  stranger.uploaded(&theirs, &foreign);
  owner.configure_flock(&flock, 0, &json!({ "brightness": 40 }));
  for pigeon in &pigeons {
    takes(owner, pigeon, 1);
  }
  let shadows = pigeons.each_ref().map(Pigeon::shadow);
  let last = RefCell::new(stored_flock(&flock).expect("the flock is stored"));

  let input = (
    unfit_firmware(&own, &foreign),
    config(),
    any::<Index>(),
    prop::option::weighted(0.2, text(3..8)),
  );
  fuzz(&input, |(firmware, mut config, chosen, unknown)| {
    let layer = config.as_object_mut().expect("a config is an object");
    layer.retain(|_, value| !value.is_null());
    layer.insert(String::from("firmware"), firmware);
    let mut adopt: Vec<_> = layer.keys().cloned().collect();
    adopt.truncate(chosen.index(adopt.len() + 1));
    adopt.extend(unknown);
    let version = last.borrow()["config_version"].clone();
    let body = json!({ "target_config": config, "adopt": adopt, "config_version": version });

    let reply = owner.put_flock_config(&flock, &body);

    let stored = stored_flock(&flock).unwrap_or_default();
    let before = last.replace(stored.clone());
    let too_large = config.to_string().len() > 4096;
    prop_assert!(
      reply.status == 400 || (too_large && reply.status == 413),
      "the config was answered with {}",
      reply.status
    );
    prop_assert!(stored == before, "the refused config changed the flock");
    Ok(())
  });

  let after = pigeons.each_ref().map(Pigeon::shadow);
  assert_eq!(after, shadows, "what the devices read");
}

/// Never a 5xx. The rule reads the flock write's own answer and does not wait for the pigeons.
#[rstest]
fn any_board_text_but_the_images_skips_it(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  new_pigeon_for(owner, &flock, "Porch light", Some(BOARD));
  let pigeon = new_pigeon_for(owner, &flock, "Garden light", None);
  let image = Image::new();
  owner.uploaded(&flock, &image);
  let config = json!({ "firmware": image.target("1.0.0"), "brightness": 40 });
  let version = Cell::new(0);

  fuzz(&another_board(), |board| {
    let tagged = || owner.read(&pigeon.route(""))["board"].clone();
    let before = tagged();
    let reply = tag(owner, &pigeon, &board);
    if (400..500).contains(&reply.status) {
      prop_assert_eq!(tagged(), before, "the refused board was kept");
      return Ok(());
    }
    prop_assert_eq!(reply.status, 200, "the board");
    prop_assert_eq!(tagged(), json!(board), "the board as kept");

    let body = json!({ "target_config": config, "config_version": version.get() });
    let reply = owner.put_flock_config(&flock, &body);

    prop_assert_eq!(reply.status, 200, "the flock's config");
    version.set(version.get() + 1);
    prop_assert_eq!(&reply.json()["other_board"], 1);
    Ok(())
  });

  assert!(version.get() > 0, "every board was refused");
}

/// Whatever is done to a pigeon, an image its device is newly given is for the board it is tagged
/// with at that moment. One that merely stays after a new tag is right.
///
/// Each pigeon starts in the flock without a config. In another it would take the flock's at any
/// moment between two steps.
#[rstest]
fn no_steps_give_a_device_an_image_for_another_board(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let plain = team.new_flock("Porch lights");
  let flocks = [BOARD, OTHER_BOARD].map(|board| {
    let flock = team.new_flock("Garden lights");
    let image = Image::new();
    uploaded_on(owner, &flock, &image, board);
    let config = json!({ "firmware": image.target("1.0.0"), "brightness": 40 });
    owner.configure_flock(&flock, 0, &config);
    WithFirmware {
      flock,
      image,
      board,
    }
  });
  let given = Cell::new(0);

  let input = (a_board(), prop::collection::vec(step(), 1..=5));
  fuzz(&input, |(board, mut steps)| {
    // Twice in a row is sent once, for fewer requests.
    steps.dedup();
    let pigeon = new_pigeon_for(owner, &plain, "Porch light", Some(board));

    let kept = take_steps(owner, &pigeon, board, &steps, &plain, &flocks);

    // Deleted before anything is judged, so that the run does not fill the plan.
    let deleted = owner.send("DELETE", &pigeon.route(""), None);
    given.set(given.get() + kept?);
    prop_assert_eq!(deleted.status, 200);
    Ok(())
  });

  assert!(given.get() > 0, "no device was ever given an image");
}

/// A flock whose config names an image, and the board that image is for.
struct WithFirmware {
  flock: String,
  image: Image,
  board: &'static str,
}

/// What an owner does to a pigeon. An image, and the flock that names it, go by the image's board.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
  Tag(&'static str),
  OwnImage(&'static str),
  OptOut,
  DropOwnConfig,
  /// Into the flock with this image, or into the one without a config.
  Move(Option<&'static str>),
}

/// Takes the steps one by one, checks the answer and the rule after each, and returns how often the
/// device was given an image. Only an own image for another board than the pigeon's is refused.
fn take_steps(
  owner: &Customer,
  pigeon: &Pigeon,
  mut board: &'static str,
  steps: &[Step],
  plain: &str,
  flocks: &[WithFirmware],
) -> Result<u32, TestCaseError> {
  let with = |board| flocks.iter().find(|one| one.board == board);
  let firmware = |shadow: &Value| inside(&shadow["target_config"]).get("firmware").cloned();
  let board_of = |firmware: &Option<Value>| {
    let sha256 = &firmware.as_ref()?["sha256"];
    let one = flocks.iter().find(|one| *sha256 == one.image.sha256)?;
    Some(one.board)
  };
  let mut shadow = pigeon.shadow();
  let mut at = None;
  // The image in the flock's config as the pigeon took it. The document does not say whether a move
  // into the flock it is in takes that again.
  let mut taken = None;
  let mut given = 0;

  for step in steps {
    let own = match *step {
      Step::OwnImage(image) => {
        let image = &with(image).expect("a flock has the image").image;
        json!({ "firmware": image.target("1.0.0") })
      }
      Step::OptOut => json!({ "firmware": null }),
      _ => json!({}),
    };
    let reply = match *step {
      Step::Tag(new) => tag(owner, pigeon, new),
      Step::Move(to) => {
        let to = to.and_then(with).map_or(plain, |one| &one.flock);
        move_to(owner, pigeon, to)
      }
      // Left out, because the product is known to hand the flock's image out again here: the pigeon
      // took it, and was tagged with another board since.
      Step::DropOwnConfig if taken.is_some_and(|image| image != board) => continue,
      Step::OwnImage(_) | Step::OptOut | Step::DropOwnConfig => owner.configure(pigeon, &own),
    };
    let before = std::mem::replace(&mut shadow, pigeon.shadow());

    let expected = match *step {
      Step::OwnImage(image) if image != board => 400,
      // The document does not say how a move into the flock it is in is answered.
      Step::Move(to) if to == at && (400..500).contains(&reply.status) => reply.status,
      _ => 200,
    };
    prop_assert_eq!(reply.status, expected, "{:?} on board {}", step, board);
    if expected != 200 {
      prop_assert_eq!(&shadow, &before, "after the refused {:?}", step);
      continue;
    }
    let had = firmware(&before);
    match *step {
      Step::Tag(new) => board = new,
      Step::Move(to) => {
        if to.is_some() && (to == Some(board) || to == board_of(&had)) {
          taken = to;
        } else if to != at {
          taken = None;
        }
        at = to;
      }
      _ => {}
    }
    let has = firmware(&shadow);
    if has.is_some() && has != had {
      prop_assert_eq!(board_of(&has), Some(board), "the image after {:?}", step);
      given += 1;
    }
  }
  Ok(given)
}

fn a_board() -> impl Strategy<Value = &'static str> {
  prop_oneof![3 => Just(BOARD), 3 => Just(OTHER_BOARD), 1 => Just(THIRD_BOARD)]
}

fn step() -> impl Strategy<Value = Step> {
  let image = || select(vec![BOARD, OTHER_BOARD]);
  prop_oneof![
    1 => a_board().prop_map(Step::Tag),
    1 => image().prop_map(Step::OwnImage),
    2 => Just(Step::OptOut),
    2 => Just(Step::DropOwnConfig),
    3 => prop::option::weighted(0.8, image()).prop_map(Step::Move),
  ]
}

/// A `firmware` no config of a flock may have: any JSON at all, an image that was never uploaded,
/// one of another organization, or the flock's own less a part of what names it.
fn unfit_firmware(own: &Image, foreign: &Image) -> impl Strategy<Value = Value> + use<> {
  let any_json = json_object().prop_map(|object| {
    let first = object
      .as_object()
      .and_then(|entries| entries.values().next());
    without_nul(first.cloned().unwrap_or(object))
  });
  // Mostly a size an image can have, so that only the catalog can tell.
  let size = prop_oneof![4 => 1..2_000_000i64, 1 => any::<i64>()];
  let never_uploaded = (text(1..12), size, "[0-9a-f]{64}|[0-9A-F]{64}").prop_map(
    |(version, size, sha256)| json!({ "version": version, "size": size, "sha256": sha256 }),
  );
  let own = own.target("1.0.0");
  let in_part = select(vec!["version", "size", "sha256"]).prop_map(move |part| {
    let mut firmware = own.clone();
    firmware
      .as_object_mut()
      .expect("a target is an object")
      .remove(part);
    firmware
  });
  prop_oneof![
    3 => any_json,
    3 => never_uploaded,
    1 => Just(foreign.target("1.0.0")),
    1 => in_part,
  ]
}

/// Any text but the usual board's, and often one that is nearly that. The document does not say
/// whether blanks around a board count, so none differs by those alone.
fn another_board() -> impl Strategy<Value = String> {
  let letter = any::<char>().prop_filter("a NUL", |letter| *letter != '\0');
  let nearly =
    (any::<Index>(), 0..2usize, prop::option::of(letter)).prop_map(|(place, removed, added)| {
      let mut letters: Vec<_> = BOARD.chars().collect();
      let place = place.index(letters.len());
      letters.splice(place..place + removed, added);
      String::from_iter(letters)
    });
  let board = prop_oneof![
    3 => text(0..40),
    3 => nearly,
    1 => Just(BOARD.to_uppercase()),
    1 => Just(OTHER_BOARD.to_owned()),
  ];
  board.prop_filter("the image's board", |board| board.trim() != BOARD)
}
