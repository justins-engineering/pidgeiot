//! What an organization's activity record stands in the way of: a change that cannot be recorded,
//! and a request from outside the organization.

use rstest::rstest;
use serde_json::{Value, json};
use support::activity::stored_entries;
use support::alerts::{alert, flock_alerts, too_hot};
use support::dashboards::{dashboard, id_in, layout};
use support::firmware::{BOARD, id_of, new_pigeon_for};
use support::flocks::{NO_FLOCK, Team, shared_team, stored_flock};
use support::nul::{IN_JSON, IN_QUERY, refuses, refuses_and_keeps};
use support::orgs::Org;
use support::pigeons::{Kept, NOWHERE};
use support::{Customer, Image, Pigeon, Timed, timed};

/// A request that is right in every way.
struct Request {
  what: &'static str,
  method: &'static str,
  route: String,
  body: Option<Vec<u8>>,
  /// What it is answered when nothing is in its way.
  taken: u16,
}

impl Request {
  /// Sends it with this body in place of its own, and returns the status.
  fn send_with(&self, who: &Customer, body: Option<&[u8]>) -> u16 {
    let reply = match body {
      Some(body) => who.send_bytes(self.method, &self.route, body),
      None => who.send(self.method, &self.route, None),
    };
    reply.status
  }

  fn send(&self, who: &Customer) -> u16 {
    self.send_with(who, self.body.as_deref())
  }
}

/// An organization and what a test asks to change there.
struct Setting<'a> {
  org: Org<'a>,
  flocks: Vec<String>,
  pigeons: Vec<Pigeon>,
  /// In an order in which each can be taken after those before it.
  requests: Vec<(&'a Customer, Request)>,
}

impl Setting<'_> {
  /// Sends every request and returns what each was answered.
  fn ask(&self) -> Vec<(&'static str, u16)> {
    let requests = self.requests.iter();
    let asked = requests.map(|(who, request)| (request.what, request.send(who)));
    asked.collect()
  }
}

/// After each request was refused all are sent again, so that the record alone was in their way.
#[rstest]
#[case::pigeons(a_pigeon)]
#[case::flocks(flocks)]
#[case::firmware(firmware)]
#[case::people(people)]
fn a_change_that_cannot_be_recorded_is_not_done(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] set_up: fn(&Team) -> Setting,
) {
  let setting = set_up(team);
  let expected = |status: fn(&Request) -> u16| -> Vec<_> {
    let requests = setting.requests.iter();
    let expected = requests.map(|(_, request)| (request.what, status(request)));
    expected.collect()
  };
  let kept = || Everything::of(&setting.org, &setting.flocks, &setting.pigeons);
  let before = kept();

  let unrecorded = setting.org.unrecorded();
  let refused = setting.ask();
  assert_eq!(refused, expected(|_| 503), "without a record");
  before.assert_same(&kept());
  for pigeon in &setting.pigeons {
    let status = pigeon.send("GET", "/shadow", None).status;
    assert_eq!(status, 200, "the device's old token");
  }

  drop(unrecorded);
  let taken = setting.ask();
  assert_eq!(taken, expected(|one| one.taken), "with a record");
}

fn a_pigeon(team: &Team) -> Setting<'_> {
  let org = team.new_org_of_the_owner();
  let flocks = ["Porch lights", "Garden lights"].map(|name| org.new_flock(name));
  let pigeon = new_pigeon_for(&team.owner, &flocks[0], "Alder", None);
  let requests = pigeon_requests(&pigeon, &flocks[0], &flocks[1]);
  Setting {
    org,
    flocks: flocks.to_vec(),
    pigeons: vec![pigeon],
    requests: by(&team.owner, requests),
  }
}

/// The pigeon is in the personal flock, whose move also changes who may use it.
fn flocks(team: &Team) -> Setting<'_> {
  let org = team.new_org_of_the_owner();
  let empty = org.new_flock("Bench");
  let personal = team.owner.new_flock("Attic lights");
  let pigeon = new_pigeon_for(&team.owner, &personal, "Alder", None);
  let requests = flock_requests(&empty, &personal, &org);
  Setting {
    org,
    flocks: vec![empty, personal],
    pigeons: vec![pigeon],
    requests: by(&team.owner, requests),
  }
}

fn firmware(team: &Team) -> Setting<'_> {
  let org = team.new_org_of_the_owner();
  let flock = org.new_flock("Porch lights");
  let pigeon = new_pigeon_for(&team.owner, &flock, "Alder", Some(BOARD));
  let [bound, deleted] = [(); 2].map(|()| team.owner.uploaded(&flock, &Image::new()));
  let requests = firmware_requests(&flock, &pigeon, &bound, &deleted);
  Setting {
    org,
    flocks: vec![flock],
    pigeons: vec![pigeon],
    requests: by(&team.owner, requests),
  }
}

fn people(team: &Team) -> Setting<'_> {
  let org = team.new_org_of_the_owner();
  org.let_in(&team.admin, "admin");
  let revoked = org.invite("someone.new@example.com", "member");
  let mut requests = by(
    &team.owner,
    people_requests(&org, &team.user_id(&team.admin), &revoked.id),
  );
  let accepted = org.invite(&team.member.email, "member");
  let token = json!({ "token": accepted.token });
  let accept = request("joining", "POST", "/invites/accept", Some(token), 201);
  requests.push((&team.member, accept));
  Setting {
    org,
    flocks: Vec::new(),
    pigeons: Vec::new(),
    requests,
  }
}

#[rstest]
fn an_everyday_change_goes_on_when_it_cannot_be_recorded(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let owner = &team.owner;
  let flock = org.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &flock, "Alder", None);
  let _unrecorded = org.unrecorded();
  let recorded = stored_entries(&org.id);

  let put = |route: &str, body| owner.send("PUT", route, Some(&body)).status;
  let renamed = put(&pigeon.route(""), json!({ "name": "Birch" }));
  let suspended = put(&pigeon.route("/suspension"), json!({ "suspended": true }));
  let alert = owner.new_alert(&flock_alerts(&flock), &alert(&too_hot()));
  let page = owner.new_dashboard("Depot 3", Some(&org.id), &layout(&[]));
  let organization = put(&org.route(""), json!({ "name": "Garden Lights Ltd" }));

  assert_eq!([renamed, suspended, organization], [200; 3]);
  let read = owner.read(&pigeon.route(""));
  assert_eq!(read["name"], "Birch");
  assert!(read["suspended_at"].is_string(), "it is suspended");
  let alerts = owner.read(&flock_alerts(&flock));
  assert_eq!(alerts.as_array().map(Vec::len), Some(1), "the alerts");
  assert_eq!(alerts[0]["id"], alert["id"]);
  let page = owner.read(&dashboard(id_in(&page)));
  assert_eq!(page["name"], "Depot 3");
  assert_eq!(page["org_id"], org.id);
  assert_eq!(org.detail()["organization"]["name"], "Garden Lights Ltd");
  assert_eq!(stored_entries(&org.id), recorded, "none of it is recorded");
}

/// A request without what it needs would be a 400 or a 409 if the route looked at it first.
#[rstest]
fn someone_outside_is_refused_before_the_route_looks(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let (owner, stranger) = (&team.owner, &team.stranger);
  let org = team.new_org();
  let [flock, empty] = ["Porch lights", "Bench"].map(|name| org.new_flock(name));
  let pigeon = new_pigeon_for(owner, &flock, "Alder", Some(BOARD));
  let image = owner.uploaded(&flock, &Image::new());
  let invite = org.invite("someone.new@example.com", "member");
  let theirs = stranger.new_flock("Attic lights");
  let their_pigeon = new_pigeon_for(stranger, &theirs, "Attic light", Some(BOARD));
  let (flocks, pigeons) = ([flock, empty], [pigeon]);
  let ([flock, empty], [pigeon]) = (&flocks, &pigeons);
  let kept = || Everything::of(&org, &flocks, &pigeons);
  let before = (kept(), stored_flock(&theirs));

  let member = team.user_id(&team.member);
  let requests = [
    pigeon_requests(pigeon, flock, &theirs),
    flock_requests(empty, &theirs, &org),
    firmware_requests(flock, pigeon, &image, &image),
    people_requests(&org, &member, &invite.id),
  ];
  let mut answers = Vec::new();
  for request in requests.iter().flatten() {
    answers.push((request.what, "right", request.send(stranger)));
    // Only the body names what these two are about.
    let in_the_path = !["a new pigeon", "a transfer"].contains(&request.what);
    if in_the_path && request.body.is_some() {
      let status = request.send_with(stranger, Some(b""));
      answers.push((request.what, "empty", status));
    }
  }
  let through_their_own: Vec<_> = firmware_requests(&theirs, &their_pigeon, &image, &image)
    .iter()
    .filter(|request| request.what != "an upload")
    .map(|request| (request.what, request.send(stranger)))
    .collect();

  // Their own account has room for ten.
  let gone = stranger.send("DELETE", &their_pigeon.route(""), None);
  gone.expect_status(200);

  // The answers come first: what a stranger could delete can no longer be read.
  // 19 requests, 11 of them with an empty body as well.
  assert_eq!(answers.len(), 30);
  answers.retain(|(.., status)| *status != 403);
  assert_eq!(answers, [], "what is not answered 403");
  // The document has a line for each of the two.
  let refused = |(_, status): &(_, u16)| matches!(status, 403 | 404);
  assert_eq!(through_their_own.len(), 3);
  assert!(
    through_their_own.iter().all(refused),
    "an image through a flock of their own: {through_their_own:?}"
  );
  before.0.assert_same(&kept());
  assert_eq!(before.1, stored_flock(&theirs), "the stranger's own flock");
}

/// That an invite is refused too is in `nul_text_account.rs`.
#[rstest]
fn text_with_a_nul_is_refused_in_an_organization_too(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let owner = &team.owner;
  let flock = org.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &flock, "Alder", None);

  let connector = r#""connector":{"Https":{"endpoint":"","token":""}}"#;
  refuses_and_keeps(
    &format!(r#"{{"flock_id":"{flock}","name":"Birch␀",{connector}}}"#),
    IN_JSON,
    201,
    |body| owner.send_text("POST", "/flock/pigeons", Some(body)),
    || owner.listed(&flock),
  );
  refuses_and_keeps(
    r#"{"target_config":{"lamp␀_level":40}}"#,
    IN_JSON,
    200,
    |body| owner.send_text("PUT", &pigeon.route("/shadow"), Some(body)),
    || (pigeon.target(), owner.shadow_of(&pigeon)),
  );
  refuses_and_keeps(
    r#"{"target_config":{"poll␀_secs":60},"config_version":0}"#,
    IN_JSON,
    200,
    |body| owner.send_text("PUT", &format!("/flocks/{flock}/config"), Some(body)),
    || stored_flock(&flock),
  );
  let image = Image::new();
  refuses_and_keeps(
    "version=1.0.0␀&board=porch_light",
    IN_QUERY,
    200,
    |query| {
      let route = format!("/flocks/{flock}/firmware?{query}");
      owner.send_bytes("POST", &route, &image.bytes)
    },
    || owner.catalog(&flock),
  );
  // No device is connected, so a command that is right is a 409.
  refuses(r#"{"cmd":"lamptest␀ now"}"#, IN_JSON, 409, |body| {
    owner.send_text("POST", &pigeon.route("/shell"), Some(body))
  });
}

/// Only the control character is wrong with them: without it the address is invited.
#[rstest]
fn an_address_with_a_control_character_is_not_invited(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let before = org.stored();

  let statuses = ["\n", "\t", "\u{7f}"].map(|character| {
    let address = format!("someone{character}new@example.com");
    let reply = team.owner.ask_to_invite(&org.id, &address, "member");
    reply.status
  });

  assert_eq!(statuses, [400; 3], "a line feed, a tab and a delete");
  assert_eq!(org.stored(), before);
  org.invite("someonenew@example.com", "member");
}

/// A personal flock is its owner's alone, its name too. Their own flock's name is in the record, so
/// the test looks at the right place.
#[rstest]
fn the_name_of_a_strangers_flock_is_not_learned(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let theirs = team.stranger.new_flock("Wintergarden lights");
  let before = stored_flock(&theirs);

  let reply = team.owner.transfer(&theirs, &org.id);
  org.new_flock("Porch lights");

  assert_eq!(reply.status, 403);
  assert_eq!(stored_flock(&theirs), before, "it is still the stranger's");
  org.settle();
  let record = team.owner.send("GET", &org.route("/activity"), None);
  let record = record.expect_status(200).text;
  assert!(record.contains("Porch lights"), "their own flock's name");
  assert!(!record.contains("Wintergarden"), "the stranger's is told");
}

/// The changes of one pigeon and its flock. The last one deletes it.
fn pigeon_requests(pigeon: &Pigeon, flock: &str, to: &str) -> Vec<Request> {
  let new = json!({
    "flock_id": flock, "name": "Birch",
    "connector": { "Https": { "endpoint": "", "token": "" } },
  });
  let config = json!({ "target_config": { "lamp_level": 80 } });
  let endpoint = json!({ "telemetry_endpoint": { "url": NOWHERE } });
  let to = json!({ "flock_id": to });
  let guest = json!({ "entity_id": NO_FLOCK, "role": "member" });
  let command = json!({ "cmd": "help" });
  let route = |rest| pigeon.route(rest);
  vec![
    request("a new pigeon", "POST", "/flock/pigeons", Some(new), 201),
    request("a config", "PUT", route("/shadow"), Some(config), 200),
    request(
      "a forwarding address",
      "PUT",
      route("/telemetry-endpoint"),
      Some(endpoint),
      200,
    ),
    request("a move", "PUT", route("/flock"), Some(to), 200),
    // An organization's pigeon is not shared with one person.
    request("a share", "POST", route("/acl"), Some(guest), 409),
    // No device is connected.
    request("a command", "POST", route("/shell"), Some(command), 409),
    request(
      "new credentials",
      "POST",
      route("/token/refresh"),
      None,
      200,
    ),
    request("a pigeon's end", "DELETE", route(""), None, 200),
  ]
}

fn flock_requests(empty: &str, personal: &str, org: &Org) -> Vec<Request> {
  let config = json!({ "target_config": { "lamp_level": 80 }, "config_version": 0 });
  let to = json!({ "org_id": org.id });
  let route = |flock, rest| format!("/flocks/{flock}{rest}");
  vec![
    request(
      "a flock's config",
      "PUT",
      route(empty, "/config"),
      Some(config),
      200,
    ),
    request(
      "a transfer",
      "POST",
      route(personal, "/transfer"),
      Some(to),
      200,
    ),
    request("a flock's end", "DELETE", route(empty, ""), None, 200),
  ]
}

/// The changes of a flock's catalog, given the rows of two images.
fn firmware_requests(flock: &str, pigeon: &Pigeon, bound: &Value, deleted: &Value) -> Vec<Request> {
  let route = |rest: &str| format!("/flocks/{flock}/firmware{rest}");
  let [bound, deleted] = [bound, deleted].map(id_of);
  let binding = json!({ "pigeon_id": pigeon.id });
  let release = json!({ "released": true });
  vec![
    Request {
      body: Some(Image::new().bytes),
      ..request(
        "an upload",
        "POST",
        route("?version=1.0.0&board=porch_light"),
        None,
        200,
      )
    },
    request(
      "a binding",
      "PUT",
      route(&format!("/{bound}/binding")),
      Some(binding),
      200,
    ),
    request(
      "a release",
      "PUT",
      route(&format!("/{deleted}/release")),
      Some(release),
      200,
    ),
    request(
      "an image's end",
      "DELETE",
      route(&format!("/{deleted}")),
      None,
      200,
    ),
  ]
}

fn people_requests(org: &Org, member: &str, invite: &str) -> Vec<Request> {
  let role = json!({ "role": "viewer" });
  let newcomer = json!({ "email": "a@example.com", "role": "member" });
  let member = org.route(&format!("/members/{member}"));
  let revoked = org.route(&format!("/invites/{invite}"));
  vec![
    request("a role", "PUT", &*member, Some(role), 200),
    request("a removal", "DELETE", member, None, 200),
    request(
      "an invite",
      "POST",
      org.route("/invites"),
      Some(newcomer),
      201,
    ),
    request("an invite's end", "DELETE", revoked, None, 200),
  ]
}

fn request(
  what: &'static str,
  method: &'static str,
  route: impl Into<String>,
  body: Option<Value>,
  taken: u16,
) -> Request {
  Request {
    what,
    method,
    route: route.into(),
    body: body.map(|body| body.to_string().into_bytes()),
    taken,
  }
}

fn by(who: &Customer, requests: Vec<Request>) -> Vec<(&Customer, Request)> {
  requests.into_iter().map(|request| (who, request)).collect()
}

/// All that a request here could change, as the organization's owner reads it.
struct Everything {
  pigeons: Vec<Kept>,
  /// The flocks as they are listed, their configs and catalogs, and who is in the organization.
  others: Value,
}

impl Everything {
  fn of(org: &Org, flocks: &[String], pigeons: &[Pigeon]) -> Self {
    let owner = &org.team.owner;
    let mut listed = owner.flocks();
    listed.retain(|one| flocks.iter().any(|flock| one["id"] == flock.as_str()));
    let kept = flocks.iter().map(|flock| {
      json!([
        stored_flock(flock),
        owner.flock_config(flock),
        owner.catalog(flock)
      ])
    });
    let kept: Vec<_> = kept.collect();
    Self {
      pigeons: pigeons.iter().map(|one| Kept::of(owner, one)).collect(),
      others: json!([listed, kept, org.stored()]),
    }
  }

  #[track_caller]
  fn assert_same(&self, after: &Self) {
    for (before, after) in self.pigeons.iter().zip(&after.pigeons) {
      assert_eq!(before.changed(after), None, "what changed of a pigeon");
    }
    assert_eq!(self.others, after.others, "the flocks and the people");
  }
}
