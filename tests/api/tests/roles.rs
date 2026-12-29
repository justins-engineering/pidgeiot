//! What each role in an organization may do on its pigeons and alerts.

use std::sync::LazyLock;

use rstest::rstest;
use serde_json::{Value, json};
use support::{Org, Person, Pigeon};

/// An organization with one flock, one pigeon and a person at each role.
struct Shared {
  admin: Person,
  member: Person,
  flock: String,
  pigeon: Pigeon,
}

static SHARED: LazyLock<Shared> = LazyLock::new(|| {
  let owner = Person::new("owner");
  let admin = Person::new("admin");
  let member = Person::new("member");
  let org = Org::new(&owner);
  let flock = org.new_flock(&owner);
  let pigeon = owner.new_pigeon(&flock);
  org.set_role(&admin, "admin");
  org.set_role(&member, "member");
  Shared {
    admin,
    member,
    flock,
    pigeon,
  }
});

fn alert(name: &str) -> Value {
  json!({
    "name": name,
    "condition": { "Threshold": { "key": "temp", "comparator": "Gt", "value": 30.0 } },
    "channel": { "Email": { "to": [] } },
  })
}

#[rstest]
#[case::firmware("/shadow", json!({ "target_config": { "firmware": null } }))]
#[case::firmware_again("/shadow", json!({ "target_config": { "firmware_repush": 1 } }))]
#[case::forwarding("/telemetry-endpoint", json!({ "telemetry_endpoint": { "url": "https://example.com" } }))]
#[case::board_tag("", json!({ "board": "nrf9160dk/nrf9160/ns" }))]
fn an_admin_changes_it_and_a_member_is_refused(#[case] route: &str, #[case] body: Value) {
  let pigeon = SHARED.admin.new_pigeon(&SHARED.flock);
  let path = format!("/pigeons/{}{route}", pigeon.id);
  let member = SHARED.member.call("PUT", &path, Some(body.clone()));
  assert_eq!(member.status, 403, "{}", member.body);
  let admin = SHARED.admin.call("PUT", &path, Some(body));
  assert_eq!(admin.status, 200, "{}", admin.body);
}

#[test]
fn a_member_changes_settings_beside_an_image_an_admin_chose() {
  let pigeon = SHARED.admin.new_pigeon(&SHARED.flock);
  let path = format!("/pigeons/{}/shadow", pigeon.id);
  let chosen = json!({ "target_config": { "firmware": null, "interval": 60 } });
  SHARED.admin.call("PUT", &path, Some(chosen)).ok();

  let kept = json!({ "target_config": { "firmware": null, "interval": 90 } });
  let answer = SHARED.member.call("PUT", &path, Some(kept.clone())).ok();
  let stored: Value = serde_json::from_str(answer["pigeon_config"].as_str().expect("a layer"))
    .expect("the layer is JSON");
  assert_eq!(stored, kept["target_config"]);

  let dropped = json!({ "target_config": { "interval": 90 } });
  let answer = SHARED.member.call("PUT", &path, Some(dropped));
  assert_eq!(answer.status, 403, "{}", answer.body);
}

#[test]
fn a_member_renames_a_pigeon_and_sends_its_board_back_unchanged() {
  let pigeon = SHARED.admin.new_pigeon(&SHARED.flock);
  let path = format!("/pigeons/{}", pigeon.id);
  SHARED
    .admin
    .call("PUT", &path, Some(json!({ "board": "native_sim" })))
    .ok();
  let body = json!({ "name": "Depot 3", "board": "native_sim" });
  let answer = SHARED.member.call("PUT", &path, Some(body)).ok();
  assert_eq!(answer["name"], json!("Depot 3"));
}

#[test]
fn a_member_pauses_a_pigeons_alerts_and_resumes_them() {
  let path = format!("/pigeons/{}/suspension", SHARED.pigeon.id);
  for suspended in [true, false] {
    let body = json!({ "suspended": suspended });
    let answer = SHARED.member.call("PUT", &path, Some(body));
    assert_eq!(answer.status, 200, "{}", answer.body);
    assert_eq!(answer.body["suspended_at"].is_string(), suspended);
  }
}

#[rstest]
#[case::of_the_flock(format!("/flocks/{}/alerts", SHARED.flock))]
#[case::of_one_pigeon(format!("/pigeons/{}/alerts", SHARED.pigeon.id))]
fn a_member_makes_an_alert_and_changes_a_colleagues(#[case] path: String) {
  let made = SHARED.member.call("POST", &path, Some(alert("Mine")));
  assert_eq!(made.status, 201, "{}", made.body);

  let theirs = SHARED.admin.call("POST", &path, Some(alert("Theirs"))).ok();
  let one = format!("/alerts/{}", theirs["id"].as_str().expect("an alert id"));
  let off = SHARED
    .member
    .call("PUT", &one, Some(json!({ "enabled": false })));
  assert_eq!(off.status, 200, "{}", off.body);
  assert_eq!(off.body["enabled"], json!(false));
  assert_eq!(SHARED.member.call("DELETE", &one, None).status, 200);
}

#[test]
fn someone_who_left_the_organization_cannot_touch_the_alerts_they_made() {
  let owner = Person::new("owner");
  let gone = Person::new("gone");
  let org = Org::new(&owner);
  let flock = org.new_flock(&owner);
  let pigeon = owner.new_pigeon(&flock);
  org.set_role(&gone, "admin");
  let alerts = [
    format!("/flocks/{flock}/alerts"),
    format!("/pigeons/{}/alerts", pigeon.id),
  ]
  .map(|path| gone.call("POST", &path, Some(alert("Left behind"))).ok());
  org.remove(&owner, &gone);

  for made in alerts {
    let one = format!("/alerts/{}", made["id"].as_str().expect("an alert id"));
    let change = gone.call("PUT", &one, Some(json!({ "enabled": false })));
    assert_eq!(change.status, 403, "{}", change.body);
    assert_eq!(gone.call("DELETE", &one, None).status, 403);
  }
}

#[test]
fn an_alert_on_a_personal_flock_is_its_owners_alone() {
  let owner = Person::new("alone");
  let flock = owner.new_flock();
  let path = format!("/flocks/{flock}/alerts");
  let made = owner.call("POST", &path, Some(alert("Mine"))).ok();
  let one = format!("/alerts/{}", made["id"].as_str().expect("an alert id"));
  assert_eq!(SHARED.admin.call("DELETE", &one, None).status, 403);
  assert_eq!(owner.call("DELETE", &one, None).status, 200);
}

#[rstest]
#[case::admin(&SHARED.admin, "owner")]
#[case::member(&SHARED.member, "member")]
fn a_pigeon_tells_someone_whether_they_manage_it(#[case] person: &Person, #[case] level: &str) {
  let path = format!("/pigeons/{}/detail", SHARED.pigeon.id);
  let detail = person.call("GET", &path, None).ok();
  assert_eq!(detail["acl"]["role"], json!(level));
}
