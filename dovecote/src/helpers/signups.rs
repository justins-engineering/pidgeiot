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

#[cfg(test)]
mod tests {
  const KRATOS_YML: &str = include_str!("../../../schemas/kratos/kratos.yml");

  /// Kratos runs one hook list per signup method and never merges them, so a list without the
  /// hook is a way to sign up unseen. It goes ahead of the hook that redirects.
  #[test]
  fn every_registration_hook_list_reports_the_signup_before_it_redirects() {
    let registration: Vec<&str> = KRATOS_YML
      .lines()
      .skip_while(|line| *line != "    registration:")
      .skip(1)
      .take_while(|line| line.starts_with("      ") || line.trim().is_empty())
      .map(str::trim)
      .collect();
    let lists: Vec<&[&str]> = registration
      .split(|line| *line == "hooks:")
      .skip(1)
      .collect();
    assert!(lists.len() >= 2);
    for list in lists {
      let reported = list
        .iter()
        .position(|line| ["- &signup_hook_entry", "- *signup_hook_entry"].contains(line))
        .expect("Failed to find the signup hook in a registration hook list");
      let redirect = list
        .iter()
        .position(|line| *line == "- hook: show_verification_ui");
      assert!(redirect.is_none_or(|redirect| reported < redirect));
    }
  }
}

/// `cargo test -p dovecote --target x86_64-unknown-linux-gnu -- --ignored signups`
#[cfg(all(test, not(target_arch = "wasm32")))]
mod pg {
  use super::*;
  use crate::helpers::rule_store::pg::{Scratch, run};

  async fn queued_ids(client: &Client) -> Vec<Uuid> {
    let rows = client
      .query("SELECT identity_id FROM signup_events ORDER BY seq", &[])
      .await
      .expect("rows");
    rows.iter().map(|row| row.get(0)).collect()
  }

  async fn queue(client: &Client, id: u128, flag: Option<SignupFlag>) {
    record_signup(client, Uuid::from_u128(id), flag)
      .await
      .expect("queued");
  }

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn a_retried_hook_queues_the_account_once_and_keeps_its_flag() {
    run(async {
      let db = Scratch::new("signup_once").await;
      let client = db.client().await;
      queue(&client, 1, Some(SignupFlag::OwnDomain)).await;
      queue(&client, 1, None).await;

      let batch = read_signup_batch(&client).await.expect("batch");
      let account = NewAccount {
        identity_id: Uuid::from_u128(1),
        flag: Some(SignupFlag::OwnDomain),
      };
      assert_eq!(batch.accounts, [account]);
      db.drop().await;
    });
  }

  // The padding a burst sends first must not push a later account out of every digest.
  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn an_account_past_the_cap_waits_for_the_next_digest() {
    run(async {
      let db = Scratch::new("signup_cap").await;
      let client = db.client().await;
      for id in 0..SIGNUP_DIGEST_LIST_CAP {
        queue(&client, id as u128, Some(SignupFlag::PlaceholderDomain)).await;
      }
      let last = Uuid::from_u128(u128::MAX);
      queue(&client, u128::MAX, None).await;

      let first = read_signup_batch(&client).await.expect("first batch");
      assert_eq!(first.accounts.len(), SIGNUP_DIGEST_LIST_CAP);
      assert_eq!(first.queued, 1);
      assert!(first.accounts.iter().all(|a| a.identity_id != last));
      delete_signups(&client, &first.seqs).await.expect("delete");

      let second = read_signup_batch(&client).await.expect("second batch");
      assert_eq!(second.accounts.len(), 1);
      assert_eq!(second.accounts[0].identity_id, last);
      assert_eq!(second.queued, 0);
      db.drop().await;
    });
  }

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn an_account_queued_while_a_digest_is_mailed_is_kept() {
    run(async {
      let db = Scratch::new("signup_race").await;
      let client = db.client().await;
      queue(&client, 1, None).await;
      let batch = read_signup_batch(&client).await.expect("batch");
      queue(&client, 2, None).await;

      delete_signups(&client, &batch.seqs).await.expect("delete");
      assert_eq!(queued_ids(&client).await, [Uuid::from_u128(2)]);
      db.drop().await;
    });
  }
}
