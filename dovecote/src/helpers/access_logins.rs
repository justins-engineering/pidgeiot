//! Cloudflare Access login alerts: the cron reads Access's authentication log and mails ops
//! every login it has not mailed before. Access guards the Kratos admin console, where one
//! login can read or take over every account.

use std::collections::HashSet;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};

use capsules::access_logins::{AccessLogin, format_access_login_email};
use futures::future::{Either, select};
use serde::Deserialize;
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime, UtcOffset};
use tokio_postgres::{Client, types::Type};
use worker::{
  AbortController, Delay, Env, Error, Fetch, Method, Request, RequestInit, Result, console_error,
};

use super::alerts::send_text_email;
use super::hyperdrive::get_db_client;
use super::missing_schema_objects;
use super::ops_probe::ops_alert_email;
use super::rule_namespace::{CF_API_BASE, CF_CALL_TIMEOUT};

/// Var naming the Cloudflare account whose Access log is read. Unset turns the alert off.
const ACCOUNT_VAR: &str = "ACCESS_LOG_ACCOUNT_ID";

/// Secret holding an API token with the account permission "Access: Audit Logs Read".
const TOKEN_SECRET: &str = "CF_ACCESS_LOG_TOKEN";

/// How far before the last read that worked each run reads, so a late log record still gets
/// mailed.
const LOOKBACK: Duration = Duration::minutes(15);

/// The furthest back a run reads after an outage. Inside the day the mailed keys are kept, so
/// the wider read cannot mail a login twice.
const MAX_LOOKBACK: Duration = Duration::hours(23);

/// Key in `access_logins_seen` whose `at` is when the last read that worked was made, or the
/// first run while none has.
const LAST_READ: &str = "last read";

const PATH: &str = "/access/logs/access_requests?direction=desc&limit=100&since=";
const UNTIL: &str = "&until=";

/// The smallest page the API's reference names. A page this long may have left older records
/// out, whatever `limit` asked for.
const FULL_PAGE: usize = 25;

/// The most pages one run reads, which bounds its subrequests.
const MAX_READS: usize = 10;

/// Wait before the one retry of a failed read, so a lone network blip is not a notice.
const RETRY_AFTER: std::time::Duration = std::time::Duration::from_secs(3);

/// A fault ops is told of at most once a day. `key` is its row in `access_logins_seen`.
struct Notice {
  key: &'static str,
  subject: &'static str,
  text: &'static str,
}

const READ_FAILED: Notice = Notice {
  key: "read failed",
  subject: "[OPS] Admin login alerts are not working",
  text: "PidgeIoT could not read Cloudflare's Access log, so logins to the admin console are \
not being reported.\n\nCheck the CF_ACCESS_LOG_TOKEN secret and the ACCESS_LOG_ACCOUNT_ID var. \
The Worker's log has the error.\n\nUntil it is fixed, read the Access log in Cloudflare Zero \
Trust every day. Cloudflare may keep it for only 24 hours.\n\nThis notice repeats once a day \
while the read keeps failing.\n",
};

const CUT_SHORT: Notice = Notice {
  key: "cut short",
  subject: "[OPS] Admin login alerts may be missing logins",
  text: "Cloudflare's Access log held more records than one run reads, so a login may go \
unreported.\n\nRead the Access log in Cloudflare Zero Trust within a day, because Cloudflare \
may keep it for only 24 hours. docs/infra/activity-alerts.md says how to narrow the \
read.\n\nThis notice repeats once a day while the log stays this busy.\n",
};

const CUT_SHORT_LINE: &str = "\nThe log held more records than one run reads, so older logins \
may be missing here. Read the Access log in Cloudflare Zero Trust within a day, because \
Cloudflare may keep it for only 24 hours.\n";

#[derive(Deserialize)]
struct AccessLogPage {
  /// Missing reads as `false`: an answer that does not claim success is not a quiet window.
  #[serde(default)]
  success: bool,
  /// Optional in Cloudflare's schema, so a quiet window may leave it out.
  result: Option<Vec<AccessLogin>>,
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

/// `at` in UTC to the whole second, the form `since` and `until` are sent in.
fn log_time(at: OffsetDateTime) -> Result<String> {
  at.to_offset(UtcOffset::UTC)
    .replace_nanosecond(0)
    .unwrap_or(OffsetDateTime::UNIX_EPOCH)
    .format(&Rfc3339)
    .map_err(|e| Error::RustError(format!("Access log time: {e}")))
}

/// Reads one page of the Access log between `since` and `until`, newest first. A call with no
/// answer by [`CF_CALL_TIMEOUT`] is aborted and fails, so a stall is retried and mailed like
/// any other fault.
async fn fetch_logins(
  account: &str,
  token: &str,
  since: &str,
  until: Option<&str>,
) -> Result<Vec<AccessLogin>> {
  let (label, until) = until.map_or(("", ""), |until| (UNTIL, until));
  let url = [CF_API_BASE, account, PATH, since, label, until].concat();
  let bearer = ["Bearer ", token].concat();
  let mut init = RequestInit::default();
  init.with_method(Method::Get);
  init.headers.set("Authorization", &bearer)?;
  let request = Request::new_with_init(&url, &init)?;
  let controller = AbortController::default();
  let signal = controller.signal();
  let call = async {
    let mut resp = Fetch::Request(request).send_with_signal(&signal).await?;
    let status = resp.status_code();
    if status != 200 {
      let status = status.to_string();
      return Err(Error::RustError(
        ["Access log read: HTTP ", &status].concat(),
      ));
    }
    let page: AccessLogPage = resp.json().await?;
    if !page.success {
      return Err(Error::RustError(
        "Access log read: the answer is not a success".into(),
      ));
    }
    Ok(page.result.unwrap_or_default())
  };
  let Either::Left((read, _)) = select(pin!(call), pin!(Delay::from(CF_CALL_TIMEOUT))).await else {
    controller.abort();
    return Err(Error::RustError("Access log read: timed out".into()));
  };
  read
}

/// Reads one page, once more after `RETRY_AFTER` when the read fails.
async fn read_page(
  account: &str,
  token: &str,
  since: &str,
  until: Option<&str>,
) -> Result<Vec<AccessLogin>> {
  let read = fetch_logins(account, token, since, until).await;
  if read.is_ok() {
    return read;
  }
  Delay::from(RETRY_AFTER).await;
  fetch_logins(account, token, since, until).await
}

/// Reads the log from `since` on. A full page is followed by a read of what is older, up to
/// `MAX_READS` pages. The flag is set when records older than the last page were left unread.
async fn read_window(account: &str, token: &str, since: &str) -> Result<(Vec<AccessLogin>, bool)> {
  let mut logins: Vec<AccessLogin> = Vec::new();
  let mut keys: HashSet<String> = HashSet::new();
  let mut until: Option<OffsetDateTime> = None;
  for _ in 0..MAX_READS {
    let before = until.map(log_time).transpose()?;
    let page = read_page(account, token, since, before.as_deref()).await?;
    let full = page.len() >= FULL_PAGE;
    let oldest = page.iter().filter_map(AccessLogin::created).min();
    // Pages share their boundary second, so a record can come back twice.
    logins.extend(
      page
        .into_iter()
        .filter(|login| login.key().is_none_or(|key| keys.insert(key))),
    );
    if !full {
      return Ok((logins, false));
    }
    // Whether `until` takes in its own second is not documented, so ask from a second later.
    let next = oldest.map(|at| at.replace_nanosecond(0).unwrap_or(at) + Duration::SECOND);
    let Some(next) = next.filter(|next| until.is_none_or(|until| *next < until)) else {
      // A page with no time, or one that fills its second, has no older page to ask for.
      return Ok((logins, true));
    };
    until = Some(next);
  }
  Ok((logins, true))
}

/// Frees fault notices' daily slots, so a fault that starts again is mailed at once.
async fn release_notices(client: &Client, keys: &[&str]) -> Result<()> {
  client
    .query_typed(
      "DELETE FROM access_logins_seen WHERE key = ANY($1);",
      &[(&keys, Type::TEXT_ARRAY)],
    )
    .await
    .map_err(|e| Error::RustError(format!("Access notice release: {e}")))?;
  Ok(())
}

/// Mails ops a fault notice at most once a day. A fault would otherwise end these alerts
/// without a sign. A failed send frees the slot, so the next run tries again.
async fn send_notice(env: &Env, client: &Client, recipient: &str, notice: &Notice) -> Result<()> {
  let rows = client
    .query_typed(
      "INSERT INTO access_logins_seen (key) VALUES ($1)
       ON CONFLICT (key) DO UPDATE SET at = now()
         WHERE access_logins_seen.at < now() - interval '1 day'
       RETURNING key;",
      &[(&notice.key, Type::TEXT)],
    )
    .await
    .map_err(|e| Error::RustError(format!("Access notice claim: {e}")))?;
  if rows.is_empty() {
    return Ok(());
  }
  let sent = send_text_email(env, recipient, notice.subject, notice.text).await;
  if sent.is_err()
    && let Err(e) = release_notices(client, &[notice.key]).await
  {
    console_error!("Access notice release failed: {e}");
  }
  sent
}

/// The recorded time to read on from, `None` on the first run.
async fn last_read(client: &Client) -> Result<Option<OffsetDateTime>> {
  // `now()` keeps the read out of Hyperdrive's query cache.
  let rows = client
    .query_typed(
      "SELECT at, now() AS read_at FROM access_logins_seen WHERE key = $1;",
      &[(&LAST_READ, Type::TEXT)],
    )
    .await
    .map_err(|e| Error::RustError(format!("Access last read: {e}")))?;
  Ok(rows.first().map(|row| row.get("at")))
}

/// Sets the time the next run reads on from.
async fn mark_read(client: &Client, at: OffsetDateTime) -> Result<()> {
  client
    .query_typed(
      "INSERT INTO access_logins_seen (key, at) VALUES ($1, $2)
       ON CONFLICT (key) DO UPDATE SET at = EXCLUDED.at;",
      &[(&LAST_READ, Type::TEXT), (&at, Type::TIMESTAMPTZ)],
    )
    .await
    .map_err(|e| Error::RustError(format!("Access mark read: {e}")))?;
  Ok(())
}

/// Keeps the logins no earlier run recorded as mailed. A login with no key is always kept.
async fn unmailed(client: &Client, logins: Vec<AccessLogin>) -> Result<Vec<AccessLogin>> {
  let keys: Vec<String> = logins.iter().filter_map(AccessLogin::key).collect();
  if keys.is_empty() {
    return Ok(logins);
  }
  // `now()` keeps the read out of Hyperdrive's query cache, which would mail a login twice.
  let rows = client
    .query_typed(
      "SELECT key, now() AS read_at FROM access_logins_seen WHERE key = ANY($1);",
      &[(&keys, Type::TEXT_ARRAY)],
    )
    .await
    .map_err(|e| Error::RustError(format!("Access login seen read: {e}")))?;
  let seen: Vec<String> = rows.iter().map(|row| row.get("key")).collect();
  Ok(
    logins
      .into_iter()
      .filter(|login| login.key().is_none_or(|key| !seen.contains(&key)))
      .collect(),
  )
}

/// Mails ops the logins in `fresh`, then records them as mailed. Recorded only after the
/// send, so a run that stops in between mails them again and never loses one. Two
/// overlapping runs can mail a login twice.
async fn mail_logins(
  env: &Env,
  client: &Client,
  recipient: &str,
  fresh: &[AccessLogin],
  cut_short: bool,
) -> Result<()> {
  let (subject, mut text) = format_access_login_email(fresh);
  if cut_short {
    text.push_str(CUT_SHORT_LINE);
  }
  send_text_email(env, recipient, &subject, &text).await?;

  let keys: Vec<String> = fresh.iter().filter_map(AccessLogin::key).collect();
  if keys.is_empty() {
    return Ok(());
  }
  client
    .query_typed(
      "INSERT INTO access_logins_seen (key) SELECT DISTINCT unnest($1::text[])
       ON CONFLICT (key) DO NOTHING;",
      &[(&keys, Type::TEXT_ARRAY)],
    )
    .await
    .map_err(|e| Error::RustError(format!("Access login record: {e}")))?;
  Ok(())
}

/// Mails ops the Access logins no earlier run mailed, allowed or blocked, as one email. Every
/// Access application on the account is covered. Each run reads on from the last read that
/// worked, or from the first run while none has, so logins made during an outage are mailed
/// after it. A read that fails, or a log with more records than one run reads, is mailed too,
/// once a day.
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
  let token = token.to_string();

  let client = get_db_client(env).await?;
  ensure_seen_table(&client).await?;
  let now = OffsetDateTime::now_utc();
  let from = match last_read(&client).await? {
    Some(at) => at,
    // Recorded before the read, so logins made until the first one that works are mailed too.
    None => {
      mark_read(&client, now).await?;
      now
    }
  };
  let since = log_time((from - LOOKBACK).max(now - MAX_LOOKBACK))?;

  let (mut logins, cut_short) = match read_window(&account, &token, &since).await {
    Ok(read) => read,
    Err(e) => {
      if let Err(notice) = send_notice(env, &client, &recipient, &READ_FAILED).await {
        console_error!("Access log failure notice failed: {notice}");
      }
      return Err(e);
    }
  };

  let ended: &[&str] = if cut_short {
    &[READ_FAILED.key]
  } else {
    &[READ_FAILED.key, CUT_SHORT.key]
  };
  if let Err(e) = release_notices(&client, ended).await {
    console_error!("{e}");
  }

  logins.retain(AccessLogin::is_login);
  let fresh = unmailed(&client, logins).await?;
  if !fresh.is_empty() {
    mail_logins(env, &client, &recipient, &fresh, cut_short).await?;
  } else if cut_short {
    send_notice(env, &client, &recipient, &CUT_SHORT).await?;
  }
  mark_read(&client, now).await?;

  // A key older than the furthest read can never be read again.
  if let Err(e) = client
    .batch_execute("DELETE FROM access_logins_seen WHERE at < now() - interval '1 day';")
    .await
  {
    console_error!("Access login sweep failed: {e}");
  }
  Ok(())
}
