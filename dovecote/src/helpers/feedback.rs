use std::sync::atomic::{AtomicBool, Ordering};

use tokio_postgres::{Client, types::Type};
use worker::{Env, Error, Result, console_error, console_log};

use super::alerts::send_text_email;
use super::hyperdrive::get_db_client;
use super::missing_schema_objects;
use super::ops_probe::ops_alert_email;

/// Feedback posts mailed to ops in one clock hour, whoever sent them.
const FEEDBACK_PER_HOUR: i32 = 30;

const FULL_SUBJECT: &str = "[OPS] Feedback is paused until the next hour";
const FULL_TEXT: &str = "PidgeIoT mailed 30 feedback posts this hour, which is the most it sends \
in one. Until the next hour starts, further posts are refused and are not kept, and the form \
asks the sender to try again later.\n\nTo find where the posts came from, search the dovecote \
Worker's logs for \"feedback:\" within 7 days.\n\nThis notice is sent once for each hour that \
fills up.\n";

/// Set once this isolate has found `feedback_hours`.
static TABLE_READY: AtomicBool = AtomicBool::new(false);

/// Ensures `feedback_hours` once per isolate, logging it if missing:
/// `infra/migrations/2026-12-27-feedback-hours.sql` should already have created it.
async fn ensure_feedback_table(client: &Client) -> Result<()> {
  if TABLE_READY.load(Ordering::Relaxed) {
    return Ok(());
  }
  let missing = missing_schema_objects(client, &["feedback_hours"], &[]).await?;
  if missing.is_empty() {
    TABLE_READY.store(true, Ordering::Relaxed);
    return Ok(());
  }
  console_error!(
    "ensure_feedback_table: creating missing {}",
    missing.join(", ")
  );
  client
    .batch_execute(
      "CREATE TABLE IF NOT EXISTS feedback_hours (
        hour TIMESTAMPTZ PRIMARY KEY,
        posts INTEGER NOT NULL
      );",
    )
    .await
    .map_err(|e| Error::RustError(format!("ensure_feedback_table: {e}")))?;
  TABLE_READY.store(true, Ordering::Relaxed);
  Ok(())
}

/// What the hourly cap makes of one post.
#[derive(Debug, PartialEq)]
enum Slot {
  Free,
  /// The first post past the cap, which is the one that tells ops.
  JustFull,
  Full,
}

/// Counts one post against this hour. The count stops one past the cap, so a flood writes
/// nothing more and exactly one post is [`Slot::JustFull`].
async fn take_slot(client: &Client) -> Result<Slot> {
  let rows = client
    .query_typed(
      "INSERT INTO feedback_hours AS f (hour, posts) VALUES (date_trunc('hour', now()), 1)
       ON CONFLICT (hour) DO UPDATE SET posts = f.posts + 1 WHERE f.posts <= $1
       RETURNING f.posts;",
      &[(&FEEDBACK_PER_HOUR, Type::INT4)],
    )
    .await
    .map_err(|e| Error::RustError(format!("feedback count: {e}")))?;
  let Some(row) = rows.first() else {
    return Ok(Slot::Full);
  };
  if row.get::<_, i32>("posts") <= FEEDBACK_PER_HOUR {
    return Ok(Slot::Free);
  }
  Ok(Slot::JustFull)
}

/// Steps the count back to the cap, so the next refused post sends the notice again.
async fn release_notice(client: &Client) -> Result<()> {
  client
    .query_typed(
      "UPDATE feedback_hours SET posts = $1
       WHERE hour = date_trunc('hour', now()) AND posts > $1;",
      &[(&FEEDBACK_PER_HOUR, Type::INT4)],
    )
    .await
    .map_err(|e| Error::RustError(format!("feedback notice release: {e}")))?;
  Ok(())
}

/// Whether this hour has already mailed ops all the feedback it may. Tells ops once an hour
/// when it has.
///
/// Counts nothing where `OPS_ALERT_EMAIL` is unset, since no feedback is mailed there.
pub async fn feedback_full(env: &Env) -> Result<bool> {
  let Some(recipient) = ops_alert_email(env) else {
    return Ok(false);
  };
  let client = get_db_client(env).await?;
  ensure_feedback_table(&client).await?;
  let slot = take_slot(&client).await?;
  if slot == Slot::JustFull
    && let Err(e) = send_text_email(env, &recipient, FULL_SUBJECT, FULL_TEXT).await
  {
    console_error!("feedback: cap notice failed: {e}");
    if let Err(e) = release_notice(&client).await {
      console_error!("{e}");
    }
  }
  Ok(slot != Slot::Free)
}

/// Best-effort delivery of one formatted feedback email -- subject/body
/// come from `capsules::format_feedback_email`. Reuses the existing
/// notification plumbing rather than adding a new provider or secret:
/// recipient is the `OPS_ALERT_EMAIL` var (`ops_probe::ops_alert_email` --
/// production-only by design, one knob), transport is `send_text_email`
/// (the `EMAIL` binding). Staging/dev degrade to a logged no-op, and even
/// in production a send failure is fire-and-log -- the submitter's
/// 202 never depends on delivery, matching every other notification path
/// in this codebase.
pub async fn send_feedback_email(env: &Env, subject: &str, text: &str) {
  let Some(recipient) = ops_alert_email(env) else {
    // Confirms a dev/staging submission reached this point without
    // retaining it: `subject` is just `format_feedback_email`'s category
    // label (safe to log in full), but `text` is the full body -- resolved
    // user id, email, and free-text message -- so only its byte count is
    // logged, not its content.
    console_log!(
      "feedback: OPS_ALERT_EMAIL not configured -- logging instead of sending (subject: {subject}, body: {} bytes)",
      text.len()
    );
    return;
  };

  if let Err(e) = send_text_email(env, &recipient, subject, text).await {
    console_error!("feedback: email send failed: {e}");
  }
}

/// `cargo test -p dovecote --target x86_64-unknown-linux-gnu -- --ignored feedback`
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../tests/helpers/feedback_test.rs"]
mod tests;
