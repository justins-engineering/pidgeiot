//! The first image setting and the first board of an organization's pigeon, which only a manager
//! gives, and an opt-out from the flock's image that a member sends back.
//!
//! What a member may change on a pigeon that has an image and a board is in `org_roles_pigeon.rs`.

use rstest::rstest;
use serde_json::{Value, json};
use support::firmware::BOARD;
use support::flocks::{Team, inside, shared_team};
use support::pigeons::Kept;
use support::{Timed, timed};

/// The admin sends the same body, so only the role decided.
#[rstest]
#[case::a_repush("/shadow", json!({ "target_config": { "firmware_repush": 1 } }))]
#[case::an_opt_out("/shadow", json!({ "target_config": { "firmware": null } }))]
#[case::a_board("", json!({ "board": BOARD }))]
fn a_member_does_not_make_the_first_choice_an_admin_does(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] rest: &str,
  #[case] body: Value,
) {
  let flock = team.new_flock("Porch lights");
  let listed = team.owner.listed(&flock).expect("the flock is listed");
  assert_eq!(listed["org_id"], team.org);
  let pigeon = team.new_pigeon(&flock);
  let chosen = || match rest {
    "/shadow" => {
      json!({ "target_config": inside(&team.owner.shadow_of(&pigeon)["pigeon_config"]) })
    }
    _ => json!({ "board": team.owner.read(&pigeon.route(""))["board"] }),
  };
  assert_ne!(chosen(), body, "nothing is chosen yet");
  let before = Kept::of(&team.owner, &pigeon);

  let reply = team.member.send("PUT", &pigeon.route(rest), Some(&body));

  assert_eq!(reply.status, 403);
  assert_eq!(before.changed(&Kept::of(&team.owner, &pigeon)), None);
  let by_the_admin = team.admin.send("PUT", &pigeon.route(rest), Some(&body));
  assert_eq!(by_the_admin.status, 200, "for the admin");
  assert_eq!(chosen(), body);
}

#[rstest]
fn a_member_sends_an_opt_out_back_beside_a_setting(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let pigeon = team.new_pigeon(&team.new_flock("Porch lights"));
  let stored = json!({ "firmware": null, "interval": 60 });
  team.admin.configure(&pigeon, &stored).expect_status(200);
  let slower = json!({ "firmware": null, "interval": 90 });

  let reply = team.member.configure(&pigeon, &slower);

  assert_eq!(reply.status, 200);
  assert_eq!(inside(&reply.json()["pigeon_config"]), slower);
}
