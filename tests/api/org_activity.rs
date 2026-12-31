//! What an organization's activity record holds, `GET /orgs/:org_id/activity`.
//!
//! The document names one action, `pigeon_deleted`, so an entry is told by its place in the order,
//! by who made it and by what it names.

use rstest::rstest;
use serde_json::{Value, json};
use support::alerts::{alert, alert_route, flock_alerts, too_hot};
use support::dashboards::{dashboard, id_in, layout, note};
use support::db::unix_seconds;
use support::firmware::{BOARD, id_of, new_pigeon_for};
use support::flock_firmware::takes;
use support::flocks::{Caller, Team, shared_team};
use support::http::send_bytes;
use support::org_firmware::{bind, release};
use support::orgs::Org;
use support::pigeons::{Kept, NOWHERE};
use support::roles::{Roles, shared_roles};
use support::stack::api;
use support::timing::now;
use support::{Customer, Image, Pigeon, Timed, db, timed};

/// The version of the images here. No name, key or role holds it.
const VERSION: &str = "4.7.2";

/// Seconds the clocks of the test and of the database may differ.
const CLOCKS: i64 = 2;

/// One change and what its entry has to say.
struct Change {
  what: &'static str,
  who: Caller,
  /// What `subject_id` may be.
  ids: Vec<Value>,
  /// The `subject`, unless the document leaves it open.
  name: Option<String>,
  /// What stands in `subject` or in `detail`: the document does not say in which.
  holds: Option<&'static str>,
  /// The `action`, where the document names it.
  action: Option<&'static str>,
}

/// The newest entry before the changes, and the changes in the order they were made.
type Changes = (Option<String>, Vec<Change>);

/// In each case people of the organization make one change after the other.
#[rstest]
#[case::a_pigeon(change_a_pigeon)]
#[case::flocks_and_firmware(change_flocks_and_firmware)]
#[case::alerts_and_dashboards(change_alerts_and_dashboards)]
#[case::the_organization(change_the_organization)]
fn each_change_is_recorded_with_who_made_it_and_what_it_touched(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] make_changes: fn(&Org) -> Changes,
) {
  let org = team.new_org();
  let people = [Caller::Owner, Caller::Admin, Caller::Member].map(|caller| {
    let customer = team.customer(caller).expect("they are signed in");
    (caller, team.user_id(customer), &customer.email)
  });
  let before = now();

  let (noted, changes) = make_changes(&org);

  let after = now();
  let entries = org.entries_after(noted.as_deref(), changes.len());
  assert_eq!(entries.len(), changes.len(), "one entry for each change");
  for (entry, change) in entries.iter().rev().zip(&changes) {
    let what = change.what;
    let who = people.iter().find(|(caller, ..)| *caller == change.who);
    let (_, account, address) = who.expect("they are in the organization");
    assert_eq!(entry["user_id"], account.as_str(), "who made {what}");
    assert_eq!(entry["email"], address.as_str(), "the address at {what}");
    assert_eq!(entry["went_through"], true, "{what}");
    let at = unix_seconds(entry["at"].as_str().expect("a time is text"));
    let time = before - CLOCKS..=after + CLOCKS;
    assert!(time.contains(&at), "{what} at {at}, not in {time:?}");
    let id = &entry["subject_id"];
    assert!(change.ids.contains(id), "{what} was done to {id}");
    if let Some(name) = &change.name {
      assert_eq!(entry["subject"], name.as_str(), "the name at {what}");
    }
    if let Some(text) = change.holds {
      assert!(says(entry, text), "{text} is not in the entry of {what}");
    }
    assert_has_an_action(entry);
    if let Some(action) = change.action {
      assert_eq!(entry["action"], action, "{what}");
    }
  }
}

fn change_a_pigeon(org: &Org) -> Changes {
  let team = org.team;
  let [from, to] = ["Porch lights", "Garden lights"].map(|name| org.new_flock(name));
  let noted = org.newest_entry();

  let pigeon = new_pigeon_for(&team.admin, &from, "Porch light", None);
  let send = |who, method, rest, body: Option<Value>| {
    let reply = team.send(who, method, &pigeon.route(rest), body.as_ref());
    reply.expect_status(200);
  };
  let (owner, member) = (Caller::Owner, Caller::Member);
  send(member, "PUT", "", Some(json!({ "name": "Alder" })));
  let suspended = json!({ "suspended": true });
  send(member, "PUT", "/suspension", Some(suspended));
  send(owner, "PUT", "/flock", Some(json!({ "flock_id": to })));
  let endpoint = json!({ "telemetry_endpoint": { "url": NOWHERE } });
  send(owner, "PUT", "/telemetry-endpoint", Some(endpoint));
  send(owner, "POST", "/token/refresh", None);
  let dictionary = json!({ "version": 3 });
  send(member, "PUT", "/log-dictionary", Some(dictionary));
  send(member, "DELETE", "/log-dictionary", None);
  send(owner, "DELETE", "", None);

  let done = |what, who| change(what, who, &pigeon.id, "Alder");
  let changes = vec![
    made("the pigeon", Caller::Admin, "Porch light"),
    // Whether the name at the time is the old or the new one is not said.
    Change {
      name: None,
      ..done("its new name", member)
    },
    done("its suspension", member),
    done("its move", owner),
    Change {
      name: None,
      holds: Some("127.0.0.1"),
      ..done("its forwarding address", owner)
    },
    done("its new credentials", owner),
    done("its log dictionary", member),
    done("the end of its log dictionary", member),
    Change {
      action: Some("pigeon_deleted"),
      ..done("its end", owner)
    },
  ];
  (noted, changes)
}

fn change_flocks_and_firmware(org: &Org) -> Changes {
  let owner = &org.team.owner;
  let empty = org.new_flock("Bench");
  let flock = owner.new_flock("Porch lights");
  let noted = org.newest_entry();

  owner.transfer(&flock, &org.id).expect_status(200);
  let pigeon = new_pigeon_for(owner, &flock, "Alder", None);
  let image = uploaded(owner, &flock, &Image::new());
  for released in [true, false] {
    release(owner, &flock, &image, released).expect_status(200);
  }
  bind(owner, &flock, &image, &pigeon).expect_status(200);
  owner.delete_image(&flock, &image).expect_status(200);
  let ended = owner.send("DELETE", &format!("/flocks/{empty}"), None);
  ended.expect_status(200);

  let who = Caller::Owner;
  // An image has a version and no name.
  let done = |what| Change {
    name: None,
    holds: Some(VERSION),
    ..change(what, who, id_of(&image), "")
  };
  let changes = vec![
    change("the transfer", who, &flock, "Porch lights"),
    made("the pigeon", who, "Alder"),
    Change {
      ids: vec![Value::Null],
      ..done("the upload")
    },
    done("the release"),
    done("the withdrawal"),
    // Whether it is done to the image or to the pigeon is not said.
    Change {
      ids: vec![json!(id_of(&image)), json!(pigeon.id)],
      holds: None,
      ..done("the binding")
    },
    done("the end of the image"),
    change("the end of the flock", who, &empty, "Bench"),
  ];
  (noted, changes)
}

fn change_alerts_and_dashboards(org: &Org) -> Changes {
  let member = &org.team.member;
  let flock = org.new_flock("Porch lights");
  let noted = org.newest_entry();

  let warning = member.new_alert(&flock_alerts(&flock), &alert(&too_hot()));
  let warning = id_of(&warning);
  let critical = json!({ "severity": "Critical" });
  member.change_alert(warning, &critical).expect_status(200);
  let ended = member.send("DELETE", &alert_route(warning), None);
  ended.expect_status(200);

  let page = member.new_dashboard("Depot 3", Some(&org.id), &layout(&[]));
  let revision = page["revision"].as_i64().expect("a revision");
  let page = id_in(&page);
  let widgets = layout(&[note("w1", "Closed.")]);
  let saved = member.save_dashboard(page, "Depot 3", &widgets, revision);
  saved.expect_status(200);
  let ended = member.send("DELETE", &dashboard(page), None);
  ended.expect_status(204);

  let who = Caller::Member;
  let changes = vec![
    made("the alert", who, "Too hot"),
    change("its severity", who, warning, "Too hot"),
    change("its end", who, warning, "Too hot"),
    made("the dashboard", who, "Depot 3"),
    change("its widgets", who, page, "Depot 3"),
    change("the end of the dashboard", who, page, "Depot 3"),
  ];
  (noted, changes)
}

fn change_the_organization(org: &Org) -> Changes {
  let noted = org.newest_entry();
  let put = |rest, body| {
    let reply = org.send(Caller::Owner, "PUT", rest, Some(&body));
    reply.expect_status(200);
  };

  put("", json!({ "name": "Garden Lights Ltd" }));
  let business = json!({ "business_name": "Lamplighter Holdings", "tax_id_type": "none" });
  put("/business-details", business);
  let address = format!("newcomer-{}@example.com", org.id);
  let invite = org.invite(&address, "member");
  let route = format!("/invites/{}", invite.id);
  let revoked = org.send(Caller::Owner, "DELETE", &route, None);
  revoked.expect_status(200);

  let who = Caller::Owner;
  let changes = vec![
    Change {
      name: None,
      ..change("the new name", who, &org.id, "")
    },
    change("the business name", who, &org.id, "Garden Lights Ltd"),
    made("the invite", who, &address),
    change("its end", who, &invite.id, &address),
  ];
  (noted, changes)
}

#[rstest]
fn a_flocks_config_entry_names_its_keys_and_image(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let owner = &team.owner;
  let flock = org.new_flock("Porch lights");
  let image = Image::new();
  uploaded(owner, &flock, &image);
  let noted = org.newest_entry();

  let firmware = image.target(VERSION);
  let first = json!({ "lamp_level": 40, "poll_secs": 60, "firmware": firmware });
  owner.configure_flock(&flock, 0, &first);
  let second = json!({ "lamp_level": 80, "poll_secs": 60, "firmware": firmware });
  owner.configure_flock(&flock, 1, &second);
  let third = json!({ "lamp_level": 80, "poll_secs": 60 });
  owner.configure_flock(&flock, 2, &third);

  let entries = org.entries_after(noted.as_deref(), 3);
  assert_eq!(entries.len(), 3, "one entry for each write");
  assert_the_owner_wrote(&entries, team, &flock, "Porch lights");
  let named = |entry| {
    ["lamp_level", "poll_secs", VERSION].map(|text| text_in(entry, "detail").contains(text))
  };
  assert_eq!(named(&entries[2]), [true, true, true], "the first config");
  assert_eq!(named(&entries[1]), [true, false, false], "one key changed");
  let [level, secs, _] = named(&entries[0]);
  assert_eq!([level, secs], [false, false], "the image left out");
}

/// The keys and the image a pigeon inherits do not change when it gets a setting of its own.
#[rstest]
fn an_edit_of_one_setting_names_only_that_setting(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let owner = &team.owner;
  let flock = org.new_flock("Porch lights");
  let image = Image::new();
  uploaded(owner, &flock, &image);
  let config = json!({
    "lamp_level": 40, "poll_secs": 60, "night_dim": true, "firmware": image.target(VERSION),
  });
  owner.configure_flock(&flock, 0, &config);
  let pigeon = new_pigeon_for(owner, &flock, "Alder", Some(BOARD));
  takes(owner, &pigeon, 1);
  assert_eq!(pigeon.target(), config);
  let noted = org.newest_entry();

  let own = json!({ "stop_name": "Elm Street" });
  owner.configure(&pigeon, &own).expect_status(200);
  // The way a pigeon opts out of a key of its flock.
  let own = json!({ "stop_name": "Elm Street", "lamp_level": null });
  owner.configure(&pigeon, &own).expect_status(200);

  let entries = org.entries_after(noted.as_deref(), 2);
  assert_eq!(entries.len(), 2, "one entry for each write");
  assert_the_owner_wrote(&entries, team, &pigeon.id, "Alder");
  let named = |entry| {
    let keys = ["stop_name", "lamp_level", "poll_secs", "night_dim", VERSION];
    keys.map(|text| text_in(entry, "detail").contains(text))
  };
  let only_its_own = [true, false, false, false, false];
  assert_eq!(named(&entries[1]), only_its_own, "a key of its own");
  let only_the_one_left = [false, true, false, false, false];
  assert_eq!(named(&entries[0]), only_the_one_left, "a key opted out of");
}

#[rstest]
fn a_refused_change_is_recorded_as_refused(
  #[from(timed)] _timed: Timed,
  #[from(shared_roles)] roles: &Roles,
) {
  let team = roles.org.team;
  let org = team.new_org();
  org.join(&roles.viewer, "viewer");
  let pigeon = new_pigeon_for(&team.owner, &org.new_flock("Porch lights"), "Alder", None);
  let noted = org.newest_entry();
  let before = Kept::of(&team.owner, &pigeon);

  let refused = |who: &Customer, method, rest, body: Option<Value>, status| {
    let reply = who.send(method, &pigeon.route(rest), body.as_ref());
    assert_eq!(reply.status, status, "{method} {rest}");
    let after = Kept::of(&team.owner, &pigeon);
    assert_eq!(before.changed(&after), None, "{method} {rest}");
  };
  refused(&team.member, "DELETE", "", None, 403);
  // Nothing is connected that could run it.
  let command = json!({ "cmd": "lamptest now" });
  refused(&team.owner, "POST", "/shell", Some(command), 409);
  let no_object = json!({ "target_config": 7 });
  refused(&team.owner, "PUT", "/shadow", Some(no_object), 400);
  let name = json!({ "name": "Taken over" });
  refused(&roles.viewer, "PUT", "", Some(name), 403);

  let entries = org.entries_after(noted.as_deref(), 4);
  let seen: Vec<_> = entries
    .iter()
    .rev()
    .map(|entry| {
      assert_has_an_action(entry);
      ["user_id", "email", "subject_id", "went_through"].map(|field| entry[field].clone())
    })
    .collect();
  let expected = [&team.member, &team.owner, &team.owner, &roles.viewer].map(|who| {
    [
      json!(account(&org, who)),
      json!(who.email),
      json!(pigeon.id),
      json!(false),
    ]
  });
  assert_eq!(seen, expected);
  let command = &entries[2];
  assert!(says(command, "lamptest"), "the command's first word");
}

#[rstest]
fn an_entry_still_reads_after_what_it_names_is_gone(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org();
  let member = team.user_id(&team.member);
  let noted = org.newest_entry();
  let flock = org.new_flock("Porch lights");
  let pigeon = new_pigeon_for(&team.owner, &flock, "Alder", None);
  let suspended = json!({ "suspended": true });
  let route = pigeon.route("/suspension");
  let changed = team.member.send("PUT", &route, Some(&suspended));
  changed.expect_status(200);
  let earlier = org.entries_after(noted.as_deref(), 3);

  let route = format!("/flocks/{flock}");
  for route in [&pigeon.route(""), &route] {
    let gone = team.owner.send("DELETE", route, None);
    gone.expect_status(200);
  }
  org.remove(&team.member);

  let entries = org.entries_after(noted.as_deref(), 6);
  assert_eq!(entries.len(), 6, "one entry for each change");
  assert_eq!(entries[3..], earlier, "the entries as they were before");
  let [suspension, _, transfer] = &entries[3..] else {
    panic!("three entries are left");
  };
  assert_eq!(suspension["user_id"], member);
  assert_eq!(suspension["email"], team.member.email);
  assert_eq!(suspension["subject_id"], pigeon.id);
  assert_eq!(suspension["subject"], "Alder");
  assert_eq!(transfer["subject_id"], flock);
  assert_eq!(transfer["subject"], "Porch lights");
}

/// The admin and the member of the shared team are nobody here until they join.
#[rstest]
fn joining_a_new_role_and_leaving_are_recorded(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let (owner, leaver, removed) = (&team.owner, &team.admin, &team.member);
  let [owners, leavers, removeds] = [owner, leaver, removed].map(|who| team.user_id(who));
  let invites = [leaver, removed].map(|who| org.invite(&who.email, "viewer"));
  let noted = org.newest_entry();

  leaver.accept(&invites[0].token).expect_status(201);
  let route = org.route(&format!("/members/{leavers}"));
  let role = json!({ "role": "admin" });
  owner.send("PUT", &route, Some(&role)).expect_status(200);
  leaver.send("DELETE", &route, None).expect_status(200);
  removed.accept(&invites[1].token).expect_status(201);
  let route = org.route(&format!("/members/{removeds}"));
  owner.send("DELETE", &route, None).expect_status(200);

  let entries = org.entries_after(noted.as_deref(), 5);
  assert_eq!(entries.len(), 5, "one entry for each change");
  let entries: Vec<_> = entries.iter().rev().collect();
  for (entry, (who, id)) in entries.iter().zip([
    (leaver, &leavers),
    (owner, &owners),
    (leaver, &leavers),
    (removed, &removeds),
    (owner, &owners),
  ]) {
    assert_eq!(entry["user_id"], id.as_str());
    assert_eq!(entry["email"], who.email);
    assert_eq!(entry["went_through"], true);
    assert_has_an_action(entry);
  }
  // What the entry of joining names is not said.
  let [_, role, left, _, taken_out] = entries[..] else {
    panic!("there are five entries");
  };
  assert_eq!(role["subject_id"], leavers);
  let detail = text_in(role, "detail");
  let roles = ["viewer", "admin"].map(|role| detail.contains(role));
  assert_eq!(roles, [true, true], "the old and the new role");
  assert_eq!(left["subject_id"], leavers);
  assert_eq!(taken_out["subject_id"], removeds);
}

#[rstest]
fn a_personal_change_and_a_devices_report_are_in_no_record(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let owner = &team.owner;
  let flock = org.new_flock("Porch lights");
  let device = new_pigeon_for(owner, &flock, "Alder", None);
  let noted = org.newest_entry();

  let personal = owner.new_flock("Attic lights");
  // A name no other pigeon has, by which an entry of any organization is found.
  let name = format!("Attic light of {personal}");
  let own = new_pigeon_for(owner, &personal, &name, None);
  let put = |body| owner.send("PUT", &own.route(""), Some(&body));
  put(json!({ "serial": "A-17" })).expect_status(200);
  put(json!({ "name": format!("{name}, new") })).expect_status(200);
  let config = json!({ "lamp_level": 40 });
  owner.configure(&own, &config).expect_status(200);
  for route in [own.route(""), format!("/flocks/{personal}")] {
    owner.send("DELETE", &route, None).expect_status(200);
  }
  report(&device);
  let routes = [
    org.route(""),
    org.route("/activity"),
    device.route("/detail"),
  ];
  for route in routes.iter().map(String::as_str).chain(["/flocks"]) {
    owner.read(route);
  }
  let suspended = json!({ "suspended": true });
  let last = owner.send("PUT", &device.route("/suspension"), Some(&suspended));
  last.expect_status(200);

  let entries = org.entries_after(noted.as_deref(), 1);
  assert_eq!(entries.len(), 1, "the last change and nothing else");
  assert_eq!(entries[0]["subject_id"], device.id);
  assert_eq!(entries_that_name(&[&own.id, &personal], &name), 0);
}

/// A change whose entry gives this id and this name.
fn change(what: &'static str, who: Caller, id: &str, name: &str) -> Change {
  Change {
    what,
    who,
    ids: vec![json!(id)],
    name: Some(name.to_owned()),
    holds: None,
    action: None,
  }
}

/// A change that made something. Its entry has the name and no id.
fn made(what: &'static str, who: Caller, name: &str) -> Change {
  Change {
    ids: vec![Value::Null],
    ..change(what, who, "", name)
  }
}

/// Checks that each entry gives the owner, the id and name of what was changed, and that the change
/// was made.
#[track_caller]
fn assert_the_owner_wrote(entries: &[Value], team: &Team, id: &str, name: &str) {
  let owner = team.user_id(&team.owner);
  for entry in entries {
    assert_eq!(entry["user_id"], owner.as_str(), "who asked");
    assert_eq!(entry["email"], team.owner.email, "their address");
    assert_eq!(entry["subject_id"], id, "what was changed");
    assert_eq!(entry["subject"], name, "its name");
    assert_eq!(entry["went_through"], true, "the change was made");
    assert_has_an_action(entry);
  }
}

/// Uploads an image any pigeon on the usual board may take, and returns its catalog row.
fn uploaded(owner: &Customer, flock: &str, image: &Image) -> Value {
  let query = [("version", VERSION), ("board", BOARD)];
  let reply = owner.upload(flock, &query, &image.bytes);
  reply.expect_status(200).json()
}

/// Sends a reading, a shadow and a log chunk as the device.
fn report(device: &Pigeon) {
  let reading = json!({ "temp_c": "21.5" });
  let telemetry = device.send("POST", "/telemetry", Some(&reading));
  telemetry.expect_status(202);
  let shadow = json!({ "current_config": { "lamp_level": 40 }, "current_version": 0 });
  let shadow = device.send("POST", "/shadow", Some(&shadow));
  shadow.expect_status(200);
  let logs = api(&format!("/device/pigeons/{}/logs", device.id));
  let signed_in = [("Authorization", &*device.bearer())];
  send_bytes("POST", &logs, &signed_in, b"porch").expect_status(200);
}

/// The account id of anyone in the organization.
fn account(org: &Org, customer: &Customer) -> Value {
  let detail = org.detail();
  let mut members = detail["members"].as_array().into_iter().flatten();
  let person = members.find(|one| one["email"] == customer.email);
  person.expect("they are in the organization")["user_id"].clone()
}

/// How many entries of any organization name one of these ids or a name that begins like this.
fn entries_that_name(ids: &[&str], name: &str) -> i64 {
  let count = db().query_one(
    "SELECT count(*) FROM organization_activity
     WHERE subject_id = ANY($1) OR starts_with(subject, $2)",
    &[&ids, &name],
  );
  count.expect("the entries can be counted").get(0)
}

/// The text of a field, empty if there is none.
fn text_in<'a>(entry: &'a Value, field: &str) -> &'a str {
  entry[field].as_str().unwrap_or_default()
}

/// Whether an entry holds this text in one of the two fields that say more than who and when.
fn says(entry: &Value, text: &str) -> bool {
  ["subject", "detail"]
    .iter()
    .any(|field| text_in(entry, field).contains(text))
}

#[track_caller]
fn assert_has_an_action(entry: &Value) {
  assert!(!text_in(entry, "action").is_empty(), "no action is given");
}
