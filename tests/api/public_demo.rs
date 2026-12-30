//! The demo page's routes, which show the demo pigeon to anyone and no other pigeon to anybody.
//!
//! The test stack names no demo pigeon, so what one looks like is not tested here.

use rstest::rstest;
use serde_json::json;
use support::flocks::{Caller, Team, shared_team};
use support::http::send;
use support::pigeons::Kept;
use support::stack::api;
use support::{Timed, timed};

const NO_PIGEON: &str = "00000000-0000-4000-8000-000000000000";

/// A real pigeon is answered exactly as one that never was, so nobody learns that it exists. That
/// holds for its owner too.
#[rstest]
#[case::readings("/telemetry")]
#[case::history("/telemetry/history?key=temp_c")]
#[case::alerts("/alerts")]
fn a_pigeon_that_is_not_the_demo_is_not_found(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] rest: &str,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = team.new_pigeon(&flock);
  let reading = json!({ "temp_c": "21.5" });
  let reported = pigeon.send("POST", "/telemetry", Some(&reading));
  reported.expect_status(202);

  let unknown = send(
    "GET",
    &api(&format!("/demo/pigeons/{NO_PIGEON}{rest}")),
    &[],
    None,
  );
  assert_eq!(unknown.status, 404, "a pigeon that never was");
  for caller in [Caller::SignedOut, Caller::Stranger, Caller::Owner] {
    let route = format!("/demo/pigeons/{}{rest}", pigeon.id);
    let reply = team.send(caller, "GET", &route, None);
    assert_eq!(reply.status, 404, "a real pigeon, asked for as {caller:?}");
    assert_eq!(reply.text, unknown.text, "the answer to {caller:?}");
  }
}

/// The document promises that nothing but reading is possible here, and does not say how the rest
/// is refused. The pigeon's owner asks, who may change all of it elsewhere.
#[rstest]
fn the_demo_offers_nothing_but_its_three_readings(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[values("POST", "PUT", "DELETE")] method: &str,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = team.new_pigeon(&flock);
  let body = json!({ "target_config": { "led": true }, "target_version": 0 });
  let owner = team.customer(Caller::Owner).expect("the owner signs in");
  let before = Kept::of(owner, &pigeon);

  for rest in [
    "",
    "/telemetry",
    "/telemetry/history",
    "/alerts",
    "/shadow",
    "/logs",
  ] {
    let route = format!("/demo/pigeons/{}{rest}", pigeon.id);
    let reply = team.send(Caller::Owner, method, &route, Some(&body));
    assert!(
      matches!(reply.status, 404 | 405),
      "{method} {rest} answered {}",
      reply.status
    );
  }
  assert_eq!(before.changed(&Kept::of(owner, &pigeon)), None);
  for route in [
    "/demo/pigeons".to_owned(),
    format!("/demo/pigeons/{}", pigeon.id),
    format!("/demo/pigeons/{}/shadow", pigeon.id),
    format!("/demo/pigeons/{}/logs", pigeon.id),
  ] {
    let reply = send("GET", &api(&route), &[], None);
    assert_eq!(reply.status, 404, "the status of a route the demo lacks");
  }
}
