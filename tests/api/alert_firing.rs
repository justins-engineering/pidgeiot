//! When an alert on a reading fires and resolves. The readings say themselves when they were
//! taken, so that no test waits for time to pass.
//!
//! An alert on silence is decided by the scheduled sweep. How a test reaches a scheduled job is
//! not decided yet, so none here starts it.

use rstest::rstest;
use serde_json::{Value, json};
use support::alerts::{State, Watched, assert_stands, flock_alerts, state_in};
use support::flocks::{Team, shared_team};
use support::orgs::all_mail_to;
use support::timing::now;
use support::{Timed, timed};

/// A reading of the temperature, taken this many seconds ago.
type Reading = (i64, &'static str);

/// A status, since how many seconds ago the condition is true, and how long ago the reading was
/// that the last mail tells of.
type Expected = (&'static str, Option<i64>, Option<i64>);

const FIRING: &str = "[PidgeIoT] Alert firing: temp on Porch light";
const RESOLVED: &str = "[PidgeIoT] Alert resolved: temp on Porch light";

/// The condition is that the temperature is above 30, for as long as each case says.
#[rstest]
#[case::one_reading_is_not_enough(None, &[(120, "31")], ("Ok", Some(120), None), &[])]
#[case::nor_is_less_than_a_minute(
  None, &[(120, "31"), (61, "31")], ("Ok", Some(120), None), &[]
)]
#[case::a_minute_is(
  None, &[(120, "31"), (60, "31")], ("Firing", Some(120), Some(60)), &[FIRING]
)]
#[case::it_starts_again_after_a_reading_back(
  None, &[(180, "31"), (150, "30"), (120, "31"), (61, "31")], ("Ok", Some(120), None), &[]
)]
#[case::it_forgets_what_did_not_last(
  None, &[(180, "31"), (150, "30")], ("Ok", None, None), &[]
)]
#[case::two_minutes_are_not_over_at_the_second_report(
  Some(120), &[(180, "31"), (120, "31")], ("Ok", Some(180), None), &[]
)]
#[case::two_minutes_are_over_at_the_third(
  Some(120), &[(180, "31"), (120, "31"), (60, "31")], ("Firing", Some(180), Some(60)), &[FIRING]
)]
#[case::without_a_hold_the_first_reading_fires(
  Some(0), &[(120, "31")], ("Firing", Some(120), Some(120)), &[FIRING]
)]
#[case::a_reading_back_resolves_it(
  None, &[(120, "31"), (60, "31"), (50, "30")], ("Ok", None, Some(50)), &[FIRING, RESOLVED]
)]
#[case::a_hold_of_a_minute_resolves_as_soon(
  Some(60), &[(120, "31"), (60, "31"), (50, "30")], ("Ok", None, Some(50)), &[FIRING, RESOLVED]
)]
#[case::a_shorter_hold_waits_a_minute(
  Some(59), &[(200, "31"), (141, "31"), (82, "30")], ("Firing", Some(141), Some(141)), &[FIRING]
)]
#[case::and_then_resolves(
  Some(59),
  &[(200, "31"), (141, "31"), (82, "30"), (81, "30")],
  ("Ok", None, Some(81)),
  &[FIRING, RESOLVED]
)]
#[case::the_minute_counts_from_the_last_reading_across(
  Some(0),
  &[(300, "31"), (250, "31"), (200, "30")],
  ("Firing", Some(250), Some(300)),
  &[FIRING]
)]
#[case::a_noisy_spell_is_mailed_once(
  Some(0),
  &[
    (300, "31"), (290, "30"), (280, "31"), (270, "30"), (260, "31"), (250, "30"), (240, "31"),
    (180, "30")
  ],
  ("Ok", None, Some(180)),
  &[FIRING, RESOLVED]
)]
#[case::text_does_not_break_a_hold(
  None, &[(120, "31"), (90, "warm"), (60, "31")], ("Firing", Some(120), Some(60)), &[FIRING]
)]
#[case::nor_does_a_report_without_the_key(
  None, &[(120, "31"), (90, ""), (60, "31")], ("Firing", Some(120), Some(60)), &[FIRING]
)]
#[case::neither_of_them_resolves(
  None,
  &[(200, "31"), (140, "31"), (70, "cold"), (50, "")],
  ("Firing", Some(200), Some(140)),
  &[FIRING]
)]
#[case::nor_fires(None, &[(200, "31"), (100, "warm"), (50, "")], ("Ok", Some(200), None), &[])]
fn a_threshold_fires_once_it_has_held(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] hold: Option<i64>,
  #[case] readings: &[Reading],
  #[case] expected: Expected,
  #[case] mails: &[&str],
) {
  check(&team.watched(), &above_30(hold), readings, expected, mails);
}

/// The mail goes out with the reading that fires it, and none after that while it lasts.
#[rstest]
fn an_alert_that_lasts_is_mailed_once(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let watched = team.watched();
  let alert = watched.alert(&above_30(None));
  let time = now();
  let route = watched.pigeon.route("/alerts");
  let fired = at(time, ("Firing", Some(600), Some(500)));

  watched.report(&taken(time, &[(600, "31"), (500, "31")]));
  let state = watched.state(&route, &alert);
  assert_stands(&state, &fired);

  watched.report(&taken(time, &[(400, "35"), (300, "31"), (200, "31")]));
  assert_eq!(watched.state(&route, &alert), state);
  assert_eq!(all_mail_to(&watched.address).len(), 1);
}

/// The condition is a step of more than 5.
#[rstest]
#[case::a_first_reading_is_no_step(None, &[(100, "50")], ("Ok", None, None), &[])]
#[case::exactly_five_is_not_more(None, &[(100, "20"), (90, "25")], ("Ok", None, None), &[])]
#[case::a_step_up_fires_at_once(
  None, &[(100, "20"), (90, "25.5")], ("Firing", Some(90), Some(90)), &[FIRING]
)]
#[case::a_step_down_too(
  None, &[(100, "20"), (90, "14.5")], ("Firing", Some(90), Some(90)), &[FIRING]
)]
#[case::a_slow_climb_does_not(
  None, &[(100, "20"), (90, "24"), (80, "28"), (70, "32")], ("Ok", None, None), &[]
)]
#[case::a_step_within_the_window_does(
  Some(300), &[(400, "20"), (101, "30")], ("Firing", Some(101), Some(101)), &[FIRING]
)]
#[case::one_after_it_does_not(
  Some(300), &[(500, "20"), (199, "30")], ("Ok", None, None), &[]
)]
#[case::without_a_window_any_time_counts(
  None, &[(80000, "20"), (100, "30")], ("Firing", Some(100), Some(100)), &[FIRING]
)]
#[case::a_report_without_the_key_is_passed_over(
  None, &[(100, "20"), (90, ""), (80, "30")], ("Firing", Some(80), Some(80)), &[FIRING]
)]
#[case::it_waits_a_minute_to_resolve(
  None,
  &[(300, "20"), (290, "30"), (231, "30")],
  ("Firing", Some(290), Some(290)),
  &[FIRING]
)]
#[case::and_then_does(
  None, &[(300, "20"), (290, "30"), (230, "30")], ("Ok", None, Some(230)), &[FIRING, RESOLVED]
)]
#[case::a_noisy_spell_is_mailed_once(
  None,
  &[(300, "20"), (290, "30"), (260, "20"), (230, "30"), (200, "30"), (170, "30")],
  ("Ok", None, Some(170)),
  &[FIRING, RESOLVED]
)]
fn a_step_fires_at_once(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] window: Option<i64>,
  #[case] readings: &[Reading],
  #[case] expected: Expected,
  #[case] mails: &[&str],
) {
  check(&team.watched(), &step(window), readings, expected, mails);
}

/// One report with a value below, at and above the bound decides all fifteen.
#[rstest]
fn each_comparator_fires_on_its_side_of_the_bound(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let watched = team.watched();
  let values = [("below", "29.5"), ("at", "30"), ("above", "30.5")];
  let mut alerts = Vec::new();
  for comparator in ["Gt", "Gte", "Lt", "Lte", "Eq"] {
    for (key, _) in values {
      let condition = json!({
        "Threshold": { "key": key, "comparator": comparator, "value": 30.0, "hold_secs": 0 }
      });
      alerts.push((comparator, key, watched.alert(&condition)));
    }
  }

  let reading: Value = values
    .iter()
    .map(|(key, value)| ((*key).to_owned(), json!(value)))
    .collect();
  watched.report(&[(now(), reading)]);

  let route = watched.pigeon.route("/alerts");
  let firing: Vec<_> = alerts
    .iter()
    .filter(|(_, _, id)| watched.state(&route, id).0 == "Firing")
    .map(|(comparator, key, _)| (*comparator, *key))
    .collect();
  assert_eq!(
    firing,
    [
      ("Gt", "above"),
      ("Gte", "at"),
      ("Gte", "above"),
      ("Lt", "below"),
      ("Lte", "below"),
      ("Lte", "at"),
      ("Eq", "at"),
    ]
  );
}

/// Two devices of one flock take the same readings. One sends them together, the other each by
/// itself.
#[rstest]
#[case::a_threshold(
  above_30(Some(0)),
  &[(300, "31"), (290, "30"), (280, "31"), (215, "30"), (100, "31")],
  ("Firing", Some(100), Some(100)),
  &[FIRING, RESOLVED, FIRING]
)]
#[case::a_step(
  step(Some(300)),
  &[(300, "20"), (290, "30"), (260, "20"), (190, "20"), (100, "30")],
  ("Firing", Some(100), Some(100)),
  &[FIRING, RESOLVED, FIRING]
)]
fn readings_sent_together_say_what_they_say_one_by_one(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] condition: Value,
  #[case] readings: &[Reading],
  #[case] expected: Expected,
  #[case] mails: &[&str],
) {
  let watched = team.watched();
  let route = flock_alerts(&watched.flock);
  let alert = watched.alert_at(&route, &condition);
  let other = team.new_pigeon(&watched.flock);
  let time = now();
  let readings = taken(time, readings);

  for reading in &readings {
    watched.report_from(&other, std::slice::from_ref(reading));
  }
  watched.report(&readings);

  let states = team.owner.read(&format!("{route}/state"));
  let sent = all_mail_to(&watched.address);
  for pigeon in [&other, &watched.pigeon] {
    let state = state_in(&states, &alert, &pigeon.id);
    assert_stands(&state, &at(time, expected));
    let about = sent.iter().filter(|mail| mail.text.contains(&pigeon.id));
    let subjects: Vec<_> = about.map(|mail| mail.subject.as_str()).collect();
    assert_eq!(subjects, mails);
  }
}

/// Sends the readings as one report, and checks the state and the mails that come of it.
#[track_caller]
fn check(
  watched: &Watched,
  condition: &Value,
  readings: &[Reading],
  expected: Expected,
  mails: &[&str],
) {
  let alert = watched.alert(condition);
  let time = now();

  watched.report(&taken(time, readings));

  let state = watched.state(&watched.pigeon.route("/alerts"), &alert);
  assert_stands(&state, &at(time, expected));
  let sent = all_mail_to(&watched.address);
  let subjects: Vec<_> = sent.iter().map(|mail| mail.subject.as_str()).collect();
  assert_eq!(subjects, mails);
}

/// The readings as the device sends them. One without a value leaves the temperature out.
fn taken(time: i64, readings: &[Reading]) -> Vec<(i64, Value)> {
  let metrics = |value: &str| match value {
    "" => json!({ "humidity": "40" }),
    value => json!({ "temp": value }),
  };
  readings
    .iter()
    .map(|(ago, value)| (time - ago, metrics(value)))
    .collect()
}

fn at(time: i64, (status, since, mailed): Expected) -> State {
  let ago = |seconds: Option<i64>| seconds.map(|seconds| time - seconds);
  (status.to_owned(), ago(since), ago(mailed))
}

fn above_30(hold: Option<i64>) -> Value {
  let mut threshold = json!({ "key": "temp", "comparator": "Gt", "value": 30.0 });
  if let Some(seconds) = hold {
    threshold["hold_secs"] = json!(seconds);
  }
  json!({ "Threshold": threshold })
}

fn step(window: Option<i64>) -> Value {
  json!({ "RateOfChange": { "key": "temp", "max_delta": 5.0, "window_secs": window } })
}
