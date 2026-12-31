//! Rules for the roles of an organization: whatever is sent, a viewer changes nothing, a member
//! leaves the device's image alone, and an invitation gives the role it names and no other.
//!
//! No generator sends a NUL, which these routes refuse. Every body is one its route can use, because
//! the document does not say which of two refusals comes first.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use proptest::prelude::*;
use rstest::rstest;
use serde_json::{Value, json};
use support::alerts::{alert, alert_route, flock_alerts, mail_to, too_hot};
use support::dashboards::{dashboard, dashboards_named, id_in, layout, note};
use support::firmware::{encoded, id_of};
use support::flocks::{Caller, Team, config, inside, shared_team, stored_flock};
use support::orgs::Org;
use support::pigeons::{Kept, account, text};
use support::roles::{Roles, shared_roles};
use support::timing::wait_until;
use support::{Image, Timed, fuzz, timed};

/// Whatever the document's table of roles denies a viewer, each input asks for a few of them at one
/// object and then looks at that object as its owner.
///
/// Three routes are left out. The table refuses a viewer who makes an alert for a flock or who
/// changes or deletes an alert, and the document's part on alerts gives that to anyone in the
/// organization.
#[rstest]
fn whatever_a_viewer_sends_changes_nothing(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[from(shared_roles)] roles: &Roles,
) {
  let (owner, viewer) = (&team.owner, &roles.viewer);
  // Its own organization, because other tests invite people to the shared one meanwhile.
  let org = team.new_org_of_the_owner();
  org.join(&team.member, "member");
  org.join(viewer, "viewer");
  let [flock, empty] = ["Porch lights", "Garden lights"].map(|name| org.new_flock(name));
  owner.configure_flock(&flock, 0, &json!({ "volume": 3 }));
  let pigeon = owner.labelled_pigeon(&flock);
  // The pigeon takes the config a moment later, which would look like a change.
  wait_until("the pigeon has the flock's config", || {
    owner.flock_config(&flock)["members_on_version"] == 1
  });
  let dictionary = json!({ "build_id": "waffles" });
  let uploaded = owner.send("PUT", &pigeon.route("/log-dictionary"), Some(&dictionary));
  uploaded.expect_status(200);
  let image = owner.uploaded(&flock, &Image::new());
  let made = owner.new_dashboard("Depot 3", Some(&org.id), &layout(&[]));
  let page = id_in(&made);
  let revision = made["revision"].as_i64().expect("a revision");
  let invite = org.invite("someone.new@example.com", "member").id;
  let own = viewer.new_flock("Shed lights");
  let people = people(&org);
  // A name of its own, by which a new dashboard would be found.
  let marked = format!("Made by the viewer of {}", org.id);
  let names = [
    ("PIGEON", pigeon.id.as_str()),
    ("FLOCK", &flock),
    ("EMPTY", &empty),
    ("IMAGE", id_of(&image)),
    ("PAGE", page),
    ("ORG", &org.id),
    ("INVITE", &invite),
    ("OWN", &own),
    ("MEMBER", &people[&team.member.email].0),
    ("VIEWER", &people[&viewer.email].0),
    ("MARKED", &marked),
  ];

  let look = |object: Object| match object {
    Object::Pigeon => Seen {
      pigeon: Some(Kept::of(owner, &pigeon)),
      rest: owner.read(&pigeon.route("/alerts")),
    },
    Object::Flock => Seen::of(json!([
      owner.flock_config(&flock),
      owner.catalog(&flock),
      owner.read(&format!("/flocks/{flock}/shadow/versions")),
      stored_flock(&flock),
      stored_flock(&empty),
      stored_flock(&own),
    ])),
    Object::Dashboard => Seen::of(json!([
      owner.read(&dashboard(page)),
      dashboards_named(&marked),
    ])),
    Object::Organization => Seen::of(json!([
      org.stored(),
      owner.read(&org.route("/business-details")),
      owner.read(&org.route("/billing")),
    ])),
  };
  let before = OBJECTS.map(look);
  let broken = Cell::new(false);

  fuzz(&denied(revision), |(object, requests)| {
    // What one input changed stays changed, so a smaller one could only blame the wrong request.
    if broken.replace(true) {
      return Ok(());
    }
    for request in &requests {
      let (route, body) = request.filled(&names);
      let status = viewer.send(request.method, &route, body.as_ref()).status;
      prop_assert_eq!(status, 403, "{} {}", request.method, request.route);
    }
    let changed = before[object as usize].changed(&look(object));
    prop_assert_eq!(changed, None, "of the {:?}", object);
    broken.set(false);
    Ok(())
  });
}

/// The rest of the config is anything. The image and the counter that sends it again go back as
/// they are stored, or one of the two or both are something else.
///
/// The document does not say what it means to leave the two out, so no body does.
#[rstest]
fn a_member_changes_any_setting_but_the_image(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = team.owner.labelled_pigeon(&flock);
  let [first, second] = [Image::new(), Image::new()];
  for image in [&first, &second] {
    team.admin.uploaded(&flock, image);
  }
  let (image, other) = (first.target("1.0.0"), second.target("1.0.0"));
  let stored = json!({ "firmware": image, "firmware_repush": 1, "brightness": 40 });
  team.admin.configure(&pigeon, &stored).expect_status(200);
  let last = RefCell::new(pigeon.shadow());
  let answers = [Cell::new(0), Cell::new(0)];

  let firmware = prop_oneof![
    6 => Just(image.clone()),
    1 => Just(other.clone()),
    1 => Just(Value::Null),
    1 => text(1..10).prop_map(move |more| first.target(&format!("1.0.0{more}"))),
  ];
  let repush = prop_oneof![
    6 => Just(json!(1)),
    2 => any::<i32>().prop_map(Value::from),
    1 => Just(Value::Null),
  ];
  let input = (config(), 0..1000, firmware, repush);
  fuzz(&input, |(mut config, brightness, firmware, repush)| {
    let as_stored = firmware == image && repush == 1;
    config["brightness"] = json!(brightness);
    config["firmware"] = firmware;
    config["firmware_repush"] = repush;

    let status = team.member.configure(&pigeon, &config).status;

    let after = pigeon.shadow();
    let before = last.replace(after.clone());
    let answered = &answers[usize::from(as_stored)];
    answered.set(answered.get() + 1);
    if !as_stored {
      prop_assert_eq!(status, 403);
      prop_assert_eq!(after, before);
      return Ok(());
    }
    prop_assert_eq!(status, 200);
    let target = inside(&after["target_config"]);
    prop_assert_eq!(&target["brightness"], brightness);
    prop_assert_eq!(&target["firmware"], &image);
    prop_assert_eq!(&target["firmware_repush"], 1);
    Ok(())
  });

  let [refused, taken] = answers.map(Cell::into_inner);
  assert!(refused > 0 && taken > 0, "one of the two was never sent");
  // The other image fits the pigeon, so only the role was in the way.
  let changed = json!({ "firmware": other, "firmware_repush": 2 });
  let by_the_admin = team.admin.configure(&pigeon, &changed);
  assert_eq!(by_the_admin.status, 200, "for the admin");
}

/// Never a 5xx, for an id nobody has, one that is a digit off, that of an organization the caller is
/// not in, and any text.
#[rstest]
fn any_text_for_the_organization_in_a_notice_address_is_refused(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let ask = |org: &str| {
    let route = format!("/orgs/{org}/notice");
    team.owner.send("GET", &route, None).status
  };

  let digit_off = any::<prop::sample::Index>().prop_map(|place| {
    let mut id = team.org.clone();
    let digits: Vec<_> = id.match_indices(|one: char| one != '-').collect();
    let (place, digit) = digits[place.index(digits.len())];
    let other = if digit == "0" { "1" } else { "0" };
    id.replace_range(place..=place, other);
    id
  });
  // An address reads these two as no part of a path at all.
  let any_text = text(1..40).prop_filter("a part of a path", |text| text != "." && text != "..");
  // Only the text is encoded: an encoded id is refused for its form, whoever asks.
  let any_text = any_text.prop_map(|text| encoded(&text));
  let id = prop_oneof![
    2 => account(),
    1 => Just(team.strangers_org.clone()),
    2 => digit_off,
    4 => any_text,
  ];
  fuzz(&id, |id| {
    let status = ask(&id);
    prop_assert!((400..500).contains(&status), "answered with {status}");
    Ok(())
  });

  assert_eq!(ask(&team.org), 200, "for their own organization");
}

/// Whoever runs or works in one organization is a stranger to the alerts of every other.
#[rstest]
fn nobody_reaches_an_alert_of_another_organization(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let theirs = &team.stranger;
  let flock = theirs.new_flock("Garden lights");
  let moved = theirs.transfer(&flock, &team.strangers_org);
  moved.expect_status(200);
  let list = flock_alerts(&flock);
  let made = theirs.new_alert(&list, &alert(&too_hot()));
  let route = alert_route(id_of(&made));

  let caller = prop::sample::select(vec![Caller::Owner, Caller::Admin, Caller::Member]);
  let change = prop_oneof![
    3 => alert_fields().prop_map(|fields| ("PUT", Some(fields))),
    1 => Just(("DELETE", None)),
  ];
  fuzz(&(caller, change), |(caller, (method, body))| {
    let status = team.send(caller, method, &route, body.as_ref()).status;
    prop_assert_eq!(status, 403, "{:?} {}", caller, method);
    Ok(())
  });

  assert_eq!(theirs.read(&list), json!([made]));
}

/// The owner names any role and the admin any but the owner's. Everyone else keeps theirs.
#[rstest]
fn an_accepted_invitation_gives_the_role_it_names(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[from(shared_roles)] roles: &Roles,
) {
  let org = team.new_org_of_the_owner();
  org.join(&team.admin, "admin");
  let invited = [&team.member, &roles.viewer];
  let before = people(&org);

  let by_the_owner = prop::sample::select(vec!["owner", "admin", "member", "viewer"]);
  let by_the_admin = prop::sample::select(vec!["admin", "member", "viewer"]);
  let invitation = prop_oneof![
    by_the_owner.prop_map(|role| (Caller::Owner, role)),
    by_the_admin.prop_map(|role| (Caller::Admin, role)),
  ];
  fuzz(&(invitation, 0..2usize), |((inviter, role), whose)| {
    let person = invited[whose];
    let inviter = team.customer(inviter).expect("a manager is signed in");
    let invite = inviter.invite(&org.id, &person.email, role);

    let joined = person.accept(&invite.token);

    let mut listed = people(&org);
    let place = listed.remove(&person.email);
    // Out again before anything is judged, for the next input.
    let removed = place.as_ref().map(|(id, _)| {
      let route = format!("/members/{id}");
      org.send(Caller::Owner, "DELETE", &route, None).status
    });

    prop_assert_eq!(joined.status, 201);
    prop_assert_eq!(&joined.json()["role"], role);
    let given = place.map(|(_, given)| given);
    prop_assert_eq!(given.as_deref(), Some(role));
    prop_assert_eq!(&listed, &before, "everyone else");
    prop_assert_eq!(removed, Some(200));
    Ok(())
  });

  assert_eq!(people(&org), before);
}

/// Everyone in an organization as its owner reads it: by address, their account id and their role.
fn people(org: &Org) -> BTreeMap<String, (String, String)> {
  let detail = org.detail();
  let members = detail["members"].as_array().expect("the people are a list");
  let text = |value: &Value| value.as_str().expect("it is text").to_owned();
  members
    .iter()
    .map(|one| {
      let place = (text(&one["user_id"]), text(&one["role"]));
      (text(&one["email"]), place)
    })
    .collect()
}

/// What a request of a viewer aims at.
#[derive(Clone, Copy, Debug)]
enum Object {
  Pigeon,
  Flock,
  Dashboard,
  Organization,
}

/// Each at its own place.
const OBJECTS: [Object; 4] = [
  Object::Pigeon,
  Object::Flock,
  Object::Dashboard,
  Object::Organization,
];

/// What there is to see of an object. It has no `Debug`, as [`Kept`] has none.
struct Seen {
  pigeon: Option<Kept>,
  rest: Value,
}

impl Seen {
  fn of(rest: Value) -> Self {
    Self { pigeon: None, rest }
  }

  /// The first part in which the two differ, or nothing if they are the same.
  fn changed(&self, after: &Self) -> Option<&'static str> {
    let pigeon = self.pigeon.as_ref().zip(after.pigeon.as_ref());
    let pigeon = pigeon.and_then(|(before, after)| before.changed(after));
    pigeon.or_else(|| (self.rest != after.rest).then_some("what else is read"))
  }
}

/// A request in which names stand for ids: anywhere in the route, and as whole fields of the body.
#[derive(Clone, Debug)]
struct Request {
  method: &'static str,
  route: String,
  body: Option<Value>,
}

impl Request {
  /// The route and the body with the ids in the place of their names.
  fn filled(&self, names: &[(&str, &str)]) -> (String, Option<Value>) {
    let (path, query) = self.route.split_once('?').unwrap_or((&self.route, ""));
    let parts = path.split('/').map(|part| id_for(part, names));
    let mut route = parts.collect::<Vec<_>>().join("/");
    if !query.is_empty() {
      route = format!("{route}?{query}");
    }
    let mut body = self.body.clone();
    let fields = body.as_mut().and_then(Value::as_object_mut);
    for field in fields.into_iter().flat_map(|fields| fields.values_mut()) {
      if let Some(name) = field.as_str() {
        *field = json!(id_for(name, names));
      }
    }
    (route, body)
  }
}

/// The id a name stands for, or the text itself if it is no name.
fn id_for<'a>(text: &'a str, names: &[(&str, &'a str)]) -> &'a str {
  let mut names = names.iter();
  names.find(|one| one.0 == text).map_or(text, |one| one.1)
}

fn put(route: &str, body: Value) -> Request {
  with_body("PUT", route, body)
}

fn post(route: &str, body: Value) -> Request {
  with_body("POST", route, body)
}

fn with_body(method: &'static str, route: &str, body: Value) -> Request {
  let body = Some(body);
  let route = route.to_owned();
  Request {
    method,
    route,
    body,
  }
}

/// Any one of these requests without a body, as the method and the route.
fn bare(requests: &[(&'static str, &str)]) -> impl Strategy<Value = Request> {
  let requests: Vec<_> = requests
    .iter()
    .map(|(method, route)| Request {
      method,
      route: (*route).to_owned(),
      body: None,
    })
    .collect();
  prop::sample::select(requests)
}

/// An object, and a few requests that would change it or something beside it. Each kind of object
/// comes up about as often as it has routes.
fn denied(revision: i64) -> impl Strategy<Value = (Object, Vec<Request>)> {
  let some = |one: BoxedStrategy<Request>| prop::collection::vec(one, 1..6);
  prop_oneof![
    5 => some(to_the_pigeon().boxed()).prop_map(|all| (Object::Pigeon, all)),
    3 => some(to_the_flock().boxed()).prop_map(|all| (Object::Flock, all)),
    1 => some(to_the_dashboard(revision).boxed()).prop_map(|all| (Object::Dashboard, all)),
    3 => some(to_the_organization().boxed()).prop_map(|all| (Object::Organization, all)),
  ]
}

fn to_the_pigeon() -> impl Strategy<Value = Request> {
  let field = prop::sample::select(vec!["name", "serial", "tags", "board"]);
  let new_alert = alert_fields().prop_map(|fields| {
    let mut body = alert(&too_hot());
    let fields = fields.as_object().cloned().unwrap_or_default();
    // A new alert is always on.
    let fields = fields.into_iter().filter(|(name, _)| name != "enabled");
    body.as_object_mut().expect("an object").extend(fields);
    post("/pigeons/PIGEON/alerts", body)
  });
  prop_oneof![
    2 => (field, text(1..40))
      .prop_map(|(field, text)| put("/pigeons/PIGEON", json!({ field: text }))),
    1 => config().prop_map(|config| {
      put("/pigeons/PIGEON/shadow", json!({ "target_config": config }))
    }),
    1 => any::<bool>().prop_map(|suspended| {
      put("/pigeons/PIGEON/suspension", json!({ "suspended": suspended }))
    }),
    1 => text(0..40).prop_map(|path| {
      let endpoint = json!({ "url": format!("http://127.0.0.1:9/{path}") });
      let body = json!({ "telemetry_endpoint": endpoint });
      put("/pigeons/PIGEON/telemetry-endpoint", body)
    }),
    1 => Just(put("/pigeons/PIGEON/flock", json!({ "flock_id": "EMPTY" }))),
    1 => config().prop_map(|file| put("/pigeons/PIGEON/log-dictionary", file)),
    1 => text(0..40).prop_map(|command| {
      post("/pigeons/PIGEON/shell", json!({ "cmd": format!("run {command}") }))
    }),
    1 => new_alert,
    3 => bare(&[
      ("DELETE", "/pigeons/PIGEON"),
      ("DELETE", "/pigeons/PIGEON/log-dictionary"),
      ("POST", "/pigeons/PIGEON/token/refresh"),
    ]),
  ]
}

fn to_the_flock() -> impl Strategy<Value = Request> {
  let some_text = || text(0..20);
  prop_oneof![
    1 => some_text().prop_map(|name| {
      let https = json!({ "Https": { "endpoint": "", "token": "" } });
      let body = json!({ "flock_id": "FLOCK", "name": name, "connector": https });
      post("/flock/pigeons", body)
    }),
    1 => (some_text(), any::<i32>()).prop_map(|(menu, volume)| {
      let config = json!({ "menu": menu, "volume": volume });
      let body = json!({ "target_config": config, "config_version": 1 });
      put("/flocks/FLOCK/config", body)
    }),
    // The bytes of the image are the JSON text of the body.
    1 => [some_text(), some_text(), some_text()].prop_map(|[version, board, image]| {
      let (version, board) = (encoded(&version), encoded(&board));
      let query = format!("version=2{version}&board=porch{board}");
      post(&format!("/flocks/FLOCK/firmware?{query}"), json!([image]))
    }),
    1 => Just(put(
      "/flocks/FLOCK/firmware/IMAGE/binding",
      json!({ "pigeon_id": "PIGEON" })
    )),
    // The viewer's own flock, which would be theirs to give away.
    1 => Just(post("/flocks/OWN/transfer", json!({ "org_id": "ORG" }))),
    2 => bare(&[
      ("DELETE", "/flocks/FLOCK/firmware/IMAGE"),
      ("DELETE", "/flocks/EMPTY"),
    ]),
  ]
}

fn to_the_dashboard(revision: i64) -> impl Strategy<Value = Request> {
  let page = || text(0..60).prop_map(|text| layout(&[note("w1", &text)]));
  prop_oneof![
    page().prop_map(|page| {
      let body = json!({ "name": "MARKED", "org_id": "ORG", "layout": page });
      post("/dashboards", body)
    }),
    page().prop_map(move |page| {
      let body = json!({ "name": "MARKED", "layout": page, "revision": revision });
      put("/dashboards/PAGE", body)
    }),
    bare(&[("DELETE", "/dashboards/PAGE")]),
  ]
}

/// A viewer may leave, so nobody asks to take the viewer out.
fn to_the_organization() -> impl Strategy<Value = Request> {
  let role = || prop::sample::select(vec!["owner", "admin", "member", "viewer"]);
  let person = prop::sample::select(vec!["MEMBER", "VIEWER"]);
  let zone = prop::sample::select(vec!["America/New_York", "Asia/Kolkata"]);
  let plan = || prop::sample::select(vec!["builder", "growth", "scale", "fleet"]);
  prop_oneof![
    1 => (text(0..40), zone).prop_map(|(name, zone)| {
      let body = json!({ "name": format!("Taken Over {name}"), "timezone": zone });
      put("/orgs/ORG", body)
    }),
    1 => ("[a-z]{1,10}", role()).prop_map(|(name, role)| {
      let body = json!({ "email": format!("{name}@example.com"), "role": role });
      post("/orgs/ORG/invites", body)
    }),
    2 => (person, role()).prop_map(|(person, role)| {
      put(&format!("/orgs/ORG/members/{person}"), json!({ "role": role }))
    }),
    1 => text(0..40).prop_map(|name| {
      let body = json!({ "business_name": format!("Taken Over {name}"), "tax_id_type": "none" });
      put("/orgs/ORG/business-details", body)
    }),
    1 => plan().prop_map(|plan| post("/orgs/ORG/billing/checkout", json!({ "plan": plan }))),
    1 => plan().prop_map(|plan| put("/orgs/ORG/billing/plan", json!({ "plan": plan }))),
    4 => bare(&[
      ("DELETE", "/orgs/ORG"),
      ("DELETE", "/orgs/ORG/members/MEMBER"),
      ("DELETE", "/orgs/ORG/invites/INVITE"),
      ("POST", "/orgs/ORG/billing/portal"),
    ]),
  ]
}

/// Any of the fields of an alert, each with a value it may have. It is mailed to its flock's owner.
fn alert_fields() -> impl Strategy<Value = Value> {
  let seconds = || 1..=86400;
  let key = || text(1..20);
  let comparator = prop::sample::select(vec!["Gt", "Gte", "Lt", "Lte", "Eq"]);
  let threshold = (key(), comparator, any::<i32>(), seconds());
  let state = prop::sample::select(vec!["Offline", "Stale"]);
  let condition = prop_oneof![
    threshold.prop_map(|(key, comparator, value, hold)| json!({ "Threshold": {
      "key": key, "comparator": comparator, "value": value, "hold_secs": hold,
    } })),
    (state, seconds()).prop_map(|(state, least)| {
      json!({ "DeviceState": { "state": state, "min_duration_secs": least } })
    }),
    seconds().prop_map(|silence| json!({ "MissingReport": { "max_silence_secs": silence } })),
    (key(), 1..1000, seconds()).prop_map(|(key, delta, window)| json!({ "RateOfChange": {
      "key": key, "max_delta": delta, "window_secs": window,
    } })),
  ];
  let severity = prop::sample::select(vec!["Warning", "Critical"]);
  let fields = [
    ("name", key().prop_map(|name| json!(name)).boxed()),
    ("condition", condition.boxed()),
    ("severity", severity.prop_map(|one| json!(one)).boxed()),
    ("notes", key().prop_map(|notes| json!(notes)).boxed()),
    ("enabled", any::<bool>().prop_map(|on| json!(on)).boxed()),
    ("channel", Just(mail_to(&[])).boxed()),
  ];
  let fields = fields.map(|(name, value)| {
    let field = value.prop_map(move |value| (name.to_owned(), value));
    prop::option::of(field)
  });
  fields.prop_map(|fields| Value::Object(fields.into_iter().flatten().collect()))
}
