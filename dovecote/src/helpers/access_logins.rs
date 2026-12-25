//! Cloudflare Access login alerts: the cron reads Access's authentication log and mails ops
//! every login it has not mailed before. Access guards the Kratos admin console, where one
//! login can read or take over every account.

use std::sync::atomic::{AtomicBool, Ordering};

use capsules::access_logins::{AccessLogin, format_access_login_email};
use serde::Deserialize;
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};
use tokio_postgres::{Client, types::Type};
use worker::{Env, Error, Fetch, Method, Request, RequestInit, Result, console_error};

use super::alerts::send_text_email;
use super::hyperdrive::get_db_client;
use super::missing_schema_objects;
use super::ops_probe::ops_alert_email;
use super::rule_namespace::CF_API_BASE;

/// Var naming the Cloudflare account whose Access log is read. Unset turns the alert off.
const ACCOUNT_VAR: &str = "ACCESS_LOG_ACCOUNT_ID";

/// Secret holding an API token with the account permission "Access: Audit Logs Read".
const TOKEN_SECRET: &str = "CF_ACCESS_LOG_TOKEN";

/// How far back each run reads. Three runs wide, so a missed run or a late log record still
/// gets mailed.
const LOOKBACK: Duration = Duration::minutes(15);

const PATH: &str = "/access/logs/access_requests?direction=desc&limit=100&since=";

/// Records one read returns at most, the `limit` in [`PATH`].
const PAGE_LIMIT: usize = 100;

const CUT_SHORT: &str = "\nThe log returned its limit of 100 records, so older logins from the \
last 15 minutes may be missing here. Read the Access log in Cloudflare Zero Trust.\n";

/// Key in `access_logins_seen` recording that ops was told the log cannot be read.
const READ_FAILED_KEY: &str = "read failed";
const READ_FAILED_SUBJECT: &str = "[OPS] Admin login alerts are not working";
const READ_FAILED_TEXT: &str = "PidgeIoT could not read Cloudflare's Access log, so logins to the \
admin console are not being reported.\n\nCheck the CF_ACCESS_LOG_TOKEN secret and the \
ACCESS_LOG_ACCOUNT_ID var. The Worker's log has the error.\n\nThis notice repeats once a day \
while the read keeps failing.\n";

#[derive(Deserialize)]
struct AccessLogPage {
  result: Vec<AccessLogin>,
}

/// Set once this isolate has found `access_logins_seen`.
static TABLE_READY: AtomicBool = AtomicBool::new(false);

/// Ensures `access_logins_seen` once per isolate, logging it if missing:
/// `infra/migrations/2026-12-25-access-logins-seen.sql` should already have created it.
async fn ensure_seen_table(client: &Client) -> Result<()> {
  if TABLE_READY.load(Ordering::Relaxed) {
    return Ok(());
  }
  let missing = missing_schema_objects(client, &["access_logins_seen"], &[]).await?;
  if missing.is_empty() {
    TABLE_READY.store(true, Ordering::Relaxed);
    return Ok(());
  }
  console_error!("ensure_seen_table: creating missing {}", missing.join(", "));
  client
    .batch_execute(
      "CREATE TABLE IF NOT EXISTS access_logins_seen (
        key TEXT PRIMARY KEY,
        at TIMESTAMPTZ NOT NULL DEFAULT now()
      );",
    )
    .await
    .map_err(|e| {
      console_error!("ensure_seen_table failed: {e}");
      Error::RustError("Internal Server Error".into())
    })?;
  TABLE_READY.store(true, Ordering::Relaxed);
  Ok(())
}

/// Reads the Access log records newer than `since`.
async fn fetch_logins(account: &str, token: &str, since: &str) -> Result<Vec<AccessLogin>> {
  let url = [CF_API_BASE, account, PATH, since].concat();
  let bearer = ["Bearer ", token].concat();
  let mut init = RequestInit::default();
  init.with_method(Method::Get);
  init.headers.set("Authorization", &bearer)?;
  let request = Request::new_with_init(&url, &init)?;
  let mut resp = Fetch::Request(request).send().await?;
  let status = resp.status_code();
  if status != 200 {
    return Err(Error::RustError(format!("Access log read: HTTP {status}")));
  }
  let page: AccessLogPage = resp.json().await?;
  Ok(page.result)
}

/// Tells ops, at most once a day, that the Access log cannot be read. A dead token would
/// otherwise end these alerts without a sign.
async fn report_read_failure(env: &Env, recipient: &str) -> Result<()> {
  let client = get_db_client(env).await?;
  ensure_seen_table(&client).await?;
  let rows = client
    .query_typed(
      "INSERT INTO access_logins_seen (key) VALUES ($1)
       ON CONFLICT (key) DO UPDATE SET at = now()
         WHERE access_logins_seen.at < now() - interval '1 day'
       RETURNING key;",
      &[(&READ_FAILED_KEY, Type::TEXT)],
    )
    .await
    .map_err(|e| Error::RustError(format!("Access log failure claim: {e}")))?;
  if rows.is_empty() {
    return Ok(());
  }
  send_text_email(env, recipient, READ_FAILED_SUBJECT, READ_FAILED_TEXT).await
}

/// Mails ops the Access logins of the last [`LOOKBACK`] that no earlier run mailed, allowed or
/// blocked, as one email. A read that fails is mailed too, once a day.
///
/// Does nothing where `OPS_ALERT_EMAIL`, the account var or the token secret is unset.
pub async fn report_access_logins(env: &Env) -> Result<()> {
  let Some(recipient) = ops_alert_email(env) else {
    return Ok(());
  };
  let account = env
    .var(ACCOUNT_VAR)
    .map(|v| v.to_string())
    .unwrap_or_default();
  let Ok(token) = env.secret(TOKEN_SECRET) else {
    return Ok(());
  };
  if account.trim().is_empty() {
    return Ok(());
  }

  let since = (OffsetDateTime::now_utc() - LOOKBACK)
    .replace_nanosecond(0)
    .unwrap_or(OffsetDateTime::UNIX_EPOCH)
    .format(&Rfc3339)
    .map_err(|e| Error::RustError(format!("Access log since: {e}")))?;
  let logins = match fetch_logins(&account, &token.to_string(), &since).await {
    Ok(logins) => logins,
    Err(e) => {
      if let Err(notice) = report_read_failure(env, &recipient).await {
        console_error!("Access log failure notice failed: {notice}");
      }
      return Err(e);
    }
  };
  if logins.is_empty() {
    return Ok(());
  }
  let cut_short = logins.len() >= PAGE_LIMIT;

  let client = get_db_client(env).await?;
  ensure_seen_table(&client).await?;

  // One statement decides which logins are new, so two overlapping runs cannot both mail one.
  let keys: Vec<String> = logins.iter().map(AccessLogin::key).collect();
  let rows = client
    .query_typed(
      "INSERT INTO access_logins_seen (key) SELECT DISTINCT unnest($1::text[])
       ON CONFLICT (key) DO NOTHING RETURNING key;",
      &[(&keys, Type::TEXT_ARRAY)],
    )
    .await
    .map_err(|e| Error::RustError(format!("Access login claim: {e}")))?;
  let fresh_keys: Vec<String> = rows.iter().map(|row| row.get("key")).collect();
  if fresh_keys.is_empty() {
    return Ok(());
  }
  let fresh: Vec<AccessLogin> = logins
    .into_iter()
    .filter(|login| fresh_keys.contains(&login.key()))
    .collect();

  let (subject, mut text) = format_access_login_email(&fresh);
  if cut_short {
    text.push_str(CUT_SHORT);
  }
  if let Err(e) = send_text_email(env, &recipient, &subject, &text).await {
    // Forget the claim so the next run mails these again.
    if let Err(unclaim) = client
      .query_typed(
        "DELETE FROM access_logins_seen WHERE key = ANY($1);",
        &[(&fresh_keys, Type::TEXT_ARRAY)],
      )
      .await
    {
      console_error!("Access login unclaim failed: {unclaim}");
    }
    return Err(e);
  }

  // A key older than the lookback can never be read again.
  if let Err(e) = client
    .batch_execute("DELETE FROM access_logins_seen WHERE at < now() - interval '1 day';")
    .await
  {
    console_error!("Access login sweep failed: {e}");
  }
  Ok(())
}
