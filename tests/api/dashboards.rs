//! A customer's dashboards: made, listed, saved, copied and deleted.
//!
//! A test of one person's dashboards has a customer of its own: the list is judged whole, and it
//! holds fifty at most.

use rstest::rstest;
use serde_json::{Value, json};
use support::dashboards::{
  DASHBOARDS_PER_OWNER, assert_refused, dashboard, id_in, layout, note, stored_dashboard,
};
use support::db::unix_seconds;
use support::flocks::{NO_FLOCK, Team, shared_team};
use support::timing::now;
use support::{Customer, Timed, new_customer, timed};

#[rstest]
fn a_new_dashboard_is_its_makers_own(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let account = new_customer.account_id();
  let page = layout(&[note("w1", "Depot 3. Call Sam at ext 412.")]);
  let before = now();

  let reply = new_customer.send(
    "POST",
    "/dashboards",
    Some(&json!({ "name": "Depot 3", "layout": page })),
  );

  let location = reply.header("location").expect("a Location").to_owned();
  let made = reply.expect_status(201).json();
  let id = id_in(&made);
  let created = made["created_at"].as_str().expect("a time");
  let updated = made["updated_at"].as_str().expect("a time");
  assert_eq!(
    made,
    json!({
      "id": id, "user_id": account, "org_id": null, "created_by": account, "name": "Depot 3",
      "layout": page, "revision": made["revision"], "created_at": created, "updated_at": updated,
      "can_edit": true, "unreadable": false,
    })
  );
  assert!(made["revision"].is_i64(), "a revision is a whole number");
  assert!((before..=now()).contains(&unix_seconds(created)));
  assert!((before..=now()).contains(&unix_seconds(updated)));
  assert!(location.ends_with(&dashboard(id)), "{location}");
  assert_eq!(new_customer.read(&dashboard(id)), made);
}

#[rstest]
#[case::only_a_name(json!({ "name": "Depot 3" }))]
#[case::nulls(json!({ "name": "Depot 3", "org_id": null, "layout": null }))]
fn a_dashboard_without_a_layout_starts_empty(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] body: Value,
) {
  let made = new_customer.send("POST", "/dashboards", Some(&body));
  let made = made.expect_status(201).json();

  let read = new_customer.read(&dashboard(id_in(&made)));
  assert_eq!(read["layout"], json!({ "v": 1, "widgets": [] }));
}

#[rstest]
fn the_list_has_the_most_recently_saved_first(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  assert_eq!(new_customer.read("/dashboards"), json!([]));
  let account = new_customer.account_id();
  let empty = layout(&[]);
  let page = layout(&[note("w1", "a"), note("w2", "b")]);
  let first = new_customer.new_dashboard("First", None, &empty);
  let second = new_customer.new_dashboard("Second", None, &empty);
  let third = new_customer.new_dashboard("Third", None, &empty);
  let revision = first["revision"].as_i64().expect("a revision");

  let saved = new_customer.save_dashboard(id_in(&first), "First again", &page, revision);

  let saved = saved.expect_status(200).json();
  let entry = |full: &Value, name: &str, widgets: i64| {
    json!({
      "id": full["id"], "user_id": account, "org_id": null, "name": name,
      "widget_count": widgets, "revision": full["revision"], "updated_at": full["updated_at"],
      "can_edit": true,
    })
  };
  assert_eq!(
    new_customer.read("/dashboards"),
    json!([
      entry(&saved, "First again", 2),
      entry(&third, "Third", 0),
      entry(&second, "Second", 0),
    ])
  );
}

/// Their own and those of every organization they are in, in one order.
#[rstest]
fn the_list_holds_the_dashboards_of_every_organization(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org();
  let empty = layout(&[]);
  let one = team.owner.new_dashboard("One", Some(&team.org), &empty);
  let own = team.member.new_dashboard("Own", None, &empty);
  let other = team.owner.new_dashboard("Other", Some(&org.id), &empty);
  let (one_id, own_id, other_id) = (id_in(&one), id_in(&own), id_in(&other));
  // Other tests make dashboards of the shared organization meanwhile.
  let listed = || {
    let list = team.member.read("/dashboards");
    let list = list.as_array().expect("the dashboards are a list");
    let ids = list.iter().map(|entry| id_in(entry).to_owned());
    let ours = ids.filter(|id| [one_id, own_id, other_id].contains(&id.as_str()));
    ours.collect::<Vec<_>>()
  };
  assert_eq!(listed(), [other_id, own_id, one_id]);

  let revision = one["revision"].as_i64().expect("a revision");
  let saved = team.owner.save_dashboard(one_id, "One", &empty, revision);

  saved.expect_status(200);
  assert_eq!(listed(), [one_id, other_id, own_id]);
}

#[rstest]
fn a_save_replaces_the_name_and_the_layout(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let old = layout(&[note("w1", "old"), note("w2", "gone")]);
  let new = layout(&[note("w3", "new"), note("w1", "moved")]);
  let made = new_customer.new_dashboard("Depot 3", None, &old);
  let id = id_in(&made);
  let revision = made["revision"].as_i64().expect("a revision");

  let saved = new_customer.save_dashboard(id, "Depot 4", &new, revision);

  let saved = saved.expect_status(200).json();
  let next = saved["revision"].as_i64().expect("a revision");
  assert!(next > revision, "a save bumps the revision");
  let mut expected = made.clone();
  expected["name"] = json!("Depot 4");
  expected["layout"] = new;
  expected["revision"] = json!(next);
  expected["updated_at"] = saved["updated_at"].clone();
  assert_eq!(saved, expected);
  assert_ne!(saved["updated_at"], made["updated_at"]);
  assert_eq!(new_customer.read(&dashboard(id)), saved);
}

/// The second of two pages that loaded the same revision is shown what the first one saved.
#[rstest]
fn a_save_after_another_save_changes_nothing(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let page = |text| layout(&[note("w1", text)]);
  let made = new_customer.new_dashboard("Depot 3", None, &page("loaded"));
  let id = id_in(&made);
  let loaded = made["revision"].as_i64().expect("a revision");
  let first = new_customer.save_dashboard(id, "First", &page("first"), loaded);
  let first = first.expect_status(200).json();

  let second = new_customer.save_dashboard(id, "Second", &page("second"), loaded);

  assert_eq!(second.status, 409);
  assert_eq!(second.json(), first);
  assert_eq!(new_customer.read(&dashboard(id)), first);

  let shown = second.json()["revision"].as_i64().expect("a revision");
  let again = new_customer.save_dashboard(id, "Second", &page("second"), shown);
  assert_eq!(again.expect_status(200).json()["name"], "Second");
}

#[rstest]
fn a_deleted_dashboard_is_gone(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let page = layout(&[note("w1", "a")]);
  let made = new_customer.new_dashboard("Depot 3", None, &page);
  let kept = new_customer.new_dashboard("Depot 4", None, &page);
  let id = id_in(&made);

  let deleted = new_customer.send("DELETE", &dashboard(id), None);

  assert_eq!((deleted.status, deleted.text.as_str()), (204, ""));
  assert_eq!(stored_dashboard(id), None);
  assert_eq!(new_customer.listed_dashboard(id), None);
  assert_eq!(new_customer.read(&dashboard(id_in(&kept))), kept);
  assert_not_found(&new_customer, id);
}

#[rstest]
#[case::never_made(NO_FLOCK)]
#[case::no_id("depot-3")]
fn a_dashboard_that_does_not_exist_is_not_found(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] id: &str,
) {
  assert_not_found(&new_customer, id);
  assert_eq!(new_customer.read("/dashboards"), json!([]));
}

#[rstest]
fn a_copy_is_a_dashboard_of_its_own(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let page = layout(&[note("w1", "a"), note("w2", "b")]);
  let made = new_customer.new_dashboard("Depot 3", None, &page);
  let source = id_in(&made);

  let reply = new_customer.send("POST", &format!("/dashboards/{source}/copy"), None);

  let copy = reply.expect_status(201).json();
  let id = id_in(&copy);
  assert_ne!(id, source);
  assert_eq!(copy["name"], "Depot 3 (copy)");
  assert_eq!(copy["layout"], page);
  assert_eq!(copy["user_id"], made["user_id"]);
  assert_eq!(copy["org_id"], Value::Null);
  assert_eq!(copy["can_edit"], true);
  assert_eq!(new_customer.read(&dashboard(id)), copy);

  let revision = copy["revision"].as_i64().expect("a revision");
  let saved = new_customer.save_dashboard(id, "Mine", &layout(&[]), revision);
  saved.expect_status(200);
  assert_eq!(new_customer.read(&dashboard(source)), made);
}

/// The document does not say how a name that leaves no room for the ending is shortened.
#[rstest]
fn a_copy_of_the_longest_name_still_has_a_name_that_can_be_saved(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let made = new_customer.new_dashboard(&"é".repeat(80), None, &layout(&[]));

  let route = format!("/dashboards/{}/copy", id_in(&made));
  let copy = new_customer.send("POST", &route, None).expect_status(201);

  let copy = copy.json();
  let name = copy["name"].as_str().expect("a name");
  assert!(name.starts_with('é') && name.ends_with(" (copy)"), "{name}");
  assert!(name.chars().count() <= 80, "{name}");
  let revision = copy["revision"].as_i64().expect("a revision");
  let saved = new_customer.save_dashboard(id_in(&copy), name, &layout(&[]), revision);
  assert_eq!(saved.expect_status(200).json()["name"], name);
}

#[rstest]
fn a_person_holds_fifty_dashboards(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let first = fifty_dashboards(&new_customer, None);
  let route = dashboard(id_in(&first));
  let one_more = json!({ "name": "One too many" });

  let refused = new_customer.send("POST", "/dashboards", Some(&one_more));
  let copy = new_customer.send("POST", &format!("{route}/copy"), None);

  assert_refused(&refused, 400);
  assert_refused(&copy, 400);
  assert_eq!(how_many(&new_customer, None), 50);
  let revision = first["revision"].as_i64().expect("a revision");
  let saved = new_customer.save_dashboard(id_in(&first), "Still saved", &layout(&[]), revision);
  assert_eq!(saved.status, 200, "a save at the limit");

  let deleted = new_customer.send("DELETE", &route, None);
  deleted.expect_status(204);
  let again = new_customer.send("POST", "/dashboards", Some(&one_more));
  assert_eq!(again.status, 201, "one more after one is deleted");
}

/// An organization's own fifty. They count for nobody in it, so its owner still makes a copy.
#[rstest]
fn an_organization_holds_fifty_dashboards(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let first = fifty_dashboards(&team.owner, Some(&org.id));
  let one_more = json!({ "name": "One too many", "org_id": org.id });

  let refused = team.owner.send("POST", "/dashboards", Some(&one_more));
  let route = dashboard(id_in(&first));
  let copy = team.owner.send("POST", &format!("{route}/copy"), None);

  assert_refused(&refused, 400);
  assert_eq!(how_many(&team.owner, Some(&org.id)), 50);
  assert_eq!(copy.status, 201, "the owner's own copy");

  let deleted = team.owner.send("DELETE", &route, None);
  deleted.expect_status(204);
  let again = team.owner.send("POST", "/dashboards", Some(&one_more));
  assert_eq!(again.status, 201, "one more after one is deleted");
}

/// Makes as many empty dashboards as one owner may hold, and returns the first.
fn fifty_dashboards(customer: &Customer, org: Option<&str>) -> Value {
  let make = |number| customer.new_dashboard(&format!("Depot {number}"), org, &layout(&[]));
  let first = make(1);
  for number in 2..=DASHBOARDS_PER_OWNER {
    make(number);
  }
  first
}

/// How many dashboards of this organization a customer has in their list, or of their own.
fn how_many(customer: &Customer, org: Option<&str>) -> usize {
  let list = customer.read("/dashboards");
  let list = list.as_array().expect("the dashboards are a list");
  let theirs = list.iter().filter(|one| one["org_id"] == json!(org));
  theirs.count()
}

/// Every route of a dashboard answers as if there were none.
#[track_caller]
fn assert_not_found(customer: &Customer, id: &str) {
  let route = dashboard(id);
  let save = json!({ "name": "Depot 5", "layout": layout(&[]), "revision": 1 });
  for (method, route, body) in [
    ("GET", route.clone(), None),
    ("PUT", route.clone(), Some(&save)),
    ("DELETE", route.clone(), None),
    ("POST", format!("{route}/copy"), None),
  ] {
    assert_refused(&customer.send(method, &route, body), 404);
  }
}
