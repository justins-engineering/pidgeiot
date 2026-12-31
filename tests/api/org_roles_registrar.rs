//! Whoever registered an organization's pigeon and was then removed from the organization: their
//! own row in the access list stays stored and opens nothing.
//!
//! The other routes they are refused on are in `org_pigeon_access.rs`.

use rstest::rstest;
use serde_json::json;
use support::flocks::{Team, shared_team};
use support::pigeons::{Kept, stored_pigeon};
use support::timing::wait_until;
use support::{Timed, timed};

/// Of the history only the status is looked at. Their row says `owner`, so only a grant as `member`
/// would show in it if it were written.
#[rstest]
fn a_removed_registrar_has_no_right_left_on_the_pigeon(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org();
  let pigeon = org.new_pigeon_by(&team.admin);
  let account = team.user_id(&team.admin);
  let history = pigeon.route("/telemetry/history");
  let reads = || team.admin.send("GET", &history, None).status;
  assert_eq!(reads(), 200);

  org.remove(&team.admin);

  wait_until("the history is refused to them", || reads() == 403);
  let stored = stored_pigeon(&pigeon.id).expect("the pigeon is stored");
  assert_eq!(stored["access"][&account], "owner", "their own row");
  let list = team.owner.read(&pigeon.route("/acl"));
  assert_eq!(list, json!([{ "entity_id": org.id, "role": "owner" }]));
  let before = Kept::of(&team.owner, &pigeon);

  for role in ["member", "owner"] {
    let grant = team.owner.grant(&pigeon, &account, role);

    assert_eq!(grant.status, 409, "as {role}");
    assert_eq!(before.changed(&Kept::of(&team.owner, &pigeon)), None);
    assert_eq!(reads(), 403, "after a grant as {role}");
  }
}
