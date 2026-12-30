//! Who in an organization makes and changes its shared dashboards.

use rstest::rstest;
use serde_json::{Value, json};
use support::{Org, Person};

/// An organization with one shared dashboard, and a person with this role in it.
fn shared(role: &str) -> (Org, Person, Value) {
  let owner = Person::new("owner");
  let person = Person::new(role);
  let org = Org::new(&owner);
  org.set_role(&person, role);
  let body = json!({ "name": "Depot", "org_id": org.id });
  let dashboard = owner.call("POST", "/dashboards", Some(body)).ok();
  (org, person, dashboard)
}

fn renamed(dashboard: &Value) -> Option<Value> {
  Some(json!({
    "name": "Depot 3",
    "layout": { "v": 1, "widgets": [] },
    "revision": dashboard["revision"],
  }))
}

fn path_of(dashboard: &Value) -> String {
  format!("/dashboards/{}", dashboard["id"].as_str().expect("an id"))
}

#[rstest]
#[case::admin("admin")]
#[case::member("member")]
fn a_shared_dashboard_is_made_changed_and_deleted(#[case] role: &str) {
  let (org, person, dashboard) = shared(role);
  let made = json!({ "name": "Mine to share", "org_id": org.id });
  let made = person.call("POST", "/dashboards", Some(made));
  assert_eq!(made.status, 201, "{}", made.body);

  let path = path_of(&dashboard);
  assert_eq!(
    person.call("GET", &path, None).ok()["can_edit"],
    json!(true)
  );
  let changed = person.call("PUT", &path, renamed(&dashboard)).ok();
  assert_eq!(changed["name"], json!("Depot 3"));
  assert_eq!(person.call("DELETE", &path, None).status, 204);
  assert_eq!(person.call("GET", &path, None).status, 404);
}

#[test]
fn a_viewer_neither_makes_nor_changes_a_shared_dashboard() {
  let (org, viewer, dashboard) = shared("viewer");
  let made = json!({ "name": "Mine to share", "org_id": org.id });
  assert_eq!(viewer.call("POST", "/dashboards", Some(made)).status, 403);

  let path = path_of(&dashboard);
  assert_eq!(viewer.call("PUT", &path, renamed(&dashboard)).status, 403);
  let seen = viewer.call("GET", &path, None).ok();
  assert_eq!(seen["name"], json!("Depot"));
  assert_eq!(seen["can_edit"], json!(false));
}
