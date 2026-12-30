//! Rules for the flock routes: what is accepted is kept, what is refused changes nothing, and
//! nobody reaches another customer's flock.
//!
//! No generator sends a NUL, which these routes refuse.

use std::cell::Cell;

use proptest::prelude::*;
use rstest::rstest;
use serde_json::{Value, json};
use support::firmware::encoded;
use support::flocks::{Caller, Team, config, inside, shared_team, stored_flock};
use support::fuzz::same;
use support::timing::wait_until;
use support::{Customer, Timed, fuzz, new_customer, timed};

/// Never a 5xx, and a name of any text reads back as it was sent. Each flock is deleted before
/// anything is judged, so that one bad name leaves nothing behind for the next.
///
/// The document refuses only an empty name, so either answer is right for one of blanks alone.
#[rstest]
fn any_name_reads_back_as_sent(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let accepted = Cell::new(0);

  fuzz(&text(0..40), |name| {
    let before = new_customer.flocks();
    let reply = new_customer.send("POST", "/flocks", Some(&json!({ "name": name })));
    if reply.status == 400 && name.chars().all(char::is_whitespace) {
      prop_assert!(new_customer.flocks() == before, "a refused flock is listed");
      return Ok(());
    }
    prop_assert_eq!(reply.status, 201);
    let flock = reply.json();
    let id = flock["id"].as_str().unwrap_or_default();
    let listed = new_customer.listed(id);
    let deleted = new_customer.send("DELETE", &format!("/flocks/{id}"), None);

    prop_assert!(!name.is_empty(), "a flock without a name was made");
    let listed = listed.map(|flock| flock["name"].clone());
    prop_assert_eq!(listed, Some(json!(name)));
    prop_assert_eq!(deleted.status, 200);
    prop_assert_eq!(new_customer.listed(id), None);
    accepted.set(accepted.get() + 1);
    Ok(())
  });

  assert!(accepted.get() > 0, "every name was refused");
}

/// A body without what its route needs is a 400, and leaves the flock and the list as they were.
///
/// Each body gets a flock of its own, so that one wrongly taken does not spoil the next.
#[rstest]
fn a_body_no_flock_route_can_use_changes_nothing(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  fuzz(&unusable_body(), |(method, route, body)| {
    let flock = new_customer.new_flock("Porch lights");
    new_customer.configure_flock(&flock, 0, &json!({ "brightness": 40 }));
    let stored = || (stored_flock(&flock), new_customer.flocks());
    let before = stored();

    let route = route.replace("FLOCK", &flock);
    let reply = new_customer.send_text(method, &route, Some(&body));

    prop_assert_eq!(reply.status, 400);
    prop_assert!(stored() == before, "the refused body changed something");
    Ok(())
  });
}

/// Never a 5xx, and any config within the limits reads back as it was sent, one version on. One
/// that is too large, holds a `null` or adopts a key it lacks is refused and changes nothing.
#[rstest]
fn any_flock_config_reads_back_as_sent(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let accepted = Cell::new(0);

  let input = (config(), any::<prop::sample::Index>(), option_of_text());
  fuzz(&input, |(config, chosen, stranger)| {
    let layer = config.as_object().expect("a config is an object");
    let mut adopt: Vec<_> = layer.keys().cloned().collect();
    adopt.truncate(chosen.index(adopt.len() + 1));
    adopt.extend(stranger);
    let before = stored_flock(&flock).expect("the flock is stored");
    let version = stored_version(&before);
    let body = json!({ "target_config": config, "adopt": adopt, "config_version": version });
    let too_large = config.to_string().len() > 4096;
    let malformed =
      layer.values().any(Value::is_null) || adopt.iter().any(|key| !layer.contains_key(key));

    let reply = team.owner.put_flock_config(&flock, &body);

    if too_large || malformed {
      let refused = (too_large && reply.status == 413) || (malformed && reply.status == 400);
      prop_assert!(refused, "the config was answered with {}", reply.status);
      prop_assert!(
        stored_flock(&flock) == Some(before),
        "the refused config changed the flock"
      );
      return Ok(());
    }
    prop_assert_eq!(reply.status, 200);
    for seen in [reply.json(), team.owner.flock_config(&flock)] {
      let kept = inside(&seen["target_config"]);
      prop_assert!(same(&kept, &config), "the config reads back as {kept}");
      prop_assert_eq!(&seen["config_version"], version + 1);
    }
    accepted.set(accepted.get() + 1);
    Ok(())
  });

  assert!(accepted.get() > 0, "every config was refused");
}

/// Whatever version a stale editor names, its config is refused.
#[rstest]
fn a_config_from_any_other_version_changes_nothing(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  for version in 0..5 {
    team
      .owner
      .configure_flock(&flock, version, &json!({ "brightness": version }));
  }

  let version = prop_oneof![-10..20i64, any::<i32>().prop_map(i64::from), any::<i64>()];
  fuzz(&(config(), version), |(mut config, version)| {
    let before = stored_flock(&flock).expect("the flock is stored");
    prop_assume!(version != stored_version(&before));
    let layer = config.as_object_mut().expect("a config is an object");
    layer.retain(|_, value| !value.is_null());
    let body = json!({ "target_config": config, "config_version": version });
    let reply = team.owner.put_flock_config(&flock, &body);
    match reply.status {
      409 => {}
      // The document names no largest version, so only one past 32 bits may be called invalid.
      400 if i32::try_from(version).is_err() => {}
      413 if config.to_string().len() > 4096 => {}
      status => prop_assert!(false, "the stale config was answered with {status}"),
    }
    prop_assert!(
      stored_flock(&flock) == Some(before),
      "the stale config was kept"
    );
    Ok(())
  });
}

/// Whatever a pigeon's own config holds, its device reads the test's own merge of the two, and gets
/// a new version exactly when that changes.
#[rstest]
fn the_device_reads_its_config_laid_over_its_flocks(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flocks = json!({
    "brightness": 40, "lamp": { "watts": 5, "colour": "warm" }, "hours": [18, 19], "": "blank",
    "stop": "Elm Street", "ünï": true
  });
  let flock = team.new_flock("Porch lights");
  let pigeon = team.new_pigeon(&flock);
  team.owner.configure_flock(&flock, 0, &flocks);
  wait_until("the pigeon took its flock's config", || {
    team.owner.shadow_of(&pigeon)["flock_version"] == 1
  });
  let flocks = flocks.as_object().expect("the config is an object");
  let keys: Vec<_> = flocks.keys().cloned().collect();

  let changes = prop::collection::vec((prop::sample::select(keys), change()), 0..5);
  fuzz(&(config(), changes), |(own, changes)| {
    let Value::Object(mut own) = own else {
      panic!("a config is an object")
    };
    own.extend(changes);
    let mut both = flocks.clone();
    for (key, value) in &own {
      both.insert(key.clone(), value.clone());
    }
    both.retain(|_, value| !value.is_null());
    let both = Value::from(both);

    let before = pigeon.shadow();
    let reply = team.owner.configure(&pigeon, &own.clone().into());
    prop_assert_eq!(reply.status, 200);

    let shadow = pigeon.shadow();
    let read = inside(&shadow["target_config"]);
    prop_assert!(same(&read, &both), "the device reads {read}, not {both}");
    let kept = inside(&team.owner.shadow_of(&pigeon)["pigeon_config"]);
    prop_assert!(same(&kept, &own.into()), "the pigeon's own part is {kept}");

    let version = |shadow: &Value| shadow["target_version"].as_i64().expect("a version");
    let changed = !same(&inside(&before["target_config"]), &both);
    prop_assert_eq!(version(&shadow), version(&before) + i64::from(changed));
    Ok(())
  });
}

/// Any list of keys is either within the limits, and then exactly those the config has are shown,
/// or a 400.
#[rstest]
fn any_keys_look_up_just_those_keys(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let long = "k".repeat(128);
  let config = json!({
    "brightness": 40, "stop id": "Elm Street", "ünï": [1, { "a": "b" }], "a&b=%2C+": false,
    "?|": {}, long: "long"
  });
  let config = config.as_object().expect("the config is an object").clone();
  let flock = team.new_flock("Porch lights");
  let pigeon = team.new_pigeon(&flock);
  team
    .owner
    .configure(&pigeon, &config.clone().into())
    .expect_status(200);
  let look_up = |keys: &str| {
    let route = format!("/flocks/{flock}/shadow/versions?keys={}", encoded(keys));
    team.owner.send("GET", &route, None)
  };
  wait_until("the pigeon's row has its config", || {
    look_up("brightness").json()["pigeons"][0]["target"] == json!({ "brightness": 40 })
  });

  let known: Vec<_> = config.keys().cloned().collect();
  let key = prop_oneof![
    8 => prop::sample::select(known),
    2 => text(0..6),
    1 => (126..131usize).prop_map(|length| "k".repeat(length)),
  ];
  fuzz(&prop::collection::vec(key, 1..11), |keys| {
    // A comma inside a key ends it.
    let list = keys.join(",");
    let keys: Vec<_> = list.split(',').collect();
    let reply = look_up(&list);
    // The document does not say whether an empty list is no key or an empty one.
    if list.is_empty() {
      prop_assert!(matches!(reply.status, 200 | 400));
      return Ok(());
    }
    if keys.len() > 8 || keys.iter().any(|key| key.is_empty() || key.len() > 128) {
      prop_assert_eq!(reply.status, 400);
      return Ok(());
    }
    prop_assert_eq!(reply.status, 200);
    let mut shown = config.clone();
    shown.retain(|key, _| keys.contains(&key.as_str()));
    let list = reply.json();
    prop_assert_eq!(&list["pigeons"][0]["target"], &Value::from(shown));
    prop_assert_eq!(&list["pigeons"][0]["current"], &json!({}));
    Ok(())
  });
}

/// Whoever may not change the organization's flock is refused, whatever they send, and changes
/// nothing.
#[rstest]
fn nobody_else_changes_a_flock_with_any_body(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let shared = team.new_flock("Garden lights");
  team
    .owner
    .configure_flock(&shared, 0, &json!({ "menu": "waffles" }));

  let caller = prop::sample::select(vec![Caller::Stranger, Caller::SignedOut, Caller::Member]);
  let org = prop_oneof![
    Just(team.org.clone()),
    Just(team.strangers_org.clone()),
    prop::array::uniform16(any::<u8>()).prop_map(uuid),
  ];
  let input = (caller, any::<bool>(), config(), 0..3i64, org);
  fuzz(&input, |(caller, moves, mut config, version, org)| {
    let layer = config.as_object_mut().expect("a config is an object");
    layer.retain(|_, value| !value.is_null());
    if config.to_string().len() > 4096 {
      return Ok(());
    }
    // One of its own each time, since a flock that was wrongly moved cannot be moved again.
    let flock = team.member.new_flock("Porch lights");
    let stored = || (stored_flock(&flock), stored_flock(&shared));
    let before = stored();
    let reply = if moves {
      let route = format!("/flocks/{flock}/transfer");
      team.send(caller, "POST", &route, Some(&json!({ "org_id": org })))
    } else {
      let body = json!({ "target_config": config, "config_version": version });
      let route = format!("/flocks/{shared}/config");
      team.send(caller, "PUT", &route, Some(&body))
    };
    let refused = if caller == Caller::SignedOut {
      401
    } else {
      403
    };
    prop_assert_eq!(reply.status, refused);
    prop_assert!(!reply.text.contains("waffles"));
    prop_assert!(stored() == before, "the refused request changed a flock");
    Ok(())
  });
}

/// Text that is no id in the place of one is refused by every route, and never a 5xx.
#[rstest]
fn no_text_in_place_of_an_id_breaks_a_route(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let write = json!({ "target_config": {}, "config_version": 0 });
  let requests = vec![
    ("DELETE", "", None),
    ("POST", "/transfer", Some(json!({ "org_id": team.org }))),
    ("GET", "/config", None),
    ("PUT", "/config", Some(write)),
    ("GET", "/shadow/versions", None),
  ];

  let input = (prop::sample::select(requests), text(1..40));
  fuzz(&input, |((method, route, body), id)| {
    let route = format!("/flocks/{}{route}", encoded(&id));
    let reply = team.owner.send(method, &route, body.as_ref());
    prop_assert!(
      (400..500).contains(&reply.status),
      "{method} was answered with {}",
      reply.status
    );
    Ok(())
  });
}

/// The version of a stored flock's config.
fn stored_version(flock: &Value) -> i64 {
  flock["config_version"].as_i64().expect("a version")
}

/// Text of any characters but the NUL.
fn text(length: std::ops::Range<usize>) -> impl Strategy<Value = String> {
  let letter = any::<char>().prop_filter("a NUL", |letter| *letter != '\0');
  prop::collection::vec(letter, length).prop_map(String::from_iter)
}

/// Mostly nothing, and otherwise text no config is likely to have as a key.
fn option_of_text() -> impl Strategy<Value = Option<String>> {
  prop_oneof![4 => Just(None), 1 => text(3..8).prop_map(Some)]
}

/// What a pigeon does with a key of its flock: another value, or none.
fn change() -> impl Strategy<Value = Value> {
  prop_oneof![
    Just(Value::Null),
    any::<i32>().prop_map(Value::from),
    Just(json!({ "watts": 9 })),
  ]
}

/// A route that takes a body, and a body that lacks what the route needs or is no JSON at all.
fn unusable_body() -> impl Strategy<Value = (&'static str, &'static str, String)> {
  let route = prop::sample::select(vec![
    ("POST", "/flocks", "name"),
    ("POST", "/flocks/FLOCK/transfer", "org_id"),
    ("PUT", "/flocks/FLOCK/config", "target_config"),
  ]);
  let no_text = prop_oneof![
    Just(Value::Null),
    any::<bool>().prop_map(Value::from),
    any::<i32>().prop_map(Value::from),
    prop::collection::vec(config(), 0..3).prop_map(Value::from),
  ];
  let kind = prop_oneof![
    // An opened object that never ends cannot be JSON, whatever follows.
    1 => text(0..40).prop_map(|text| Err(text.replace('}', ""))),
    1 => config().prop_map(|other| Ok((other, None))),
    2 => (config(), no_text).prop_map(|(other, wrong)| Ok((other, Some(wrong)))),
  ];
  (route, kind).prop_map(|((method, route, field), kind)| {
    let body = match kind {
      Err(text) => format!("{{\"{field}\":{text}"),
      Ok((mut body, wrong)) => {
        let fields = body.as_object_mut().expect("a config is an object");
        fields.remove(field);
        // The version the flock has, so that only the config is at fault.
        fields.insert(String::from("config_version"), json!(1));
        if let Some(wrong) = wrong {
          fields.insert(String::from(field), wrong);
        }
        body.to_string()
      }
    };
    (method, route, body)
  })
}

/// Sixteen bytes written as an id.
fn uuid(bytes: [u8; 16]) -> String {
  let mut id = String::with_capacity(36);
  for (place, byte) in bytes.iter().enumerate() {
    if matches!(place, 4 | 6 | 8 | 10) {
      id.push('-');
    }
    id.push_str(&format!("{byte:02x}"));
  }
  id
}
