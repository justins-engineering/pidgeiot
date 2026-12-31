//! That no secret gets into an organization's activity record, `GET /orgs/:org_id/activity`: a
//! forwarding address is kept as its host, a command as its first word and a config as its keys.
//!
//! The document does not say which field holds the host and the first word, so either may.

use rstest::rstest;
use serde_json::{Value, json};
use support::activity::stored_texts;
use support::device::token_in;
use support::firmware::{id_of, new_pigeon_for};
use support::flocks::{Caller, Team, shared_team};
use support::{Pigeon, Timed, timed};

/// Seven changes, each with something in it that is nobody else's to read.
#[rstest]
fn a_secret_a_person_sends_is_nowhere_in_the_record(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let owner = &team.owner;
  let flock = org.new_flock("Porch lights");
  let noted = org.newest_entry();

  let config = json!({ "lamp_mode": "avocet", "panel_rows": [{ "text": "godwit" }] });
  owner.configure_flock(&flock, 0, &config);
  // Over CoAP, because such a pigeon has a pre-shared key as well.
  let new = json!({
    "flock_id": flock, "name": "Alder",
    "connector": { "Coap": { "endpoint": "", "token": "" } },
  });
  let made = owner.send("POST", "/flock/pigeons", Some(&new));
  let made = made.expect_status(201).json()["pigeon"].take();
  let pigeon = Pigeon {
    id: id_of(&made).to_owned(),
    token: token_in(&made, "Coap"),
  };
  let endpoint = json!({
    "url": "http://finch:heron@127.0.0.1:9/plover?key=osprey", "auth_token": "merlin",
  });
  let body = json!({ "telemetry_endpoint": endpoint });
  let forwarded = owner.send("PUT", &pigeon.route("/telemetry-endpoint"), Some(&body));
  forwarded.expect_status(200);
  // No device is connected that could run it.
  let command = json!({ "cmd": "lamptest dunlin curlew" });
  let asked = owner.send("POST", &pigeon.route("/shell"), Some(&command));
  asked.expect_status(409);
  let config = json!({ "stop_name": "whimbrel", "night_plan": { "from": "turnstone" } });
  owner.configure(&pigeon, &config).expect_status(200);
  let renewed = owner.send("POST", &pigeon.route("/token/refresh"), None);
  let renewed = renewed.expect_status(200).json();
  let invite = org.invite("someone.new@example.com", "member");

  let entries = org.entries_after(noted.as_deref(), 7);
  let read = org.send(Caller::Owner, "GET", "/activity", None);
  let read = read.expect_status(200);
  assert_eq!(read.json()["more"], false, "this is the whole record");
  let secrets = [
    ("a value of the flock's config", "avocet"),
    ("a nested value of the flock's config", "godwit"),
    ("the user of the address", "finch"),
    ("the password of the address", "heron"),
    ("the path of the address", "plover"),
    ("the query of the address", "osprey"),
    ("the token for the address", "merlin"),
    ("the command's first argument", "dunlin"),
    ("the command's second argument", "curlew"),
    ("a value of the pigeon's config", "whimbrel"),
    ("a nested value of the pigeon's config", "turnstone"),
    ("the device's old token", inner(&pigeon.token)),
    ("the device's new token", inner(&token_in(&renewed, "Coap"))),
    ("the device's old key", inner(&key_in(&made))),
    ("the device's new key", inner(&key_in(&renewed))),
    ("the invite's token", inner(&invite.token)),
  ]
  .map(|(what, text)| (what, String::from(text)));
  for (record, text) in [
    ("as it is answered", &read.text),
    ("as it is stored", &stored_texts(&org.id)),
  ] {
    let told = secrets.iter().filter(|(_, secret)| text.contains(secret));
    let told: Vec<_> = told.map(|(what, _)| *what).collect();
    assert_eq!(told, [""; 0], "what the record tells, {record}");
  }

  assert_eq!(entries.len(), 7, "one entry for each change");
  let [_, _, config, command, address, _, flocks_config] = &entries[..] else {
    panic!("there are seven entries");
  };
  assert!(says(address, "127.0.0.1"), "the host of the address");
  assert!(says(command, "lamptest"), "the command's first word");
  let names = |entry: &Value, key| text_in(entry, "detail").contains(key);
  let keys = ["lamp_mode", "panel_rows"].map(|key| names(flocks_config, key));
  assert_eq!(keys, [true, true], "the keys of the flock's config");
  let keys = ["stop_name", "night_plan"].map(|key| names(config, key));
  assert_eq!(keys, [true, true], "the keys of the pigeon's config");
}

/// Whether the route takes such an address is not said, so any answer but a 5xx is right.
#[rstest]
fn a_strange_forwarding_address_keeps_its_secret_too(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  const SECRETS: [&str; 6] = ["finch", "heron", "egret", "plover", "osprey", "merlin"];
  let addresses = [
    (
      "a user and no password",
      "http://finch@127.0.0.1:9/plover?key=osprey",
    ),
    (
      "another port",
      "http://finch:heron@127.0.0.1:8086/plover?key=osprey",
    ),
    (
      "a password with an escaped @",
      "http://finch:heron%40egret@127.0.0.1:9/plover?key=osprey",
    ),
    (
      "a fragment",
      "http://finch:heron@127.0.0.1:9/plover?key=osprey#merlin",
    ),
  ];
  let org = team.new_org_of_the_owner();
  let flock = org.new_flock("Porch lights");
  let pigeon = new_pigeon_for(&team.owner, &flock, "Alder", None);
  let route = pigeon.route("/telemetry-endpoint");
  let noted = org.newest_entry();

  for (what, url) in addresses {
    let body = json!({ "telemetry_endpoint": { "url": url } });
    let status = team.owner.send("PUT", &route, Some(&body)).status;
    assert!(status < 500, "{what} is answered {status}");
  }

  let entries = org.entries_after(noted.as_deref(), addresses.len());
  assert_eq!(entries.len(), addresses.len(), "one entry for each address");
  for (entry, (what, _)) in entries.iter().rev().zip(addresses) {
    let text = entry.to_string();
    let told: Vec<_> = SECRETS.iter().filter(|one| text.contains(*one)).collect();
    assert_eq!(told, [&""; 0], "what the entry tells of {what}");
    assert!(says(entry, "127.0.0.1"), "the host of {what}");
  }
  let stored = stored_texts(&org.id);
  let told: Vec<_> = SECRETS.iter().filter(|one| stored.contains(*one)).collect();
  assert_eq!(told, [&""; 0], "what the stored entries tell");
}

/// A part of a token or key that is different in every one, so that a piece of it is found too.
fn inner(secret: &str) -> &str {
  secret.get(8..24).expect("a secret has 24 characters")
}

/// The pre-shared key in a pigeon the backend answered with. Never print it.
fn key_in(pigeon: &Value) -> String {
  let key = pigeon["connector"]["Coap"]["tls_psk_secret"].as_str();
  key.expect("the pigeon has a key").to_owned()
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
