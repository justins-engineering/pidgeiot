//! The evidence half of consent: the `consent_events` table and the
//! statements that append to it.
//!
//! Only this module writes the table, and it only ever inserts. Two
//! purposes share it. For marketing consent the trait on the Kratos
//! identity is the current state and the person owns it, and these rows
//! are the history. For Terms assent there is no trait at all: the row is
//! the entire record that a published version was accepted, which is why
//! its version and its time are both the server's.
//!
//! The two writers stay separate on purpose. Each hard-codes its own
//! purpose and its own version, so no caller can stamp a terms row with
//! the privacy date. See `capsules::consent` for the wording that goes
//! with them, and `docs/consent.md` for how it is all configured.

use std::sync::atomic::{AtomicBool, Ordering};

use capsules::consent::{
  ConsentKind, ConsentSource, MARKETING_EMAIL_PURPOSE, MAX_CONSENT_CONTEXT_BYTES,
  TERMS_OF_SERVICE_PURPOSE,
};
use capsules::{PRIVACY_NOTICE_VERSION, TERMS_VERSION};
use time::OffsetDateTime;
use tokio_postgres::Client;
use tokio_postgres::types::Type;
use uuid::Uuid;
use worker::{Error, Result, console_error};

use super::missing_schema_objects;

/// Set once this isolate has found `consent_events`, its columns and its index.
static TABLE_READY: AtomicBool = AtomicBool::new(false);

/// Ensures `consent_events`, its columns and its index once per isolate, logging anything
/// missing first: `infra/migrations/2026-08-27-consent-events.sql` and
/// `infra/migrations/2026-09-14-terms-assent.sql` should already have created them, and hold the
/// reasoning behind each column.
///
/// The `source` widening has to be conditional: `CREATE TABLE IF NOT EXISTS` is inert against a
/// table that already exists, and a blind DROP/ADD would take the table's exclusive lock each
/// time the batch runs. The drop is `IF EXISTS` because two isolates can read the same constraint
/// name before either takes the lock. The catalog read cannot see a CHECK constraint, so the
/// widening runs only beside a missing table, column or index.
pub async fn ensure_consent_tables(client: &Client) -> Result<()> {
  if TABLE_READY.load(Ordering::Relaxed) {
    return Ok(());
  }
  let missing = missing_schema_objects(
    client,
    &["consent_events", "idx_consent_events_identity"],
    &[
      ("consent_events", "ip"),
      ("consent_events", "user_agent"),
      ("consent_events", "org_id"),
    ],
  )
  .await?;
  if missing.is_empty() {
    TABLE_READY.store(true, Ordering::Relaxed);
    return Ok(());
  }
  console_error!(
    "ensure_consent_tables: creating missing {}",
    missing.join(", ")
  );
  client
    .batch_execute(
      "CREATE TABLE IF NOT EXISTS consent_events (
        seq BIGSERIAL PRIMARY KEY,
        identity_id UUID NOT NULL,
        purpose TEXT NOT NULL,
        kind TEXT NOT NULL CHECK (kind IN ('granted', 'withdrawn')),
        source TEXT NOT NULL
          CHECK (source IN ('registration', 'settings', 'import', 'gate', 'checkout')),
        notice_version TEXT NOT NULL,
        flow_id UUID,
        org_id UUID,
        ip TEXT,
        user_agent TEXT,
        at TIMESTAMPTZ NOT NULL DEFAULT now()
      );
      ALTER TABLE consent_events ADD COLUMN IF NOT EXISTS ip TEXT;
      ALTER TABLE consent_events ADD COLUMN IF NOT EXISTS user_agent TEXT;
      ALTER TABLE consent_events ADD COLUMN IF NOT EXISTS org_id UUID;
      DO $$
      DECLARE c record;
      BEGIN
        FOR c IN
          SELECT conname FROM pg_constraint
           WHERE conrelid = 'consent_events'::regclass AND contype = 'c'
             AND pg_get_constraintdef(oid) LIKE '%source%'
             AND pg_get_constraintdef(oid) NOT LIKE '%gate%'
        LOOP
          EXECUTE format('ALTER TABLE consent_events DROP CONSTRAINT IF EXISTS %I', c.conname);
          EXECUTE 'ALTER TABLE consent_events ADD CONSTRAINT consent_events_source_check
                   CHECK (source IN (''registration'',''settings'',''import'',''gate'',''checkout''))';
        END LOOP;
      END $$;
      CREATE INDEX IF NOT EXISTS idx_consent_events_identity
        ON consent_events(identity_id, purpose, seq DESC);",
    )
    .await
    .map_err(|e| {
      console_error!("ensure_consent_tables failed: {e}");
      Error::RustError("Internal Server Error".into())
    })?;
  TABLE_READY.store(true, Ordering::Relaxed);
  Ok(())
}

/// Bounds a caller-supplied `ip` or `user_agent` rather than trusting it.
/// Truncation on a char boundary, so a multi-byte agent string cannot
/// produce invalid UTF-8 at the cut.
fn clamp_context(value: Option<&str>) -> Option<String> {
  value.filter(|s| !s.is_empty()).map(|s| {
    let end = s
      .char_indices()
      .map(|(i, _)| i)
      .chain([s.len()])
      .take_while(|i| *i <= MAX_CONSENT_CONTEXT_BYTES)
      .last()
      .unwrap_or(0);
    s[..end].to_string()
  })
}

/// Appends a consent event, but only if it moves the state.
///
/// The decision and the write are one statement on purpose. Reading the
/// last event and then inserting would leave a window where two settings
/// saves in flight both see the old state and both append, and a history
/// with a duplicate transition in it is a history that has to be
/// explained. The `WHERE` clause is `capsules::consent_transition`'s rule
/// expressed in SQL: an identity with no row on file has never consented,
/// so the absence reads as `withdrawn`.
///
/// `notice_version` is stamped here from `PRIVACY_NOTICE_VERSION` rather
/// than taken from the caller. Kratos cannot know which notice was on
/// screen, and a version the caller supplies is an assertion, not a
/// record.
///
/// Returns the `seq` of the row written, or `None` when the flow changed
/// nothing.
pub async fn record_consent_event(
  client: &Client,
  identity_id: Uuid,
  granted: bool,
  source: ConsentSource,
  flow_id: Option<Uuid>,
  ip: Option<&str>,
  user_agent: Option<&str>,
) -> Result<Option<i64>> {
  ensure_consent_tables(client).await?;

  let kind = if granted {
    ConsentKind::Granted
  } else {
    ConsentKind::Withdrawn
  }
  .as_str();
  let source = source.as_str();
  let purpose = MARKETING_EMAIL_PURPOSE;
  let notice_version = PRIVACY_NOTICE_VERSION;
  let ip = clamp_context(ip);
  let user_agent = clamp_context(user_agent);

  let rows = client
    .query_typed(
      "INSERT INTO consent_events
         (identity_id, purpose, kind, source, notice_version, flow_id, ip, user_agent)
       SELECT $1, $2, $3, $4, $5, $6, $7, $8
       WHERE $3 <> COALESCE(
         (SELECT e.kind FROM consent_events e
           WHERE e.identity_id = $1 AND e.purpose = $2
           ORDER BY e.seq DESC LIMIT 1),
         'withdrawn')
       RETURNING seq;",
      &[
        (&identity_id, Type::UUID),
        (&purpose, Type::TEXT),
        (&kind, Type::TEXT),
        (&source, Type::TEXT),
        (&notice_version, Type::TEXT),
        (&flow_id, Type::UUID),
        (&ip, Type::TEXT),
        (&user_agent, Type::TEXT),
      ],
    )
    .await
    .map_err(|e| {
      console_error!("Consent event insert failed: {e}");
      Error::RustError("Internal Server Error".into())
    })?;

  Ok(rows.first().map(|row| row.get("seq")))
}

/// Appends a Terms assent. Purpose and version are hard-coded here for the
/// same reason the marketing writer hard-codes its own: a caller that could
/// pass either pair could stamp a terms row with the privacy date.
///
/// A `Checkout` assent always appends. It names an organization and carries
/// the authority-to-bind representation the Terms extract, so it is a
/// distinct act that an earlier gate row for the same version must not
/// suppress. Every other source appends only when this identity has no
/// grant on file for this version yet, and that decision is inside the
/// INSERT rather than a read before it, which narrows the common case to
/// one statement. It is not a uniqueness guarantee: under READ COMMITTED
/// two tabs clicking Accept at the same moment each read their own
/// snapshot and both append. A duplicate is harmless -- the reader takes
/// one row -- so the index and the ON CONFLICT it would take are
/// not worth it.
///
/// `consent_transition` is deliberately not reused. Its rule suppresses a
/// second grant for the same identity and purpose regardless of version,
/// which is exactly the shape of assent to a new version.
///
/// No address and no user agent. The published notice describes both only
/// as transient web logs, and this row outlives the account, so storing
/// them here would keep a category of personal data the notice does not
/// disclose. The memo asks for version, account and time, and all three
/// are still here.
///
/// Returns the `seq` of the row written, or `None` when one was already on
/// file.
pub async fn record_terms_assent(
  client: &Client,
  identity_id: Uuid,
  source: ConsentSource,
  org_id: Option<Uuid>,
) -> Result<Option<i64>> {
  ensure_consent_tables(client).await?;

  let kind = ConsentKind::Granted.as_str();
  let source = source.as_str();
  let purpose = TERMS_OF_SERVICE_PURPOSE;
  let notice_version = TERMS_VERSION;

  let sql = if source == ConsentSource::Checkout.as_str() {
    "INSERT INTO consent_events
       (identity_id, purpose, kind, source, notice_version, org_id)
     SELECT $1, $2, $3, $4, $5, $6
     RETURNING seq;"
  } else {
    "INSERT INTO consent_events
       (identity_id, purpose, kind, source, notice_version, org_id)
     SELECT $1, $2, $3, $4, $5, $6
     WHERE NOT EXISTS (
       SELECT 1 FROM consent_events e
        WHERE e.identity_id = $1 AND e.purpose = $2
          AND e.notice_version = $5 AND e.kind = $3)
     RETURNING seq;"
  };

  let rows = client
    .query_typed(
      sql,
      &[
        (&identity_id, Type::UUID),
        (&purpose, Type::TEXT),
        (&kind, Type::TEXT),
        (&source, Type::TEXT),
        (&notice_version, Type::TEXT),
        (&org_id, Type::UUID),
      ],
    )
    .await
    .map_err(|e| {
      console_error!("Terms assent insert failed: {e}");
      Error::RustError("Internal Server Error".into())
    })?;

  Ok(rows.first().map(|row| row.get("seq")))
}

/// The account's Terms assent to the current version, else its most recent
/// one, or `None` if it has never given any.
///
/// The current version comes first because after a rollback the newest row
/// names a later version than this build's. [`record_terms_assent`] will not
/// write a second row for the current one, so reading only the newest would
/// leave the account with nothing it could accept.
///
/// Anchored on `now()`: Hyperdrive will not cache a statement carrying a
/// volatile function, and this read gates a screen the user has just
/// cleared. Without it the gate reappears for up to a minute after a
/// successful accept, which dev cannot reproduce because its Hyperdrive
/// binding is a local connection string with no query cache.
pub async fn load_terms_assent(
  client: &Client,
  identity_id: &Uuid,
) -> Result<Option<(String, OffsetDateTime)>> {
  ensure_consent_tables(client).await?;

  let purpose = TERMS_OF_SERVICE_PURPOSE;
  let kind = ConsentKind::Granted.as_str();
  let current_version = TERMS_VERSION;
  let rows = client
    .query_typed(
      "SELECT notice_version, at, now() AS read_at
         FROM consent_events
        WHERE identity_id = $1 AND purpose = $2 AND kind = $3
        ORDER BY (notice_version = $4) DESC, seq DESC LIMIT 1;",
      &[
        (identity_id, Type::UUID),
        (&purpose, Type::TEXT),
        (&kind, Type::TEXT),
        (&current_version, Type::TEXT),
      ],
    )
    .await
    .map_err(|e| {
      console_error!("Terms assent read error: {e}");
      Error::RustError("Internal Server Error".into())
    })?;

  Ok(
    rows
      .first()
      .map(|row| (row.get("notice_version"), row.get("at"))),
  )
}

/// Tests against a real Postgres, each in a scratch database (see `rule_store`'s `pg`).
///
/// `cargo test -p dovecote --target x86_64-unknown-linux-gnu -- --ignored consent`
#[cfg(all(test, not(target_arch = "wasm32")))]
mod pg {
  use super::*;
  use crate::helpers::rule_store::pg::{Scratch, run};

  /// Files an assent to `version`, without the code under test.
  async fn file(client: &Client, id: Uuid, version: &str) {
    client
      .execute(
        "INSERT INTO consent_events (identity_id, purpose, kind, source, notice_version)
         VALUES ($1, 'terms_of_service', 'granted', 'gate', $2)",
        &[&id, &version],
      )
      .await
      .expect("Failed to file an assent");
  }

  /// The version the gate compares with the one this build publishes.
  async fn read(client: &Client, id: Uuid) -> Option<String> {
    load_terms_assent(client, &id)
      .await
      .expect("Failed to read an assent")
      .map(|(version, _)| version)
  }

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn a_later_versions_assent_does_not_hide_the_current_one() {
    run(async {
      let db = Scratch::new("assent_rollback").await;
      let client = db.client().await;
      let id = Uuid::from_u128(1);
      file(&client, id, TERMS_VERSION).await;
      file(&client, id, "9999-01-01").await;
      assert_eq!(read(&client, id).await.as_deref(), Some(TERMS_VERSION));
      db.drop().await;
    });
  }

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn without_a_current_assent_the_newest_is_read_and_a_new_one_clears_it() {
    run(async {
      let db = Scratch::new("assent_newest").await;
      let client = db.client().await;
      let id = Uuid::from_u128(1);
      assert_eq!(read(&client, id).await, None);
      file(&client, id, "2000-01-01").await;
      file(&client, id, "2000-01-02").await;
      assert_eq!(read(&client, id).await.as_deref(), Some("2000-01-02"));
      let written = record_terms_assent(&client, id, ConsentSource::Gate, None)
        .await
        .expect("Failed to record an assent");
      assert!(written.is_some());
      assert_eq!(read(&client, id).await.as_deref(), Some(TERMS_VERSION));
      db.drop().await;
    });
  }
}
