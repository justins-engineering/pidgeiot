//! Whom an alert mails once the people it names have left, whose alert a personal flock's is, and
//! what a viewer's list holds where the addresses stand.

use rstest::rstest;
use serde_json::json;
use support::alerts::{alert, alert_route, flock_alerts, mail_to, stored_alert, too_hot};
use support::firmware::id_of;
use support::flocks::{Team, shared_team};
use support::orgs::all_mail_to;
use support::roles::{Roles, shared_roles};
use support::timing::{now, wait_until};
use support::{Customer, Pigeon, Timed, new_customer, timed};

/// An organization of its own, because someone is removed from it. A mail is looked for by its
/// pigeon, because the shared people get mail of other tests as well.
#[rstest]
fn a_flocks_alert_that_names_only_someone_removed_mails_the_owners(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let (admin, second_owner) = (&team.admin, &team.member);
  let watched = team.watched();
  watched.org.let_in(second_owner, "owner");
  watched.org.let_in(admin, "admin");
  let at_once = json!({ "key": "temp", "comparator": "Gt", "value": 30.0, "hold_secs": 0 });
  let mut body = alert(&json!({ "Threshold": at_once }));
  body["channel"] = mail_to(&[&admin.email]);
  team.owner.new_alert(&flock_alerts(&watched.flock), &body);
  watched.org.remove(admin);

  watched.report(&[(now(), json!({ "temp": "31" }))]);

  let mailed = |address: &String| mails_about(&watched.pigeon, address);
  let owners = [&team.owner.email, &second_owner.email];
  wait_until("each owner is mailed", || {
    owners.iter().all(|owner| mailed(owner) > 0)
  });
  assert_eq!(owners.map(mailed), [1, 1], "the owners");
  let others = [&admin.email, &watched.address];
  assert_eq!(others.map(mailed), [0, 0], "who was removed, and a member");
}

/// Not even someone who runs an organization, which the flock is not in.
#[rstest]
fn nobody_else_deletes_the_alert_of_a_personal_flock(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[from(new_customer)] maker: Customer,
) {
  let route = flock_alerts(&maker.new_flock("Porch lights"));
  let made = maker.new_alert(&route, &alert(&too_hot()));
  let id = id_of(&made);
  let before = stored_alert(id);
  assert!(before.is_some(), "the alert is stored");

  let refused = team.admin.send("DELETE", &alert_route(id), None);

  assert_eq!(refused.status, 403);
  assert_eq!(stored_alert(id), before);

  let deleted = maker.send("DELETE", &alert_route(id), None);
  assert_eq!(deleted.status, 200);
  assert_eq!(stored_alert(id), None);
  assert_eq!(maker.read(&route), json!([]));
}

/// The document does not say what stands in the addresses' place, so the list may hold anything
/// that is no address.
#[rstest]
fn a_viewers_list_names_no_address_and_keeps_its_shape(
  #[from(timed)] _timed: Timed,
  #[from(shared_roles)] roles: &Roles,
) {
  let team = roles.org.team;
  let flock = roles.org.new_flock("Porch lights");
  let mut body = alert(&too_hot());
  body["channel"] = mail_to(&[&team.owner.email]);

  for route in [
    flock_alerts(&flock),
    team.new_pigeon(&flock).route("/alerts"),
  ] {
    let made = team.owner.new_alert(&route, &body);

    let to_a_member = team.member.read(&route);
    let shown = roles.viewer.read(&route);

    let named = mail_to(&[&team.owner.email]);
    assert_eq!(to_a_member[0]["channel"], named, "{route}");
    assert_eq!(shown.as_array().map(Vec::len), Some(1), "{route}");
    assert_eq!(shown[0]["id"], made["id"], "{route}");
    let channel = &shown[0]["channel"];
    let to = &channel["Email"]["to"];
    assert!(to.is_array(), "{route} gives the channel as {channel}");
    assert_eq!(channel, &json!({ "Email": { "to": to } }), "{route}");
    assert!(!shown.to_string().contains('@'), "{route} shows an address");
  }
}

/// How many mails about this pigeon went to an address. Each links to the pigeon's own page.
fn mails_about(pigeon: &Pigeon, address: &str) -> usize {
  let mails = all_mail_to(address);
  let about = mails.iter().filter(|mail| mail.text.contains(&pigeon.id));
  about.count()
}
