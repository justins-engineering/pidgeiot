//! New-account alerts: the rows Kratos's registration hook leaves and the digest the cron mails
//! from them. A row lives only until a digest has named it.

use std::sync::atomic::{AtomicBool, Ordering};

use capsules::signups::{NewAccount, SIGNUP_DIGEST_LIST_CAP, SignupFlag, format_signup_digest};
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
        flag TEXT,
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

/// Queues a new account for the next digest, without its address. Kratos retries a hook, so a
/// second row for the same identity is dropped.
pub async fn record_signup(
  client: &Client,
  identity_id: Uuid,
  flag: Option<SignupFlag>,
) -> Result<()> {
  ensure_signup_table(client).await?;
  let flag = flag.map(SignupFlag::label);
  client
    .query_typed(
      "INSERT INTO signup_events (identity_id, flag) VALUES ($1, $2)
       ON CONFLICT (identity_id) DO NOTHING;",
      &[(&identity_id, Type::UUID), (&flag, Type::TEXT)],
    )
    .await
    .map_err(|e| {
      console_error!("Signup insert failed: {e}");
      Error::RustError("Internal Server Error".into())
    })?;
  Ok(())
}

/// The oldest accounts waiting for a digest and how many wait behind them.
struct SignupBatch {
  seqs: Vec<i64>,
  accounts: Vec<NewAccount>,
  queued: usize,
}

/// Reads the oldest [`SIGNUP_DIGEST_LIST_CAP`] waiting accounts. Oldest first, so a flood of
/// later signups cannot keep an earlier one from being mailed.
async fn read_signup_batch(client: &Client) -> Result<SignupBatch> {
  // `now()` keeps the read out of Hyperdrive's query cache, which would mail a digest twice.
  let rows = client
    .query_typed(
      "SELECT seq, identity_id, flag, count(*) OVER () AS total, now() AS read_at
       FROM signup_events ORDER BY seq LIMIT $1;",
      &[(&(SIGNUP_DIGEST_LIST_CAP as i64), Type::INT8)],
    )
    .await
    .map_err(|e| Error::RustError(format!("signup digest read: {e}")))?;
  let total: i64 = rows.first().map_or(0, |row| row.get("total"));
  Ok(SignupBatch {
    seqs: rows.iter().map(|row| row.get("seq")).collect(),
    accounts: rows
      .iter()
      .map(|row| NewAccount {
        identity_id: row.get("identity_id"),
        flag: row
          .get::<_, Option<&str>>("flag")
          .and_then(SignupFlag::from_label),
      })
      .collect(),
    queued: (total as usize).saturating_sub(rows.len()),
  })
}

/// Deletes exactly the rows a digest named, so one it did not name is never lost.
async fn delete_signups(client: &Client, seqs: &[i64]) -> Result<()> {
  client
    .query_typed(
      "DELETE FROM signup_events WHERE seq = ANY($1);",
      &[(&seqs, Type::INT8_ARRAY)],
    )
    .await
    .map_err(|e| Error::RustError(format!("signup digest delete: {e}")))?;
  Ok(())
}

/// Mails ops the oldest waiting accounts, then deletes their rows. One email per run. Accounts
/// past its cap wait for the next run, and a failed send keeps every row.
///
/// Does nothing where `OPS_ALERT_EMAIL` is unset, like the Kratos probe.
pub async fn send_signup_digest(env: &Env) -> Result<()> {
  let Some(recipient) = ops_alert_email(env) else {
    return Ok(());
  };
  let client = get_db_client(env).await?;
  ensure_signup_table(&client).await?;

  let batch = read_signup_batch(&client).await?;
  if batch.accounts.is_empty() {
    return Ok(());
  }
  let (subject, text) = format_signup_digest(&batch.accounts, batch.queued);
  send_text_email(env, &recipient, &subject, &text).await?;
  delete_signups(&client, &batch.seqs).await
}
