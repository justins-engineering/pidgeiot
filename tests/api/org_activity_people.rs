//! What an organization's activity record says of its owner's everyday changes, and of an invited
//! address after seven days, `GET /orgs/:org_id/activity`.

use rstest::rstest;
use serde_json::{Value, json};
use support::activity::age_entries;
use support::alerts::{alert, flock_alerts, too_hot};
use support::dashboards::{id_in, layout};
use support::firmware::new_pigeon_for;
use support::flocks::{Caller, Team, shared_team};
use support::{Timed, timed};

#[rstest]
fn what_an_owner_changes_every_day_names_the_owner(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let owner = &team.owner;
  let flock = org.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &flock, "Alder", None);
  let noted = org.newest_entry();

  let renamed = owner.send("PUT", &pigeon.route(""), Some(&json!({ "name": "Birch" })));
  renamed.expect_status(200);
  let suspended = json!({ "suspended": true });
  let suspended = owner.send("PUT", &pigeon.route("/suspension"), Some(&suspended));
  suspended.expect_status(200);
  owner.new_alert(&flock_alerts(&flock), &alert(&too_hot()));
  owner.new_dashboard("Depot 3", Some(&org.id), &layout(&[]));

  let entries = org.entries_after(noted.as_deref(), 4);
  let [dashboard, alert, suspension, rename] = &entries[..] else {
    panic!("{} entries for four changes", entries.len());
  };
  let account = team.user_id(owner);
  for (what, entry, id) in [
    ("the new name", rename, Some(&pigeon.id)),
    ("the suspension", suspension, Some(&pigeon.id)),
    ("the alert", alert, None),
    ("the dashboard", dashboard, None),
  ] {
    assert_eq!(entry["user_id"], account, "who made {what}");
    assert_eq!(entry["email"], owner.email, "the address at {what}");
    assert_eq!(entry["went_through"], true, "{what} was made");
    assert_eq!(entry["subject_id"], json!(id), "what {what} was done to");
  }
  // Whether a rename gives the old or the new name is not said.
  let names = [suspension, alert, dashboard].map(|entry| &entry["subject"]);
  assert_eq!(names, ["Birch", "Too hot", "Depot 3"]);
}

/// The invite went to another address than the one of the person who joined with it.
#[rstest]
fn an_invited_address_is_gone_after_seven_days_from_the_joining_too(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let (owner, member) = (&team.owner, &team.member);
  let noted = org.newest_entry();
  let address = format!("newcomer-{}@example.com", org.id);
  let invite = org.invite(&address, "viewer");
  member.accept(&invite.token).expect_status(201);
  org.new_flock("Porch lights");
  let entries = org.entries_after(noted.as_deref(), 3);
  let ids: Vec<_> = entries.iter().map(id_in).collect();
  assert_eq!(ids.len(), 3, "the invite, the joining and the flock");
  // The same three entries at that age, and the whole answer.
  let at_the_age = |age| {
    age_entries(&ids, age);
    let reply = org.send(Caller::Owner, "GET", "/activity", None);
    let reply = reply.expect_status(200);
    let page = reply.json();
    let entries = [0, 1, 2].map(|place| {
      let mut entries = page["entries"].as_array().into_iter().flatten();
      let entry = entries.find(|entry| entry["id"] == ids[place]);
      entry.expect("the entry is still there").clone()
    });
    (entries, reply.text)
  };

  let (younger, _) = at_the_age("6 days 23 hours");
  let (older, answer) = at_the_age("7 days 1 minute");

  let [owners, members] = [owner, member].map(|one| (team.user_id(one), &one.email));
  for (age, [flock, joining, invited]) in [("before", &younger), ("after", &older)] {
    for (what, entry, (account, email)) in [
      ("the invite", invited, &owners),
      ("the joining", joining, &members),
      ("the flock", flock, &owners),
    ] {
      assert_eq!(entry["user_id"], *account, "who made {what}, {age}");
      assert_eq!(entry["email"], **email, "the address at {what}, {age}");
      assert_eq!(entry["went_through"], true, "{what} was made, {age}");
    }
    assert_eq!(flock["subject"], "Porch lights", "the flock's name, {age}");
  }
  // What the entry of the joining names is not said.
  assert_eq!(younger[2]["subject"], address, "before the seven days");
  assert_eq!(older[2]["subject"], Value::Null, "after the seven days");
  assert!(!answer.contains(&address), "the address is still told");
}
