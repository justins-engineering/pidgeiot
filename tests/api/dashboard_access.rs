//! Who may see, change, copy and delete a dashboard: its owner, the people of its organization by
//! their role, and nobody else.
//!
//! An organization may hold fifty dashboards. The tests here make far fewer in the shared one.

use rstest::rstest;
use serde_json::{Value, json};
use support::dashboards::{
  assert_refused, dashboard, dashboards_named, id_in, layout, note, stored_dashboard,
};
use support::flocks::{Caller, NO_FLOCK, Team, shared_team};
use support::roles::{Roles, shared_roles};
use support::timing::wait_until;
use support::{Customer, Timed, timed};

#[rstest]
#[case(Caller::Owner, true)]
#[case(Caller::Admin, true)]
#[case(Caller::Member, true)]
fn everyone_in_the_organization_reads_its_dashboard(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] caller: Caller,
  #[case] can_edit: bool,
) {
  let made = new_page(team, true);
  let id = id_in(&made);
  let customer = team.customer(caller).expect("the caller is signed in");

  let read = customer.read(&dashboard(id));
  let listed = customer.listed_dashboard(id).expect("it is listed");

  let mut expected = made.clone();
  expected["can_edit"] = json!(can_edit);
  assert_eq!(read, expected);
  assert_eq!(
    listed,
    json!({
      "id": id, "user_id": null, "org_id": team.org, "name": "Depot 3", "widget_count": 1,
      "revision": made["revision"], "updated_at": made["updated_at"], "can_edit": can_edit,
    })
  );
}

#[rstest]
#[case(Caller::Owner)]
#[case(Caller::Admin)]
fn a_manager_makes_saves_and_deletes_the_organizations_dashboard(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] caller: Caller,
) {
  let customer = team.customer(caller).expect("the caller is signed in");
  let page = layout(&[note("w1", "a")]);

  let made = customer.new_dashboard("Depot 3", Some(&team.org), &page);
  let id = id_in(&made);
  assert_eq!(made["org_id"], team.org);
  assert_eq!(made["user_id"], Value::Null);
  assert_eq!(made["created_by"], team.user_id(customer));
  assert_eq!(made["can_edit"], true);

  let revision = made["revision"].as_i64().expect("a revision");
  let saved = customer.save_dashboard(id, "Depot 4", &layout(&[]), revision);
  saved.expect_status(200);
  let read = team.member.read(&dashboard(id));
  assert_eq!(read["name"], "Depot 4");
  assert_eq!(read["layout"], layout(&[]));

  let deleted = customer.send("DELETE", &dashboard(id), None);
  assert_eq!(deleted.status, 204);
  assert_eq!(stored_dashboard(id), None);
}

/// Each manager also changes what the other one made.
#[rstest]
#[case(Caller::Owner, Caller::Admin)]
#[case(Caller::Admin, Caller::Owner)]
fn a_manager_changes_what_another_one_made(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] maker: Caller,
  #[case] other: Caller,
) {
  let maker = team.customer(maker).expect("the maker is signed in");
  let other = team.customer(other).expect("the other is signed in");
  let made = maker.new_dashboard("Depot 3", Some(&team.org), &layout(&[]));
  let id = id_in(&made);
  let revision = made["revision"].as_i64().expect("a revision");

  let saved = other.save_dashboard(id, "Depot 4", &layout(&[]), revision);
  let read = maker.read(&dashboard(id));
  let deleted = other.send("DELETE", &dashboard(id), None);

  assert_eq!(saved.status, 200);
  assert_eq!(read["name"], "Depot 4");
  assert_eq!(read["created_by"], made["created_by"]);
  assert_eq!(deleted.status, 204);
  assert_eq!(stored_dashboard(id), None);
}

/// The one who may not is the viewer. A plain member may.
#[rstest]
#[case::save("PUT")]
#[case::delete("DELETE")]
fn a_plain_member_does_not_change_the_organizations_dashboard(
  #[from(timed)] _timed: Timed,
  #[from(shared_roles)] roles: &Roles,
  #[case] method: &str,
) {
  let owner = &roles.org.team.owner;
  let page = layout(&[note("w1", "Depot 3. Call Sam at ext 412.")]);
  let made = owner.new_dashboard("Depot 3", Some(&roles.org.id), &page);
  let id = id_in(&made);
  let before = stored_dashboard(id);

  let body = (method == "PUT").then(|| taken_over(&made));
  let reply = roles.viewer.send(method, &dashboard(id), body.as_ref());

  assert_refused(&reply, 403);
  assert_eq!(stored_dashboard(id), before);
}

/// The way a member who wants to change one is given.
#[rstest]
#[case(Caller::Admin)]
#[case(Caller::Member)]
fn a_copy_of_the_organizations_dashboard_is_the_copiers_own(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] caller: Caller,
) {
  let made = new_page(team, true);
  let source = id_in(&made);
  let customer = team.customer(caller).expect("the caller is signed in");
  let account = team.user_id(customer);

  let copy = customer.send("POST", &format!("/dashboards/{source}/copy"), None);

  let copy = copy.expect_status(201).json();
  let id = id_in(&copy);
  assert_eq!(copy["user_id"], account);
  assert_eq!(copy["org_id"], Value::Null);
  assert_eq!(copy["created_by"], account);
  assert_eq!(copy["layout"], made["layout"]);
  assert_eq!(copy["can_edit"], true);
  let revision = copy["revision"].as_i64().expect("a revision");
  let saved = customer.save_dashboard(id, "Mine", &layout(&[]), revision);
  assert_eq!(saved.status, 200);
  assert_eq!(team.owner.listed_dashboard(id), None);
  let hidden = team.owner.send("GET", &dashboard(id), None);
  assert_eq!(hidden.status, 404);
  assert_eq!(team.owner.read(&dashboard(source)), made);
}

/// A dashboard is a 404 to whoever cannot see it, so that nobody learns it exists. The member of
/// the same organization is a stranger to its owner's personal one.
#[rstest]
#[case::the_organizations_to_a_stranger(true, Caller::Stranger, 404)]
#[case::the_organizations_signed_out(true, Caller::SignedOut, 401)]
#[case::a_personal_one_to_a_stranger(false, Caller::Stranger, 404)]
#[case::a_personal_one_to_an_admin(false, Caller::Admin, 404)]
#[case::a_personal_one_to_a_member(false, Caller::Member, 404)]
#[case::a_personal_one_signed_out(false, Caller::SignedOut, 401)]
fn nobody_else_uses_a_dashboard(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] in_organization: bool,
  #[case] caller: Caller,
  #[case] status: u16,
) {
  // A name of its own, by which a copy would be found.
  let name = format!("Not for {caller:?} of {}", team.org);
  let org = in_organization.then_some(team.org.as_str());
  let made = team.owner.new_dashboard(&name, org, &layout(&[]));
  let id = id_in(&made);
  let before = stored_dashboard(id);

  let save = taken_over(&made);
  let route = dashboard(id);
  for (method, route, body) in [
    ("GET", route.clone(), None),
    ("PUT", route.clone(), Some(&save)),
    ("DELETE", route.clone(), None),
    ("POST", format!("{route}/copy"), None),
  ] {
    assert_refused(&team.send(caller, method, &route, body), status);
    assert_eq!(stored_dashboard(id), before, "after a {method}");
  }

  assert_eq!(dashboards_named(&format!("{name} (copy)")), 0);
  if let Some(customer) = team.customer(caller) {
    assert_eq!(customer.listed_dashboard(id), None);
  }
}

/// No `Caller` is a viewer. In the row of the member it is the viewer of `shared_roles` who asks,
/// for a dashboard of that organization: a plain member may make one.
#[rstest]
#[case::a_member(Caller::Member, 403)]
#[case::a_stranger(Caller::Stranger, 403)]
#[case::someone_signed_out(Caller::SignedOut, 401)]
fn nobody_else_makes_a_dashboard_of_the_organization(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[from(shared_roles)] roles: &Roles,
  #[case] caller: Caller,
  #[case] status: u16,
) {
  let org = match caller {
    Caller::Member => &roles.org.id,
    _ => &team.org,
  };
  let name = format!("Made by {caller:?} for {org}");

  let body = json!({ "name": name, "org_id": org });
  let reply = match caller {
    Caller::Member => roles.viewer.send("POST", "/dashboards", Some(&body)),
    _ => team.send(caller, "POST", "/dashboards", Some(&body)),
  };

  assert_refused(&reply, status);
  assert_eq!(dashboards_named(&name), 0);
}

#[rstest]
#[case::never_made(NO_FLOCK, 403)]
#[case::no_id("porch-lights", 400)]
fn a_dashboard_of_an_organization_that_does_not_exist_is_refused(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] org: &str,
  #[case] status: u16,
) {
  let name = format!("Made for {org} beside {}", &team.org[..8]);

  let body = json!({ "name": name, "org_id": org });
  let reply = team.owner.send("POST", "/dashboards", Some(&body));

  assert_refused(&reply, status);
  assert_eq!(dashboards_named(&name), 0);
}

#[rstest]
fn someone_signed_out_has_no_dashboards(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let name = format!("Made by nobody beside {}", team.org);

  let list = team.send(Caller::SignedOut, "GET", "/dashboards", None);
  let body = json!({ "name": name });
  let made = team.send(Caller::SignedOut, "POST", "/dashboards", Some(&body));

  assert_refused(&list, 401);
  assert_refused(&made, 401);
  assert_eq!(dashboards_named(&name), 0);
}

/// An organization of its own, because someone leaves it. In production, where the database's
/// answers are cached, the document allows a change 75 seconds to count.
#[rstest]
fn someone_removed_from_the_organization_loses_its_dashboards(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org();
  let made = team
    .owner
    .new_dashboard("Depot 3", Some(&org.id), &layout(&[]));
  let id = id_in(&made);
  let opens = || team.member.send("GET", &dashboard(id), None).status;
  assert_eq!(opens(), 200);
  assert!(team.member.listed_dashboard(id).is_some());

  let person = format!("/members/{}", team.user_id(&team.member));
  let removed = org.send(Caller::Owner, "DELETE", &person, None);

  removed.expect_status(200);
  wait_until("the dashboard is hidden from them", || opens() == 404);
  assert_eq!(team.member.listed_dashboard(id), None);
  assert_eq!(team.owner.read(&dashboard(id)), made);
}

/// An organization of its own, because the roles in it change: the member becomes a viewer and then
/// an admin, and the admin becomes a viewer.
#[rstest]
fn a_new_role_decides_who_changes_the_organizations_dashboard(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org();
  let made = team
    .owner
    .new_dashboard("Depot 3", Some(&org.id), &layout(&[]));
  let id = id_in(&made);
  let revision = made["revision"].as_i64().expect("a revision");
  let can_edit = |customer: &Customer| customer.read(&dashboard(id))["can_edit"].clone();

  for (customer, role) in [
    (&team.member, "viewer"),
    (&team.member, "admin"),
    (&team.admin, "viewer"),
  ] {
    let person = format!("/members/{}", team.user_id(customer));
    let changed = org.send(
      Caller::Owner,
      "PUT",
      &person,
      Some(&json!({ "role": role })),
    );
    changed.expect_status(200);
  }

  wait_until("the new admin may edit it", || {
    can_edit(&team.member) == true
  });
  wait_until("the old admin may not", || can_edit(&team.admin) == false);
  let refused = team
    .admin
    .save_dashboard(id, "Old admin's", &layout(&[]), revision);
  let saved = team
    .member
    .save_dashboard(id, "New admin's", &layout(&[]), revision);
  assert_refused(&refused, 403);
  assert_eq!(saved.status, 200);
  assert_eq!(team.owner.read(&dashboard(id))["name"], "New admin's");
}

/// Its own organization, because it is deleted. A copy is its copier's and stays.
#[rstest]
fn the_dashboards_go_with_their_organization(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let made = team
    .owner
    .new_dashboard("Depot 3", Some(&org.id), &layout(&[]));
  let id = id_in(&made);
  let copy = team
    .owner
    .send("POST", &format!("/dashboards/{id}/copy"), None);
  let copy = copy.expect_status(201).json();

  org
    .send(Caller::Owner, "DELETE", "", None)
    .expect_status(200);

  assert_eq!(stored_dashboard(id), None);
  assert_eq!(team.owner.listed_dashboard(id), None);
  assert_eq!(team.owner.send("GET", &dashboard(id), None).status, 404);
  assert_eq!(team.owner.read(&dashboard(id_in(&copy))), copy);
}

/// A dashboard the owner made: the organization's, or their own.
fn new_page(team: &Team, in_organization: bool) -> Value {
  let org = in_organization.then_some(team.org.as_str());
  let page = layout(&[note("w1", "Depot 3. Call Sam at ext 412.")]);
  team.owner.new_dashboard("Depot 3", org, &page)
}

/// A save that is right in every way but for who asks it.
fn taken_over(made: &Value) -> Value {
  json!({ "name": "Taken over", "layout": layout(&[]), "revision": made["revision"] })
}
