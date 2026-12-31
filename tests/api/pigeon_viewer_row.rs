//! What a role on a personal pigeon's own access list lets a friend do: `viewer` only reads, and a
//! text the document does not name means a member.
//!
//! In a request or an answer, `PIGEON` stands for the pigeon's id, `FRIEND` for the friend's
//! account id, and `SHA256` and `ALERT` for the checksum of an image and the id of an alert.

use rstest::{fixture, rstest};
use serde_json::{Value, json};
use support::alerts::{alert, too_hot};
use support::firmware::id_of;
use support::flocks::inside;
use support::http::send_bytes;
use support::pigeons::{Kept, NOWHERE};
use support::stack::api;
use support::timing::wait_until;
use support::{Customer, Image, Pigeon, Timed, db, timed};

const OTHER_BOARD: &str = "garden_light/esp32c6/hpcore";

/// The people of this file. One owner makes the pigeons whose routes take a member and the other
/// all the rest, because a free account has room for ten pigeons and one alert.
struct People {
  owner: Customer,
  other_owner: Customer,
  friend: Customer,
  /// The friend's account id.
  account: String,
}

#[fixture]
#[once]
fn people() -> People {
  let friend = Customer::sign_up();
  People {
    owner: Customer::sign_up(),
    other_owner: Customer::sign_up(),
    account: friend.account_id(),
    friend,
  }
}

/// The owner then gives the friend the role the route takes, who sends the same and is not refused
/// for who they are, so only the role decided. With no device connected a command is a 409.
#[rstest]
#[case::rename("PUT", "", Some(json!({ "name": "Garden light" })), "member", 200)]
#[case::configure(
  "PUT",
  "/shadow",
  Some(json!({ "target_config": { "menu": "soup" } })),
  "member",
  200
)]
#[case::suspend("PUT", "/suspension", Some(json!({ "suspended": true })), "member", 200)]
#[case::resume("PUT", "/suspension", Some(json!({ "suspended": false })), "member", 200)]
#[case::write_dictionary(
  "PUT",
  "/log-dictionary",
  Some(json!({ "version": 3 })),
  "member",
  200
)]
#[case::delete_dictionary("DELETE", "/log-dictionary", None, "member", 200)]
#[case::make_an_alert("POST", "/alerts", Some(alert(&too_hot())), "member", 201)]
#[case::board("PUT", "", Some(json!({ "board": OTHER_BOARD })), "owner", 200)]
#[case::endpoint(
  "PUT",
  "/telemetry-endpoint",
  Some(json!({ "telemetry_endpoint": { "url": NOWHERE } })),
  "owner",
  200
)]
#[case::refresh("POST", "/token/refresh", None, "owner", 200)]
#[case::command("POST", "/shell", Some(json!({ "cmd": "help" })), "owner", 409)]
#[case::read_access("GET", "/acl", None, "owner", 200)]
#[case::raise_themselves(
  "POST",
  "/acl",
  Some(json!({ "entity_id": "FRIEND", "role": "owner" })),
  "owner",
  200
)]
#[case::delete("DELETE", "", None, "owner", 200)]
fn a_friend_who_may_only_look_changes_nothing_on_a_personal_pigeon(
  #[from(timed)] _timed: Timed,
  people: &People,
  #[case] method: &str,
  #[case] rest: &str,
  #[case] body: Option<Value>,
  #[case] enough: &str,
  #[case] taken: u16,
) {
  let owner = match enough {
    "member" => &people.owner,
    _ => &people.other_owner,
  };
  let pigeon = set_up(owner);
  if body == Some(json!({ "suspended": false })) {
    let held = json!({ "suspended": true });
    let held = owner.send("PUT", &pigeon.route("/suspension"), Some(&held));
    held.expect_status(200);
  }
  let body = body.map(|body| -> Value {
    let text = body.to_string().replace("FRIEND", &people.account);
    serde_json::from_str(&text).expect("the body stays JSON")
  });
  let route = pigeon.route(rest);
  let let_in = |role: &str| {
    let granted = owner.grant(&pigeon, &people.account, role);
    granted.expect_status(200);
  };
  let_in("viewer");
  let before = Kept::of(owner, &pigeon);
  let alerts = owner.read(&pigeon.route("/alerts"));

  let reply = people.friend.send(method, &route, body.as_ref());

  assert_eq!(reply.status, 403);
  assert_eq!(before.changed(&Kept::of(owner, &pigeon)), None);
  assert_eq!(owner.read(&pigeon.route("/alerts")), alerts);
  let_in(enough);
  let with_the_role = people.friend.send(method, &route, body.as_ref());
  assert_eq!(with_the_role.status, taken, "with the role {enough}");
}

/// A device that reported once, and a friend who may only look at it. Nothing changes it.
struct Watched {
  people: &'static People,
  pigeon: Pigeon,
  sha256: String,
  alert: String,
}

/// The test's own SQL fires the alert. It waits for a reading the device never sends, so nothing
/// else moves it.
#[fixture]
#[once]
fn watched(people: &'static People) -> Watched {
  let owner = &people.other_owner;
  let pigeon = set_up(owner);
  let flock = owner.read(&pigeon.route(""))["flock_id"].clone();
  let image = Image::new();
  owner.uploaded(flock.as_str().expect("a pigeon has a flock"), &image);

  let reading = json!({ "temp_c": "21.5" });
  let sent = pigeon.send("POST", "/telemetry", Some(&reading));
  sent.expect_status(202);
  wait_until("the reading is stored", || {
    owner.read(&pigeon.route("/telemetry"))[0]["value"] == "21.5"
  });
  let logs = api(&format!("/device/pigeons/{}/logs", pigeon.id));
  let bearer = pigeon.bearer();
  send_bytes("POST", &logs, &[("Authorization", &bearer)], b"porch").expect_status(200);

  let made = owner.new_alert(&pigeon.route("/alerts"), &alert(&too_hot()));
  let alert = id_of(&made).to_owned();
  let fired = db().execute(
    "INSERT INTO alert_state (alert_definition_id, pigeon_id, status, first_true_at)
     VALUES ($1::text::uuid, $2, 'firing', now())",
    &[&alert, &pigeon.id],
  );
  assert_eq!(fired.expect("the alert can be fired"), 1);
  let granted = owner.grant(&pigeon, &people.account, "viewer");
  granted.expect_status(200);
  Watched {
    people,
    pigeon,
    sha256: image.sha256,
    alert,
  }
}

/// `at` is where in the answer the value stands.
#[rstest]
#[case::pigeon("GET", "/pigeons/PIGEON", None, "/name", json!("Porch light"))]
#[case::detail("GET", "/pigeons/PIGEON/detail", None, "/pigeon/name", json!("Porch light"))]
#[case::their_own_row(
  "GET",
  "/pigeons/PIGEON/detail",
  None,
  "/acl",
  json!({ "entity_id": "FRIEND", "role": "viewer" })
)]
#[case::shadow(
  "GET",
  "/pigeons/PIGEON/shadow",
  None,
  "/target_config",
  json!({ "menu": "waffles" })
)]
#[case::firmware("GET", "/pigeons/PIGEON/firmware", None, "/0/sha256", json!("SHA256"))]
#[case::telemetry("GET", "/pigeons/PIGEON/telemetry", None, "/0/value", json!("21.5"))]
#[case::logs("GET", "/pigeons/PIGEON/logs", None, "/0/data", json!("cG9yY2g="))]
#[case::alerts("GET", "/pigeons/PIGEON/alerts", None, "/0/id", json!("ALERT"))]
#[case::alert_states("GET", "/pigeons/PIGEON/alerts/state", None, "/0/status", json!("Firing"))]
#[case::many_pigeons("POST", "/pigeons/batch", Some(json!(["PIGEON"])), "/0/id", json!("PIGEON"))]
#[case::many_readings(
  "POST",
  "/pigeons/batch/telemetry",
  Some(json!({ "ids": ["PIGEON"] })),
  "/0/telemetry/0/value",
  json!("21.5")
)]
fn a_friend_who_may_only_look_reads_a_personal_pigeon(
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
      .replace("ALERT", &watched.alert)
      .replace("PIGEON", &watched.pigeon.id)
      .replace("FRIEND", &watched.people.account)
  };
  let filled = |value: Value| -> Value {
    serde_json::from_str(&fill(&value.to_string())).expect("it stays JSON")
  };
  let friend = &watched.people.friend;

  let reply = friend.send(method, &fill(route), body.map(filled).as_ref());

  assert_eq!(reply.status, 200);
  let mut answer = reply.json();
  if at == "/target_config" {
    answer["target_config"] = inside(&answer["target_config"]);
  }
  assert_eq!(answer.pointer(at), Some(&filled(expected)), "{at}");
}

/// Only that the route lets them in. What a history holds is not looked at.
#[rstest]
fn a_friend_who_may_only_look_is_let_into_the_history(
  #[from(timed)] _timed: Timed,
  watched: &Watched,
) {
  let route = watched.pigeon.route("/telemetry/history");

  let reply = watched.people.friend.send("GET", &route, None);

  assert_eq!(reply.status, 200);
}

#[rstest]
#[case::a_capital("Viewer")]
#[case::a_role_of_their_own("night shift")]
fn a_role_the_document_does_not_name_lets_a_friend_in_as_a_member(
  #[from(timed)] _timed: Timed,
  people: &People,
  #[case] role: &str,
) {
  let (owner, friend) = (&people.owner, &people.friend);
  let pigeon = set_up(owner);
  let granted = owner.grant(&pigeon, &people.account, role);
  granted.expect_status(200);
  let config = json!({ "brightness": 40 });
  let hold = json!({ "suspended": true });

  let configured = friend.configure(&pigeon, &config);
  let held = friend.send("PUT", &pigeon.route("/suspension"), Some(&hold));
  let list = friend.send("GET", &pigeon.route("/acl"), None);

  assert_eq!(configured.status, 200, "for the config");
  assert_eq!(pigeon.target(), config);
  assert_eq!(held.status, 200, "for the suspension");
  let since = &owner.read(&pigeon.route(""))["suspended_at"];
  assert!(since.is_string(), "the pigeon is suspended");
  assert_eq!(list.status, 403, "for the access list");
}

/// Registers a device in a flock of its own, with a config and a log dictionary to lose.
fn set_up(owner: &Customer) -> Pigeon {
  let pigeon = owner.labelled_pigeon(&owner.new_flock("Porch lights"));
  let config = json!({ "menu": "waffles" });
  owner.configure(&pigeon, &config).expect_status(200);
  let dictionary = json!({ "build_id": "waffles" });
  let uploaded = owner.send("PUT", &pigeon.route("/log-dictionary"), Some(&dictionary));
  uploaded.expect_status(200);
  pigeon
}
