//! An organization's activity record, as its owner reads it.

use serde_json::Value;

use crate::db::db;
use crate::orgs::Org;
use crate::timing::wait_until;

impl Org<'_> {
  /// The first page of this organization's record: its newest entries, the newest first.
  pub fn activity(&self) -> Vec<Value> {
    let page = self.team.owner.read(&self.route("/activity"));
    let entries = page["entries"].as_array();
    entries.expect("the entries are a list").clone()
  }

  /// The id of the newest entry, to tell a test's own changes from those that made its
  /// organization. A record may be empty.
  pub fn newest_entry(&self) -> Option<String> {
    self.activity().first().map(|entry| {
      let id = entry["id"].as_str().expect("an entry has an id");
      id.to_owned()
    })
  }

  /// The entries after a noted one, the newest first, once there are this many and each says how
  /// its change ended: that is written after the answer has gone out. There may be more of them.
  ///
  /// It reads one page, so a test makes fewer changes than a page holds.
  pub fn entries_after(&self, noted: Option<&str>, count: usize) -> Vec<Value> {
    let after = || {
      let mut entries = self.activity();
      if let Some(noted) = noted {
        let place = entries.iter().position(|entry| entry["id"] == noted);
        entries.truncate(place.expect("the noted entry is on the first page"));
      }
      entries
    };
    wait_until(&format!("{count} new entries, each settled"), || {
      let entries = after();
      entries.len() >= count
        && entries
          .iter()
          .all(|entry| entry["went_through"].is_boolean())
    });
    after()
  }

  /// Writes an entry of the owner's for each of these ages, such as `40 minutes`, and returns their
  /// ids in the same order. Entries of one age have exactly the same time.
  pub fn write_entries(&self, ages: &[String]) -> Vec<String> {
    let owner = &self.team.owner;
    let account = self.team.user_id(owner);
    let mut db = db();
    // Within one transaction `now()` stands still.
    let mut all = db.transaction().expect("a transaction begins");
    let ids = ages.iter().map(|age| {
      let written = all.query_one(
        "INSERT INTO organization_activity
           (org_id, at, user_id, email, action, subject, went_through)
         VALUES ($1::text::uuid, now() - $2::text::interval, $3::text::uuid, $4,
           'pigeon_deleted', 'Porch light', true)
         RETURNING id::text",
        &[&self.id, age, &account, &owner.email],
      );
      written.expect("an entry can be written").get(0)
    });
    let ids = ids.collect();
    all.commit().expect("the entries are kept");
    ids
  }
}

/// Moves entries to this long before now, such as `6 days`.
pub fn age_entries(ids: &[&str], age: &str) {
  let moved = db().execute(
    "UPDATE organization_activity SET at = now() - $2::text::interval WHERE id::text = ANY($1)",
    &[&ids, &age],
  );
  let moved = moved.expect("an entry can be aged");
  assert_eq!(moved, ids.len() as u64, "each entry is aged");
}

/// The ids of every stored entry of an organization, the newest first.
pub fn stored_entries(org: &str) -> Vec<String> {
  let rows = db().query(
    "SELECT id::text FROM organization_activity WHERE org_id = $1::text::uuid ORDER BY at DESC",
    &[&org],
  );
  let rows = rows.expect("the entries can be read");
  rows.iter().map(|row| row.get(0)).collect()
}
