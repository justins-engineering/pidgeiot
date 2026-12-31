//! What each role in an organization may do with its pigeons and flocks: a viewer only reads, a
//! member does the daily work, and what decides about the device itself takes a manager.
//!
//! In a route or a body, `PIGEON`, `FLOCK` and `IMAGE` stand for the ids of what the test made, and
//! `OTHER` for a second flock of the same organization.

use rstest::{fixture, rstest};
use serde_json::{Value, json};
use support::alerts::{alert, flock_alerts, state_in, too_hot};
use support::db::unix_seconds;
use support::firmware::{BOARD, id_of, sha256};
use support::flocks::{NO_FLOCK, Team, inside, shared_team};
use support::http::{Reply, send_bytes};
use support::pigeons::{Kept, NOWHERE, stored_pigeon};
use support::roles::{Roles, shared_roles};
use support::stack::api;
use support::timing::{now, wait_until};
use support::{Customer, Image, Pigeon, Timed, db, timed};

const OTHER_BOARD: &str = "garden_light/esp32c6/hpcore";

/// The admin then sends the same and is not refused for who they are, so only the role decided.
/// With no device connected a command is a 409, and so is a grant on an organization's pigeon.
///
/// Every flock of the organization shares one catalog and other tests upload to it meanwhile, so
/// only the row of the test's own image is compared, and what the viewer uploads is looked for.
#[rstest]
#[case::rename("PUT", "/pigeons/PIGEON", Some(json!({ "name": "Garden light" })), 200)]
#[case::configure(
  "PUT",
  "/pigeons/PIGEON/shadow",
  Some(json!({ "target_config": { "menu": "soup" } })),
  200
)]
#[case::suspend("PUT", "/pigeons/PIGEON/suspension", Some(json!({ "suspended": true })), 200)]
#[case::endpoint(
  "PUT",
  "/pigeons/PIGEON/telemetry-endpoint",
  Some(json!({ "telemetry_endpoint": { "url": NOWHERE } })),
  200
)]
#[case::move_to("PUT", "/pigeons/PIGEON/flock", Some(json!({ "flock_id": "OTHER" })), 200)]
#[case::write_dictionary(
  "PUT",
  "/pigeons/PIGEON/log-dictionary",
  Some(json!({ "version": 3 })),
  200
)]
#[case::delete_dictionary("DELETE", "/pigeons/PIGEON/log-dictionary", None, 200)]
#[case::refresh("POST", "/pigeons/PIGEON/token/refresh", None, 200)]
#[case::command("POST", "/pigeons/PIGEON/shell", Some(json!({ "cmd": "help" })), 409)]
#[case::grant(
  "POST",
  "/pigeons/PIGEON/acl",
  Some(json!({ "entity_id": NO_FLOCK, "role": "member" })),
  409
)]
#[case::make_an_alert("POST", "/pigeons/PIGEON/alerts", Some(alert(&too_hot())), 201)]
#[case::delete("DELETE", "/pigeons/PIGEON", None, 200)]
#[case::new_pigeon(
  "POST",
  "/flock/pigeons",
  Some(json!({
    "flock_id": "FLOCK", "connector": { "Https": { "endpoint": "", "token": "" } }
  })),
  201
)]
#[case::configure_the_flock(
  "PUT",
  "/flocks/FLOCK/config",
  Some(json!({ "target_config": { "volume": 3 }, "config_version": 0 })),
  200
)]
#[case::upload(
  "POST",
  "/flocks/FLOCK/firmware?version=2.0.0&board=garden_light",
  Some(json!("the bytes of a new image")),
  200
)]
#[case::bind(
  "PUT",
  "/flocks/FLOCK/firmware/IMAGE/binding",
  Some(json!({ "pigeon_id": "PIGEON" })),
  200
)]
#[case::delete_image("DELETE", "/flocks/FLOCK/firmware/IMAGE", None, 200)]
fn a_viewer_changes_nothing_on_a_pigeon_or_a_flock(
  #[from(timed)] _timed: Timed,
  #[from(shared_roles)] roles: &Roles,
  #[case] method: &str,
  #[case] route: &str,
  #[case] body: Option<Value>,
  #[case] for_the_admin: u16,
) {
  let team = roles.org.team;
  let flock = roles.org.new_flock("Porch lights");
  let other = roles.org.new_flock("Garden lights");
  let pigeon = team.owner.labelled_pigeon(&flock);
  let config = json!({ "menu": "waffles" });
  team.owner.configure(&pigeon, &config).expect_status(200);
  let dictionary = json!({ "build_id": "waffles" });
  let uploaded = team
    .owner
    .send("PUT", &pigeon.route("/log-dictionary"), Some(&dictionary));
  uploaded.expect_status(200);
  let built = Image::new();
  let image = team.owner.uploaded(&flock, &built);
  let fill = |text: &str| {
    text
      .replace("PIGEON", &pigeon.id)
      .replace("FLOCK", &flock)
      .replace("OTHER", &other)
      .replace("IMAGE", id_of(&image))
  };
  let route = fill(route);
  let body = body.map(|body| -> Value {
    serde_json::from_str(&fill(&body.to_string())).expect("the body stays JSON")
  });
  let before = Kept::of(&team.owner, &pigeon);
  let beside = around(&team.owner, &flock, &pigeon, &built);

  let reply = roles.viewer.send(method, &route, body.as_ref());

  assert_eq!(reply.status, 403);
  assert_eq!(before.changed(&Kept::of(&team.owner, &pigeon)), None);
  assert_eq!(around(&team.owner, &flock, &pigeon, &built), beside);
  if route.contains("/firmware?") {
    let sent = body.as_ref().expect("an upload has bytes").to_string();
    let catalog = team.owner.catalog(&flock);
    assert_eq!(row_of(&catalog, &sha256(sent.as_bytes())), None);
  }
  let by_the_admin = team.admin.send(method, &route, body.as_ref());
  assert_eq!(by_the_admin.status, for_the_admin, "for the admin");
}

/// The copy in the database is the one that holds the mail back.
#[rstest]
fn a_viewer_does_not_lift_an_alert_hold(
  #[from(timed)] _timed: Timed,
  #[from(shared_roles)] roles: &Roles,
) {
  let owner = &roles.org.team.owner;
  let pigeon = owner.labelled_pigeon(&roles.org.new_flock("Porch lights"));
  suspend(owner, &pigeon, true).expect_status(200);
  let since = owner.read(&pigeon.route(""))["suspended_at"].clone();
  assert!(since.is_string(), "the pigeon is suspended");

  let reply = suspend(&roles.viewer, &pigeon, false);

  assert_eq!(reply.status, 403);
  let shown = owner.read(&pigeon.route(""))["suspended_at"].clone();
  assert_eq!(shown, since);
  assert_eq!(held_back(&pigeon), json!(true));
}

/// The rest of the config goes back as stored. The admin then sends the same and is let through, so
/// the image fits the board and only the role decided. `OTHER` stands for the second image.
#[rstest]
#[case::another_image("firmware", json!("OTHER"))]
#[case::no_image("firmware", Value::Null)]
#[case::the_same_image_again("firmware_repush", json!(2))]
fn a_member_sends_no_firmware(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] key: &str,
  #[case] mut change: Value,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = team.owner.labelled_pigeon(&flock);
  let [first, second] = [Image::new(), Image::new()];
  for image in [&first, &second] {
    team.admin.uploaded(&flock, image);
  }
  let stored = json!({ "firmware": first.target("1.0.0"), "firmware_repush": 1, "brightness": 40 });
  team.admin.configure(&pigeon, &stored).expect_status(200);
  if change == "OTHER" {
    change = second.target("1.0.0");
  }
  let mut changed = stored.clone();
  changed[key] = change;
  let before = Kept::of(&team.owner, &pigeon);

  let reply = team.member.configure(&pigeon, &changed);

  assert_eq!(reply.status, 403);
  assert_eq!(pigeon.target(), stored);
  assert_eq!(before.changed(&Kept::of(&team.owner, &pigeon)), None);
  let by_the_admin = team.admin.configure(&pigeon, &changed);
  assert_eq!(by_the_admin.status, 200, "for the admin");
}

/// The member edits the pigeon's own config the way the document says to: from what is stored.
#[rstest]
fn a_member_changes_a_setting_beside_the_image(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = team.owner.labelled_pigeon(&flock);
  let image = Image::new();
  team.admin.uploaded(&flock, &image);
  let assigned =
    json!({ "firmware": image.target("1.0.0"), "firmware_repush": 1, "brightness": 40 });
  team.admin.configure(&pigeon, &assigned).expect_status(200);
  let mut config = inside(&team.member.shadow_of(&pigeon)["pigeon_config"]);
  config["brightness"] = json!(70);

  let reply = team.member.configure(&pigeon, &config);

  assert_eq!(reply.status, 200);
  assert_eq!(
    pigeon.target(),
    json!({ "firmware": image.target("1.0.0"), "firmware_repush": 1, "brightness": 70 })
  );
}

/// A new name sent with another board is not taken either.
#[rstest]
fn a_member_changes_neither_the_board_nor_the_endpoint(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let pigeon = team.owner.labelled_pigeon(&team.new_flock("Porch lights"));
  let board = json!({ "name": "Garden light", "board": OTHER_BOARD });
  let endpoint = json!({ "telemetry_endpoint": { "url": NOWHERE } });
  let ask = |who: &Customer| {
    [("", &board), ("/telemetry-endpoint", &endpoint)]
      .map(|(rest, body)| who.send("PUT", &pigeon.route(rest), Some(body)).status)
  };
  let shown = || {
    let seen = team.owner.read(&pigeon.route(""));
    json!([
      seen["name"],
      seen["board"],
      seen["telemetry_endpoint"]["url"]
    ])
  };
  let before = Kept::of(&team.owner, &pigeon);

  assert_eq!(ask(&team.member), [403, 403]);
  assert_eq!(before.changed(&Kept::of(&team.owner, &pigeon)), None);

  let rename = json!({ "name": "Shed light", "board": BOARD });
  let renamed = team.member.send("PUT", &pigeon.route(""), Some(&rename));
  assert_eq!(renamed.status, 200);
  assert_eq!(shown(), json!(["Shed light", BOARD, null]));

  assert_eq!(ask(&team.admin), [200, 200]);
  assert_eq!(shown(), json!(["Garden light", OTHER_BOARD, NOWHERE]));
}

#[rstest]
fn a_member_holds_and_resumes_the_alerts(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let pigeon = team.owner.labelled_pigeon(&team.new_flock("Porch lights"));
  let since = || team.owner.read(&pigeon.route(""))["suspended_at"].clone();
  let start = now();

  let held = suspend(&team.member, &pigeon, true);

  assert_eq!(held.status, 200);
  let time = unix_seconds(since().as_str().expect("the owner reads since when"));
  assert!((start..=now()).contains(&time), "suspended at {time}");
  assert_eq!(held_back(&pigeon), json!(true));

  let resumed = suspend(&team.member, &pigeon, false);

  assert_eq!(resumed.status, 200);
  assert_eq!(since(), Value::Null);
  assert_eq!(held_back(&pigeon), json!(false));
}

/// Someone let in with each role by the owner, who made the pigeon.
#[rstest]
#[case::owner("owner", "owner")]
#[case::admin("admin", "owner")]
#[case::member("member", "member")]
#[case::viewer("viewer", "viewer")]
fn the_detail_names_the_callers_level(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] role: &str,
  #[case] level: &str,
) {
  let org = team.new_org_of_the_owner();
  org.join(&team.member, role);
  let pigeon = org.new_pigeon_by(&team.owner);

  let detail = team.member.read(&pigeon.route("/detail"));

  assert_eq!(detail["acl"], json!({ "entity_id": org.id, "role": level }));
}

/// A device that reported once, with everything a viewer can look at. Nothing changes it.
struct Watched {
  viewer: &'static Customer,
  flock: String,
  pigeon: Pigeon,
  sha256: String,
  alert: String,
  flocks_alert: String,
  /// When the device had not been heard of yet.
  before: i64,
}

/// The test's own SQL fires the alerts. They wait for a reading the device never sends, so nothing
/// else moves them.
#[fixture]
#[once]
fn watched(#[from(shared_roles)] roles: &'static Roles) -> Watched {
  let owner = &roles.org.team.owner;
  let flock = roles.org.new_flock("Porch lights");
  let pigeon = owner.labelled_pigeon(&flock);
  let config = json!({ "menu": "waffles" });
  owner.configure(&pigeon, &config).expect_status(200);
  let image = Image::new();
  owner.uploaded(&flock, &image);

  let before = now();
  let reading = json!({ "temp_c": "21.5" });
  let sent = pigeon.send("POST", "/telemetry", Some(&reading));
  sent.expect_status(202);
  wait_until("the reading is stored", || {
    owner.read(&pigeon.route("/telemetry"))[0]["value"] == "21.5"
  });
  let logs = api(&format!("/device/pigeons/{}/logs", pigeon.id));
  let bearer = pigeon.bearer();
  send_bytes("POST", &logs, &[("Authorization", &bearer)], b"porch").expect_status(200);

  let condition = json!({ "Threshold": { "key": "humidity", "comparator": "Gt", "value": 80.0 } });
  let [alert, flocks_alert] = [pigeon.route("/alerts"), flock_alerts(&flock)].map(|route| {
    let id = id_of(&owner.new_alert(&route, &alert(&condition))).to_owned();
    let fired = db().execute(
      "INSERT INTO alert_state (alert_definition_id, pigeon_id, status, first_true_at)
       VALUES ($1::text::uuid, $2, 'firing', now())",
      &[&id, &pigeon.id],
    );
    assert_eq!(fired.expect("the alert can be fired"), 1);
    id
  });
  Watched {
    viewer: &roles.viewer,
    flock,
    pigeon,
    sha256: image.sha256,
    alert,
    flocks_alert,
    before,
  }
}

/// `at` is where in the answer the value stands. `SHA256`, `ALERT` and `FLOCKS_ALERT` stand for the
/// image's checksum and the ids of the two alerts. Of a list of images it is the row of the test's
/// own that is looked at, because other tests upload to the same catalog meanwhile.
#[rstest]
#[case::pigeon("GET", "/pigeons/PIGEON", None, "/name", json!("Porch light"))]
#[case::detail("GET", "/pigeons/PIGEON/detail", None, "/pigeon/name", json!("Porch light"))]
#[case::telemetry("GET", "/pigeons/PIGEON/telemetry", None, "/0/value", json!("21.5"))]
#[case::logs("GET", "/pigeons/PIGEON/logs", None, "/0/data", json!("cG9yY2g="))]
#[case::shadow(
  "GET",
  "/pigeons/PIGEON/shadow",
  None,
  "/target_config",
  json!({ "menu": "waffles" })
)]
#[case::firmware("GET", "/pigeons/PIGEON/firmware", None, "/sha256", json!("SHA256"))]
#[case::alerts("GET", "/pigeons/PIGEON/alerts", None, "/0/id", json!("ALERT"))]
#[case::alert_states(
  "GET",
  "/pigeons/PIGEON/alerts/state",
  None,
  "/0/alert_definition_id",
  json!("ALERT")
)]
#[case::many_pigeons("POST", "/pigeons/batch", Some(json!(["PIGEON"])), "/0/id", json!("PIGEON"))]
#[case::many_readings(
  "POST",
  "/pigeons/batch/telemetry",
  Some(json!({ "ids": ["PIGEON"] })),
  "/0/telemetry/0/value",
  json!("21.5")
)]
#[case::flocks("GET", "/flocks", None, "/pigeon_ids", json!(["PIGEON"]))]
#[case::flocks_firmware("GET", "/flocks/FLOCK/firmware", None, "/sha256", json!("SHA256"))]
#[case::flocks_alerts("GET", "/flocks/FLOCK/alerts", None, "/0/id", json!("FLOCKS_ALERT"))]
#[case::flocks_alert_states(
  "GET",
  "/flocks/FLOCK/alerts/state",
  None,
  "/0/alert_definition_id",
  json!("FLOCKS_ALERT")
)]
#[case::flocks_config("GET", "/flocks/FLOCK/config", None, "/members", json!(1))]
#[case::flocks_versions(
  "GET",
  "/flocks/FLOCK/shadow/versions",
  None,
  "/pigeons/0/pigeon_id",
  json!("PIGEON")
)]
fn a_viewer_reads_what_the_document_gives_them(
  #[from(timed)] _timed: Timed,
  watched: &Watched,
  #[case] method: &str,
  #[case] route: &str,
  #[case] body: Option<Value>,
  #[case] at: &str,
  #[case] expected: Value,
) {
  let fill = |text: &str| {
    text
      .replace("SHA256", &watched.sha256)
      .replace("FLOCKS_ALERT", &watched.flocks_alert)
      .replace("ALERT", &watched.alert)
      .replace("PIGEON", &watched.pigeon.id)
      .replace("FLOCK", &watched.flock)
  };
  let filled = |value: Value| -> Value {
    serde_json::from_str(&fill(&value.to_string())).expect("it stays JSON")
  };

  let reply = watched
    .viewer
    .send(method, &fill(route), body.map(filled).as_ref());

  assert_eq!(reply.status, 200);
  let mut answer = reply.json();
  if route == "/flocks" {
    let flocks = answer.as_array().into_iter().flatten();
    let mut ours = flocks.filter(|one| one["id"] == watched.flock.as_str());
    answer = ours.next().expect("the flock is listed").clone();
  } else if route == "/pigeons/PIGEON/shadow" {
    answer["target_config"] = inside(&answer["target_config"]);
  } else if route.ends_with("/firmware") {
    answer = json!(row_of(&answer, &watched.sha256));
  }
  assert_eq!(answer.pointer(at), Some(&filled(expected)), "{at}");
  match route {
    "/pigeons/PIGEON" => assert_heard_of(watched, &answer),
    "/pigeons/PIGEON/detail" => assert_heard_of(watched, &answer["pigeon"]),
    "/pigeons/PIGEON/telemetry" => assert_eq!(answer[0]["key"], "temp_c"),
    "/pigeons/PIGEON/alerts/state" => assert_fires(watched, &answer, &watched.alert),
    "/flocks/FLOCK/alerts/state" => assert_fires(watched, &answer, &watched.flocks_alert),
    _ => {}
  }
}

#[track_caller]
fn assert_heard_of(watched: &Watched, pigeon: &Value) {
  let seen = pigeon["last_seen_at"].as_str();
  let seen = unix_seconds(seen.expect("the device was heard of"));
  assert!((watched.before..=now()).contains(&seen), "seen at {seen}");
}

#[track_caller]
fn assert_fires(watched: &Watched, states: &Value, alert: &str) {
  assert_eq!(state_in(states, alert, &watched.pigeon.id).0, "Firing");
}

#[rstest]
fn a_change_of_role_counts_both_ways(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  org.join(&team.member, "viewer");
  let pigeon = org.new_pigeon_by(&team.owner);
  let rename = |name: &str| {
    let body = json!({ "name": name });
    let reply = team.member.send("PUT", &pigeon.route(""), Some(&body));
    let shown = team.owner.read(&pigeon.route(""))["name"].clone();
    (reply.status, shown)
  };

  org.change_role(&team.member, "member");
  assert_eq!(rename("Garden light"), (200, json!("Garden light")));

  org.change_role(&team.member, "viewer");
  assert_eq!(rename("Shed light"), (403, json!("Garden light")));
}

/// What else of a flock its owner reads: its entry in the list, its config, the row of one image
/// in its catalog, and the alerts of a pigeon in it.
fn around(owner: &Customer, flock: &str, pigeon: &Pigeon, image: &Image) -> Value {
  let row = row_of(&owner.catalog(flock), &image.sha256);
  json!({
    "flock": owner.listed(flock),
    "config": owner.flock_config(flock),
    "firmware": row.expect("the image is in the catalog"),
    "alerts": owner.read(&pigeon.route("/alerts")),
  })
}

/// The row of the image with this checksum in a list of images.
fn row_of(images: &Value, sha256: &str) -> Option<Value> {
  let mut rows = images.as_array().expect("the images are a list").iter();
  rows.find(|row| row["sha256"] == sha256).cloned()
}

fn suspend(who: &Customer, pigeon: &Pigeon, suspended: bool) -> Reply {
  let body = json!({ "suspended": suspended });
  who.send("PUT", &pigeon.route("/suspension"), Some(&body))
}

/// What the copy says that decides about alerts.
fn held_back(pigeon: &Pigeon) -> Value {
  stored_pigeon(&pigeon.id).expect("the pigeon is stored")["suspended"].clone()
}
