//! Who may use a flock: its owner, the people of the organization it belongs to, and nobody else.

use rstest::rstest;
use serde_json::{Value, json};
use support::db::db;
use support::flocks::{Caller, Team, inside, shared_team, stored_flock};
use support::{Timed, timed};

const LAYER: &str = "waffles";

#[rstest]
#[case(Caller::Owner)]
#[case(Caller::Admin)]
#[case(Caller::Member)]
fn everyone_in_the_organization_reads_its_flock(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] caller: Caller,
) {
  let flock = configured_flock(team);
  let pigeon = team.new_pigeon(&flock);
  let customer = team.customer(caller).expect("the caller is signed in");

  let listed = customer.listed(&flock).expect("the flock is listed");
  let config = customer.flock_config(&flock);
  let versions = customer.send("GET", &format!("/flocks/{flock}/shadow/versions"), None);

  assert_eq!(listed["org_id"], team.org);
  assert_eq!(listed["pigeon_ids"], json!([pigeon.id]));
  assert_eq!(inside(&config["target_config"]), json!({ "menu": LAYER }));
  let versions = versions.expect_status(200).json();
  assert_eq!(versions["pigeons"][0]["pigeon_id"], pigeon.id);
}

#[rstest]
#[case(Caller::Owner)]
#[case(Caller::Admin)]
fn a_manager_changes_and_deletes_the_organizations_flock(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] caller: Caller,
) {
  let flock = configured_flock(team);
  let customer = team.customer(caller).expect("the caller is signed in");

  customer.configure_flock(&flock, 1, &json!({ "menu": "soup" }));
  let config = team.member.flock_config(&flock);
  let deleted = customer.send("DELETE", &format!("/flocks/{flock}"), None);

  assert_eq!(inside(&config["target_config"]), json!({ "menu": "soup" }));
  assert_eq!(deleted.status, 200);
  assert_eq!(stored_flock(&flock), None);
}

/// A flock is either the owner's own or the organization's. The stranger names an organization
/// they manage, so that only the flock is not theirs.
#[rstest]
#[case::delete("DELETE", "", None)]
#[case::transfer("POST", "/transfer", Some(json!({ "org_id": "ORG" })))]
#[case::read_config("GET", "/config", None)]
#[case::write_config(
  "PUT",
  "/config",
  Some(json!({ "target_config": { "menu": "soup" }, "config_version": 1 }))
)]
#[case::versions("GET", "/shadow/versions?keys=menu", None)]
fn nobody_else_uses_a_flock(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[values(Caller::Stranger, Caller::SignedOut)] caller: Caller,
  #[values(true, false)] in_organization: bool,
  #[case] method: &str,
  #[case] route: &str,
  #[case] mut body: Option<Value>,
) {
  let flock = if in_organization {
    configured_flock(team)
  } else {
    let flock = team.owner.new_flock("Porch lights");
    let config = json!({ "menu": LAYER });
    team.owner.configure_flock(&flock, 0, &config);
    flock
  };
  if let Some(body) = &mut body
    && body["org_id"] == "ORG"
  {
    body["org_id"] = json!(team.strangers_org);
  }
  let before = stored_flock(&flock);
  let route = format!("/flocks/{flock}{route}");

  let reply = team.send(caller, method, &route, body.as_ref());

  let refused = match (caller, in_organization, method) {
    (Caller::SignedOut, _, _) => vec![401],
    // The flock has an organization, which the document answers with its own status.
    (_, true, "POST") => vec![403, 409],
    _ => vec![403],
  };
  assert!(
    refused.contains(&reply.status),
    "the status is {}",
    reply.status
  );
  assert!(!reply.text.contains(LAYER), "the refusal shows the config");
  assert_eq!(stored_flock(&flock), before);
}

#[rstest]
#[case::delete("DELETE", "", None)]
#[case::write_config(
  "PUT",
  "/config",
  Some(json!({ "target_config": { "menu": "soup" }, "config_version": 1 }))
)]
fn a_plain_member_does_not_change_the_organizations_flock(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] method: &str,
  #[case] route: &str,
  #[case] body: Option<Value>,
) {
  let flock = configured_flock(team);
  let before = stored_flock(&flock);

  let reply = team
    .member
    .send(method, &format!("/flocks/{flock}{route}"), body.as_ref());

  assert_eq!(reply.status, 403);
  assert_eq!(stored_flock(&flock), before);
}

#[rstest]
fn a_personal_flock_is_seen_by_its_owner_alone(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.member.new_flock("Porch lights");

  assert!(team.member.listed(&flock).is_some(), "its owner sees it");
  for caller in [Caller::Owner, Caller::Admin, Caller::Stranger] {
    let customer = team.customer(caller).expect("the caller is signed in");
    assert_eq!(customer.listed(&flock), None, "what the {caller:?} sees");
    let config = customer.send("GET", &format!("/flocks/{flock}/config"), None);
    assert_eq!(config.status, 403, "the config for the {caller:?}");
  }
}

/// Managing the organization gives no right to what its members keep to themselves.
#[rstest]
#[case::delete("DELETE", "", None)]
#[case::write_config(
  "PUT",
  "/config",
  Some(json!({ "target_config": { "menu": "soup" }, "config_version": 1 }))
)]
#[case::versions("GET", "/shadow/versions?keys=menu", None)]
fn a_manager_does_not_use_a_members_personal_flock(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[values(Caller::Owner, Caller::Admin)] caller: Caller,
  #[case] method: &str,
  #[case] route: &str,
  #[case] body: Option<Value>,
) {
  let flock = team.member.new_flock("Porch lights");
  let config = json!({ "menu": LAYER });
  team.member.configure_flock(&flock, 0, &config);
  let before = stored_flock(&flock);

  let route = format!("/flocks/{flock}{route}");
  let reply = team.send(caller, method, &route, body.as_ref());

  assert_eq!(reply.status, 403);
  assert!(!reply.text.contains(LAYER), "the refusal shows the config");
  assert_eq!(stored_flock(&flock), before);
}

#[rstest]
fn an_organizations_flock_is_not_listed_for_a_stranger(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");

  assert!(team.member.listed(&flock).is_some(), "a member sees it");
  assert_eq!(team.stranger.listed(&flock), None);
}

#[rstest]
fn a_signed_out_caller_makes_no_flock(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let name = format!("Porch lights of nobody at {}", team.org);
  let body = json!({ "name": name });

  let reply = team.send(Caller::SignedOut, "POST", "/flocks", Some(&body));

  assert_eq!(reply.status, 401);
  let made = db().query_one("SELECT count(*) FROM flocks WHERE name = $1", &[&name]);
  let made: i64 = made.expect("the flocks can be counted").get(0);
  assert_eq!(made, 0);
}

/// A flock of the organization whose config, at version 1, holds a word to look for.
fn configured_flock(team: &Team) -> String {
  let flock = team.new_flock("Porch lights");
  let config = json!({ "menu": LAYER });
  team.owner.configure_flock(&flock, 0, &config);
  flock
}
