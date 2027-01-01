//! What was asked for and not done: a refused attempt in an organization's activity record, and a
//! flock with pigeons in it while no entry can be saved.

use rstest::rstest;
use serde_json::json;
use support::firmware::new_pigeon_for;
use support::flocks::{Team, shared_team, stored_flock};
use support::pigeons::{Kept, NOWHERE};
use support::{Timed, timed};

#[rstest]
fn what_was_refused_is_in_the_record_all_the_same(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org();
  let (owner, member) = (&team.owner, &team.member);
  let pigeon = new_pigeon_for(owner, &org.new_flock("Porch lights"), "Alder", None);
  let theirs = team.stranger.new_flock("Orangery lights");
  let noted = org.newest_entry();
  let before = (
    Kept::of(owner, &pigeon),
    org.stored(),
    stored_flock(&theirs),
  );

  let deleted = member.send("DELETE", &pigeon.route(""), None);
  // A NUL would not do: the document also says that nothing is stored of a request with one.
  let invited = owner.ask_to_invite(&org.id, "someone\nnew@example.com", "member");
  let transferred = owner.transfer(&theirs, &org.id);

  let statuses = [deleted, invited, transferred].map(|reply| reply.status);
  assert_eq!(statuses, [403, 400, 403]);
  let changed = before.0.changed(&Kept::of(owner, &pigeon));
  assert_eq!(changed, None, "what changed of the pigeon");
  assert_eq!(org.stored(), before.1, "the people and the invites");
  assert_eq!(stored_flock(&theirs), before.2, "the stranger's flock");

  let entries = org.entries_after(noted.as_deref(), 3);
  let [transfer, invite, deletion] = &entries[..] else {
    panic!("{} entries for three attempts", entries.len());
  };
  for (entry, who) in [(deletion, member), (invite, owner), (transfer, owner)] {
    assert_eq!(entry["user_id"], team.user_id(who), "who asked");
    assert_eq!(entry["email"], who.email, "their address");
    assert_eq!(entry["went_through"], false, "it was refused");
  }
  assert_eq!(deletion["action"], "pigeon_deleted");
  assert_eq!(deletion["subject_id"], pigeon.id);
  // A personal flock is its owner's alone, its name too.
  let told = json!(entries).to_string().contains("Orangery");
  assert!(!told, "the name of the stranger's flock is told");
}

/// Nothing is ever sent to the forwarding address: Birch, which has it, reports nothing.
#[rstest]
fn a_flock_with_pigeons_stays_as_it_is_when_nothing_can_be_recorded(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let owner = &team.owner;
  let flock = org.new_flock("Porch lights");
  let [alder, birch] = ["Alder", "Birch"].map(|name| new_pigeon_for(owner, &flock, name, None));
  let forward = |endpoint| {
    let body = json!({ "telemetry_endpoint": endpoint });
    let route = birch.route("/telemetry-endpoint");
    owner.send("PUT", &route, Some(&body)).status
  };
  let configure = || {
    let body = json!({ "target_config": { "lamp_level": 80 }, "config_version": 0 });
    owner.put_flock_config(&flock, &body).status
  };
  let delete = || {
    let route = format!("/flocks/{flock}");
    owner.send("DELETE", &route, None).status
  };
  assert_eq!(forward(json!({ "url": NOWHERE })), 200);
  let kept = || [&alder, &birch].map(|pigeon| Kept::of(owner, pigeon));
  let before = (kept(), stored_flock(&flock));

  let unrecorded = org.unrecorded();
  let refused = [configure(), delete(), forward(json!(null))];
  assert_eq!(refused, [503; 3], "a config, the flock's end, no address");
  for (before, after) in before.0.iter().zip(&kept()) {
    assert_eq!(before.changed(after), None, "what changed of a pigeon");
  }
  assert_eq!(stored_flock(&flock), before.1, "the flock");
  // What a device does is not recorded, so nothing is in its way.
  let reading = json!({ "temp_c": "20.5" });
  let reported = alder.send("POST", "/telemetry", Some(&reading));
  assert_eq!(reported.status, 202, "a device's report");

  drop(unrecorded);
  let taken = [configure(), forward(json!(null))];
  assert_eq!(taken, [200; 2], "a config and no address, with a record");
  assert_eq!(delete(), 409, "the end of a flock with pigeons in it");
  let listed = owner.listed(&flock).expect("the flock is still there");
  let mut both = [&alder.id, &birch.id];
  both.sort();
  assert_eq!(listed["pigeon_ids"], json!(both), "its pigeons");
}
