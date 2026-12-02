//! A note this browser keeps after Stripe sends it back from a paid checkout, so neither the
//! organization page nor the pricing page offers Upgrade again while the webhook that writes
//! the plan is still on its way. The backend refuses a second subscription either way; this
//! keeps the page from inviting the press. Another browser has no note, and the backend's
//! answer is what it reads.

use crate::local_storage;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

// Namespaced and versioned like every other client-only key (see local_storage.rs).
const PAYMENT_NOTE_KEY: &str = "pidgeiot.payment_note.v1";

/// Stripe retries a failed webhook for days, but a plan that has not shown after a day needs a
/// person, and the page says so long before that.
const MAX_AGE_SECONDS: i64 = 24 * 60 * 60;

#[derive(Serialize, Deserialize)]
struct PaymentNote {
  org_id: Uuid,
  saved_at: i64,
}

/// Records a return from a paid checkout for `org_id`. Storage that cannot be written leaves
/// the page as it was before the note existed.
pub fn record(org_id: Uuid) {
  local_storage::save(
    PAYMENT_NOTE_KEY,
    &PaymentNote {
      org_id,
      saved_at: OffsetDateTime::now_utc().unix_timestamp(),
    },
  );
}

/// Whether this browser paid for `org_id` within the last day.
pub fn pending_for(org_id: Uuid) -> bool {
  local_storage::load::<PaymentNote>(PAYMENT_NOTE_KEY).is_some_and(|note| {
    note.org_id == org_id && is_fresh(note.saved_at, OffsetDateTime::now_utc().unix_timestamp())
  })
}

/// Drops the note once the plan shows.
pub fn clear() {
  local_storage::remove(PAYMENT_NOTE_KEY);
}

/// A negative age is a clock that moved backwards: unusable, not arbitrarily fresh.
fn is_fresh(saved_at: i64, now: i64) -> bool {
  (0..=MAX_AGE_SECONDS).contains(&(now - saved_at))
}

#[cfg(test)]
mod tests {
  use super::is_fresh;

  #[test]
  fn note_expires_after_24h() {
    let saved = 1_796_246_653;
    assert!(is_fresh(saved, saved));
    assert!(is_fresh(saved, saved + 24 * 60 * 60));
    assert!(!is_fresh(saved, saved + 24 * 60 * 60 + 1));
    assert!(!is_fresh(saved, saved - 1), "a clock that moved backwards");
  }
}
