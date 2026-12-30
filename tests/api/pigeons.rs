//! Registering a pigeon, `POST /flock/pigeons`, and reading it back.
//!
//! The pigeons are the organization's, whose plan has room for them. Who may do it is in
//! `pigeon_access.rs`, and how many in `pigeon_limit.rs`.

use rstest::rstest;
use serde_json::{Value, json};
use support::db::unix_seconds;
use support::device::{new_pigeon_in, token_in};
use support::firmware::{BOARD, id_of};
use support::flocks::{Team, shared_team};
use support::pigeons::stored_pigeon;
use support::timing::now;
use support::{Pigeon, Timed, timed};

#[rstest]
#[case::https("Https", "https://")]
#[case::coap("Coap", "coaps://")]
#[case::mqtt("Mqtt", "mqtts://")]
fn a_new_pigeon_is_kept_as_sent_with_a_token_that_works(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] transport: &str,
  #[case] scheme: &str,
) {
  let flock = team.new_flock("Porch lights");
  let name = " Porch \"light\" №7 🐦 ";
  let body = json!({
    "flock_id": flock, "name": name, "serial": "A-17", "tags": "porch,north", "board": BOARD,
    "connector": { transport: { "endpoint": "https://example.com/mine", "token": "made-up" } },
  });

  let reply = team.owner.send("POST", "/flock/pigeons", Some(&body));

  assert_eq!(reply.status, 201);
  let mut answer = reply.json();
  let id = id_of(&answer["pigeon"]).to_owned();
  assert!(
    id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit()),
    "the id is {id}"
  );
  let location = format!("/pigeons/{id}");
  assert_eq!(reply.header("location"), Some(location.as_str()));

  let connector = answer["pigeon"]["connector"].take();
  let shown = &connector[transport];
  let endpoint = shown["endpoint"].as_str().expect("an endpoint is text");
  assert!(endpoint.starts_with(scheme), "the endpoint is {endpoint}");
  let device = Pigeon {
    id: id.clone(),
    token: token_in(&json!({ "connector": connector }), transport),
  };
  assert_eq!(device.send("GET", "/shadow", None).status, 200);
  let made_up = device.send_with_token(Some("made-up"), "GET", "/shadow", None);
  assert_eq!(made_up.status, 401);
  if transport == "Https" {
    assert!(endpoint.ends_with(&format!("/device/pigeons/{id}")));
  } else {
    assert_eq!(shown["tls_psk_identity"], id.as_str());
    let key = shown["tls_psk_secret"].as_str().unwrap_or_default();
    assert!(
      key.len() == 32 && key.bytes().all(|byte| byte.is_ascii_hexdigit()),
      "the key is not 32 hex digits"
    );
  }
  if transport == "Mqtt" {
    assert!(endpoint.ends_with(":8883"), "the endpoint is {endpoint}");
  }

  let read = team.owner.read(&location);
  assert_eq!(read["connector"][transport]["endpoint"], endpoint);
  for pigeon in [&answer["pigeon"], &read] {
    assert_eq!(pigeon["id"], id.as_str());
    assert_eq!(pigeon["flock_id"], flock.as_str());
    assert_eq!(pigeon["name"], name);
    assert_eq!(pigeon["serial"], "A-17");
    assert_eq!(pigeon["tags"], "porch,north");
    assert_eq!(pigeon["board"], BOARD);
    let time = |field: &str| unix_seconds(pigeon[field].as_str().expect("a time is text"));
    assert!((now() - time("created_at")).abs() < 60, "made just now");
    assert!(time("token_expires_at") > now(), "the token has expired");
  }
  assert_eq!(
    answer["acl"],
    json!({ "entity_id": team.user_id(&team.owner), "role": "owner" })
  );
  let shadow = &answer["shadow"];
  assert_eq!(shadow["target_version"], 0);
  assert_eq!(shadow["current_version"], 0);
  assert_eq!(shadow["target_config"], "{}");
  assert_eq!(shadow["current_config"], "{}");
  let listed = team.owner.listed(&flock).expect("the flock is listed");
  assert_eq!(listed["pigeon_ids"], json!([id]));
}

#[rstest]
fn a_pigeon_needs_no_more_than_a_flock_and_a_connector(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let body =
    json!({ "flock_id": flock, "connector": { "Https": { "endpoint": "", "token": "" } } });

  let reply = team.owner.send("POST", "/flock/pigeons", Some(&body));

  let answer = reply.expect_status(201).json();
  let id = id_of(&answer["pigeon"]);
  let read = team.owner.read(&format!("/pigeons/{id}"));
  for field in ["name", "serial", "tags", "board", "suspended_at"] {
    assert_eq!(read[field], Value::Null, "{field}");
  }
  let stored = stored_pigeon(id).expect("the pigeon is stored");
  assert_eq!(stored["flock_id"], flock.as_str());
  assert_eq!(stored["name"], Value::Null);
}

#[rstest]
#[case::no_flock(r#"{"connector":CONNECTOR}"#)]
#[case::a_flock_that_is_no_id(r#"{"flock_id":"porch","connector":CONNECTOR}"#)]
#[case::no_connector(r#"{"flock_id":"FLOCK"}"#)]
#[case::null_connector(r#"{"flock_id":"FLOCK","connector":null}"#)]
#[case::a_connector_as_text(r#"{"flock_id":"FLOCK","connector":"https"}"#)]
#[case::an_unknown_connector(
  r#"{"flock_id":"FLOCK","connector":{"Zigbee":{"endpoint":"","token":""}}}"#
)]
#[case::a_name_that_is_a_number(r#"{"flock_id":"FLOCK","name":7,"connector":CONNECTOR}"#)]
#[case::cut_off(r#"{"flock_id":"FLOCK","connector":CONNECTOR"#)]
#[case::no_json("FLOCK")]
#[case::nothing("")]
fn a_pigeon_without_what_it_needs_is_not_made(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] body: &str,
) {
  let flock = team.new_flock("Porch lights");
  let body = body
    .replace("FLOCK", &flock)
    .replace("CONNECTOR", r#"{"Https":{"endpoint":"","token":""}}"#);

  let reply = team.owner.send_text("POST", "/flock/pigeons", Some(&body));

  assert_eq!(reply.status, 400);
  let listed = team.owner.listed(&flock).expect("the flock is listed");
  assert_eq!(listed["pigeon_ids"], json!([]));
}

/// Neither by a read nor in the answer to a change.
#[rstest]
fn a_pigeons_secrets_are_shown_only_when_it_is_made(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[values("Https", "Coap", "Mqtt")] transport: &str,
) {
  let flock = team.new_flock("Porch lights");
  let other = team.new_flock("Garden lights");
  let body =
    json!({ "flock_id": flock, "connector": { transport: { "endpoint": "", "token": "" } } });
  let made = team.owner.send("POST", "/flock/pigeons", Some(&body));
  let made = made.expect_status(201).json();
  let token = token_in(&made["pigeon"], transport);
  let key = made["pigeon"]["connector"][transport]["tls_psk_secret"].as_str();
  let id = id_of(&made["pigeon"]);

  let batch = json!([id]);
  let requests = [
    ("GET", "", None),
    ("GET", "/detail", None),
    ("GET", "/shadow", None),
    ("GET", "/acl", None),
    ("PUT", "", Some(json!({ "name": "Garden light" }))),
    ("PUT", "/flock", Some(json!({ "flock_id": other }))),
    ("PUT", "/suspension", Some(json!({ "suspended": true }))),
    (
      "PUT",
      "/shadow",
      Some(json!({ "target_config": { "a": 1 } })),
    ),
  ];
  let mut replies: Vec<_> = requests
    .iter()
    .map(|(method, rest, body)| {
      let route = format!("/pigeons/{id}{rest}");
      (
        route.clone(),
        team.owner.send(method, &route, body.as_ref()),
      )
    })
    .collect();
  let many = team.owner.send("POST", "/pigeons/batch", Some(&batch));
  replies.push((String::from("/pigeons/batch"), many));

  for (route, reply) in replies {
    let reply = reply.expect_status(200);
    assert!(!reply.text.contains(&token), "{route} shows the token");
    assert!(
      key.is_none_or(|key| !reply.text.contains(key)),
      "{route} shows the key"
    );
  }
  let read = team.owner.read(&format!("/pigeons/{id}"));
  assert!(
    read["connector"][transport]["token"] == "",
    "the token is not blank"
  );
}

/// The list shows how often to expect the device from what it runs, not from what it is to run.
#[rstest]
fn a_pigeon_shows_the_interval_its_device_reported(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_in(&team.owner, &flock, "Https");
  let target = json!({ "telemetry_interval": 30 });
  team.owner.configure(&pigeon, &target).expect_status(200);
  let shown = || {
    let many = team
      .owner
      .send("POST", "/pigeons/batch", Some(&json!([pigeon.id])));
    [
      team.owner.read(&pigeon.route("")),
      team.owner.read(&pigeon.route("/detail"))["pigeon"].clone(),
      many.expect_status(200).json()[0].clone(),
    ]
    .map(|pigeon| pigeon["telemetry_interval_secs"].clone())
  };
  assert_eq!(shown(), [Value::Null, Value::Null, Value::Null]);

  let report = json!({ "current_config": { "telemetry_interval": 60 }, "current_version": 1 });
  let reply = pigeon.send("POST", "/shadow", Some(&report));
  reply.expect_status(200);

  assert_eq!(shown(), [json!(60), json!(60), json!(60)]);
}

#[rstest]
fn the_detail_holds_the_pigeon_and_its_shadow(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = team.owner.labelled_pigeon(&flock);
  let config = json!({ "brightness": 40, "colour": null });
  team.owner.configure(&pigeon, &config).expect_status(200);

  let detail = team.owner.read(&pigeon.route("/detail"));

  assert!(
    detail["pigeon"] == team.owner.read(&pigeon.route("")),
    "the detail holds another pigeon than its own route"
  );
  assert_eq!(detail["pigeon"]["serial"], "A-17");
  assert_eq!(detail["shadow"], team.owner.shadow_of(&pigeon));
  assert_eq!(detail["shadow"]["target_config"], r#"{"brightness":40}"#);
}

/// A pigeon's id is its own kind of id, so a flock's or any other text is no pigeon.
#[rstest]
#[case::read("GET", "", None)]
#[case::detail("GET", "/detail", None)]
#[case::edit("PUT", "", Some(json!({ "name": "Garden light" })))]
#[case::move_to("PUT", "/flock", Some(json!({ "flock_id": "FLOCK" })))]
#[case::suspend("PUT", "/suspension", Some(json!({ "suspended": true })))]
#[case::delete("DELETE", "", None)]
#[case::access("GET", "/acl", None)]
#[case::grant("POST", "/acl", Some(json!({ "entity_id": "FLOCK", "role": "member" })))]
#[case::shadow("GET", "/shadow", None)]
#[case::configure("PUT", "/shadow", Some(json!({ "target_config": {} })))]
#[case::command("POST", "/shell", Some(json!({ "cmd": "help" })))]
#[case::endpoint("PUT", "/telemetry-endpoint", Some(json!({ "telemetry_endpoint": null })))]
#[case::logs("GET", "/logs", None)]
#[case::read_dictionary("GET", "/log-dictionary", None)]
#[case::write_dictionary("PUT", "/log-dictionary", Some(json!({ "version": 3 })))]
#[case::delete_dictionary("DELETE", "/log-dictionary", None)]
fn an_id_that_is_no_pigeons_is_a_bad_request(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[values("porch-light", "0123abcd", "FLOCK")] id: &str,
  #[case] method: &str,
  #[case] rest: &str,
  #[case] body: Option<Value>,
) {
  let flock = team.new_flock("Porch lights");
  let route = format!("/pigeons/{id}{rest}").replace("FLOCK", &flock);
  let body = body.map(|body| body.to_string().replace("FLOCK", &flock));

  let reply = team.owner.send_text(method, &route, body.as_deref());

  assert_eq!(reply.status, 400);
}
