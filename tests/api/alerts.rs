//! Defining alerts for a pigeon or a flock, listing them, changing them and deleting them.

use rstest::rstest;
use serde_json::{Value, json};
use support::alerts::{
  alert, alert_route, flock_alerts, mail_to, stored_alert, too_hot, without_absent,
};
use support::db::unix_seconds;
use support::firmware::id_of;
use support::flocks::{Team, shared_team};
use support::timing::now;
use support::{Timed, timed};

#[rstest]
fn a_new_alert_is_answered_and_listed_as_it_was_defined(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[values(true, false)] for_a_flock: bool,
) {
  let (route, scope) = place(team, for_a_flock);
  let began = now();
  let body = json!({
    "name": "High temp", "condition": too_hot(), "severity": "Critical",
    "channel": mail_to(&[&team.owner.email]), "notes": "Check the vent breaker first.",
  });

  let made = team.owner.new_alert(&route, &body);

  let created = made["created_at"].as_str().expect("a time is text");
  assert!((began..=now()).contains(&unix_seconds(created)));
  let expected = json!({
    "id": id_of(&made),
    "user_id": team.user_id(&team.owner),
    "scope": scope,
    "name": "High temp",
    "condition": { "Threshold": { "key": "temp", "comparator": "Gt", "value": 30.0 } },
    "severity": "Critical",
    "channel": { "Email": { "to": [team.owner.email] } },
    "notes": "Check the vent breaker first.",
    "enabled": true,
    "created_at": created,
    "updated_at": created,
  });
  assert_eq!(made, expected);
  assert_eq!(team.owner.read(&route), json!([expected]));
  assert_eq!(team.owner.read(&format!("{route}/state")), json!([]));
}

#[rstest]
fn an_alert_with_nothing_optional_is_a_warning_without_notes(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let (route, _) = place(team, true);

  team.owner.new_alert(&route, &alert(&too_hot()));

  let listed = team.owner.read(&route)[0].clone();
  assert_eq!(listed["severity"], "Warning");
  assert_eq!(listed["notes"], Value::Null);
  assert_eq!(listed["enabled"], true);
  assert_eq!(listed["channel"], json!({ "Email": { "to": [] } }));
}

/// The document does not say whether a part that was left out reads back as absent or as `null`,
/// except for `hold_secs`, which stays absent.
#[rstest]
#[case::above(json!({ "Threshold": { "key": "temp", "comparator": "Gt", "value": 30.5 } }))]
#[case::at_least(json!({ "Threshold": { "key": "temp", "comparator": "Gte", "value": -4.25 } }))]
#[case::below(json!({ "Threshold": { "key": "temp", "comparator": "Lt", "value": 0.0 } }))]
#[case::at_most(json!({ "Threshold": { "key": "temp", "comparator": "Lte", "value": 1e9 } }))]
#[case::equal(json!({ "Threshold": { "key": "reset_cause", "comparator": "Eq", "value": 16.0 } }))]
#[case::no_hold(
  json!({ "Threshold": { "key": "temp", "comparator": "Gt", "value": 30.0, "hold_secs": 0 } })
)]
#[case::the_longest_hold(
  json!({ "Threshold": { "key": "temp", "comparator": "Gt", "value": 30.0, "hold_secs": 86400 } })
)]
#[case::offline(json!({ "DeviceState": { "state": "Offline", "min_duration_secs": 300 } }))]
#[case::stale(json!({ "DeviceState": { "state": "Stale" } }))]
#[case::silent(json!({ "MissingReport": { "max_silence_secs": 600 } }))]
#[case::a_step(json!({ "RateOfChange": { "key": "temp", "max_delta": 5.0, "window_secs": 300 } }))]
#[case::a_step_at_any_time(json!({ "RateOfChange": { "key": "temp", "max_delta": 0.5 } }))]
fn every_kind_of_condition_is_kept(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] condition: Value,
) {
  let (route, _) = place(team, true);
  let (pigeons, _) = place(team, false);

  for route in [route, pigeons] {
    team.owner.new_alert(&route, &alert(&condition));

    let kept = team.owner.read(&route)[0]["condition"].clone();
    assert_eq!(without_absent(kept), condition);
  }
}

/// Which pigeon or flock an alert is for comes from the address alone.
#[rstest]
fn a_scope_in_the_request_is_not_followed(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let (route, scope) = place(team, true);
  let (other_route, other_scope) = place(team, false);
  let mut body = alert(&too_hot());
  body["scope"] = other_scope;

  let made = team.owner.new_alert(&route, &body);

  assert_eq!(made["scope"], scope);
  assert_eq!(team.owner.read(&route), json!([made]));
  assert_eq!(team.owner.read(&other_route), json!([]));
}

/// A pigeon's list leaves out the alerts of its flock, and the flock's leaves out the pigeon's.
#[rstest]
fn each_list_has_its_own_alerts_with_the_newest_first(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = team.new_pigeon(&flock);
  let routes = [flock_alerts(&flock), pigeon.route("/alerts")];
  let mut made = [Vec::new(), Vec::new()];
  for _ in 0..3 {
    for (route, made) in routes.iter().zip(&mut made) {
      made.insert(0, team.owner.new_alert(route, &alert(&too_hot())));
    }
  }

  let listed = routes.map(|route| team.owner.read(&route));

  assert_eq!(listed, made.map(Value::from));
}

/// What a change does not name stays as it was.
#[rstest]
#[case::name(json!({ "name": "Freezing" }))]
#[case::condition(json!({ "condition": { "MissingReport": { "max_silence_secs": 900 } } }))]
#[case::severity(json!({ "severity": "Warning" }))]
#[case::channel(json!({ "channel": { "Email": { "to": [] } } }))]
#[case::notes(json!({ "notes": "Close the hatch." }))]
#[case::switched_off(json!({ "enabled": false }))]
#[case::several(json!({ "name": "Freezing", "notes": "Close the hatch.", "enabled": false }))]
#[case::nothing(json!({}))]
fn a_change_keeps_what_it_does_not_name(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[values(true, false)] for_a_flock: bool,
  #[case] change: Value,
) {
  let (route, _) = place(team, for_a_flock);
  let body = json!({
    "name": "High temp", "condition": too_hot(), "severity": "Critical",
    "channel": mail_to(&[&team.owner.email]), "notes": "Check the vent breaker first.",
  });
  let mut expected = team.owner.new_alert(&route, &body);
  let neighbour = team.owner.new_alert(&route, &body);

  let reply = team.owner.change_alert(id_of(&expected), &change);

  assert_eq!(reply.status, 200);
  for (field, value) in change.as_object().expect("a change is an object") {
    expected[field] = value.clone();
  }
  let listed = team.owner.read(&route);
  // The document does not say when a change counts as one, so its time is left open.
  expected["updated_at"] = listed[1]["updated_at"].clone();
  assert_eq!(listed, json!([neighbour, expected]));
}

#[rstest]
fn an_alert_switched_off_can_be_switched_on_again(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let (route, _) = place(team, true);
  let made = team.owner.new_alert(&route, &alert(&too_hot()));

  for enabled in [false, true] {
    let change = json!({ "enabled": enabled });
    let reply = team.owner.change_alert(id_of(&made), &change);
    assert_eq!(reply.status, 200);
    assert_eq!(team.owner.read(&route)[0]["enabled"], enabled);
  }
}

#[rstest]
fn empty_notes_clear_the_ones_there_were(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let (route, _) = place(team, false);
  let mut body = alert(&too_hot());
  body["notes"] = json!("Check the vent breaker first.");
  let made = team.owner.new_alert(&route, &body);

  let reply = team
    .owner
    .change_alert(id_of(&made), &json!({ "notes": "" }));

  assert_eq!(reply.status, 200);
  assert_eq!(team.owner.read(&route)[0]["notes"], Value::Null);
}

/// A condition is replaced as a whole, so a hold it leaves out goes back to the usual one.
#[rstest]
fn a_new_condition_without_a_hold_drops_the_old_one(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let (route, _) = place(team, true);
  let mut held = too_hot();
  held["Threshold"]["hold_secs"] = json!(120);
  let made = team.owner.new_alert(&route, &alert(&held));

  let change = json!({ "condition": too_hot() });
  let reply = team.owner.change_alert(id_of(&made), &change);

  assert_eq!(reply.status, 200);
  assert_eq!(
    team.owner.read(&route)[0]["condition"],
    json!({ "Threshold": { "key": "temp", "comparator": "Gt", "value": 30.0 } })
  );
}

#[rstest]
fn a_deleted_alert_is_gone_and_its_neighbour_stays(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[values(true, false)] for_a_flock: bool,
) {
  let (route, _) = place(team, for_a_flock);
  let made = team.owner.new_alert(&route, &alert(&too_hot()));
  let neighbour = team.owner.new_alert(&route, &alert(&too_hot()));
  let id = id_of(&made);

  let reply = team.owner.send("DELETE", &alert_route(id), None);

  assert_eq!((reply.status, reply.text.as_str()), (200, ""));
  assert_eq!(team.owner.read(&route), json!([neighbour]));
  assert_eq!(stored_alert(id), None);
  // The document does not say which of the two a customer is told about an alert that is gone.
  let again = team.owner.send("DELETE", &alert_route(id), None).status;
  assert!(matches!(again, 403 | 404), "it is answered {again}");
}

#[rstest]
fn a_deleted_pigeon_takes_its_own_alerts_with_it(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let [pigeon, neighbour] = [(); 2].map(|()| team.new_pigeon(&flock));
  let new = |route: &str| team.owner.new_alert(route, &alert(&too_hot()));
  let own = new(&pigeon.route("/alerts"));
  let neighbours = new(&neighbour.route("/alerts"));
  let flocks = new(&flock_alerts(&flock));

  let deleted = team.owner.send("DELETE", &pigeon.route(""), None);

  deleted.expect_status(200);
  assert_eq!(stored_alert(id_of(&own)), None);
  let kept = team.owner.read(&neighbour.route("/alerts"));
  assert_eq!(kept, json!([neighbours]));
  assert_eq!(team.owner.read(&flock_alerts(&flock)), json!([flocks]));
  let lost = team.owner.send("GET", &pigeon.route("/alerts"), None);
  assert_eq!(lost.status, 403);
}

#[rstest]
fn a_deleted_flock_takes_its_alerts_with_it(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let [flock, other] = ["Porch lights", "Garage"].map(|name| team.new_flock(name));
  let new = |flock: &str| {
    team
      .owner
      .new_alert(&flock_alerts(flock), &alert(&too_hot()))
  };
  let [made, others] = [&flock, &other].map(|flock| new(flock));

  let deleted = team.owner.send("DELETE", &format!("/flocks/{flock}"), None);

  deleted.expect_status(200);
  assert_eq!(stored_alert(id_of(&made)), None);
  assert_eq!(team.owner.read(&flock_alerts(&other)), json!([others]));
}

/// An alert stays with what it is for when that moves.
#[rstest]
fn a_pigeon_keeps_its_own_alerts_in_another_flock(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let [flock, other] = ["Porch lights", "Garage"].map(|name| team.new_flock(name));
  let pigeon = team.new_pigeon(&flock);
  let own = team
    .owner
    .new_alert(&pigeon.route("/alerts"), &alert(&too_hot()));
  let flocks = team
    .owner
    .new_alert(&flock_alerts(&flock), &alert(&too_hot()));

  let body = json!({ "flock_id": other });
  let moved = team.owner.send("PUT", &pigeon.route("/flock"), Some(&body));

  moved.expect_status(200);
  assert_eq!(team.owner.read(&pigeon.route("/alerts")), json!([own]));
  assert_eq!(team.owner.read(&flock_alerts(&flock)), json!([flocks]));
  assert_eq!(team.owner.read(&flock_alerts(&other)), json!([]));
}

/// A new flock, or a pigeon in one: the route of its alerts, and how an alert names it.
fn place(team: &Team, for_a_flock: bool) -> (String, Value) {
  let flock = team.new_flock("Porch lights");
  if for_a_flock {
    (flock_alerts(&flock), json!({ "Flock": flock }))
  } else {
    let pigeon = team.new_pigeon(&flock);
    (pigeon.route("/alerts"), json!({ "Pigeon": pigeon.id }))
  }
}
