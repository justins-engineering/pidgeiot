//! An organization's activity record as `GET /orgs/:org_id/activity` answers it.

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

/// One change someone made, or tried to make.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct ActivityEntry {
  pub id: Uuid,
  #[serde(with = "time::serde::rfc3339")]
  pub at: OffsetDateTime,
  pub user_id: Uuid,
  /// The person's address when they did it; `None` once their account is deleted.
  pub email: Option<String>,
  /// What was done, as [`activity_label`] knows it.
  pub action: String,
  /// The id of what it was done to; `None` for a thing the change itself made, and for an
  /// accepted invitation.
  pub subject_id: Option<String>,
  /// Its name at the time.
  pub subject: Option<String>,
  pub detail: Option<String>,
  /// `None` while the change runs, and for good when the backend could not say how it ended.
  pub went_through: Option<bool>,
}

/// Newest first; `more` when older entries follow the last one here.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct ActivityPage {
  pub entries: Vec<ActivityEntry>,
  pub more: bool,
}

/// An entry's action in words; `None` for one newer than this build.
pub fn activity_label(action: &str) -> Option<&'static str> {
  Some(match action {
    "pigeon_registered" => "Registered a pigeon",
    "pigeon_updated" => "Edited a pigeon's details",
    "pigeon_deleted" => "Deleted a pigeon",
    "pigeon_moved" => "Moved a pigeon to another flock",
    "pigeon_suspension" => "Suspended or resumed a pigeon",
    "pigeon_config" => "Changed a pigeon's config",
    "pigeon_shared" => "Shared a pigeon",
    "pigeon_forwarding" => "Changed where a pigeon's telemetry goes",
    "pigeon_shell" => "Ran a remote shell command",
    "pigeon_credentials" => "Renewed a pigeon's credentials",
    "log_dictionary" => "Changed a pigeon's log dictionary",
    "alert_created" => "Added an alert",
    "alert_updated" => "Changed an alert",
    "alert_deleted" => "Deleted an alert",
    "flock_transferred" => "Moved a flock into the organization",
    "flock_config" => "Changed a flock's config",
    "flock_deleted" => "Deleted a flock",
    "firmware_uploaded" => "Uploaded firmware",
    "firmware_bound" => "Bound firmware to one pigeon",
    "firmware_released" => "Released or withdrew firmware",
    "firmware_deleted" => "Deleted firmware",
    "rule_created" => "Added a rule",
    "rule_updated" => "Changed a rule",
    "rule_saved" => "Saved a new version of a rule",
    "rule_deployed" => "Deployed a rule",
    "rule_deleted" => "Deleted a rule",
    "dashboard_created" => "Added a dashboard",
    "dashboard_updated" => "Changed a dashboard",
    "dashboard_deleted" => "Deleted a dashboard",
    "organization_updated" => "Changed the organization's settings",
    "organization_deleted" => "Tried to delete the organization",
    "member_role" => "Changed a member's role",
    "member_removed" => "Removed a member",
    "invite_created" => "Invited someone",
    "invite_revoked" => "Revoked an invitation",
    "invite_accepted" => "Joined the organization",
    "billing_details" => "Changed the business details",
    "billing_checkout" => "Started a checkout",
    "billing_plan" => "Changed the plan",
    _ => return None,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_deletion_reads_differently_from_an_edit() {
    for (deleted, edited) in [
      ("pigeon_deleted", "pigeon_updated"),
      ("alert_deleted", "alert_updated"),
      ("flock_deleted", "flock_config"),
      ("dashboard_deleted", "dashboard_updated"),
      ("organization_deleted", "organization_updated"),
      ("member_removed", "member_role"),
    ] {
      assert_ne!(activity_label(deleted), activity_label(edited), "{deleted}");
    }
  }
}
