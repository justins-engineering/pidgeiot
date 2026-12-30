//! Who gets an alert's mail when it names nobody, or nobody who is still in the organization.
//!
//! A mail is looked for by its pigeon, because the shared people get mail of other tests as well.

use rstest::rstest;
use serde_json::{Value, json};
use support::alerts::{alert, alerts_around, flock_alerts, mail_to, stored_alert, too_hot};
use support::firmware::{id_of, new_pigeon_for};
use support::flocks::{Team, shared_team};
use support::orgs::all_mail_to;
use support::timing::{now, wait_until};
use support::{Customer, Pigeon, Timed, new_customer, timed};

/// The maker makes the alert too, and is an owner until then.
#[rstest]
#[case::who_was_removed(None)]
#[case::who_is_an_admin_now(Some("admin"))]
fn an_unnamed_alert_mails_every_owner_and_not_whoever_made_the_flock(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[from(new_customer)] admin: Customer,
  #[case] new_role: Option<&str>,
) {
  let (maker, second_owner) = (&team.admin, &team.member);
  // The address it is watched by is a plain member's.
  let watched = team.watched();
  watched.org.let_in(maker, "owner");
  watched.org.let_in(second_owner, "owner");
  watched.org.let_in(&admin, "admin");
  let flock = maker.new_flock("Harbour street");
  maker.transfer(&flock, &watched.org.id).expect_status(200);
  let pigeon = new_pigeon_for(maker, &flock, "Cellar door", None);
  maker.new_alert(&flock_alerts(&flock), &alert(&hot()));
  match new_role {
    Some(role) => watched.org.give_role(maker, role),
    None => watched.org.remove(maker),
  }

  watched.report_from(&pigeon, &[too_hot_now()]);
  watched.settle();

  let owners = [&team.owner.email, &second_owner.email];
  wait_until("each owner is mailed", || {
    owners.iter().all(|owner| mails_about(&pigeon, owner) > 0)
  });
  let others = [&maker.email, &admin.email, &watched.address];
  let mailed = |address: &String| mails_about(&pigeon, address);
  assert_eq!(owners.map(mailed), [1, 1], "the owners");
  assert_eq!(others.map(mailed), [0, 0, 0], "maker, admin and member");
}

#[rstest]
fn an_alert_whose_people_have_left_mails_the_owners(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let (admin, second_owner) = (&team.admin, &team.member);
  let watched = team.watched();
  watched.org.let_in(second_owner, "owner");
  watched.org.let_in(admin, "admin");
  let mut body = alert(&hot());
  body["channel"] = mail_to(&[&admin.email]);
  team
    .owner
    .new_alert(&watched.pigeon.route("/alerts"), &body);
  watched.org.remove(admin);

  watched.report(&[too_hot_now()]);

  let owners = [&team.owner.email, &second_owner.email];
  wait_until("each owner is mailed", || {
    let mut owners = owners.iter();
    owners.all(|owner| mails_about(&watched.pigeon, owner) > 0)
  });
  let mailed = |address: &String| mails_about(&watched.pigeon, address);
  assert_eq!(owners.map(mailed), [1, 1], "the owners");
  let others = [&admin.email, &watched.address];
  assert_eq!(others.map(mailed), [0, 0], "who left, and a member");
}

/// Not even whoever made the flock, whose address was a good one until then.
#[rstest]
#[case::a_new_alert_of_the_flock(Asked::OfTheFlock)]
#[case::a_new_alert_of_a_pigeon(Asked::OfThePigeon)]
#[case::a_change_of_an_alert(Asked::ToChange)]
fn someone_who_left_cannot_be_named_on_an_alert(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] asked: Asked,
) {
  let (owner, maker) = (&team.owner, &team.admin);
  let org = team.new_org_of_the_owner();
  org.let_in(maker, "admin");
  let flock = maker.new_flock("Harbour street");
  maker.transfer(&flock, &org.id).expect_status(200);
  let pigeon = new_pigeon_for(maker, &flock, "Cellar door", None);
  let made = owner.new_alert(&flock_alerts(&flock), &alert(&too_hot()));
  let id = id_of(&made);
  let name = |address: &str| {
    let mut body = alert(&too_hot());
    body["channel"] = mail_to(&[address]);
    match asked {
      Asked::OfTheFlock => owner.send("POST", &flock_alerts(&flock), Some(&body)),
      Asked::OfThePigeon => owner.send("POST", &pigeon.route("/alerts"), Some(&body)),
      Asked::ToChange => owner.change_alert(id, &json!({ "channel": body["channel"] })),
    }
  };
  let good = if asked == Asked::ToChange { 200 } else { 201 };
  assert_eq!(name(&maker.email).status, good);
  org.remove(maker);
  let kept = || (alerts_around(&flock), stored_alert(id));
  let before = kept();

  let refused = name(&maker.email);

  assert_eq!(refused.status, 400);
  assert_eq!(kept(), before);
  // The same request is a good one with the address of someone who is still there.
  assert_eq!(name(&owner.email).status, good);
}

/// Whatever organization its owner is in, and whoever else owns that.
#[rstest]
fn a_personal_flocks_unnamed_alert_mails_its_owner(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  new_customer: Customer,
) {
  let watched = team.watched();
  watched.org.let_in(&new_customer, "owner");
  let flock = new_customer.new_flock("Harbour street");
  let pigeon = new_pigeon_for(&new_customer, &flock, "Cellar door", None);
  new_customer.new_alert(&flock_alerts(&flock), &alert(&hot()));

  let sent = pigeon.send("POST", "/telemetry", Some(&json!({ "temp": "31" })));
  sent.expect_status(202);
  watched.settle();

  wait_until("the flock's owner is mailed", || {
    mails_about(&pigeon, &new_customer.email) > 0
  });
  let everyone = [&new_customer.email, &team.owner.email, &watched.address];
  let mailed = everyone.map(|address| mails_about(&pigeon, address));
  assert_eq!(mailed, [1, 0, 0], "the flock's owner, then the colleagues");
}

/// What names the address.
#[derive(Clone, Copy, PartialEq)]
enum Asked {
  OfTheFlock,
  OfThePigeon,
  ToChange,
}

/// How many mails about this pigeon went to an address. Each links to the pigeon's own page.
fn mails_about(pigeon: &Pigeon, address: &str) -> usize {
  let mails = all_mail_to(address);
  let about = mails.iter().filter(|mail| mail.text.contains(&pigeon.id));
  about.count()
}

fn too_hot_now() -> (i64, Value) {
  (now(), json!({ "temp": "31" }))
}

/// Above 30, on the first reading that is.
fn hot() -> Value {
  json!({ "Threshold": { "key": "temp", "comparator": "Gt", "value": 30.0, "hold_secs": 0 } })
}
