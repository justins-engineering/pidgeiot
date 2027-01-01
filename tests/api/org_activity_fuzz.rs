//! Rules for an organization's activity record, `GET /orgs/:org_id/activity`: no text breaks it, no
//! secret gets into it, nobody else reads it, and it holds every change and every refusal in order.
//!
//! No generator sends a NUL, which these routes refuse. The record is read once, after all inputs.

use std::cell::{Cell, RefCell};

use proptest::prelude::*;
use rstest::rstest;
use serde_json::{Value, json};
use support::activity::{stored_entries, stored_texts};
use support::alerts::{alert, flock_alerts, too_hot};
use support::dashboards::{dashboard, id_in, layout};
use support::firmware::{encoded, new_pigeon_for};
use support::flocks::{Caller, Team, shared_team, stored_flock};
use support::fuzz::{json_object, without_nul};
use support::pigeons::{Kept, NOWHERE, account, text};
use support::timing::wait_until;
use support::{Timed, fuzz, timed};

/// Never a 5xx, and the owner reads the whole record afterwards.
///
/// No text stands in the place of an id in a path: that is a 500 on some routes, with or without a
/// record.
#[rstest]
fn no_text_a_person_sends_breaks_the_record(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let flock = org.new_flock("Porch lights");
  let pigeon = new_pigeon_for(&team.owner, &flock, "Alder", None);

  let place = prop::sample::select(vec![
    "a new pigeon's name",
    "a pigeon's name",
    "an invited address",
    "a command",
    "a config key",
    "an alert's name",
    "a dashboard's name",
    "before",
  ]);
  let text = prop_oneof![9 => text(0..40), 1 => account()];
  fuzz(&(place, text), |(place, text)| {
    let (method, route, body) = match place {
      "a new pigeon's name" => {
        let connector = json!({ "Https": { "endpoint": "", "token": "" } });
        let body = json!({ "flock_id": flock, "name": text, "connector": connector });
        ("POST", "/flock/pigeons".to_owned(), body)
      }
      "a pigeon's name" => ("PUT", pigeon.route(""), json!({ "name": text })),
      "an invited address" => {
        // No address is outside `example.com`.
        let address = format!("{text}@example.com");
        let body = json!({ "email": address, "role": "member" });
        ("POST", org.route("/invites"), body)
      }
      "a command" => ("POST", pigeon.route("/shell"), json!({ "cmd": text })),
      "a config key" => {
        let body = json!({ "target_config": { (text): 40 } });
        ("PUT", pigeon.route("/shadow"), body)
      }
      "an alert's name" => {
        let mut body = alert(&too_hot());
        body["name"] = json!(text);
        ("POST", flock_alerts(&flock), body)
      }
      "a dashboard's name" => {
        let body = json!({ "name": text, "org_id": org.id });
        ("POST", "/dashboards".to_owned(), body)
      }
      _ => {
        let route = format!("/activity?before={}", encoded(&text));
        ("GET", org.route(&route), Value::Null)
      }
    };
    let body = Some(&body).filter(|body| !body.is_null());

    let status = team.owner.send(method, &route, body).status;

    prop_assert!(status < 500, "{place} is answered {status}");
    Ok(())
  });

  org.settle();
  let shown = org.whole_record().len();
  assert_eq!(shown, stored_entries(&org.id).len(), "the whole record");
}

/// Whoever may not read the record is refused, whichever entry they name, and its owner is shown
/// nothing of another organization's.
///
/// What the owner is answered for an entry that is not in their record is not said.
#[rstest]
fn nobody_reads_an_entry_of_an_organization_they_do_not_run(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org();
  org.settle();
  let own = stored_entries(&org.id);
  let (stranger, theirs) = (&team.stranger, &team.strangers_org);
  let made = stranger.new_dashboard("Depot 3", Some(theirs), &layout(&[]));
  let ended = stranger.send("DELETE", &dashboard(id_in(&made)), None);
  ended.expect_status(204);
  wait_until("both changes are recorded", || {
    stored_entries(theirs).len() >= 2
  });

  let caller = prop_oneof![
    1 => Just(Caller::Stranger),
    1 => Just(Caller::Member),
    1 => Just(Caller::SignedOut),
    2 => Just(Caller::Owner),
  ];
  let before = prop_oneof![
    1 => Just(None),
    1 => account().prop_map(Some),
    1 => prop::sample::select(own.clone()).prop_map(Some),
    2 => prop::sample::select(stored_entries(theirs)).prop_map(Some),
  ];
  fuzz(&(caller, before), |(caller, before)| {
    let query = before.map(|id| format!("?before={id}"));
    let rest = format!("/activity{}", query.unwrap_or_default());

    let reply = org.send(caller, "GET", &rest, None);

    match caller {
      Caller::Owner => prop_assert!(reply.status < 500, "answered with {}", reply.status),
      Caller::SignedOut => prop_assert_eq!(reply.status, 401),
      _ => prop_assert_eq!(reply.status, 403),
    }
    if reply.status == 200 {
      let page = reply.json();
      for entry in page["entries"].as_array().into_iter().flatten() {
        let is_own = own.iter().any(|id| entry["id"] == id.as_str());
        prop_assert!(is_own, "an entry of another organization is shown");
      }
    }
    Ok(())
  });

  assert_eq!(org.activity().len(), own.len(), "their own record");
}

/// A 4xx whatever the body is, which may be refused before the member is. Nothing is changed, and
/// each attempt is in the record.
#[rstest]
fn a_refused_change_is_always_an_entry_that_says_so(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org();
  let flock = org.new_flock("Porch lights");
  let pigeon = new_pigeon_for(&team.owner, &flock, "Alder", None);
  let config = json!({ "lamp_level": 40 });
  team.owner.configure(&pigeon, &config).expect_status(200);
  let invite = org.invite("someone.new@example.com", "member").id;
  let member = team.user_id(&team.member);
  let admin = team.user_id(&team.admin);
  let noted = org.newest_entry();
  let kept = || (stored_flock(&flock), org.stored());
  let before = (Kept::of(&team.owner, &pigeon), kept());
  let sent = Cell::new(0);

  let endpoint = json!({ "telemetry_endpoint": { "url": NOWHERE } });
  let level = json!({ "target_config": { "lamp_level": 80 }, "config_version": 0 });
  let newcomer = json!({ "email": "a@example.com", "role": "member" });
  let request = prop::sample::select(vec![
    ("DELETE", pigeon.route(""), None),
    ("POST", pigeon.route("/token/refresh"), None),
    (
      "POST",
      pigeon.route("/shell"),
      Some(json!({ "cmd": "help" })),
    ),
    ("PUT", pigeon.route("/telemetry-endpoint"), Some(endpoint)),
    ("PUT", format!("/flocks/{flock}/config"), Some(level)),
    (
      "PUT",
      org.route(&format!("/members/{admin}")),
      Some(json!({ "role": "viewer" })),
    ),
    ("POST", org.route("/invites"), Some(newcomer)),
    ("DELETE", org.route(&format!("/invites/{invite}")), None),
  ]);
  let other_body = prop_oneof![
    1 => Just(None),
    2 => json_object().prop_map(|body| Some(without_nul(body).to_string())),
    2 => text(0..60).prop_map(Some),
  ];
  let input = (
    request,
    prop_oneof![1 => Just(None), 2 => other_body.prop_map(Some)],
  );
  fuzz(&input, |((method, route, right_body), other_body)| {
    let body = other_body.unwrap_or_else(|| right_body.map(|body| body.to_string()));

    let reply = team.member.send_text(method, &route, body.as_deref());

    sent.set(sent.get() + 1);
    let is_refused = (400..500).contains(&reply.status);
    prop_assert!(is_refused, "{method} {route} answered {}", reply.status);
    Ok(())
  });

  let after = Kept::of(&team.owner, &pigeon);
  assert_eq!(before.0.changed(&after), None, "what changed of the pigeon");
  assert_eq!(before.1, kept(), "the flock and the organization");
  let entries = org.all_entries_after(noted.as_deref(), sent.get());
  assert_eq!(entries.len(), sent.get(), "one entry for each attempt");
  let refused = [json!(member), json!(team.member.email), json!(false)];
  for entry in &entries {
    let seen = ["user_id", "email", "went_through"].map(|field| entry[field].clone());
    assert_eq!(seen, refused, "who asked, their address, how it ended");
  }
}

/// Neither as the record is answered nor as it is stored. A marker is in small letters, so that one
/// taken for a host, which has no capitals, is found too.
#[rstest]
fn a_marker_in_a_secret_place_never_shows(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let flock = org.new_flock("Porch lights");
  let pigeon = new_pigeon_for(&team.owner, &flock, "Alder", None);
  let noted = org.newest_entry();
  let version = Cell::new(0);
  let markers = RefCell::new(Vec::new());

  fuzz(&marked(), |(secret, marker)| {
    let (place, method, route, body) = match secret {
      Secret::Address(place, url) => {
        let body = json!({ "telemetry_endpoint": { "url": url } });
        (place, "PUT", pigeon.route("/telemetry-endpoint"), body)
      }
      Secret::AuthToken => {
        let body = json!({ "telemetry_endpoint": { "url": NOWHERE, "auth_token": marker } });
        ("token", "PUT", pigeon.route("/telemetry-endpoint"), body)
      }
      Secret::Command(command) => {
        let body = json!({ "cmd": command });
        ("argument", "POST", pigeon.route("/shell"), body)
      }
      Secret::PigeonsConfig(config) => {
        let body = json!({ "target_config": config });
        ("pigeon's config", "PUT", pigeon.route("/shadow"), body)
      }
      Secret::FlocksConfig(config) => {
        let body = json!({ "target_config": config, "config_version": version.get() });
        let route = format!("/flocks/{flock}/config");
        ("flock's config", "PUT", route, body)
      }
    };

    let reply = team.owner.send(method, &route, Some(&body));

    markers.borrow_mut().push((place, marker));
    prop_assert!(reply.status < 500, "{} is answered {}", place, reply.status);
    if place == "flock's config" {
      prop_assert_eq!(reply.status, 200);
      let now = reply.json()["config_version"].as_i64();
      version.set(now.unwrap_or_default());
    }
    Ok(())
  });

  let markers = markers.into_inner();
  let entries = org.all_entries_after(noted.as_deref(), markers.len());
  assert_eq!(entries.len(), markers.len(), "one entry for each request");
  let answered = Value::from(entries).to_string();
  for (record, text) in [("answered", answered), ("stored", stored_texts(&org.id))] {
    let text = text.to_lowercase();
    let mut told = markers.clone();
    told.retain(|(_, marker)| text.contains(marker));
    assert_eq!(told, [], "what the record tells as it is {record}");
  }
}

/// Each change is one that changes something, by someone whose role allows it.
#[rstest]
fn any_list_of_changes_is_recorded_in_order(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org();
  let flock = org.new_flock("Porch lights");
  let pigeon = new_pigeon_for(&team.owner, &flock, "Alder", None);
  let accounts = [Caller::Owner, Caller::Admin, Caller::Member].map(|caller| {
    let customer = team.customer(caller).expect("they are signed in");
    (caller, team.user_id(customer), &customer.email)
  });
  let noted = org.newest_entry();
  let made = RefCell::new(Vec::new());
  let suspended = Cell::new(false);

  let everyone = prop::sample::select(vec![Caller::Owner, Caller::Admin, Caller::Member]);
  let managers = prop::sample::select(vec![Caller::Owner, Caller::Admin]);
  let everyday = prop::sample::select(vec![What::PigeonsName, What::Suspension, What::NewAlert]);
  let change = prop_oneof![
    3 => (everyone, everyday),
    1 => (managers, Just(What::OrganizationsName)),
  ];
  fuzz(&prop::collection::vec(change, 1..=2), |changes| {
    for (caller, what) in changes {
      // A name nothing had before, so that the change is one.
      let name = format!("Lamp {}", made.borrow().len());
      let (method, route, body) = match what {
        What::PigeonsName => ("PUT", pigeon.route(""), json!({ "name": name })),
        What::Suspension => {
          let body = json!({ "suspended": !suspended.get() });
          ("PUT", pigeon.route("/suspension"), body)
        }
        What::OrganizationsName => ("PUT", org.route(""), json!({ "name": name })),
        What::NewAlert => {
          let mut body = alert(&too_hot());
          body["name"] = json!(name);
          ("POST", flock_alerts(&flock), body)
        }
      };

      let status = team.send(caller, method, &route, Some(&body)).status;

      let taken = if what == What::NewAlert { 201 } else { 200 };
      prop_assert_eq!(status, taken, "{:?} by {:?}", what, caller);
      if what == What::Suspension {
        suspended.set(!suspended.get());
      }
      made.borrow_mut().push((caller, what, name));
    }
    Ok(())
  });

  let made = made.into_inner();
  let entries = org.all_entries_after(noted.as_deref(), made.len());
  assert_eq!(entries.len(), made.len(), "one entry for each change");
  for (place, (entry, (caller, what, name))) in entries.iter().rev().zip(&made).enumerate() {
    let who = accounts.iter().find(|(one, ..)| one == caller);
    let (_, account, address) = who.expect("they are in the organization");
    let subject = match what {
      What::PigeonsName | What::Suspension => json!(pigeon.id),
      What::OrganizationsName => json!(org.id),
      What::NewAlert => Value::Null,
    };
    let expected = [json!(account), json!(address), subject, json!(true)];
    let seen = ["user_id", "email", "subject_id", "went_through"];
    let seen = seen.map(|field| entry[field].clone());
    assert_eq!(seen, expected, "change {place}, {what:?} by {caller:?}");
    // Whether a renamed thing is given its old or its new name is not said.
    if *what == What::NewAlert {
      assert_eq!(entry["subject"], name.as_str(), "change {place}");
    }
  }
}

/// A change that is cheap to make.
#[derive(Clone, Copy, Debug, PartialEq)]
enum What {
  PigeonsName,
  /// Suspended if it is live, and live again if it is suspended.
  Suspension,
  OrganizationsName,
  NewAlert,
}

/// A request with a marker in a place the record must not tell.
#[derive(Clone, Debug)]
enum Secret {
  /// The part of the address the marker is in, and the address.
  Address(&'static str, String),
  AuthToken,
  Command(String),
  PigeonsConfig(Value),
  FlocksConfig(Value),
}

/// Such a request and its marker, which begins with a letter, because a host of digits alone is
/// written in another way.
fn marked() -> impl Strategy<Value = (Secret, String)> {
  "[a-z][a-z0-9]{11}".prop_flat_map(|marker| {
    let secret = prop_oneof![
      4 => address(marker.clone()),
      1 => Just(Secret::AuthToken),
      2 => command(marker.clone()),
      2 => marked_config(marker.clone()).prop_map(Secret::PigeonsConfig),
      1 => marked_config(marker.clone()).prop_map(Secret::FlocksConfig),
    ];
    (secret, Just(marker))
  })
}

/// An address on this machine with the marker in one part of it, not always a well-formed one.
fn address(marker: String) -> impl Strategy<Value = Secret> {
  let scheme =
    prop_oneof![4 => Just("http://"), 1 => Just("https://"), 1 => Just("//"), 1 => Just("")];
  let host = prop::sample::select(vec!["127.0.0.1:9", "127.0.0.1", "localhost:9", "[::1]:9"]);
  let part = prop::sample::select(vec!["user", "password", "path", "query", "fragment"]);
  // A plain `/`, `?`, `#` or `\` would end the user and the password, and the marker be the host.
  let around = "[a-z0-9@:%é ]{0,3}|%40|%2f|%3a";
  let after_the_host = "[a-z0-9@:%é /?#\\\\]{0,3}|%40|%2f|%3a";
  (scheme, host, part, around, after_the_host).prop_map(
    move |(scheme, host, part, around, after)| {
      let address = match part {
        "user" => format!("{scheme}{marker}{around}@{host}/write"),
        "password" => format!("{scheme}keeper:{around}{marker}{around}@{host}/write"),
        "path" => format!("{scheme}{host}/{after}{marker}{after}"),
        "query" => format!("{scheme}{host}/write?key={after}{marker}{after}"),
        _ => format!("{scheme}{host}/write#{after}{marker}{after}"),
      };
      Secret::Address(part, address)
    },
  )
}

/// A command with the marker in it after its first word, which the record keeps.
fn command(marker: String) -> impl Strategy<Value = Secret> {
  let first = "[ ]{0,2}[a-z]{1,8}";
  let between = "[ \t\n]{1,2}([!-~]{1,6}[ \t\n]{1,2}){0,2}[!-~]{0,3}";
  (first, between, "[!-~]{0,3}( [a-z]{1,5})?").prop_map(move |(first, between, rest)| {
    Secret::Command(format!("{first}{between}{marker}{rest}"))
  })
}

/// A config with the marker in a value, at the top or up to three levels down. No key is
/// `firmware`, because the record does keep an image's version.
fn marked_config(marker: String) -> impl Strategy<Value = Value> {
  let key = "k_[a-z]{1,6}";
  let level = prop_oneof![key.prop_map(Some), Just(None),];
  let value = ("[a-z ]{0,3}", "[a-z ]{0,3}");
  let input = (value, prop::collection::vec(level, 0..=3), key);
  input.prop_map(move |((before, after), levels, top)| {
    let value = json!(format!("{before}{marker}{after}"));
    let value = levels.into_iter().fold(value, |inner, level| match level {
      Some(key) => json!({ (key): inner }),
      None => json!([7, inner]),
    });
    json!({ (top): value, "lamp_level": 40 })
  })
}
