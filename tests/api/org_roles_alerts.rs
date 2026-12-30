//! An organization's alerts belong to the organization: whoever works there changes them, and
//! whoever left does not. A personal alert is its maker's alone.
//!
//! Whether a viewer is refused a change is not tested: the document's table says so, and its part
//! on alerts gives a change to anyone in the organization.

use rstest::rstest;
use serde_json::{Value, json};
use support::alerts::{alert, alert_route, flock_alerts, mail_to, stored_alert, too_hot};
use support::firmware::id_of;
use support::flocks::{Caller, Team, shared_team};
use support::roles::{Roles, shared_roles};
use support::timing::wait_until;
use support::{Customer, Timed, new_customer, new_pigeon, timed};

#[rstest]
fn a_member_makes_an_alert_for_the_organizations_flock(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let route = flock_alerts(&flock);

  let made = team.member.send("POST", &route, Some(&alert(&too_hot())));

  let made = made.expect_status(201).json();
  assert_eq!(made["scope"], json!({ "Flock": flock }));
  assert_eq!(made["user_id"], team.user_id(&team.member));
  for reader in [&team.owner, &team.admin] {
    assert_eq!(reader.read(&route), json!([made]));
  }
}

/// A stranger sends the same first and is refused.
#[rstest]
#[case::a_member_and_the_owners(Caller::Member, Caller::Owner)]
#[case::a_member_and_an_admins(Caller::Member, Caller::Admin)]
#[case::an_admin_and_the_owners(Caller::Admin, Caller::Owner)]
#[case::the_owner_and_a_members(Caller::Owner, Caller::Member)]
fn whoever_works_in_the_organization_changes_the_alerts_of_others(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] caller: Caller,
  #[case] maker: Caller,
  #[values(true, false)] for_a_flock: bool,
) {
  let flock = team.new_flock("Porch lights");
  let route = if for_a_flock {
    flock_alerts(&flock)
  } else {
    team.new_pigeon(&flock).route("/alerts")
  };
  let maker = team.customer(maker).expect("the maker is signed in");
  let made = maker.new_alert(&route, &alert(&too_hot()));
  let id = id_of(&made);
  let change = json!({ "name": "Far too hot", "enabled": false });
  let before = stored_alert(id);

  assert_eq!(refusals(&team.stranger, id, &change), [403, 403]);
  assert_eq!(stored_alert(id), before);

  let changed = team.send(caller, "PUT", &alert_route(id), Some(&change));
  assert_eq!(changed.status, 200);
  let mut expected = made.clone();
  expected["updated_at"].take();
  expected["name"] = json!("Far too hot");
  expected["enabled"] = json!(false);
  assert_eq!(but_for_its_time(&team.owner.read(&route)), [expected]);

  let deleted = team.send(caller, "DELETE", &alert_route(id), None);
  assert_eq!(deleted.status, 200);
  assert_eq!(team.owner.read(&route), json!([]));
}

/// An organization of its own, because people leave it: the member is removed and the admin goes.
#[rstest]
fn whoever_left_no_longer_touches_their_alerts(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org();
  let pigeon = org.new_pigeon_by(&team.owner);
  let flock = team.owner.read(&pigeon.route(""))["flock_id"].clone();
  let flock = flock.as_str().expect("a pigeon is in a flock");
  let routes = [flock_alerts(flock), pigeon.route("/alerts")];
  let left = [&team.member, &team.admin].map(|maker| {
    let made = routes.each_ref().map(|route| {
      let made = maker.new_alert(route, &alert(&too_hot()));
      id_of(&made).to_owned()
    });
    (maker, made)
  });

  org.remove(&team.member);
  let seat = format!("/members/{}", team.user_id(&team.admin));
  let leaving = org.send(Caller::Admin, "DELETE", &seat, None);
  leaving.expect_status(200);
  wait_until("the admin is out", || {
    org.send(Caller::Admin, "GET", "", None).status == 403
  });

  let change = json!({ "enabled": false });
  for (maker, made) in &left {
    for id in made {
      let before = stored_alert(id);
      assert_eq!(refusals(maker, id, &change), [403, 403]);
      assert_eq!(stored_alert(id), before);
      assert_eq!(team.owner.change_alert(id, &change).status, 200);
    }
  }
  for route in &routes {
    let alerts = team.owner.read(route);
    let enabled = alerts.as_array().into_iter().flatten();
    let enabled: Vec<_> = enabled.map(|one| one["enabled"].clone()).collect();
    assert_eq!(enabled, [false, false]);
  }
}

/// Neither role on the pigeon's access list gives a right to an alert someone else made, and nor
/// does owning the pigeon and its flock.
#[rstest]
fn a_personal_alert_is_its_makers_alone(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[from(new_customer)] owner: Customer,
) {
  let pigeon = new_pigeon(&owner);
  let route = pigeon.route("/alerts");
  let made = owner.new_alert(&route, &alert(&too_hot()));
  let id = id_of(&made);
  let change = json!({ "enabled": false });
  let before = stored_alert(id);

  for (friend, role) in [(&team.stranger, "member"), (&team.member, "owner")] {
    let granted = owner.grant(&pigeon, &friend.account_id(), role);
    granted.expect_status(200);
    assert_eq!(friend.read(&route), json!([made]), "as {role}");
    assert_eq!(refusals(friend, id, &change), [403, 403], "as {role}");
    assert_eq!(stored_alert(id), before, "as {role}");
  }

  assert_eq!(owner.change_alert(id, &change).status, 200);
  let deleted = owner.send("DELETE", &alert_route(id), None);
  assert_eq!(deleted.status, 200);
  assert_eq!(owner.read(&route), json!([]));

  // Only now, because the owner has room for one alert without a plan.
  let friend = &team.stranger;
  let made = friend.new_alert(&route, &alert(&too_hot()));
  let id = id_of(&made);
  let before = stored_alert(id);
  assert_eq!(refusals(&owner, id, &change), [403, 403], "as the owner");
  assert_eq!(stored_alert(id), before, "as the owner");

  assert_eq!(friend.change_alert(id, &change).status, 200);
  assert_eq!(owner.read(&route)[0]["enabled"], false);
  let deleted = friend.send("DELETE", &alert_route(id), None);
  assert_eq!(deleted.status, 200);
  assert_eq!(owner.read(&route), json!([]));
}

/// The viewer still gets the alert itself.
#[rstest]
fn a_viewer_is_shown_no_address(
  #[from(timed)] _timed: Timed,
  #[from(shared_roles)] roles: &Roles,
  #[values(true, false)] for_a_flock: bool,
) {
  let team = roles.org.team;
  let flock = roles.org.new_flock("Porch lights");
  let route = if for_a_flock {
    flock_alerts(&flock)
  } else {
    team.new_pigeon(&flock).route("/alerts")
  };
  let everyone = [&team.owner, &team.admin, &team.member, &roles.viewer];
  let everyone = everyone.map(|person| person.email.as_str());
  let mut body = alert(&too_hot());
  body["channel"] = mail_to(&everyone);
  let made = team.owner.new_alert(&route, &body);

  let to_a_member = team.member.read(&route);
  let to_the_viewer = roles.viewer.send("GET", &route, None).expect_status(200);

  assert_eq!(to_a_member[0]["channel"], mail_to(&everyone));
  let shown = to_the_viewer.json();
  assert_eq!(shown.as_array().map(Vec::len), Some(1));
  for part in ["id", "name", "condition"] {
    assert_eq!(shown[0][part], made[part], "{part}");
  }
  let text = to_the_viewer.text.to_lowercase();
  let seen = everyone.map(|address| text.contains(address));
  assert_eq!(seen, [false; 4], "whose address is in the answer");
}

/// What someone is answered who asks to change an alert and to delete it.
fn refusals(customer: &Customer, id: &str, change: &Value) -> [u16; 2] {
  let changed = customer.change_alert(id, change);
  let deleted = customer.send("DELETE", &alert_route(id), None);
  [changed.status, deleted.status]
}

/// The alerts of a list without the time of their last change.
fn but_for_its_time(alerts: &Value) -> Vec<Value> {
  let alerts = alerts.as_array().into_iter().flatten().cloned();
  let without = alerts.map(|mut one| {
    one["updated_at"].take();
    one
  });
  without.collect()
}
