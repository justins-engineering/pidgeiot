//! A role for someone who is not in the organization: `PUT /orgs/:org_id/members/:user_id`.
//!
//! An admin who names the role `owner` is refused for that alone: see `org_roles_members.rs`.

use rstest::rstest;
use serde_json::json;
use support::flocks::{Caller, NO_FLOCK, Team, shared_team};
use support::{Timed, timed};

/// Neither a customer of another organization, nor someone who was removed, nor an account that
/// does not exist gets in this way.
#[rstest]
#[case::the_owner(Caller::Owner, &["member", "admin", "owner"])]
#[case::an_admin(Caller::Admin, &["member", "admin"])]
fn nobody_gives_a_role_to_someone_outside_the_organization(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] caller: Caller,
  #[case] roles: &[&str],
) {
  let org = team.new_org();
  org.remove(&team.member);
  let outside = [
    ("a stranger", team.stranger.account_id()),
    ("someone who was removed", team.user_id(&team.member)),
    ("an unknown account", NO_FLOCK.to_owned()),
  ];
  let before = org.stored();

  for (who, account) in &outside {
    for role in roles {
      let route = format!("/members/{account}");
      let reply = org.send(caller, "PUT", &route, Some(&json!({ "role": role })));
      assert_eq!(reply.status, 404, "the role {role} for {who}");
    }
  }

  assert_eq!(org.stored(), before);
  assert_eq!(team.stranger.membership(&org.id), None, "the stranger");
  assert_eq!(team.member.membership(&org.id), None, "who was removed");
}
