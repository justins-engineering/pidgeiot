//! An invite sent by someone in the organization who may not invite.

use rstest::rstest;
use support::roles::{Roles, shared_roles};
use support::{Timed, timed};

/// The document looks for the character after it has looked at the caller's role.
#[rstest]
fn a_member_who_sends_a_nul_in_an_invite_is_refused_as_a_member(
  #[from(timed)] _timed: Timed,
  #[from(shared_roles)] roles: &Roles,
) {
  let team = roles.org.team;
  let org = team.new_org();
  org.join(&roles.viewer, "viewer");
  let before = org.stored();

  let statuses = [&team.member, &roles.viewer].map(|who| {
    let reply = who.ask_to_invite(&org.id, "someone\0new@example.com", "member");
    reply.status
  });

  assert_eq!(org.stored(), before);
  assert_eq!(statuses, [403; 2], "the member and the viewer");
}
