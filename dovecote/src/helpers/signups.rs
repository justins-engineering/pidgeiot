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
  const HOOK_BODY: &str = include_str!("../../../schemas/kratos/hooks/signup.jsonnet");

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

  /// Kratos ignores the hook's answer so an outage here blocks no signup, and so a wrong address
  /// or field name loses signups silently.
  #[test]
  fn the_signup_hook_posts_the_account_to_the_signup_route() {
    let entry: Vec<&str> = KRATOS_YML
      .lines()
      .map(str::trim)
      .skip_while(|line| *line != "- &signup_hook_entry")
      .take_while(|line| *line != "password:")
      .collect();
    for line in [
      "hook: web_hook",
      "url: http://host.docker.internal:8787/internal/signup",
      "method: POST",
      "body: file:///opt/kratos/hooks/signup.jsonnet",
      "ignore: true",
      "type: api_key",
      "name: X-Kratos-Hook-Secret",
      "in: header",
    ] {
      assert!(entry.contains(&line), "{line}");
    }
    let fields: Vec<&str> = HOOK_BODY.lines().map(str::trim).collect();
    assert!(fields.contains(&"identity_id: ctx.identity.id,"));
    assert!(fields.contains(&"email: ctx.identity.traits.email,"));
  }
}

/// `cargo test -p dovecote --target x86_64-unknown-linux-gnu -- --ignored signups`
#[cfg(all(test, not(target_arch = "wasm32")))]
mod pg {
  use super::*;
  use crate::helpers::rule_store::pg::{Scratch, run};

  /// What waits, read without the code under test.
  async fn queued(client: &Client) -> Vec<(Uuid, Option<String>)> {
    let rows = client
      .query(
        "SELECT identity_id, flag FROM signup_events ORDER BY seq",
        &[],
      )
      .await
      .expect("Failed to read signup_events");
    rows.iter().map(|row| (row.get(0), row.get(1))).collect()
  }

  /// Queues accounts `ids` in the order given, without the code under test.
  async fn queue(client: &Client, ids: &[u128]) {
    for id in ids {
      client
        .execute(
          "INSERT INTO signup_events (identity_id) VALUES ($1)",
          &[&Uuid::from_u128(*id)],
        )
        .await
        .expect("Failed to queue an account");
    }
  }

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn a_retried_hook_queues_the_account_once_and_keeps_its_flag() {
    run(async {
      let db = Scratch::new("signup_once").await;
      let client = db.client().await;
      let id = Uuid::from_u128(1);
      for flag in [Some(SignupFlag::OwnDomain), None] {
        record_signup(&client, id, flag)
          .await
          .expect("Failed to record a signup");
      }
      assert_eq!(queued(&client).await, [(id, Some("our own domain".into()))]);
      db.drop().await;
    });
  }

  // The padding a burst sends first must not push a later account out of every digest. The ids
  // fall as the queue grows, so only arrival order gives this answer.
  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn a_digest_names_the_forty_oldest_and_leaves_the_rest_waiting() {
    run(async {
      let db = Scratch::new("signup_cap").await;
      let client = db.client().await;
      let ids: Vec<u128> = (1..=41).rev().collect();
      queue(&client, &ids).await;
      client
        .execute(
          "UPDATE signup_events SET flag = 'our own domain' WHERE identity_id = $1",
          &[&Uuid::from_u128(41)],
        )
        .await
        .expect("Failed to flag an account");

      let first = read_signup_batch(&client).await.expect("first batch");
      let named: Vec<u128> = first
        .accounts
        .iter()
        .map(|account| account.identity_id.as_u128())
        .collect();
      assert_eq!(named, ids[..40]);
      assert_eq!(first.queued, 1);
      assert_eq!(first.accounts[0].flag, Some(SignupFlag::OwnDomain));
      assert_eq!(first.accounts[1].flag, None);

      delete_signups(&client, &first.seqs).await.expect("delete");
      assert_eq!(queued(&client).await, [(Uuid::from_u128(1), None)]);
      db.drop().await;
    });
  }

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn deleting_a_read_batch_keeps_an_account_queued_since() {
    run(async {
      let db = Scratch::new("signup_race").await;
      let client = db.client().await;
      queue(&client, &[1]).await;
      let batch = read_signup_batch(&client).await.expect("batch");
      queue(&client, &[2]).await;

      delete_signups(&client, &batch.seqs).await.expect("delete");
      assert_eq!(queued(&client).await, [(Uuid::from_u128(2), None)]);
      db.drop().await;
    });
  }
}
