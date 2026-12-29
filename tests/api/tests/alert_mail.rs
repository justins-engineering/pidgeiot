//! Who an alert that names no recipient mails.

use rstest::rstest;
use serde_json::json;
use support::{Answer, Org, Person, Pigeon, mailed};
use uuid::Uuid;

/// Asks for an alert to `to` on the reading `key` of `flock`'s pigeons.
fn ask_for_alert(manager: &Person, flock: &str, key: &str, to: &[&str]) -> Answer {
  manager.call(
    "POST",
    &format!("/flocks/{flock}/alerts"),
    Some(json!({
      "name": "Too hot",
      "condition":
        { "Threshold": { "key": key, "comparator": "Gt", "value": 30.0, "hold_secs": 0 } },
      "channel": { "Email": { "to": to } },
    })),
  )
}

/// A reading's key no other test uses. The mail's subject carries it.
fn new_key() -> String {
  format!("temp-{}", Uuid::new_v4().simple())
}

/// Makes an alert with no recipient on `flock`, has `pigeon` trip it, and returns the reading's
/// key.
fn trip_unnamed_alert(manager: &Person, flock: &str, pigeon: &Pigeon) -> String {
  let key = new_key();
  ask_for_alert(manager, flock, &key, &[]).ok();
  pigeon.report(json!({ key.as_str(): "31" })).ok();
  key
}

#[rstest]
#[case::removed(None)]
#[case::no_longer_an_owner(Some("admin"))]
fn an_organizations_unnamed_alert_mails_its_owners_not_who_made_the_flock(
  #[case] makers_role: Option<&str>,
) {
  let maker = Person::new("maker");
  let first = Person::new("first");
  let second = Person::new("second");
  let member = Person::new("member");
  let org = Org::new(&maker);
  let flock = org.new_flock(&maker);
  let pigeon = maker.new_pigeon(&flock);
  org.set_role(&first, "owner");
  org.set_role(&second, "owner");
  org.set_role(&member, "member");
  match makers_role {
    Some(role) => org.set_role(&maker, role),
    None => org.remove(&first, &maker),
  }

  let alert = trip_unnamed_alert(&first, &flock, &pigeon);

  let mut owners = vec![first.email, second.email];
  owners.sort();
  assert_eq!(mailed(&alert, owners.len()), owners);
}

#[test]
fn a_personal_flocks_unnamed_alert_mails_its_owner() {
  let owner = Person::new("alone");
  let flock = owner.new_flock();
  let pigeon = owner.new_pigeon(&flock);
  let alert = trip_unnamed_alert(&owner, &flock, &pigeon);
  assert_eq!(mailed(&alert, 1), [owner.email]);
}

#[test]
fn an_alert_that_names_someone_removed_since_mails_the_owners() {
  let maker = Person::new("maker");
  let owner = Person::new("owner");
  let org = Org::new(&maker);
  let flock = org.new_flock(&maker);
  let pigeon = maker.new_pigeon(&flock);
  org.set_role(&owner, "owner");
  let key = new_key();
  ask_for_alert(&owner, &flock, &key, &[&maker.email]).ok();
  org.remove(&owner, &maker);

  pigeon.report(json!({ key.as_str(): "31" })).ok();

  assert_eq!(mailed(&key, 1), [owner.email]);
}

#[test]
fn someone_removed_from_the_organization_cannot_be_named_on_its_alerts() {
  let maker = Person::new("maker");
  let owner = Person::new("owner");
  let org = Org::new(&maker);
  let flock = org.new_flock(&maker);
  org.set_role(&owner, "owner");
  org.remove(&owner, &maker);

  let answer = ask_for_alert(&owner, &flock, &new_key(), &[&maker.email]);

  assert_eq!(answer.status, 400, "{}", answer.body);
}
