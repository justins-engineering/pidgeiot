use std::sync::atomic::{AtomicBool, Ordering};

use super::rules::deliverable_recipients;
use super::timezone::{clock_for, org_timezone};
use crate::helpers::{
  FlockAccess, PigeonAccess, Principal, ResolvedReading, get_db_client, missing_schema_objects,
  root_url,
};
use capsules::connection_state::{self, ConnectionState};
use capsules::{
  AlertChannel, AlertCondition, AlertDefinition, AlertDefinitionRow, AlertDefinitionUpdateRequest,
  AlertEmail, AlertObservation, AlertScope, AlertState, AlertStatus, ConnectionStateKind,
  DemoAlert, EmailMessage, JsonString, OrgRole, format_alert_email,
};
use time::OffsetDateTime;
use tokio_postgres::{Client, Row, types::Type};
use uuid::Uuid;
use worker::{Env, Error, Result, SendEmail, SendEmailBuilder, console_error, console_log};

/// Column list shared by every `alert_definitions` read/RETURNING statement
/// -- `condition`/`channel` are cast to `::text` rather than read as native
/// JSONB because this workspace's `tokio-postgres` isn't built with the
/// `with-serde_json-1` feature (see `Cargo.toml`). Every other JSONB
/// column in this codebase is only ever written, never read back through
/// `tokio-postgres` directly, so this cast is the read-side mirror of the
/// `$N::jsonb` write pattern those columns already use.
const ALERT_DEFINITION_COLUMNS: &str = "id, user_id, flock_id, pigeon_id, name, \
  condition::text AS condition, severity, channel::text AS channel, notes, enabled, \
  created_at, updated_at";

/// Fixed debounce window before a continuously-true `DeviceState` condition, or a `Threshold`
/// without its own `hold_secs`, transitions `Ok -> Firing`, and the hold a firing condition that
/// `holds_resolve` keeps after its last true reading before a false one can resolve it. Scaling
/// this per-pigeon off `telemetry_interval` the way `connection_state::classify`
/// (`capsules::connection_state`) already does would be reasonable; a single fixed window is a
/// deliberate simplification, not an oversight. `MissingReport` carries its own window and
/// `RateOfChange` fires on the step -- see `should_fire_now`.
const ALERT_DEBOUNCE_SECS: i64 = 60;

/// `From:` fallback for platform mail -- the platform's one verified
/// sending domain, shared with Kratos's courier setup but never the
/// credential.
const DEFAULT_FROM_ADDRESS: &str = "alerts@noreply.pidgeiot.com";

/// Cloudflare Email Service binding (`[[send_email]]`, wrangler.toml).
/// The only mail transport there is, so an environment that does not
/// declare it cannot send at all.
const EMAIL_BINDING: &str = "EMAIL";

/// Set once this isolate has found the alert tables, indexes and columns complete.
static TABLES_READY: AtomicBool = AtomicBool::new(false);

/// Ensures, once per isolate, the `alert_definitions`/`alert_state` tables, their indexes and the
/// columns the alert queries read, logging anything missing first: a migration should already
/// have created them.
///
/// Deliberately does NOT (re-)create the `updated_at` trigger `init-db.sql` sets up for a fresh
/// database -- `CREATE TRIGGER` has no `IF NOT EXISTS` guard on the Postgres version this project
/// targets, so every other `ensure_*` in this codebase avoids creating triggers for exactly this
/// reason. `update_alert_definition` below sets `updated_at = now()` explicitly in its own
/// `UPDATE`, so behavior is correct whether or not the trigger exists on a given database.
pub async fn ensure_alert_tables(client: &Client) -> Result<()> {
  if TABLES_READY.load(Ordering::Relaxed) {
    return Ok(());
  }
  let missing = missing_schema_objects(
    client,
    &[
      "alert_definitions",
      "idx_alert_definitions_pigeon",
      "idx_alert_definitions_flock",
      "idx_alert_definitions_user_id",
      "alert_state",
    ],
    &[
      ("alert_definitions", "notes"),
      ("flocks", "owner_email"),
      ("pigeons", "last_forwarded_at"),
      ("pigeons", "suspended_at"),
      ("pigeons", "last_seen_at"),
    ],
  )
  .await?;
  if missing.is_empty() {
    TABLES_READY.store(true, Ordering::Relaxed);
    return Ok(());
  }
  console_error!(
    "ensure_alert_tables: creating missing {}",
    missing.join(", ")
  );
  client
    .batch_execute(
      "CREATE TABLE IF NOT EXISTS alert_definitions (
        id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
        user_id UUID NOT NULL,
        flock_id UUID REFERENCES flocks(id) ON DELETE CASCADE,
        pigeon_id TEXT REFERENCES pigeons(id) ON DELETE CASCADE,
        name TEXT NOT NULL,
        condition JSONB NOT NULL,
        severity TEXT NOT NULL DEFAULT 'warning',
        channel JSONB NOT NULL,
        enabled BOOLEAN NOT NULL DEFAULT true,
        created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        CONSTRAINT alert_definitions_scope_check CHECK (
          (flock_id IS NOT NULL AND pigeon_id IS NULL) OR
          (flock_id IS NULL AND pigeon_id IS NOT NULL)
        )
      );
      CREATE INDEX IF NOT EXISTS idx_alert_definitions_pigeon ON alert_definitions(pigeon_id) WHERE pigeon_id IS NOT NULL;
      CREATE INDEX IF NOT EXISTS idx_alert_definitions_flock ON alert_definitions(flock_id) WHERE flock_id IS NOT NULL;
      CREATE INDEX IF NOT EXISTS idx_alert_definitions_user_id ON alert_definitions(user_id);
      CREATE TABLE IF NOT EXISTS alert_state (
        alert_definition_id UUID NOT NULL REFERENCES alert_definitions(id) ON DELETE CASCADE,
        pigeon_id TEXT NOT NULL REFERENCES pigeons(id) ON DELETE CASCADE,
        status TEXT NOT NULL DEFAULT 'ok',
        first_true_at TIMESTAMPTZ,
        last_notified_at TIMESTAMPTZ,
        PRIMARY KEY (alert_definition_id, pigeon_id)
      );
      ALTER TABLE alert_definitions ADD COLUMN IF NOT EXISTS notes TEXT;
      ALTER TABLE flocks ADD COLUMN IF NOT EXISTS owner_email TEXT;
      ALTER TABLE pigeons ADD COLUMN IF NOT EXISTS last_forwarded_at TIMESTAMPTZ;
      ALTER TABLE pigeons ADD COLUMN IF NOT EXISTS suspended_at TIMESTAMPTZ;
      ALTER TABLE pigeons ADD COLUMN IF NOT EXISTS last_seen_at TIMESTAMPTZ;",
    )
    .await
    .map_err(|e| {
      console_error!("ensure_alert_tables failed: {e}");
      Error::RustError("Internal Server Error".into())
    })?;
  TABLES_READY.store(true, Ordering::Relaxed);
  Ok(())
}

fn row_to_alert_definition_row(row: &Row) -> AlertDefinitionRow {
  AlertDefinitionRow {
    id: row.get("id"),
    user_id: row.get("user_id"),
    flock_id: row.get("flock_id"),
    pigeon_id: row.get("pigeon_id"),
    name: row.get("name"),
    condition: row.get("condition"),
    severity: row.get("severity"),
    channel: row.get("channel"),
    notes: row.get("notes"),
    enabled: row.get("enabled"),
    created_at: row.get("created_at"),
    updated_at: row.get("updated_at"),
  }
}

/// Stored form of an alert's notes. The routes have already refused
/// anything past `MAX_ALERT_NOTES_BYTES`; dropping the notes rather than
/// storing an oversized value is the safe reading of a request that got
/// here another way.
fn normalized_notes(notes: Option<&str>) -> Option<String> {
  capsules::normalize_alert_notes(notes).unwrap_or_default()
}

/// `capsules::AlertState` has no `*Row` variant (see its doc comment --
/// Postgres hands back a native `OffsetDateTime` for every `TIMESTAMPTZ`
/// column here, same as `Flock`/`FirmwareImage`), so this reads straight
/// into the public API shape, same as `list_flock_firmware`'s row mapping.
fn row_to_alert_state(row: &Row) -> AlertState {
  let status_str: String = row.get("status");
  AlertState {
    alert_definition_id: row.get("alert_definition_id"),
    pigeon_id: row.get("pigeon_id"),
    status: status_str.parse().unwrap_or_default(),
    first_true_at: row.get("first_true_at"),
    last_notified_at: row.get("last_notified_at"),
  }
}

/// Proof that `authorize_alert` already confirmed the requesting user may
/// change this alert definition -- same "caller must have already checked"
/// guard as `PigeonAccess`/`FlockAccess`.
pub struct AlertAccess {
  alert_id: Uuid,
  scope: AlertScope,
}

impl AlertAccess {
  pub fn alert_id(&self) -> Uuid {
    self.alert_id
  }

  /// What the definition is scoped to, read by the same query that proved
  /// ownership -- the update route needs it to resolve which addresses
  /// this alert may be aimed at.
  pub fn scope(&self) -> &AlertScope {
    &self.scope
  }
}

/// Who a flock's alerts go to when they name nobody, comma-separated: the current owners of the
/// organization that holds it, or a personal flock's owner. The address stored on an
/// organization's flock is whoever created it, who may have left.
const OWNER_EMAILS: &str = "CASE WHEN f.org_id IS NULL THEN f.owner_email
     ELSE (SELECT string_agg(DISTINCT m.email, ',')
       FROM organization_members m
       WHERE m.org_id = f.org_id AND m.role = 'owner') END AS owner_emails";

/// Every address this account may aim an alert at: its own verified Kratos
/// addresses, the owner of a personal flock, and the addresses of
/// the members of the organization that owns that flock. Signup is open, so
/// an unrestricted recipient would make alert mail an arbitrary-content
/// relay; a recipient always has to be one the platform already ties to
/// this account. Case-folded, since an address is compared, not displayed.
pub async fn allowed_alert_recipients(
  client: &Client,
  scope: &AlertScope,
  verified_emails: &[String],
) -> Result<Vec<String>> {
  ensure_alert_tables(client).await?;

  // string_agg rather than an array: every address here has already been
  // shape-checked against `is_plausible_email`, which refuses commas.
  const MEMBER_EMAILS: &str = "(SELECT string_agg(DISTINCT m.email, ',')
     FROM organization_members m
     WHERE m.org_id = f.org_id AND m.email IS NOT NULL) AS member_emails";

  let row = match scope {
    AlertScope::Flock(flock_id) => {
      client
        .query_typed_opt(
          &format!("SELECT {OWNER_EMAILS}, {MEMBER_EMAILS} FROM flocks f WHERE f.id = $1;"),
          &[(flock_id, Type::UUID)],
        )
        .await
    }
    AlertScope::Pigeon(pigeon_id) => {
      client
        .query_typed_opt(
          &format!(
            "SELECT {OWNER_EMAILS}, {MEMBER_EMAILS}
             FROM flocks f JOIN pigeons p ON p.flock_id = f.id
             WHERE p.id = $1;"
          ),
          &[(pigeon_id, Type::TEXT)],
        )
        .await
    }
  }
  .map_err(|e| {
    console_error!("Alert recipient allowlist lookup failed: {e}");
    Error::RustError("Internal Server Error".into())
  })?;

  let owner_emails: Option<String> = row.as_ref().and_then(|row| row.get("owner_emails"));
  let member_emails: Option<String> = row.as_ref().and_then(|row| row.get("member_emails"));

  let mut allowed: Vec<String> = verified_emails
    .iter()
    .map(|e| e.trim().to_lowercase())
    .collect();
  allowed.extend(
    owner_emails
      .iter()
      .chain(&member_emails)
      .flat_map(|list| list.split(','))
      .map(|e| e.trim().to_lowercase()),
  );
  allowed.retain(|e| !e.is_empty());
  allowed.sort_unstable();
  allowed.dedup();

  Ok(allowed)
}

/// Takes the addresses out of what a view-only member is shown: they see no one in the
/// organization, and an alert mails its people.
pub fn hide_alert_recipients(alerts: &mut [AlertDefinition]) {
  for alert in alerts {
    let AlertChannel::Email { to } = &mut alert.channel;
    to.clear();
  }
}

/// Authorizes `PUT`/`DELETE /alerts/:alert_id`. An organization's alerts follow the organization,
/// so one outlives the member who wrote it and ends their hold on it. Outside one, an alert is its
/// creator's. `None` is a refusal, an unknown alert included.
pub async fn authorize_alert(
  client: &Client,
  alert_id_str: &str,
  principal: &Principal,
) -> Result<Option<AlertAccess>> {
  ensure_alert_tables(client).await?;

  let alert_id = Uuid::parse_str(alert_id_str)
    .map_err(|e| Error::RustError(format!("Invalid alert_id format: {e}")))?;

  let row = client
    .query_typed_opt(
      "SELECT ad.user_id::text AS creator, ad.flock_id, ad.pigeon_id, f.org_id
       FROM alert_definitions ad
       LEFT JOIN pigeons p ON p.id = ad.pigeon_id
       JOIN flocks f ON f.id = COALESCE(ad.flock_id, p.flock_id)
       WHERE ad.id = $1;",
      &[(&alert_id, Type::UUID)],
    )
    .await
    .map_err(|e| {
      console_error!("Alert authorization query error: {e}");
      Error::RustError("Internal Server Error".into())
    })?;
  let Some(row) = row else {
    return Ok(None);
  };

  let org_id: Option<Uuid> = row.get("org_id");
  let allowed = match org_id {
    None => row.get::<_, &str>("creator") == principal.user_id,
    Some(org) => principal
      .org_role(&org)
      .is_some_and(|role| role != OrgRole::Viewer),
  };
  if !allowed {
    return Ok(None);
  }

  // The table's own CHECK constraint guarantees exactly one is set; the
  // empty-pigeon fallback mirrors `AlertDefinitionRow`'s conversion.
  let scope = match (row.get("pigeon_id"), row.get("flock_id")) {
    (Some(id), _) => AlertScope::Pigeon(id),
    (None, Some(id)) => AlertScope::Flock(id),
    (None, None) => AlertScope::Pigeon(String::new()),
  };
  Ok(Some(AlertAccess { alert_id, scope }))
}

/// Creates a pigeon-scoped alert definition. Takes a `PigeonAccess` proof
/// (not a bare `pigeon_id`) -- only constructible via `check_pigeon_authz`,
/// which is what actually confirmed this user can act on this pigeon, same
/// guard `query_telemetry_history_for_pigeon` already requires.
pub async fn create_pigeon_alert(
  client: &Client,
  access: &PigeonAccess,
  user_id_str: &str,
  req: &capsules::AlertDefinitionCreateRequest,
) -> Result<AlertDefinition> {
  ensure_alert_tables(client).await?;

  let user_uuid = Uuid::parse_str(user_id_str)
    .map_err(|e| Error::RustError(format!("Invalid X-User-Id format: {e}")))?;
  let pigeon_id = access.pigeon_id();
  let condition_json = serde_json::to_string(&req.condition).unwrap_or_else(|_| "{}".to_string());
  let channel_json = serde_json::to_string(&req.channel).unwrap_or_else(|_| "{}".to_string());
  let severity_str = req.severity.as_str();
  let notes = normalized_notes(req.notes.as_deref());

  let row = client
    .query_typed_one(
      &format!(
        "INSERT INTO alert_definitions
           (user_id, pigeon_id, name, condition, severity, channel, notes)
         VALUES ($1, $2, $3, $4::jsonb, $5, $6::jsonb, $7)
         RETURNING {ALERT_DEFINITION_COLUMNS};"
      ),
      &[
        (&user_uuid, Type::UUID),
        (&pigeon_id, Type::TEXT),
        (&req.name, Type::TEXT),
        (&condition_json, Type::TEXT),
        (&severity_str, Type::TEXT),
        (&channel_json, Type::TEXT),
        (&notes, Type::TEXT),
      ],
    )
    .await
    .map_err(|e| {
      console_error!("Alert definition insert error (pigeon scope): {e}");
      Error::RustError("Internal Server Error".into())
    })?;

  Ok(AlertDefinition::from(row_to_alert_definition_row(&row)))
}

/// Creates a flock-scoped alert definition. Takes a `FlockAccess` proof --
/// same "caller must have already checked" guard as `list_flock_firmware`
/// (`helpers/firmware.rs`), applied here to alert creation.
pub async fn create_flock_alert(
  client: &Client,
  access: &FlockAccess,
  user_id_str: &str,
  req: &capsules::AlertDefinitionCreateRequest,
) -> Result<AlertDefinition> {
  ensure_alert_tables(client).await?;

  let user_uuid = Uuid::parse_str(user_id_str)
    .map_err(|e| Error::RustError(format!("Invalid X-User-Id format: {e}")))?;
  let flock_uuid = Uuid::parse_str(access.flock_id())
    .map_err(|e| Error::RustError(format!("Invalid flock_id format: {e}")))?;
  let condition_json = serde_json::to_string(&req.condition).unwrap_or_else(|_| "{}".to_string());
  let channel_json = serde_json::to_string(&req.channel).unwrap_or_else(|_| "{}".to_string());
  let severity_str = req.severity.as_str();
  let notes = normalized_notes(req.notes.as_deref());

  let row = client
    .query_typed_one(
      &format!(
        "INSERT INTO alert_definitions
           (user_id, flock_id, name, condition, severity, channel, notes)
         VALUES ($1, $2, $3, $4::jsonb, $5, $6::jsonb, $7)
         RETURNING {ALERT_DEFINITION_COLUMNS};"
      ),
      &[
        (&user_uuid, Type::UUID),
        (&flock_uuid, Type::UUID),
        (&req.name, Type::TEXT),
        (&condition_json, Type::TEXT),
        (&severity_str, Type::TEXT),
        (&channel_json, Type::TEXT),
        (&notes, Type::TEXT),
      ],
    )
    .await
    .map_err(|e| {
      console_error!("Alert definition insert error (flock scope): {e}");
      Error::RustError("Internal Server Error".into())
    })?;

  Ok(AlertDefinition::from(row_to_alert_definition_row(&row)))
}

/// Backs `GET /pigeons/:pigeon_id/alerts`. Only returns alerts scoped
/// directly to this pigeon -- flock-scoped alerts covering this pigeon are
/// not inlined here; the dashboard's flock-level alerts tab is where a
/// flock-scoped alert is expected to show up instead.
pub async fn list_pigeon_alerts(
  client: &Client,
  access: &PigeonAccess,
) -> Result<Vec<AlertDefinition>> {
  ensure_alert_tables(client).await?;

  let pigeon_id = access.pigeon_id();
  let rows = client
    .query_typed(
      &format!(
        "SELECT {ALERT_DEFINITION_COLUMNS} FROM alert_definitions WHERE pigeon_id = $1 ORDER BY created_at DESC;"
      ),
      &[(&pigeon_id, Type::TEXT)],
    )
    .await
    .map_err(|e| {
      console_error!("Alert definition list error (pigeon scope): {e}");
      Error::RustError("Internal Server Error".into())
    })?;

  Ok(
    rows
      .iter()
      .map(row_to_alert_definition_row)
      .map(AlertDefinition::from)
      .collect(),
  )
}

/// Backs `GET /flocks/:flock_id/alerts`.
pub async fn list_flock_alerts(
  client: &Client,
  access: &FlockAccess,
) -> Result<Vec<AlertDefinition>> {
  ensure_alert_tables(client).await?;

  let flock_uuid = Uuid::parse_str(access.flock_id())
    .map_err(|e| Error::RustError(format!("Invalid flock_id format: {e}")))?;
  let rows = client
    .query_typed(
      &format!(
        "SELECT {ALERT_DEFINITION_COLUMNS} FROM alert_definitions WHERE flock_id = $1 ORDER BY created_at DESC;"
      ),
      &[(&flock_uuid, Type::UUID)],
    )
    .await
    .map_err(|e| {
      console_error!("Alert definition list error (flock scope): {e}");
      Error::RustError("Internal Server Error".into())
    })?;

  Ok(
    rows
      .iter()
      .map(row_to_alert_definition_row)
      .map(AlertDefinition::from)
      .collect(),
  )
}

/// Backs `GET /pigeons/:pigeon_id/alerts/state` -- the current fired/ok
/// status of every alert scoped directly to this pigeon (design doc §2.3,
/// gap G3). Same scope restriction as `list_pigeon_alerts`: flock-scoped
/// alerts that happen to cover this pigeon are not included here either,
/// so a caller wanting both reads `list_pigeon_alerts`/`list_flock_alerts`
/// (or their `/state` counterparts) side by side, same as the existing
/// pair. A definition the evaluator has never run against has no
/// `alert_state` row yet and so is simply absent from this list -- callers
/// counting firing alerts don't need a special case for "never evaluated",
/// since an absent row can't be `Firing`.
pub async fn list_pigeon_alert_state(
  client: &Client,
  access: &PigeonAccess,
) -> Result<Vec<AlertState>> {
  ensure_alert_tables(client).await?;

  let pigeon_id = access.pigeon_id();
  let rows = client
    .query_typed(
      "SELECT s.alert_definition_id, s.pigeon_id, s.status, s.first_true_at, s.last_notified_at
       FROM alert_state s
       JOIN alert_definitions d ON d.id = s.alert_definition_id
       WHERE d.pigeon_id = $1;",
      &[(&pigeon_id, Type::TEXT)],
    )
    .await
    .map_err(|e| {
      console_error!("Alert state list error (pigeon scope): {e}");
      Error::RustError("Internal Server Error".into())
    })?;

  Ok(rows.iter().map(row_to_alert_state).collect())
}

/// Backs `GET /flocks/:flock_id/alerts/state`. A flock-scoped alert can
/// carry several rows here -- one per pigeon in the flock the evaluator has
/// run it against, since it fires/clears independently per pigeon (see
/// `capsules::AlertState`'s doc comment) -- so this is not 1:1 with
/// `list_flock_alerts`'s definition count. Counting `Firing` rows is what a
/// fleet/flock "open alerts" KPI wants, not counting definitions.
pub async fn list_flock_alert_state(
  client: &Client,
  access: &FlockAccess,
) -> Result<Vec<AlertState>> {
  ensure_alert_tables(client).await?;

  let flock_uuid = Uuid::parse_str(access.flock_id())
    .map_err(|e| Error::RustError(format!("Invalid flock_id format: {e}")))?;
  let rows = client
    .query_typed(
      "SELECT s.alert_definition_id, s.pigeon_id, s.status, s.first_true_at, s.last_notified_at
       FROM alert_state s
       JOIN alert_definitions d ON d.id = s.alert_definition_id
       WHERE d.flock_id = $1;",
      &[(&flock_uuid, Type::UUID)],
    )
    .await
    .map_err(|e| {
      console_error!("Alert state list error (flock scope): {e}");
      Error::RustError("Internal Server Error".into())
    })?;

  Ok(rows.iter().map(row_to_alert_state).collect())
}

/// Backs the public, unauthenticated `GET /demo/pigeons/:pigeon_id/alerts`.
///
/// The column list is deliberately not `ALERT_DEFINITION_COLUMNS`: this
/// response goes to anyone who asks, so `user_id` (an account UUID) and
/// `channel` (an `AlertChannel::Email` holding a real address) are never
/// read out of the database on this path at all. Nothing between here and
/// the response body holds a value it has to remember not to serialize.
///
/// Pigeon-scoped definitions only, though a flock-scoped alert can govern
/// this pigeon too: a flock alert is shared configuration, so publishing it
/// here would describe a rule covering pigeons that are not on the demo
/// allowlist. Disabled definitions are excluded for a different reason —
/// the demo's whole claim is that the platform is really enforcing the line
/// on the chart, and a disabled alert is a threshold nothing checks.
///
/// The `LEFT JOIN` is what makes an alert that has never been evaluated
/// report `Ok` rather than vanishing from the list.
pub async fn list_demo_pigeon_alerts(
  client: &Client,
  access: &PigeonAccess,
) -> Result<Vec<DemoAlert>> {
  ensure_alert_tables(client).await?;

  let pigeon_id = access.pigeon_id();
  let rows = client
    .query_typed(
      "SELECT d.name, d.condition::text AS condition, d.severity,
              COALESCE(s.status, 'ok') AS status
       FROM alert_definitions d
       LEFT JOIN alert_state s
         ON s.alert_definition_id = d.id AND s.pigeon_id = $1
       WHERE d.pigeon_id = $1 AND d.enabled = true
       ORDER BY d.created_at DESC;",
      &[(&pigeon_id, Type::TEXT)],
    )
    .await
    .map_err(|e| {
      console_error!("Demo alert list error: {e}");
      Error::RustError("Internal Server Error".into())
    })?;

  Ok(
    rows
      .iter()
      .map(|row| {
        let condition_json: String = row.get("condition");
        let severity: String = row.get("severity");
        let status: String = row.get("status");

        DemoAlert::project(
          row.get("name"),
          severity.parse().unwrap_or_default(),
          status.parse().unwrap_or_default(),
          &serde_json::from_str(&condition_json).unwrap_or_default(),
        )
      })
      .collect(),
  )
}

/// Backs `PUT /alerts/:alert_id` -- `COALESCE`/partial-update semantics,
/// same convention as `PigeonUpdateRequest`'s DO-side handler: an omitted
/// field keeps its current value.
pub async fn update_alert_definition(
  client: &Client,
  access: &AlertAccess,
  req: &AlertDefinitionUpdateRequest,
) -> Result<AlertDefinition> {
  ensure_alert_tables(client).await?;

  let condition_json = req
    .condition
    .as_ref()
    .map(|c| serde_json::to_string(c).unwrap_or_else(|_| "{}".to_string()));
  let channel_json = req
    .channel
    .as_ref()
    .map(|c| serde_json::to_string(c).unwrap_or_else(|_| "{}".to_string()));
  let severity_str = req.severity.map(|s| s.as_str().to_string());
  let alert_id = access.alert_id();
  // Notes need the submitted/omitted distinction COALESCE cannot express:
  // an omitted `notes` keeps what is stored, an empty one clears it.
  let notes_submitted = req.notes.is_some();
  let notes = normalized_notes(req.notes.as_deref());

  let row = client
    .query_typed_one(
      &format!(
        "UPDATE alert_definitions SET
           name = COALESCE($2, name),
           condition = COALESCE($3::jsonb, condition),
           severity = COALESCE($4, severity),
           channel = COALESCE($5::jsonb, channel),
           enabled = COALESCE($6, enabled),
           notes = CASE WHEN $7 THEN $8 ELSE notes END,
           updated_at = now()
         WHERE id = $1
         RETURNING {ALERT_DEFINITION_COLUMNS};"
      ),
      &[
        (&alert_id, Type::UUID),
        (&req.name, Type::TEXT),
        (&condition_json, Type::TEXT),
        (&severity_str, Type::TEXT),
        (&channel_json, Type::TEXT),
        (&req.enabled, Type::BOOL),
        (&notes_submitted, Type::BOOL),
        (&notes, Type::TEXT),
      ],
    )
    .await
    .map_err(|e| {
      console_error!("Alert definition update error: {e}");
      Error::RustError("Internal Server Error".into())
    })?;

  Ok(AlertDefinition::from(row_to_alert_definition_row(&row)))
}

/// Backs `DELETE /alerts/:alert_id`. `alert_state` rows cascade via the
/// table's own `ON DELETE CASCADE` FK.
pub async fn delete_alert_definition(client: &Client, access: &AlertAccess) -> Result<()> {
  ensure_alert_tables(client).await?;

  client
    .execute_typed(
      "DELETE FROM alert_definitions WHERE id = $1;",
      &[(&access.alert_id(), Type::UUID)],
    )
    .await
    .map_err(|e| {
      console_error!("Alert definition delete error: {e}");
      Error::RustError("Internal Server Error".into())
    })?;

  Ok(())
}

/// Evaluation hook -- called alongside `write_telemetry_default_batch` at
/// each of its three call sites (`queue.rs::store_and_alert`,
/// `objects/pigeons.rs::handle_ws_telemetry`/`report_telemetry_device`),
/// NOT only from `queue.rs`: `queue.rs` alone misses dev entirely (no
/// queue bound) and always misses WS-telemetry. Best-effort: every
/// failure is logged, never propagated to fail the caller's own
/// (already-succeeded) primary write.
///
/// Resolves every enabled alert definition scoped either directly to this
/// pigeon or to the flock it belongs to (one query, via a LEFT JOIN
/// against `pigeons` rather than a second round trip to resolve
/// `flock_id` first). `Threshold` and `RateOfChange` conditions are
/// evaluated here -- see `AlertCondition`'s doc comment in `capsules` for
/// why `DeviceState`/`MissingReport` are no-ops in this hook (evaluated
/// instead by `evaluate_scheduled_alerts` below, the Cron-Trigger-driven
/// sweep). `previous` is each reported key's prior value + timestamp,
/// captured by `merge_batch` before the merge overwrote it -- the only
/// input `RateOfChange` needs that `Threshold` doesn't. The batched form,
/// and the one that holds the evaluation loop -- a single report is a
/// batch of one.
///
/// An alert has to see what a batch actually contains. A device buffering
/// ten minutes of readings and sending them together must trip the same
/// alerts, at the same points, as the device next to it sending each
/// reading as it takes it; evaluating only the batch's final values would
/// make a spike that rose and fell inside one batch invisible, and would
/// hand `RateOfChange` a single jump where the device recorded a gradual
/// climb. So this walks the batch chronologically, evaluating every
/// definition against every reading, with each reading's own timestamp
/// driving the debounce window.
///
/// What it does NOT do is call the transition machinery once per reading.
/// The definitions are fetched once for the whole batch, and a transition
/// is applied only at the first and last reading of each run of equal
/// truth. That is enough to reproduce the sequential outcome: the first
/// evaluation of a true run opens the debounce window and the last one
/// closes it, which is exactly the pair of calls a stream of separate
/// reports would have used to fire. It costs two round trips for a batch
/// that holds steady rather than sixty-four, which is the whole reason the
/// batch is worth sending.
///
/// The one visible difference from sequential arrival: a transition lands
/// on the last reading of its run rather than the earliest reading that
/// satisfied the debounce or the resolve hold, so the mail quotes and
/// `last_notified_at` records that reading. `RateOfChange`'s resolve hold
/// counts from its last step, which is the close of a true run and so is
/// exact, as is its fire on a run's first reading; there is no re-notify.
/// It costs an approximate timestamp and saves the round trips.
///
/// A suspended pigeon (`pigeons.suspended_at` set) matches no definition
/// here, which covers every ingress path in one place since all three call
/// this function.
pub async fn check_telemetry_alerts_batch(
  env: &Env,
  pigeon_id: &str,
  readings: &[ResolvedReading],
) -> Result<()> {
  if readings.iter().all(|reading| reading.metrics.is_empty()) {
    return Ok(());
  }

  let client = get_db_client(env).await?;
  ensure_alert_tables(&client).await?;

  let rows = client
    .query_typed(
      &format!(
        "SELECT ad.id, ad.user_id, ad.flock_id, ad.pigeon_id, ad.name,
                ad.condition::text AS condition, ad.severity,
                ad.channel::text AS channel, ad.notes, ad.enabled, ad.created_at,
                ad.updated_at
         FROM alert_definitions ad
         LEFT JOIN pigeons p ON p.id = $1
         WHERE ad.enabled = true
           AND p.suspended_at IS NULL
           AND (ad.pigeon_id = $1 OR (ad.flock_id IS NOT NULL AND ad.flock_id = p.flock_id));"
      ),
      &[(&pigeon_id, Type::TEXT)],
    )
    .await
    .map_err(|e| {
      console_error!("Alert definition lookup failed for pigeon {pigeon_id}: {e}");
      Error::RustError("Internal Server Error".into())
    })?;

  for row in &rows {
    let def = AlertDefinition::from(row_to_alert_definition_row(row));

    for (at_secs, is_true, observation) in batch_transitions(&def.condition, readings) {
      let at = OffsetDateTime::from_unix_timestamp(at_secs).unwrap_or(OffsetDateTime::now_utc());
      if let Err(e) =
        apply_alert_transition(&client, env, &def, pigeon_id, is_true, &observation, at).await
      {
        console_error!(
          "Alert transition failed for definition {} / pigeon {pigeon_id}: {e}",
          def.id
        );
      }
    }
  }

  Ok(())
}

/// The decided readings of a batch that one definition's state machine has to see, in order.
///
/// Only the readings the definition can actually be decided against count: a reading missing the
/// key, or carrying a non-numeric value for it, says nothing about the condition either way and
/// must not be read as a recovery.
fn batch_transitions(
  condition: &AlertCondition,
  readings: &[ResolvedReading],
) -> Vec<(i64, bool, AlertObservation)> {
  let evaluated: Vec<(i64, bool, AlertObservation)> = readings
    .iter()
    .filter_map(|reading| {
      evaluate_ingest_condition(condition, reading)
        .map(|(is_true, observation)| (reading.at_secs, is_true, observation))
    })
    .collect();
  transitions_to_apply(&evaluated)
}

/// Which of a batch's decided readings actually need a trip through the
/// transition machinery: the first and the last reading of every run of
/// equal truth, whether the next run or the batch's end closes it.
///
/// Those two are what the state machine needs and all it needs. Opening a
/// run records when it began; closing it is what compares that against
/// the debounce window or the resolve hold. Everything between the two
/// would re-read and rewrite the same row to reach the same conclusion,
/// which for a device buffering sixty-four readings is sixty-two round
/// trips spent to change nothing. Whatever rides along with each verdict
/// (the observation the notification will quote) is carried through
/// untouched.
fn transitions_to_apply<T: Clone>(evaluated: &[(i64, bool, T)]) -> Vec<(i64, bool, T)> {
  let mut out = Vec::new();

  for (index, reading) in evaluated.iter().enumerate() {
    let opens = index == 0 || evaluated[index - 1].1 != reading.1;
    let closes = evaluated
      .get(index + 1)
      .is_none_or(|next| next.1 != reading.1);
    if opens || closes {
      out.push(reading.clone());
    }
  }

  out
}

/// One reading against one condition: the verdict plus what was observed
/// when the reading decides it, `None` when it says nothing -- the key is
/// absent, its value is not a number, or the condition is one of the
/// absence-of-signal kinds that only the scheduled sweep can decide (see
/// `AlertCondition`'s doc comment in `capsules`, and
/// `evaluate_scheduled_alerts` below). The observation is what lets the
/// notification quote the value next to the threshold it crossed.
fn evaluate_ingest_condition(
  condition: &AlertCondition,
  reading: &ResolvedReading,
) -> Option<(bool, AlertObservation)> {
  match condition {
    AlertCondition::Threshold {
      key,
      comparator,
      value,
      ..
    } => {
      let observed = reading.metrics.get(key)?.parse::<f64>().ok()?;
      Some((
        comparator.evaluate(observed, *value),
        AlertObservation::Value { observed },
      ))
    }
    AlertCondition::RateOfChange {
      key,
      max_delta,
      window_secs,
    } => {
      let observed = reading.metrics.get(key)?.parse::<f64>().ok()?;
      // No previous entry for this key -- either this pigeon's first-ever
      // report of it, or the previous value wasn't numeric. Either way,
      // nothing to diff against yet, so this can never fire on a first
      // reading (capsules::AlertCondition::RateOfChange's own doc
      // comment). Inside a batch the previous entry is the reading before
      // this one, so a climb is measured step by step.
      let prev = reading.previous.as_ref()?.get(key)?;
      let prev_value = prev.value.parse::<f64>().ok()?;

      if let Some(window) = window_secs {
        let gap_secs = reading.at_secs - prev.reported_at;
        if gap_secs > *window {
          // The two samples are too far apart in time to call their
          // difference a "rate" of anything (e.g. resuming after a long
          // silence at a very different reading is not a spike) -- say
          // nothing rather than fire.
          return None;
        }
      }

      Some((
        (observed - prev_value).abs() > *max_delta,
        AlertObservation::Change {
          previous: prev_value,
          observed,
        },
      ))
    }
    // DeviceState/MissingReport (and any future absence-of-signal
    // variant) aren't ingest-evaluable here.
    AlertCondition::DeviceState { .. } | AlertCondition::MissingReport { .. } => None,
  }
}

/// Cron-Trigger-driven scheduled evaluator -- the counterpart to
/// `check_telemetry_alerts_batch` above for the two condition types that can't
/// be decided at ingest time: an ingest event arriving is itself proof
/// the pigeon is online, so "went offline/stale" (`DeviceState`) and
/// "nothing has arrived in N seconds" (`MissingReport`) both have to be
/// polled on a timer instead. Wired up via `wrangler.toml`'s `[triggers]
/// crons` and `src/scheduled.rs`'s `#[event(scheduled)]` handler, which
/// just calls this and logs whatever it returns -- best-effort/logged
/// throughout; a failure here must never panic the scheduled invocation.
///
/// Deliberately does NOT fan out to every matching pigeon's own Durable
/// Object -- same reasoning against per-DO fan-out for cross-pigeon
/// queries as `docs/design/tenancy-isolation.md`. "Last seen" here is
/// resolved entirely from Postgres, via `resolve_pigeon_last_seen` below:
/// `pigeon_shadow.updated_at` (filtered through
/// `connection_state::has_never_reported`, same rule `fancier`'s
/// `PigeonView` already applies), the newest `pigeon_telemetry_history`
/// row and the forwarded-report stamp merge into the pigeon's last
/// *report*, which `MissingReport` judges. `DeviceState` judges its last
/// *contact*: the report merged with `pigeons.last_seen_at`, so a device
/// that only polls or downloads firmware is not Offline. Both go
/// through the same `connection_state::classify`/`latest_of` this crate
/// shares with `fancier`'s connection badge (`capsules::connection_state`).
/// The Postgres stamp trails the device by up to a minute and Hyperdrive's
/// read cache by up to another, so a sweep can see contact about two
/// minutes late.
///
/// Known gap, documented rather than silently accepted: a pigeon with a
/// user-configured `telemetry_endpoint` never gets a row in
/// `pigeon_telemetry_history` -- its reports go to that endpoint's target
/// instead of Postgres/Greptime history, so this sweep can only see its
/// shadow signal. Good enough for a v1 scheduled evaluator; a future
/// iteration could also consult Greptime the way
/// `query_greptime_history_for_pigeons` already does for the dashboard's
/// own history routes.
pub async fn evaluate_scheduled_alerts(env: &Env) -> Result<()> {
  let client = get_db_client(env).await?;
  ensure_alert_tables(&client).await?;

  // The jsonb `?` "does this top-level key exist" operator matches
  // AlertCondition's externally-tagged serde encoding exactly (a
  // `DeviceState` value serializes to `{"DeviceState": {...}}`) -- same
  // idea as the `ad.pigeon_id = $1 OR ...` scoping check
  // check_telemetry_alerts_batch already does, just expressed against the JSON
  // shape instead of a plain column.
  let rows = client
    .query_typed(
      &format!(
        "SELECT {ALERT_DEFINITION_COLUMNS} FROM alert_definitions
         WHERE enabled = true
           AND (condition ? 'DeviceState' OR condition ? 'MissingReport');"
      ),
      &[],
    )
    .await
    .map_err(|e| {
      console_error!("Scheduled alert eval: definition lookup failed: {e}");
      Error::RustError("Internal Server Error".into())
    })?;

  let now = OffsetDateTime::now_utc();

  for row in &rows {
    let def = AlertDefinition::from(row_to_alert_definition_row(row));

    let pigeon_ids = match resolve_scope_pigeon_ids(&client, &def.scope).await {
      Ok(ids) => ids,
      Err(e) => {
        console_error!(
          "Scheduled alert eval: scope resolution failed for definition {}: {e}",
          def.id
        );
        continue;
      }
    };

    for pigeon_id in pigeon_ids {
      let seen = match resolve_pigeon_last_seen(&client, &pigeon_id).await {
        // An operator's hold: nothing is decided, so nothing fires or clears.
        Ok(Some(seen)) if seen.suspended => continue,
        Ok(Some(seen)) => seen,
        // No pigeon_shadow row -- e.g. the pigeon was deleted between the
        // scope resolution above and this lookup. Nothing to evaluate.
        Ok(None) => continue,
        Err(e) => {
          console_error!(
            "Scheduled alert eval: last-seen lookup failed for definition {} / pigeon {pigeon_id}: {e}",
            def.id
          );
          continue;
        }
      };

      let Some((is_true, last_seen)) = condition_holds(&def.condition, &seen, now) else {
        continue;
      };

      let observation = AlertObservation::Silence { last_seen };
      if let Err(e) =
        apply_alert_transition(&client, env, &def, &pigeon_id, is_true, &observation, now).await
      {
        console_error!(
          "Scheduled alert eval: transition failed for definition {} / pigeon {pigeon_id}: {e}",
          def.id
        );
      }
    }
  }

  Ok(())
}

/// Every pigeon_id a `DeviceState`/`MissingReport` definition's scope
/// resolves to -- `Pigeon` is trivially itself; `Flock` needs a lookup
/// since a flock-scoped alert fires/clears independently per pigeon
/// currently in it (`capsules::AlertScope`'s own doc comment). No
/// ownership re-check here, unlike `helpers::telemetry::get_flock_pigeon_ids`
/// (which gates a *user's* dashboard request) -- this runs from the
/// scheduled sweep, not on behalf of any one user, and the definition was
/// already created through an owner-gated route
/// (`create_flock_alert`/`create_pigeon_alert`, both take an
/// already-checked `FlockAccess`/`PigeonAccess`), so re-deriving ownership
/// here would just re-answer a question already settled at creation time.
/// Suspended pigeons are left out of the flock list so the sweep spends no
/// round trip on them; a pigeon-scoped definition on one is skipped on its
/// `PigeonLastSeen` instead.
async fn resolve_scope_pigeon_ids(client: &Client, scope: &AlertScope) -> Result<Vec<String>> {
  match scope {
    AlertScope::Pigeon(pigeon_id) => Ok(vec![pigeon_id.clone()]),
    AlertScope::Flock(flock_id) => {
      let rows = client
        .query_typed(
          "SELECT id FROM pigeons WHERE flock_id = $1 AND suspended_at IS NULL;",
          &[(flock_id, Type::UUID)],
        )
        .await
        .map_err(|e| {
          console_error!(
            "Scheduled alert eval: flock pigeon lookup failed for flock {flock_id}: {e}"
          );
          Error::RustError("Internal Server Error".into())
        })?;
      Ok(rows.into_iter().map(|row| row.get("id")).collect())
    }
  }
}

/// One pigeon's merged "last seen" signals + its own reporting cadence, as
/// resolved from Postgres for `evaluate_scheduled_alerts` -- see that
/// function's doc comment for the merge rule and its documented gap
/// (telemetry-endpoint-forwarding pigeons).
struct PigeonLastSeen {
  /// Newest report: a shadow report-back, a stored telemetry row, a forwarded report.
  last_report: Option<OffsetDateTime>,
  /// `pigeons.last_seen_at`: every accepted device contact, polls included.
  last_seen_at: Option<OffsetDateTime>,
  interval_secs: Option<i64>,
  /// An operator holds this pigeon out of evaluation (`pigeons.suspended_at`).
  suspended: bool,
}

/// Whether a scheduled condition holds for one pigeon at `now`, with the signal it judged (which
/// the alert mail reports as last seen); `None` for the ingest-time conditions.
fn condition_holds(
  condition: &AlertCondition,
  seen: &PigeonLastSeen,
  now: OffsetDateTime,
) -> Option<(bool, Option<OffsetDateTime>)> {
  match condition {
    AlertCondition::DeviceState {
      state,
      min_duration_secs,
    } => {
      let last_seen = connection_state::latest_of([seen.last_report, seen.last_seen_at]);
      let contact = connection_state::contact_until(seen.last_seen_at, seen.last_report);
      let classified = connection_state::classify(contact, seen.interval_secs, now);
      let target = match state {
        ConnectionStateKind::Offline => ConnectionState::Offline,
        ConnectionStateKind::Stale => ConnectionState::Stale,
      };
      let mut matched = classified == target;
      if matched && let Some(min_secs) = min_duration_secs {
        // The state began when the silence crossed its threshold, not when the silence began.
        let (stale_after, offline_after) = connection_state::thresholds(seen.interval_secs);
        let entered_after = match state {
          ConnectionStateKind::Offline => offline_after,
          ConnectionStateKind::Stale => stale_after,
        };
        let held_secs = contact
          .map(|t| (now - t).whole_seconds() - entered_after)
          .unwrap_or(i64::MAX);
        matched = held_secs >= *min_secs;
      }
      Some((matched, last_seen))
    }
    // Judged on reports, not contact: a device that polls but has stopped reporting is the
    // stall this condition exists to catch.
    AlertCondition::MissingReport { max_silence_secs } => {
      let last_seen = seen.last_report;
      let silent = last_seen.is_none_or(|t| (now - t).whole_seconds() >= *max_silence_secs);
      Some((silent, last_seen))
    }
    // The sweep only ever selects DeviceState/MissingReport definitions, but the match stays
    // exhaustive rather than reaching for a wildcard arm that would swallow a future variant.
    AlertCondition::Threshold { .. } | AlertCondition::RateOfChange { .. } => None,
  }
}

/// Resolves one pigeon's shadow + telemetry-history state in a single
/// round trip: `pigeon_shadow` for `current_version`/`current_config`
/// (feeding `has_never_reported`/`telemetry_interval_secs`) and
/// `updated_at`, LEFT JOINed against a `MAX(reported_at)` aggregate over
/// `pigeon_telemetry_history` for this pigeon (an aggregate with no
/// `GROUP BY` always returns exactly one row, even when zero telemetry
/// rows match, so `ON true` always finds a match -- this can only return
/// `Ok(None)` when `pigeon_shadow` itself has no row, i.e. an already
/// (or concurrently) deleted pigeon). Returns `Ok(Some(_))` with both
/// signals `None` for a pigeon that has genuinely never been heard from,
/// matching `classify`'s own `Unknown` handling.
async fn resolve_pigeon_last_seen(
  client: &Client,
  pigeon_id: &str,
) -> Result<Option<PigeonLastSeen>> {
  let row = client
    .query_typed_opt(
      "SELECT s.current_version, s.current_config::text AS current_config,
              s.updated_at AS shadow_updated_at, t.last_at, p.last_forwarded_at,
              p.suspended_at, p.last_seen_at
       FROM pigeon_shadow s
       LEFT JOIN pigeons p ON p.id = s.id
       LEFT JOIN (
         SELECT MAX(reported_at) AS last_at
         FROM pigeon_telemetry_history
         WHERE pigeon_id = $1
       ) t ON true
       WHERE s.id = $1;",
      &[(&pigeon_id, Type::TEXT)],
    )
    .await
    .map_err(|e| {
      console_error!("Scheduled alert eval: last-seen lookup failed for pigeon {pigeon_id}: {e}");
      Error::RustError("Internal Server Error".into())
    })?;

  let Some(row) = row else {
    return Ok(None);
  };

  let current_version: i32 = row.get("current_version");
  let current_config_raw: String = row.get("current_config");
  let shadow_updated_at: i64 = row.get("shadow_updated_at");
  let telemetry_last_at: Option<OffsetDateTime> = row.get("last_at");
  // A pigeon forwarding to its own `telemetry_endpoint` writes no history,
  // so this stamp is the only signal its reports leave behind.
  let last_forwarded_at: Option<OffsetDateTime> = row.get("last_forwarded_at");
  let suspended_at: Option<OffsetDateTime> = row.get("suspended_at");
  // Every accepted device contact, polls included, at most a minute behind the device.
  let last_seen_at: Option<OffsetDateTime> = row.get("last_seen_at");

  let config = JsonString::new(current_config_raw).ok();

  let shadow_last_seen = config
    .as_ref()
    .filter(|c| !connection_state::has_never_reported(current_version, c))
    .and_then(|_| OffsetDateTime::from_unix_timestamp(shadow_updated_at).ok());

  let interval_secs = config
    .as_ref()
    .and_then(connection_state::telemetry_interval_secs);

  let last_report =
    connection_state::latest_of([shadow_last_seen, telemetry_last_at, last_forwarded_at]);
  Ok(Some(PigeonLastSeen {
    last_report,
    last_seen_at,
    interval_secs,
    suspended: suspended_at.is_some(),
  }))
}

/// Puts every `alert_state` row for one pigeon back to `ok` with no
/// transition: suspending is an operator's decision, not a recovery, so no
/// email goes out and `last_notified_at` keeps recording the last mail that
/// was actually sent. The first evaluation after resume starts a fresh
/// episode, so a condition still true then fires again with a new mail.
pub async fn reset_pigeon_alert_state(client: &Client, pigeon_id: &str) -> Result<()> {
  ensure_alert_tables(client).await?;

  client
    .execute_typed(
      "UPDATE alert_state SET status = 'ok', first_true_at = NULL WHERE pigeon_id = $1;",
      &[(&pigeon_id, Type::TEXT)],
    )
    .await
    .map_err(|e| {
      console_error!("Alert state reset failed for pigeon {pigeon_id}: {e}");
      Error::RustError("Internal Server Error".into())
    })?;

  Ok(())
}

/// Whether a condition that is currently true should fire on this
/// observation. `first_true_at` is when the current true episode began, or
/// `None` when this observation starts it.
///
/// `MissingReport` names its own silence window, so that window *is* the
/// debounce and it fires on the first observation crossing it. Waiting out
/// `ALERT_DEBOUNCE_SECS` on top would add a whole sweep period to every
/// window an operator configures, since the sweep samples far more coarsely
/// than the debounce it is checked against. `RateOfChange` is a step between
/// two reports, which the next report can only confirm by stepping again,
/// so it fires on the step. `Threshold` and `DeviceState` describe a point
/// sample with no duration of its own and keep the fixed window, unless a
/// `Threshold` names its own `hold_secs`: a key reported once per boot has
/// no later reading to confirm it, so only a hold of 0 can fire it.
fn should_fire_now(
  condition: &AlertCondition,
  first_true_at: Option<OffsetDateTime>,
  now: OffsetDateTime,
) -> bool {
  let debounce = match condition {
    AlertCondition::MissingReport { .. } | AlertCondition::RateOfChange { .. } => 0,
    AlertCondition::Threshold { hold_secs, .. } => hold_secs.unwrap_or(ALERT_DEBOUNCE_SECS),
    AlertCondition::DeviceState { .. } => ALERT_DEBOUNCE_SECS,
  };
  (now - first_true_at.unwrap_or(now)).whole_seconds() >= debounce
}

/// Whether a firing condition holds its resolve for `ALERT_DEBOUNCE_SECS` after its last true
/// reading rather than resolving on its first false one.
///
/// A `RateOfChange` fires on the step and a `Threshold` with a `hold_secs` under the default on
/// any run that spans it, so a noisy key would otherwise mail a fire and a resolve for every
/// alternation (every 20 s for a 10 s reporter under a hold of 0), and counting from the fire
/// instead would still mail a pair every minute for as long as the noise lasts. The other
/// conditions earned their fire by holding at least the default, so their first false
/// observation resolves them.
fn holds_resolve(condition: &AlertCondition) -> bool {
  match condition {
    AlertCondition::RateOfChange { .. } => true,
    AlertCondition::Threshold { hold_secs, .. } => {
      hold_secs.is_some_and(|secs| secs < ALERT_DEBOUNCE_SECS)
    }
    AlertCondition::DeviceState { .. } | AlertCondition::MissingReport { .. } => false,
  }
}

/// Whether a firing condition that is no longer true should resolve now, given its last true
/// reading (see `holds_resolve`).
fn should_resolve_now(
  condition: &AlertCondition,
  last_true: Option<OffsetDateTime>,
  now: OffsetDateTime,
) -> bool {
  !holds_resolve(condition)
    || last_true.is_none_or(|at| (now - at).whole_seconds() >= ALERT_DEBOUNCE_SECS)
}

/// What one decided observation does to an `alert_state` row.
#[derive(Debug, PartialEq)]
enum Transition {
  /// Nothing to write.
  Stay,
  /// A true episode begins: record its start and wait out the debounce.
  Open,
  /// `Ok -> Firing` with a "fired" mail, storing `since` as the episode's start, or as the
  /// last true reading for a condition that `holds_resolve`.
  Fire { since: OffsetDateTime },
  /// A firing condition that `holds_resolve` read true again: restart its resolve hold here.
  Restep,
  /// A true episode ended before it fired: forget its start.
  Reset,
  /// `Firing -> Ok`, with a "resolved" mail.
  Resolve,
}

/// The lifecycle on `capsules::AlertStatus`'s doc comment, for a row in `status` whose
/// current true episode began at `first_true_at`, or, for a firing condition that
/// `holds_resolve`, whose latest true reading was then. There is no periodic re-notify, so
/// staying `Firing` while still true writes nothing, except that a condition that holds its
/// resolve writes each newer true reading to restart the hold: one `alert_state` write per such
/// reading while it fires, the price of one fire per noisy spell.
fn next_transition(
  condition: &AlertCondition,
  status: AlertStatus,
  first_true_at: Option<OffsetDateTime>,
  is_true: bool,
  now: OffsetDateTime,
) -> Transition {
  match (status, is_true) {
    // A resolve hold counts from the reading that fired, never from the episode's opening or
    // from one an earlier condition left open.
    (AlertStatus::Ok, true) if should_fire_now(condition, first_true_at, now) => Transition::Fire {
      since: if holds_resolve(condition) {
        now
      } else {
        first_true_at.unwrap_or(now)
      },
    },
    (AlertStatus::Ok, true) if first_true_at.is_none() => Transition::Open,
    (AlertStatus::Ok, false) if first_true_at.is_some() => Transition::Reset,
    (AlertStatus::Firing, true)
      if holds_resolve(condition) && first_true_at.is_none_or(|last_true| now > last_true) =>
    {
      Transition::Restep
    }
    (AlertStatus::Firing, false) if should_resolve_now(condition, first_true_at, now) => {
      Transition::Resolve
    }
    _ => Transition::Stay,
  }
}

/// One alert definition's `Ok`/`Firing` state machine for one pigeon.
/// Upserts a fresh `alert_state` row on first sight, then writes what
/// `next_transition` decides. Sends at most one email per transition
/// (fired or cleared).
async fn apply_alert_transition(
  client: &Client,
  env: &Env,
  def: &AlertDefinition,
  pigeon_id: &str,
  is_true: bool,
  observation: &AlertObservation,
  now: OffsetDateTime,
) -> Result<()> {
  let row = client
    .query_typed_one(
      "INSERT INTO alert_state (alert_definition_id, pigeon_id, status)
       VALUES ($1, $2, 'ok')
       ON CONFLICT (alert_definition_id, pigeon_id) DO UPDATE
         SET alert_definition_id = EXCLUDED.alert_definition_id
       RETURNING status, first_true_at;",
      &[(&def.id, Type::UUID), (&pigeon_id, Type::TEXT)],
    )
    .await
    .map_err(|e| {
      console_error!(
        "Alert state upsert failed for definition {} / pigeon {pigeon_id}: {e}",
        def.id
      );
      Error::RustError("Internal Server Error".into())
    })?;

  let status_str: String = row.get("status");
  let status: AlertStatus = status_str.parse().unwrap_or_default();
  let first_true_at: Option<OffsetDateTime> = row.get("first_true_at");

  match next_transition(&def.condition, status, first_true_at, is_true, now) {
    Transition::Stay => {}
    Transition::Open | Transition::Restep => {
      client
        .execute_typed(
          "UPDATE alert_state SET first_true_at = $3 WHERE alert_definition_id = $1 AND pigeon_id = $2;",
          &[(&def.id, Type::UUID), (&pigeon_id, Type::TEXT), (&now, Type::TIMESTAMPTZ)],
        )
        .await
        .map_err(|e| {
          console_error!("Alert state first_true_at write failed: {e}");
          Error::RustError("Internal Server Error".into())
        })?;
    }
    Transition::Fire { since } => {
      // `first_true_at` is written here too, for the episode that fires on
      // the same observation that starts it and never stamped one.
      client
        .execute_typed(
          "UPDATE alert_state SET status = 'firing', first_true_at = $3, last_notified_at = $4
           WHERE alert_definition_id = $1 AND pigeon_id = $2;",
          &[
            (&def.id, Type::UUID),
            (&pigeon_id, Type::TEXT),
            (&since, Type::TIMESTAMPTZ),
            (&now, Type::TIMESTAMPTZ),
          ],
        )
        .await
        .map_err(|e| {
          console_error!("Alert state fire transition failed: {e}");
          Error::RustError("Internal Server Error".into())
        })?;
      send_alert_email(env, client, def, pigeon_id, true, observation, now).await;
    }
    Transition::Reset => {
      client
        .execute_typed(
          "UPDATE alert_state SET first_true_at = NULL WHERE alert_definition_id = $1 AND pigeon_id = $2;",
          &[(&def.id, Type::UUID), (&pigeon_id, Type::TEXT)],
        )
        .await
        .map_err(|e| {
          console_error!("Alert state reset failed: {e}");
          Error::RustError("Internal Server Error".into())
        })?;
    }
    Transition::Resolve => {
      client
        .execute_typed(
          "UPDATE alert_state SET status = 'ok', first_true_at = NULL, last_notified_at = $3
           WHERE alert_definition_id = $1 AND pigeon_id = $2;",
          &[
            (&def.id, Type::UUID),
            (&pigeon_id, Type::TEXT),
            (&now, Type::TIMESTAMPTZ),
          ],
        )
        .await
        .map_err(|e| {
          console_error!("Alert state clear transition failed: {e}");
          Error::RustError("Internal Server Error".into())
        })?;
      send_alert_email(env, client, def, pigeon_id, false, observation, now).await;
    }
  }

  Ok(())
}

/// What one notification needs from Postgres, fetched in a single round
/// trip: who it goes to, and the names it should call the pigeon and its
/// flock by.
struct AlertMailContext {
  recipients: Vec<String>,
  pigeon_name: Option<String>,
  flock_id: Option<Uuid>,
  flock_name: Option<String>,
  /// The owning organization's zone, when the flock belongs to one. A
  /// personal flock has no organization and therefore no zone, so its
  /// notifications stay in UTC.
  timezone: Option<String>,
}

/// Resolves who an alert's notification email should go to: the channel's
/// own recipient list if it names anyone, otherwise [`OWNER_EMAILS`] of the
/// owning flock -- resolved via this definition's own `flock_id` if
/// flock-scoped, or via its pigeon's `flock_id` if pigeon-scoped. A
/// personal flock's `owner_email` is populated by `lib.rs`'s
/// `require_auth_session`/`helpers/flocks.rs` (`create_user_flock` on
/// create, `backfill_owner_email` opportunistically on `GET /flocks`) from
/// the session's own `identity.traits.email` -- a flock whose owner has
/// never authenticated since can still resolve to `None` here, and
/// `send_alert_email` logs that clearly rather than silently dropping the
/// notification. The same row carries the pigeon and flock names.
async fn resolve_alert_context(
  client: &Client,
  def: &AlertDefinition,
  pigeon_id: &str,
) -> AlertMailContext {
  let AlertChannel::Email { to } = &def.channel;

  const COLUMNS: &str = "f.id AS flock_id, f.name AS flock_name,
     p.name AS pigeon_name, o.timezone AS org_timezone,
     (SELECT string_agg(DISTINCT m.email, ',')
        FROM organization_members m
        WHERE m.org_id = f.org_id AND m.email IS NOT NULL) AS member_emails";

  let result = match &def.scope {
    AlertScope::Flock(flock_id) => {
      client
        .query_typed_opt(
          &format!(
            "SELECT {OWNER_EMAILS}, {COLUMNS}
             FROM flocks f
             LEFT JOIN pigeons p ON p.id = $2 AND p.flock_id = f.id
             LEFT JOIN organizations o ON o.id = f.org_id
             WHERE f.id = $1;"
          ),
          &[(flock_id, Type::UUID), (&pigeon_id, Type::TEXT)],
        )
        .await
    }
    AlertScope::Pigeon(_) => {
      client
        .query_typed_opt(
          &format!(
            "SELECT {OWNER_EMAILS}, {COLUMNS}
             FROM flocks f
             JOIN pigeons p ON p.flock_id = f.id
             LEFT JOIN organizations o ON o.id = f.org_id
             WHERE p.id = $1;"
          ),
          &[(&pigeon_id, Type::TEXT)],
        )
        .await
    }
  };

  let row = result.ok().flatten();
  let owner_emails: Option<String> = row.as_ref().and_then(|row| row.get("owner_emails"));
  let member_emails: Option<String> = row.as_ref().and_then(|row| row.get("member_emails"));
  // Defense-in-depth: the create/update routes already reject a recipient the account has no
  // claim to, but definitions that predate that validation, or rows written outside the API, could
  // still carry an arbitrary address, so delivery is never aimed at one the platform has not tied
  // to this account.
  let (recipients, refused) =
    deliverable_recipients(to, owner_emails.as_deref(), member_emails.as_deref());
  if refused > 0 {
    console_error!(
      "Alert '{}' ({}): dropping {refused} recipient(s) no longer tied to this account",
      def.name,
      def.id
    );
  }
  AlertMailContext {
    recipients,
    pigeon_name: row.as_ref().and_then(|row| row.get("pigeon_name")),
    flock_id: row.as_ref().and_then(|row| row.get("flock_id")),
    flock_name: row.as_ref().and_then(|row| row.get("flock_name")),
    timezone: row.as_ref().and_then(|row| row.get("org_timezone")),
  }
}

async fn send_alert_email(
  env: &Env,
  client: &Client,
  def: &AlertDefinition,
  pigeon_id: &str,
  fired: bool,
  observation: &AlertObservation,
  at: OffsetDateTime,
) {
  let context = resolve_alert_context(client, def, pigeon_id).await;
  if context.recipients.is_empty() {
    console_error!(
      "Alert '{}' ({}): no recipient resolved (no owner address and no channel recipients) -- cannot send {} notification",
      def.name,
      def.id,
      if fired { "fired" } else { "cleared" }
    );
    return;
  }

  // A pigeon-scoped alert is edited from the pigeon's own page, a
  // flock-scoped one from the flock's pigeon list; both sections carry a
  // stable id the dashboard can be deep-linked to.
  let root = root_url(env);
  let (pigeon_url, manage_url) = match context.flock_id {
    Some(flock_id) => {
      let pigeon_url = format!("{root}/flocks/{flock_id}/pigeons/{pigeon_id}");
      let manage_url = match &def.scope {
        AlertScope::Flock(_) => format!("{root}/flocks/{flock_id}/pigeons#flockAlerts"),
        AlertScope::Pigeon(_) => format!("{pigeon_url}#pigeonAlerts"),
      };
      (pigeon_url, manage_url)
    }
    None => (format!("{root}/flocks"), format!("{root}/flocks")),
  };

  // An org-owned flock is read by a team that shares one wall clock; a
  // personal flock has no organization to ask, so it stays in UTC.
  let zone = context.timezone.as_deref().and_then(org_timezone);
  if zone.is_none()
    && context
      .timezone
      .as_deref()
      .is_some_and(|name| name != capsules::DEFAULT_TIMEZONE)
  {
    console_error!(
      "Alert '{}' ({}): the organization's timezone is not one the database knows; stamping in UTC instead",
      def.name,
      def.id
    );
  }

  let message = format_alert_email(
    &AlertEmail {
      definition: def,
      fired,
      pigeon_id,
      pigeon_name: context.pigeon_name.as_deref(),
      flock_name: context.flock_name.as_deref(),
      observation: Some(observation),
      at,
      pigeon_url: &pigeon_url,
      manage_url: &manage_url,
    },
    clock_for(zone.as_ref()),
  );

  // One message per recipient rather than one with several addressees: a
  // bounce or a suppression on one address then costs only that delivery,
  // and nobody learns who else is on the alert. The transition itself is
  // still decided once, so the debounce fires for everyone or for no one.
  for recipient in &context.recipients {
    if let Err(e) = send_email_message(env, recipient, &message).await {
      console_error!("Alert email send failed for definition {}: {e}", def.id);
    }
  }
}

/// Whether this environment can send mail at all -- lets callers with a
/// graceful no-op path (e.g. org invites) log a link instead of "sending"
/// into the void. The `[[send_email]]` binding is the whole answer.
pub(crate) fn email_configured(env: &Env) -> bool {
  env.send_email(EMAIL_BINDING).is_ok()
}

/// `From:` address for platform mail. A sending domain is onboarded per
/// environment, so `MAIL_FROM_ADDRESS` ([env.*.vars], wrangler.toml)
/// overrides the default where one differs.
fn mail_from_address(env: &Env) -> String {
  env
    .var("MAIL_FROM_ADDRESS")
    .map(|v| v.to_string())
    .ok()
    .filter(|v| !v.is_empty())
    .unwrap_or_else(|| DEFAULT_FROM_ADDRESS.to_string())
}

/// Domain-only form of an email address, for log lines that need to stay
/// diagnostic (spotting a bad domain or a bounce pattern) without retaining
/// a full recipient address now that `head_sampling_rate = 1`
/// (`wrangler.toml`) keeps every `console_error!`/`console_log!` line
/// instead of sampling almost all of them away. `send_email` is shared by
/// alert, invite, and feedback sends, so it has no per-call context (alert
/// definition id, org id, ...) to log instead of the address -- redacting
/// the address itself is the only option available at this layer.
fn redact_email(email: &str) -> String {
  match email.rsplit_once('@') {
    Some((_, domain)) if !domain.is_empty() => {
      let mut redacted = String::with_capacity(4 + domain.len());
      redacted.push_str("***@");
      redacted.push_str(domain);
      redacted
    }
    _ => "***@(unparseable)".to_string(),
  }
}

/// Plain-text entry point: the operator notices (feedback, contact, error
/// digests, the Kratos readiness probe) and the free-tier allowance
/// warning, which is the one send on this path that goes to a customer.
pub(crate) async fn send_text_email(env: &Env, to: &str, subject: &str, text: &str) -> Result<()> {
  send_email(env, to, subject, text, None, Logged::Subject(subject)).await
}

/// A user-authored rule's mail, text only. Its log lines name the rule, never the subject, which
/// is the rule's own text and may hold anything its code put there.
pub(crate) async fn send_rule_email(
  env: &Env,
  to: &str,
  subject: &str,
  text: &str,
  rule_id: &str,
) -> Result<()> {
  send_email(env, to, subject, text, None, Logged::Rule(rule_id)).await
}

/// What a send's log lines name.
#[derive(Clone, Copy)]
enum Logged<'a> {
  /// A platform mail's own subject.
  Subject(&'a str),
  /// The rule that wrote the mail.
  Rule(&'a str),
}

impl std::fmt::Display for Logged<'_> {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Logged::Subject(subject) => write!(f, "subject: {subject}"),
      Logged::Rule(rule) => write!(f, "rule: {rule}"),
    }
  }
}

/// Both parts of a formatted customer-facing message, so a client that
/// renders HTML gets the layout and one that does not gets the same words.
pub(crate) async fn send_email_message(env: &Env, to: &str, message: &EmailMessage) -> Result<()> {
  send_email(
    env,
    to,
    &message.subject,
    &message.text,
    Some(&message.html),
    Logged::Subject(&message.subject),
  )
  .await
}

/// One transactional email through Cloudflare Email Service. The
/// `[[send_email]]` binding resolves only where it is declared and there
/// is no second rail, so a send from an environment without it fails
/// here rather than reporting a success nobody sent.
async fn send_email(
  env: &Env,
  to: &str,
  subject: &str,
  text: &str,
  html: Option<&str>,
  logged: Logged<'_>,
) -> Result<()> {
  let Ok(sender) = env.send_email(EMAIL_BINDING) else {
    console_error!(
      "No {EMAIL_BINDING} binding -- cannot send mail to {} ({logged})",
      redact_email(to)
    );
    return Err(no_email_binding());
  };

  let from = mail_from_address(env);
  send_via_binding(&sender, &from, to, subject, text, html, logged).await
}

/// Failure returned when no `[[send_email]]` binding resolves. Its own
/// function so the message is assertable where a Worker `Env` cannot be
/// built, which is every test target this crate has.
fn no_email_binding() -> Error {
  let mut message = String::with_capacity(50 + EMAIL_BINDING.len());
  message.push_str("Email send failed: no ");
  message.push_str(EMAIL_BINDING);
  message.push_str(" binding in this environment");
  Error::RustError(message)
}

/// Hands the message to Cloudflare Email Service, which signs it with the
/// sending domain's DKIM key and takes custody -- a resolved promise is
/// acceptance, not delivery.
async fn send_via_binding(
  sender: &SendEmail,
  from: &str,
  to: &str,
  subject: &str,
  text: &str,
  html: Option<&str>,
  logged: Logged<'_>,
) -> Result<()> {
  let mut builder = SendEmailBuilder::builder(from, to, subject).text(text);
  if let Some(html) = html {
    builder = builder.html(html);
  }

  match sender.send_with_builder(&builder.build()).await {
    Ok(_) => {
      console_log!(
        "Email Service accepted mail to {} ({logged})",
        redact_email(to)
      );
      Ok(())
    }
    Err(e) => {
      let reason = String::from(e.message());
      let mut message = String::with_capacity(29 + reason.len());
      message.push_str("Email Service send rejected: ");
      message.push_str(&reason);
      Err(Error::RustError(message))
    }
  }
}

#[cfg(test)]
mod scheduled_condition_tests {
  use super::{PigeonLastSeen, condition_holds};
  use capsules::connection_state::{self, ConnectionState};
  use capsules::{AlertCondition, ConnectionStateKind};
  use time::{Duration, OffsetDateTime};

  fn now() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_760_000_000).unwrap()
  }

  fn seen(report_ago: Option<i64>, contact_ago: Option<i64>) -> PigeonLastSeen {
    let at = |ago: Option<i64>| ago.map(|secs| now() - Duration::seconds(secs));
    PigeonLastSeen {
      last_report: at(report_ago),
      last_seen_at: at(contact_ago),
      interval_secs: None,
      suspended: false,
    }
  }

  fn fires(condition: &AlertCondition, seen: &PigeonLastSeen) -> bool {
    condition_holds(condition, seen, now()).unwrap().0
  }

  fn offline_for(min_secs: Option<i64>) -> AlertCondition {
    AlertCondition::DeviceState {
      state: ConnectionStateKind::Offline,
      min_duration_secs: min_secs,
    }
  }

  #[test]
  fn device_state_reads_contact_not_reports() {
    // Telemetry held for a 45-minute firmware download while the device kept polling.
    let stalled = seen(Some(45 * 60), Some(30));
    assert!(!fires(&offline_for(Some(1800)), &stalled));
    assert!(!fires(&offline_for(None), &stalled));

    let silent = seen(Some(75 * 60), Some(70 * 60));
    let (holds, last_seen) = condition_holds(&offline_for(Some(1800)), &silent, now()).unwrap();
    assert!(holds);
    assert_eq!(last_seen, Some(now() - Duration::seconds(70 * 60)));
  }

  #[test]
  fn missing_report_still_sees_a_telemetry_stall() {
    let stalled = seen(Some(45 * 60), Some(30));
    let condition = AlertCondition::MissingReport {
      max_silence_secs: 1200,
    };
    let (holds, last_seen) = condition_holds(&condition, &stalled, now()).unwrap();
    assert!(holds);
    assert_eq!(last_seen, Some(now() - Duration::seconds(45 * 60)));
  }

  #[test]
  fn a_pigeon_that_only_polled_counts_as_seen() {
    let polled = seen(None, Some(30));
    assert_eq!(
      connection_state::classify(
        connection_state::contact_until(polled.last_seen_at, polled.last_report),
        polled.interval_secs,
        now()
      ),
      ConnectionState::Online
    );
    assert!(!fires(&offline_for(None), &polled));

    let never = seen(None, None);
    assert_eq!(
      connection_state::classify(
        connection_state::contact_until(never.last_seen_at, never.last_report),
        never.interval_secs,
        now()
      ),
      ConnectionState::Unknown
    );
    assert!(!fires(&offline_for(None), &never));
  }

  #[test]
  fn a_fresh_stamp_holds_a_short_interval_out_of_offline() {
    // Ten-second cadence with telemetry held: only the stamp, up to a minute old, shows contact.
    let held = PigeonLastSeen {
      interval_secs: Some(10),
      ..seen(Some(45 * 60), Some(55))
    };
    let stale = AlertCondition::DeviceState {
      state: ConnectionStateKind::Stale,
      min_duration_secs: None,
    };
    assert!(!fires(&offline_for(None), &held));
    assert!(!fires(&stale, &held));

    let gone = PigeonLastSeen {
      interval_secs: Some(10),
      ..seen(Some(45 * 60), Some(200))
    };
    let (holds, last_seen) = condition_holds(&offline_for(None), &gone, now()).unwrap();
    assert!(holds);
    // The mail reports the stamp itself, not the credited time.
    assert_eq!(last_seen, Some(now() - Duration::seconds(200)));
  }

  #[test]
  fn min_duration_counts_from_the_state_crossing_not_from_the_silence() {
    // 60 s cadence: Offline past 300 s of credited silence, Stale past 120 s. The stamp is
    // credited 60 s, so a stamp 361 s old is 301 s of credited silence: 1 s into Offline.
    let at = |stamp_ago: i64| PigeonLastSeen {
      interval_secs: Some(60),
      ..seen(None, Some(stamp_ago))
    };
    assert!(!fires(&offline_for(Some(300)), &at(361)));
    assert!(fires(&offline_for(Some(300)), &at(660)));

    let stale_for = |secs: i64| AlertCondition::DeviceState {
      state: ConnectionStateKind::Stale,
      min_duration_secs: Some(secs),
    };
    // 150 s of credited silence: 30 s into Stale.
    assert!(!fires(&stale_for(60), &at(210)));
    assert!(fires(&stale_for(60), &at(240)));

    // No interval: Offline past 1800 s of credited silence, so 30 minutes in it needs 3600 s.
    let unset = |stamp_ago: i64| seen(None, Some(stamp_ago));
    assert!(!fires(&offline_for(Some(1800)), &unset(1861)));
    assert!(!fires(&offline_for(Some(1800)), &unset(3659)));
    assert!(fires(&offline_for(Some(1800)), &unset(3660)));
  }
}

#[cfg(test)]
mod tests {
  use super::{
    EMAIL_BINDING, PigeonLastSeen, ResolvedReading, Transition, batch_transitions, condition_holds,
    evaluate_ingest_condition, next_transition, no_email_binding, redact_email, should_fire_now,
    transitions_to_apply,
  };
  use crate::helpers::{TelemetryBlob, merge_batch};
  use crate::objects::pigeons::PreviousTelemetryValue;
  use capsules::{AlertCondition, AlertObservation, AlertStatus, Comparator, ConnectionStateKind};
  use std::collections::HashMap;
  use time::{Duration, OffsetDateTime};

  fn decide(condition: &AlertCondition, reading: &ResolvedReading) -> Option<bool> {
    evaluate_ingest_condition(condition, reading).map(|(is_true, _)| is_true)
  }

  fn reading(at_secs: i64, key: &str, value: &str) -> ResolvedReading {
    ResolvedReading::new(
      at_secs,
      [(key.to_string(), value.to_string())].into_iter().collect(),
    )
  }

  fn with_previous(
    mut reading: ResolvedReading,
    key: &str,
    value: &str,
    at: i64,
  ) -> ResolvedReading {
    let mut previous = HashMap::new();
    previous.insert(
      key.to_string(),
      PreviousTelemetryValue {
        value: value.to_string(),
        reported_at: at,
      },
    );
    reading.previous = Some(previous);
    reading
  }

  fn threshold_over(key: &str, value: f64) -> AlertCondition {
    AlertCondition::Threshold {
      key: key.to_string(),
      comparator: Comparator::Gt,
      value,
      hold_secs: None,
    }
  }

  #[test]
  fn a_reading_without_the_key_decides_nothing() {
    let condition = threshold_over("temp", 30.0);
    assert_eq!(decide(&condition, &reading(100, "humidity", "40")), None);
  }

  #[test]
  fn a_non_numeric_value_decides_nothing_rather_than_recovering() {
    let condition = threshold_over("temp", 30.0);
    assert_eq!(decide(&condition, &reading(100, "temp", "warm")), None);
  }

  #[test]
  fn a_threshold_is_decided_per_reading() {
    let condition = threshold_over("temp", 30.0);
    assert_eq!(decide(&condition, &reading(100, "temp", "35")), Some(true));
    assert_eq!(decide(&condition, &reading(100, "temp", "25")), Some(false));
  }

  #[test]
  fn rate_of_change_measures_the_step_from_the_reading_before_it() {
    let condition = AlertCondition::RateOfChange {
      key: "temp".to_string(),
      max_delta: 10.0,
      window_secs: Some(60),
    };

    // Five degrees in ten seconds -- inside the batch this is one step of
    // a climb, not the whole climb.
    let gradual = with_previous(reading(110, "temp", "25"), "temp", "20", 100);
    assert_eq!(decide(&condition, &gradual), Some(false));

    // The same key jumping fifteen degrees in one step does fire.
    let jump = with_previous(reading(110, "temp", "35"), "temp", "20", 100);
    assert_eq!(decide(&condition, &jump), Some(true));
  }

  #[test]
  fn rate_of_change_says_nothing_on_a_first_sighting_or_across_a_long_gap() {
    let condition = AlertCondition::RateOfChange {
      key: "temp".to_string(),
      max_delta: 10.0,
      window_secs: Some(60),
    };

    assert_eq!(decide(&condition, &reading(110, "temp", "35")), None);

    let stale = with_previous(reading(1_000, "temp", "35"), "temp", "20", 100);
    assert_eq!(decide(&condition, &stale), None);
  }

  #[test]
  fn a_decided_reading_carries_what_it_saw() {
    let condition = threshold_over("temp", 30.0);
    assert_eq!(
      evaluate_ingest_condition(&condition, &reading(100, "temp", "35")),
      Some((true, AlertObservation::Value { observed: 35.0 }))
    );

    let condition = AlertCondition::RateOfChange {
      key: "temp".to_string(),
      max_delta: 10.0,
      window_secs: None,
    };
    let jump = with_previous(reading(110, "temp", "35"), "temp", "20", 100);
    assert_eq!(
      evaluate_ingest_condition(&condition, &jump),
      Some((
        true,
        AlertObservation::Change {
          previous: 20.0,
          observed: 35.0
        }
      ))
    );
  }

  #[test]
  fn a_steady_batch_costs_its_open_and_its_close() {
    // Sixty-four true readings would be sixty-four round trips evaluated
    // naively; the run only needs its open and its close, and here those
    // are the same two calls that open the debounce window and fire it.
    let evaluated: Vec<(i64, bool, ())> = (0..64).map(|i| (1_000 + i * 10, true, ())).collect();
    assert_eq!(
      transitions_to_apply(&evaluated),
      vec![(1_000, true, ()), (1_630, true, ())]
    );
  }

  #[test]
  fn a_spike_that_rose_and_fell_inside_the_batch_is_still_applied() {
    let evaluated = vec![
      (100, false, "a"),
      (110, true, "b"),
      (120, true, "c"),
      (130, false, "d"),
      (140, false, "e"),
    ];
    assert_eq!(
      transitions_to_apply(&evaluated),
      vec![
        (100, false, "a"),
        (110, true, "b"),
        (120, true, "c"),
        (130, false, "d"),
        (140, false, "e")
      ]
    );
  }

  #[test]
  fn a_single_reading_applies_exactly_once() {
    assert_eq!(
      transitions_to_apply(&[(100, true, ())]),
      vec![(100, true, ())]
    );
    assert!(transitions_to_apply::<()>(&[]).is_empty());
  }

  #[test]
  fn redact_email_keeps_domain_drops_local_part() {
    assert_eq!(redact_email("owner@example.com"), "***@example.com");
  }

  #[test]
  fn redact_email_handles_malformed_input_without_echoing_it() {
    assert_eq!(redact_email("not-an-email"), "***@(unparseable)");
    assert_eq!(redact_email("trailing@"), "***@(unparseable)");
  }

  #[test]
  fn a_send_without_the_binding_fails_with_a_message_naming_it() {
    let worker::Error::RustError(message) = no_email_binding() else {
      panic!("a send with no transport must fail, not report success");
    };
    assert_eq!(
      message,
      "Email send failed: no EMAIL binding in this environment"
    );
    // Holds no_email_binding's with_capacity arithmetic to the string it builds;
    // String promises only that the allocation is at least that large.
    assert_eq!(50 + EMAIL_BINDING.len(), message.len());
  }

  fn at(unix_secs: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(unix_secs).expect("timestamp in range")
  }

  fn missing_report() -> AlertCondition {
    AlertCondition::MissingReport {
      max_silence_secs: 1200,
    }
  }

  fn device_offline() -> AlertCondition {
    AlertCondition::DeviceState {
      state: ConnectionStateKind::Offline,
      min_duration_secs: None,
    }
  }

  #[test]
  fn missing_report_fires_on_the_observation_that_crosses_its_window() {
    assert!(should_fire_now(&missing_report(), None, at(1_000)));
  }

  #[test]
  fn missing_report_still_fires_when_an_episode_was_already_stamped() {
    assert!(should_fire_now(
      &missing_report(),
      Some(at(1_000)),
      at(1_300)
    ));
  }

  #[test]
  fn device_state_waits_out_the_fixed_debounce() {
    assert!(!should_fire_now(&device_offline(), None, at(1_000)));
    assert!(!should_fire_now(
      &device_offline(),
      Some(at(1_000)),
      at(1_059)
    ));
    assert!(should_fire_now(
      &device_offline(),
      Some(at(1_000)),
      at(1_060)
    ));
  }

  #[test]
  fn a_threshold_hold_replaces_the_fixed_debounce() {
    let held = |hold_secs| AlertCondition::Threshold {
      key: "temp".to_string(),
      comparator: Comparator::Gt,
      value: 30.0,
      hold_secs: Some(hold_secs),
    };
    assert!(should_fire_now(&held(0), None, at(1_000)));
    assert!(!should_fire_now(&held(120), None, at(1_000)));
    assert!(!should_fire_now(&held(120), Some(at(1_000)), at(1_119)));
    assert!(should_fire_now(&held(120), Some(at(1_000)), at(1_120)));
  }

  #[test]
  fn threshold_keeps_the_fixed_debounce_and_a_step_fires_at_once() {
    let threshold = AlertCondition::Threshold {
      key: "temp".to_string(),
      comparator: Comparator::Gt,
      value: 30.0,
      hold_secs: None,
    };
    let rate = AlertCondition::RateOfChange {
      key: "temp".to_string(),
      max_delta: 5.0,
      window_secs: None,
    };
    assert!(!should_fire_now(&threshold, None, at(1_000)));
    assert!(should_fire_now(&rate, None, at(1_000)));
    assert!(should_fire_now(&threshold, Some(at(1_000)), at(1_060)));
    assert!(should_fire_now(&rate, Some(at(1_000)), at(1_060)));
  }

  /// One definition's `alert_state` row for one pigeon, plus that pigeon's latest-value store,
  /// driven through the same merge, evaluation, batching and transition functions a report
  /// takes. Records the reading time of every mail.
  struct Replay {
    condition: AlertCondition,
    blob: TelemetryBlob,
    status: AlertStatus,
    first_true_at: Option<OffsetDateTime>,
    fired: Vec<i64>,
    resolved: Vec<i64>,
  }

  impl Replay {
    fn new(condition: AlertCondition) -> Self {
      Self {
        condition,
        blob: TelemetryBlob::new(),
        status: AlertStatus::Ok,
        first_true_at: None,
        fired: Vec::new(),
        resolved: Vec::new(),
      }
    }

    /// One request carrying several `(at_secs, [(key, value)])` readings.
    fn batch(&mut self, readings: &[(i64, &[(&str, &str)])]) {
      let mut resolved: Vec<ResolvedReading> = readings
        .iter()
        .map(|(at_secs, pairs)| {
          let metrics = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
          ResolvedReading::new(*at_secs, metrics)
        })
        .collect();
      merge_batch(&mut self.blob, &mut resolved);
      for (at_secs, is_true, _) in batch_transitions(&self.condition, &resolved) {
        self.observe(is_true, at(at_secs));
      }
    }

    /// One flat report, the form every shipped device sends.
    fn report(&mut self, at_secs: i64, pairs: &[(&str, &str)]) {
      self.batch(&[(at_secs, pairs)]);
    }

    /// Writes what `apply_alert_transition` would write for this observation.
    fn observe(&mut self, is_true: bool, now: OffsetDateTime) {
      let transition = next_transition(
        &self.condition,
        self.status,
        self.first_true_at,
        is_true,
        now,
      );
      match transition {
        Transition::Stay => {}
        Transition::Open | Transition::Restep => self.first_true_at = Some(now),
        Transition::Fire { since } => {
          self.status = AlertStatus::Firing;
          self.first_true_at = Some(since);
          self.fired.push(now.unix_timestamp());
        }
        Transition::Reset => self.first_true_at = None,
        Transition::Resolve => {
          self.status = AlertStatus::Ok;
          self.first_true_at = None;
          self.resolved.push(now.unix_timestamp());
        }
      }
    }
  }

  fn temp_over_30() -> AlertCondition {
    threshold_over("temp", 30.0)
  }

  #[test]
  fn sequential_true_run_then_recovery_fires_and_resolves() {
    let mut replay = Replay::new(temp_over_30());
    for (at_secs, value) in [(0, "35"), (70, "36"), (100, "21")] {
      replay.report(at_secs, &[("temp", value)]);
    }
    assert_eq!(replay.fired, vec![70]);
    assert_eq!(replay.resolved, vec![100]);
  }

  // The same readings in one request must fire and resolve exactly as they do one by one: the
  // reading at 70 neither changes the truth nor ends the batch, yet it is the one that fires.
  #[test]
  fn batch_true_run_closed_inside_the_batch_fires_and_resolves() {
    let mut replay = Replay::new(temp_over_30());
    replay.batch(&[
      (0, &[("temp", "35")]),
      (70, &[("temp", "36")]),
      (100, &[("temp", "21")]),
    ]);
    assert_eq!(replay.fired, vec![70]);
    assert_eq!(replay.resolved, vec![100]);
  }

  fn rate(key: &str, max_delta: f64, window_secs: Option<i64>) -> AlertCondition {
    AlertCondition::RateOfChange {
      key: key.to_string(),
      max_delta,
      window_secs,
    }
  }

  // A reboot as a 300 s reporter shows it: uptime climbs, drops once, and climbs again.
  #[test]
  fn promise_rate_of_change_fires_on_one_step() {
    let mut replay = Replay::new(rate("uptime_s", 1_000.0, Some(900)));
    for uptime in (10..7_200).step_by(300) {
      replay.report(uptime, &[("uptime_s", &uptime.to_string())]);
    }
    replay.report(7_210, &[("uptime_s", "10")]);
    replay.report(7_510, &[("uptime_s", "310")]);
    assert_eq!(replay.fired, vec![7_210]);
    assert_eq!(replay.resolved, vec![7_510]);
  }

  #[test]
  fn a_step_inside_a_batch_fires_on_that_reading() {
    let mut replay = Replay::new(rate("temp", 10.0, Some(60)));
    replay.report(0, &[("temp", "20")]);
    let values = ["20", "21", "21", "36", "36", "35", "35", "35", "35", "35"];
    let readings: Vec<(i64, [(&str, &str); 1])> = values
      .iter()
      .enumerate()
      .map(|(i, value)| (10 + i as i64 * 10, [("temp", *value)]))
      .collect();
    let batch: Vec<(i64, &[(&str, &str)])> = readings
      .iter()
      .map(|(at_secs, pairs)| (*at_secs, pairs.as_slice()))
      .collect();
    replay.batch(&batch);
    assert_eq!(replay.fired, vec![40]);
    assert_eq!(replay.resolved, vec![100]);
  }

  // A firing RateOfChange resolves on the close of the flat run past its hold, and that close
  // has to be applied inside the batch for the next step in the same batch to fire.
  #[test]
  fn a_rate_resolve_inside_a_batch_lets_the_next_step_fire() {
    let mut replay = Replay::new(rate("temp", 10.0, None));
    replay.report(0, &[("temp", "20")]);
    let mut readings: Vec<(i64, [(&str, &str); 1])> = vec![(10, [("temp", "35")])];
    readings.extend(
      (20..=100)
        .step_by(10)
        .map(|at_secs| (at_secs, [("temp", "35")])),
    );
    readings.push((110, [("temp", "50")]));
    let batch: Vec<(i64, &[(&str, &str)])> = readings
      .iter()
      .map(|(at_secs, pairs)| (*at_secs, pairs.as_slice()))
      .collect();
    replay.batch(&batch);
    assert_eq!(replay.fired, vec![10, 110]);
    assert_eq!(replay.resolved, vec![100]);
  }

  // The hold expires partway through a flat run, and a step follows it in the same request.
  #[test]
  fn a_rate_hold_expiring_mid_batch_mails_as_sequential_arrival_does() {
    let readings = [(10, "35"), (30, "35"), (80, "35"), (90, "50")];
    let mut sequential = Replay::new(rate("temp", 10.0, None));
    sequential.report(0, &[("temp", "20")]);
    for (at_secs, value) in readings {
      sequential.report(at_secs, &[("temp", value)]);
    }
    let mut batched = Replay::new(rate("temp", 10.0, None));
    batched.report(0, &[("temp", "20")]);
    let pairs: Vec<(i64, [(&str, &str); 1])> = readings
      .iter()
      .map(|(at_secs, value)| (*at_secs, [("temp", *value)]))
      .collect();
    let batch: Vec<(i64, &[(&str, &str)])> = pairs
      .iter()
      .map(|(at_secs, pairs)| (*at_secs, pairs.as_slice()))
      .collect();
    batched.batch(&batch);
    for replay in [&sequential, &batched] {
      assert_eq!(replay.fired, vec![10, 90]);
      assert_eq!(replay.resolved, vec![80]);
    }
  }

  #[test]
  fn a_threshold_blip_on_a_fast_reporter_stays_quiet() {
    let mut replay = Replay::new(temp_over_30());
    for at_secs in 0..120 {
      let value = if (50..60).contains(&at_secs) {
        "31"
      } else {
        "25"
      };
      replay.report(at_secs, &[("temp", value)]);
    }
    assert!(replay.fired.is_empty());
    assert!(replay.resolved.is_empty());
  }

  #[test]
  fn a_threshold_flapping_at_a_300_s_cadence_stays_quiet() {
    let mut replay = Replay::new(temp_over_30());
    for i in 0..20 {
      let value = if i % 2 == 0 { "31" } else { "29" };
      replay.report(i * 300, &[("temp", value)]);
    }
    assert!(replay.fired.is_empty());
    assert!(replay.resolved.is_empty());
  }

  #[test]
  fn a_steady_batch_fires_once_on_its_last_reading() {
    let mut replay = Replay::new(temp_over_30());
    let readings: Vec<(i64, [(&str, &str); 1])> =
      (0..64).map(|i| (i * 10, [("temp", "35")])).collect();
    let batch: Vec<(i64, &[(&str, &str)])> = readings
      .iter()
      .map(|(at_secs, pairs)| (*at_secs, pairs.as_slice()))
      .collect();
    replay.batch(&batch);
    assert_eq!(replay.fired, vec![630]);
  }

  fn watchdog_reset() -> AlertCondition {
    watchdog_reset_held(None)
  }

  fn watchdog_reset_held(hold_secs: Option<i64>) -> AlertCondition {
    AlertCondition::Threshold {
      key: "reset_cause".to_string(),
      comparator: Comparator::Eq,
      value: 16.0,
      hold_secs,
    }
  }

  // A key sent once per boot opens an episode that no later reading of the key can fire, one
  // report at a time or batched.
  #[test]
  fn a_one_shot_key_never_fires_on_its_own_reading() {
    let first: &[(&str, &str)] = &[("reset_cause", "16"), ("uptime_s", "10")];
    let later = [(40, "40"), (70, "70"), (100, "100")];

    let mut sequential = Replay::new(watchdog_reset());
    sequential.report(10, first);
    for (at_secs, uptime) in later {
      sequential.report(at_secs, &[("uptime_s", uptime)]);
    }

    let mut batched = Replay::new(watchdog_reset());
    let tail: Vec<(i64, [(&str, &str); 1])> = later
      .iter()
      .map(|(at_secs, uptime)| (*at_secs, [("uptime_s", *uptime)]))
      .collect();
    let mut batch: Vec<(i64, &[(&str, &str)])> = vec![(10, first)];
    batch.extend(
      tail
        .iter()
        .map(|(at_secs, pairs)| (*at_secs, pairs.as_slice())),
    );
    batched.batch(&batch);

    for replay in [&sequential, &batched] {
      assert!(replay.fired.is_empty());
      assert_eq!(replay.first_true_at, Some(at(10)));
    }
  }

  #[test]
  fn a_one_shot_key_on_the_last_reading_of_a_batch_only_opens_its_episode() {
    let mut replay = Replay::new(watchdog_reset());
    replay.batch(&[(10, &[("uptime_s", "10")]), (40, &[("reset_cause", "16")])]);
    assert!(replay.fired.is_empty());
    assert_eq!(replay.first_true_at, Some(at(40)));
  }

  // A zero hold fires on the boot report itself. Later reports leave the key out and decide
  // nothing, so the alert stays firing until a boot reports another cause.
  #[test]
  fn a_one_shot_key_with_a_zero_hold_fires_on_its_own_reading() {
    let boot: &[(&str, &str)] = &[("reset_cause", "16"), ("uptime_s", "10")];
    let next_boot: &[(&str, &str)] = &[("reset_cause", "2"), ("uptime_s", "10")];
    let readings: [(i64, &[(&str, &str)]); 4] = [
      (10, boot),
      (40, &[("uptime_s", "40")]),
      (70, &[("uptime_s", "70")]),
      (100, &[("uptime_s", "100")]),
    ];

    let mut sequential = Replay::new(watchdog_reset_held(Some(0)));
    for (at_secs, pairs) in readings {
      sequential.report(at_secs, pairs);
    }
    let mut batched = Replay::new(watchdog_reset_held(Some(0)));
    batched.batch(&readings);
    for replay in [&sequential, &batched] {
      assert_eq!(replay.fired, vec![10]);
      assert!(replay.resolved.is_empty());
      assert_eq!(replay.status, AlertStatus::Firing);
    }

    for replay in [&mut sequential, &mut batched] {
      replay.report(400, next_boot);
      assert_eq!(replay.fired, vec![10]);
      assert_eq!(replay.resolved, vec![400]);
    }
  }

  #[test]
  fn a_hold_is_counted_between_readings_of_the_key() {
    let readings: [(i64, &[(&str, &str)]); 3] = [
      (0, &[("temp", "35")]),
      (60, &[("temp", "35")]),
      (120, &[("temp", "35")]),
    ];
    let held = AlertCondition::Threshold {
      key: "temp".to_string(),
      comparator: Comparator::Gt,
      value: 30.0,
      hold_secs: Some(120),
    };

    let mut sequential = Replay::new(held.clone());
    sequential.report(0, readings[0].1);
    sequential.report(60, readings[1].1);
    assert!(sequential.fired.is_empty());
    sequential.report(120, readings[2].1);
    let mut batched = Replay::new(held);
    batched.batch(&readings);
    let mut default_hold = Replay::new(temp_over_30());
    default_hold.batch(&readings[..2]);

    assert_eq!(sequential.fired, vec![120]);
    assert_eq!(batched.fired, vec![120]);
    assert_eq!(default_hold.fired, vec![60]);
  }

  fn temp_held(hold_secs: i64) -> AlertCondition {
    AlertCondition::Threshold {
      key: "temp".to_string(),
      comparator: Comparator::Gt,
      value: 30.0,
      hold_secs: Some(hold_secs),
    }
  }

  // A 10 s reporter crossing the bound on every other reading for ten minutes, then settling
  // below it. Without a resolve hold a zero hold mails a fire and a resolve every 20 s.
  #[test]
  fn a_noisy_key_under_a_zero_hold_mails_one_fire_and_one_resolve_per_spell() {
    let mut readings: Vec<(i64, &str)> = (0..60)
      .map(|i| (i * 10, if i % 2 == 0 { "35" } else { "25" }))
      .collect();
    readings.extend((60..80).map(|i| (i * 10, "25")));
    let (fired, resolved) = sequential_and_batched(&temp_held(0), &readings);
    assert_eq!(fired, vec![0]);
    assert_eq!(resolved, vec![640]);
  }

  // A short hold fires on any run that spans it, so it shares the zero hold's resolve hold, and
  // that hold counts from the reading that fired, not from the one that opened the episode.
  #[test]
  fn a_short_hold_resolves_a_minute_after_its_last_crossing_reading() {
    let pattern = ["35", "35", "35", "35", "25"];
    let mut noisy: Vec<(i64, &str)> = (0..60).map(|i| (i * 10, pattern[i as usize % 5])).collect();
    noisy.extend((60..80).map(|i| (i * 10, "25")));
    let (fired, resolved) = sequential_and_batched(&temp_held(30), &noisy);
    assert_eq!(fired, vec![30]);
    assert_eq!(resolved, vec![640]);

    let once: Vec<(i64, &str)> = (0..10)
      .map(|i| (i * 10, if i < 4 { "35" } else { "25" }))
      .collect();
    let (fired, resolved) = sequential_and_batched(&temp_held(30), &once);
    assert_eq!(fired, vec![30]);
    assert_eq!(resolved, vec![90]);
  }

  // A hold of the default or longer earned its fire by holding and resolves on its first reading
  // back under the bound, as the default does.
  #[test]
  fn a_hold_of_a_minute_or_more_resolves_on_the_first_reading_back() {
    let readings: Vec<(i64, &str)> = vec![(0, "35"), (60, "35"), (70, "25")];
    let (fired, resolved) = sequential_and_batched(&temp_held(60), &readings);
    assert_eq!((fired, resolved), (vec![60], vec![70]));
  }

  // A watchdog boot loop: the next boot reports another cause 30 s later, which is inside the
  // resolve hold, so the alert stays firing until a boot a minute or more after the last
  // watchdog reset.
  #[test]
  fn a_zero_hold_one_shot_key_stays_firing_through_a_quick_reboot() {
    let watchdog: &[(&str, &str)] = &[("reset_cause", "16")];
    let other: &[(&str, &str)] = &[("reset_cause", "2")];
    let mut replay = Replay::new(watchdog_reset_held(Some(0)));
    replay.report(10, watchdog);
    replay.report(40, other);
    replay.report(55, watchdog);
    replay.report(100, other);
    assert_eq!(replay.fired, vec![10]);
    assert!(replay.resolved.is_empty());
    replay.report(115, other);
    assert_eq!(replay.resolved, vec![115]);
  }

  /// Replays the same readings one request each and as batches of at most 64, asserting both
  /// send the same mails, and answers the sequential mails as `(fired, resolved)`. A batched
  /// resolve may land on a later reading of the same flat run, never past it.
  fn sequential_and_batched(condition: &AlertCondition, readings: &[(i64, &str)]) -> Mails {
    let mut sequential = Replay::new(condition.clone());
    for (at_secs, value) in readings {
      sequential.report(*at_secs, &[("temp", value)]);
    }
    let mut batched = Replay::new(condition.clone());
    let pairs: Vec<(i64, [(&str, &str); 1])> = readings
      .iter()
      .map(|(at_secs, value)| (*at_secs, [("temp", *value)]))
      .collect();
    for chunk in pairs.chunks(64) {
      let batch: Vec<(i64, &[(&str, &str)])> = chunk
        .iter()
        .map(|(at_secs, pairs)| (*at_secs, pairs.as_slice()))
        .collect();
      batched.batch(&batch);
    }
    assert_eq!(sequential.fired, batched.fired);
    assert_eq!(sequential.resolved.len(), batched.resolved.len());
    for (index, (early, late)) in sequential
      .resolved
      .iter()
      .zip(&batched.resolved)
      .enumerate()
    {
      let next_fire = sequential.fired.get(index + 1).copied().unwrap_or(i64::MAX);
      assert!(early <= late && *late < next_fire);
    }
    (sequential.fired, sequential.resolved)
  }

  type Mails = (Vec<i64>, Vec<i64>);

  // The report's probe: a 10 s reporter stepping past max_delta on every other reading for ten
  // minutes, then holding still. One spell, so one fire and one resolve.
  #[test]
  fn a_noisy_key_mails_one_fire_and_one_resolve_per_spell() {
    let pattern = ["30", "45", "45", "30"];
    let mut readings: Vec<(i64, &str)> =
      (0..60).map(|i| (i * 10, pattern[i as usize % 4])).collect();
    // The last reading above steps at 590; it holds still afterwards.
    let last = readings.last().unwrap().1;
    readings.extend((60..80).map(|i| (i * 10, last)));
    let (fired, resolved) = sequential_and_batched(&rate("temp", 10.0, None), &readings);
    assert_eq!(fired, vec![10]);
    assert_eq!(resolved, vec![650]);
  }

  #[test]
  fn an_isolated_step_resolves_on_the_first_flat_report_a_minute_after_it() {
    let mut readings: Vec<(i64, &str)> = vec![(0, "20"), (10, "35")];
    readings.extend((2..10).map(|i| (i * 10, "35")));
    let (fired, resolved) = sequential_and_batched(&rate("temp", 10.0, None), &readings);
    assert_eq!(fired, vec![10]);
    assert_eq!(resolved, vec![70]);
  }

  // Steps 90 s apart, either as a 90 s reporter whose every report steps or as a 45 s reporter
  // stepping on every other report: no report that holds still comes a minute after a step, so
  // the spell stays one episode.
  #[test]
  fn steps_slower_than_the_hold_still_make_one_spell() {
    let condition = rate("temp", 10.0, None);

    let mut every_report: Vec<(i64, &str)> = (0..10)
      .map(|i| (i * 90, if i % 2 == 0 { "30" } else { "45" }))
      .collect();
    every_report.extend([(900, "30"), (990, "30")]);
    let (fired, resolved) = sequential_and_batched(&condition, &every_report);
    assert_eq!(fired, vec![90]);
    assert_eq!(resolved, vec![990]);

    let pattern = ["30", "45", "45", "30"];
    let mut every_other: Vec<(i64, &str)> =
      (0..20).map(|i| (i * 45, pattern[i as usize % 4])).collect();
    let last = every_other.last().unwrap().1;
    every_other.extend([(900, last), (945, last)]);
    let (fired, resolved) = sequential_and_batched(&condition, &every_other);
    assert_eq!(fired, vec![45]);
    assert_eq!(resolved, vec![945]);
  }

  // The trade: a report that holds still a minute after a step is a recovery, so a fast
  // reporter whose steps are 90 s apart mails a pair per step. Merging those would need a longer
  // hold, which would delay every resolve.
  #[test]
  fn a_flat_report_a_minute_after_a_step_ends_the_spell() {
    let mut readings: Vec<(i64, &str)> = Vec::new();
    for i in 0..27 {
      let at_secs = i * 10;
      let value = if (9..18).contains(&i) { "45" } else { "30" };
      readings.push((at_secs, value));
    }
    let (fired, resolved) = sequential_and_batched(&rate("temp", 10.0, None), &readings);
    assert_eq!(fired, vec![90, 180]);
    assert_eq!(resolved, vec![150, 240]);
  }

  // A backdated step must not pull the hold's anchor back behind a later one.
  #[test]
  fn an_older_step_leaves_the_hold_anchored_on_the_newer_one() {
    let mut replay = Replay::new(rate("temp", 10.0, None));
    replay.observe(true, at(100));
    replay.observe(true, at(50));
    assert_eq!(replay.first_true_at, Some(at(100)));
    replay.observe(false, at(150));
    assert!(replay.resolved.is_empty());
    replay.observe(false, at(160));
    assert_eq!(replay.resolved, vec![160]);
  }

  // Reports that leave the key out decide nothing, so they cannot restart the hold either.
  #[test]
  fn reports_without_the_key_leave_the_hold_where_the_step_put_it() {
    let mut sequential = Replay::new(rate("temp", 10.0, None));
    sequential.report(0, &[("temp", "20")]);
    sequential.report(10, &[("temp", "35")]);
    for at_secs in (20..=60).step_by(10) {
      sequential.report(at_secs, &[("rssi", "-70")]);
    }
    sequential.report(75, &[("temp", "35")]);

    let mut batched = Replay::new(rate("temp", 10.0, None));
    batched.report(0, &[("temp", "20")]);
    let temp: &[(&str, &str)] = &[("temp", "35")];
    let rssi: &[(&str, &str)] = &[("rssi", "-70")];
    let mut batch = vec![(10, temp)];
    batch.extend((20..=60).step_by(10).map(|at_secs| (at_secs, rssi)));
    batch.push((75, temp));
    batched.batch(&batch);

    for replay in [&sequential, &batched] {
      assert_eq!(replay.fired, vec![10]);
      assert_eq!(replay.resolved, vec![75]);
    }
  }

  // An open episode left on the row, by a Threshold edited into a RateOfChange or a row written
  // before steps fired at once, must not stand in for the step's own time as the hold's anchor.
  #[test]
  fn a_stale_open_episode_does_not_shorten_the_hold() {
    let mut replay = Replay::new(rate("temp", 10.0, None));
    replay.first_true_at = Some(at(0));
    replay.report(90, &[("temp", "20")]);
    replay.report(100, &[("temp", "35")]);
    assert_eq!(replay.fired, vec![100]);
    assert_eq!(replay.first_true_at, Some(at(100)));
    replay.report(130, &[("temp", "35")]);
    assert!(replay.resolved.is_empty());
    replay.report(160, &[("temp", "35")]);
    assert_eq!(replay.resolved, vec![160]);
  }

  // The DeviceState minimum counts from the state crossing, and the debounce still follows it:
  // on a 60 s interval Offline with a 300 s minimum holds 660 s after the last contact, so the
  // sweep that first sees it opens the episode and the next one fires.
  #[test]
  fn device_state_minimum_still_holds_through_the_state_machine() {
    let offline = AlertCondition::DeviceState {
      state: ConnectionStateKind::Offline,
      min_duration_secs: Some(300),
    };
    let contact = at(0);
    let mut replay = Replay::new(offline.clone());
    for tick in [222, 522, 822, 1_122] {
      let seen = PigeonLastSeen {
        last_report: None,
        last_seen_at: Some(contact),
        interval_secs: Some(60),
        suspended: false,
      };
      let (holds, _) = condition_holds(&offline, &seen, at(tick)).unwrap();
      replay.observe(holds, at(tick));
      if tick == 822 {
        assert_eq!(replay.first_true_at, Some(contact + Duration::seconds(822)));
      }
    }
    assert_eq!(replay.fired, vec![1_122]);
  }

  /// Replays the sweep's sampling: at each tick the pigeon's last signal is
  /// its return if it is back, otherwise its final report before the gap.
  /// Answers the tick that fires, if any. All times are unix seconds.
  fn replay(
    condition: &AlertCondition,
    window_secs: i64,
    last_report: i64,
    returned_at: i64,
    ticks: &[i64],
  ) -> Option<i64> {
    let mut first_true_at: Option<OffsetDateTime> = None;
    for &tick in ticks {
      let last_seen = if tick >= returned_at {
        returned_at
      } else {
        last_report
      };
      if tick - last_seen < window_secs {
        first_true_at = None;
        continue;
      }
      if should_fire_now(condition, first_true_at, at(tick)) {
        return Some(tick);
      }
      first_true_at.get_or_insert(at(tick));
    }
    None
  }

  // Sign 1670, 2026-09-02: last report 17:25:08Z, back at 17:49:57Z, ticks
  // at 17:45:20Z and 17:50:20Z. The board returned 23 s before the deciding
  // tick, so the two-tick debounce sent nothing.
  #[test]
  fn the_incident_gap_now_fires_on_the_tick_that_observes_it() {
    let ticks = [1_212, 1_512];
    assert_eq!(
      replay(&missing_report(), 1_200, 0, 1_489, &ticks),
      Some(1_212)
    );
    // The same gap under a fixed-debounce condition still misses, which is
    // what the old behavior did to every MissingReport.
    assert_eq!(replay(&device_offline(), 1_200, 0, 1_489, &ticks), None);
  }

  // Evaluation is a sample, not a scan of history, so a silence that both
  // crosses the window and ends between two ticks is still never seen.
  // Accepted: firing on the first qualifying sample bounds that blind spot
  // to one sweep period rather than two.
  #[test]
  fn a_silence_that_ends_between_ticks_is_still_missed() {
    assert_eq!(
      replay(&missing_report(), 1_200, 0, 1_250, &[1_000, 1_300]),
      None
    );
  }

  #[test]
  fn a_sustained_outage_still_fires_for_both_condition_kinds() {
    let ticks = [1_200, 1_500, 1_800];
    assert_eq!(
      replay(&missing_report(), 1_200, 0, i64::MAX, &ticks),
      Some(1_200)
    );
    assert_eq!(
      replay(&device_offline(), 1_200, 0, i64::MAX, &ticks),
      Some(1_500)
    );
  }
}
