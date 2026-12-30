//! Rules for an organization's pigeon: its access list answers anything it is sent, whoever left
//! reaches nothing, and nobody is let in one by one.
//!
//! The access list of a person's own pigeon has more rules in `pigeon_fuzz.rs`.

use proptest::prelude::*;
use rstest::rstest;
use serde_json::{Value, json};
use support::alerts::{alert, too_hot};
use support::firmware::{encoded, new_pigeon_for};
use support::flocks::{Caller, NO_FLOCK, Team, shared_team};
use support::fuzz::json_object;
use support::pigeons::{Kept, NOWHERE, account, text};
use support::{Timed, fuzz, new_pigeon, timed};

/// Never a 5xx, for an organization's pigeon, a person's own and what is no pigeon at all.
#[rstest]
fn no_id_and_no_body_breaks_the_access_list(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let shared = team.new_pigeon(&team.new_flock("Porch lights"));
  let own = new_pigeon(&team.owner);

  let real = prop::sample::select(vec![shared.id, own.id]);
  let real = (real, capitals()).prop_map(|(id, capitals)| (spelled(&id, capitals), true));
  let unknown = prop_oneof!["[0-9a-f]{64}", "[0-9a-fA-F]{64}", text(1..70), account()];
  let id = prop_oneof![real, unknown.prop_map(|id| (id, false))];
  let body = prop_oneof![
    grant().prop_map(Some),
    unusable_grant().prop_map(Some),
    any_body()
  ];
  let request = prop_oneof![
    1 => Just(("GET", None)),
    3 => body.prop_map(|body| ("POST", body)),
  ];
  fuzz(&(id, request), |((id, is_real), (method, body))| {
    let route = format!("/pigeons/{}/acl", encoded(&id));
    let status = team.owner.send_text(method, &route, body.as_deref()).status;

    if !is_real {
      prop_assert!((400..500).contains(&status), "{method} answered {status}");
    } else if method == "GET" {
      prop_assert_eq!(status, 200);
    } else {
      prop_assert!(status < 500, "{method} answered {status}");
    }
    Ok(())
  });
}

/// The one who registered it asks for everything a pigeon has a route for, with the body that is
/// right for it and, more often, with any other.
#[rstest]
fn whoever_left_reaches_nothing_with_any_body(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  org.let_in(&team.admin, "admin");
  let pigeon = org.new_pigeon_by(&team.admin);
  let requests = requests(
    &team.admin.new_flock("Garden lights"),
    &team.user_id(&team.admin),
  );
  // So that there is something to lose.
  let dictionary = json!({ "build_id": "waffles" });
  let route = pigeon.route("/log-dictionary");
  let uploaded = team.admin.send("PUT", &route, Some(&dictionary));
  uploaded.expect_status(200);
  let config = json!({ "brightness": 40 });
  team.admin.configure(&pigeon, &config).expect_status(200);
  org.remove(&team.admin);
  let kept = || {
    let alerts = team.owner.read(&pigeon.route("/alerts"));
    (Kept::of(&team.owner, &pigeon), alerts)
  };
  let before = kept();

  let has_route = |method: &str, rest: &str| {
    let mut requests = requests.iter();
    requests.any(|one| (one.0, one.1) == (method, rest))
  };
  let (reads, writes): (Vec<_>, Vec<_>) = requests.iter().cloned().partition(|one| one.0 == "GET");
  let other_method = prop::sample::select(vec!["GET", "PUT", "POST", "DELETE", "PATCH"]);
  let input = (
    // A read has no body to vary.
    prop_oneof![1 => prop::sample::select(reads), 9 => prop::sample::select(writes)],
    prop_oneof![9 => Just(None), 1 => other_method.prop_map(Some)],
    prop_oneof![1 => Just(None), 4 => any_body().prop_map(Some)],
    capitals(),
  );
  fuzz(&input, |(request, other_method, other_body, capitals)| {
    let (method, rest, right_body) = request;
    let method = other_method.unwrap_or(method);
    // The document wants the 403 whatever the body is. These two routes can answer 400 to a wrong
    // body before they look at who asks, which gives nothing away, so there either is taken.
    let may_be_400 = other_body.is_some() && matches!(rest, "/flock" | "/suspension");
    let body = other_body.unwrap_or_else(|| right_body.map(|body| body.to_string()));
    let body = body.filter(|_| method != "GET");
    let route = format!("/pigeons/{}{rest}", spelled(&pigeon.id, capitals));

    let reply = team.admin.send_text(method, &route, body.as_deref());

    if has_route(method, rest) {
      let is_refused = reply.status == 403 || (reply.status == 400 && may_be_400);
      prop_assert!(is_refused, "{method} {rest} answered {}", reply.status);
    } else {
      // The document gives a 404 where no route matches, and says nothing of the usual 405.
      let is_refused = matches!(reply.status, 404 | 405);
      prop_assert!(is_refused, "{method} {rest} answered {}", reply.status);
    }
    Ok(())
  });

  let after = kept();
  assert_eq!(before.0.changed(&after.0), None);
  assert_eq!(before.1, after.1, "the alerts");
}

/// Not the person who registered it, not a colleague and not a stranger, in any role.
#[rstest]
fn no_grant_lets_anyone_in_to_an_organizations_pigeon(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(&team.admin, &flock, "Porch light", None);
  let mut known = [&team.owner, &team.admin, &team.member]
    .map(|person| team.user_id(person))
    .to_vec();
  known.push(team.stranger.account_id());
  known.extend([team.org.clone(), team.strangers_org.clone()]);
  let organization = json!([{ "entity_id": team.org, "role": "owner" }]);
  let listed = || team.owner.read(&pigeon.route("/acl"));
  assert_eq!(listed(), organization);
  let before = Kept::of(&team.owner, &pigeon);

  let to_known = (prop::sample::select(known), role());
  let to_known = to_known.prop_map(|(account, role)| written(&account, &role));
  let body = prop_oneof![
    2 => to_known.prop_map(|body| (body, true)),
    1 => grant().prop_map(|body| (body, true)),
    2 => unusable_grant().prop_map(|body| (body, false)),
  ];
  let manager = prop::sample::select(vec![Caller::Owner, Caller::Admin]);
  let input = (manager, body, capitals());
  fuzz(&input, |(manager, (body, is_usable), capitals)| {
    let manager = team.customer(manager).expect("a manager is signed in");
    let route = format!("/pigeons/{}/acl", spelled(&pigeon.id, capitals));

    let status = manager.send_text("POST", &route, Some(&body)).status;

    // For a body that is malformed or holds a NUL the document does not say which comes first: the
    // 409 of an organization's pigeon, or the 400 of the body.
    let is_right = status == 409 || (status == 400 && !is_usable);
    prop_assert!(is_right, "the grant was answered with {status}");
    Ok(())
  });

  assert_eq!(listed(), organization);
  assert_eq!(before.changed(&Kept::of(&team.owner, &pigeon)), None);
  let read = team.stranger.send("GET", &pigeon.route(""), None);
  assert_eq!(read.status, 403, "the stranger after the grants");
}

/// Every signed-in route of a pigeon but its telemetry history, with a body that is right for it.
/// The flock and the account are the caller's own.
fn requests(flock: &str, account: &str) -> Vec<(&'static str, &'static str, Option<Value>)> {
  let endpoint = json!({ "telemetry_endpoint": { "url": NOWHERE } });
  vec![
    ("GET", "", None),
    ("GET", "/detail", None),
    ("GET", "/acl", None),
    ("GET", "/shadow", None),
    ("GET", "/firmware", None),
    ("GET", "/telemetry", None),
    ("GET", "/logs", None),
    ("GET", "/log-dictionary", None),
    ("GET", "/alerts", None),
    ("GET", "/alerts/state", None),
    ("PUT", "", Some(json!({ "name": "Garden light" }))),
    ("PUT", "/flock", Some(json!({ "flock_id": flock }))),
    ("PUT", "/suspension", Some(json!({ "suspended": true }))),
    (
      "PUT",
      "/shadow",
      Some(json!({ "target_config": { "a": 1 } })),
    ),
    ("PUT", "/telemetry-endpoint", Some(endpoint)),
    ("PUT", "/log-dictionary", Some(json!({ "version": 3 }))),
    (
      "POST",
      "/acl",
      Some(json!({ "entity_id": account, "role": "owner" })),
    ),
    ("POST", "/shell", Some(json!({ "cmd": "help" }))),
    ("POST", "/token/refresh", None),
    ("POST", "/alerts", Some(alert(&too_hot()))),
    ("DELETE", "", None),
    ("DELETE", "/log-dictionary", None),
  ]
}

/// Which letters of an id are capitals, for [`spelled`].
fn capitals() -> impl Strategy<Value = u64> {
  prop_oneof![2 => Just(0), 1 => Just(u64::MAX), 1 => any::<u64>()]
}

/// The same 64 hex digits, with the letters in these places as capitals.
fn spelled(id: &str, capitals: u64) -> String {
  let letters = id.chars().enumerate();
  letters
    .map(|(place, letter)| match capitals >> place & 1 {
      1 => letter.to_ascii_uppercase(),
      _ => letter,
    })
    .collect()
}

fn role() -> impl Strategy<Value = String> {
  let known = prop::sample::select(vec!["owner", "admin", "member"]);
  prop_oneof![known.prop_map(String::from), text(1..30)]
}

fn written(account: &str, role: &str) -> String {
  json!({ "entity_id": account, "role": role }).to_string()
}

/// A grant in the form the document gives, to an account nobody has.
fn grant() -> impl Strategy<Value = String> {
  (account(), role()).prop_map(|(account, role)| written(&account, &role))
}

/// A grant that lacks a field, has something else in its place, holds a NUL or breaks off.
fn unusable_grant() -> impl Strategy<Value = String> {
  let field = || prop::sample::select(vec!["entity_id", "role"]);
  let wrong = prop_oneof![
    Just(None),
    Just(Some(Value::Null)),
    any::<i32>().prop_map(|number| Some(number.into())),
    json_object().prop_map(Some),
  ];
  let right = || json!({ "entity_id": NO_FLOCK, "role": "member" });
  prop_oneof![
    (field(), wrong).prop_map(move |(field, wrong)| {
      let mut grant = right();
      let fields = grant.as_object_mut().expect("a grant is an object");
      fields.remove(field);
      fields.extend(wrong.map(|wrong| (field.to_owned(), wrong)));
      grant.to_string()
    }),
    text(0..40).prop_map(|no_account| written(&no_account, "member")),
    (field(), text(0..10)).prop_map(move |(field, more)| {
      let mut grant = right();
      let text = grant[field].as_str().unwrap_or_default();
      grant[field] = json!(format!("{text}\0{more}"));
      grant.to_string()
    }),
    // An opened object that never ends cannot be JSON, whatever follows.
    text(0..40).prop_map(|text| format!("{{\"role\":{}", text.replace('}', ""))),
  ]
}

/// No body, any JSON object, which can hold a NUL, or any text.
fn any_body() -> impl Strategy<Value = Option<String>> {
  prop_oneof![
    1 => Just(None),
    2 => json_object().prop_map(|body| Some(body.to_string())),
    2 => text(0..60).prop_map(Some),
  ]
}
