//! Moving a pigeon into another flock, `PUT /pigeons/:pigeon_id/flock`.
//!
//! Which roles may do it is in `pigeon_access.rs`.

use rstest::rstest;
use serde_json::{Value, json};
use support::firmware::{BOARD, new_pigeon_for};
use support::flocks::{NO_FLOCK, Team, grant_plan, inside, new_empty_organization, shared_team};
use support::http::Reply;
use support::pigeons::{Kept, stored_pigeon};
use support::timing::wait_until;
use support::{Customer, Image, Pigeon, Timed, db, new_customer, timed};

#[rstest]
#[case::a_personal_one(false)]
#[case::the_organizations(true)]
fn a_moved_pigeon_is_listed_in_its_new_flock_and_its_device_notices_nothing(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  new_customer: Customer,
  #[case] in_organization: bool,
) {
  let (owner, from, to) = if in_organization {
    let flocks = ["Porch lights", "Garden lights"].map(|name| team.new_flock(name));
    let [from, to] = flocks;
    (&team.owner, from, to)
  } else {
    let from = new_customer.new_flock("Porch lights");
    let to = new_customer.new_flock("Garden lights");
    (&new_customer, from, to)
  };
  let pigeon = owner.labelled_pigeon(&from);
  let stays = new_pigeon_for(owner, &from, "Porch lamp", None);
  let config = json!({ "brightness": 40 });
  owner.configure(&pigeon, &config).expect_status(200);
  let shadow = pigeon.shadow();
  let access = owner.access_list(&pigeon);

  let reply = move_to(owner, &pigeon, &to);

  assert_eq!(reply.status, 200);
  let answer = reply.json();
  assert_eq!(answer["id"], pigeon.id.as_str());
  assert_eq!(answer["flock_id"], to.as_str());
  assert_eq!(answer["name"], "Porch light");
  let read = owner.read(&pigeon.route(""));
  assert_eq!(read["flock_id"], to.as_str());
  assert_eq!(read["serial"], "A-17");
  let pigeons =
    |flock: &str| owner.listed(flock).expect("the flock is listed")["pigeon_ids"].clone();
  assert_eq!(pigeons(&from), json!([stays.id]));
  assert_eq!(pigeons(&to), json!([pigeon.id]));
  assert_eq!(pigeon.shadow(), shadow, "what the device reads");
  assert_eq!(owner.access_list(&pigeon), access);
}

/// The new flock's config takes the place of the old one's under the pigeon's own, in one step.
#[rstest]
fn a_moved_pigeon_takes_its_new_flocks_config_at_once(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let from = team.new_flock("Porch lights");
  let to = team.new_flock("Garden lights");
  let pigeon = team.new_pigeon(&from);
  let own = json!({ "stop": "Elm Street", "colour": null });
  team.owner.configure(&pigeon, &own).expect_status(200);
  let old = json!({ "brightness": 40, "interval": 60 });
  team.owner.configure_flock(&from, 0, &old);
  wait_until("the pigeon took its flock's config", || {
    team.owner.shadow_of(&pigeon)["flock_version"] == 1
  });
  let new = json!({ "brightness": 80, "colour": "warm", "hours": [18] });
  team.owner.configure_flock(&to, 0, &json!({}));
  team.owner.configure_flock(&to, 1, &new);
  let before = target_version(&pigeon);

  move_to(&team.owner, &pigeon, &to).expect_status(200);

  assert_eq!(
    pigeon.target(),
    json!({ "stop": "Elm Street", "brightness": 80, "hours": [18] })
  );
  assert_eq!(target_version(&pigeon), before + 1);
  let shadow = team.owner.shadow_of(&pigeon);
  assert_eq!(inside(&shadow["pigeon_config"]), own);
  assert_eq!(inside(&shadow["flock_config"]), new);
  assert_eq!(shadow["flock_version"], 2);

  // It listens to the new flock alone from then on.
  team
    .owner
    .configure_flock(&from, 1, &json!({ "old": true }));
  team
    .owner
    .configure_flock(&to, 2, &json!({ "brightness": 90 }));
  wait_until("the pigeon took its new flock's next config", || {
    team.owner.shadow_of(&pigeon)["flock_version"] == 3
  });
  assert_eq!(
    pigeon.target(),
    json!({ "stop": "Elm Street", "brightness": 90 })
  );
}

/// The caller owns the pigeon every time, so that only the destination is at fault.
#[rstest]
#[case::a_flock_that_does_not_exist(NO_FLOCK, 403)]
#[case::a_strangers_flock("STRANGERS", 403)]
#[case::their_own_flock_outside_the_organization("PERSONAL", 409)]
fn a_pigeon_does_not_leave_its_organization(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] to: &str,
  #[case] status: u16,
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));
  let to = match to {
    "STRANGERS" => team.stranger.new_flock("Garden lights"),
    "PERSONAL" => team.owner.new_flock("Garden lights"),
    other => other.to_owned(),
  };

  refuses(&team.owner, (&team.owner, &pigeon), &to, status);
}

/// A customer of its own, because it needs two organizations with one owner, and the free plan
/// allows a second only once the first has a larger one.
#[rstest]
fn a_pigeon_does_not_change_owners(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let first = new_empty_organization(&new_customer);
  grant_plan(&first, "builder");
  let second = new_empty_organization(&new_customer);
  let flocks = [&first, &second].map(|org| {
    let flock = new_customer.new_flock("Garden lights");
    new_customer.transfer(&flock, org).expect_status(200);
    flock
  });
  let personal = new_pigeon_for(
    &new_customer,
    &new_customer.new_flock("Porch lights"),
    "Porch light",
    None,
  );
  let shared = new_pigeon_for(&new_customer, &flocks[0], "Porch light", None);

  refuses(&new_customer, (&new_customer, &personal), &flocks[0], 409);
  refuses(&new_customer, (&new_customer, &shared), &flocks[1], 409);
}

/// Being made an owner of a pigeon is not owning the flock it is in.
#[rstest]
fn a_friend_does_not_take_a_pigeon_into_their_own_flock(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.member;
  let pigeon = new_pigeon_for(owner, &owner.new_flock("Porch lights"), "Alder", None);
  let friend = &team.stranger;
  let granted = owner.grant(&pigeon, &friend.account_id(), "owner");
  granted.expect_status(200);

  let flock = friend.new_flock("Garden lights");
  refuses(friend, (owner, &pigeon), &flock, 409);

  // The member's own account has room for ten, and the whole run shares it.
  let gone = owner.send("DELETE", &pigeon.route(""), None);
  gone.expect_status(200);
}

/// The new flock hands out an image built for another board, which could stop this device, so the
/// pigeon moves without it.
#[rstest]
#[case::another_board(Some("garden_light/esp32c6"))]
#[case::no_board(None)]
fn a_pigeon_does_not_move_under_an_image_for_another_board(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] board: Option<&str>,
) {
  let from = team.new_flock("Porch lights");
  let to = team.new_flock("Garden lights");
  let image = Image::new();
  team.owner.uploaded(&to, &image);
  let config = json!({ "firmware": image.target("1.0.0") });
  team.owner.configure_flock(&to, 0, &config);
  let pigeon = new_pigeon_for(&team.owner, &from, "Porch light", board);

  let reply = move_to(&team.owner, &pigeon, &to);

  assert_eq!(reply.status, 200);
  let pigeons =
    |flock: &str| team.owner.listed(flock).expect("the flock is listed")["pigeon_ids"].clone();
  assert_eq!(pigeons(&to), json!([pigeon.id]));
  assert_eq!(pigeons(&from), json!([]));
  assert_eq!(pigeon.target(), json!({}));
  assert_eq!(pigeon.download().0, 404);
  let shadow = team.owner.shadow_of(&pigeon);
  assert_eq!(inside(&shadow["flock_config"]), json!({}));
  assert!(shadow["flock_apply_error"].is_string());

  let fits = new_pigeon_for(&team.owner, &from, "Garden light", Some(BOARD));
  move_to(&team.owner, &fits, &to).expect_status(200);
  assert_eq!(fits.target(), config);
}

/// No route takes this row away, but a write to it that failed leaves a pigeon without one.
#[rstest]
fn a_pigeon_missing_from_the_lists_is_not_moved(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));
  let to = team.new_flock("Garden lights");
  let deleted = db().execute("DELETE FROM pigeons WHERE id = $1", &[&pigeon.id]);
  assert_eq!(deleted.expect("the row is taken out"), 1);
  let before = Kept::of(&team.owner, &pigeon);

  let reply = move_to(&team.owner, &pigeon, &to);

  assert_eq!(reply.status, 404);
  assert_eq!(before.changed(&Kept::of(&team.owner, &pigeon)), None);
}

#[rstest]
#[case::no_flock("{}")]
#[case::null(r#"{"flock_id":null}"#)]
#[case::a_number(r#"{"flock_id":7}"#)]
#[case::no_id(r#"{"flock_id":"porch"}"#)]
#[case::cut_off(r#"{"flock_id":"FLOCK""#)]
#[case::nothing("")]
fn a_move_without_a_flock_is_refused(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] body: &str,
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));
  let body = body.replace("FLOCK", &team.new_flock("Garden lights"));
  let before = Kept::of(&team.owner, &pigeon);

  let route = pigeon.route("/flock");
  let reply = team.owner.send_text("PUT", &route, Some(&body));

  assert_eq!(reply.status, 400);
  assert_eq!(before.changed(&Kept::of(&team.owner, &pigeon)), None);
}

fn move_to(customer: &Customer, pigeon: &Pigeon, flock: &str) -> Reply {
  let body = json!({ "flock_id": flock });
  customer.send("PUT", &pigeon.route("/flock"), Some(&body))
}

/// The move is refused and the pigeon stays as and where it was. The pigeon comes with an owner of
/// it, who can read all that is kept.
#[track_caller]
fn refuses(caller: &Customer, (owner, pigeon): (&Customer, &Pigeon), flock: &str, status: u16) {
  let before = Kept::of(owner, pigeon);
  let stored = stored_pigeon(&pigeon.id);

  let reply = move_to(caller, pigeon, flock);

  assert_eq!(reply.status, status);
  assert_eq!(before.changed(&Kept::of(owner, pigeon)), None);
  assert!(stored.is_some() && stored_pigeon(&pigeon.id) == stored);
}

fn target_version(pigeon: &Pigeon) -> i64 {
  let version: &Value = &pigeon.shadow()["target_version"];
  version.as_i64().expect("a version is a number")
}
