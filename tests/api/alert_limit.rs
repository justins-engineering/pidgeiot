//! How many alerts an account may have, by its plan.
//!
//! Each test has a customer of its own, because it changes the plan and fills it.

use rstest::rstest;
use serde_json::json;
use support::alerts::{
  alert, alert_route, alerts_around, flock_alerts, stored_alert, too_hot, write_alerts,
};
use support::device::{new_organization, new_pigeon_in};
use support::firmware::id_of;
use support::flocks::{grant_plan, new_empty_organization};
use support::http::Reply;
use support::{Customer, Timed, db, new_customer, timed};

/// What someone on the free plan is told. The document gives this shape.
const FULL: &str = "the free tier includes 1 alert and this account already has 1";

/// The plan, the subscription and the granted plan, and how many alerts that gives.
#[rstest]
#[case::free("perch", "none", None, 1)]
#[case::granted("perch", "none", Some("builder"), 10)]
#[case::paying("builder", "active", None, 10)]
#[case::a_subscription_before_a_grant("builder", "active", Some("scale"), 10)]
#[case::cancelled("builder", "canceled", None, 1)]
#[case::cancelled_with_a_grant("scale", "canceled", Some("builder"), 10)]
fn an_account_stops_at_its_plans_alerts(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] plan: &str,
  #[case] status: &str,
  #[case] grant: Option<&str>,
  #[case] limit: i32,
) {
  let (org, flock) = new_organization(&new_customer);
  set_plan(&org, plan, status, grant);
  write_alerts(&flock, limit - 1);
  let pigeon = new_pigeon_in(&new_customer, &flock, "Https");

  assert_eq!(ask(&new_customer, &flock_alerts(&flock)).status, 201);
  for route in [flock_alerts(&flock), pigeon.route("/alerts")] {
    let refused = ask(&new_customer, &route);
    assert_eq!(refused.status, 403);
    let told = refused.text;
    let count = format!("includes {limit} alert");
    assert!(told.starts_with("Forbidden: ") && told.contains(&count) && told.contains("upgrade"));
    assert!(limit > 1 || told.contains(FULL), "{told}");
  }

  assert_eq!(alerts_around(&flock), i64::from(limit));
}

/// The test writes the sixty alerts itself.
#[rstest]
#[case::growth("growth")]
#[case::scale("scale")]
#[case::fleet("fleet")]
fn a_larger_plan_has_no_last_alert(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] plan: &str,
) {
  let (org, flock) = new_organization(&new_customer);
  grant_plan(&org, plan);
  write_alerts(&flock, 60);

  assert_eq!(ask(&new_customer, &flock_alerts(&flock)).status, 201);
}

/// Flocks cost nothing, so a limit for each would be none. An alert that is off is still one.
#[rstest]
fn one_limit_spans_every_flock_and_pigeon_of_an_account(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[values(true, false)] first_for_a_flock: bool,
) {
  let [flock, other] = ["Porch lights", "Garage"].map(|name| new_customer.new_flock(name));
  let [pigeon, others] = [&flock, &other].map(|flock| new_pigeon_in(&new_customer, flock, "Https"));
  let first = if first_for_a_flock {
    flock_alerts(&flock)
  } else {
    pigeon.route("/alerts")
  };
  let made = new_customer.new_alert(&first, &alert(&too_hot()));
  let off = json!({ "enabled": false });
  let off = new_customer.change_alert(id_of(&made), &off);
  off.expect_status(200);

  for route in [
    flock_alerts(&flock),
    flock_alerts(&other),
    pigeon.route("/alerts"),
    others.route("/alerts"),
  ] {
    let refused = ask(&new_customer, &route);
    assert_eq!(refused.status, 403);
    assert!(refused.text.contains(FULL), "{}", refused.text);
  }
}

/// Room is made by deleting the alert, or the pigeon it is for.
#[rstest]
fn a_deleted_alert_makes_room_for_another(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[values(true, false)] with_its_pigeon: bool,
) {
  let flock = new_customer.new_flock("Porch lights");
  let pigeon = new_pigeon_in(&new_customer, &flock, "Https");
  let made = new_customer.new_alert(&pigeon.route("/alerts"), &alert(&too_hot()));
  assert_eq!(ask(&new_customer, &flock_alerts(&flock)).status, 403);

  let route = if with_its_pigeon {
    pigeon.route("")
  } else {
    alert_route(id_of(&made))
  };
  new_customer.send("DELETE", &route, None).expect_status(200);

  assert_eq!(ask(&new_customer, &flock_alerts(&flock)).status, 201);
}

/// An organization is an account of its own: its alerts and its manager's own do not add up.
#[rstest]
fn an_organizations_alerts_do_not_fill_its_managers_own_account(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let (_, organizations) = new_organization(&new_customer);
  let personal = new_customer.new_flock("Garage");

  for flock in [&organizations, &personal] {
    assert_eq!(ask(&new_customer, &flock_alerts(flock)).status, 201);
    assert_eq!(ask(&new_customer, &flock_alerts(flock)).status, 403);
  }
}

/// An alert counts for whoever owns the flock, not for whoever made it.
#[rstest]
fn a_guests_alert_counts_for_the_pigeons_owner(
  #[from(timed)] _timed: Timed,
  #[from(new_customer)] owner: Customer,
  #[from(new_customer)] guest: Customer,
) {
  let [flock, guests] = [&owner, &guest].map(|one| one.new_flock("Porch lights"));
  let pigeon = new_pigeon_in(&owner, &flock, "Https");
  let granted = owner.grant(&pigeon, &guest.account_id(), "member");
  granted.expect_status(200);
  assert_eq!(ask(&guest, &flock_alerts(&guests)).status, 201);
  assert_eq!(ask(&guest, &flock_alerts(&guests)).status, 403);

  assert_eq!(ask(&guest, &pigeon.route("/alerts")).status, 201);

  assert_eq!(ask(&guest, &pigeon.route("/alerts")).status, 403);
  let refused = ask(&owner, &flock_alerts(&flock));
  assert_eq!(refused.status, 403);
  assert!(refused.text.contains(FULL), "{}", refused.text);
  assert_eq!([&flock, &guests].map(|flock| alerts_around(flock)), [1, 1]);
}

#[rstest]
fn a_transferred_flock_takes_its_alerts_to_the_organizations_account(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let org = new_empty_organization(&new_customer);
  let [flock, own] = ["Porch lights", "Garage"].map(|name| new_customer.new_flock(name));
  assert_eq!(ask(&new_customer, &flock_alerts(&flock)).status, 201);
  assert_eq!(ask(&new_customer, &flock_alerts(&own)).status, 403);

  new_customer.transfer(&flock, &org).expect_status(200);

  assert_eq!(ask(&new_customer, &flock_alerts(&flock)).status, 403);
  assert_eq!(ask(&new_customer, &flock_alerts(&own)).status, 201);
  assert_eq!([&flock, &own].map(|flock| alerts_around(flock)), [1, 1]);
}

/// What is there stays, and can still be changed. Only one more is refused.
#[rstest]
fn a_smaller_plan_only_stops_new_alerts(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let (org, flock) = new_organization(&new_customer);
  grant_plan(&org, "builder");
  let route = flock_alerts(&flock);
  let [first, second] = [(); 2].map(|()| new_customer.new_alert(&route, &alert(&too_hot())));
  grant_plan(&org, "perch");

  let change = json!({ "name": "Freezing" });
  let changed = new_customer.change_alert(id_of(&first), &change);
  let refused = ask(&new_customer, &route);

  assert_eq!((changed.status, refused.status), (200, 403));
  let kept = [&first, &second].map(|one| stored_alert(id_of(one)).map(|one| one["name"].clone()));
  assert_eq!(kept, [Some(json!("Freezing")), Some(json!("Too hot"))]);
}

fn ask(customer: &Customer, route: &str) -> Reply {
  customer.send("POST", route, Some(&alert(&too_hot())))
}

/// Writes what the payment service's messages and a grant by hand would leave behind.
fn set_plan(org: &str, plan: &str, status: &str, grant: Option<&str>) {
  let written = db().execute(
    "UPDATE organizations SET plan = $2, subscription_status = $3, comp_plan = $4
     WHERE id = $1::text::uuid",
    &[&org, &plan, &status, &grant],
  );
  assert_eq!(written.expect("the plan can be written"), 1);
}
