//! Who may use a pigeon: the people of its organization by their role, whoever is on its access
//! list, and nobody else.
//!
//! In a request, `OTHER` stands for another flock of the same organization.

use rstest::rstest;
use serde_json::{Value, json};
use support::firmware::new_pigeon_for;
use support::flocks::{Caller, NO_FLOCK, Team, shared_team, stored_flock};
use support::internal::new_identity;
use support::pigeons::{Kept, NOWHERE};
use support::{Customer, Pigeon, Timed, new_customer, timed};

/// The pigeon was made by someone else, so that a manager's right comes from the organization.
#[rstest]
#[case::read("GET", "", None)]
#[case::detail("GET", "/detail", None)]
#[case::shadow("GET", "/shadow", None)]
#[case::logs("GET", "/logs", None)]
#[case::dictionary("GET", "/log-dictionary", None)]
fn everyone_in_the_organization_reads_its_pigeon(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[values(Caller::Owner, Caller::Admin, Caller::Member)] caller: Caller,
  #[case] method: &str,
  #[case] rest: &str,
  #[case] body: Option<Value>,
) {
  let (pigeon, _) = pigeon_for(team, caller);

  let reply = team.send(caller, method, &pigeon.route(rest), body.as_ref());

  assert_eq!(reply.status, 200);
  let answer = reply.json();
  match rest {
    "" => assert_eq!(answer["name"], "Porch light"),
    "/detail" => assert_eq!(answer["pigeon"]["name"], "Porch light"),
    "/shadow" => assert_eq!(answer["target_config"], r#"{"menu":"waffles"}"#),
    "/logs" => assert_eq!(answer, json!([])),
    _ => assert_eq!(answer, json!({ "build_id": "waffles" })),
  }
}

#[rstest]
#[case::edit("PUT", "", Some(json!({ "name": "Garden light" })), "the pigeon")]
#[case::configure("PUT", "/shadow", Some(json!({ "target_config": { "a": 1 } })), "the shadow")]
#[case::suspend("PUT", "/suspension", Some(json!({ "suspended": true })), "the pigeon")]
#[case::write_dictionary(
  "PUT",
  "/log-dictionary",
  Some(json!({ "version": 3 })),
  "the log dictionary"
)]
#[case::delete_dictionary("DELETE", "/log-dictionary", None, "the log dictionary")]
fn everyone_in_the_organization_changes_how_its_pigeon_is_set_up(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[values(Caller::Owner, Caller::Admin, Caller::Member)] caller: Caller,
  #[case] method: &str,
  #[case] rest: &str,
  #[case] body: Option<Value>,
  #[case] changed: &str,
) {
  let (pigeon, _) = pigeon_for(team, caller);
  let before = Kept::of(&team.owner, &pigeon);

  let reply = team.send(caller, method, &pigeon.route(rest), body.as_ref());

  assert_eq!(reply.status, 200);
  let after = Kept::of(&team.owner, &pigeon);
  assert_eq!(before.changed(&after), Some(changed));
}

/// What only a manager of the organization may do.
#[rstest]
#[case::read_access("GET", "/acl", None, None)]
#[case::move_to("PUT", "/flock", Some(json!({ "flock_id": "OTHER" })), Some("the pigeon"))]
#[case::endpoint(
  "PUT",
  "/telemetry-endpoint",
  Some(json!({ "telemetry_endpoint": { "url": NOWHERE } })),
  Some("the pigeon")
)]
fn a_manager_runs_the_organizations_pigeon_and_a_member_does_not(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[values(Caller::Owner, Caller::Admin, Caller::Member)] caller: Caller,
  #[case] method: &str,
  #[case] rest: &str,
  #[case] body: Option<Value>,
  #[case] changed: Option<&str>,
) {
  let (pigeon, other) = pigeon_for(team, caller);
  let body = body.map(|body| filled(&body, &other));
  let before = Kept::of(&team.owner, &pigeon);

  let reply = team.send(caller, method, &pigeon.route(rest), body.as_ref());

  let after = Kept::of(&team.owner, &pigeon);
  if caller == Caller::Member {
    assert_eq!(reply.status, 403);
    assert_eq!(before.changed(&after), None);
  } else {
    assert_eq!(reply.status, 200);
    assert_eq!(before.changed(&after), changed);
  }
}

/// On a pigeon of one person, because access to an organization's is not granted.
#[rstest]
fn the_owner_of_a_pigeon_grants_access_to_it_and_a_member_does_not(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[from(new_customer)] owner: Customer,
) {
  let member = &team.stranger;
  let flock = owner.new_flock("Porch lights");
  let pigeon = new_pigeon_for(&owner, &flock, "Porch light", None);
  set_up(&owner, &pigeon);
  let account = member.account_id();
  owner.grant(&pigeon, &account, "member").expect_status(200);
  let body = json!({ "entity_id": NO_FLOCK, "role": "member" });
  let before = Kept::of(&owner, &pigeon);

  let refused = member.send("POST", &pigeon.route("/acl"), Some(&body));
  let after_member = Kept::of(&owner, &pigeon);
  let granted = owner.send("POST", &pigeon.route("/acl"), Some(&body));
  let after_owner = Kept::of(&owner, &pigeon);

  assert_eq!(refused.status, 403);
  assert_eq!(before.changed(&after_member), None);
  assert_eq!(granted.status, 200);
  assert_eq!(before.changed(&after_owner), Some("the access list"));
}

/// Nobody can read the pigeon after its deletion, so this is apart from the others.
#[rstest]
#[case(Caller::Owner, 200, 401)]
#[case(Caller::Admin, 200, 401)]
#[case(Caller::Member, 403, 200)]
fn a_manager_deletes_the_organizations_pigeon_and_a_member_does_not(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] caller: Caller,
  #[case] status: u16,
  #[case] device: u16,
) {
  let (pigeon, _) = pigeon_for(team, caller);

  let reply = team.send(caller, "DELETE", &pigeon.route(""), None);

  assert_eq!(reply.status, status);
  assert_eq!(pigeon.send("GET", "/shadow", None).status, device);
}

/// 200 and a new token for a manager, who may also run commands: with no device connected, a
/// command that is allowed is a 409.
#[rstest]
#[case(Caller::Owner, 409, 200, 401)]
#[case(Caller::Admin, 409, 200, 401)]
#[case(Caller::Member, 403, 403, 200)]
fn a_manager_commands_a_device_and_renews_its_token_and_a_member_does_not(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] caller: Caller,
  #[case] command: u16,
  #[case] refresh: u16,
  #[case] old_token: u16,
) {
  let (pigeon, _) = pigeon_for(team, caller);

  let shell = json!({ "cmd": "help" });
  let commanded = team.send(caller, "POST", &pigeon.route("/shell"), Some(&shell));
  let refreshed = team.send(caller, "POST", &pigeon.route("/token/refresh"), None);

  assert_eq!((commanded.status, refreshed.status), (command, refresh));
  assert_eq!(pigeon.send("GET", "/shadow", None).status, old_token);
}

/// The stranger names a flock they own, so that only the pigeon is not theirs.
#[rstest]
#[case::read("GET", "", None)]
#[case::detail("GET", "/detail", None)]
#[case::edit("PUT", "", Some(json!({ "name": "Garden light" })))]
#[case::move_to("PUT", "/flock", Some(json!({ "flock_id": "OTHER" })))]
#[case::suspend("PUT", "/suspension", Some(json!({ "suspended": true })))]
#[case::resume("PUT", "/suspension", Some(json!({ "suspended": false })))]
#[case::delete("DELETE", "", None)]
#[case::access("GET", "/acl", None)]
#[case::grant("POST", "/acl", Some(json!({ "entity_id": NO_FLOCK, "role": "owner" })))]
#[case::shadow("GET", "/shadow", None)]
#[case::configure("PUT", "/shadow", Some(json!({ "target_config": { "a": 1 } })))]
#[case::command("POST", "/shell", Some(json!({ "cmd": "help" })))]
#[case::endpoint(
  "PUT",
  "/telemetry-endpoint",
  Some(json!({ "telemetry_endpoint": { "url": NOWHERE } }))
)]
#[case::logs("GET", "/logs", None)]
#[case::read_dictionary("GET", "/log-dictionary", None)]
#[case::write_dictionary("PUT", "/log-dictionary", Some(json!({ "version": 3 })))]
#[case::delete_dictionary("DELETE", "/log-dictionary", None)]
fn nobody_else_uses_a_pigeon(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] method: &str,
  #[case] rest: &str,
  #[case] body: Option<Value>,
) {
  let (pigeon, _) = pigeon_for(team, Caller::Member);
  let flock = team.stranger.new_flock("Garden lights");
  let body = body.map(|body| filled(&body, &flock));
  let before = Kept::of(&team.owner, &pigeon);

  let route = pigeon.route(rest);
  let signed_out = team.send(Caller::SignedOut, method, &route, body.as_ref());
  let stranger = team.send(Caller::Stranger, method, &route, body.as_ref());

  assert_eq!((signed_out.status, stranger.status), (401, 403));
  for reply in [&signed_out, &stranger] {
    let shown = reply.text.contains("waffles") || reply.text.contains("Porch");
    assert!(!shown, "the refusal shows the pigeon");
  }
  assert_eq!(before.changed(&Kept::of(&team.owner, &pigeon)), None);
}

/// Managing the organization gives no right to what its members keep to themselves. One pigeon for
/// all the requests, because the member's own account has room for ten.
#[rstest]
fn a_manager_does_not_use_a_members_own_pigeon(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.member.new_flock("Porch lights");
  let pigeon = new_pigeon_for(&team.member, &flock, "Porch light", None);
  set_up(&team.member, &pigeon);
  let before = Kept::of(&team.member, &pigeon);
  let requests = [
    ("GET", "", None),
    ("GET", "/shadow", None),
    ("GET", "/log-dictionary", None),
    ("GET", "/acl", None),
    ("PUT", "", Some(json!({ "name": "Garden light" }))),
    (
      "PUT",
      "/shadow",
      Some(json!({ "target_config": { "a": 1 } })),
    ),
    ("PUT", "/suspension", Some(json!({ "suspended": true }))),
    ("DELETE", "", None),
  ];

  let mut statuses = Vec::new();
  for caller in [Caller::Owner, Caller::Admin] {
    for (method, rest, body) in &requests {
      let reply = team.send(caller, method, &pigeon.route(rest), body.as_ref());
      statuses.push(reply.status);
    }
  }
  let after = Kept::of(&team.member, &pigeon);
  let gone = team.member.send("DELETE", &pigeon.route(""), None);
  gone.expect_status(200);

  assert_eq!(statuses, [403; 16]);
  assert_eq!(before.changed(&after), None);
}

/// The document gives a meaning to the roles `owner` and `viewer` alone. A viewer only reads, and
/// any other role makes a member, who may change the config and suspend the pigeon.
#[rstest]
#[case("member", 200)]
#[case("viewer", 403)]
#[case("Owner", 200)]
fn a_friend_with_access_uses_a_pigeon_but_does_not_run_it(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[from(new_customer)] owner: Customer,
  #[case] role: &str,
  #[case] change: u16,
) {
  let friend = &team.stranger;
  let flock = owner.new_flock("Porch lights");
  let pigeon = new_pigeon_for(&owner, &flock, "Porch light", None);
  set_up(&owner, &pigeon);
  assert_eq!(friend.send("GET", &pigeon.route(""), None).status, 403);
  let account = friend.account_id();
  owner.grant(&pigeon, &account, role).expect_status(200);

  let detail = friend.read(&pigeon.route("/detail"));
  assert_eq!(detail["pigeon"]["name"], "Porch light");
  assert_eq!(detail["acl"], json!({ "entity_id": account, "role": role }));
  let config = json!({ "brightness": 40 });
  let configured = friend.configure(&pigeon, &config);
  assert_eq!(configured.status, change);
  let target = if change == 200 {
    config
  } else {
    json!({ "menu": "waffles" })
  };
  assert_eq!(pigeon.target(), target);

  let before = Kept::of(&owner, &pigeon);
  let requests = [
    ("GET", "/acl", None),
    (
      "POST",
      "/acl",
      Some(json!({ "entity_id": account, "role": "owner" })),
    ),
    ("POST", "/shell", Some(json!({ "cmd": "help" }))),
    ("DELETE", "", None),
  ];
  for (method, rest, body) in requests {
    let reply = friend.send(method, &pigeon.route(rest), body.as_ref());
    assert_eq!(reply.status, 403, "{method} {rest}");
  }
  assert_eq!(before.changed(&Kept::of(&owner, &pigeon)), None);

  let suspended = json!({ "suspended": true });
  let suspended = friend.send("PUT", &pigeon.route("/suspension"), Some(&suspended));
  assert_eq!(suspended.status, change);
  let changed = (change == 200).then_some("the pigeon");
  assert_eq!(before.changed(&Kept::of(&owner, &pigeon)), changed);
}

#[rstest]
fn a_friend_made_an_owner_runs_a_pigeon(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[from(new_customer)] owner: Customer,
) {
  let friend = &team.stranger;
  let flock = owner.new_flock("Porch lights");
  let pigeon = new_pigeon_for(&owner, &flock, "Porch light", None);
  set_up(&owner, &pigeon);
  let account = friend.account_id();
  let granted = owner.grant(&pigeon, &account, "owner");
  granted.expect_status(200);

  let rows = friend.access_list(&pigeon);
  assert!(rows.contains(&json!({ "entity_id": account, "role": "owner" })));
  let suspended = json!({ "suspended": true });
  let suspended = friend.send("PUT", &pigeon.route("/suspension"), Some(&suspended));
  assert_eq!(suspended.status, 200);
  let command = json!({ "cmd": "help" });
  let command = friend.send("POST", &pigeon.route("/shell"), Some(&command));
  assert_eq!(command.status, 409);
  let deleted = friend.send("DELETE", &pigeon.route(""), None);
  assert_eq!(deleted.status, 200);
  assert_eq!(pigeon.send("GET", "/shadow", None).status, 401);
}

/// A role on the organization's own row holds for its managers too.
#[rstest]
fn an_organization_let_in_as_a_member_does_not_run_a_pigeon(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.stranger;
  let flock = owner.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &flock, "Porch light", None);
  owner.grant(&pigeon, &team.org, "member").expect_status(200);
  let before = Kept::of(owner, &pigeon);

  let read = [&team.admin, &team.member].map(|one| one.send("GET", &pigeon.route(""), None).status);
  let deleted = team.admin.send("DELETE", &pigeon.route(""), None);
  let access = team.admin.send("GET", &pigeon.route("/acl"), None);
  let after = Kept::of(owner, &pigeon);
  let gone = owner.send("DELETE", &pigeon.route(""), None);
  gone.expect_status(200);

  assert_eq!(read, [200, 200]);
  assert_eq!((deleted.status, access.status), (403, 403));
  assert_eq!(before.changed(&after), None);
}

/// The organization's row for everyone in it, as `member` for someone without an owner's rights,
/// and never the row of the admin who registered the pigeon.
#[rstest]
fn the_detail_shows_the_callers_own_access_alone(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(&team.admin, &flock, "Porch light", None);
  let access = |customer: &Customer| customer.read(&pigeon.route("/detail"))["acl"].clone();

  let organizations = json!({ "entity_id": team.org, "role": "owner" });
  assert_eq!(access(&team.admin), organizations);
  let members = json!({ "entity_id": team.org, "role": "member" });
  assert_eq!(access(&team.member), members);
}

#[rstest]
#[case(Caller::Owner)]
#[case(Caller::Admin)]
fn a_managers_new_pigeon_is_theirs_and_the_organizations(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] caller: Caller,
) {
  let customer = team.customer(caller).expect("the caller is signed in");
  let flock = team.new_flock("Porch lights");

  let pigeon = new_pigeon_for(customer, &flock, "Porch light", None);

  let expected = [json!({ "entity_id": team.org, "role": "owner" })];
  assert_eq!(customer.access_list(&pigeon), expected);
  let listed = team.member.listed(&flock).expect("a member sees the flock");
  assert_eq!(listed["pigeon_ids"], json!([pigeon.id]));
}

/// A plain member may not add to the organization's flock, nor its managers to a member's own.
#[rstest]
#[case::a_member(Caller::Member, true, 403)]
#[case::a_stranger(Caller::Stranger, true, 403)]
#[case::nobody(Caller::SignedOut, true, 401)]
#[case::the_owner_in_a_members_flock(Caller::Owner, false, 403)]
#[case::a_stranger_in_a_members_flock(Caller::Stranger, false, 403)]
#[case::nobody_in_a_members_flock(Caller::SignedOut, false, 401)]
fn nobody_else_puts_a_pigeon_into_a_flock(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] caller: Caller,
  #[case] in_organization: bool,
  #[case] status: u16,
) {
  let flock = if in_organization {
    team.new_flock("Porch lights")
  } else {
    team.member.new_flock("Porch lights")
  };
  let body = json!({
    "flock_id": flock, "connector": { "Https": { "endpoint": "", "token": "" } }
  });

  let reply = team.send(caller, "POST", "/flock/pigeons", Some(&body));

  assert_eq!(reply.status, status);
  let listed = team.member.listed(&flock).expect("the flock is listed");
  assert_eq!(listed["pigeon_ids"], json!([]));
}

#[rstest]
fn no_pigeon_is_made_in_a_flock_that_does_not_exist(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = new_identity();
  let body = json!({
    "flock_id": flock, "connector": { "Https": { "endpoint": "", "token": "" } }
  });

  let reply = team.owner.send("POST", "/flock/pigeons", Some(&body));

  assert_eq!(reply.status, 403);
  assert_eq!(stored_flock(&flock), None);
}

/// A pigeon of the organization that this caller did not make, and another of its flocks.
fn pigeon_for(team: &Team, caller: Caller) -> (Pigeon, String) {
  let maker = if caller == Caller::Admin {
    &team.owner
  } else {
    &team.admin
  };
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(maker, &flock, "Porch light", None);
  set_up(maker, &pigeon);
  (pigeon, team.new_flock("Garden lights"))
}

/// Gives a pigeon a config and a log dictionary with a word to look for.
fn set_up(owner: &Customer, pigeon: &Pigeon) {
  let config = json!({ "menu": "waffles" });
  owner.configure(pigeon, &config).expect_status(200);
  let dictionary = br#"{"build_id":"waffles"}"#;
  owner
    .send_bytes("PUT", &pigeon.route("/log-dictionary"), dictionary)
    .expect_status(200);
}

fn filled(body: &Value, other: &str) -> Value {
  let text = body.to_string().replace("OTHER", other);
  serde_json::from_str(&text).expect("the body stays JSON")
}
