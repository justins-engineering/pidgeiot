//! An organization's activity record, as its owner reads it.

use serde_json::Value;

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
}
