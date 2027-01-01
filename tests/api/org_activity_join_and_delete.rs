//! What an organization's activity record says of someone who joins, and an organization whose
//! deletion cannot be recorded.

use rstest::rstest;
use serde_json::Value;
use support::activity::stored_entries;
use support::flocks::{Caller, Team, shared_team};
use support::orgs::stored_org;
use support::{Timed, timed};

/// What else the entry says of the invitation is not in the document.
#[rstest]
fn an_accepted_invitation_has_no_id_in_the_record(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let member = &team.member;
  let invite = org.invite(&member.email, "viewer");
  let noted = org.newest_entry();

  let reply = member.accept(&invite.token);

  assert_eq!(reply.status, 201);
  let entries = org.entries_after(noted.as_deref(), 1);
  assert_eq!(entries.len(), 1, "one entry for the joining");
  let entry = &entries[0];
  assert_eq!(entry["user_id"], team.user_id(member), "who joined");
  assert_eq!(entry["went_through"], true, "they joined");
  // A field that is not there would read as null too.
  assert_eq!(entry.get("subject_id"), Some(&Value::Null));
}

/// The same request is taken afterwards, so the record alone was in its way.
#[rstest]
fn an_organization_is_not_deleted_when_its_deletion_cannot_be_recorded(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  org.invite("someone.new@example.com", "member");
  let delete = || org.send(Caller::Owner, "DELETE", "", None).status;

  let unrecorded = org.unrecorded();
  let before = (org.stored(), stored_entries(&org.id));
  assert_eq!(delete(), 503, "without a record");
  assert_eq!(stored_org(&org.id), Some(before.0), "its people and invite");
  assert_eq!(stored_entries(&org.id), before.1, "its record");

  drop(unrecorded);
  assert_eq!(delete(), 200, "with a record");
  assert_eq!(stored_org(&org.id), None, "it is gone");
}
