//! On an organization's pigeons only membership counts, whoever registered them.

use std::sync::LazyLock;

use rstest::rstest;
use serde_json::{Value, json};
use support::{Org, Person, Pigeon};

/// An organization's pigeon and three people who each registered it or its flock.
struct Shared {
  org: Org,
  owner: Person,
  /// Registered `pigeon` as an admin, then was removed.
  gone: Person,
  /// Registered `demoted_pigeon` as an admin, then was made a member.
  demoted: Person,
  pigeon: Pigeon,
  demoted_pigeon: Pigeon,
}

static SHARED: LazyLock<Shared> = LazyLock::new(|| {
  let owner = Person::new("owner");
  let gone = Person::new("gone");
  let demoted = Person::new("demoted");
  let org = Org::new(&owner);
  let flock = org.new_flock(&owner);
  org.set_role(&gone, "admin");
  org.set_role(&demoted, "admin");
  let pigeon = gone.new_pigeon(&flock);
  let demoted_pigeon = demoted.new_pigeon(&flock);
  org.remove(&owner, &gone);
  org.set_role(&demoted, "member");
  Shared {
    org,
    owner,
    gone,
    demoted,
    pigeon,
    demoted_pigeon,
  }
});

#[rstest]
#[case::read("GET", "", None)]
#[case::detail("GET", "/detail", None)]
#[case::readings("GET", "/telemetry", None)]
#[case::history("GET", "/telemetry/history", None)]
#[case::logs("GET", "/logs", None)]
#[case::settings("GET", "/shadow", None)]
#[case::change_settings("PUT", "/shadow", Some(json!({ "target_config": { "interval": 60 } })))]
#[case::rename("PUT", "", Some(json!({ "name": "Taken" })))]
#[case::alerts("GET", "/alerts", None)]
#[case::shell("POST", "/shell", Some(json!({ "cmd": "kernel uptime", "timeout_ms": 5000 })))]
#[case::new_token("POST", "/token/refresh", None)]
#[case::access_list("GET", "/acl", None)]
#[case::delete("DELETE", "", None)]
fn someone_removed_from_the_organization_is_refused_on_a_pigeon_they_registered(
  #[case] method: &str,
  #[case] route: &str,
  #[case] body: Option<Value>,
) {
  let path = format!("/pigeons/{}{route}", SHARED.pigeon.id);
  assert_eq!(SHARED.gone.call(method, &path, body).status, 403);
}

#[test]
fn someone_removed_from_the_organization_gets_no_pigeon_of_it_in_a_batch() {
  let ids = json!([SHARED.pigeon.id]);
  let read = SHARED
    .gone
    .call("POST", "/pigeons/batch", Some(ids.clone()));
  assert_eq!((read.status, read.body), (200, json!([])));
  let readings = SHARED.gone.call(
    "POST",
    "/pigeons/batch/telemetry",
    Some(json!({ "ids": ids, "keys": [] })),
  );
  assert_eq!((readings.status, readings.body), (200, json!([])));
}

#[test]
fn someone_who_moved_a_flock_into_the_organization_loses_it_when_removed() {
  let mover = Person::new("mover");
  SHARED.org.set_role(&mover, "admin");
  let flock = mover.new_flock();
  let pigeon = mover.new_pigeon(&flock);
  SHARED.org.take(&mover, &flock);
  let path = format!("/pigeons/{}/detail", pigeon.id);
  assert_eq!(mover.call("GET", &path, None).status, 200);
  SHARED.org.remove(&SHARED.owner, &mover);
  assert_eq!(mover.call("GET", &path, None).status, 403);
}

#[test]
fn a_member_who_registered_a_pigeon_as_an_admin_keeps_only_a_members_rights() {
  let path = format!("/pigeons/{}", SHARED.demoted_pigeon.id);
  assert_eq!(SHARED.demoted.call("GET", &path, None).status, 200);
  let refresh = format!("{path}/token/refresh");
  assert_eq!(SHARED.demoted.call("POST", &refresh, None).status, 403);
}

#[test]
fn an_owner_who_registered_nothing_has_every_right() {
  let path = format!("/pigeons/{}", SHARED.pigeon.id);
  let detail = SHARED.owner.call("GET", &format!("{path}/detail"), None);
  assert_eq!(detail.status, 200);
  assert_eq!(detail.body["acl"]["entity_id"], json!(SHARED.org.id));
  let batch = SHARED
    .owner
    .call("POST", "/pigeons/batch", Some(json!([SHARED.pigeon.id])));
  assert_eq!(batch.body[0]["id"], json!(SHARED.pigeon.id));
}

#[test]
fn a_pigeon_of_the_organization_lists_and_takes_no_person() {
  let path = format!("/pigeons/{}/acl", SHARED.pigeon.id);
  let only_the_org = json!([{ "entity_id": SHARED.org.id, "role": "owner" }]);
  let list = SHARED.owner.call("GET", &path, None);
  assert_eq!((list.status, list.body), (200, only_the_org.clone()));

  let grant = json!({ "entity_id": SHARED.gone.id, "role": "owner" });
  assert_eq!(SHARED.owner.call("POST", &path, Some(grant)).status, 409);
  assert_eq!(SHARED.owner.call("GET", &path, None).body, only_the_org);
}

#[test]
fn a_personal_pigeon_still_answers_to_the_people_on_its_list() {
  let owner = Person::new("personal");
  let guest = Person::new("guest");
  let pigeon = owner.new_pigeon(&owner.new_flock());
  let path = format!("/pigeons/{}", pigeon.id);
  assert_eq!(guest.call("GET", &path, None).status, 403);
  owner
    .call(
      "POST",
      &format!("{path}/acl"),
      Some(json!({ "entity_id": guest.id, "role": "member" })),
    )
    .ok();
  assert_eq!(guest.call("GET", &path, None).status, 200);
  let batch = guest.call("POST", "/pigeons/batch", Some(json!([pigeon.id])));
  assert_eq!(batch.body[0]["id"], json!(pigeon.id));
  let refresh = format!("{path}/token/refresh");
  assert_eq!(guest.call("POST", &refresh, None).status, 403);
  assert_eq!(owner.call("POST", &refresh, None).status, 200);
}
