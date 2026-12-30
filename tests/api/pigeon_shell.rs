//! A command for a device that is not connected, `POST /pigeons/:pigeon_id/shell`, and the logs of
//! one that has sent none, `GET /pigeons/:pigeon_id/logs`.

use rstest::rstest;
use serde_json::json;
use support::flocks::{Team, shared_team};
use support::{Timed, timed};

/// The longest wait is 30 seconds, and a longer one asked for is only cut short.
#[rstest]
#[case::a_command(r#"{"cmd":"pigeon shadow"}"#)]
#[case::with_a_wait(r#"{"cmd":"pigeon shadow","timeout_ms":5000}"#)]
#[case::with_too_long_a_wait(r#"{"cmd":"pigeon shadow","timeout_ms":60000}"#)]
fn a_command_for_a_device_that_is_not_connected_is_refused(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] body: &str,
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));
  // A device that only polls has no connection to send a command over.
  assert_eq!(pigeon.send("GET", "/shadow", None).status, 200);

  let route = pigeon.route("/shell");
  let reply = team.owner.send_text("POST", &route, Some(body));

  assert_eq!(reply.status, 409);
}

#[rstest]
#[case::empty(r#"{"cmd":""}"#)]
#[case::no_command(r#"{"timeout_ms":5000}"#)]
#[case::null(r#"{"cmd":null}"#)]
#[case::a_list(r#"{"cmd":["pigeon","shadow"]}"#)]
#[case::a_wait_in_quotes(r#"{"cmd":"pigeon shadow","timeout_ms":"5000"}"#)]
#[case::a_wait_below_zero(r#"{"cmd":"pigeon shadow","timeout_ms":-1}"#)]
#[case::cut_off(r#"{"cmd":"pigeon shadow""#)]
#[case::nothing("")]
fn a_malformed_command_is_a_bad_request(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] body: &str,
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));

  let route = pigeon.route("/shell");
  let reply = team.owner.send_text("POST", &route, Some(body));

  assert_eq!(reply.status, 400);
}

#[rstest]
fn a_pigeon_without_logs_shows_an_empty_list(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));

  assert_eq!(team.owner.read(&pigeon.route("/logs")), json!([]));
}
