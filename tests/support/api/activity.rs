//! An organization's activity record, as its owner reads it.

use postgres::Client;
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

impl Org<'_> {
  /// This organization's whole record as its owner reads it, page by page, the newest entry first.
  pub fn whole_record(&self) -> Vec<Value> {
    let mut entries = Vec::new();
    let mut route = self.route("/activity");
    loop {
      let page = self.team.owner.read(&route);
      let shown = page["entries"].as_array();
      entries.extend(shown.expect("the entries are a list").iter().cloned());
      let stored = stored_entries(&self.id).len();
      assert!(entries.len() <= stored, "an entry is shown twice");
      if page["more"] == false {
        return entries;
      }
      let last = entries.last().and_then(|entry| entry["id"].as_str());
      let last = last.expect("more entries follow the last one shown");
      route = self.route(&format!("/activity?before={last}"));
    }
  }

  /// The entries after a noted one as `entries_after` gives them, for a test that makes more
  /// changes than one page holds.
  pub fn all_entries_after(&self, noted: Option<&str>, count: usize) -> Vec<Value> {
    let after = || {
      let mut entries = self.whole_record();
      if let Some(noted) = noted {
        let place = entries.iter().position(|entry| entry["id"] == noted);
        entries.truncate(place.expect("the noted entry is in the record"));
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
}

/// The text in every stored entry of an organization: what each names, says more of it, and the
/// address of who asked.
pub fn stored_texts(org: &str) -> String {
  let row = db().query_one(
    "SELECT coalesce(
       string_agg(concat_ws(E'\n', subject_id, subject, detail, email), E'\n'), ''
     )
     FROM organization_activity WHERE org_id = $1::text::uuid",
    &[&org],
  );
  row.expect("the entries can be read").get(0)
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

/// Keeps the entries of one organization from being saved, until it is dropped.
pub struct Unrecorded {
  /// Opened beforehand, because opening one can fail the test and a drop must not.
  db: Client,
  /// The name of the constraint that refuses the entries.
  constraint: String,
}

impl Org<'_> {
  /// Waits until every stored entry of this organization says how its change ended. One whose
  /// change was answered with a 5xx never does.
  pub fn settle(&self) {
    wait_until("every entry is settled", || {
      let open = db().query_one(
        "SELECT count(*) FROM organization_activity
         WHERE org_id = $1::text::uuid AND went_through IS NULL",
        &[&self.id],
      );
      open.expect("the entries can be counted").get::<_, i64>(0) == 0
    });
  }

  /// Keeps entries of this organization, and of no other, from being saved. An entry already there
  /// could not be written to either, so those are settled first.
  pub fn unrecorded(&self) -> Unrecorded {
    self.settle();
    let constraint = format!("no_entries_of_{}", self.id.replace('-', "_"));
    let mut db = db();
    // Such a statement takes no parameters. Without a look at the stored rows it locks the table
    // for a moment only.
    let refuse = format!(
      "ALTER TABLE organization_activity
       ADD CONSTRAINT {constraint} CHECK (org_id <> '{}') NOT VALID",
      self.id
    );
    let refused = db.batch_execute(&refuse);
    refused.expect("the entries of an organization can be refused");
    Unrecorded { db, constraint }
  }
}

impl Drop for Unrecorded {
  fn drop(&mut self) {
    let allow = format!(
      "ALTER TABLE organization_activity DROP CONSTRAINT {}",
      self.constraint
    );
    // A second panic while a failed test unwinds would end the whole run, so this only prints.
    if let Err(error) = self.db.batch_execute(&allow) {
      eprintln!("an organization's entries are still refused: {error}");
    }
  }
}
