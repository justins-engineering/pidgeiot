//! Holding a pigeon's alerts back, `PUT /pigeons/:pigeon_id/suspension`.
//!
//! Each pigeon is made for its test, in a flock of the organization.

use std::thread::sleep;
use std::time::Duration;

use rstest::rstest;
use serde_json::{Value, json};
use support::db::unix_seconds;
use support::flocks::{Team, shared_team};
use support::http::{Reply, send_bytes};
use support::pigeons::{Kept, stored_pigeon};
use support::stack::api;
use support::timing::now;
use support::{Pigeon, Timed, db, timed};

#[rstest]
fn a_suspended_pigeon_says_since_when_until_it_is_resumed(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));
  let seen = || {
    let many = json!([pigeon.id]);
    let many = team.owner.send("POST", "/pigeons/batch", Some(&many));
    [
      team.owner.read(&pigeon.route(""))["suspended_at"].clone(),
      team.owner.read(&pigeon.route("/detail"))["pigeon"]["suspended_at"].clone(),
      many.expect_status(200).json()[0]["suspended_at"].clone(),
    ]
  };
  assert_eq!(seen(), [Value::Null, Value::Null, Value::Null]);
  let before = now();

  let answer = suspend(team, &pigeon, true).expect_status(200).json();

  assert_eq!(answer["id"], pigeon.id.as_str());
  let since = answer["suspended_at"].clone();
  let time = unix_seconds(since.as_str().expect("a time is text"));
  assert!((before..=now()).contains(&time), "suspended at {time}");
  assert_eq!(seen(), [since.clone(), since.clone(), since.clone()]);
  assert!(held_back(&pigeon), "the alerts are held back");

  // The stamp has whole seconds, so a new one would differ only after one.
  sleep(Duration::from_millis(1100));
  let again = suspend(team, &pigeon, true).expect_status(200).json();
  assert_eq!(again["suspended_at"], since);

  let resumed = suspend(team, &pigeon, false).expect_status(200).json();
  assert_eq!(resumed["suspended_at"], Value::Null);
  assert_eq!(seen(), [Value::Null, Value::Null, Value::Null]);
  assert!(!held_back(&pigeon), "the alerts are watched again");
}

/// It holds alerts back and nothing else.
#[rstest]
fn a_suspended_device_reports_and_is_configured_as_before(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));
  suspend(team, &pigeon, true).expect_status(200);

  let config = json!({ "brightness": 40 });
  team.owner.configure(&pigeon, &config).expect_status(200);
  assert_eq!(pigeon.target(), config);
  let report = json!({ "current_config": config, "current_version": 1 });
  let reported = pigeon.send("POST", "/shadow", Some(&report));
  assert_eq!(reported.status, 200);
  let reading = json!({ "temp_c": "21.5" });
  let telemetry = pigeon.send("POST", "/telemetry", Some(&reading));
  assert_eq!(telemetry.status, 202);
  let logs = api(&format!("/device/pigeons/{}/logs", pigeon.id));
  let log = send_bytes(
    "POST",
    &logs,
    &[("Authorization", &pigeon.bearer())],
    b"porch",
  );
  assert_eq!(log.status, 200);

  assert_eq!(team.owner.shadow_of(&pigeon)["current_version"], 1);
}

/// The test fires the alerts with its own SQL. Another pigeon under the same alert stays as it is.
#[rstest]
fn suspending_a_pigeon_ends_its_firing_alerts_and_no_others(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = team.new_pigeon(&flock);
  let neighbour = team.new_pigeon(&flock);
  let alert = |route: String| {
    let body = json!({
      "name": "Silent", "condition": { "MissingReport": { "max_silence_secs": 86400 } },
      "channel": { "Email": { "to": [] } },
    });
    let made = team.owner.send("POST", &route, Some(&body));
    let made = made.expect_status(201).json();
    made["id"].as_str().expect("an alert has an id").to_owned()
  };
  let own = alert(pigeon.route("/alerts"));
  let flocks = alert(format!("/flocks/{flock}/alerts"));
  let fires = [(&own, &pigeon), (&flocks, &pigeon), (&flocks, &neighbour)];
  for (alert, pigeon) in fires {
    let fired = db().execute(
      "INSERT INTO alert_state (alert_definition_id, pigeon_id, status, first_true_at)
       VALUES ($1::text::uuid, $2, 'firing', now())",
      &[&alert.as_str(), &pigeon.id],
    );
    assert_eq!(fired.expect("the alert can be fired"), 1);
  }

  suspend(team, &pigeon, true).expect_status(200);

  let status = |alert: &str, pigeon: &Pigeon| -> String {
    let row = db().query_one(
      "SELECT status FROM alert_state
       WHERE alert_definition_id = $1::text::uuid AND pigeon_id = $2",
      &[&alert, &pigeon.id],
    );
    row.expect("the alert has a state").get(0)
  };
  assert_eq!(
    fires.map(|(alert, pigeon)| status(alert, pigeon)),
    ["ok", "ok", "firing"]
  );
}

#[rstest]
#[case::no_answer("{}")]
#[case::null(r#"{"suspended":null}"#)]
#[case::text(r#"{"suspended":"true"}"#)]
#[case::a_number(r#"{"suspended":0}"#)]
#[case::cut_off(r#"{"suspended":true"#)]
#[case::nothing("")]
fn a_malformed_suspension_changes_nothing(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[values(true, false)] suspended: bool,
  #[case] body: &str,
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));
  suspend(team, &pigeon, suspended).expect_status(200);
  let before = Kept::of(&team.owner, &pigeon);

  let route = pigeon.route("/suspension");
  let reply = team.owner.send_text("PUT", &route, Some(body));

  assert_eq!(reply.status, 400);
  assert_eq!(before.changed(&Kept::of(&team.owner, &pigeon)), None);
}

fn suspend(team: &Team, pigeon: &Pigeon, suspended: bool) -> Reply {
  let body = json!({ "suspended": suspended });
  team
    .owner
    .send("PUT", &pigeon.route("/suspension"), Some(&body))
}

/// Whether the copy that decides about alerts says so.
fn held_back(pigeon: &Pigeon) -> bool {
  stored_pigeon(&pigeon.id).expect("the pigeon is stored")["suspended"] == true
}
