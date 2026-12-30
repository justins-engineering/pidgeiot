//! Which devices an alert is decided for: the pigeon it is for or each of the flock's, unless the
//! pigeon or the alert is switched off.

use rstest::rstest;
use serde_json::{Value, json};
use support::alerts::{alert_route, assert_stands, flock_alerts, state_in};
use support::flocks::{Team, shared_team};
use support::orgs::all_mail_to;
use support::timing::now;
use support::{Timed, db, timed};

/// It fires for one pigeon and not for the other, and neither pigeon's own list shows it.
#[rstest]
fn a_flocks_alert_stands_for_each_pigeon_by_itself(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let watched = team.watched();
  let route = flock_alerts(&watched.flock);
  let alert = watched.alert_at(&route, &hot());
  let cool = team.new_pigeon(&watched.flock);
  let [earlier, later] = [100, 50].map(|ago| now() - ago);

  watched.report_from(&cool, &[(earlier, json!({ "temp": "20" }))]);
  watched.report(&[(earlier, json!({ "temp": "31" }))]);

  let states = team.owner.read(&format!("{route}/state"));
  let firing = (String::from("Firing"), Some(earlier), Some(earlier));
  let fired = state_in(&states, &alert, &watched.pigeon.id);
  assert_stands(&fired, &firing);
  let quiet = (String::from("Ok"), None, None);
  assert_eq!(state_in(&states, &alert, &cool.id), quiet);
  for pigeon in [&watched.pigeon, &cool] {
    let own = team.owner.read(&pigeon.route("/alerts/state"));
    assert_eq!(own, json!([]));
  }

  watched.report_from(&cool, &[(later, json!({ "temp": "31" }))]);
  watched.settle();

  let states = team.owner.read(&format!("{route}/state"));
  assert_eq!(state_in(&states, &alert, &watched.pigeon.id), fired);
  let too = (String::from("Firing"), Some(later), Some(later));
  assert_stands(&state_in(&states, &alert, &cool.id), &too);
  let mails = all_mail_to(&watched.address);
  let about = [&watched.pigeon, &cool].map(|pigeon| {
    let about = mails.iter().filter(|mail| mail.text.contains(&pigeon.id));
    about.count()
  });
  assert_eq!((about, mails.len()), ([1, 1], 2));
}

/// A pigeon's own alert says nothing of its neighbour, whose reading would fire it.
#[rstest]
fn a_pigeons_own_alert_is_not_decided_for_its_neighbour(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let watched = team.watched();
  watched.alert(&hot());
  let neighbour = team.new_pigeon(&watched.flock);

  watched.report_from(&neighbour, &[(now(), json!({ "temp": "31" }))]);
  watched.settle();

  for pigeon in [&watched.pigeon, &neighbour] {
    let states = team.owner.read(&pigeon.route("/alerts/state"));
    assert_eq!(states, json!([]));
  }
  assert_eq!(all_mail_to(&watched.address).len(), 0);
}

#[rstest]
fn a_pigeon_that_moved_is_watched_by_its_new_flocks_alerts(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let watched = team.watched();
  let garage = team.owner.new_flock("Garage");
  let transferred = team.owner.transfer(&garage, &watched.org.id);
  transferred.expect_status(200);
  let [left, entered] = [&watched.flock, &garage].map(|flock| {
    let route = flock_alerts(flock);
    let alert = watched.alert_at(&route, &hot());
    (route, alert)
  });
  let body = json!({ "flock_id": garage });
  let moved = team
    .owner
    .send("PUT", &watched.pigeon.route("/flock"), Some(&body));
  moved.expect_status(200);

  watched.report(&[(now(), json!({ "temp": "31" }))]);

  assert_eq!(watched.state(&left.0, &left.1).0, "Ok");
  assert_eq!(watched.state(&entered.0, &entered.1).0, "Firing");
  assert_eq!(all_mail_to(&watched.address).len(), 1);
}

/// Either switch holds back both kinds of alert, and the next reading after it decides again.
#[rstest]
#[case::suspended_pigeon(true)]
#[case::disabled_alerts(false)]
fn what_is_switched_off_does_not_fire_until_it_is_on_again(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] the_pigeon: bool,
) {
  let watched = team.watched();
  let routes = [
    watched.pigeon.route("/alerts"),
    flock_alerts(&watched.flock),
  ];
  let alerts = routes
    .each_ref()
    .map(|route| watched.alert_at(route, &hot()));
  let switch = |on: bool| {
    if the_pigeon {
      let body = json!({ "suspended": !on });
      let route = watched.pigeon.route("/suspension");
      team
        .owner
        .send("PUT", &route, Some(&body))
        .expect_status(200);
    } else {
      for alert in &alerts {
        let body = json!({ "enabled": on });
        team
          .owner
          .send("PUT", &alert_route(alert), Some(&body))
          .expect_status(200);
      }
    }
  };
  let states = || [0, 1].map(|one| watched.state(&routes[one], &alerts[one]));
  let [earlier, later] = [100, 50].map(|ago| now() - ago);

  switch(false);
  watched.report(&[(earlier, json!({ "temp": "31" }))]);
  assert_eq!(states(), [(); 2].map(|()| (String::from("Ok"), None, None)));
  assert_eq!(all_mail_to(&watched.address).len(), 0);

  switch(true);
  watched.report(&[(later, json!({ "temp": "31" }))]);
  let firing = (String::from("Firing"), Some(later), Some(later));
  for state in states() {
    assert_stands(&state, &firing);
  }
  assert_eq!(all_mail_to(&watched.address).len(), 2);
}

/// Suspending ends it with no mail, and the first reading after that is a new alert with its own.
#[rstest]
fn a_firing_alert_ends_quietly_with_its_pigeons_suspension(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let watched = team.watched();
  let route = watched.pigeon.route("/alerts");
  let alert = watched.alert(&hot());
  let suspend = |suspended: bool| {
    let body = json!({ "suspended": suspended });
    let route = watched.pigeon.route("/suspension");
    let reply = team.owner.send("PUT", &route, Some(&body));
    reply.expect_status(200);
  };
  let [earlier, later] = [200, 100].map(|ago| now() - ago);
  watched.report(&[(earlier, json!({ "temp": "31" }))]);
  assert_eq!(watched.state(&route, &alert).0, "Firing");

  suspend(true);
  let (status, since, _) = watched.state(&route, &alert);
  assert_eq!((status.as_str(), since), ("Ok", None));

  suspend(false);
  watched.report(&[(later, json!({ "temp": "31" }))]);
  let firing = (String::from("Firing"), Some(later), Some(later));
  assert_stands(&watched.state(&route, &alert), &firing);
  let mails = all_mail_to(&watched.address);
  let subjects: Vec<_> = mails.iter().map(|mail| mail.subject.as_str()).collect();
  assert_eq!(
    subjects,
    ["[PidgeIoT] Alert firing: temp on Porch light"; 2]
  );
}

/// Nothing is left of an alert that was firing, whether it is deleted itself or the pigeon it fired
/// for. The flock's other pigeon keeps its state in the second case. In neither does its next
/// reading bring a mail: the alert is gone, or was mailed already.
#[rstest]
#[case::the_alert(false, 0)]
#[case::the_pigeon(true, 1)]
fn what_is_deleted_no_longer_fires(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] the_pigeon: bool,
  #[case] left: usize,
) {
  let watched = team.watched();
  let route = flock_alerts(&watched.flock);
  let alert = watched.alert_at(&route, &hot());
  let other = team.new_pigeon(&watched.flock);
  let [earlier, later] = [100, 50].map(|ago| now() - ago);
  watched.report_from(&other, &[(earlier, json!({ "temp": "31" }))]);
  watched.report(&[(earlier, json!({ "temp": "31" }))]);
  let firing = || {
    let states = team.owner.read(&format!("{route}/state"));
    let states = states.as_array().expect("the states are a list").clone();
    let pigeons = states.iter().map(|one| {
      assert_eq!(one["status"], "Firing");
      one["pigeon_id"].clone()
    });
    pigeons.collect::<Vec<_>>()
  };
  assert_eq!(firing().len(), 2);
  assert_eq!(all_mail_to(&watched.address).len(), 2);

  let gone = if the_pigeon {
    watched.pigeon.route("")
  } else {
    alert_route(&alert)
  };
  team.owner.send("DELETE", &gone, None).expect_status(200);

  assert_eq!(firing(), vec![json!(other.id); left]);
  let stored = db().query_one(
    "SELECT count(*) FROM alert_state WHERE alert_definition_id = $1::text::uuid",
    &[&alert],
  );
  let stored: i64 = stored.expect("the states can be counted").get(0);
  assert_eq!(usize::try_from(stored), Ok(left));

  watched.report_from(&other, &[(later, json!({ "temp": "31" }))]);
  watched.settle();
  assert_eq!(all_mail_to(&watched.address).len(), 2);
}

/// Above 30, on the first reading that is.
fn hot() -> Value {
  json!({ "Threshold": { "key": "temp", "comparator": "Gt", "value": 30.0, "hold_secs": 0 } })
}
