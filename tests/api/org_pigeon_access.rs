//! Who reaches an organization's pigeon: whoever has a role in the organization now, and nobody
//! else, whoever registered it and whoever is on its access list.
//!
//! What each role may do with a pigeon somebody else registered is in `pigeon_access.rs`.

use rstest::rstest;
use serde_json::{Value, json};
use support::alerts::{alert, too_hot};
use support::db::db;
use support::firmware::new_pigeon_for;
use support::flocks::{Caller, NO_FLOCK, Team, shared_team};
use support::pigeons::{Kept, NOWHERE};
use support::{Customer, Pigeon, Timed, new_pigeon, timed};

/// `OWN` stands for a flock of their own, so that only the pigeon is not theirs.
#[rstest]
#[case::read("GET", "", None)]
#[case::detail("GET", "/detail", None)]
#[case::telemetry("GET", "/telemetry", None)]
#[case::logs("GET", "/logs", None)]
#[case::read_dictionary("GET", "/log-dictionary", None)]
#[case::shadow("GET", "/shadow", None)]
#[case::firmware("GET", "/firmware", None)]
#[case::alerts("GET", "/alerts", None)]
#[case::alert_states("GET", "/alerts/state", None)]
#[case::access("GET", "/acl", None)]
#[case::edit("PUT", "", Some(json!({ "name": "Garden light" })))]
#[case::configure("PUT", "/shadow", Some(json!({ "target_config": { "a": 1 } })))]
#[case::move_to("PUT", "/flock", Some(json!({ "flock_id": "OWN" })))]
#[case::suspend("PUT", "/suspension", Some(json!({ "suspended": true })))]
#[case::endpoint(
  "PUT",
  "/telemetry-endpoint",
  Some(json!({ "telemetry_endpoint": { "url": NOWHERE } }))
)]
#[case::write_dictionary("PUT", "/log-dictionary", Some(json!({ "version": 3 })))]
#[case::command("POST", "/shell", Some(json!({ "cmd": "help" })))]
#[case::refresh("POST", "/token/refresh", None)]
#[case::grant("POST", "/acl", Some(json!({ "entity_id": NO_FLOCK, "role": "owner" })))]
#[case::make_an_alert("POST", "/alerts", Some(alert(&too_hot())))]
#[case::delete("DELETE", "", None)]
#[case::delete_dictionary("DELETE", "/log-dictionary", None)]
fn someone_removed_is_refused_on_a_pigeon_they_registered(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] method: &str,
  #[case] rest: &str,
  #[case] mut body: Option<Value>,
) {
  let org = team.new_org_of_the_owner();
  org.let_in(&team.admin, "admin");
  let pigeon = org.new_pigeon_by(&team.admin);
  let dictionary = json!({ "build_id": "waffles" });
  let route = pigeon.route("/log-dictionary");
  let uploaded = team.admin.send("PUT", &route, Some(&dictionary));
  uploaded.expect_status(200);
  if rest == "/flock" {
    body = Some(json!({ "flock_id": team.admin.new_flock("Garden lights") }));
  }
  org.remove(&team.admin);
  let kept = || {
    let alerts = team.owner.read(&pigeon.route("/alerts"));
    (Kept::of(&team.owner, &pigeon), alerts)
  };
  let before = kept();

  let reply = team.admin.send(method, &pigeon.route(rest), body.as_ref());

  assert_eq!(reply.status, 403);
  let after = kept();
  assert_eq!(before.0.changed(&after.0), None);
  assert_eq!(before.1, after.1, "the alerts");
}

#[rstest]
fn someone_made_a_member_keeps_only_a_members_rights_on_a_pigeon_they_registered(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  org.let_in(&team.admin, "admin");
  let pigeon = org.new_pigeon_by(&team.admin);

  org.give_role(&team.admin, "member");

  has_a_members_rights(team, &team.admin, &pigeon);
}

#[rstest]
fn someone_who_rejoins_gets_only_the_new_role(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  org.let_in(&team.admin, "admin");
  let pigeon = org.new_pigeon_by(&team.admin);
  org.remove(&team.admin);

  org.let_in(&team.admin, "member");

  has_a_members_rights(team, &team.admin, &pigeon);
}

/// Even a guest who ran the pigeon as an owner, and even whoever moved it.
#[rstest]
fn a_guest_loses_a_pigeon_that_moves_into_an_organization(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let (mover, guest, others) = (&team.admin, &team.member, &team.stranger);
  let org = team.new_org_of_the_owner();
  org.let_in(mover, "admin");
  let flock = mover.new_flock("Porch lights");
  let pigeon = new_pigeon_for(mover, &flock, "Porch light", None);
  for entity in [&team.user_id(guest), &team.strangers_org] {
    mover.grant(&pigeon, entity, "owner").expect_status(200);
  }
  let read = |who: &Customer| who.send("GET", &pigeon.route(""), None).status;
  assert_eq!([mover, guest, others].map(read), [200, 200, 200]);

  mover.transfer(&flock, &org.id).expect_status(200);

  assert_eq!([mover, guest, others].map(read), [200, 403, 403]);
  org.remove(mover);
  assert_eq!(read(mover), 403);
  assert_eq!(read(&team.owner), 200);
}

#[rstest]
fn someone_removed_finds_no_pigeon_of_the_organization_in_a_list(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  org.let_in(&team.admin, "admin");
  let pigeon = org.new_pigeon_by(&team.admin);
  let own = new_pigeon(&team.admin);
  let ids = [pigeon.id.as_str(), &own.id];
  let mut both = ids.map(str::to_owned);
  both.sort_unstable();
  let before = listed(&team.admin, &ids);
  org.remove(&team.admin);

  let after = listed(&team.admin, &ids);
  // Their own account has room for ten.
  let gone = team.admin.send("DELETE", &own.route(""), None);
  gone.expect_status(200);

  assert_eq!(before, [both.to_vec(), both.to_vec()]);
  assert_eq!(after, [[own.id.as_str()], [own.id.as_str()]]);
}

#[rstest]
#[case::the_owner(Caller::Owner, 409)]
#[case::an_admin(Caller::Admin, 409)]
#[case::a_member(Caller::Member, 403)]
#[case::the_stranger(Caller::Stranger, 403)]
fn nobody_is_let_in_to_an_organizations_pigeon_one_by_one(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] caller: Caller,
  #[case] status: u16,
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));
  let stranger = team.stranger.account_id();
  let before = Kept::of(&team.owner, &pigeon);

  for role in ["member", "owner"] {
    let grant = json!({ "entity_id": stranger, "role": role });
    let reply = team.send(caller, "POST", &pigeon.route("/acl"), Some(&grant));

    assert_eq!(reply.status, status, "as {role}");
    assert_eq!(before.changed(&Kept::of(&team.owner, &pigeon)), None);
    let read = team.stranger.send("GET", &pigeon.route(""), None);
    assert_eq!(read.status, 403, "the stranger after a grant as {role}");
  }
}

/// The admin who registered it has a row of their own, which is not shown because it opens nothing.
/// A plain member sees the organization's row as `member` in the detail.
#[rstest]
fn the_access_list_of_an_organizations_pigeon_is_the_organization(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(&team.admin, &flock, "Porch light", None);
  let organization = json!({ "entity_id": team.org, "role": "owner" });

  for manager in [&team.owner, &team.admin] {
    let list = manager.read(&pigeon.route("/acl"));
    assert_eq!(list, json!([organization]));
  }
  let member = json!({ "entity_id": team.org, "role": "member" });
  for (person, shown) in [
    (&team.owner, &organization),
    (&team.admin, &organization),
    (&team.member, &member),
  ] {
    let detail = person.read(&pigeon.route("/detail"));
    assert_eq!(&detail["acl"], shown);
  }
}

/// The database says whose a pigeon is. With its row deleted there, a person's own row in the
/// access list opens the pigeon only if it is the only one.
#[rstest]
#[case::their_own(of_one_person, 200)]
#[case::their_own_with_a_guest(with_a_guest, 403)]
#[case::an_organizations(of_an_organization_they_left, 403)]
fn a_pigeon_the_lists_do_not_hold_opens_only_to_its_only_person(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] set_up: fn(&Team) -> (Pigeon, Vec<&Customer>),
  #[case] status: u16,
) {
  let (pigeon, people) = set_up(team);

  let deleted = db().execute("DELETE FROM pigeons WHERE id = $1", &[&pigeon.id]);
  assert_eq!(deleted.expect("a row can be deleted"), 1);

  let read = |who: &&Customer| who.send("GET", &pigeon.route(""), None).status;
  let statuses: Vec<_> = people.iter().map(read).collect();
  assert_eq!(statuses, vec![status; people.len()]);
}

fn of_one_person(team: &Team) -> (Pigeon, Vec<&Customer>) {
  (new_pigeon(&team.member), vec![&team.member])
}

fn with_a_guest(team: &Team) -> (Pigeon, Vec<&Customer>) {
  let (owner, guest) = (&team.member, &team.admin);
  let pigeon = new_pigeon(owner);
  let account = team.user_id(guest);
  owner.grant(&pigeon, &account, "owner").expect_status(200);
  guest.read(&pigeon.route(""));
  (pigeon, vec![owner, guest])
}

fn of_an_organization_they_left(team: &Team) -> (Pigeon, Vec<&Customer>) {
  let org = team.new_org_of_the_owner();
  org.let_in(&team.admin, "admin");
  let pigeon = org.new_pigeon_by(&team.admin);
  org.remove(&team.admin);
  (pigeon, vec![&team.admin])
}

/// The admin finds it by that id first, so that the refusal is not one of an unknown id.
#[rstest]
fn an_id_in_capitals_is_the_same_pigeon(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  org.let_in(&team.admin, "admin");
  let pigeon = org.new_pigeon_by(&team.admin);
  let capitals = pigeon.id.to_uppercase();
  assert_ne!(capitals, pigeon.id);
  let route = format!("/pigeons/{capitals}");
  let read = || team.admin.send("GET", &route, None).status;
  // The document does not say in which letters a list gives the id.
  let found = || listed(&team.admin, &[&capitals]).map(|ids| ids.join(" ").to_lowercase());
  assert_eq!(read(), 200);
  assert_eq!(found(), [pigeon.id.as_str(); 2]);

  org.remove(&team.admin);

  assert_eq!(read(), 403);
  assert_eq!(found(), ["", ""]);
}

/// The test's own SQL gives the flock to the organization, so nothing tells the pigeon itself.
#[rstest]
fn a_manager_runs_a_pigeon_whose_object_lacks_the_organization(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let flock = team.admin.new_flock("Porch lights");
  let pigeon = new_pigeon_for(&team.admin, &flock, "Porch light", None);
  let given = db().execute(
    "UPDATE flocks SET org_id = $2::text::uuid WHERE id = $1::text::uuid",
    &[&flock, &org.id],
  );
  assert_eq!(given.expect("a flock can be given away"), 1);

  let read = team.owner.send("GET", &pigeon.route(""), None);
  let refreshed = team
    .owner
    .send("POST", &pigeon.route("/token/refresh"), None);

  assert_eq!((read.status, refreshed.status), (200, 200));
  let old_token = pigeon.send("GET", "/shadow", None);
  assert_eq!(old_token.status, 401);
}

/// Someone who registered this pigeon reads it, changes its config and suspends it, and is refused
/// what only a manager may do.
#[track_caller]
fn has_a_members_rights(team: &Team, customer: &Customer, pigeon: &Pigeon) {
  let config = json!({ "target_config": { "brightness": 40 } });
  let suspended = json!({ "suspended": true });
  let grant = json!({ "entity_id": NO_FLOCK, "role": "member" });
  let command = json!({ "cmd": "help" });
  let ask = |(method, rest, body): (&str, &str, Option<&Value>)| {
    let reply = customer.send(method, &pigeon.route(rest), body);
    format!("{method} {rest}: {}", reply.status)
  };

  let allowed = [
    ("GET", "", None),
    ("GET", "/detail", None),
    ("GET", "/telemetry", None),
    ("GET", "/logs", None),
    ("GET", "/shadow", None),
    ("GET", "/firmware", None),
    ("GET", "/alerts", None),
    ("GET", "/alerts/state", None),
    ("PUT", "/shadow", Some(&config)),
    ("PUT", "/suspension", Some(&suspended)),
  ];
  assert_eq!(
    allowed.map(ask),
    allowed.map(|(method, rest, _)| format!("{method} {rest}: 200"))
  );

  let before = Kept::of(&team.owner, pigeon);
  let refused = [
    ("GET", "/acl", None),
    ("POST", "/acl", Some(&grant)),
    ("POST", "/shell", Some(&command)),
    ("POST", "/token/refresh", None),
    ("DELETE", "", None),
  ];
  assert_eq!(
    refused.map(ask),
    refused.map(|(method, rest, _)| format!("{method} {rest}: 403"))
  );
  assert_eq!(before.changed(&Kept::of(&team.owner, pigeon)), None);
}

/// The ids in the answers of the two routes that read many pigeons, each sorted.
fn listed(customer: &Customer, ids: &[&str]) -> [Vec<String>; 2] {
  [
    ("/pigeons/batch", json!(ids), "id"),
    (
      "/pigeons/batch/telemetry",
      json!({ "ids": ids }),
      "pigeon_id",
    ),
  ]
  .map(|(route, body, field)| {
    let list = customer.send("POST", route, Some(&body));
    let list = list.expect_status(200).json();
    let list = list.as_array().expect("the answer is a list");
    let id = |one: &Value| one[field].as_str().expect("an id is text").to_owned();
    let mut found: Vec<_> = list.iter().map(id).collect();
    found.sort_unstable();
    found
  })
}
