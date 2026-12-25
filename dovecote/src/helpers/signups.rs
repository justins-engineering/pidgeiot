//! New-account alerts: the rows Kratos's registration hook leaves and the digest the cron mails
//! from them. A row lives only until its digest is sent.

use std::sync::atomic::{AtomicBool, Ordering};

use capsules::signups::{SIGNUP_DIGEST_LIST_CAP, format_signup_digest, signup_flag};
use tokio_postgres::{Client, types::Type};
use uuid::Uuid;
use worker::{Env, Error, Result, console_error};

use super::alerts::send_text_email;
use super::hyperdrive::get_db_client;
use super::missing_schema_objects;
use super::ops_probe::ops_alert_email;

/// Set once this isolate has found `signup_events`.
static TABLE_READY: AtomicBool = AtomicBool::new(false);

/// Ensures `signup_events` once per isolate, logging it if missing:
/// `infra/migrations/2026-12-25-signup-events.sql` should already have created it.
async fn ensure_signup_table(client: &Client) -> Result<()> {
  if TABLE_READY.load(Ordering::Relaxed) {
    return Ok(());
  }
  let missing = missing_schema_objects(client, &["signup_events"], &[]).await?;
  if missing.is_empty() {
    TABLE_READY.store(true, Ordering::Relaxed);
    return Ok(());
  }
  console_error!(
    "ensure_signup_table: creating missing {}",
    missing.join(", ")
  );
  client
    .batch_execute(
      "CREATE TABLE IF NOT EXISTS signup_events (
        seq BIGSERIAL PRIMARY KEY,
        identity_id UUID NOT NULL UNIQUE,
        email TEXT NOT NULL,
        flag SMALLINT NOT NULL DEFAULT 0,
        at TIMESTAMPTZ NOT NULL DEFAULT now()
      );",
    )
    .await
    .map_err(|e| {
      console_error!("ensure_signup_table failed: {e}");
      Error::RustError("Internal Server Error".into())
    })?;
  TABLE_READY.store(true, Ordering::Relaxed);
  Ok(())
}

/// Queues a new account for the next digest. Kratos retries a hook, so a second row for the same
/// identity is dropped.
pub async fn record_signup(client: &Client, identity_id: Uuid, email: &str) -> Result<()> {
  ensure_signup_table(client).await?;
  let flag = signup_flag(email).map_or(0, |f| f.rank());
  client
    .query_typed(
      "INSERT INTO signup_events (identity_id, email, flag) VALUES ($1, $2, $3)
       ON CONFLICT (identity_id) DO NOTHING;",
      &[
        (&identity_id, Type::UUID),
        (&email, Type::TEXT),
        (&flag, Type::INT2),
      ],
    )
    .await
    .map_err(|e| {
      console_error!("Signup insert failed: {e}");
      Error::RustError("Internal Server Error".into())
    })?;
  Ok(())
}

/// Mails ops the accounts registered since the last digest, then deletes their rows. One email
/// per run however many signed up. A failed send keeps the rows for the next run.
///
/// Does nothing where `OPS_ALERT_EMAIL` is unset, like the Kratos probe.
pub async fn send_signup_digest(env: &Env) -> Result<()> {
  let Some(recipient) = ops_alert_email(env) else {
    return Ok(());
  };
  let client = get_db_client(env).await?;
  ensure_signup_table(&client).await?;

  // `now()` keeps the read out of Hyperdrive's query cache, which would mail a digest twice.
  let rows = client
    .query_typed(
      "SELECT email, count(*) OVER () AS total,
              count(*) FILTER (WHERE flag > 0) OVER () AS flagged,
              max(seq) OVER () AS last, now() AS read_at
       FROM signup_events ORDER BY flag DESC, seq LIMIT $1;",
      &[(&(SIGNUP_DIGEST_LIST_CAP as i64), Type::INT8)],
    )
    .await
    .map_err(|e| Error::RustError(format!("signup digest read: {e}")))?;
  let Some(first) = rows.first() else {
    return Ok(());
  };
  let total: i64 = first.get("total");
  let flagged: i64 = first.get("flagged");
  let last: i64 = first.get("last");
  let emails: Vec<String> = rows.iter().map(|row| row.get("email")).collect();

  let (subject, text) = format_signup_digest(&emails, total as usize, flagged as usize);
  send_text_email(env, &recipient, &subject, &text).await?;

  client
    .query_typed(
      "DELETE FROM signup_events WHERE seq <= $1;",
      &[(&last, Type::INT8)],
    )
    .await
    .map_err(|e| Error::RustError(format!("signup digest delete: {e}")))?;
  Ok(())
}
