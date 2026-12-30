//! The organization's dashboards by role: a member makes, changes and deletes them like a manager,
//! and a viewer reads them and changes a copy.

use rstest::rstest;
use serde_json::{Value, json};
use support::dashboards::{
  assert_refused, dashboard, dashboards_named, id_in, layout, note, stored_dashboard,
};
use support::flocks::{Team, shared_team};
use support::roles::{Roles, shared_roles};
use support::{Customer, Timed, timed};

/// Whether the member made it or the owner did. The admin and the viewer read each change.
#[rstest]
#[case::their_own(true)]
#[case::the_owners(false)]
fn a_member_changes_and_deletes_a_shared_dashboard(
  #[from(timed)] _timed: Timed,
  #[from(shared_roles)] roles: &Roles,
  #[case] own: bool,
) {
  let team = roles.org.team;
  let member = &team.member;
  let maker = if own { member } else { &team.owner };
  let readers = [&team.admin, &roles.viewer];
  let shown = |reader: &Customer, id: &str| {
    let read = reader.read(&dashboard(id));
    json!([read["name"], read["layout"]])
  };
  let first = layout(&[note("w1", "Call Sam at ext 412.")]);

  let made = maker.new_dashboard("Depot 3", Some(&roles.org.id), &first);
  let id = id_in(&made);
  assert_eq!(made["org_id"], roles.org.id);
  assert_eq!(made["user_id"], Value::Null);
  assert_eq!(made["created_by"], team.user_id(maker));
  assert_eq!(member.read(&dashboard(id))["can_edit"], true);
  let listed = member.listed_dashboard(id).expect("it is listed");
  assert_eq!(listed["can_edit"], true);
  for reader in readers {
    assert_eq!(shown(reader, id), json!(["Depot 3", first]));
  }

  let second = layout(&[note("w1", "Call Kim at ext 413."), note("w2", "Closed.")]);
  let revision = made["revision"].as_i64().expect("a revision");
  let saved = member.save_dashboard(id, "Depot 4", &second, revision);
  assert_eq!(saved.status, 200);
  for reader in readers {
    assert_eq!(shown(reader, id), json!(["Depot 4", second]));
  }

  let deleted = member.send("DELETE", &dashboard(id), None);
  assert_eq!(deleted.status, 204);
  assert_eq!(stored_dashboard(id), None);
  for reader in readers {
    assert_eq!(reader.send("GET", &dashboard(id), None).status, 404);
    assert_eq!(reader.listed_dashboard(id), None);
  }
}

#[rstest]
fn a_viewer_reads_a_shared_dashboard_and_changes_nothing(
  #[from(timed)] _timed: Timed,
  #[from(shared_roles)] roles: &Roles,
) {
  let owner = &roles.org.team.owner;
  let viewer = &roles.viewer;
  let page = layout(&[note("w1", "Call Sam at ext 412.")]);
  let made = owner.new_dashboard("Depot 3", Some(&roles.org.id), &page);
  let id = id_in(&made);
  let before = stored_dashboard(id);

  let mut expected = made.clone();
  expected["can_edit"] = json!(false);
  assert_eq!(viewer.read(&dashboard(id)), expected);
  let listed = viewer.listed_dashboard(id).expect("it is listed");
  assert_eq!(listed["can_edit"], false);

  let revision = made["revision"].as_i64().expect("a revision");
  let saved = viewer.save_dashboard(id, "Taken over", &layout(&[]), revision);
  assert_refused(&saved, 403);
  assert_eq!(stored_dashboard(id), before, "after a save");

  let deleted = viewer.send("DELETE", &dashboard(id), None);
  assert_refused(&deleted, 403);
  assert_eq!(stored_dashboard(id), before, "after a delete");

  // A name of its own, by which a new one would be found.
  let name = format!("Made by the viewer of {}", roles.org.id);
  let body = json!({ "name": name, "org_id": roles.org.id });
  let new = viewer.send("POST", "/dashboards", Some(&body));
  assert_refused(&new, 403);
  assert_eq!(dashboards_named(&name), 0);
}

#[rstest]
fn a_viewers_copy_of_a_shared_dashboard_is_their_own(
  #[from(timed)] _timed: Timed,
  #[from(shared_roles)] roles: &Roles,
) {
  let team = roles.org.team;
  let viewer = &roles.viewer;
  let page = layout(&[note("w1", "Call Sam at ext 412.")]);
  let made = team
    .owner
    .new_dashboard("Depot 3", Some(&roles.org.id), &page);
  let source = id_in(&made);
  let account = viewer.account_id();

  let copy = viewer.send("POST", &format!("/dashboards/{source}/copy"), None);

  let copy = copy.expect_status(201).json();
  let id = id_in(&copy);
  assert_eq!(copy["name"], "Depot 3 (copy)");
  assert_eq!(copy["layout"], page);
  assert_eq!(copy["user_id"], account);
  assert_eq!(copy["org_id"], Value::Null);
  assert_eq!(copy["can_edit"], true);
  let revision = copy["revision"].as_i64().expect("a revision");
  let saved = viewer.save_dashboard(id, "Mine", &layout(&[]), revision);
  assert_eq!(saved.status, 200);
  assert_eq!(viewer.read(&dashboard(id))["name"], "Mine");

  for colleague in [&team.owner, &team.admin, &team.member] {
    assert_eq!(colleague.listed_dashboard(id), None);
    assert_eq!(colleague.send("GET", &dashboard(id), None).status, 404);
  }
  assert_eq!(team.owner.read(&dashboard(source)), made);
}

/// Having made one gives no right to it. An organization of its own, because the role changes.
#[rstest]
fn a_member_made_a_viewer_no_longer_changes_the_dashboard_they_made(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  org.join(&team.member, "member");
  let made = team
    .member
    .new_dashboard("Depot 3", Some(&org.id), &layout(&[]));
  let id = id_in(&made);
  let revision = made["revision"].as_i64().expect("a revision");
  let save = || {
    team
      .member
      .save_dashboard(id, "Depot 4", &layout(&[]), revision)
  };

  org.change_role(&team.member, "viewer");
  let before = stored_dashboard(id);
  assert_refused(&save(), 403);
  assert_refused(&team.member.send("DELETE", &dashboard(id), None), 403);
  assert_eq!(stored_dashboard(id), before);
  assert_eq!(team.member.read(&dashboard(id))["can_edit"], false);

  org.change_role(&team.member, "member");
  assert_eq!(save().status, 200);
  assert_eq!(team.owner.read(&dashboard(id))["name"], "Depot 4");
}
