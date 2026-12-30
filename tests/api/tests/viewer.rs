//! What a view-only person in an organization sees, and that they change nothing.

use std::sync::LazyLock;

use rstest::rstest;
use serde_json::{Value, json};
use support::{Org, Person, Pigeon, store};

/// An organization with one flock, one pigeon, one shared dashboard and an alert on each.
struct Shared {
  org: Org,
  owner: Person,
  viewer: Person,
  flock: String,
  pigeon: Pigeon,
  dashboard: String,
  flock_alert: String,
  pigeon_alert: String,
}

static SHARED: LazyLock<Shared> = LazyLock::new(|| {
  let owner = Person::new("owner");
  let viewer = Person::new("viewer");
  let org = Org::new(&owner);
  let flock = org.new_flock(&owner);
  let pigeon = owner.new_pigeon(&flock);
  org.set_role(&viewer, "viewer");
  let dashboard = made(
    &owner,
    "/dashboards",
    json!({ "name": "Depot", "org_id": org.id }),
  );
  let alert = json!({
    "name": "Too warm",
    "condition": { "Threshold": { "key": "temp", "comparator": "Gt", "value": 30.0 } },
    "channel": { "Email": { "to": [owner.email] } },
  });
  let flock_alert = made(&owner, &format!("/flocks/{flock}/alerts"), alert.clone());
  let pigeon_alert = made(&owner, &format!("/pigeons/{}/alerts", pigeon.id), alert);
  Shared {
    org,
    owner,
    viewer,
    flock,
    pigeon,
    dashboard,
    flock_alert,
    pigeon_alert,
  }
});

fn made(by: &Person, path: &str, body: Value) -> String {
  let answer = by.call("POST", path, Some(body)).ok();
  answer["id"].as_str().expect("an id").to_string()
}

#[rstest]
#[case::flocks("/flocks".to_string())]
#[case::the_pigeon(format!("/pigeons/{}", SHARED.pigeon.id))]
#[case::its_page(format!("/pigeons/{}/detail", SHARED.pigeon.id))]
#[case::its_settings(format!("/pigeons/{}/shadow", SHARED.pigeon.id))]
#[case::its_readings(format!("/pigeons/{}/telemetry", SHARED.pigeon.id))]
#[case::its_logs(format!("/pigeons/{}/logs", SHARED.pigeon.id))]
#[case::its_alerts(format!("/pigeons/{}/alerts", SHARED.pigeon.id))]
#[case::the_flocks_alerts(format!("/flocks/{}/alerts/state", SHARED.flock))]
#[case::a_dashboard(format!("/dashboards/{}", SHARED.dashboard))]
#[case::the_notice(format!("/orgs/{}/notice", SHARED.org.id))]
fn a_viewer_sees_it(#[case] path: String) {
  let answer = SHARED.viewer.call("GET", &path, None);
  assert_eq!(answer.status, 200, "{}", answer.body);
}

#[rstest]
#[case::rename("PUT", format!("/pigeons/{}", SHARED.pigeon.id), json!({ "name": "Mine" }))]
#[case::settings(
  "PUT",
  format!("/pigeons/{}/shadow", SHARED.pigeon.id),
  json!({ "target_config": { "interval": 5 } })
)]
#[case::pause("PUT", format!("/pigeons/{}/suspension", SHARED.pigeon.id), json!({ "suspended": true }))]
#[case::log_dictionary("PUT", format!("/pigeons/{}/log-dictionary", SHARED.pigeon.id), json!({}))]
#[case::no_log_dictionary("DELETE", format!("/pigeons/{}/log-dictionary", SHARED.pigeon.id), Value::Null)]
#[case::pigeon_alert(
  "POST",
  format!("/pigeons/{}/alerts", SHARED.pigeon.id),
  json!({
    "name": "Mine",
    "condition": { "Threshold": { "key": "temp", "comparator": "Gt", "value": 30.0 } },
    "channel": { "Email": { "to": [] } },
  })
)]
#[case::flock_alert(
  "POST",
  format!("/flocks/{}/alerts", SHARED.flock),
  json!({
    "name": "Mine",
    "condition": { "Threshold": { "key": "temp", "comparator": "Gt", "value": 30.0 } },
    "channel": { "Email": { "to": [] } },
  })
)]
#[case::change_pigeon_alert("PUT", format!("/alerts/{}", SHARED.pigeon_alert), json!({ "enabled": false }))]
#[case::delete_flock_alert("DELETE", format!("/alerts/{}", SHARED.flock_alert), Value::Null)]
#[case::register("POST", "/flock/pigeons".to_string(), json!({
  "flock_id": SHARED.flock,
  "name": "Mine",
  "connector": { "Https": { "endpoint": "", "token": "" } },
}))]
#[case::delete("DELETE", format!("/pigeons/{}", SHARED.pigeon.id), Value::Null)]
#[case::dashboard("DELETE", format!("/dashboards/{}", SHARED.dashboard), Value::Null)]
#[case::plan("GET", format!("/orgs/{}/billing", SHARED.org.id), Value::Null)]
#[case::tax_details("GET", format!("/orgs/{}/business-details", SHARED.org.id), Value::Null)]
fn a_viewer_is_refused(#[case] method: &str, #[case] path: String, #[case] body: Value) {
  let body = (!body.is_null()).then_some(body);
  let answer = SHARED.viewer.call(method, &path, body);
  assert_eq!(answer.status, 403, "{}", answer.body);
}

#[test]
fn a_viewer_sees_nobody_else_in_the_organization() {
  let path = format!("/orgs/{}", SHARED.org.id);
  let detail = SHARED.viewer.call("GET", &path, None).ok();
  assert_eq!(detail["caller_role"], json!("viewer"));
  assert_eq!(detail["invites"], json!([]));
  let members = detail["members"].as_array().expect("members");
  let ids: Vec<_> = members.iter().map(|m| &m["user_id"]).collect();
  assert_eq!(ids, [&json!(SHARED.viewer.id)]);
}

#[rstest]
#[case::of_the_flock(format!("/flocks/{}/alerts", SHARED.flock), &SHARED.flock_alert)]
#[case::of_one_pigeon(format!("/pigeons/{}/alerts", SHARED.pigeon.id), &SHARED.pigeon_alert)]
fn a_viewer_sees_an_alert_without_the_addresses_it_mails(#[case] path: String, #[case] id: &str) {
  let to = |person: &Person| {
    let alerts = person.call("GET", &path, None).ok();
    let mut alerts = alerts.as_array().expect("alerts").iter();
    let alert = alerts.find(|alert| alert["id"] == json!(id));
    alert.expect("the alert")["channel"]["Email"]["to"].clone()
  };
  assert_eq!(to(&SHARED.owner), json!([SHARED.owner.email]));
  assert_eq!(to(&SHARED.viewer), json!([]));
}

#[test]
fn a_pigeon_tells_a_viewer_that_they_only_view_it() {
  let path = format!("/pigeons/{}/detail", SHARED.pigeon.id);
  let detail = SHARED.viewer.call("GET", &path, None).ok();
  assert_eq!(detail["acl"]["role"], json!("viewer"));
}

#[test]
fn an_admin_makes_someone_a_viewer_by_role_or_by_invitation() {
  let owner = Person::new("owner");
  let admin = Person::new("admin");
  let other = Person::new("other");
  let org = Org::new(&owner);
  org.set_role(&admin, "admin");
  org.set_role(&other, "member");
  let role = Some(json!({ "role": "viewer" }));
  let path = format!("/orgs/{}/members/{}", org.id, other.id);
  let answer = admin.call("PUT", &path, role);
  assert_eq!(answer.status, 200, "{}", answer.body);
  assert_eq!(answer.body["role"], json!("viewer"));

  let guest = Person::new("guest");
  let invite = json!({ "email": guest.email, "role": "viewer" });
  let answer = admin.call("POST", &format!("/orgs/{}/invites", org.id), Some(invite));
  assert_eq!(answer.status, 201, "{}", answer.body);
  let joined = guest.call(
    "POST",
    "/invites/accept",
    Some(json!({ "token": answer.body["token"] })),
  );
  assert_eq!(joined.status, 201, "{}", joined.body);
  let mine = guest.call("GET", "/orgs", None).ok();
  assert_eq!(mine[0]["role"], json!("viewer"));
}

#[test]
fn a_viewer_cannot_lift_an_alert_hold() {
  let pigeon = SHARED.owner.new_pigeon(&SHARED.flock);
  let path = format!("/pigeons/{}/suspension", pigeon.id);
  let hold = |by: &Person, on: bool| by.call("PUT", &path, Some(json!({ "suspended": on })));
  hold(&SHARED.owner, true).ok();
  assert_eq!(hold(&SHARED.viewer, false).status, 403);

  // What the alert evaluator reads.
  let sql = "SELECT suspended_at IS NOT NULL FROM pigeons WHERE id = $1";
  let row = store().query_one(sql, &[&pigeon.id]).expect("the pigeon");
  assert!(row.get::<_, bool>(0), "alerts run again");
}
