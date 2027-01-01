//! Someone who may not invite learns that first, whatever is wrong with the address.

use rstest::rstest;
use support::flocks::{Caller, Team, shared_team};
use support::{Timed, timed};

#[rstest]
#[case::a_member(Caller::Member)]
#[case::a_stranger(Caller::Stranger)]
fn an_address_with_a_nul_is_a_403_for_who_may_not_invite(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] caller: Caller,
) {
  let org = team.new_org();
  let before = org.stored();
  let body = r#"{"email":"friend\u0000@example.com","role":"member"}"#;
  let customer = team.customer(caller).expect("someone signed in");

  let reply = customer.send_text("POST", &org.route("/invites"), Some(body));

  assert_eq!(reply.status, 403);
  assert_eq!(org.stored(), before);
}
