//! Rules for the pigeon routes: what is accepted is kept, what is refused changes nothing, and
//! nobody reaches another customer's pigeon.
//!
//! No generator sends a NUL, which these routes refuse. Any config of a pigeon is in
//! `flock_fuzz.rs`.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use proptest::prelude::*;
use rstest::rstest;
use serde_json::{Map, Value, json};
use support::firmware::{encoded, id_of};
use support::flocks::{Caller, NO_FLOCK, Team, config, shared_team};
use support::fuzz::json_object;
use support::internal::new_identity;
use support::pigeons::{Kept, NOWHERE, account, stored_pigeon, text};
use support::timing::wait_until;
use support::{Customer, Timed, fuzz, new_customer, new_pigeon, timed};

const FIELDS: [&str; 4] = ["name", "serial", "tags", "board"];

/// Never a 5xx, and any text in any of the fields reads back as it was sent. Each pigeon is deleted
/// before anything is judged, so that the run does not fill the plan.
#[rstest]
fn any_new_pigeon_reads_back_as_sent(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let transport = prop::sample::select(vec!["Https", "Coap", "Mqtt"]);

  fuzz(&(fields(), transport), |(fields, transport)| {
    let mut body = fields.clone();
    body.insert(String::from("flock_id"), json!(flock));
    let connector = json!({ transport: { "endpoint": "", "token": "" } });
    body.insert(String::from("connector"), connector);

    let reply = team
      .owner
      .send("POST", "/flock/pigeons", Some(&body.into()));
    prop_assert_eq!(reply.status, 201);
    let made = reply.json();
    let id = id_of(&made["pigeon"]);
    let route = format!("/pigeons/{id}");
    let read = team.owner.read(&route);
    let stored = stored_pigeon(id).unwrap_or_default();
    let deleted = team.owner.send("DELETE", &route, None);

    for seen in [&made["pigeon"], &read, &stored] {
      for field in FIELDS {
        let sent = fields.get(field).unwrap_or(&Value::Null);
        prop_assert_eq!(&seen[field], sent, "the {}", field);
      }
    }
    prop_assert_eq!(deleted.status, 200);
    Ok(())
  });
}

/// After any edits every field holds the last text sent for it.
#[rstest]
fn any_edit_changes_just_what_it_names(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let pigeon = team.owner.labelled_pigeon(&team.new_flock("Porch lights"));

  fuzz(&fields(), |edit| {
    let mut expected = team.owner.read(&pigeon.route(""));
    for (field, value) in &edit {
      expected[field] = value.clone();
    }

    let reply = team
      .owner
      .send("PUT", &pigeon.route(""), Some(&edit.into()));

    prop_assert_eq!(reply.status, 200);
    let read = team.owner.read(&pigeon.route(""));
    let stored = stored_pigeon(&pigeon.id).unwrap_or_default();
    for field in FIELDS {
      prop_assert_eq!(&read[field], &expected[field], "the {}", field);
      prop_assert_eq!(&stored[field], &expected[field], "the copy's {}", field);
    }
    prop_assert_eq!(&read["flock_id"], &expected["flock_id"]);
    Ok(())
  });
}

/// The access list holds everyone who was ever let in, each with the last role they were given.
#[rstest]
fn any_role_is_listed_as_it_was_given(
  #[from(timed)] _timed: Timed,
  #[from(new_customer)] owner: Customer,
) {
  let pigeon = new_pigeon(&owner);
  let mut known = BTreeMap::new();
  for row in owner.access_list(&pigeon) {
    let account = row["entity_id"].as_str().expect("an id is text");
    known.insert(account.to_owned(), row["role"].clone());
  }
  let known = RefCell::new(known);
  // Few accounts, so that some are given a second role.
  let accounts = [(); 8].map(|()| new_identity());
  let accounts = prop::sample::select(accounts.to_vec());

  let grants = prop::collection::vec((accounts, text(1..30)), 1..4);
  fuzz(&grants, |grants| {
    for (account, role) in grants {
      let reply = owner.grant(&pigeon, &account, &role);
      prop_assert_eq!(reply.status, 200);
      known.borrow_mut().insert(account, json!(role));
    }
    let listed = owner.access_list(&pigeon);
    let listed: BTreeMap<_, _> = listed
      .iter()
      .map(|row| {
        let account = row["entity_id"].as_str().unwrap_or_default();
        (account.to_owned(), row["role"].clone())
      })
      .collect();
    prop_assert_eq!(&listed, &*known.borrow());
    Ok(())
  });
}

/// Any address, database and key are answered as sent, and the key is never shown again. The pigeon
/// reports nothing, so nothing is sent to any of them.
#[rstest]
fn any_endpoint_reads_back_without_its_key(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));
  // Eight letters and more, so that no key is by chance a part of something else.
  let key = prop::option::of("[!#-\\[\\]-~]{8,60}".prop_map(|key| format!("key-{key}")));

  let accepted = Cell::new(0);

  let input = (text(0..60), prop::option::of(text(0..20)), key);
  fuzz(&input, |(path, database, key)| {
    let url = format!("http://127.0.0.1:9/{path}");
    let endpoint = json!({ "url": url, "db": database, "auth_token": key });
    let body = json!({ "telemetry_endpoint": endpoint });

    let before = team.owner.read(&pigeon.route(""));

    let route = pigeon.route("/telemetry-endpoint");
    let reply = team.owner.send("PUT", &route, Some(&body));

    // The document names no form an address must have, so a refusal is right too.
    if reply.status == 400 {
      let after = team.owner.read(&pigeon.route(""));
      prop_assert!(before == after, "the refused endpoint changed the pigeon");
      return Ok(());
    }
    prop_assert_eq!(reply.status, 200);
    let answer = reply.json();
    let read = team.owner.send("GET", &pigeon.route(""), None);
    prop_assert_eq!(read.status, 200);
    if let Some(key) = &key {
      prop_assert!(!read.text.contains(key.as_str()), "the key is shown again");
    }
    let shown = &read.json()["telemetry_endpoint"];
    for field in ["url", "db", "auth_token"] {
      prop_assert_eq!(&answer[field], &endpoint[field], "the answer's {}", field);
    }
    prop_assert_eq!(&shown["url"], &endpoint["url"]);
    prop_assert_eq!(&shown["db"], &endpoint["db"]);
    prop_assert_eq!(&shown["auth_token"], &Value::Null);
    accepted.set(accepted.get() + 1);
    Ok(())
  });

  assert!(accepted.get() > 0, "every endpoint was refused");
}

/// Any JSON file is kept byte for byte, and anything else leaves the file before it.
#[rstest]
fn any_dictionary_is_kept_as_sent_or_refused(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));
  let route = pigeon.route("/log-dictionary");
  let first = team.owner.send_bytes("PUT", &route, b"{\"version\":2}");
  first.expect_status(200);

  let json = (json_object(), any::<bool>()).prop_map(|(file, spaced)| {
    let file = if spaced {
      serde_json::to_string_pretty(&file).expect("JSON can be written")
    } else {
      file.to_string()
    };
    (file.into_bytes(), true)
  });
  let no_json = prop_oneof![
    // An opened object that never ends cannot be JSON, whatever follows.
    text(0..40).prop_map(|text| format!("{{{}", text.replace('}', "")).into_bytes()),
    // No text in UTF-8 starts with this byte.
    prop::collection::vec(any::<u8>(), 0..40).prop_map(|mut bytes| {
      bytes.insert(0, 0xff);
      bytes
    }),
  ];
  let file = prop_oneof![json, no_json.prop_map(|file| (file, false))];
  fuzz(&file, |(file, is_json)| {
    let kept = || team.owner.send("GET", &route, None).text.into_bytes();
    let before = kept();

    let reply = team.owner.send_bytes("PUT", &route, &file);

    if is_json {
      prop_assert_eq!(reply.status, 200);
      prop_assert_eq!(&reply.json()["size"], file.len());
      prop_assert!(kept() == file, "another file is kept");
    } else {
      prop_assert_eq!(reply.status, 400);
      prop_assert!(kept() == before, "the refused file changed the one kept");
    }
    Ok(())
  });
}

/// Whatever ids are asked for, the answer holds the caller's own and no others, and of their
/// readings only those asked for.
#[rstest]
fn any_ids_find_only_the_callers_own_pigeons(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  new_customer: Customer,
) {
  let flock = team.new_flock("Porch lights");
  let own = [(); 3].map(|()| team.new_pigeon(&flock));
  let reading = json!({ "temp_c": "21.5", "stop id": "Elm Street", "ünï": "1" });
  for pigeon in &own {
    let sent = pigeon.send("POST", "/telemetry", Some(&reading));
    sent.expect_status(202);
    wait_until("the reading is stored", || {
      team.owner.read(&pigeon.route("/telemetry")) != json!([])
    });
  }
  let own = own.map(|pigeon| pigeon.id);
  let others = [(); 2].map(|()| new_pigeon(&new_customer).id);

  let known: Vec<_> = own.iter().chain(&others).cloned().collect();
  let known = prop::sample::subsequence(known, 0..=5).prop_shuffle();
  let odd = prop_oneof![
    3 => text(0..70),
    1 => "[0-9a-f]{64}",
    1 => account(),
  ];
  let key = prop_oneof![
    prop::sample::select(vec!["temp_c", "stop id", "ünï"]).prop_map(String::from),
    text(1..8),
  ];
  let input = (
    known,
    prop::collection::vec(odd, 0..6),
    prop::collection::vec(key, 1..5),
  );
  fuzz(&input, |(known, odd, keys)| {
    let mut expected: Vec<_> = known.iter().filter(|id| own.contains(id)).collect();
    expected.sort();
    let ids: Vec<_> = known.iter().chain(&odd).collect();

    let pigeons = team.owner.send("POST", "/pigeons/batch", Some(&json!(ids)));
    let body = json!({ "ids": ids, "keys": keys });
    let telemetry = team
      .owner
      .send("POST", "/pigeons/batch/telemetry", Some(&body));

    prop_assert_eq!((pigeons.status, telemetry.status), (200, 200));
    let telemetry = telemetry.json();
    for (list, field) in [(pigeons.json(), "id"), (telemetry.clone(), "pigeon_id")] {
      let list = list.as_array().cloned().unwrap_or_default();
      let mut found: Vec<_> = list.iter().map(|one| one[field].clone()).collect();
      found.sort_by_key(Value::to_string);
      prop_assert_eq!(json!(found), json!(expected));
    }
    let mut asked = reading.as_object().cloned().unwrap_or_default();
    asked.retain(|key, _| keys.contains(key));
    for pigeon in telemetry.as_array().into_iter().flatten() {
      let latest = pigeon["telemetry"].as_array().cloned().unwrap_or_default();
      let count = latest.len();
      let shown: Map<_, _> = latest
        .iter()
        .map(|one| {
          let key = one["key"].as_str().unwrap_or_default();
          (key.to_owned(), one["value"].clone())
        })
        .collect();
      prop_assert_eq!(count, shown.len(), "a key came twice");
      prop_assert_eq!(&shown, &asked);
    }
    Ok(())
  });
}

/// With no device connected any command is refused, and never a 5xx.
#[rstest]
fn any_command_for_a_device_that_is_not_connected_is_refused(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));

  let command = prop_oneof![8 => text(0..200), 1 => Just(String::new()), 1 => "[ \t\n]{1,3}"];
  let input = (command, prop::option::of(any::<u32>()));
  fuzz(&input, |(command, wait)| {
    let mut body = json!({ "cmd": command });
    if let Some(wait) = wait {
      body["timeout_ms"] = json!(wait);
    }

    let reply = team
      .owner
      .send("POST", &pigeon.route("/shell"), Some(&body));

    if command.is_empty() {
      prop_assert_eq!(reply.status, 400);
    } else if command.chars().all(char::is_whitespace) {
      // The document refuses an empty command and does not say whether blanks are one.
      prop_assert!(matches!(reply.status, 400 | 409));
    } else {
      prop_assert_eq!(reply.status, 409);
    }
    Ok(())
  });
}

/// A body its route cannot use is a 400, and leaves the pigeon and the flock as they were. The log
/// dictionary has a rule of its own above. A grant is sent to a pigeon of one person, because
/// access to an organization's is not granted.
#[rstest]
fn a_body_no_pigeon_route_can_use_changes_nothing(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[from(new_customer)] person: Customer,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = team.owner.labelled_pigeon(&flock);
  let config = json!({ "brightness": 40 });
  team.owner.configure(&pigeon, &config).expect_status(200);
  let other = team.new_flock("Garden lights");
  let personal = person.labelled_pigeon(&person.new_flock("Porch lights"));
  person.configure(&personal, &config).expect_status(200);

  fuzz(&unusable_body(), |(method, route, body)| {
    let (owner, pigeon) = if route.ends_with("/acl") {
      (&person, &personal)
    } else {
      (&team.owner, &pigeon)
    };
    let route = route.replace("PIGEON", &pigeon.id);
    let body = body.replace("FLOCK", &other).replace("PIGEON", &pigeon.id);
    let before = (Kept::of(owner, pigeon), team.owner.listed(&other));

    let reply = owner.send_text(method, &route, Some(&body));

    prop_assert_eq!(reply.status, 400, "{} {}", method, route);
    let after = (Kept::of(owner, pigeon), team.owner.listed(&other));
    prop_assert_eq!(before.0.changed(&after.0), None);
    prop_assert_eq!(before.1, after.1);
    Ok(())
  });
}

/// Whoever may not change the pigeon is refused, whatever they send, and changes nothing.
#[rstest]
fn nobody_else_changes_a_pigeon_with_any_body(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = team.owner.labelled_pigeon(&flock);
  let own_flock = team.stranger.new_flock("Garden lights");

  let caller = prop::sample::select(vec![Caller::Stranger, Caller::SignedOut, Caller::Member]);
  fuzz(&(caller, change()), |(caller, change)| {
    let Change {
      method,
      rest,
      body,
      for_members,
    } = change;
    // What a member may do too is asked for by the others only.
    let caller = if caller == Caller::Member && for_members {
      Caller::Stranger
    } else {
      caller
    };
    let body = body.map(|mut body| {
      if rest == "/flock" {
        body["flock_id"] = json!(own_flock);
      }
      body
    });
    let before = Kept::of(&team.owner, &pigeon);

    let reply = team.send(caller, method, &pigeon.route(rest), body.as_ref());

    let refused = if caller == Caller::SignedOut {
      401
    } else {
      403
    };
    prop_assert_eq!(reply.status, refused, "{} {}", method, rest);
    prop_assert!(
      !reply.text.contains("Porch"),
      "the refusal shows the pigeon"
    );
    prop_assert_eq!(before.changed(&Kept::of(&team.owner, &pigeon)), None);
    Ok(())
  });
}

/// Text that is no id in the place of one is refused by every route, and never a 5xx.
#[rstest]
fn no_text_in_place_of_a_pigeons_id_breaks_a_route(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let requests = vec![
    ("GET", "", None),
    ("GET", "/detail", None),
    ("PUT", "", Some(json!({ "name": "Garden light" }))),
    ("PUT", "/flock", Some(json!({ "flock_id": NO_FLOCK }))),
    ("PUT", "/suspension", Some(json!({ "suspended": true }))),
    ("DELETE", "", None),
    ("GET", "/acl", None),
    (
      "POST",
      "/acl",
      Some(json!({ "entity_id": NO_FLOCK, "role": "member" })),
    ),
    ("GET", "/shadow", None),
    ("PUT", "/shadow", Some(json!({ "target_config": {} }))),
    ("POST", "/shell", Some(json!({ "cmd": "help" }))),
    (
      "PUT",
      "/telemetry-endpoint",
      Some(json!({ "telemetry_endpoint": { "url": NOWHERE } })),
    ),
    ("GET", "/logs", None),
    ("GET", "/log-dictionary", None),
    ("PUT", "/log-dictionary", Some(json!({ "version": 3 }))),
    ("DELETE", "/log-dictionary", None),
  ];
  let id = prop_oneof![3 => text(1..70), 1 => "[0-9a-f]{64}", 1 => account()];

  let input = (prop::sample::select(requests), id);
  fuzz(&input, |((method, rest, body), id)| {
    let route = format!("/pigeons/{}{rest}", encoded(&id));
    let reply = team.owner.send(method, &route, body.as_ref());
    prop_assert!(
      (400..500).contains(&reply.status),
      "{method} {rest} was answered with {}",
      reply.status
    );
    Ok(())
  });
}

/// Any of a pigeon's own fields, each with any text or left out.
fn fields() -> impl Strategy<Value = Map<String, Value>> {
  let field = || prop::option::of(text(1..40));
  [field(), field(), field(), field()].prop_map(|values| {
    let fields = FIELDS.into_iter().zip(values);
    fields
      .filter_map(|(field, value)| Some((field.to_owned(), json!(value?))))
      .collect()
  })
}

/// A request that is right in every way but for who sends it.
#[derive(Clone, Debug)]
struct Change {
  method: &'static str,
  rest: &'static str,
  body: Option<Value>,
  /// Whether a plain member of the organization may send it.
  for_members: bool,
}

fn change() -> impl Strategy<Value = Change> {
  let role = prop_oneof![Just(String::from("owner")), text(1..20)];
  let request = prop_oneof![
    fields().prop_map(|fields| ("PUT", "", Some(fields.into()), true)),
    config().prop_map(|config| {
      let body = json!({ "target_config": config });
      ("PUT", "/shadow", Some(body), true)
    }),
    text(0..40).prop_map(|url| {
      let body = json!({ "telemetry_endpoint": { "url": url } });
      ("PUT", "/telemetry-endpoint", Some(body), false)
    }),
    config().prop_map(|file| ("PUT", "/log-dictionary", Some(file), true)),
    Just(("DELETE", "/log-dictionary", None, true)),
    (account(), role).prop_map(|(account, role)| {
      let body = json!({ "entity_id": account, "role": role });
      ("POST", "/acl", Some(body), false)
    }),
    any::<bool>().prop_map(|suspended| {
      let body = json!({ "suspended": suspended });
      ("PUT", "/suspension", Some(body), true)
    }),
    text(1..40).prop_map(|command| {
      let body = json!({ "cmd": command });
      ("POST", "/shell", Some(body), false)
    }),
    // The flock is the stranger's own, so that only the pigeon is not theirs.
    Just(("PUT", "/flock", Some(json!({})), false)),
    Just(("DELETE", "", None, false)),
  ];
  request.prop_map(|(method, rest, body, for_members)| Change {
    method,
    rest,
    body,
    for_members,
  })
}

/// A route that takes a body, and a body that lacks what the route needs, has something else in its
/// place or is no JSON at all. `PIGEON` stands for a pigeon and `FLOCK` for another flock of the
/// same owner.
fn unusable_body() -> impl Strategy<Value = (&'static str, &'static str, String)> {
  let https = json!({ "Https": { "endpoint": "", "token": "" } });
  let pigeon = json!({ "flock_id": "FLOCK", "connector": https });
  let grant = json!({ "entity_id": NO_FLOCK, "role": "member" });
  let edit = json!({ "name": "Garden light" });
  let endpoint = json!({ "telemetry_endpoint": { "url": NOWHERE } });
  let readings = json!({ "ids": ["PIGEON"], "keys": ["temp_c"] });
  // The route, a field of its body, whether it needs that field, and a body that is right.
  let route = prop::sample::select(vec![
    ("POST /flock/pigeons", "connector", true, pigeon.clone()),
    ("POST /flock/pigeons", "flock_id", true, pigeon),
    ("PUT /pigeons/PIGEON", "name", false, edit.clone()),
    ("PUT /pigeons/PIGEON", "serial", false, edit.clone()),
    ("PUT /pigeons/PIGEON", "tags", false, edit.clone()),
    ("PUT /pigeons/PIGEON", "board", false, edit),
    (
      "PUT /pigeons/PIGEON/flock",
      "flock_id",
      true,
      json!({ "flock_id": "FLOCK" }),
    ),
    (
      "PUT /pigeons/PIGEON/suspension",
      "suspended",
      true,
      json!({ "suspended": true }),
    ),
    ("POST /pigeons/PIGEON/acl", "entity_id", true, grant.clone()),
    ("POST /pigeons/PIGEON/acl", "role", true, grant),
    (
      "POST /pigeons/PIGEON/shell",
      "cmd",
      true,
      json!({ "cmd": "help" }),
    ),
    (
      "PUT /pigeons/PIGEON/shadow",
      "target_config",
      true,
      json!({ "target_config": {} }),
    ),
    (
      "PUT /pigeons/PIGEON/telemetry-endpoint",
      "telemetry_endpoint",
      false,
      endpoint,
    ),
    (
      "POST /pigeons/batch/telemetry",
      "ids",
      true,
      readings.clone(),
    ),
    ("POST /pigeons/batch/telemetry", "keys", false, readings),
    // Its body is the list of ids itself, and has no fields.
    ("POST /pigeons/batch", "", true, json!(["PIGEON"])),
  ]);
  // None of them is right for any of the fields. An empty list would be, for some.
  let wrong = prop_oneof![
    1 => Just(Value::Null),
    1 => any::<i32>().prop_map(Value::from),
    1 => prop::collection::vec(any::<i32>(), 1..3).prop_map(Value::from),
  ];
  let kind = prop_oneof![
    // An opened object or list that never ends cannot be JSON, whatever follows.
    1 => text(0..40).prop_map(|text| Err(text.replace(['}', ']'], ""))),
    1 => Just(Ok(None)),
    2 => wrong.prop_map(|wrong| Ok(Some(wrong))),
  ];
  (route, kind).prop_map(|((route, field, needed, mut body), kind)| {
    let kind = match kind {
      // Right for a field the route can do without.
      Ok(None | Some(Value::Null)) if !needed => Ok(Some(json!(7))),
      kind => kind,
    };
    let body = match (kind, body.as_object_mut()) {
      (Err(text), Some(_)) => format!("{{\"{field}\":{text}"),
      (Err(text), None) => format!("[{text}"),
      (Ok(wrong), Some(fields)) => {
        fields.remove(field);
        if let Some(wrong) = wrong {
          fields.insert(String::from(field), wrong);
        }
        body.to_string()
      }
      (Ok(wrong), None) => wrong.map_or_else(String::new, |wrong| wrong.to_string()),
    };
    let (method, route) = route.split_once(' ').expect("a method and a route");
    (method, route, body)
  })
}
