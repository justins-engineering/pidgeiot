//! Whom an alert may be mailed to: only an address the account already has something to do with.

use rstest::rstest;
use serde_json::{Value, json};
use support::alerts::{alert, alerts_around, flock_alerts, mail_to, too_hot};
use support::device::new_pigeon_in;
use support::firmware::id_of;
use support::flocks::{Team, shared_team};
use support::{Customer, Timed, new_customer, timed};

/// In an organization's flock, anyone in the organization. Each is asked for by someone else, so
/// that it is not their own address that is taken.
#[rstest]
fn an_organizations_alert_may_go_to_anyone_in_it(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[values(true, false)] for_a_flock: bool,
) {
  let flock = team.new_flock("Porch lights");
  let route = if for_a_flock {
    flock_alerts(&flock)
  } else {
    team.new_pigeon(&flock).route("/alerts")
  };
  let pairs = [
    (&team.owner, &team.admin),
    (&team.owner, &team.member),
    (&team.admin, &team.owner),
  ];

  for (sender, recipient) in pairs {
    let mut body = alert(&too_hot());
    body["channel"] = mail_to(&[&recipient.email]);
    let made = sender.new_alert(&route, &body);
    assert_eq!(made["channel"], mail_to(&[&recipient.email]));

    let everyone = mail_to(&[&team.owner.email, &team.admin.email, &team.member.email]);
    let change = json!({ "channel": everyone });
    let changed = sender.change_alert(id_of(&made), &change);
    assert_eq!(changed.status, 200);
    assert_eq!(sender.read(&route)[0]["channel"], everyone);
  }
}

/// One address that is not allowed refuses the whole request, the good one with it.
#[rstest]
#[case::another_customer("STRANGER", false)]
#[case::another_customer_after_a_good_one("STRANGER", true)]
#[case::nobodys("nobody@example.com", true)]
#[case::no_address("not an address", true)]
#[case::two_in_one("OWNER,STRANGER", false)]
fn an_alert_goes_to_nobody_else(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[values(true, false)] for_a_flock: bool,
  #[case] address: &str,
  #[case] after_a_good_one: bool,
) {
  let flock = team.new_flock("Porch lights");
  let route = if for_a_flock {
    flock_alerts(&flock)
  } else {
    team.new_pigeon(&flock).route("/alerts")
  };
  let address = address
    .replace("STRANGER", &team.stranger.email)
    .replace("OWNER", &team.owner.email);
  let mut to = vec![address.as_str()];
  if after_a_good_one {
    to.insert(0, &team.owner.email);
  }
  let mut body = alert(&too_hot());
  body["channel"] = mail_to(&to);

  let refused = team.owner.send("POST", &route, Some(&body));

  assert_eq!(refused.status, 400);
  assert_eq!(alerts_around(&flock), 0);
}

/// A flock of someone's own has nothing to do with the organization they are in.
#[rstest]
fn a_personal_alert_goes_to_its_owner_and_not_to_a_colleague(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  // The one alert the admin has without a plan. No other test makes one for them.
  let flock = team.admin.new_flock("Porch lights");
  let route = flock_alerts(&flock);
  let mut body = alert(&too_hot());

  body["channel"] = mail_to(&[&team.owner.email]);
  let refused = team.admin.send("POST", &route, Some(&body));
  assert_eq!(refused.status, 400);
  assert_eq!(alerts_around(&flock), 0);

  body["channel"] = mail_to(&[&team.admin.email]);
  team.admin.new_alert(&route, &body);
  assert_eq!(alerts_around(&flock), 1);
}

/// Someone let in to one pigeon may have its alert mailed to whoever owns the flock, but to nobody
/// they please.
#[rstest]
fn a_guest_may_name_the_flocks_owner(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[from(new_customer)] owner: Customer,
) {
  let flock = owner.new_flock("Porch lights");
  let pigeon = new_pigeon_in(&owner, &flock, "Https");
  // The shared stranger has nothing to do with this owner, and this alert is not on their account.
  let guest = &team.stranger;
  let granted = owner.grant(&pigeon, &guest.account_id(), "member");
  granted.expect_status(200);
  let route = pigeon.route("/alerts");
  let mut body = alert(&too_hot());

  body["channel"] = mail_to(&[&owner.email, &team.member.email]);
  let refused = guest.send("POST", &route, Some(&body));
  assert_eq!(refused.status, 400);
  assert_eq!(alerts_around(&flock), 0);

  body["channel"] = mail_to(&[&owner.email]);
  guest.new_alert(&route, &body);
  assert_eq!(owner.read(&route)[0]["channel"], mail_to(&[&owner.email]));
}

#[rstest]
#[case::capitals_and_twice(json!(["CAPITALS", "OWNER", "ADMIN"]), json!(["OWNER", "ADMIN"]))]
#[case::nothing(json!(null), json!([]))]
#[case::one_without_a_list(json!("ADMIN"), json!(["ADMIN"]))]
fn addresses_are_kept_as_one_plain_list(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] sent: Value,
  #[case] kept: Value,
) {
  let named = |list: Value| -> Value {
    let list = list
      .to_string()
      .replace("CAPITALS", &team.owner.email.to_uppercase())
      .replace("OWNER", &team.owner.email)
      .replace("ADMIN", &team.admin.email);
    serde_json::from_str(&list).expect("an address needs no escape")
  };
  let route = flock_alerts(&team.new_flock("Porch lights"));
  let channel = json!({ "Email": { "to": named(sent) } });
  let mut body = alert(&too_hot());
  let plain = team.owner.new_alert(&route, &body);

  body["channel"] = channel.clone();
  team.owner.new_alert(&route, &body);
  let change = json!({ "channel": channel });
  let changed = team.owner.change_alert(id_of(&plain), &change);

  assert_eq!(changed.status, 200);
  let listed = team.owner.read(&route);
  let expected = json!({ "Email": { "to": named(kept) } });
  assert_eq!(
    [&listed[0]["channel"], &listed[1]["channel"]],
    [&expected, &expected]
  );
}
