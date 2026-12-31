//! What an admin may not do with the roles of an organization, whoever they name.

use rstest::rstest;
use serde_json::json;
use support::flocks::{Caller, NO_FLOCK, Team, shared_team};
use support::{Timed, timed};

/// The admin then raises a colleague to a role that is theirs to give, so that only the role
/// `owner` was in the way.
#[rstest]
fn an_admin_makes_no_owner_of_someone_outside_the_organization(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org();
  let before = org.stored();
  let give = |account: &str, role: &str| {
    let body = json!({ "role": role });
    let route = format!("/members/{account}");
    org.send(Caller::Admin, "PUT", &route, Some(&body)).status
  };

  let to_a_stranger = give(&team.stranger.account_id(), "owner");
  let to_nobody = give(NO_FLOCK, "owner");

  assert_eq!((to_a_stranger, to_nobody), (403, 403));
  assert_eq!(org.stored(), before);
  let to_a_colleague = give(&team.user_id(&team.member), "admin");
  assert_eq!(to_a_colleague, 200, "for a role an admin may give");
}
