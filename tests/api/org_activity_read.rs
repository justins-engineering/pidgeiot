//! Who reads an organization's activity record, how it is paged and how long it lasts,
//! `GET /orgs/:org_id/activity`.

use std::collections::BTreeSet;

use rstest::rstest;
use serde_json::Value;
use support::activity::{age_entries, stored_entries};
use support::dashboards::{assert_refused, dashboard, id_in, layout};
use support::flocks::{Caller, NO_FLOCK, Team, shared_team};
use support::orgs::Org;
use support::roles::{Roles, shared_roles};
use support::timing::wait_until;
use support::{Timed, timed};

/// Whose reading it is. `None` is the viewer.
#[rstest]
#[case::owner(Some(Caller::Owner), 200)]
#[case::admin(Some(Caller::Admin), 200)]
#[case::member(Some(Caller::Member), 403)]
#[case::viewer(None, 403)]
#[case::stranger(Some(Caller::Stranger), 403)]
#[case::signed_out(Some(Caller::SignedOut), 401)]
fn only_an_owner_or_an_admin_reads_the_record(
  #[from(timed)] _timed: Timed,
  #[from(shared_roles)] roles: &Roles,
  #[case] caller: Option<Caller>,
  #[case] status: u16,
) {
  let Roles { org, viewer } = roles;

  let reply = match caller {
    Some(caller) => org.send(caller, "GET", "/activity", None),
    None => viewer.send("GET", &org.route("/activity"), None),
  };

  if status == 200 {
    let page = reply.expect_status(200).json();
    // The invites to this organization are in its record.
    assert!(!ids_on(&page).is_empty(), "the record is shown");
    return;
  }
  assert_refused(&reply, status);
  let team = org.team;
  for person in [&team.owner, &team.admin, &team.member, viewer] {
    let shown = reply.text.contains(&person.email);
    assert!(!shown, "the refusal tells an address");
  }
}

#[rstest]
fn the_record_is_read_a_page_at_a_time(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  const WRITTEN: usize = 120;
  let org = team.new_org_of_the_owner();
  // Written out of order, so that the order they are stored in is not the order of their times.
  let minutes: Vec<_> = (0..WRITTEN)
    .map(|place| match place * 7 % WRITTEN {
      // One time across each border between two pages.
      40..60 => 40,
      90..110 => 90,
      minute => minute + 1,
    })
    .collect();
  let ages: Vec<_> = minutes.iter().map(|age| format!("{age} minutes")).collect();
  let written = org.write_entries(&ages);
  // Those from making the organization, if there are any, are newer than all of the test's own.
  let stored: BTreeSet<_> = stored_entries(&org.id).into_iter().collect();
  let total = stored.len();

  let first = page(&org, None);
  let second = page(&org, ids_on(&first).last());
  let third = page(&org, ids_on(&second).last());

  let pages = [&first, &second, &third];
  assert_eq!(pages.map(|page| ids_on(page).len()), [50, 50, total - 100]);
  let more = pages.map(|page| page["more"].clone());
  assert_eq!(more, [true, true, false], "whether more follow");
  // As many as are stored, so that one read twice would leave another out.
  let read = pages.map(ids_on).concat();
  let different: BTreeSet<_> = read.iter().cloned().collect();
  assert_eq!(different, stored, "each entry comes once");
  let age_of = |id| {
    let place = written.iter().position(|one| one == id);
    place.map_or(0, |place| minutes[place])
  };
  let ages: Vec<_> = read.iter().map(age_of).collect();
  assert!(ages.is_sorted(), "the newest first, not {ages:?}");

  let full = page(&org, Some(&read[total - 51]));
  assert_eq!(ids_on(&full).len(), 50);
  assert_eq!(full["more"], false, "a full page and nothing after it");
}

#[rstest]
#[case::empty("")]
#[case::a_word("latest")]
#[case::a_letter_short(&NO_FLOCK[1..])]
fn a_place_that_is_no_id_is_refused(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] before: &str,
) {
  let route = format!("/orgs/{}/activity?before={before}", team.org);

  let reply = team.owner.send("GET", &route, None);

  assert_refused(&reply, 400);
}

/// What such a place is answered with is not said.
#[rstest]
fn an_entry_of_another_organization_shows_nothing(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let (stranger, theirs) = (&team.stranger, &team.strangers_org);
  let name = format!("Depot of {theirs}");
  let made = stranger.new_dashboard(&name, Some(theirs), &layout(&[]));
  let ended = stranger.send("DELETE", &dashboard(id_in(&made)), None);
  ended.expect_status(204);
  wait_until("both changes are recorded", || {
    stored_entries(theirs).len() >= 2
  });
  // The newest, so that the others would follow it.
  let place = &stored_entries(theirs)[0];

  let route = format!("/orgs/{}/activity?before={place}", team.org);
  let reply = team.owner.send("GET", &route, None);

  assert!(reply.status < 500, "it is answered {}", reply.status);
  assert!(!reply.text.contains(&name), "it names their dashboard");
  if reply.status == 200 {
    let theirs = stored_entries(theirs);
    let shown = ids_on(&reply.json());
    let shown = shown.iter().filter(|id| theirs.contains(id)).count();
    assert_eq!(shown, 0, "entries of the other organization");
  }
}

#[rstest]
fn an_entry_older_than_twelve_months_is_not_shown(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let ages = ["1 minute", "12 months -1 days", "12 months 1 day"].map(str::to_owned);
  let written = org.write_entries(&ages);
  let [newer, younger, _] = &written[..] else {
    panic!("three entries are written");
  };

  let plain = page(&org, None);
  let after_the_newer = page(&org, Some(newer));

  let mut shown = ids_on(&plain);
  shown.retain(|id| written.contains(id));
  assert_eq!(shown, [newer.as_str(), younger], "the plain read");
  assert_eq!(ids_on(&after_the_newer), [younger.as_str()]);
  let more = [plain, after_the_newer].map(|page| page["more"].clone());
  assert_eq!(more, [false, false], "nothing more is promised");
}

#[rstest]
fn an_invited_address_is_shown_for_seven_days(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let noted = org.newest_entry();
  let address = format!("newcomer-{}@example.com", org.id);
  let invite = org.invite(&address, "member");
  let route = format!("/invites/{}", invite.id);
  let revoked = org.send(Caller::Owner, "DELETE", &route, None);
  revoked.expect_status(200);
  let entries = org.entries_after(noted.as_deref(), 2);
  let ids: Vec<_> = entries.iter().map(id_in).collect();
  assert_eq!(ids.len(), 2, "the invite and its end");
  // The two entries, without the time the test itself moves, and the whole answer.
  let at_the_age = |age| {
    age_entries(&ids, age);
    let reply = org.send(Caller::Owner, "GET", "/activity", None);
    let reply = reply.expect_status(200);
    let page = reply.json();
    let entries = ids.iter().map(|id| {
      let mut entries = page["entries"].as_array().into_iter().flatten();
      let entry = entries.find(|entry| entry["id"] == *id);
      let mut entry = entry.expect("the entry is still there").clone();
      entry["at"].take();
      entry
    });
    (entries.collect::<Vec<_>>(), reply.text)
  };

  let (mut entries, _) = at_the_age("6 days");
  for entry in &mut entries {
    assert_eq!(entry["subject"], address, "after six days");
    assert_eq!(entry["email"], team.owner.email);
    entry["subject"] = Value::Null;
  }
  let (older, answer) = at_the_age("8 days");

  assert_eq!(older, entries, "after eight days only the address is gone");
  assert!(!answer.contains(&address), "the address is still told");
}

#[rstest]
fn deleting_an_organization_deletes_its_record(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let [org, other] = [(); 2].map(|()| {
    let org = team.new_org_of_the_owner();
    let noted = org.newest_entry();
    org.invite("someone.new@example.com", "member");
    org.entries_after(noted.as_deref(), 1);
    org
  });
  let kept = stored_entries(&other.id);
  assert!(!stored_entries(&org.id).is_empty(), "it has a record");

  let deleted = org.send(Caller::Owner, "DELETE", "", None);

  assert_eq!(deleted.status, 200);
  assert_eq!(stored_entries(&org.id), [""; 0], "its record is gone");
  assert!(!kept.is_empty(), "the other one has a record");
  assert_eq!(stored_entries(&other.id), kept, "the other one's record");
}

/// A page of the record as the owner reads it: the newest entries, or those after an entry.
fn page(org: &Org, before: Option<&String>) -> Value {
  let query = before.map(|id| format!("?before={id}"));
  let rest = format!("/activity{}", query.unwrap_or_default());
  org.team.owner.read(&org.route(&rest))
}

/// The ids of the entries on a page, in its order.
fn ids_on(page: &Value) -> Vec<String> {
  let entries = page["entries"].as_array();
  let entries = entries.expect("the entries are a list").iter();
  entries.map(|entry| id_in(entry).to_owned()).collect()
}
