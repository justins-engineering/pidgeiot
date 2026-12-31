//! A dashboard of the organization that a plain member deleted is gone for that member too.

use rstest::rstest;
use support::dashboards::{dashboard, id_in, layout, note};
use support::flocks::{Team, shared_team};
use support::{Timed, timed};

#[rstest]
fn a_member_deletes_a_shared_dashboard_and_finds_it_gone(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let member = &team.member;
  let page = layout(&[note("w1", "Depot 3. Call Sam at ext 412.")]);
  let made = team.owner.new_dashboard("Depot 3", Some(&team.org), &page);
  let route = dashboard(id_in(&made));
  assert_eq!(member.send("GET", &route, None).status, 200);

  let deleted = member.send("DELETE", &route, None);

  assert_eq!(deleted.status, 204);
  assert_eq!(member.send("GET", &route, None).status, 404);
}
