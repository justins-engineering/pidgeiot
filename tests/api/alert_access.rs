//! Who may see, make, change and delete an alert.

use rstest::rstest;
use serde_json::{Value, json};
use support::alerts::{
  NO_ALERT, alert, alert_route, alerts_around, flock_alerts, stored_alert, too_hot,
};
use support::firmware::{id_of, new_pigeon_for};
use support::flocks::{Caller, NO_FLOCK, Team, shared_team};
use support::{Customer, Pigeon, Timed, new_customer, new_pigeon, timed};

/// What a refusal must not show.
const NAME: &str = "Waffle iron too hot";

/// An owner, an admin and a member alike see and make the alerts of the organization's flocks and
/// pigeons.
#[rstest]
#[case(Caller::Owner, 201)]
#[case(Caller::Admin, 201)]
#[case(Caller::Member, 201)]
fn each_role_sees_every_alert_and_makes_what_it_may(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] caller: Caller,
  #[case] for_a_flock: u16,
) {
  let (flock, pigeon) = home(team);
  let routes = [flock_alerts(&flock), pigeon.route("/alerts")];
  let made = routes.each_ref().map(|route| {
    let made = team.admin.new_alert(route, &waffles());
    json!([made])
  });
  let customer = team.customer(caller).expect("the caller is signed in");

  assert_eq!(routes.each_ref().map(|route| customer.read(route)), made);
  for route in &routes {
    assert_eq!(customer.read(&format!("{route}/state")), json!([]));
  }

  let new = routes
    .each_ref()
    .map(|route| customer.send("POST", route, Some(&waffles())).status);
  assert_eq!(new, [for_a_flock, 201]);
  let listed = routes.map(|route| team.owner.read(&route).as_array().map(Vec::len));
  let flocks = if for_a_flock == 201 { 2 } else { 1 };
  assert_eq!(listed, [Some(flocks), Some(2)]);
}

#[rstest]
#[case::make("POST", "", Some(waffles()))]
#[case::list("GET", "", None)]
#[case::states("GET", "/state", None)]
fn nobody_else_reaches_the_alerts_of_a_pigeon_or_a_flock(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[values((Caller::Stranger, 403), (Caller::SignedOut, 401))] caller: (Caller, u16),
  #[case] method: &str,
  #[case] rest: &str,
  #[case] body: Option<Value>,
) {
  let (flock, pigeon) = home(team);
  let (caller, status) = caller;

  for route in [flock_alerts(&flock), pigeon.route("/alerts")] {
    team.owner.new_alert(&route, &waffles());
    let reply = team.send(caller, method, &format!("{route}{rest}"), body.as_ref());
    assert_eq!(reply.status, status);
    assert!(!reply.text.contains("Waffle"), "the refusal shows an alert");
  }

  assert_eq!(alerts_around(&flock), 2);
}

/// An owner, an admin and a member change and delete the organization's alerts, whoever made them.
/// A stranger and someone signed out do not.
#[rstest]
#[case::the_owner_and_a_members(Caller::Owner, Caller::Member, false)]
#[case::an_admin_and_a_members(Caller::Admin, Caller::Member, false)]
#[case::the_owner_and_an_admins(Caller::Owner, Caller::Admin, true)]
#[case::an_admin_and_the_owners(Caller::Admin, Caller::Owner, true)]
#[case::a_member_and_the_owners(Caller::Member, Caller::Owner, true)]
#[case::a_stranger(Caller::Stranger, Caller::Owner, true)]
#[case::a_stranger_and_a_pigeons(Caller::Stranger, Caller::Owner, false)]
#[case::someone_signed_out(Caller::SignedOut, Caller::Owner, true)]
fn an_alert_is_changed_only_by_whoever_made_it(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] caller: Caller,
  #[case] maker: Caller,
  #[case] for_a_flock: bool,
) {
  let (flock, pigeon) = home(team);
  let route = if for_a_flock {
    flock_alerts(&flock)
  } else {
    pigeon.route("/alerts")
  };
  let maker = team.customer(maker).expect("the maker is signed in");
  let made = maker.new_alert(&route, &waffles());
  let id = id_of(&made);
  let before = stored_alert(id);
  let status = if caller == Caller::SignedOut {
    401
  } else {
    403
  };

  let change = json!({ "enabled": false });
  if matches!(caller, Caller::Owner | Caller::Admin | Caller::Member) {
    let changed = team.send(caller, "PUT", &alert_route(id), Some(&change));
    assert_eq!(changed.status, 200);
    assert_eq!(team.owner.read(&route)[0]["enabled"], false);
    let deleted = team.send(caller, "DELETE", &alert_route(id), None);
    assert_eq!(deleted.status, 200);
    assert_eq!(team.owner.read(&route), json!([]));
    return;
  }
  let changed = team.send(caller, "PUT", &alert_route(id), Some(&change));
  let deleted = team.send(caller, "DELETE", &alert_route(id), None);

  assert_eq!((changed.status, deleted.status), (status, status));
  assert!(!changed.text.contains("Waffle"), "it shows the alert");
  assert_eq!(stored_alert(id), before);
  // The same request is a good one from whoever made it.
  assert_eq!(maker.change_alert(id, &change).status, 200);
  assert_eq!(maker.read(&route)[0]["enabled"], false);
  let deleted = maker.send("DELETE", &alert_route(id), None);
  assert_eq!(deleted.status, 200);
}

/// An admin who is made a member still makes, changes and deletes the flock's alerts. One who was
/// removed does none of it, not even to the alert they made.
#[rstest]
#[case::made_a_member(Some("member"), 200, 201)]
#[case::removed(None, 403, 403)]
fn who_made_an_alert_changes_it_without_managing_the_flock(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] new_role: Option<&str>,
  #[case] sees: u16,
  #[case] makes: u16,
) {
  let org = team.new_org();
  let flock = team.owner.new_flock("Porch lights");
  team.owner.transfer(&flock, &org.id).expect_status(200);
  let route = flock_alerts(&flock);
  let made = team.admin.new_alert(&route, &waffles());
  let id = id_of(&made);
  let seat = format!("/members/{}", team.user_id(&team.admin));
  let role = new_role.map(|role| json!({ "role": role }));
  let method = if role.is_some() { "PUT" } else { "DELETE" };
  let moved = org.send(Caller::Owner, method, &seat, role.as_ref());
  moved.expect_status(200);
  assert_eq!(team.admin.send("GET", &route, None).status, sees);
  let new = team.admin.send("POST", &route, Some(&waffles()));
  assert_eq!(new.status, makes);
  if makes == 201 {
    let deleted = alert_route(id_of(&new.json()));
    let deleted = team.admin.send("DELETE", &deleted, None);
    assert_eq!(deleted.status, 200);
  }

  let changed = team.admin.change_alert(id, &json!({ "enabled": false }));
  if new_role.is_none() {
    assert_eq!(changed.status, 403);
    assert_eq!(team.owner.read(&route), json!([made]));
    let deleted = team.admin.send("DELETE", &alert_route(id), None);
    assert_eq!(deleted.status, 403);
    assert_eq!(team.owner.read(&route), json!([made]));
    return;
  }
  assert_eq!(changed.status, 200);
  assert_eq!(team.owner.read(&route)[0]["enabled"], false);

  let deleted = team.admin.send("DELETE", &alert_route(id), None);
  assert_eq!(deleted.status, 200);
  assert_eq!(team.owner.read(&route), json!([]));
}

/// Someone let in to one pigeon makes and sees its alerts, and nothing of its flock's. The pigeon
/// is one person's, because access to an organization's is not granted.
#[rstest]
fn a_guest_of_a_pigeon_makes_alerts_for_it_alone(
  #[from(timed)] _timed: Timed,
  #[from(new_customer)] owner: Customer,
  #[from(new_customer)] guest: Customer,
) {
  let flock = owner.new_flock("Porch lights");
  let [pigeon, neighbour] = [(); 2].map(|()| new_pigeon_for(&owner, &flock, "Porch light", None));
  let granted = owner.grant(&pigeon, &guest.account_id(), "member");
  granted.expect_status(200);

  // First, because a free account has room for one alert and refuses the next with a 403 as well.
  for route in [flock_alerts(&flock), neighbour.route("/alerts")] {
    assert_eq!(guest.send("GET", &route, None).status, 403);
    let new = guest.send("POST", &route, Some(&waffles()));
    assert_eq!(new.status, 403);
  }

  let made = guest.new_alert(&pigeon.route("/alerts"), &waffles());

  assert_eq!(guest.read(&pigeon.route("/alerts")), json!([made]));
  assert_eq!(guest.read(&pigeon.route("/alerts/state")), json!([]));
  assert_eq!(alerts_around(&flock), 1);
}

/// Managing the organization gives no right to what its members keep to themselves.
#[rstest]
fn a_manager_does_not_reach_a_members_personal_alerts(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  // The one alert the member has without a plan. No other test makes one for them.
  let pigeon = new_pigeon(&team.member);
  let route = pigeon.route("/alerts");
  let made = team.member.new_alert(&route, &waffles());

  for caller in [Caller::Owner, Caller::Admin] {
    for route in [route.clone(), format!("{route}/state")] {
      assert_eq!(team.send(caller, "GET", &route, None).status, 403);
    }
    let new = team.send(caller, "POST", &route, Some(&waffles()));
    assert_eq!(new.status, 403);
  }
  assert_eq!(team.member.read(&route), json!([made]));
}

/// The document does not say whether such an alert is forbidden or not found.
#[rstest]
fn what_does_not_exist_has_no_alerts(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let change = json!({ "enabled": false });

  let changed = owner.change_alert(NO_ALERT, &change).status;
  let deleted = owner.send("DELETE", &alert_route(NO_ALERT), None).status;
  let route = flock_alerts(NO_FLOCK);
  let listed = owner.send("GET", &route, None).status;
  let states = owner.send("GET", &format!("{route}/state"), None).status;
  let new = owner.send("POST", &route, Some(&waffles())).status;

  for status in [changed, deleted, listed, states, new] {
    assert!(matches!(status, 403 | 404), "it is answered {status}");
  }
  assert_eq!(alerts_around(NO_FLOCK), 0);
}

/// A flock of the organization and a pigeon in it.
fn home(team: &Team) -> (String, Pigeon) {
  let flock = team.new_flock("Porch lights");
  let pigeon = team.new_pigeon(&flock);
  (flock, pigeon)
}

/// A new alert whose name can be looked for.
fn waffles() -> Value {
  let mut body = alert(&too_hot());
  body["name"] = json!(NAME);
  body
}
