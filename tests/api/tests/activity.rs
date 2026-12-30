//! The record an organization keeps of what its people change.

use std::thread::sleep;
use std::time::Duration;

use rstest::rstest;
use serde_json::{Value, json};
use support::{
  Org, Person, Pigeon, activity_of, config_of, entry_of, refuse_records_of, store, sweep,
};

/// An organization with an owner, one flock and one pigeon in it.
struct Depot {
  owner: Person,
  org: Org,
  flock: String,
  pigeon: Pigeon,
}

fn depot() -> Depot {
  let owner = Person::new("owner");
  let org = Org::new(&owner);
  let flock = org.new_flock(&owner);
  let pigeon = owner.new_pigeon(&flock);
  Depot {
    owner,
    org,
    flock,
    pigeon,
  }
}

/// The request each case sends, with `{pigeon}`, `{flock}` and `{org}` filled in.
fn send(depot: &Depot, person: &Person, method: &str, path: &str, body: Option<Value>) -> u16 {
  let path = path
    .replace("{pigeon}", &depot.pigeon.id)
    .replace("{flock}", &depot.flock)
    .replace("{org}", &depot.org.id);
  person.call(method, &path, body).status
}

#[rstest]
#[case::registered("pigeon_registered", "POST", "/flock/pigeons", "Sign 7", None)]
#[case::settings(
  "pigeon_config",
  "PUT",
  "/pigeons/{pigeon}/shadow",
  "Test pigeon",
  Some("interval")
)]
#[case::renamed(
  "pigeon_updated",
  "PUT",
  "/pigeons/{pigeon}",
  "Test pigeon",
  Some("name")
)]
#[case::paused(
  "pigeon_suspension",
  "PUT",
  "/pigeons/{pigeon}/suspension",
  "Test pigeon",
  Some("suspended")
)]
#[case::credentials(
  "pigeon_credentials",
  "POST",
  "/pigeons/{pigeon}/token/refresh",
  "Test pigeon",
  None
)]
#[case::pigeon_deleted("pigeon_deleted", "DELETE", "/pigeons/{pigeon}", "Test pigeon", None)]
#[case::flock_settings(
  "flock_config",
  "PUT",
  "/flocks/{flock}/config",
  "Test flock",
  Some("interval")
)]
#[case::alert("alert_created", "POST", "/flocks/{flock}/alerts", "Too hot", None)]
#[case::dashboard("dashboard_created", "POST", "/dashboards", "Wall screen", None)]
#[case::renamed_org("organization_updated", "PUT", "/orgs/{org}", "Test org", None)]
fn a_change_is_recorded_with_who_made_it_and_what_it_touched(
  #[case] action: &str,
  #[case] method: &str,
  #[case] path: &str,
  #[case] subject: &str,
  #[case] detail: Option<&str>,
) {
  let depot = depot();
  let body = match action {
    "pigeon_registered" => Some(json!({
      "flock_id": depot.flock, "name": "Sign 7", "board": "test_board",
      "connector": { "Https": { "endpoint": "", "token": "" } }
    })),
    "pigeon_config" => Some(json!({ "target_config": { "interval": 60 } })),
    "pigeon_updated" => Some(json!({ "name": "Gate 4" })),
    "pigeon_suspension" => Some(json!({ "suspended": true })),
    "flock_config" => Some(json!({ "target_config": { "interval": 60 }, "config_version": 0 })),
    "alert_created" => Some(json!({
      "name": "Too hot",
      "condition": { "Threshold": { "key": "temp", "comparator": "Gt", "value": 40.0 } },
      "channel": { "Email": { "to": [] } }
    })),
    "dashboard_created" => Some(json!({ "name": "Wall screen", "org_id": depot.org.id })),
    "organization_updated" => Some(json!({ "name": "Depot signs" })),
    _ => None,
  };
  let status = send(&depot, &depot.owner, method, path, body);
  assert!(status < 300, "{action} answered {status}");

  let entry = entry_of(&depot.owner, &depot.org, action);
  assert_eq!(entry["email"], json!(depot.owner.email));
  assert_eq!(entry["user_id"], json!(depot.owner.id));
  assert_eq!(entry["subject"], json!(subject));
  assert_eq!(entry["detail"], json!(detail));
  assert_eq!(entry["went_through"], json!(true));
}

#[test]
fn a_deleted_flock_keeps_its_name_in_the_record() {
  let owner = Person::new("owner");
  let org = Org::new(&owner);
  let flock = org.new_flock(&owner);
  owner.call("DELETE", &format!("/flocks/{flock}"), None).ok();
  let entry = entry_of(&owner, &org, "flock_deleted");
  assert_eq!(entry["subject"], json!("Test flock"));
  assert_eq!(entry["subject_id"], json!(flock));
  assert_eq!(entry["went_through"], json!(true));
}

#[test]
fn a_refused_change_is_recorded_as_not_going_through() {
  let depot = depot();
  let member = Person::new("member");
  depot.org.set_role(&member, "member");
  let status = send(&depot, &member, "DELETE", "/pigeons/{pigeon}", None);
  assert_eq!(status, 403);

  let entry = entry_of(&depot.owner, &depot.org, "pigeon_deleted");
  assert_eq!(entry["email"], json!(member.email));
  assert_eq!(entry["went_through"], json!(false));
}

#[test]
fn a_remote_shell_entry_names_the_command_and_not_its_arguments() {
  let depot = depot();
  let body = json!({ "cmd": "wifi connect -p hunter2" });
  // No device is connected, so the command is refused after it was recorded.
  let status = send(
    &depot,
    &depot.owner,
    "POST",
    "/pigeons/{pigeon}/shell",
    Some(body),
  );
  assert_eq!(status, 409);

  let entry = entry_of(&depot.owner, &depot.org, "pigeon_shell");
  assert_eq!(entry["detail"], json!("wifi"));
  assert_eq!(entry["went_through"], json!(false));
}

#[test]
fn a_forwarding_entry_names_the_host_and_no_secret() {
  let depot = depot();
  let endpoint = json!({
    "url": "https://writer:hunter2@example.com/in?key=hunter2", "db": null, "auth_token": "hunter2"
  });
  let path = "/pigeons/{pigeon}/telemetry-endpoint";
  let on = json!({ "telemetry_endpoint": endpoint });
  send(&depot, &depot.owner, "PUT", path, Some(on));
  let entry = entry_of(&depot.owner, &depot.org, "pigeon_forwarding");
  assert_eq!(entry["detail"], json!("example.com"));
  assert!(!entry.to_string().contains("hunter2"));
}

#[test]
fn assigning_an_image_names_its_version() {
  let depot = depot();
  let image = depot.owner.upload(&depot.flock, "2.4.0", b"image").ok();
  let firmware = json!({
    "version": "2.4.0", "size": image["size"], "sha256": image["sha256"]
  });
  let body = json!({ "target_config": { "firmware": firmware, "interval": 60 } });
  let status = send(
    &depot,
    &depot.owner,
    "PUT",
    "/pigeons/{pigeon}/shadow",
    Some(body),
  );
  assert_eq!(status, 200);

  let uploaded = entry_of(&depot.owner, &depot.org, "firmware_uploaded");
  assert_eq!(uploaded["subject"], json!("2.4.0"));
  let assigned = entry_of(&depot.owner, &depot.org, "pigeon_config");
  assert_eq!(assigned["detail"], json!("firmware 2.4.0, interval"));

  // Only what changed is named.
  let body = json!({ "target_config": { "firmware": firmware, "interval": 90 } });
  send(
    &depot,
    &depot.owner,
    "PUT",
    "/pigeons/{pigeon}/shadow",
    Some(body),
  );
  let next = entry_of(&depot.owner, &depot.org, "pigeon_config");
  assert_eq!(next["detail"], json!("interval"));

  let path = format!(
    "/flocks/{}/firmware/{}/release",
    depot.flock,
    image["id"].as_str().unwrap()
  );
  depot
    .owner
    .call("PUT", &path, Some(json!({ "released": true })))
    .ok();
  let released = entry_of(&depot.owner, &depot.org, "firmware_released");
  assert_eq!(released["subject"], json!("2.4.0"));
  assert_eq!(released["detail"], json!("released"));
}

#[test]
fn a_pigeons_entry_names_only_the_keys_its_running_config_changed_in() {
  let depot = depot();
  let image = depot.owner.upload(&depot.flock, "2.4.0", b"image").ok();
  let firmware = json!({
    "version": "2.4.0", "size": image["size"], "sha256": image["sha256"]
  });
  let config = json!({ "firmware": firmware, "units": "C", "page": 2 });
  let body = json!({ "target_config": config, "config_version": 0 });
  let path = format!("/flocks/{}/config", depot.flock);
  depot.owner.call("PUT", &path, Some(body)).ok();
  config_of(&depot.owner, &depot.pigeon, 1);

  let path = format!("/pigeons/{}/shadow", depot.pigeon.id);
  // The flock supplies what each write leaves out, its image included.
  for (own, detail) in [
    (json!({ "interval": 60 }), json!("interval")),
    (json!({ "interval": 60, "units": "F" }), json!("units")),
    (
      json!({ "firmware": null }),
      json!("firmware removed, interval, units"),
    ),
    (json!({}), json!("firmware 2.4.0")),
    (json!({ "page": 2 }), json!(null)),
  ] {
    let body = json!({ "target_config": own });
    depot.owner.call("PUT", &path, Some(body)).ok();
    let entry = entry_of(&depot.owner, &depot.org, "pigeon_config");
    assert_eq!(entry["detail"], detail, "{own}");
  }
}

#[test]
fn an_invited_address_with_a_control_character_is_a_bad_request() {
  let depot = depot();
  for email in ["a\u{0}@example.com", "a\n@example.com"] {
    let body = json!({ "email": email, "role": "member" });
    let path = "/orgs/{org}/invites";
    let status = send(&depot, &depot.owner, "POST", path, Some(body));
    assert_eq!(status, 400, "{email:?}");
  }
  let refused = entry_of(&depot.owner, &depot.org, "invite_created");
  assert_eq!(refused["went_through"], json!(false));
}

#[test]
fn joining_and_role_changes_are_recorded() {
  let depot = depot();
  let guest = Person::new("guest");
  let invite = json!({ "email": guest.email, "role": "viewer" });
  let invites = format!("/orgs/{}/invites", depot.org.id);
  let created = depot.owner.call("POST", &invites, Some(invite)).ok();
  let invited = entry_of(&depot.owner, &depot.org, "invite_created");
  assert_eq!(invited["subject"], json!(guest.email));
  assert_eq!(invited["detail"], json!("viewer"));

  let token = json!({ "token": created["token"] });
  guest.call("POST", "/invites/accept", Some(token)).ok();
  let joined = entry_of(&depot.owner, &depot.org, "invite_accepted");
  assert_eq!(joined["email"], json!(guest.email));
  assert_eq!(joined["detail"], json!("viewer"));
  assert_eq!(joined["went_through"], json!(true));

  let member = format!("/orgs/{}/members/{}", depot.org.id, guest.id);
  depot
    .owner
    .call("PUT", &member, Some(json!({ "role": "admin" })))
    .ok();
  let raised = entry_of(&depot.owner, &depot.org, "member_role");
  assert_eq!(raised["subject"], json!(guest.email));
  assert_eq!(raised["detail"], json!("viewer to admin"));

  depot.owner.call("DELETE", &member, None).ok();
  let removed = entry_of(&depot.owner, &depot.org, "member_removed");
  assert_eq!(removed["subject"], json!(guest.email));
}

#[test]
fn a_flock_joining_an_organization_is_in_its_record() {
  let owner = Person::new("owner");
  let org = Org::new(&owner);
  org.new_flock(&owner);
  let entry = entry_of(&owner, &org, "flock_transferred");
  assert_eq!(entry["subject"], json!("Test flock"));
  assert_eq!(entry["went_through"], json!(true));
}

#[rstest]
#[case::delete("DELETE", "/pigeons/{pigeon}", None)]
#[case::credentials("POST", "/pigeons/{pigeon}/token/refresh", None)]
#[case::shell("POST", "/pigeons/{pigeon}/shell", Some(json!({ "cmd": "reboot" })))]
#[case::firmware(
  "PUT", "/pigeons/{pigeon}/shadow", Some(json!({ "target_config": { "interval": 60 } }))
)]
#[case::forwarding(
  "PUT", "/pigeons/{pigeon}/telemetry-endpoint", Some(json!({ "telemetry_endpoint": null }))
)]
#[case::flock_firmware(
  "PUT",
  "/flocks/{flock}/config",
  Some(json!({ "target_config": { "interval": 60 }, "config_version": 0 }))
)]
#[case::flock_delete("DELETE", "/flocks/{flock}", None)]
#[case::invite(
  "POST", "/orgs/{org}/invites", Some(json!({ "email": "a@example.com", "role": "admin" }))
)]
fn a_sensitive_action_is_refused_when_it_cannot_be_recorded(
  #[case] method: &str,
  #[case] path: &str,
  #[case] body: Option<Value>,
) {
  let depot = depot();
  let _refusing = refuse_records_of(&depot.org);
  assert_eq!(send(&depot, &depot.owner, method, path, body), 503);
  // Nothing was done: the pigeon still answers, on the version it had.
  let shadow = format!("/pigeons/{}/shadow", depot.pigeon.id);
  assert_eq!(
    depot.owner.call("GET", &shadow, None).ok()["target_version"],
    json!(0)
  );
  assert!(depot.pigeon.report(json!({ "temp": "20.5" })).status < 300);
}

#[test]
fn an_everyday_change_goes_on_when_it_cannot_be_recorded() {
  let depot = depot();
  let _refusing = refuse_records_of(&depot.org);
  let body = Some(json!({ "name": "Gate 4" }));
  assert_eq!(
    send(&depot, &depot.owner, "PUT", "/pigeons/{pigeon}", body),
    200
  );
}

#[test]
fn only_owners_and_admins_read_the_record() {
  let depot = depot();
  let path = format!("/orgs/{}/activity", depot.org.id);
  for (role, status) in [("admin", 200), ("member", 403), ("viewer", 403)] {
    let person = Person::new(role);
    depot.org.set_role(&person, role);
    assert_eq!(person.call("GET", &path, None).status, status, "{role}");
  }
  assert_eq!(depot.owner.call("GET", &path, None).status, 200);
  assert_eq!(Person::new("outsider").call("GET", &path, None).status, 403);
}

#[test]
fn an_outsiders_attempt_is_refused_and_not_in_the_record() {
  let depot = depot();
  let outsider = Person::new("outsider");
  assert_eq!(
    send(&depot, &outsider, "DELETE", "/pigeons/{pigeon}", None),
    403
  );
  assert_eq!(
    send(
      &depot,
      &outsider,
      "PUT",
      "/orgs/{org}",
      Some(json!({ "name": "Mine" }))
    ),
    403
  );
  // Long enough for a late entry to land.
  sleep(Duration::from_secs(1));
  let entries = activity_of(&depot.owner, &depot.org);
  assert!(
    entries
      .iter()
      .all(|entry| entry["user_id"] != json!(outsider.id))
  );
}

#[test]
fn an_outsiders_organization_never_learns_the_name_of_a_flock_it_asked_for() {
  let flock = Person::new("owner").new_flock();
  let outsider = Person::new("outsider");
  let theirs = Org::new(&outsider);
  let body = json!({ "org_id": theirs.id });
  let path = format!("/flocks/{flock}/transfer");
  assert_eq!(outsider.call("POST", &path, Some(body)).status, 403);
  let entry = entry_of(&outsider, &theirs, "flock_transferred");
  assert_eq!(entry["subject"], json!(null));
  assert_eq!(entry["went_through"], json!(false));
}

#[test]
fn the_record_is_read_newest_first_a_page_at_a_time() {
  let owner = Person::new("owner");
  let org = Org::new(&owner);
  store()
    .execute(
      "INSERT INTO organization_activity (org_id, user_id, action, subject, at)
       SELECT $1::text::uuid, $2::text::uuid, 'pigeon_updated', n::text,
              now() - n * interval '1 minute'
       FROM generate_series(1, 120) AS n",
      &[&org.id, &owner.id],
    )
    .expect("entries stored");

  let path = format!("/orgs/{}/activity", org.id);
  let mut seen: Vec<String> = Vec::new();
  let mut next = path.clone();
  for (count, more) in [(50, true), (50, true), (20, false)] {
    let page = owner.call("GET", &next, None).ok();
    let entries = page["entries"].as_array().expect("a list").clone();
    assert_eq!(entries.len(), count);
    assert_eq!(page["more"], json!(more));
    seen.extend(
      entries
        .iter()
        .map(|e| e["subject"].as_str().unwrap().to_string()),
    );
    next = format!(
      "{path}?before={}",
      entries[count - 1]["id"].as_str().unwrap()
    );
  }
  let expected: Vec<String> = (1..=120).map(|n| n.to_string()).collect();
  assert_eq!(seen, expected);
}

#[test]
fn an_invited_persons_address_is_kept_for_seven_days() {
  let owner = Person::new("owner");
  let org = Org::new(&owner);
  for (action, subject, age) in [
    ("invite_created", "created@example.com", "7 days 1 minute"),
    ("invite_revoked", "revoked@example.com", "7 days 2 minutes"),
    (
      "invite_accepted",
      "accepted@example.com",
      "7 days 3 minutes",
    ),
    ("invite_created", "recent@example.com", "6 days 23 hours"),
    ("member_role", "member@example.com", "8 days"),
  ] {
    store()
      .execute(
        "INSERT INTO organization_activity (org_id, user_id, action, subject, at)
         VALUES ($1::text::uuid, $2::text::uuid, $3, $4, now() - $5::text::interval)",
        &[&org.id, &owner.id, &action, &subject, &age],
      )
      .expect("entry stored");
  }
  let kept = [
    Some("recent@example.com"),
    None,
    None,
    None,
    Some("member@example.com"),
  ];
  let entries = activity_of(&owner, &org);
  let shown: Vec<Option<&str>> = entries.iter().map(|e| e["subject"].as_str()).collect();
  assert_eq!(shown, kept);

  sweep();
  let rows = store()
    .query(
      "SELECT subject FROM organization_activity WHERE org_id = $1::text::uuid ORDER BY at DESC",
      &[&org.id],
    )
    .expect("rows");
  let left: Vec<Option<&str>> = rows.iter().map(|row| row.get(0)).collect();
  assert_eq!(left, kept);
}

#[test]
fn an_entry_is_kept_for_twelve_months() {
  let owner = Person::new("owner");
  let org = Org::new(&owner);
  for (subject, age) in [("old", "12 months 1 day"), ("kept", "11 months 28 days")] {
    store()
      .execute(
        "INSERT INTO organization_activity (org_id, user_id, action, subject, at)
         VALUES ($1::text::uuid, $2::text::uuid, 'pigeon_updated', $3,
                 now() - $4::text::interval)",
        &[&org.id, &owner.id, &subject, &age],
      )
      .expect("entry stored");
  }
  let shown = |owner: &Person| -> Vec<Value> {
    activity_of(owner, &org)
      .iter()
      .map(|e| e["subject"].clone())
      .collect()
  };
  assert_eq!(shown(&owner), [json!("kept")]);

  sweep();
  let rows = store()
    .query(
      "SELECT subject FROM organization_activity WHERE org_id = $1::text::uuid",
      &[&org.id],
    )
    .expect("rows");
  let left: Vec<String> = rows.iter().map(|row| row.get(0)).collect();
  assert_eq!(left, ["kept"]);
}
