use crate::helpers::ValuesFormat;
use crate::helpers::flock_config::{
  ApplyDecision, ApplyInput, FlockApplyAnswer, FlockConfigApply, FlockMoveAnswer, decide_apply,
  is_field_pigeon, targets_flock_image,
};
use crate::helpers::nidd::{
  NIDD_CLAIM_KEY_BYTES, NIDD_FOTA_CHUNK_BYTES, NIDD_FOTA_READ_LIMIT, NIDD_FOTA_SHA_CHARS,
  NIDD_PAUSED_HOLD_SECS, NiddInFlight, NiddRow, NiddSqlRow, STATUS_FOTA_NONE, STATUS_PAUSED,
  STATUS_STORED, STATUS_UNCLAIMED, Uplink, claim_key_bytes, decode_fota_request, decode_log,
  decode_uplink, dedupe_key, fota_chunk_frame, fota_none_arg, fota_span, hello_key,
  nidd_object_name, notice_due, parse_error_line, shadow_config_cap, shadow_frame, shadow_push_due,
  shadow_reply_due, sign_frame, status_frame, within,
};
use crate::helpers::{LegacyTelemetryRow, ResolvedReading, TelemetryBlob, constant_time_eq};
use crate::objects::ws::{
  MAX_WS_FRAME_BYTES, WS_CLOSE_INGEST_PAUSED, WS_CLOSE_PIGEON_DELETED, WS_CLOSE_TOKEN_REVOKED,
  WS_DEVICE_TAG, WsInboundFrame, WsOutboundFrame, check_rate_limit,
};
use crate::objects::{device_token, mint_device_credential, mint_device_psk, verify_device_token};
use crate::queue::TelemetryMessage;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use capsules::{
  CoapConfig, Connector, FLOCK_FIRMWARE_SKIPPED, FirmwareTarget, HttpsConfig, MAX_FIRMWARE_BYTES,
  MAX_LOG_CHUNK_BYTES, MQTT_TLS_PORT, MqttConfig, NIDD_APN, NIDD_MAX_TARGET_CONFIG_BYTES,
  NiddConfig, OrgAccess, OrgRole, Pigeon, PigeonAcl, PigeonAclUpdateRequest, PigeonCreateRequest,
  PigeonDetail, PigeonHolder, PigeonLogChunk, PigeonLogChunkRow, PigeonRow, PigeonShadow,
  PigeonShadowReportRequest, PigeonShadowRow, PigeonShadowUpdateRequest, PigeonShadowView,
  PigeonShadowViewRow, PigeonSuspensionRequest, PigeonUpdateRequest, TelemetryEndpoint,
  firmware_from_flock, parse_layer, unwrap_or_return_response,
};
use futures::FutureExt;
use futures::channel::oneshot;
use std::cell::RefCell;
use std::collections::HashMap;
use worker::{
  Date, DurableObject, Env, Range, Request, Response, ResponseBuilder, Result, SqlStorage, State,
  WebSocket, WebSocketIncomingMessage, WebSocketPair, console_error, console_log, durable_object,
  wasm_bindgen,
};

/// Shared by every `pigeons` read/RETURNING statement so a column can't
/// silently go missing from one of the near-identical queries.
const PIGEON_COLUMNS: &str = "id, flock_id, serial, name, tags, connector, token_expires_at, telemetry_endpoint, board, suspended_at, updated_at, created_at";

/// Appended to `PIGEON_COLUMNS` on the reads that answer the dashboard: the contact stamp and the
/// running config whose `telemetry_interval` calibrates it, so the flock list classifies exactly
/// as the pigeon page does. Not on `RETURNING` (a fresh pigeon has neither) nor on the reads that
/// never answer with a `Pigeon`.
const CONTACT_COLUMNS: &str = "(SELECT at FROM pigeon_seen) AS last_seen_at,
  (SELECT current_config FROM pigeon_shadow) AS current_config";

// A missing DEVICE_API_HOST binding should degrade to prod's own host
// rather than emit a garbage endpoint.
const DEFAULT_DEVICE_API_HOST: &str = "api.pidgeiot.com";
const DEVICE_PIGEONS_PATH: &str = "/device/pigeons/";

/// The host a minted device endpoint points at -- deliberately NOT
/// `ROOT_URL`, which is the frontend's origin; the two differ per
/// environment. Read fresh per call: Durable Objects can outlive a single
/// Worker invocation.
fn device_api_host(env: &Env) -> String {
  env
    .var("DEVICE_API_HOST")
    .map(|v| v.to_string())
    .unwrap_or_else(|_| DEFAULT_DEVICE_API_HOST.to_string())
}

#[inline]
pub fn build_http_endpoint(env: &Env, do_id: &str) -> String {
  let host = device_api_host(env);
  let mut endpoint = String::with_capacity(8 + host.len() + DEVICE_PIGEONS_PATH.len() + 64);
  endpoint.push_str("https://");
  endpoint.push_str(&host);
  endpoint.push_str(DEVICE_PIGEONS_PATH);
  endpoint.push_str(do_id);
  endpoint
}

/// Host minted into `coaps://` endpoints. `COAP_DEVICE_HOST`
/// ([vars]/[env.*.vars], wrangler.toml) when set and non-empty -- the CoAP
/// terminator (`loft`) is a separate deployment from the HTTP edge, on its
/// own DNS-only hostname (runbook in the loft repo) -- with the
/// pre-terminator fallback to `DEVICE_API_HOST` for any env that leaves it
/// empty (e.g. staging until a staging terminator exists).
fn coap_device_host(env: &Env) -> String {
  env
    .var("COAP_DEVICE_HOST")
    .map(|v| v.to_string())
    .ok()
    .filter(|v| !v.is_empty())
    .unwrap_or_else(|| device_api_host(env))
}

/// Mints the endpoint in the RFC 7252 `coaps://` (DTLS/UDP) form -- the
/// primary device transport. The terminator (`loft`) serves DTLS/UDP and
/// TLS/TCP on the same authority (one host, port 5684), and the device
/// client validates the endpoint scheme against its compiled transport,
/// failing loudly on a mismatch -- so the stored default must name the
/// primary transport; a TLS/TCP build keeps the authority and swaps the
/// scheme to `coaps+tcp://` (RFC 8323).
#[inline]
pub fn build_coap_endpoint(env: &Env, do_id: &str) -> String {
  let host = coap_device_host(env);
  let mut endpoint = String::with_capacity(8 + host.len() + DEVICE_PIGEONS_PATH.len() + 64);
  endpoint.push_str("coaps://");
  endpoint.push_str(&host);
  endpoint.push_str(DEVICE_PIGEONS_PATH);
  endpoint.push_str(do_id);
  endpoint
}

/// Host minted into `mqtts://` endpoints. `MQTT_DEVICE_HOST`
/// ([vars]/[env.*.vars], wrangler.toml) when set and non-empty -- the MQTT
/// broker (`pigeonhole`, its own repo) is a separate deployment from this
/// Worker on its own DNS-only hostname, exactly as the CoAP terminator is
/// -- with the pre-broker fallback to `DEVICE_API_HOST` for any env that
/// leaves it empty. The fallback drops that value's port if it carries
/// one: an authority names a single port and the broker's is appended to
/// whatever comes back here, so dev's `127.0.0.1:8787` has to arrive as
/// `127.0.0.1` or the minted endpoint would name two.
fn mqtt_device_host(env: &Env) -> String {
  env
    .var("MQTT_DEVICE_HOST")
    .map(|v| v.to_string())
    .ok()
    .filter(|v| !v.is_empty())
    .unwrap_or_else(|| host_without_port(&device_api_host(env)).to_string())
}

/// The host part of an `authority`, dropping an explicit `:port`. Bracketed
/// IPv6 literals keep their brackets and lose only what follows them; a
/// bare IPv6 literal is returned whole, since every colon in it belongs to
/// the address.
fn host_without_port(authority: &str) -> &str {
  if let Some(bracket) = authority.rfind(']') {
    return &authority[..=bracket];
  }
  match authority.split_once(':') {
    Some((host, port)) if !port.contains(':') => host,
    _ => authority,
  }
}

/// Mints the `mqtts://<host>:8883` form: an authority and nothing else. A
/// topic names the resource (`capsules::MQTT_TOPIC_*`), and the CONNECT
/// handshake binds the session to one pigeon, so there is no per-pigeon
/// path to carry the way the HTTPS and CoAP endpoints do.
#[inline]
pub fn build_mqtt_endpoint(env: &Env) -> String {
  let host = mqtt_device_host(env);
  let mut endpoint = String::with_capacity(16 + host.len());
  endpoint.push_str("mqtts://");
  endpoint.push_str(&host);
  endpoint.push(':');
  endpoint.push_str(&MQTT_TLS_PORT.to_string());
  endpoint
}

/// Mints the `nidd://VZWSCEF` form: the APN a Nidd device's Non-IP PDN attaches to, written as
/// a URI so the device library can check the scheme against the transport it was built with.
/// No host: the carrier, not a PidgeIoT service, terminates the radio side.
#[inline]
pub fn build_nidd_endpoint() -> String {
  let mut endpoint = String::with_capacity(7 + NIDD_APN.len());
  endpoint.push_str("nidd://");
  endpoint.push_str(NIDD_APN);
  endpoint
}

#[durable_object]
pub struct Pigeons {
  sql: SqlStorage,
  state: State,
  env: Env,
  // In-flight `POST /pigeons/:id/shell` waiters, keyed by request_id and
  // resolved when the matching `shell_output` frame arrives. `RefCell` is
  // safe: a DO's async tasks share one thread under a cooperative
  // executor, so insert and resolve can't race. Not SQLite-backed on
  // purpose -- a pending command has no meaning across a DO eviction
  // (there's no in-flight HTTP handler left to resolve).
  shell_waiters: RefCell<HashMap<String, oneshot::Sender<ShellOutputPayload>>>,
  nidd_in_flight: NiddInFlight,
}

/// Carrier for a device's `shell_output` frame fields, handed from
/// `websocket_message` to the `execute_shell_command` invocation awaiting
/// it. No `request_id` field -- the `shell_waiters` map key already is it.
struct ShellOutputPayload {
  output: String,
  exit_code: i32,
  truncated: bool,
}

/// `SqlCursor::one()` throws an uncaught JS exception (crashing the DO)
/// on zero rows instead of returning a catchable `Result::Err`;
/// `to_array()` never throws. Matters because `delete()` can leave this
/// DO's tables empty while the DO itself is still addressable.
fn one_row<T: serde::de::DeserializeOwned>(cursor: &worker::SqlCursor) -> Result<T> {
  match cursor.to_array::<T>()?.into_iter().next() {
    Some(row) => Ok(row),
    None => Err(worker::Error::RustError("Pigeon not found".into())),
  }
}

#[derive(serde::Deserialize)]
struct SeenRow {
  at: Option<f64>,
}

/// The stored contact stamp, `None` before the first. A failed read is logged and also `None`.
fn read_device_seen(sql: &SqlStorage, query: &str) -> Option<i64> {
  match sql
    .exec(query, None)
    .and_then(|cursor| cursor.to_array::<SeenRow>())
  {
    Ok(rows) => rows
      .into_iter()
      .next()
      .and_then(|row| row.at)
      .map(|at| at as i64),
    Err(e) => {
      console_error!("Pigeon contact stamp READ error: {e}");
      None
    }
  }
}

fn write_device_seen(sql: &SqlStorage, at: i64) -> Result<()> {
  sql.exec(
    "INSERT INTO pigeon_seen (id, at) VALUES (1, ?)
     ON CONFLICT(id) DO UPDATE SET at = excluded.at;",
    vec![(at as f64).into()],
  )?;
  Ok(())
}

/// Seeds an empty stamp from the evidence this object held before the stamp existed: the newest
/// telemetry reading, the newest log chunk, and the shadow's `updated_at` once a device has
/// reported into it. Without it every pigeon would read "never seen" until its next contact, and
/// a dead one forever. Writes nothing while there is no evidence at all.
///
/// Telemetry is judged by its readings' own `reported_at`, not the blob row's `updated_at`: the
/// legacy fold in `new` rewrites that row at wake, which would seed a dead pigeon as just seen.
fn seed_device_seen(pigeons: &Pigeons) {
  let sql = &pigeons.sql;
  if read_device_seen(sql, "SELECT at FROM pigeon_seen;").is_some() {
    return;
  }

  let mut newest = read_device_seen(
    sql,
    "SELECT received_at AS at FROM pigeon_log_chunks ORDER BY id DESC LIMIT 1;",
  );
  match read_telemetry_blob(sql) {
    Ok(blob) => newest = newest.max(blob.values().map(|entry| entry.reported_at).max()),
    Err(e) => console_error!("Pigeon contact stamp seed: telemetry READ error: {e}"),
  }
  // An empty table is a deleted or not yet created pigeon, which has no shadow evidence.
  if let Ok(shadow) = read_shadow(pigeons)
    && !capsules::connection_state::has_never_reported(
      shadow.current_version,
      &shadow.current_config,
    )
  {
    newest = newest.max(Some(shadow.updated_at));
  }

  if let Some(at) = newest
    && let Err(e) = write_device_seen(sql, at)
  {
    console_error!("Pigeon contact stamp seed error: {e}");
  }
}

/// Records a device contact and answers the stamp when one is due (see `seen_stamp_due`), which
/// is when the Postgres mirror must be written. Nothing is awaited between the read and the
/// write, so two contacts interleaving in this object cannot both stamp, and the stamp is
/// persisted, so the throttle holds across an eviction.
fn note_device_seen(pigeons: &Pigeons) -> Option<i64> {
  let now = (Date::now().as_millis() / 1000) as i64;
  let prev = read_device_seen(&pigeons.sql, "SELECT at FROM pigeon_seen;");
  if !crate::helpers::seen_stamp_due(prev, now) {
    return None;
  }
  match write_device_seen(&pigeons.sql, now) {
    Ok(()) => Some(now),
    Err(e) => {
      console_error!("Pigeon contact stamp WRITE error: {e}");
      None
    }
  }
}

/// The routes a device itself calls. The consumer's `/telemetry/write` and `/endpoint` hops are
/// not device contact: they replay a report the verify hop already counted.
fn is_device_contact_path(path: &str) -> bool {
  matches!(
    path,
    "/pigeon/device/shadow"
      | "/pigeon/device/shadow/report"
      | "/pigeon/device/values"
      | "/pigeon/device/values/xml"
      | "/pigeon/device/ws"
      | "/pigeon/device/firmware/target"
      | "/pigeon/device/telemetry"
      | "/pigeon/device/telemetry/verify"
      | "/pigeon/device/logs"
  )
}

/// Whether a device route's answer means the device proved itself. `is_authorized_device` runs
/// first in every device handler and is the only source of 401 there, so anything below 500 but
/// 401 came after a good token: a refused report is still a live device.
fn counts_as_contact(status: u16) -> bool {
  status != 401 && status < 500
}

/// Records a device contact on the answer to it and, when the mirror is due, sets the
/// `SEEN_HEADER` the gateway turns into the Postgres write.
fn stamp_contact(pigeons: &Pigeons, response: &Response) {
  if let Some(at) = note_device_seen(pigeons) {
    let value = crate::helpers::seen_header_value(&pigeons.state.id().to_string(), at);
    crate::helpers::set_seen(response.headers(), Some(&value));
  }
}

/// `stamp_contact` for a device route's answer that `counts_as_contact`.
fn mark_device_contact(pigeons: &Pigeons, response: Result<Response>) -> Result<Response> {
  let response = response?;
  if counts_as_contact(response.status_code()) {
    stamp_contact(pigeons, &response);
  }
  Ok(response)
}

impl DurableObject for Pigeons {
  fn new(state: State, env: Env) -> Pigeons {
    let sql = state.storage().sql();
    sql
      .exec("PRAGMA foreign_keys = ON;", None)
      .expect("enabled foreign keys");

    sql
      .exec(
        "CREATE TABLE IF NOT EXISTS pigeons (
          id TEXT NOT NULL PRIMARY KEY,
          flock_id TEXT NOT NULL,
          serial TEXT,
          name TEXT,
          tags TEXT,
          connector TEXT NOT NULL,
          token_expires_at INTEGER DEFAULT 0,
          device_public_key TEXT NOT NULL DEFAULT '',
          telemetry_endpoint TEXT DEFAULT NULL,
          board TEXT DEFAULT NULL,
          suspended_at INTEGER DEFAULT NULL,
          updated_at INTEGER DEFAULT (unixepoch()),
          created_at INTEGER DEFAULT (unixepoch())
        );


        CREATE TRIGGER IF NOT EXISTS prevent_immutable_updates_on_pigeons
        BEFORE UPDATE OF id, created_at ON pigeons
        WHEN OLD.id IS NOT NEW.id
          OR OLD.created_at IS NOT NEW.created_at
        BEGIN
          SELECT RAISE(ABORT, 'Error: id and created_at columns are immutable.');
        END;

        CREATE TRIGGER IF NOT EXISTS set_updated_at
        AFTER UPDATE ON pigeons
        FOR EACH ROW
        WHEN NEW.updated_at = OLD.updated_at
        BEGIN
          UPDATE pigeons SET updated_at = unixepoch() WHERE id = OLD.id;
        END;",
        None,
      )
      .expect("created pigeons table");

    // Column migration for DOs created before `telemetry_endpoint`
    // existed -- `CREATE TABLE IF NOT EXISTS` above is a no-op against an
    // existing table and SQLite has no `ADD COLUMN IF NOT EXISTS`, so a
    // "column already present" error is expected and ignored.
    let _ = sql.exec(
      "ALTER TABLE pigeons ADD COLUMN telemetry_endpoint TEXT DEFAULT NULL;",
      None,
    );

    // Same deal for `board`: the pigeon's Zephyr `CONFIG_BOARD_TARGET`
    // string (e.g. "circuitdojo_feather/nrf9160/ns"), operator-set at
    // provisioning time -- enforced in `check_firmware_board_compat`.
    let _ = sql.exec(
      "ALTER TABLE pigeons ADD COLUMN board TEXT DEFAULT NULL;",
      None,
    );

    // And for `suspended_at`: unix seconds while an operator holds this
    // pigeon out of alert evaluation, NULL while live.
    let _ = sql.exec(
      "ALTER TABLE pigeons ADD COLUMN suspended_at INTEGER DEFAULT NULL;",
      None,
    );

    sql
      .exec(
        "CREATE TABLE IF NOT EXISTS pigeon_shadow (
          id TEXT PRIMARY KEY REFERENCES pigeons(id) ON DELETE CASCADE,
          target_version INTEGER DEFAULT 0,
          current_version INTEGER DEFAULT 0,
          target_config TEXT DEFAULT '{}',
          current_config TEXT DEFAULT '{}',
          updated_at INTEGER DEFAULT (unixepoch())
        );

        CREATE TRIGGER IF NOT EXISTS increment_pigeon_target_version
        AFTER UPDATE OF target_config ON pigeon_shadow
        FOR EACH ROW
        WHEN NEW.target_config IS NOT OLD.target_config
        BEGIN
          UPDATE pigeon_shadow
          SET target_version = OLD.target_version + 1
          WHERE id = OLD.id;
        END;

        CREATE TRIGGER IF NOT EXISTS set_shadow_updated_at
        AFTER UPDATE ON pigeon_shadow
        FOR EACH ROW
        WHEN NEW.updated_at = OLD.updated_at
        BEGIN
          UPDATE pigeon_shadow SET updated_at = unixepoch() WHERE id = OLD.id;
        END;",
        None,
      )
      .expect("created pigeon_shadow table");

    sql
      .exec(
        "CREATE TABLE IF NOT EXISTS pigeon_acl (
          entity_id TEXT PRIMARY KEY NOT NULL,
          role TEXT NOT NULL
        );",
        None,
      )
      .expect("created pigeon_acl table");

    // Latest-value-per-key store, not a time-series log -- a telemetry
    // report overwrites, it doesn't append. History/range queries are
    // served from Postgres `pigeon_telemetry_history` instead.
    //
    // Every key lives in one JSON object in one row rather than a row per
    // key, because DO SQLite bills per row read and written and this is the
    // hottest write path on the platform. The shape and the per-key eviction
    // that bounds it live in `helpers::telemetry_latest`.
    //
    // The billing model is what dictates this table's shape, so three things
    // here are load-bearing rather than stylistic:
    //
    // 1. `id INTEGER PRIMARY KEY` is the rowid, which SQLite does NOT give a
    //    backing index. A `key TEXT PRIMARY KEY` does get one
    //    (`sqlite_autoindex_...`), and an index costs an extra written row
    //    whenever a write touches the indexed column, so a key's first
    //    report would pay two writes rather than one.
    // 2. Never add an index to this table. Rows read are rows scanned, and
    //    the one read is already a direct rowid seek (`EXPLAIN QUERY PLAN`:
    //    `SEARCH pigeon_telemetry_latest USING INTEGER PRIMARY KEY
    //    (rowid=?)`). An index could only add written rows, never save a
    //    read.
    // 3. The per-report write is an upsert that only ever changes `metrics`
    //    and `updated_at`, neither of them indexed, and an upsert bills as
    //    the one row it actually writes rather than as an insert plus an
    //    update. So a report costs one row read and one row written whatever
    //    its key count, where a row-per-key shape costs roughly two reads
    //    and one write per key.
    //
    // No `updated_at` trigger like the tables above -- the single writer
    // stamps it in the same statement, and every key carries its own
    // `reported_at` inside the blob anyway.
    sql
      .exec(
        "CREATE TABLE IF NOT EXISTS pigeon_telemetry_latest (
          id INTEGER PRIMARY KEY CHECK (id = 1),
          metrics TEXT NOT NULL DEFAULT '{}',
          updated_at INTEGER DEFAULT (unixepoch())
        );",
        None,
      )
      .expect("created pigeon_telemetry_latest table");

    migrate_legacy_telemetry(&sql);

    // Bounded ring buffer of opaque device log chunks, stored as base64
    // text (see `report_logs_device`). `id` is a plain autoincrement so
    // pruning can cheaply keep the newest N rows.
    sql
      .exec(
        "CREATE TABLE IF NOT EXISTS pigeon_log_chunks (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          data TEXT NOT NULL,
          received_at INTEGER DEFAULT (unixepoch())
        );",
        None,
      )
      .expect("created pigeon_log_chunks table");

    // A Nidd pigeon's claim, the push it owes its device, and the uplinks it has seen, in one
    // row for the telemetry blob's billing reason: `id INTEGER PRIMARY KEY` is the rowid and
    // carries no backing index, so an uplink costs one row read and one row written, plus a
    // second read for telemetry, whose enqueue awaits. Never add an index here either. No
    // foreign key to `pigeons`, so `delete` wipes it explicitly.
    sql
      .exec(
        "CREATE TABLE IF NOT EXISTS pigeon_nidd (
          id INTEGER PRIMARY KEY CHECK (id = 1),
          claimed_at INTEGER,
          line_id TEXT,
          awaiting_version INTEGER NOT NULL DEFAULT 0,
          pushed_version INTEGER NOT NULL DEFAULT 0,
          pushed_at INTEGER NOT NULL DEFAULT 0,
          notice_at INTEGER NOT NULL DEFAULT 0,
          seen TEXT NOT NULL DEFAULT '[]'
        );",
        None,
      )
      .expect("created pigeon_nidd table");

    // When a device was last in contact, in its own row for the telemetry blob's billing reason:
    // the rowid key carries no index, and `pigeons` is left alone because its `set_updated_at`
    // trigger would turn every stamp into a second written row and a moving `updated_at`. No
    // foreign key to `pigeons`, so `delete` wipes it explicitly.
    sql
      .exec(
        "CREATE TABLE IF NOT EXISTS pigeon_seen (
          id INTEGER PRIMARY KEY CHECK (id = 1),
          at INTEGER NOT NULL
        );",
        None,
      )
      .expect("created pigeon_seen table");

    // The two config layers whose merge is the shadow's `target_config`, in their own row so an
    // apply that changes no text writes no shadow row: `set_shadow_updated_at` would restamp the
    // `updated_at` the dashboard's connection badge reads. No row until the first layer write;
    // until then the pigeon layer is `target_config` itself. No foreign key to `pigeons`, so
    // `delete` wipes it explicitly.
    sql
      .exec(
        "CREATE TABLE IF NOT EXISTS pigeon_layers (
          id INTEGER PRIMARY KEY CHECK (id = 1),
          pigeon_config TEXT,
          flock_config TEXT NOT NULL DEFAULT '{}',
          flock_version INTEGER NOT NULL DEFAULT 0,
          flock_apply_error TEXT
        );",
        None,
      )
      .expect("created pigeon_layers table");

    let pigeons = Pigeons {
      sql,
      state,
      env,
      shell_waiters: RefCell::new(HashMap::new()),
      nidd_in_flight: NiddInFlight::default(),
    };
    seed_device_seen(&pigeons);
    pigeons
  }

  async fn fetch(&self, req: Request) -> Result<Response> {
    let path = req.path();

    let response = match path.as_str() {
      "/pigeon/get" => get(self, req).await,
      "/pigeon/detail" => get_detail(self, req).await,
      "/pigeon/create" => create(self, req).await,
      "/pigeon/update" => update(self, req).await,
      "/pigeon/flock/update" => update_flock(self, req).await,
      "/pigeon/suspension" => update_suspension(self, req).await,
      "/pigeon/acl/get" => get_acl(self, req).await,
      "/pigeon/acl/list" => list_acl(self, req).await,
      "/pigeon/acl/update" => update_acl(self, req).await,
      "/pigeon/acl/grant" => grant_acl_internal(self, req).await,
      "/pigeon/shadow/get" => get_shadow(self, req).await,
      "/pigeon/device/shadow" => get_shadow_device(self, req).await,
      "/pigeon/device/shadow/report" => report_shadow_device(self, req).await,
      "/pigeon/device/values" => get_values_device(self, req, ValuesFormat::Json),
      "/pigeon/device/values/xml" => get_values_device(self, req, ValuesFormat::Xml),
      "/pigeon/device/ws" => accept_websocket_device(self, req).await,
      "/pigeon/device/firmware/target" => get_firmware_target_device(self, req).await,
      "/pigeon/device/telemetry" => report_telemetry_device(self, req).await,
      "/pigeon/device/telemetry/verify" => verify_telemetry_device(self, req).await,
      "/pigeon/device/telemetry/write" => write_telemetry_device(self, req).await,
      "/pigeon/device/telemetry/endpoint" => read_telemetry_endpoint_device(self, req).await,
      "/pigeon/telemetry/get" => get_telemetry_latest(self, req).await,
      "/pigeon/demo/telemetry" => get_telemetry_latest_demo(self, req).await,
      "/pigeon/telemetry-endpoint/update" => update_telemetry_endpoint(self, req).await,
      "/pigeon/authz/check" => check_authorized(self, req).await,
      "/pigeon/device/logs" => report_logs_device(self, req).await,
      "/pigeon/logs/get" => get_logs(self, req).await,
      "/pigeon/shadow/update" => update_shadow(self, req).await,
      // Trusted-internal like `/pigeon/acl/grant`: only the flock-config queue consumer calls it.
      "/pigeon/shadow/flock" => apply_flock_config(self, req).await,
      "/pigeon/token/refresh" => refresh_token(self, req).await,
      // Trusted-internal: only the activity record reads it, to say what a write changes.
      // `null` for a deleted pigeon, whose object still answers.
      "/pigeon/internal/shadow" => match find_shadow_view(self) {
        Ok(view) => Response::from_json(&view),
        Err(e) => {
          console_error!("PigeonShadow READ error: {e}");
          Response::error("Internal Server Error", 500)
        }
      },
      "/pigeon/internal/psk" => get_device_psk_internal(self, req).await,
      "/pigeon/delete" => delete(self, req).await,
      "/pigeon/shell/execute" => execute_shell_command(self, req).await,
      // Trusted-internal like `/pigeon/acl/grant`: this DO has no public address, and the only
      // caller is the ThingSpace callback route after all three of its gates.
      "/pigeon/nidd/uplink" => nidd_uplink(self, req).await,
      "/pigeon/nidd/missed" => nidd_missed(self),
      _ => Response::error("Not Found", 404),
    };

    if is_device_contact_path(&path) {
      return mark_device_contact(self, response);
    }
    response
  }

  /// Runs for every frame on a hibernation-accepted socket, including ones
  /// that woke this DO from eviction. Auth happened once, at
  /// `accept_websocket_device`, and isn't re-checked per frame. A frame
  /// gets the connection closed rather than processed when it isn't text
  /// (the protocol is JSON-text-only), exceeds `MAX_WS_FRAME_BYTES`, or
  /// fails the flood check.
  async fn websocket_message(
    &self,
    ws: WebSocket,
    message: WebSocketIncomingMessage,
  ) -> Result<()> {
    let WebSocketIncomingMessage::String(text) = message else {
      console_error!("WS: binary frame from pigeon {}, closing", self.state.id());
      let _ = ws.close(Some(4001), Some("binary frames not supported"));
      return Ok(());
    };

    if text.len() > MAX_WS_FRAME_BYTES {
      console_error!(
        "WS: oversize frame ({} bytes) from pigeon {}, closing",
        text.len(),
        self.state.id()
      );
      let _ = ws.close(Some(4002), Some("frame too large"));
      return Ok(());
    }

    if !check_rate_limit(&ws) {
      console_error!("WS: frame flood from pigeon {}, closing", self.state.id());
      let _ = ws.close(Some(4008), Some("rate limit exceeded"));
      return Ok(());
    }

    let frame = match serde_json::from_str::<WsInboundFrame>(&text) {
      Ok(f) => f,
      Err(e) => {
        console_error!("WS: malformed frame from pigeon {}: {e}", self.state.id());
        let _ = ws.close(Some(4003), Some("malformed frame"));
        return Ok(());
      }
    };

    // Any frame that parses is the device alive, whatever becomes of it below.
    let seen = note_device_seen(self);

    // Only the two frames that tally a billable message are fused; a
    // paused account can still ping and still answer a shell command,
    // neither of which is billed or stored.
    if frame.is_billable() && device_ingest_paused(self).await {
      console_error!("WS: ingest paused for pigeon {}, closing", self.state.id());
      let _ = ws.close(
        Some(WS_CLOSE_INGEST_PAUSED),
        Some("free tier message allowance exhausted"),
      );
      if let Some(at) = seen {
        send_seen(self, at).await;
      }
      return Ok(());
    }

    let carried = match frame {
      WsInboundFrame::Telemetry { metrics, reports } => {
        handle_ws_telemetry(self, metrics, reports, seen).await
      }
      WsInboundFrame::ShadowReport {
        current_version,
        current_config,
      } => {
        handle_ws_shadow_report(
          self,
          &PigeonShadowReportRequest {
            current_version,
            current_config,
          },
        )
        .await;
        false
      }
      WsInboundFrame::Ping => {
        if let Err(e) = ws.send(&WsOutboundFrame::Pong) {
          console_error!("WS: pong send failed for pigeon {}: {e}", self.state.id());
        }
        false
      }
      WsInboundFrame::Pong => false,
      WsInboundFrame::ShellOutput {
        request_id,
        output,
        exit_code,
        truncated,
      } => {
        handle_ws_shell_output(self, &request_id, output, exit_code, truncated);
        false
      }
    };

    if let Some(at) = seen
      && !carried
    {
      send_seen(self, at).await;
    }

    Ok(())
  }

  /// Must be overridden once any socket is accepted -- the trait default
  /// panics via `unimplemented!()`.
  async fn websocket_close(
    &self,
    _ws: WebSocket,
    code: usize,
    reason: String,
    was_clean: bool,
  ) -> Result<()> {
    console_log!(
      "WS closed for pigeon {}: code={code} reason={reason} clean={was_clean}",
      self.state.id()
    );
    clear_shell_waiters(self, "socket closed");
    Ok(())
  }

  /// Same as `websocket_close` -- without this override a transport error
  /// panics the DO instead of just logging.
  async fn websocket_error(&self, _ws: WebSocket, error: worker::Error) -> Result<()> {
    console_error!("WS error for pigeon {}: {error}", self.state.id());
    clear_shell_waiters(self, "socket error");
    Ok(())
  }
}

/// Drops every pending `shell_waiters` entry when the device's socket goes
/// away mid-command -- dropping a `oneshot::Sender` resolves its paired
/// `Receiver` with `Err(Canceled)`, so the awaiting request fails fast
/// instead of sitting out its timeout. Clearing the whole map is safe:
/// only one device socket per pigeon ever exists
/// (`accept_websocket_device`), so there's no second connection whose
/// waiters this could wrongly cancel.
fn clear_shell_waiters(pigeons: &Pigeons, reason: &str) {
  let mut waiters = pigeons.shell_waiters.borrow_mut();
  if !waiters.is_empty() {
    console_log!(
      "Shell: clearing {} pending waiter(s) for pigeon {} ({reason})",
      waiters.len(),
      pigeons.state.id()
    );
    waiters.clear();
  }
}

/// Closes every open device-class socket for this pigeon with `code`/
/// `reason`. Shared by the socket-steal path in `accept_websocket_device`
/// and the token-revoke/pigeon-delete paths below -- all three are the same
/// operation (evict whoever is currently holding this pigeon's one device
/// socket), just triggered by different events and reported with a
/// different code. `get_websockets_with_tag` returns at most one entry in
/// practice (one socket per pigeon is enforced at accept), but this walks
/// the whole set rather than assuming that invariant holds.
fn close_device_sockets(pigeons: &Pigeons, code: u16, reason: &str) {
  for socket in pigeons.state.get_websockets_with_tag(WS_DEVICE_TAG) {
    let _ = socket.close(Some(code), Some(reason));
  }
}

/// The access levels a dashboard-facing DO route can require -- the literal
/// role strings `"owner"` and [`VIEWER`] on a matching `pigeon_acl` row are
/// the only special-cased values.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AclLevel {
  View,
  Member,
  Owner,
}

/// The role of a row that lets the caller see the pigeon and change nothing.
const VIEWER: &str = "viewer";

/// Every dashboard-facing check in this DO funnels through here (the
/// gateway-side counterpart is `helpers/orgs.rs::authorize_flock`), so a
/// future central-authz swap stays contained to one function.
///
/// The rule itself is `caller_rows`; the full matrix is in `docs/api.md`.
///
/// Both headers are internal, gateway-set values (this DO is never
/// internet-reachable; `proxy_to_pigeon_do` builds them from the validated
/// session) -- a device or demo request never reaches this function.
fn authorize_dashboard(
  pigeons: &Pigeons,
  req: &Request,
  level: AclLevel,
) -> Result<(), Result<Response, worker::Error>> {
  let Ok(Some(requesting_user)) = req.headers().get("X-User-Id") else {
    return Err(Response::error("Request missing 'X-User-Id'", 400));
  };

  let rows = pigeons
    .sql
    .exec("SELECT entity_id, role FROM pigeon_acl;", None)
    .map_err(Err)?
    .to_array::<PigeonAcl>()
    .map_err(Err)?;

  let user_uuid = uuid::Uuid::parse_str(&requesting_user).ok();

  // A deleted pigeon has no row left and opens to nobody, whoever Postgres still says holds it.
  let allowed = !rows.is_empty()
    && caller_rows(&rows, user_uuid, &org_access(req))
      .iter()
      .any(|(row, manages)| match level {
        AclLevel::View => true,
        AclLevel::Member => row.role != VIEWER,
        AclLevel::Owner => *manages,
      });

  if allowed {
    Ok(())
  } else {
    Err(match level {
      AclLevel::View => Response::error("Forbidden: You do not have access to this Pigeon", 403),
      AclLevel::Member => Response::error("Forbidden: You cannot change this Pigeon", 403),
      AclLevel::Owner => Response::error("Forbidden: Only an owner or admin can do this", 403),
    })
  }
}

fn org_access(req: &Request) -> OrgAccess {
  req
    .headers()
    .get("X-Org-Roles")
    .ok()
    .flatten()
    .and_then(|raw| serde_json::from_str(&raw).ok())
    .unwrap_or_default()
}

/// The row an organization holds its pigeon by, whether or not this DO has it stored.
fn org_row(org_id: uuid::Uuid) -> PigeonAcl {
  PigeonAcl {
    entity_id: org_id,
    role: "owner".to_string(),
  }
}

/// An organization's row as someone with `role` there holds it.
fn seen_as(mut row: PigeonAcl, role: OrgRole) -> PigeonAcl {
  if role == OrgRole::Viewer {
    row.role = VIEWER.to_string();
  }
  row
}

/// The rows the caller reaches this pigeon through, their own first, each with whether it
/// reaches owner level.
///
/// An organization's pigeon counts only the caller's role in that organization: the row of the
/// person who registered it, or of a guest, stays stored and opens nothing. A person's pigeon
/// counts every row. With the holder unknown a personal row counts only when it is alone, because
/// an organization's pigeon normally carries the organization's row beside it. A row reached
/// through an organization that the caller only views says so in its role.
fn caller_rows(
  rows: &[PigeonAcl],
  user: Option<uuid::Uuid>,
  access: &OrgAccess,
) -> Vec<(PigeonAcl, bool)> {
  let role_in = |org_id: uuid::Uuid| {
    let entry = access.roles.iter().find(|e| e.id == org_id);
    entry.map(|e| e.role)
  };
  if let Some(PigeonHolder::Org(org_id)) = access.holder {
    let role = role_in(org_id);
    return role
      .map(|role| (seen_as(org_row(org_id), role), role.is_manager()))
      .into_iter()
      .collect();
  }
  let own_counts = access.holder.is_some() || rows.len() == 1;
  let own = rows
    .iter()
    .filter(|row| own_counts && Some(row.entity_id) == user)
    .map(|row| (row.clone(), row.role == "owner"));
  let through_org = rows.iter().filter_map(|row| {
    let role = role_in(row.entity_id)?;
    let manages = row.role == "owner" && role.is_manager();
    Some((seen_as(row.clone(), role), manages))
  });
  own.chain(through_org).collect()
}

/// Thin wrappers -- all real logic lives in `authorize_dashboard`.
fn may_view(pigeons: &Pigeons, req: &Request) -> Result<(), Result<Response, worker::Error>> {
  authorize_dashboard(pigeons, req, AclLevel::View)
}

fn is_authorized(pigeons: &Pigeons, req: &Request) -> Result<(), Result<Response, worker::Error>> {
  authorize_dashboard(pigeons, req, AclLevel::Member)
}

fn is_owner(pigeons: &Pigeons, req: &Request) -> Result<(), Result<Response, worker::Error>> {
  authorize_dashboard(pigeons, req, AclLevel::Owner)
}

/// Strips every secret from a `Pigeon` before it leaves the DO via a GET
/// route -- the connector token, PSK or claim key and the telemetry
/// endpoint's `auth_token` are only ever returned by the request that sets
/// them.
fn strip_secrets(pigeon: &mut Pigeon) {
  pigeon.connector = crate::helpers::connector_without_secrets(&pigeon.connector);

  if let Some(endpoint) = pigeon.telemetry_endpoint.as_mut() {
    endpoint.auth_token = None;
  }
}

async fn get(pigeons: &Pigeons, req: Request) -> Result<Response> {
  unwrap_or_return_response!(may_view(pigeons, &req));

  match pigeons.sql.exec(
    &format!("SELECT {PIGEON_COLUMNS}, {CONTACT_COLUMNS} FROM pigeons LIMIT 1;"),
    None,
  ) {
    Ok(cursor) => match one_row::<PigeonRow>(&cursor) {
      Ok(p) => {
        let mut pigeon = Pigeon::from(p);
        strip_secrets(&mut pigeon);
        Response::from_json(&pigeon)
      }
      Err(e) => {
        console_error!("Pigeon deserialization error: {e}");
        Response::error("Internal Server Error", 500)
      }
    },
    Err(e) => {
      console_error!("Pigeons READ error: {e}");
      Response::error("Internal Server Error", 500)
    }
  }
}

async fn get_detail(pigeons: &Pigeons, req: Request) -> Result<Response> {
  unwrap_or_return_response!(may_view(pigeons, &req));

  let mut pigeon = match pigeons.sql.exec(
    &format!("SELECT {PIGEON_COLUMNS}, {CONTACT_COLUMNS} FROM pigeons LIMIT 1;"),
    None,
  ) {
    Ok(cursor) => match one_row::<PigeonRow>(&cursor) {
      Ok(p) => Pigeon::from(p),
      Err(e) => {
        console_error!("Pigeon deserialization error: {e}");
        return Response::error("Internal Server Error", 500);
      }
    },
    Err(e) => {
      console_error!("Pigeons READ error: {e}");
      return Response::error("Internal Server Error", 500);
    }
  };

  strip_secrets(&mut pigeon);

  let shadow = match read_shadow_view(pigeons) {
    Ok(view) => view,
    Err(e) => {
      console_error!("PigeonShadow READ error: {e}");
      return Response::error("Internal Server Error", 500);
    }
  };

  let Ok(Some(requesting_user)) = req.headers().get("X-User-Id") else {
    return Response::error("Request missing 'X-User-Id'", 400);
  };

  let rows = match pigeons
    .sql
    .exec("SELECT entity_id, role FROM pigeon_acl;", None)
  {
    Ok(cursor) => match cursor.to_array::<PigeonAcl>() {
      Ok(rows) => rows,
      Err(e) => {
        console_error!("PigeonAcl deserialization error: {e}");
        return Response::error("Internal Server Error", 500);
      }
    },
    Err(e) => {
      console_error!("PigeonAcl READ error: {e}");
      return Response::error("Internal Server Error", 500);
    }
  };

  let user_uuid = uuid::Uuid::parse_str(&requesting_user).ok();
  let own = caller_rows(&rows, user_uuid, &org_access(&req))
    .into_iter()
    .next();

  let Some((mut acl, manages)) = own else {
    // Unreachable in practice: is_authorized above already matched one of
    // these same rows for this same principal set.
    console_error!("PigeonAcl lookup found no row for an authorized caller");
    return Response::error("Internal Server Error", 500);
  };

  // The dashboard offers its controls by this role, so it says what the caller may do.
  if !manages && acl.role == "owner" {
    acl.role = "member".to_string();
  }

  Response::from_json(&PigeonDetail {
    pigeon,
    shadow,
    acl,
  })
}

/// Creates this pigeon in its fresh Durable Object: the row, the creator's owner ACL and an empty
/// shadow, with every connector credential minted here. The body's connector only names the
/// variant, except a `Nidd` connector's IMEI, which must name this very object: a second create
/// for one IMEI lands here too and answers 409. A statement or read-back that fails after the
/// first row is written removes what was written.
async fn create(pigeons: &Pigeons, mut req: Request) -> Result<Response> {
  let Ok(Some(user_id)) = req.headers().get("X-User-Id") else {
    return Response::error("Request missing 'X-User-Id'", 400);
  };

  let user_uuid = uuid::Uuid::parse_str(&user_id).map_err(|e| {
    console_error!("Invalid X-User-Id format: {e}");
    worker::Error::RustError("Bad Request: Invalid X-User-Id format".into())
  })?;

  let row = match req.json::<PigeonCreateRequest>().await {
    Ok(data) => data,
    Err(e) => {
      console_error!("Pigeons CREATE json parse error: {e}");
      return Response::error("Bad Request: Invalid JSON", 400);
    }
  };

  let do_id = pigeons.state.id().to_string();

  let (public_key, device_token, expires_at) = match mint_device_credential() {
    Ok(t) => t,
    Err(e) => {
      console_error!("Device credential mint error: {e}");
      return Response::error("Internal Server Error", 500);
    }
  };

  let server_connector = match row.connector {
    Connector::Https(_) => Connector::Https(HttpsConfig {
      endpoint: build_http_endpoint(&pigeons.env, &do_id),
      token: device_token,
    }),
    Connector::Coap(_) => {
      // Separate short PSK: the bearer token is too long to be a PSK on
      // constrained stacks (see mint_device_psk). Minted here so one
      // create/refresh rotates both credentials together.
      let psk = match mint_device_psk() {
        Ok(p) => p,
        Err(e) => {
          console_error!("CoAP PSK mint error: {e}");
          return Response::error("Internal Server Error", 500);
        }
      };
      Connector::Coap(CoapConfig {
        endpoint: build_coap_endpoint(&pigeons.env, &do_id),
        token: device_token,
        tls_psk_identity: Some(do_id.clone()),
        tls_psk_secret: Some(psk),
      })
    }
    // Both credentials, because the broker accepts both handshakes on one
    // listener: a certificate session authenticates with the token as its
    // CONNECT password, a PSK session with the pair.
    Connector::Mqtt(_) => {
      let psk = match mint_device_psk() {
        Ok(p) => p,
        Err(e) => {
          console_error!("MQTT PSK mint error: {e}");
          return Response::error("Internal Server Error", 500);
        }
      };
      Connector::Mqtt(MqttConfig {
        endpoint: build_mqtt_endpoint(&pigeons.env),
        token: device_token,
        tls_psk_identity: Some(do_id.clone()),
        tls_psk_secret: Some(psk),
      })
    }
    // The IMEI is the one field read from the request: it names this DO, so a callback carrying
    // it reaches the pigeon with no index. The claim key proves a device was built for it.
    Connector::Nidd(requested) => {
      let imei = requested.imei;
      if !capsules::imei_is_valid(&imei) {
        return Response::error(
          "Bad Request: IMEI must be 15 digits ending in its check digit",
          400,
        );
      }
      let named = pigeons.env.durable_object("PIGEONS").and_then(|namespace| {
        namespace
          .id_from_name(&nidd_object_name(&imei))
          .map(|id| id.to_string())
      });
      if named.ok().as_deref() != Some(do_id.as_str()) {
        console_error!("Nidd create reached an object its IMEI does not name: {do_id}");
        return Response::error("Internal Server Error", 500);
      }
      if pigeon_exists(pigeons) {
        return Response::error("Conflict: a pigeon with this IMEI already exists", 409);
      }
      let claim_key = match mint_device_psk() {
        Ok(key) => key,
        Err(e) => {
          console_error!("NIDD claim key mint error: {e}");
          return Response::error("Internal Server Error", 500);
        }
      };
      Connector::Nidd(NiddConfig {
        endpoint: build_nidd_endpoint(),
        token: device_token,
        imei,
        claim_key: Some(claim_key),
      })
    }
  };

  let connector_json = serde_json::to_string(&server_connector).unwrap_or_default();

  let pigeon = match pigeons.sql.exec(
  &format!("INSERT INTO pigeons (id, flock_id, serial, name, tags, connector, token_expires_at, device_public_key, board) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING {PIGEON_COLUMNS};"),
  vec![
    do_id.clone().into(),
    row.flock_id.to_string().into(),
    row.serial.into(),
    row.name.into(),
    row.tags.into(),
    connector_json.into(),
    expires_at.unix_timestamp().into(),
    public_key.into(),
    row.board.into(),
  ],
) {
    Ok(cursor) => match one_row::<PigeonRow>(&cursor) {
      Ok(p) => Pigeon::from(p),
      Err(e) => {
        console_error!("Pigeon deserialization error: {e}");
        return clear_failed_create(pigeons);
      }
    },
    Err(e) => {
      console_error!("Pigeons create execution error: {e}");
      return Response::error("Internal Server Error", 500);
    }
  };

  if let Err(e) = pigeons.sql.exec(
    "INSERT INTO pigeon_acl (entity_id, role) VALUES (?, 'owner');",
    vec![user_id.into()],
  ) {
    console_error!("Pigeon ACL create execution error: {e}");
    return clear_failed_create(pigeons);
  }

  let shadow = match pigeons.sql.exec(
    "INSERT INTO pigeon_shadow (id) VALUES (?) RETURNING target_version, current_version, target_config, current_config, updated_at;",
    vec![do_id.into()],
  ) {
    Ok(cursor) => match one_row::<PigeonShadowRow>(&cursor) {
      Ok(s) => PigeonShadow::from(s),
      Err(e) => {
        console_error!("PigeonShadow deserialization error: {e}");
        return clear_failed_create(pigeons);
      }
    },
    Err(e) => {
      console_error!("Pigeon shadow create execution error: {e}");
      return clear_failed_create(pigeons);
    }
  };

  let response = PigeonDetail {
    pigeon,
    acl: PigeonAcl {
      entity_id: user_uuid,
      role: "owner".to_string(),
    },
    shadow: shadow.into(),
  };

  let mut location = String::with_capacity(72);
  location.push_str("/pigeons/");
  location.push_str(&response.pigeon.id);

  ResponseBuilder::new()
    .with_status(201)
    .with_header("Location", &location)?
    .from_json(&response)
}

/// Removes what a failed `create` wrote after its `pigeons` INSERT and answers 500. The three
/// statements share no transaction, and a Nidd pigeon's IMEI names this object, so a row left
/// here would answer every retry 409 while no Postgres row lists the pigeon. Nothing awaits
/// between the INSERT and here, so these rows are this create's own; the shadow cascades.
fn clear_failed_create(pigeons: &Pigeons) -> Result<Response> {
  for statement in ["DELETE FROM pigeon_acl;", "DELETE FROM pigeons;"] {
    if let Err(e) = pigeons.sql.exec(statement, None) {
      console_error!(
        "Pigeon create: cleanup failed for pigeon {}: {e}",
        pigeons.state.id()
      );
    }
  }
  Response::error("Internal Server Error", 500)
}

/// Mints this pigeon a new token, and a new PSK or claim key for the variants that carry one,
/// revoking the old credentials; a Nidd pigeon is also unclaimed. Owner only. A stored connector
/// this build cannot parse is refused with 500 rather than rebuilt, so a refresh can never
/// overwrite what it does not understand.
async fn refresh_token(pigeons: &Pigeons, req: Request) -> Result<Response> {
  unwrap_or_return_response!(is_owner(pigeons, &req));

  let do_id = pigeons.state.id().to_string();

  let (public_key, device_token, expires_at) = match mint_device_credential() {
    Ok(t) => t,
    Err(e) => {
      console_error!("Device credential mint error: {e}");
      return Response::error("Internal Server Error", 500);
    }
  };

  // Read the current pigeon to keep its connector type.
  let row = match pigeons.sql.exec(
    &format!("SELECT {PIGEON_COLUMNS} FROM pigeons LIMIT 1;"),
    None,
  ) {
    Ok(cursor) => match one_row::<PigeonRow>(&cursor) {
      Ok(p) => p,
      Err(e) => {
        console_error!("Pigeon deserialization error: {e}");
        return Response::error("Internal Server Error", 500);
      }
    },
    Err(e) => {
      console_error!("Pigeons READ error: {e}");
      return Response::error("Internal Server Error", 500);
    }
  };

  // Parsed here, not through `From<PigeonRow>`, which reads a connector it does not know as an
  // empty `Https` one. Writing that back would destroy a connector a newer build minted, which is
  // exactly what a rollback past that build would otherwise do.
  let Ok(stored_connector) = serde_json::from_str::<Connector>(&row.connector) else {
    console_error!("Pigeon token refresh: stored connector unreadable");
    return Response::error("Internal Server Error: stored connector unreadable", 500);
  };
  let mut pigeon = Pigeon::from(row);

  pigeon.connector = match &stored_connector {
    Connector::Https(_) => {
      let endpoint = build_http_endpoint(&pigeons.env, &do_id);
      Connector::Https(HttpsConfig {
        endpoint,
        token: device_token.clone(),
      })
    }
    Connector::Coap(_) => {
      let psk = match mint_device_psk() {
        Ok(p) => p,
        Err(e) => {
          console_error!("CoAP PSK mint error: {e}");
          return Response::error("Internal Server Error", 500);
        }
      };
      Connector::Coap(CoapConfig {
        endpoint: build_coap_endpoint(&pigeons.env, &do_id),
        token: device_token,
        tls_psk_identity: Some(do_id.clone()),
        tls_psk_secret: Some(psk),
      })
    }
    Connector::Mqtt(_) => {
      let psk = match mint_device_psk() {
        Ok(p) => p,
        Err(e) => {
          console_error!("MQTT PSK mint error: {e}");
          return Response::error("Internal Server Error", 500);
        }
      };
      Connector::Mqtt(MqttConfig {
        endpoint: build_mqtt_endpoint(&pigeons.env),
        token: device_token,
        tls_psk_identity: Some(do_id.clone()),
        tls_psk_secret: Some(psk),
      })
    }
    // Unlike every other arm, kept rather than rebuilt: the IMEI binds the device to this
    // object, and rebuilding it would unbind the device. The new claim key revokes the old
    // build, as a new token revokes the other variants'.
    Connector::Nidd(stored) => {
      let claim_key = match mint_device_psk() {
        Ok(key) => key,
        Err(e) => {
          console_error!("NIDD claim key mint error: {e}");
          return Response::error("Internal Server Error", 500);
        }
      };
      Connector::Nidd(NiddConfig {
        endpoint: stored.endpoint.clone(),
        token: device_token,
        imei: stored.imei.clone(),
        claim_key: Some(claim_key),
      })
    }
  };

  let connector_json = serde_json::to_string(&pigeon.connector).map_err(|e| {
    console_error!("Connector serialization error: {e}");
    worker::Error::RustError("Internal Server Error".into())
  })?;

  // Overwriting device_public_key is what revokes the previous token: the
  // old signature can never verify again, regardless of the token's own
  // embedded expiry.
  match pigeons.sql.exec(
    "UPDATE pigeons SET connector = ?, token_expires_at = ?, device_public_key = ? WHERE id = ?;",
    vec![
      connector_json.into(),
      expires_at.unix_timestamp().into(),
      public_key.into(),
      do_id.into(),
    ],
  ) {
    Ok(_) => {
      // The old key is already unverifiable at this point, but a socket
      // opened under it was authenticated once, at accept, not per frame
      // (see `websocket_message`) -- without this it would keep receiving
      // `shadow_update` pushes and relaying `shell_cmd` on the credential
      // this refresh was meant to kill. The device's WS client reconnects
      // on any close and re-authenticates with whatever token it currently
      // has, which is where a stale reconnect actually gets refused.
      close_device_sockets(pigeons, WS_CLOSE_TOKEN_REVOKED, "token revoked");

      // The claim was made with the old key, so the device is refused until it is rebuilt.
      if matches!(pigeon.connector, Connector::Nidd(_))
        && let Err(e) = pigeons.sql.exec(
          "UPDATE pigeon_nidd SET claimed_at = NULL, line_id = NULL;",
          None,
        )
      {
        console_error!("Pigeon token refresh: unclaiming failed: {e}");
        return Response::error("Internal Server Error", 500);
      }

      match pigeons.sql.exec(
        &format!("SELECT {PIGEON_COLUMNS}, {CONTACT_COLUMNS} FROM pigeons LIMIT 1;"),
        None,
      ) {
        Ok(cursor) => match one_row::<PigeonRow>(&cursor) {
          Ok(p) => Response::from_json(&Pigeon::from(p)),
          Err(e) => {
            console_error!("Pigeon token refresh error: {e}");
            Response::error("Internal Server Error", 500)
          }
        },
        Err(e) => {
          console_error!("Pigeon token refresh error: {e}");
          Response::error("Internal Server Error", 500)
        }
      }
    }
    Err(e) => {
      console_error!("Pigeon token refresh error: {e}");
      Response::error("Internal Server Error", 500)
    }
  }
}

/// Trusted-internal PSK lookup for the protocol terminators -- the CoAP
/// one (`loft`) and the MQTT broker (`pigeonhole`), both in their own
/// repos. Dispatched at `/pigeon/internal/psk`, reached only from the
/// gateway's service-secret-gated `GET /internal/device-psk/:pigeon_id`
/// route or its older `/internal/coap-psk/:pigeon_id` name (this DO is
/// never internet-reachable, same trust argument as `grant_acl_internal`
/// above; the gateway has already verified the terminator's shared service
/// secret before dispatching here). Returns this pigeon's PSK pair plus
/// its bearer token -- the ONE deliberate exception to the strip-on-read
/// rule for connector secrets, because a PSK terminator can neither
/// complete a handshake without the key nor act upstream for the device
/// without the token. Possession grants exactly "act as this one device":
/// every proxied request still passes the device routes' own
/// `verify_device_token` check end-to-end. Answers for any PSK-bearing
/// connector, since which transport minted the pair says nothing about
/// which terminator is entitled to resolve it -- both hold the same
/// service secret. 404 for an Https-connector pigeon (nothing to hand out)
/// and for a deleted/never-created pigeon's empty DO (via `one_row`).
async fn get_device_psk_internal(pigeons: &Pigeons, _req: Request) -> Result<Response> {
  let pigeon = match pigeons.sql.exec(
    &format!("SELECT {PIGEON_COLUMNS} FROM pigeons LIMIT 1;"),
    None,
  ) {
    Ok(cursor) => match one_row::<PigeonRow>(&cursor) {
      Ok(p) => Pigeon::from(p),
      Err(_) => {
        // Empty DO: unknown identity. No console_error -- this is the
        // expected outcome for a probe of a nonexistent pigeon id.
        return Response::error("Not Found", 404);
      }
    },
    Err(e) => {
      console_error!("Pigeons READ error: {e}");
      return Response::error("Internal Server Error", 500);
    }
  };

  let Some((identity, secret)) = pigeon.connector.psk() else {
    return Response::error("Not Found", 404);
  };

  Response::from_json(&capsules::CoapPskLookup {
    identity: identity.to_string(),
    secret: secret.to_string(),
    token: pigeon.connector.token().to_string(),
  })
}

/// Deletes this pigeon. Durable Objects have no explicit "delete yourself"
/// API — an object becomes eligible for eviction once its storage is
/// empty — so this wipes every row this DO owns instead. `pigeon_shadow`
/// cascades via its foreign key; the tables scoped to this DO's single
/// pigeon rather than keyed by pigeon id — `pigeon_acl`,
/// `pigeon_telemetry_latest`, `pigeon_log_chunks`, `pigeon_nidd` and
/// `pigeon_seen` — have none, so each is cleared explicitly.
async fn delete(pigeons: &Pigeons, req: Request) -> Result<Response> {
  unwrap_or_return_response!(is_owner(pigeons, &req));

  if let Err(e) = pigeons.sql.exec("DELETE FROM pigeon_acl;", None) {
    console_error!("Pigeon ACL delete execution error: {e}");
    return Response::error("Internal Server Error", 500);
  }

  // No FK to `pigeons`, so unlike `pigeon_shadow` this doesn't cascade off
  // the delete below -- a wiped pigeon would otherwise keep serving its old
  // readings to whoever the ACL let back in.
  if let Err(e) = pigeons
    .sql
    .exec("DELETE FROM pigeon_telemetry_latest;", None)
  {
    console_error!("Pigeon telemetry delete execution error: {e}");
    return Response::error("Internal Server Error", 500);
  }

  // No FK either, so the ring buffer outlives the pigeon unless it is wiped
  // here; the privacy policy promises a deleted device's logs go with it.
  if let Err(e) = pigeons.sql.exec("DELETE FROM pigeon_log_chunks;", None) {
    console_error!("Pigeon log delete execution error: {e}");
    return Response::error("Internal Server Error", 500);
  }

  // The claim and the uplinks seen go with the pigeon, so a recreate under the same IMEI
  // starts unclaimed.
  if let Err(e) = pigeons.sql.exec("DELETE FROM pigeon_nidd;", None) {
    console_error!("Pigeon NIDD state delete execution error: {e}");
    return Response::error("Internal Server Error", 500);
  }

  // A Nidd pigeon recreated under the same IMEI reuses this object, and must not inherit the
  // old pigeon's layers either.
  if let Err(e) = pigeons.sql.exec("DELETE FROM pigeon_layers;", None) {
    console_error!("Pigeon layers delete execution error: {e}");
    return Response::error("Internal Server Error", 500);
  }

  // A Nidd pigeon recreated under the same IMEI reuses this object, and must not inherit the
  // old device's contact.
  if let Err(e) = pigeons.sql.exec("DELETE FROM pigeon_seen;", None) {
    console_error!("Pigeon contact stamp delete execution error: {e}");
    return Response::error("Internal Server Error", 500);
  }

  match pigeons.sql.exec(
    "DELETE FROM pigeons WHERE id = ?;",
    vec![pigeons.state.id().to_string().into()],
  ) {
    Ok(_) => {
      // The storage wipe above doesn't end an already-open socket -- a
      // hibernating connection has no tie to the SQL rows it reads/writes,
      // so left alone it would linger, still answering `ping` and silently
      // no-oping `telemetry`/`shadow_report` against now-empty tables,
      // until it happened to drop on its own. Close it explicitly so a
      // deleted pigeon stops looking connected.
      close_device_sockets(pigeons, WS_CLOSE_PIGEON_DELETED, "pigeon deleted");
      Response::ok("Pigeon Deleted")
    }
    Err(e) => {
      console_error!("Pigeon delete execution error: {e}");
      Response::error("Internal Server Error", 500)
    }
  }
}

async fn update(pigeons: &Pigeons, mut req: Request) -> Result<Response> {
  unwrap_or_return_response!(is_authorized(pigeons, &req));

  let row = match req.json::<PigeonUpdateRequest>().await {
    Ok(data) => data,
    Err(e) => {
      console_error!("Pigeon UPDATE json parse error: {e}");
      return Response::error("Bad Request: Invalid JSON", 400);
    }
  };

  // The board decides which images the pigeon takes, so changing it goes with firmware.
  if let Some(board) = &row.board
    && is_owner(pigeons, &req).is_err()
  {
    let stored = match read_pigeon_stripped(pigeons) {
      Ok(pigeon) => pigeon.board,
      Err(e) => {
        console_error!("Pigeon UPDATE: board READ error: {e}");
        return Response::error("Internal Server Error", 500);
      }
    };
    if stored.as_ref() != Some(board) {
      return Response::error(
        "Forbidden: Only an owner or admin can change this pigeon's board",
        403,
      );
    }
  }

  if capsules::holds_nul(&row) {
    return Response::error(capsules::NUL_REFUSED, 400);
  }

  // The connector is not writable here: its credentials are minted in this
  // DO, and a caller-supplied one would strand the device behind a PSK
  // terminator that no longer holds its key. `token/refresh` is the only
  // way it changes.
  match pigeons.sql.exec(
    "UPDATE pigeons SET
      serial = COALESCE(?, serial),
      name = COALESCE(?, name),
      tags = COALESCE(?, tags),
      board = COALESCE(?, board)
    WHERE id = ?;",
    vec![
      row.serial.into(),
      row.name.into(),
      row.tags.into(),
      row.board.into(),
      pigeons.state.id().to_string().into(),
    ],
  ) {
    Ok(_) => read_back_pigeon(pigeons),
    Err(e) => {
      console_error!("Pigeon UPDATE execution error: {e}");
      Response::error("Internal Server Error", 500)
    }
  }
}

/// Moves this pigeon into another flock and installs that flock's layer in the same step, so the
/// device sees one new version at most. The gateway has already checked the caller manages the
/// destination flock and that it answers to the same owner as the current one, so only the
/// pigeon's own ACL applies here; the body is the destination's [`FlockConfigApply`], built by
/// the gateway. A layer that cannot apply here refuses the move with 409, nothing written. A
/// production sign moves without taking any layer. The device's id, token, endpoint and Durable
/// Object are untouched.
async fn update_flock(pigeons: &Pigeons, mut req: Request) -> Result<Response> {
  unwrap_or_return_response!(is_owner(pigeons, &req));

  let apply = match req.json::<FlockConfigApply>().await {
    Ok(data) => data,
    Err(e) => {
      console_error!("Pigeon flock update json parse error: {e}");
      return Response::error("Bad Request: Invalid JSON", 400);
    }
  };

  let do_id = pigeons.state.id().to_string();
  if is_field_pigeon(&do_id) {
    if let Err(e) = pigeons.sql.exec(
      "UPDATE pigeons SET flock_id = ? WHERE id = ?;",
      vec![apply.flock_id.clone().into(), do_id.into()],
    ) {
      console_error!("Pigeon flock update execution error: {e}");
      return Response::error("Internal Server Error", 500);
    }
    return answer_flock_move(pigeons);
  }

  match apply_flock_layer(pigeons, &apply, true) {
    Ok(FlockApplied::Written { .. }) => answer_flock_move(pigeons),
    Ok(FlockApplied::Refused(reason)) => {
      let lead = "Conflict: the destination flock's config cannot apply to this pigeon: ";
      let mut message = String::with_capacity(lead.len() + reason.len());
      message.push_str(lead);
      message.push_str(reason);
      Response::error(message, 409)
    }
    Ok(FlockApplied::Dropped(outcome)) => {
      console_error!("Pigeon flock update: destination layer dropped ({outcome})");
      Response::error("Internal Server Error", 500)
    }
    Err(e) => {
      console_error!("Pigeon flock update execution error: {e}");
      Response::error("Internal Server Error", 500)
    }
  }
}

/// The move's answer: the pigeon as `read_back_pigeon` reads it, and the shadow the gateway
/// mirrors.
fn answer_flock_move(pigeons: &Pigeons) -> Result<Response> {
  let pigeon = match read_pigeon_stripped(pigeons) {
    Ok(pigeon) => pigeon,
    Err(e) => {
      console_error!("Pigeons READ error: {e}");
      return Response::error("Internal Server Error", 500);
    }
  };
  match read_shadow_view(pigeons) {
    Ok(shadow) => Response::from_json(&FlockMoveAnswer { pigeon, shadow }),
    Err(e) => {
      console_error!("PigeonShadow READ error: {e}");
      Response::error("Internal Server Error", 500)
    }
  }
}

/// Holds this pigeon out of every alert evaluation, or releases it. This
/// row is what the dashboard's badge reads; the Postgres mirror the gateway
/// keeps in step is what the alert evaluator reads. Nothing the device
/// sees changes: it keeps reporting and is billed as usual. A repeated
/// suspend keeps the first stamp, so the toggle is a safe retry.
async fn update_suspension(pigeons: &Pigeons, mut req: Request) -> Result<Response> {
  unwrap_or_return_response!(is_authorized(pigeons, &req));

  let body = match req.json::<PigeonSuspensionRequest>().await {
    Ok(data) => data,
    Err(e) => {
      console_error!("Pigeon suspension json parse error: {e}");
      return Response::error("Bad Request: Invalid JSON", 400);
    }
  };

  let statement = if body.suspended {
    "UPDATE pigeons SET suspended_at = COALESCE(suspended_at, unixepoch()) WHERE id = ?;"
  } else {
    "UPDATE pigeons SET suspended_at = NULL WHERE id = ?;"
  };

  match pigeons
    .sql
    .exec(statement, vec![pigeons.state.id().to_string().into()])
  {
    Ok(_) => read_back_pigeon(pigeons),
    Err(e) => {
      console_error!("Pigeon suspension execution error: {e}");
      Response::error("Internal Server Error", 500)
    }
  }
}

/// This pigeon as the mutating routes answer with it, read back after the
/// write so the caller sees the row the DO now holds. Stripped like a read
/// route: neither of these routes can change a credential, so neither has
/// any reason to hand one back.
fn read_back_pigeon(pigeons: &Pigeons) -> Result<Response> {
  match read_pigeon_stripped(pigeons) {
    Ok(pigeon) => Response::from_json(&pigeon),
    Err(e) => {
      console_error!("Pigeons READ error: {e}");
      Response::error("Internal Server Error", 500)
    }
  }
}

/// This pigeon with its contact stamp, its secrets stripped.
fn read_pigeon_stripped(pigeons: &Pigeons) -> Result<Pigeon> {
  let cursor = pigeons.sql.exec(
    &format!("SELECT {PIGEON_COLUMNS}, {CONTACT_COLUMNS} FROM pigeons LIMIT 1;"),
    None,
  )?;
  let mut pigeon = Pigeon::from(one_row::<PigeonRow>(&cursor)?);
  strip_secrets(&mut pigeon);
  Ok(pigeon)
}

async fn get_acl(pigeons: &Pigeons, req: Request) -> Result<Response> {
  unwrap_or_return_response!(may_view(pigeons, &req));

  let Ok(Some(requesting_user)) = req.headers().get("X-User-Id") else {
    return Response::error("Request missing 'X-User-Id'", 400);
  };

  match pigeons.sql.exec(
    "SELECT entity_id, role FROM pigeon_acl WHERE entity_id = ?;",
    vec![requesting_user.into()],
  ) {
    Ok(cursor) => match one_row::<PigeonAcl>(&cursor) {
      Ok(acl) => Response::from_json(&acl),
      Err(e) => {
        console_error!("PigeonAcl deserialization error: {e}");
        Response::error("Internal Server Error", 500)
      }
    },
    Err(e) => {
      console_error!("PigeonAcl READ error: {e}");
      Response::error("Internal Server Error", 500)
    }
  }
}

async fn update_acl(pigeons: &Pigeons, mut req: Request) -> Result<Response> {
  unwrap_or_return_response!(is_owner(pigeons, &req));

  if let Some(PigeonHolder::Org(_)) = org_access(&req).holder {
    return Response::error(
      "Conflict: An organization holds this Pigeon. Add people to the organization instead",
      409,
    );
  }

  let acl = match req.json::<PigeonAclUpdateRequest>().await {
    Ok(data) => data,
    Err(e) => {
      console_error!("PigeonAcl UPDATE json parse error: {e}");
      return Response::error("Bad Request: Invalid JSON", 400);
    }
  };

  if capsules::holds_nul(&acl) {
    return Response::error(capsules::NUL_REFUSED, 400);
  }

  match pigeons.sql.exec(
    "INSERT INTO pigeon_acl (entity_id, role) VALUES (?, ?)
     ON CONFLICT(entity_id) DO UPDATE SET role = excluded.role;",
    vec![acl.entity_id.to_string().into(), acl.role.clone().into()],
  ) {
    // The gateway parses this response as JSON `PigeonAcl` (same success
    // shape as the other DO write handlers) -- a plain-text body here
    // makes that parse fail and 500s the caller after the write already
    // succeeded.
    Ok(_) => Response::from_json(&PigeonAcl {
      entity_id: acl.entity_id,
      role: acl.role,
    }),
    Err(e) => {
      console_error!("PigeonAcl UPDATE execution error: {e}");
      Response::error("Internal Server Error", 500)
    }
  }
}

/// Same write as `update_acl` but with NO `is_owner` gate of its own.
/// Safe because Durable Objects have no public address and the only
/// dispatcher of this path is this Worker's own gateway
/// (`helpers/pigeons.rs::grant_org_acl_via_do`), which authorizes first.
/// Exists because the authorizing user may hold no ACL row on this pigeon
/// at all (their right comes from the flock/org side), so the owner-gated
/// `update_acl` route can't serve these flows.
async fn grant_acl_internal(pigeons: &Pigeons, mut req: Request) -> Result<Response> {
  let acl = match req.json::<PigeonAclUpdateRequest>().await {
    Ok(data) => data,
    Err(e) => {
      console_error!("ACL GRANT json parse error: {e}");
      return Response::error("Bad Request: Invalid JSON", 400);
    }
  };

  match pigeons.sql.exec(
    "INSERT INTO pigeon_acl (entity_id, role) VALUES (?, ?)
     ON CONFLICT(entity_id) DO UPDATE SET role = excluded.role;",
    vec![acl.entity_id.to_string().into(), acl.role.clone().into()],
  ) {
    Ok(_) => Response::from_json(&PigeonAcl {
      entity_id: acl.entity_id,
      role: acl.role,
    }),
    Err(e) => {
      console_error!("ACL GRANT execution error: {e}");
      Response::error("Internal Server Error", 500)
    }
  }
}

async fn list_acl(pigeons: &Pigeons, req: Request) -> Result<Response> {
  unwrap_or_return_response!(is_owner(pigeons, &req));

  if let Some(PigeonHolder::Org(org_id)) = org_access(&req).holder {
    return Response::from_json(&[org_row(org_id)]);
  }

  match pigeons
    .sql
    .exec("SELECT entity_id, role FROM pigeon_acl;", None)
  {
    Ok(cursor) => match cursor.to_array::<PigeonAcl>() {
      Ok(acls) => Response::from_json(&acls),
      Err(e) => {
        console_error!("PigeonAcl LIST error: {e}");
        Response::error("Internal Server Error", 500)
      }
    },
    Err(e) => {
      console_error!("PigeonAcl LIST error: {e}");
      Response::error("Internal Server Error", 500)
    }
  }
}

/// The dashboard's shadow read: the device shadow with both config layers beside it.
async fn get_shadow(pigeons: &Pigeons, req: Request) -> Result<Response> {
  unwrap_or_return_response!(may_view(pigeons, &req));

  match read_shadow_view(pigeons) {
    Ok(view) => Response::from_json(&view),
    Err(e) => {
      console_error!("PigeonShadow READ error: {e}");
      Response::error("Internal Server Error", 500)
    }
  }
}

#[derive(serde::Deserialize)]
struct DevicePublicKeyRow {
  device_public_key: String,
}

/// Device auth for the `/pigeon/device/*` routes. No `X-User-Id`/ACL — a
/// device has no Kratos user identity. Verifies the bearer token against
/// this pigeon's own stored `device_public_key`, which only this DO holds.
///
/// `allow_basic` also takes the token as a Basic password (see `device_token`). Only the values
/// route passes `true`: a sign's web data source can carry a user and password where it may not
/// be able to set a header.
fn is_authorized_device(
  pigeons: &Pigeons,
  req: &Request,
  allow_basic: bool,
) -> std::result::Result<(), Result<Response>> {
  let Ok(Some(auth_header)) = req.headers().get("Authorization") else {
    return Err(Response::error(
      "Unauthorized: Missing Authorization header",
      401,
    ));
  };

  let Some(token) = device_token(&auth_header, allow_basic) else {
    let message = if allow_basic {
      "Unauthorized: Missing Bearer token or Basic password"
    } else {
      "Unauthorized: Missing Bearer token"
    };
    return Err(Response::error(message, 401));
  };

  let public_key = match pigeons
    .sql
    .exec("SELECT device_public_key FROM pigeons LIMIT 1;", None)
  {
    Ok(cursor) => match cursor.to_array::<DevicePublicKeyRow>() {
      // An empty table is a deleted pigeon whose DO is still addressable,
      // not a fault: the device holding that token is permanently
      // unauthorized and needs to read it as such. Told 500 instead, a
      // device retries a deletion forever, and a terminator holding the
      // session open cannot tell the difference between deprovisioning and
      // an outage.
      Ok(rows) => match rows.into_iter().next() {
        Some(row) => row.device_public_key,
        None => return Err(Response::error("Unauthorized: Unknown pigeon", 401)),
      },
      Err(e) => {
        console_error!("Pigeon public key deserialization error: {e}");
        return Err(Response::error("Internal Server Error", 500));
      }
    },
    Err(e) => {
      console_error!("Pigeon public key READ error: {e}");
      return Err(Response::error("Internal Server Error", 500));
    }
  };

  if !verify_device_token(&token, &public_key) {
    return Err(Response::error("Unauthorized: Invalid token", 401));
  }

  Ok(())
}

/// Device-facing shadow read. Unlike `get_shadow`, this is not gated by
/// `is_authorized`/`X-User-Id` — see `is_authorized_device`.
async fn get_shadow_device(pigeons: &Pigeons, req: Request) -> Result<Response> {
  unwrap_or_return_response!(is_authorized_device(pigeons, &req, false));

  match pigeons.sql.exec(
    "SELECT target_version, current_version, target_config, current_config, updated_at FROM pigeon_shadow LIMIT 1;",
    None,
  ) {
    Ok(cursor) => match one_row::<PigeonShadowRow>(&cursor) {
      Ok(s) => Response::from_json(&PigeonShadow::from(s)),
      Err(e) => {
        console_error!("PigeonShadow deserialization error: {e}");
        Response::error("Internal Server Error", 500)
      }
    },
    Err(e) => {
      console_error!("PigeonShadow READ error: {e}");
      Response::error("Internal Server Error", 500)
    }
  }
}

#[derive(serde::Deserialize)]
struct ValuesRow {
  target_version: i32,
  target_config: String,
}

/// A sign's poll for its data items: the effective config's `item.` keys as flat JSON or as
/// `<DataItems>` XML (`capsules::data_items`). Takes the token as a Basic password too, and
/// records no delivery: only a device's own report-back can say it applied a value, and a sign
/// silently drops a value for a name it does not define.
fn get_values_device(pigeons: &Pigeons, req: Request, format: ValuesFormat) -> Result<Response> {
  unwrap_or_return_response!(is_authorized_device(pigeons, &req, true));

  let row = match pigeons.sql.exec(
    "SELECT target_version, target_config FROM pigeon_shadow LIMIT 1;",
    None,
  ) {
    Ok(cursor) => match one_row::<ValuesRow>(&cursor) {
      Ok(row) => row,
      Err(e) => {
        console_error!("Values shadow deserialization error: {e}");
        return Response::error("Internal Server Error", 500);
      }
    },
    Err(e) => {
      console_error!("Values shadow READ error: {e}");
      return Response::error("Internal Server Error", 500);
    }
  };
  let Some(config) = parse_layer(&row.target_config) else {
    console_error!("Values shadow target_config is not a JSON object");
    return Response::error("Internal Server Error", 500);
  };

  let items = capsules::data_items(&config);
  let (body, content_type) = match format {
    ValuesFormat::Json => (
      capsules::data_items_json(&items),
      "application/json; charset=utf-8",
    ),
    ValuesFormat::Xml => (
      capsules::data_items_xml(&items),
      "application/xml; charset=utf-8",
    ),
  };
  // Each answer belongs to one sign and one token, so nothing between may keep a copy.
  Ok(
    ResponseBuilder::new()
      .with_header("Content-Type", content_type)?
      .with_header("Cache-Control", "no-store")?
      .with_header("X-Target-Version", &row.target_version.to_string())?
      .fixed(body.into_bytes()),
  )
}

/// Whether this pigeon's account is a free-tier one that has spent its
/// monthly message allowance, in which case the caller must refuse the
/// report rather than store it.
///
/// Checked in here, not at the gateway, for the surfaces that reach the DO
/// with auth and write in one hop: this is the only point that is both
/// after `is_authorized_device` -- so a caller without a device token
/// never learns anything about the account's billing state -- and before
/// the write. The WS surfaces have no gateway to check at all. Two
/// surfaces are checked at the gateway instead. The HTTP/CoAP telemetry
/// route verifies auth in a separate hop and never reaches these handlers.
/// The NIDD callback authenticates at the gateway and hands `nidd_uplink`
/// the answer, because a Hyperdrive connection opened from this DO may keep
/// it billed for duration, which on a device waking every 15 minutes would
/// cost far more than the uplink itself.
///
/// Fail-open lives inside `check_ingest_fuse`, along with the note
/// on why Hyperdrive's result cache makes a per-report check affordable.
async fn device_ingest_paused(pigeons: &Pigeons) -> bool {
  matches!(
    crate::helpers::check_ingest_fuse(&pigeons.env, &pigeons.state.id().to_string()).await,
    crate::helpers::IngestFuse::Pause
  )
}

/// Device confirms it applied `target_config` by writing its own
/// `current_config` plus the `target_version` it applied (echoed into
/// `current_version`) — never re-derived from `target_version` here, since
/// the device may still be catching up to a newer target.
async fn report_shadow_device(pigeons: &Pigeons, mut req: Request) -> Result<Response> {
  unwrap_or_return_response!(is_authorized_device(pigeons, &req, false));

  if device_ingest_paused(pigeons).await {
    return Response::error(crate::helpers::INGEST_PAUSED_MESSAGE, 429);
  }

  let report = match req.json::<PigeonShadowReportRequest>().await {
    Ok(data) => data,
    Err(e) => {
      console_error!("Shadow REPORT json parse error: {e}");
      return Response::error("Bad Request: Invalid JSON", 400);
    }
  };

  if capsules::holds_nul(&report) {
    return Response::error(capsules::NUL_REFUSED, 400);
  }

  match write_shadow_report(pigeons, &report) {
    Ok(shadow) => Response::from_json(&shadow),
    Err(e) => {
      console_error!("Shadow REPORT execution error: {e}");
      Response::error("Internal Server Error", 500)
    }
  }
}

/// Shared SQL for a device's shadow report-back, used by both the HTTP
/// route and the WS `shadow_report` frame. SQL only -- callers own their
/// auth and any Postgres sync/response shape around it.
fn write_shadow_report(
  pigeons: &Pigeons,
  report: &PigeonShadowReportRequest,
) -> Result<PigeonShadow> {
  let config_str = serde_json::to_string(&report.current_config).map_err(|e| {
    console_error!("Shadow config serialization error: {e}");
    worker::Error::RustError("Internal Server Error".into())
  })?;

  pigeons.sql.exec(
    "UPDATE pigeon_shadow SET current_config = ?, current_version = ? WHERE id = (SELECT id FROM pigeons LIMIT 1);",
    vec![config_str.into(), report.current_version.into()],
  )?;

  let cursor = pigeons.sql.exec(
    "SELECT target_version, current_version, target_config, current_config, updated_at FROM pigeon_shadow LIMIT 1;",
    None,
  )?;
  one_row::<PigeonShadowRow>(&cursor).map(PigeonShadow::from)
}

/// Shadow read with no request/response of its own to shape around --
/// backs `accept_websocket_device`'s initial push.
fn read_shadow(pigeons: &Pigeons) -> Result<PigeonShadow> {
  let cursor = pigeons.sql.exec(
    "SELECT target_version, current_version, target_config, current_config, updated_at FROM pigeon_shadow LIMIT 1;",
    None,
  )?;
  one_row::<PigeonShadowRow>(&cursor).map(PigeonShadow::from)
}

/// The shadow with its layer row beside it, for the dashboard routes only: a device is always
/// sent the bare [`PigeonShadow`] `read_shadow` reads.
fn read_shadow_view(pigeons: &Pigeons) -> Result<PigeonShadowView> {
  find_shadow_view(pigeons)?.ok_or_else(|| worker::Error::RustError("Pigeon not found".into()))
}

/// [`read_shadow_view`] with `None` for a deleted pigeon.
fn find_shadow_view(pigeons: &Pigeons) -> Result<Option<PigeonShadowView>> {
  let cursor = pigeons.sql.exec(
    "SELECT s.target_version, s.current_version, s.target_config, s.current_config, s.updated_at,
       l.pigeon_config, l.flock_config, l.flock_version, l.flock_apply_error
     FROM pigeon_shadow s LEFT JOIN pigeon_layers l ON l.id = 1 LIMIT 1;",
    None,
  )?;
  let row = cursor.to_array::<PigeonShadowViewRow>()?.into_iter().next();
  Ok(row.map(PigeonShadowView::from))
}

/// Device WebSocket upgrade -- the real-time channel for non-cellular
/// devices instead of polling HTTPS. Bearer auth happens exactly once,
/// here, BEFORE the socket is accepted; there is no per-frame re-check
/// (see `DurableObject::websocket_message` above).
///
/// Accepted via the hibernation API (`accept_websocket_with_tags`), not
/// the in-memory `WebSocket::accept()` -- an idle connection survives DO
/// eviction between messages, while `accept()` would keep this DO pinned
/// in memory (billed) for the whole connection. Tagged `WS_DEVICE_TAG` so
/// another socket class can coexist without either class's close/broadcast
/// logic touching the other's sockets.
///
/// Pushes an immediate `shadow_update` snapshot on the fresh socket so a
/// reconnecting device doesn't wait for the next dashboard PUT (or fall
/// back to its own HTTPS GET) to catch up on a `target_config` it missed
/// while disconnected. Sending on `pair.server` before the upgrade
/// response returns is fine -- `accept_websocket_with_tags` only registers
/// the socket, it doesn't gate sending. Best-effort like
/// `broadcast_shadow_update`: a failed read or send is logged, never fails
/// the upgrade.
async fn accept_websocket_device(pigeons: &Pigeons, req: Request) -> Result<Response> {
  unwrap_or_return_response!(is_authorized_device(pigeons, &req, false));

  // Refusing the upgrade is what actually makes the fuse hold on this
  // transport. The per-frame check in `websocket_message` only closes a
  // socket that was already open when the allowance ran out; without this,
  // the device would reconnect immediately and be closed again on its next
  // frame, forever. A 429 at the upgrade instead hands it the same signal
  // the HTTP ingest routes do, which its own back-off already understands.
  if device_ingest_paused(pigeons).await {
    return Response::error(crate::helpers::INGEST_PAUSED_MESSAGE, 429);
  }

  // One active device socket per pigeon: a new connection (e.g. a device
  // reconnecting after a network blip, before its old socket has timed out)
  // replaces the old one rather than coexisting with it.
  close_device_sockets(pigeons, 4009, "replaced by new connection");

  let pair = WebSocketPair::new()?;
  pigeons
    .state
    .accept_websocket_with_tags(&pair.server, &[WS_DEVICE_TAG]);

  match read_shadow(pigeons) {
    Ok(shadow) => {
      if let Err(e) = pair.server.send(&WsOutboundFrame::ShadowUpdate { shadow }) {
        console_error!(
          "WS accept: initial shadow push failed for pigeon {}: {e}",
          pigeons.state.id()
        );
      }
    }
    Err(e) => {
      console_error!(
        "WS accept: shadow read failed for pigeon {}: {e}",
        pigeons.state.id()
      );
    }
  }

  Response::from_websocket(pair.client)
}

#[derive(serde::Deserialize)]
struct ShellExecuteRequest {
  cmd: String,
  #[serde(default)]
  timeout_ms: Option<u32>,
}

#[derive(serde::Serialize)]
struct ShellExecuteResponse {
  output: String,
  exit_code: i32,
  truncated: bool,
}

// Plain constants, not per-env `wrangler.toml` vars -- protocol-level
// limits have no reason to differ by environment.
const SHELL_TIMEOUT_DEFAULT_MS: u64 = 10_000;
const SHELL_TIMEOUT_MAX_MS: u64 = 30_000;

/// Remote shell relay: sends one `ShellCmd` frame down the device's
/// existing WS connection, waits for the matching `ShellOutput` reply (or
/// a timeout), and returns it as an ordinary HTTP response. The dashboard
/// side is a plain HTTP client, not a second WebSocket.
///
/// Gated by `is_owner`, not `is_authorized` -- a shell command is RCE on
/// physical hardware by design.
///
/// The waiter handoff is race-free without a lock: this WASM environment
/// is single-threaded and async tasks only interleave at `.await` points,
/// so nothing runs between the waiter insert and the `select!` below.
/// Once we await the oneshot, the runtime may run the `websocket_message`
/// call that resolves it -- the intended handoff, not a race.
async fn execute_shell_command(pigeons: &Pigeons, mut req: Request) -> Result<Response> {
  unwrap_or_return_response!(is_owner(pigeons, &req));

  let body = match req.json::<ShellExecuteRequest>().await {
    Ok(b) => b,
    Err(e) => {
      console_error!("Shell EXECUTE json parse error: {e}");
      return Response::error("Bad Request: Invalid JSON", 400);
    }
  };

  if body.cmd.trim().is_empty() {
    return Response::error("Bad Request: Empty command", 400);
  }

  if capsules::holds_nul(&body.cmd) {
    return Response::error(capsules::NUL_REFUSED, 400);
  }

  // No socket means no live channel to relay over -- a cellular/HTTPS-only
  // device, or a WS-capable one that isn't currently connected.
  let Some(ws) = pigeons
    .state
    .get_websockets_with_tag(WS_DEVICE_TAG)
    .into_iter()
    .next()
  else {
    return Response::error("Conflict: Device has no open WebSocket connection", 409);
  };

  // One command in flight at a time per pigeon, mirrored by a depth-1
  // queue on the device -- refuse rather than send a `ShellCmd` the device
  // will just reject anyway.
  if !pigeons.shell_waiters.borrow().is_empty() {
    return Response::error(
      "Conflict: A shell command is already in flight for this pigeon",
      409,
    );
  }

  let request_id = uuid::Uuid::now_v7().to_string();
  let timeout_ms = body
    .timeout_ms
    .map(u64::from)
    .unwrap_or(SHELL_TIMEOUT_DEFAULT_MS)
    .min(SHELL_TIMEOUT_MAX_MS);

  let (tx, rx) = oneshot::channel::<ShellOutputPayload>();
  pigeons
    .shell_waiters
    .borrow_mut()
    .insert(request_id.clone(), tx);

  // Log-only audit trail: user, pigeon, and command text, before the
  // command is ever sent to the device.
  let requesting_user = req.headers().get("X-User-Id").ok().flatten();
  console_log!(
    "Shell EXEC: pigeon {} user={:?} request_id={request_id} cmd={:?}",
    pigeons.state.id(),
    requesting_user,
    body.cmd
  );

  if let Err(e) = ws.send(&WsOutboundFrame::ShellCmd {
    request_id: request_id.clone(),
    cmd: body.cmd,
  }) {
    pigeons.shell_waiters.borrow_mut().remove(&request_id);
    console_error!(
      "Shell EXEC: send failed for pigeon {}: {e}",
      pigeons.state.id()
    );
    return Response::error("Internal Server Error", 500);
  }

  let mut reply = rx.fuse();
  let mut timeout = worker::Delay::from(std::time::Duration::from_millis(timeout_ms)).fuse();

  futures::select! {
    result = reply => match result {
      Ok(payload) => {
        console_log!(
          "Shell EXEC: pigeon {} request_id={request_id} exit_code={} truncated={}",
          pigeons.state.id(),
          payload.exit_code,
          payload.truncated
        );
        Response::from_json(&ShellExecuteResponse {
          output: payload.output,
          exit_code: payload.exit_code,
          truncated: payload.truncated,
        })
      }
      // Sender dropped without sending -- `clear_shell_waiters` ran
      // because the socket closed/errored while this request was waiting.
      Err(_) => Response::error("Bad Gateway: Device disconnected before replying", 502),
    },
    _ = timeout => {
      pigeons.shell_waiters.borrow_mut().remove(&request_id);
      console_error!(
        "Shell EXEC: timed out after {timeout_ms}ms for pigeon {} request_id={request_id}",
        pigeons.state.id()
      );
      Response::error("Gateway Timeout: Device did not reply in time", 504)
    }
  }
}

/// Resolves the `shell_waiters` entry for an inbound `shell_output`
/// frame. No matching waiter (already timed out, or a stray/duplicate
/// reply) is logged and dropped.
fn handle_ws_shell_output(
  pigeons: &Pigeons,
  request_id: &str,
  output: String,
  exit_code: i32,
  truncated: bool,
) {
  match pigeons.shell_waiters.borrow_mut().remove(request_id) {
    Some(sender) => {
      let _ = sender.send(ShellOutputPayload {
        output,
        exit_code,
        truncated,
      });
    }
    None => {
      console_error!(
        "Shell OUTPUT: no waiter for request_id={request_id} on pigeon {} (late or duplicate reply)",
        pigeons.state.id()
      );
    }
  }
}

/// WS counterpart to `report_shadow_device`, reusing
/// `write_shadow_report`. No gateway route is in the loop to sync Postgres
/// afterward (frames go straight into this DO), so this does the
/// best-effort sync itself. Errors are logged and swallowed -- there's no
/// HTTP response to carry them back, and a failed report shouldn't kill
/// the connection.
async fn handle_ws_shadow_report(pigeons: &Pigeons, report: &PigeonShadowReportRequest) {
  let shadow = match write_shadow_report(pigeons, report) {
    Ok(s) => s,
    Err(e) => {
      console_error!(
        "WS shadow report: write failed for pigeon {}: {e}",
        pigeons.state.id()
      );
      return;
    }
  };

  sync_shadow_report(&pigeons.env, &pigeons.state.id().to_string(), &shadow).await;
}

/// The tail of a stored device shadow report, for the surfaces with no gateway route after them
/// (the WebSocket frame inline, NIDD after its acknowledgement): one billable message and the
/// Postgres mirror. An accepted report-back is billed like the HTTP one and a telemetry reading.
/// Best-effort like every mirror: a failed tally undercounts and a failed sync is logged.
async fn sync_shadow_report(env: &Env, pigeon_id: &str, shadow: &PigeonShadow) {
  crate::helpers::count_billable_messages(env, pigeon_id, 1).await;

  match crate::helpers::get_db_client(env).await {
    Ok(client) => {
      if let Err(e) = crate::helpers::update_shadow_pg_db(client, pigeon_id, shadow).await {
        console_error!("Shadow report: PG sync failed for pigeon {pigeon_id}: {e}");
      }
    }
    Err(e) => {
      console_error!(
        "Shadow report: PG sync skipped for pigeon {pigeon_id}: Hyperdrive connection failed: {e}"
      );
    }
  }
}

/// WS counterpart to the HTTP telemetry route; the work is `ingest_telemetry`'s. No auth round
/// trip: the bearer token was verified once, at socket accept.
///
/// Takes both spellings of the frame (see `WsInboundFrame::Telemetry`): a
/// flat `metrics` map, or a `reports` batch. The batch form is what makes
/// this endpoint the cheap path for a bridge relaying many devices'
/// readings -- one frame, one merge, one queue message.
///
/// Answers whether a due contact stamp (`seen_at`) went out with the readings, so the caller
/// sends it alone otherwise.
async fn handle_ws_telemetry(
  pigeons: &Pigeons,
  metrics: std::collections::HashMap<String, String>,
  reports: Vec<capsules::TelemetryReading>,
  seen_at: Option<i64>,
) -> bool {
  let body = if reports.is_empty() {
    if metrics.is_empty() {
      return false;
    }
    capsules::TelemetryReportBody::Flat(metrics)
  } else {
    capsules::TelemetryReportBody::Batch(capsules::TelemetryBatch { reports })
  };

  // A telemetry frame has no reply of its own (see `docs/api.md`), so an
  // over-cap frame is logged and dropped where the HTTP route would answer
  // 400. Dropping one frame beats closing a working socket over a report
  // the device can simply send fewer keys or fewer readings in. A failure
  // was logged where it happened.
  match ingest_telemetry(pigeons, body, "WS", seen_at).await {
    TelemetryOutcome::Stored => true,
    TelemetryOutcome::Rejected(message) => {
      console_error!(
        "WS telemetry: rejected report from pigeon {}: {message}",
        pigeons.state.id()
      );
      false
    }
    TelemetryOutcome::Failed => false,
  }
}

/// Hands a WebSocket contact stamp to the queue consumer on a message of its own, so this object
/// never opens Hyperdrive for it: a connection opened here can bill duration for minutes, which
/// at one stamp a minute would keep a hibernating socket's object awake. Dev has no queue and
/// writes directly, as `ingest_telemetry` does.
async fn send_seen(pigeons: &Pigeons, at: i64) {
  let pigeon_id = pigeons.state.id().to_string();
  match pigeons.env.queue("TELEMETRY_QUEUE") {
    Ok(queue) => {
      let message = TelemetryMessage {
        pigeon_id,
        reported_at_ms: Date::now().as_millis(),
        readings_json: None,
        pre_merged: false,
        metrics_json: String::new(),
        previous_values_json: None,
        seen_at: Some(at),
      };
      if let Err(e) = queue.send(message).await {
        console_error!(
          "WS contact stamp: enqueue failed for pigeon {}: {e}",
          pigeons.state.id()
        );
      }
    }
    Err(_) if crate::helpers::is_local_dev(&pigeons.env) => {
      crate::helpers::stamp_last_seen(&pigeons.env, &pigeon_id, at).await;
    }
    Err(e) => console_error!("WS contact stamp: TELEMETRY_QUEUE unavailable ({e})"),
  }
}

/// What became of a telemetry body handed to `ingest_telemetry`.
enum TelemetryOutcome {
  /// Merged into the latest-value store and handed on for history, alerts and billing.
  Stored,
  /// Refused whole, malformed or over a cap: sending it again cannot help.
  Rejected(String),
  /// The merge or the enqueue failed, so history, alerts and billing may be lost: worth a retry.
  Failed,
}

/// Ingests a telemetry body for the surfaces that reach this DO with the device already
/// authenticated (the WebSocket frame, a NIDD uplink). Merges into the DO's own latest-value
/// store synchronously first (like every telemetry entry point), then either enqueues onto
/// `TELEMETRY_QUEUE` for the shared consumer path (see `queue.rs`), or -- with no queue bound
/// (dev) -- writes history directly so these surfaces don't silently skip what the HTTP route
/// would have recorded. `source` names the surface in log lines. A `seen_at` contact stamp rides
/// the same message, or is written directly in dev, whenever the outcome is `Stored`.
async fn ingest_telemetry(
  pigeons: &Pigeons,
  body: capsules::TelemetryReportBody,
  source: &str,
  seen_at: Option<i64>,
) -> TelemetryOutcome {
  let now_secs = (Date::now().as_millis() / 1000) as i64;
  let mut readings = match crate::helpers::readings_from_body(body, now_secs) {
    Ok(readings) => readings,
    Err(message) => return TelemetryOutcome::Rejected(message),
  };

  // The merge captures each reading's previous values before overwriting
  // them. In the queue-bound branch below that capture rides the outgoing
  // `TelemetryMessage` -- recomputing it in `queue.rs`, after the write
  // just below, would see the *new* value where the previous one is
  // needed, silently defeating RateOfChange for every report ingested here.
  if let Err(e) = write_telemetry_batch(pigeons, &mut readings) {
    console_error!(
      "{source} telemetry: merge failed for pigeon {}: {e}",
      pigeons.state.id()
    );
    return TelemetryOutcome::Failed;
  }

  let pigeon_id = pigeons.state.id().to_string();

  match pigeons.env.queue("TELEMETRY_QUEUE") {
    Ok(queue) => {
      // Pre-serialized to a JSON string because a raw `Vec`/`HashMap`
      // field hits the serde-wasm-bindgen -> JS `Map` -> `JSON.stringify`
      // == `{}` bug (see `TelemetryMessage`).
      let Ok(readings_json) = serde_json::to_string(&readings) else {
        console_error!("{source} telemetry: failed to serialize readings for pigeon {pigeon_id}");
        return TelemetryOutcome::Failed;
      };

      let message = TelemetryMessage {
        pigeon_id: pigeon_id.clone(),
        reported_at_ms: Date::now().as_millis(),
        readings_json: Some(readings_json),
        pre_merged: true,
        metrics_json: String::new(),
        previous_values_json: None,
        seen_at,
      };

      if queue.send(message).await.is_err() {
        console_error!("{source} telemetry: enqueue failed for pigeon {pigeon_id}");
        return TelemetryOutcome::Failed;
      }
      TelemetryOutcome::Stored
    }
    Err(e) => {
      // A frame has no reply of its own, so the HTTP route's 500 has no
      // spelling here -- but the fault it exists to surface is the same
      // one, and taking the dev fallback silently in a deployed
      // environment would move every report's history write back onto
      // the ingest's own critical path. Loud and dropped is what makes a
      // lost binding visible; the DO's own latest-value store was already
      // written above, so the dashboard still shows current values while
      // only history is missing.
      if !crate::helpers::is_local_dev(&pigeons.env) {
        console_error!(
          "{source} telemetry: TELEMETRY_QUEUE binding unavailable in a deployed environment ({e}); dropping the history write for pigeon {pigeon_id}"
        );
        return TelemetryOutcome::Failed;
      }

      // No TELEMETRY_QUEUE bound in this environment (dev) -- match the
      // HTTP route's no-queue fallback by writing the default history
      // target directly instead of silently dropping it.
      if let Err(e) =
        crate::helpers::write_telemetry_default_batch(&pigeons.env, &pigeon_id, &readings).await
      {
        console_error!("{source} telemetry: default write failed for pigeon {pigeon_id}: {e}");
      }

      // Best-effort, same as the default write above.
      if let Err(e) =
        crate::helpers::check_telemetry_alerts_batch(&pigeons.env, &pigeon_id, &readings).await
      {
        console_error!("{source} telemetry: alert evaluation failed for pigeon {pigeon_id}: {e}");
      }
      if let Some(at) = seen_at {
        crate::helpers::stamp_last_seen(&pigeons.env, &pigeon_id, at).await;
      }
      TelemetryOutcome::Stored
    }
  }
}

#[derive(serde::Deserialize)]
struct TargetConfigRow {
  target_config: String,
}

/// Why `read_firmware_target` found no usable target. Each is logged where it happens.
enum FirmwareTargetError {
  /// The shadow row, or the JSON in it, could not be read.
  Read,
  /// `target_config.firmware` is present but is not a `FirmwareTarget`.
  Malformed,
}

/// The `firmware` key of this pigeon's `target_config`, `None` when no firmware is assigned.
fn read_firmware_target(
  sql: &SqlStorage,
) -> std::result::Result<Option<FirmwareTarget>, FirmwareTargetError> {
  let target_config = match sql.exec("SELECT target_config FROM pigeon_shadow LIMIT 1;", None) {
    Ok(cursor) => match one_row::<TargetConfigRow>(&cursor) {
      Ok(row) => row.target_config,
      Err(e) => {
        console_error!("Shadow target_config READ error: {e}");
        return Err(FirmwareTargetError::Read);
      }
    },
    Err(e) => {
      console_error!("Shadow target_config READ error: {e}");
      return Err(FirmwareTargetError::Read);
    }
  };

  let parsed: serde_json::Value = match serde_json::from_str(&target_config) {
    Ok(v) => v,
    Err(e) => {
      console_error!("target_config JSON parse error: {e}");
      return Err(FirmwareTargetError::Read);
    }
  };

  let Some(firmware_value) = parsed.get("firmware") else {
    return Ok(None);
  };

  match serde_json::from_value::<FirmwareTarget>(firmware_value.clone()) {
    Ok(target) => Ok(Some(target)),
    Err(e) => {
      console_error!("Malformed firmware target in shadow: {e}");
      Err(FirmwareTargetError::Malformed)
    }
  }
}

/// Reads this pigeon's `target_config` and extracts the `firmware` key so
/// the gateway can resolve which R2 object to stream in one DO round trip
/// — the firmware bytes themselves never pass through this DO (SQLite is
/// no place for MB-sized blobs). 404 when no firmware is assigned.
async fn get_firmware_target_device(pigeons: &Pigeons, req: Request) -> Result<Response> {
  unwrap_or_return_response!(is_authorized_device(pigeons, &req, false));

  match read_firmware_target(&pigeons.sql) {
    Ok(Some(target)) => Response::from_json(&target),
    Ok(None) => Response::error("Not Found: No firmware assigned to this pigeon", 404),
    Err(FirmwareTargetError::Read) => Response::error("Internal Server Error", 500),
    Err(FirmwareTargetError::Malformed) => {
      Response::error("Bad Request: Malformed firmware target in shadow", 400)
    }
  }
}

/// One telemetry key's stored value + timestamp from immediately before
/// this report's merge overwrote it -- feeds the `RateOfChange` alert
/// condition, which needs the prior value the merge replaces.
/// `reported_at` is the *previous* report's own unix-seconds timestamp,
/// used to enforce `RateOfChange::window_secs`. Doubles as the per-key
/// entry of the stored blob itself (`helpers::TelemetryBlob`), since a
/// key's stored entry is exactly what the next report hands the evaluator.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
pub struct PreviousTelemetryValue {
  pub value: String,
  pub reported_at: i64,
}

#[derive(serde::Deserialize)]
struct TelemetryBlobRow {
  metrics: String,
}

#[derive(serde::Deserialize)]
struct SqliteTableName {
  #[allow(dead_code)]
  name: String,
}

/// The whole latest-value store in one row read. A blob that fails to parse
/// is logged and treated as empty rather than failing the request: the
/// stored text is already unreadable, and refusing every later report would
/// not bring it back -- this way the next report rebuilds the store.
fn read_telemetry_blob(sql: &SqlStorage) -> Result<TelemetryBlob> {
  let cursor = sql.exec(
    "SELECT metrics FROM pigeon_telemetry_latest WHERE id = 1;",
    None,
  )?;
  // `to_array`, not `one()` (see `one_row`): a pigeon that has never
  // reported telemetry has no row here at all.
  let Some(row) = cursor.to_array::<TelemetryBlobRow>()?.into_iter().next() else {
    return Ok(TelemetryBlob::new());
  };

  match crate::helpers::parse_blob(&row.metrics) {
    Ok(blob) => Ok(blob),
    Err(e) => {
      console_error!("Telemetry blob parse error: {e}");
      Ok(TelemetryBlob::new())
    }
  }
}

fn write_telemetry_blob(sql: &SqlStorage, blob: &TelemetryBlob) -> Result<()> {
  let metrics = serde_json::to_string(blob)
    .map_err(|e| worker::Error::RustError(format!("telemetry blob serialize failed: {e}")))?;

  // Bound as a parameter rather than formatted into the statement text:
  // DO SQLite caps a statement at 100 KB, but a bound value only has to
  // stay under the 2 MB row limit, which `MAX_TELEMETRY_KEYS` and the
  // per-value cap already keep it far below.
  sql.exec(
    "INSERT INTO pigeon_telemetry_latest (id, metrics, updated_at)
     VALUES (1, ?, unixepoch())
     ON CONFLICT(id) DO UPDATE SET metrics = excluded.metrics, updated_at = unixepoch();",
    vec![metrics.into()],
  )?;
  Ok(())
}

/// A whole batch of readings for the cost of one report's write: one row
/// read, one merge pass, one row written, however many readings the batch
/// holds. That collapse is the reason the batch form exists, and it works
/// only because the store is a single blob row -- there is nothing here to
/// do per reading that the merge cannot do in memory.
///
/// Fills in each reading's `previous` as it merges, so the caller gets
/// back the chronological previous-value chain `RateOfChange` needs
/// without a second read (see `helpers::merge_batch`).
fn write_telemetry_batch(pigeons: &Pigeons, readings: &mut [ResolvedReading]) -> Result<()> {
  let mut blob = read_telemetry_blob(&pigeons.sql)?;
  crate::helpers::merge_batch(&mut blob, readings);
  write_telemetry_blob(&pigeons.sql, &blob)?;
  Ok(())
}

/// Folds a DO provisioned before the single-row store into it and drops the
/// per-key table. There is no fleet-wide migration step and no maintenance
/// window: every pigeon's DO does this on its next wake, production pigeons
/// included, so it runs against live data and has to survive being
/// interrupted. Order is fold-then-drop, and `fold_legacy_rows` lets the
/// blob win per key, so a rerun that finds both tables resumes instead of
/// overwriting newer values with the legacy copies. Every failure path
/// leaves the legacy table alone for the next wake to retry rather than
/// dropping data it could not carry over.
fn migrate_legacy_telemetry(sql: &SqlStorage) {
  let legacy_present = match sql.exec(
    "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'pigeon_telemetry';",
    None,
  ) {
    Ok(cursor) => match cursor.to_array::<SqliteTableName>() {
      Ok(rows) => !rows.is_empty(),
      Err(e) => {
        console_error!("Telemetry migration: legacy table probe failed: {e}");
        return;
      }
    },
    Err(e) => {
      console_error!("Telemetry migration: legacy table probe failed: {e}");
      return;
    }
  };

  if !legacy_present {
    return;
  }

  let rows = match sql.exec(
    "SELECT key, value, reported_at FROM pigeon_telemetry;",
    None,
  ) {
    Ok(cursor) => match cursor.to_array::<LegacyTelemetryRow>() {
      Ok(rows) => rows,
      Err(e) => {
        console_error!("Telemetry migration: legacy READ error: {e}");
        return;
      }
    },
    Err(e) => {
      console_error!("Telemetry migration: legacy READ error: {e}");
      return;
    }
  };

  if !rows.is_empty() {
    let mut blob = match read_telemetry_blob(sql) {
      Ok(blob) => blob,
      Err(e) => {
        console_error!("Telemetry migration: blob READ error: {e}");
        return;
      }
    };
    let folded = rows.len();
    crate::helpers::fold_legacy_rows(&mut blob, rows);

    if let Err(e) = write_telemetry_blob(sql, &blob) {
      console_error!("Telemetry migration: blob WRITE error: {e}");
      return;
    }
    console_log!("Telemetry migration: folded {folded} legacy rows into the latest-value blob");
  }

  if let Err(e) = sql.exec("DROP TABLE IF EXISTS pigeon_telemetry;", None) {
    console_error!("Telemetry migration: legacy DROP error: {e}");
  }
}

/// Device-facing telemetry ingestion: auth + write in one call, used where
/// no telemetry queue is bound. Where one *is* bound the gateway calls
/// `verify_telemetry_device` + enqueues instead, and the queue consumer
/// reaches `write_telemetry_device` below. Body is a flat JSON object of
/// string key/value pairs (matches the device library's wire shape). Since
/// this only runs in the no-queue case, it also best-effort writes history
/// directly -- same fallback as `handle_ws_telemetry` -- so the HTTP route
/// doesn't silently skip history the queue would have recorded.
async fn report_telemetry_device(pigeons: &Pigeons, mut req: Request) -> Result<Response> {
  unwrap_or_return_response!(is_authorized_device(pigeons, &req, false));

  let body = match req.json::<capsules::TelemetryReportBody>().await {
    Ok(data) => data,
    Err(e) => {
      console_error!("Telemetry json parse error: {e}");
      return Response::error("Bad Request: Invalid JSON", 400);
    }
  };

  let now_secs = (Date::now().as_millis() / 1000) as i64;
  let mut readings = match crate::helpers::readings_from_body(body, now_secs) {
    Ok(readings) => readings,
    Err(message) => return Response::error(message, 400),
  };

  if capsules::holds_nul(&readings) {
    return Response::error(capsules::NUL_REFUSED, 400);
  }

  if write_telemetry_batch(pigeons, &mut readings).is_err() {
    return Response::error("Internal Server Error", 500);
  }

  let pigeon_id = pigeons.state.id().to_string();
  if let Err(e) =
    crate::helpers::write_telemetry_default_batch(&pigeons.env, &pigeon_id, &readings).await
  {
    console_error!("HTTP telemetry: default write failed for pigeon {pigeon_id}: {e}");
  }

  // Best-effort, same as the default write above.
  if let Err(e) =
    crate::helpers::check_telemetry_alerts_batch(&pigeons.env, &pigeon_id, &readings).await
  {
    console_error!("HTTP telemetry: alert evaluation failed for pigeon {pigeon_id}: {e}");
  }

  // Echoes the merged union of everything just applied, newest value per
  // key -- for a flat report that is the report itself, unchanged.
  let echoed: std::collections::HashMap<&String, &String> = readings
    .iter()
    .flat_map(|reading| reading.metrics.iter())
    .collect();
  Response::from_json(&echoed)
}

/// Verifies the device's bearer token WITHOUT writing anything, so the
/// gateway can confirm a report is genuine before it reaches the queue --
/// the queue itself has no authentication of its own. No response body;
/// the caller only inspects the status code.
async fn verify_telemetry_device(pigeons: &Pigeons, req: Request) -> Result<Response> {
  unwrap_or_return_response!(is_authorized_device(pigeons, &req, false));
  Response::ok("")
}

/// Response shape of `write_telemetry_device` below -- the trusted-internal
/// write path with NO auth check of its own. Safe because it's reachable
/// only from this Worker's own queue consumer (`src/queue.rs`), which only
/// dispatches messages that passed `verify_telemetry_device` at enqueue
/// time; Durable Objects have no public address. Only HTTP-sourced queue
/// messages land there -- WS-sourced ones already upserted synchronously
/// in `handle_ws_telemetry` and go to `read_telemetry_endpoint_device`
/// instead.
///
/// Besides confirming what got written, this hands the queue consumer the
/// pigeon's `telemetry_endpoint` (forward externally vs. write our own PG
/// history) without a second DO round trip, and the readings with their
/// `previous` chains filled in (for `RateOfChange`) -- which for a batch
/// is the progression the alert evaluator walks.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct TelemetryWriteResult {
  pub readings: Vec<ResolvedReading>,
  pub telemetry_endpoint: Option<TelemetryEndpoint>,
}

/// What the trusted-internal write route accepts. The array form is the
/// canonical one every current producer sends; the flat form is what a
/// queue message enqueued by a previous deploy still carries, and decodes
/// as one reading stamped on arrival. Array against object, so
/// `#[serde(untagged)]` can never confuse the two.
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum TelemetryWriteRequest {
  Readings(Vec<ResolvedReading>),
  Flat(std::collections::HashMap<String, String>),
}

#[derive(serde::Deserialize)]
struct TelemetryEndpointRow {
  telemetry_endpoint: Option<String>,
}

fn read_telemetry_endpoint(pigeons: &Pigeons) -> Option<TelemetryEndpoint> {
  let cursor = pigeons
    .sql
    .exec("SELECT telemetry_endpoint FROM pigeons LIMIT 1;", None)
    .ok()?;
  let row = one_row::<TelemetryEndpointRow>(&cursor).ok()?;
  row
    .telemetry_endpoint
    .and_then(|s| serde_json::from_str(&s).ok())
}

async fn write_telemetry_device(pigeons: &Pigeons, mut req: Request) -> Result<Response> {
  let request = match req.json::<TelemetryWriteRequest>().await {
    Ok(data) => data,
    Err(e) => {
      console_error!("Telemetry json parse error: {e}");
      return Response::error("Bad Request: Invalid JSON", 400);
    }
  };

  let mut readings = match request {
    TelemetryWriteRequest::Readings(readings) => readings,
    TelemetryWriteRequest::Flat(metrics) => {
      let now_secs = (Date::now().as_millis() / 1000) as i64;
      vec![ResolvedReading::new(now_secs, metrics)]
    }
  };

  readings.retain(|reading| !reading.metrics.is_empty());
  if readings.is_empty() {
    return Response::error("Bad Request: Empty telemetry report", 400);
  }

  // The gateway already refused an over-cap report before enqueueing it;
  // this is the same check on the trusted-internal path, so a message that
  // somehow reaches the consumer without it can't grow the stored blob past
  // what eviction expects.
  for reading in &readings {
    if let Err(message) = crate::helpers::validate_telemetry_report(&reading.metrics) {
      return Response::error(message, 400);
    }
  }

  if write_telemetry_batch(pigeons, &mut readings).is_err() {
    return Response::error("Internal Server Error", 500);
  }

  Response::from_json(&TelemetryWriteResult {
    readings,
    telemetry_endpoint: read_telemetry_endpoint(pigeons),
  })
}

/// Deliberately its own small type rather than reusing
/// `TelemetryWriteResult`, so the WS-sourced queue path can't accidentally
/// read a `metrics`/`previous_values` field this route never populates.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct TelemetryEndpointLookup {
  pub telemetry_endpoint: Option<TelemetryEndpoint>,
}

/// Read-only counterpart to `write_telemetry_device` for WS-originated
/// queue messages. `handle_ws_telemetry` already upserted synchronously
/// and captured the true previous values before enqueueing -- re-running
/// the upsert here would be redundant, and re-reading "previous" values
/// would see the value already written. Fetches only `telemetry_endpoint`,
/// the one other piece of state the queue consumer needs. No auth check
/// for the same reason as `write_telemetry_device`: reachable only from
/// our own queue consumer, never the internet.
async fn read_telemetry_endpoint_device(pigeons: &Pigeons, _req: Request) -> Result<Response> {
  Response::from_json(&TelemetryEndpointLookup {
    telemetry_endpoint: read_telemetry_endpoint(pigeons),
  })
}

#[derive(serde::Deserialize)]
struct CreatedAtRow {
  #[serde(deserialize_with = "capsules::deserialize_unix_float_to_i64")]
  created_at: i64,
}

/// Bare ACL probe for gateway routes whose data lives outside this DO
/// (telemetry history is in Postgres) but whose authorization still lives
/// in this pigeon's local `pigeon_acl` table. Answers with the pigeon's
/// `created_at` in `PIGEON_CREATED_AT_HEADER`, so a route can refuse what
/// an earlier pigeon under a repeated id left behind.
async fn check_authorized(pigeons: &Pigeons, req: Request) -> Result<Response> {
  unwrap_or_return_response!(may_view(pigeons, &req));
  let mut response = Response::ok("authorized")?;
  if is_authorized(pigeons, &req).is_ok() {
    let headers = response.headers_mut();
    headers.set(crate::helpers::PIGEON_MAY_CHANGE_HEADER, "true")?;
  }
  let created_at = pigeons
    .sql
    .exec("SELECT created_at FROM pigeons LIMIT 1;", None)
    .and_then(|cursor| cursor.to_array::<CreatedAtRow>());
  if let Some(row) = created_at.ok().and_then(|rows| rows.into_iter().next()) {
    response.headers_mut().set(
      crate::helpers::PIGEON_CREATED_AT_HEADER,
      &row.created_at.to_string(),
    )?;
  }
  Ok(response)
}

/// ACL-gated latest-value read for the dashboard (`GET
/// /pigeons/:id/telemetry` in `lib.rs`) -- every key currently in this DO's
/// own latest-value store, unlike the history routes which read
/// `pigeon_telemetry_history` from Postgres.
async fn get_telemetry_latest(pigeons: &Pigeons, req: Request) -> Result<Response> {
  unwrap_or_return_response!(may_view(pigeons, &req));

  match read_telemetry_blob(&pigeons.sql) {
    Ok(blob) => Response::from_json(&crate::helpers::to_latest(&blob)),
    Err(e) => {
      console_error!("Telemetry latest READ error: {e}");
      Response::error("Internal Server Error", 500)
    }
  }
}

/// Unauthenticated counterpart to `get_telemetry_latest`, backing the
/// public demo route. Safe: this DO is never internet-reachable, and the
/// gateway only proxies here after confirming the pigeon is in
/// `DEMO_PIGEON_IDS`.
async fn get_telemetry_latest_demo(pigeons: &Pigeons, _req: Request) -> Result<Response> {
  match read_telemetry_blob(&pigeons.sql) {
    Ok(blob) => Response::from_json(&crate::helpers::to_latest(&blob)),
    Err(e) => {
      console_error!("Telemetry latest READ error (demo): {e}");
      Response::error("Internal Server Error", 500)
    }
  }
}

/// Dashboard-facing setter for the per-pigeon telemetry forwarding
/// target. A `None` body clears the endpoint: a direct `SET`, not `COALESCE`,
/// so `None` truly means NULL -- there is no "leave unchanged" for this
/// single-field route.
async fn update_telemetry_endpoint(pigeons: &Pigeons, mut req: Request) -> Result<Response> {
  unwrap_or_return_response!(is_owner(pigeons, &req));

  let body = match req
    .json::<capsules::PigeonTelemetryEndpointUpdateRequest>()
    .await
  {
    Ok(data) => data,
    Err(e) => {
      console_error!("Telemetry endpoint UPDATE json parse error: {e}");
      return Response::error("Bad Request: Invalid JSON", 400);
    }
  };

  if capsules::holds_nul(&body) {
    return Response::error(capsules::NUL_REFUSED, 400);
  }

  let endpoint_json = match &body.telemetry_endpoint {
    Some(endpoint) => match serde_json::to_string(endpoint) {
      Ok(s) => Some(s),
      Err(e) => {
        console_error!("Telemetry endpoint serialization error: {e}");
        return Response::error("Internal Server Error", 500);
      }
    },
    None => None,
  };

  match pigeons.sql.exec(
    "UPDATE pigeons SET telemetry_endpoint = ? WHERE id = ?;",
    vec![endpoint_json.into(), pigeons.state.id().to_string().into()],
  ) {
    Ok(_) => Response::from_json(&body.telemetry_endpoint),
    Err(e) => {
      console_error!("Telemetry endpoint UPDATE execution error: {e}");
      Response::error("Internal Server Error", 500)
    }
  }
}

/// Ring-buffer cap for `pigeon_log_chunks` -- chunks are small (capped at
/// `MAX_LOG_CHUNK_BYTES` on the way in), but an unbounded stream would
/// grow this DO's SQLite storage without limit.
const MAX_STORED_LOG_CHUNKS: i64 = 200;

/// Device-facing log chunk ingestion. The body is the raw binary chunk,
/// not JSON -- the gateway forwards it via `proxy_binary_to_pigeon_do`;
/// the UTF-8 text proxy would corrupt arbitrary bytes. Stored as base64
/// text rather than a BLOB column since it's handed back to the dashboard
/// as base64 anyway.
async fn report_logs_device(pigeons: &Pigeons, mut req: Request) -> Result<Response> {
  unwrap_or_return_response!(is_authorized_device(pigeons, &req, false));

  if device_ingest_paused(pigeons).await {
    return Response::error(crate::helpers::INGEST_PAUSED_MESSAGE, 429);
  }

  let bytes = match req.bytes().await {
    Ok(b) => b,
    Err(e) => {
      console_error!("Log chunk body read error: {e}");
      return Response::error("Bad Request: Failed to read body", 400);
    }
  };

  if bytes.is_empty() {
    return Response::error("Bad Request: Empty log chunk", 400);
  }

  if bytes.len() > MAX_LOG_CHUNK_BYTES {
    return Response::error("Payload Too Large: Log chunk exceeds size cap", 413);
  }

  if let Err(e) = store_log_chunk(&pigeons.sql, &bytes) {
    console_error!("Log chunk INSERT error: {e}");
    return Response::error("Internal Server Error", 500);
  }

  Response::ok("")
}

/// Appends one chunk to the ring buffer and prunes it to `MAX_STORED_LOG_CHUNKS`, the store the
/// HTTPS route and a NIDD `LOG` frame share. Errs only when the insert fails; a failed prune is
/// logged, since the chunk itself is stored.
fn store_log_chunk(sql: &SqlStorage, bytes: &[u8]) -> Result<()> {
  sql.exec(
    "INSERT INTO pigeon_log_chunks (data) VALUES (?);",
    vec![STANDARD.encode(bytes).into()],
  )?;

  if let Err(e) = sql.exec(
    "DELETE FROM pigeon_log_chunks WHERE id NOT IN (
       SELECT id FROM pigeon_log_chunks ORDER BY id DESC LIMIT ?
     );",
    vec![MAX_STORED_LOG_CHUNKS.into()],
  ) {
    console_error!("Log chunk prune error: {e}");
  }
  Ok(())
}

/// Every stored chunk, oldest first, as base64 for host-side decode --
/// Zephyr's dictionary-log tooling decodes against the firmware's own
/// ELF, which the backend has no access to.
async fn get_logs(pigeons: &Pigeons, req: Request) -> Result<Response> {
  unwrap_or_return_response!(may_view(pigeons, &req));

  match pigeons.sql.exec(
    "SELECT id, data, received_at FROM pigeon_log_chunks ORDER BY id ASC;",
    None,
  ) {
    Ok(cursor) => match cursor.to_array::<PigeonLogChunkRow>() {
      Ok(rows) => {
        let chunks: Vec<PigeonLogChunk> = rows.into_iter().map(PigeonLogChunk::from).collect();
        Response::from_json(&chunks)
      }
      Err(e) => {
        console_error!("Log chunk LIST error: {e}");
        Response::error("Internal Server Error", 500)
      }
    },
    Err(e) => {
      console_error!("Log chunk READ error: {e}");
      Response::error("Internal Server Error", 500)
    }
  }
}

#[derive(serde::Deserialize)]
struct PigeonBoardFlockRow {
  flock_id: String,
  board: Option<String>,
}

/// Board/geometry compatibility check for firmware assignments: an image
/// built for one board's flash/partition geometry, assigned to a device
/// with a different one, halts the device (TF-M fails safe, but only
/// after the device already tried to apply the image). MCUboot's image
/// header carries no usable geometry fact for swap-mode builds
/// (`ih_load_addr` is unset), so the check compares metadata declared by
/// both sides -- this pigeon's `board` column vs. `flock_firmware.board`
/// looked up by the sha256 in the incoming `target_config.firmware` --
/// before the shadow write is ever accepted.
///
/// Fail-closed on purpose: pigeon board unset, image board unset, no
/// matching `flock_firmware` row for this sha256 in this pigeon's flock,
/// or an explicit mismatch all reject with 400. Only a confirmed match
/// passes -- both the pigeon and the image must be tagged with a board
/// before assigning firmware at all. A row bound to another pigeon then
/// rejects with 409: its bytes carry that pigeon's identity.
///
/// The check runs under the image's catalog lock and leaves it held in the
/// returned transaction, with the image already in the Postgres mirror a
/// delete or bind reads (`helpers::hold_assignment`): the caller writes the
/// target and commits, or drops the transaction to undo the mirror write.
///
/// The inner `Err` is the image refused, as `(status, message)`; the outer one
/// answers a check that could not run.
async fn check_firmware_board_compat<'c>(
  pigeons: &Pigeons,
  client: &'c mut tokio_postgres::Client,
  firmware_value: &serde_json::Value,
) -> Result<
  std::result::Result<tokio_postgres::Transaction<'c>, (u16, &'static str)>,
  Result<Response, worker::Error>,
> {
  let target = match serde_json::from_value::<FirmwareTarget>(firmware_value.clone()) {
    Ok(t) => t,
    Err(e) => {
      console_error!("Shadow UPDATE: malformed firmware target: {e}");
      return Err(Response::error(
        "Bad Request: Malformed firmware target",
        400,
      ));
    }
  };

  let pigeon_row = match pigeons
    .sql
    .exec("SELECT flock_id, board FROM pigeons LIMIT 1;", None)
  {
    Ok(cursor) => match one_row::<PigeonBoardFlockRow>(&cursor) {
      Ok(row) => row,
      Err(e) => {
        console_error!("Shadow UPDATE: pigeon board READ error: {e}");
        return Err(Response::error("Internal Server Error", 500));
      }
    },
    Err(e) => {
      console_error!("Shadow UPDATE: pigeon board READ error: {e}");
      return Err(Response::error("Internal Server Error", 500));
    }
  };

  let pigeon_id = pigeons.state.id().to_string();
  match crate::helpers::hold_assignment(
    client,
    &pigeon_row.flock_id,
    &pigeon_id,
    pigeon_row.board.as_deref(),
    &target.sha256,
    firmware_value,
  )
  .await
  {
    Ok(Ok(tx)) => Ok(Ok(tx)),
    Ok(Err((status, message))) => {
      console_error!(
        "Shadow UPDATE: REJECTED firmware assignment for pigeon {pigeon_id} -- pigeon \
         board={:?}, {status} {message} (sha256={})",
        pigeon_row.board,
        target.sha256
      );
      Ok(Err((status, message)))
    }
    Err(e) => {
      console_error!("Shadow UPDATE: firmware catalog check failed: {e}");
      Err(Response::error("Internal Server Error", 500))
    }
  }
}

/// The dashboard's shadow write. The body's `target_config` is this pigeon's own layer, `null`
/// values kept, since a `null` is how a pigeon removes a flock key; the shadow takes its merge
/// with the stored flock layer. For a Nidd pigeon it also refuses a merged config one downlink
/// frame cannot carry, and may push the new target (`plan_nidd_push`) without waiting on
/// ThingSpace or failing because of it. A member may write every key but the firmware ones.
async fn update_shadow(pigeons: &Pigeons, mut req: Request) -> Result<Response> {
  unwrap_or_return_response!(is_authorized(pigeons, &req));

  let body = match req.json::<PigeonShadowUpdateRequest>().await {
    Ok(data) => data,
    Err(e) => {
      console_error!("Shadow UPDATE json parse error: {e}");
      return Response::error("Bad Request: Invalid JSON", 400);
    }
  };
  let serde_json::Value::Object(pigeon_layer) = &body.target_config else {
    return Response::error("Bad Request: target_config must be a JSON object", 400);
  };
  // A pigeon copy would override the flock's counter for good, so flock re-pushes stop here.
  if pigeon_layer.contains_key(capsules::FLOCK_FIRMWARE_REPUSH_KEY) {
    return Response::error(
      "Bad Request: flock_firmware_repush belongs to the flock; a pigeon re-pushes with \
       firmware_repush",
      400,
    );
  }

  if capsules::holds_nul(&body) {
    return Response::error(capsules::NUL_REFUSED, 400);
  }

  // Only when the write brings in an image: this pigeon's own, or the flock's once nothing of its
  // own overrides it, since the pigeon can have changed boards after it took that layer. The
  // image's catalog lock is held from the check to the commit after this pigeon's own write, so a
  // delete or bind of the image cannot land between them.
  let own_image = pigeon_layer.get("firmware").filter(|v| !v.is_null());
  let flock_image = match returning_flock_image(pigeons, pigeon_layer) {
    Ok(image) => image,
    Err(e) => {
      console_error!("Shadow UPDATE: layers READ error: {e}");
      return Response::error("Internal Server Error", 500);
    }
  };
  let image = own_image.or(flock_image.as_ref());
  let mut client = None;
  if image.is_some() {
    match crate::helpers::get_db_client(&pigeons.env).await {
      Ok(opened) => client = Some(opened),
      Err(e) => {
        console_error!("Shadow UPDATE: board check skipped, Hyperdrive connection failed: {e}");
        return Response::error("Internal Server Error", 500);
      }
    }
  }
  let mut unfit = None;
  let held = match (client.as_mut(), image) {
    (Some(client), Some(image)) => {
      match unwrap_or_return_response!(check_firmware_board_compat(pigeons, client, image).await) {
        Ok(held) => Some(held),
        Err((status, _)) if own_image.is_none() && status < 500 => {
          unfit = Some(image);
          None
        }
        Err((status, message)) => return Response::error(message, status),
      }
    }
    _ => None,
  };

  // No await from here to the write: a flock apply that ran during the board check's await is
  // in the layer read below, and none can land between that read and the write. A refusal
  // rolls the hold's mirror write back.
  let may_send_firmware = is_owner(pigeons, &req).is_ok();
  let nidd = match write_own_layer(
    pigeons,
    &body.target_config,
    pigeon_layer,
    unfit,
    may_send_firmware,
  ) {
    Ok(nidd) => nidd,
    Err(refused) => {
      if let Some(held) = held {
        crate::helpers::abandon(held).await;
      }
      return refused;
    }
  };
  let view = read_shadow_view(pigeons);
  // The target is written, so a failed commit is logged, not answered: the gateway's mirror
  // write after this response still records it. A reset of this object before the commit
  // leaves the gateway nothing to write, and the mirror lacks the image until the next one.
  if let Some(held) = held {
    let shadow = view.as_ref().ok().map(|view| &view.shadow);
    let pigeon_id = pigeons.state.id().to_string();
    if let Err(e) = crate::helpers::finish_assignment(held, &pigeon_id, shadow).await {
      console_error!("Shadow UPDATE: firmware assign commit error: {e}");
    }
  }

  match view {
    Ok(view) => {
      broadcast_shadow_update(pigeons, &view.shadow);
      if let Some(identity) = nidd {
        plan_nidd_push(pigeons, identity, &view.shadow);
      }
      Response::from_json(&view)
    }
    Err(e) => {
      console_error!("PigeonShadow READ error: {e}");
      Response::error("Internal Server Error", 500)
    }
  }
}

/// Whether a pigeon layer write reflashes the device: a new image, a `null` or a removed key that
/// swaps this pigeon's image for the flock's, or a re-push. A layer written back with these keys
/// as stored does not.
fn changes_firmware(
  stored: &serde_json::Map<String, serde_json::Value>,
  written: &serde_json::Map<String, serde_json::Value>,
) -> bool {
  ["firmware", "firmware_repush"]
    .iter()
    .any(|key| stored.get(*key) != written.get(*key))
}

/// The flock's image, when writing `pigeon_layer` would put it in the target and it is not there
/// now: the write drops the pigeon's own image or its opt-out.
fn returning_flock_image(
  pigeons: &Pigeons,
  pigeon_layer: &serde_json::Map<String, serde_json::Value>,
) -> Result<Option<serde_json::Value>> {
  let mut flock_layer = read_layers(&pigeons.sql)?.flock_layer();
  if !firmware_from_flock(&flock_layer, pigeon_layer) {
    return Ok(None);
  }
  let target = read_shadow(pigeons)?.target_config.to_string();
  if targets_flock_image(&target, &flock_layer) {
    return Ok(None);
  }
  Ok(flock_layer.remove("firmware"))
}

/// Writes the shadow PUT's pigeon layer and the target merged from it, synchronously, and
/// answers the pigeon's NIDD identity for the push. `unfit` is a flock image this pigeon cannot
/// take, which leaves its stored flock layer. `Err` is the response for a write refused or failed
/// before the target changed.
fn write_own_layer(
  pigeons: &Pigeons,
  target_config: &serde_json::Value,
  pigeon_layer: &serde_json::Map<String, serde_json::Value>,
  unfit: Option<&serde_json::Value>,
  may_send_firmware: bool,
) -> std::result::Result<Option<NiddIdentity>, Result<Response>> {
  let layers = match read_layers(&pigeons.sql) {
    Ok(layers) => layers,
    Err(e) => {
      console_error!("Shadow UPDATE: layers READ error: {e}");
      return Err(Response::error("Internal Server Error", 500));
    }
  };
  let stored = layers.pigeon_config.as_deref().and_then(parse_layer);
  if !may_send_firmware && changes_firmware(&stored.unwrap_or_default(), pigeon_layer) {
    return Err(Response::error(
      "Forbidden: Only an owner or admin can change this pigeon's firmware",
      403,
    ));
  }
  let mut flock_layer = layers.flock_layer();
  // A flock write that landed during the check brought another image, checked on its own.
  let skips = unfit.is_some() && flock_layer.get("firmware") == unfit;
  if skips {
    flock_layer.remove("firmware");
  }
  let effective = capsules::effective_text(&flock_layer, pigeon_layer);

  // One downlink frame carries the whole target, so a config the device could never receive
  // must not become its target.
  let nidd = match read_nidd_identity(pigeons) {
    Ok(identity) => identity,
    Err(e) => {
      console_error!("Shadow UPDATE: connector READ error: {e}");
      None
    }
  };
  if nidd.is_some() {
    let cap = nidd_config_cap(pigeons);
    if effective.len() > cap {
      let cap = cap.to_string();
      let mut message = String::with_capacity(84 + cap.len());
      message
        .push_str("Payload Too Large: this NIDD pigeon's target_config must serialize to at most ");
      message.push_str(&cap);
      message.push_str(" bytes");
      return Err(Response::error(message, 413));
    }
  }

  let pigeon_text = target_config.to_string();
  let written = if skips {
    let flock_text = serde_json::Value::Object(flock_layer).to_string();
    let version = layers.flock_version.unwrap_or(0);
    write_taken_layers(&pigeons.sql, &pigeon_text, &flock_text, version)
      .and_then(|()| write_apply_error(&pigeons.sql, FLOCK_FIRMWARE_SKIPPED))
  } else {
    write_pigeon_layer(&pigeons.sql, &pigeon_text)
  };
  if let Err(e) = written {
    console_error!("Shadow UPDATE: pigeon layer WRITE error: {e}");
    return Err(Response::error("Internal Server Error", 500));
  }
  if let Err(e) = pigeons.sql.exec(
    "UPDATE pigeon_shadow SET target_config = ? WHERE id = (SELECT id FROM pigeons LIMIT 1);",
    vec![effective.into()],
  ) {
    console_error!("Shadow UPDATE execution error: {e}");
    return Err(Response::error("Internal Server Error", 500));
  }
  Ok(nidd)
}

/// This pigeon's `pigeon_layers` row; every column `None` before its first layer write.
#[derive(serde::Deserialize, Default)]
struct LayersRow {
  pigeon_config: Option<String>,
  flock_config: Option<String>,
  flock_version: Option<i32>,
}

impl LayersRow {
  /// The flock layer this pigeon last took, empty when it has taken none.
  fn flock_layer(&self) -> serde_json::Map<String, serde_json::Value> {
    self
      .flock_config
      .as_deref()
      .and_then(parse_layer)
      .unwrap_or_default()
  }
}

fn read_layers(sql: &SqlStorage) -> Result<LayersRow> {
  let cursor = sql.exec(
    "SELECT pigeon_config, flock_config, flock_version FROM pigeon_layers WHERE id = 1;",
    None,
  )?;
  Ok(
    cursor
      .to_array::<LayersRow>()?
      .into_iter()
      .next()
      .unwrap_or_default(),
  )
}

fn write_pigeon_layer(sql: &SqlStorage, pigeon_config: &str) -> Result<()> {
  sql.exec(
    "INSERT INTO pigeon_layers (id, pigeon_config) VALUES (1, ?)
     ON CONFLICT(id) DO UPDATE SET pigeon_config = excluded.pigeon_config;",
    vec![pigeon_config.into()],
  )?;
  Ok(())
}

/// Records a flock layer taken, with the pigeon layer it was merged under, in one upsert.
fn write_taken_layers(
  sql: &SqlStorage,
  pigeon_config: &str,
  flock_config: &str,
  flock_version: i32,
) -> Result<()> {
  sql.exec(
    "INSERT INTO pigeon_layers (id, pigeon_config, flock_config, flock_version, flock_apply_error)
     VALUES (1, ?, ?, ?, NULL)
     ON CONFLICT(id) DO UPDATE SET
       pigeon_config = excluded.pigeon_config,
       flock_config = excluded.flock_config,
       flock_version = excluded.flock_version,
       flock_apply_error = NULL;",
    vec![
      pigeon_config.into(),
      flock_config.into(),
      flock_version.into(),
    ],
  )?;
  Ok(())
}

fn write_apply_error(sql: &SqlStorage, reason: &str) -> Result<()> {
  sql.exec(
    "INSERT INTO pigeon_layers (id, flock_apply_error) VALUES (1, ?)
     ON CONFLICT(id) DO UPDATE SET flock_apply_error = excluded.flock_apply_error;",
    vec![reason.into()],
  )?;
  Ok(())
}

/// What [`apply_flock_layer`] did.
enum FlockApplied {
  /// Nothing written: a production sign, a stale or repeated message, or no pigeon here.
  Dropped(&'static str),
  /// Recorded as this pigeon's apply error, its layers unchanged.
  Refused(&'static str),
  /// The layer was taken; `moved` when the shadow's text, and so its version, moved.
  Written { moved: bool, view: PigeonShadowView },
}

/// Takes a flock layer: merges it under this pigeon's layer and, when the merged text differs,
/// writes it to the shadow, whose trigger moves `target_version`, and pushes it as a dashboard
/// write does. `moving` is the move route installing its destination's layer, which also writes
/// the new `flock_id` and skips the stale checks. All synchronous, so nothing interleaves.
///
/// A pigeon with no layer row yet takes its whole `target_config` as its own layer, so every key
/// it already held keeps overriding the flock until someone clears it.
fn apply_flock_layer(
  pigeons: &Pigeons,
  apply: &FlockConfigApply,
  moving: bool,
) -> Result<FlockApplied> {
  let do_id = pigeons.state.id().to_string();
  if is_field_pigeon(&do_id) {
    return Ok(FlockApplied::Dropped("field"));
  }
  let Some(row) = pigeons
    .sql
    .exec("SELECT flock_id, board FROM pigeons LIMIT 1;", None)?
    .to_array::<PigeonBoardFlockRow>()?
    .into_iter()
    .next()
  else {
    return Ok(FlockApplied::Dropped("gone"));
  };
  let Some(flock_layer) = parse_layer(&apply.config_json) else {
    return Ok(FlockApplied::Dropped("malformed"));
  };
  let adopt: Vec<String> = apply
    .adopt_json
    .as_deref()
    .and_then(|text| serde_json::from_str(text).ok())
    .unwrap_or_default();

  let layers = read_layers(&pigeons.sql)?;
  let shadow = read_shadow(pigeons)?;
  let current = shadow.target_config.to_string();
  let pigeon_text = layers
    .pigeon_config
    .clone()
    .unwrap_or_else(|| current.clone());
  let nidd = match read_nidd_identity(pigeons) {
    Ok(identity) => identity,
    Err(e) => {
      console_error!("Flock apply: connector READ error: {e}");
      None
    }
  };
  let nidd_cap = nidd.as_ref().map(|_| {
    let next = shadow.target_version.saturating_add(1);
    shadow_config_cap(next, shadow.current_version.max(next))
  });

  let decision = decide_apply(ApplyInput {
    pigeon_id: &do_id,
    flock_matches: moving || row.flock_id == apply.flock_id,
    newer: moving || apply.flock_version > layers.flock_version.unwrap_or(0),
    flock_layer: &flock_layer,
    pigeon_layer: parse_layer(&pigeon_text),
    adopt: &adopt,
    pigeon_board: row.board.as_deref(),
    firmware_board: apply.firmware_board.as_deref(),
    nidd_cap,
    current_target: &current,
  });

  let (taken_layer, skipped, pigeon_layer, effective, changed) = match decision {
    ApplyDecision::Drop(outcome) => return Ok(FlockApplied::Dropped(outcome)),
    ApplyDecision::Refuse(reason) => {
      // A refused move writes nothing at all; the route answers the reason instead.
      if !moving {
        write_apply_error(&pigeons.sql, reason)?;
      }
      return Ok(FlockApplied::Refused(reason));
    }
    ApplyDecision::Apply {
      flock_layer,
      skipped,
      pigeon_layer,
      effective,
      changed,
    } => (flock_layer, skipped, pigeon_layer, effective, changed),
  };

  // The version taken is recorded last: a failure before it leaves the message newer than the
  // stored version, so its retry merges again rather than being dropped as stale.
  if changed {
    pigeons.sql.exec(
      "UPDATE pigeon_shadow SET target_config = ? WHERE id = (SELECT id FROM pigeons LIMIT 1);",
      vec![effective.into()],
    )?;
  }
  if moving {
    pigeons.sql.exec(
      "UPDATE pigeons SET flock_id = ? WHERE id = ?;",
      vec![apply.flock_id.clone().into(), do_id.into()],
    )?;
  }
  write_taken_layers(
    &pigeons.sql,
    &serde_json::Value::Object(pigeon_layer).to_string(),
    &serde_json::Value::Object(taken_layer).to_string(),
    apply.flock_version,
  )?;
  if let Some(reason) = skipped {
    write_apply_error(&pigeons.sql, reason)?;
  }

  let view = read_shadow_view(pigeons)?;
  if changed {
    broadcast_shadow_update(pigeons, &view.shadow);
    if let Some(identity) = nidd {
      plan_nidd_push(pigeons, identity, &view.shadow);
    }
  }
  Ok(FlockApplied::Written {
    moved: changed,
    view,
  })
}

/// One flock layer from the flock-config queue consumer. Answers 200 for every outcome, since
/// none changes on a retry, with the shadow to mirror when the layer was taken; 5xx only when
/// storage failed, which the consumer retries.
async fn apply_flock_config(pigeons: &Pigeons, mut req: Request) -> Result<Response> {
  let apply = match req.json::<FlockConfigApply>().await {
    Ok(data) => data,
    Err(e) => {
      console_error!("Flock apply json parse error: {e}");
      return Response::error("Bad Request: Invalid JSON", 400);
    }
  };
  let (outcome, shadow) = match apply_flock_layer(pigeons, &apply, false) {
    Ok(FlockApplied::Dropped(outcome)) => (outcome, None),
    Ok(FlockApplied::Refused(_)) => ("refused", None),
    Ok(FlockApplied::Written { moved, view }) => (
      if moved { "applied" } else { "unchanged" },
      Some(view.shadow),
    ),
    Err(e) => {
      console_error!(
        "Flock apply execution error for pigeon {}: {e}",
        pigeons.state.id()
      );
      return Response::error("Internal Server Error", 500);
    }
  };
  Response::from_json(&FlockApplyAnswer {
    outcome: outcome.to_string(),
    shadow,
    flock_version: apply.flock_version,
  })
}

/// Pushes the new shadow to this pigeon's connected device WebSocket, if
/// any -- without this, a device only learns about a new `target_config`
/// on its next poll. Scoped to `WS_DEVICE_TAG` so other socket classes
/// never receive a frame meant for the device protocol. Best-effort: a
/// `send` failure is logged and ignored -- the shadow write already
/// succeeded and is the primary result of this request.
fn broadcast_shadow_update(pigeons: &Pigeons, shadow: &PigeonShadow) {
  for ws in pigeons.state.get_websockets_with_tag(WS_DEVICE_TAG) {
    if let Err(e) = ws.send(&WsOutboundFrame::ShadowUpdate {
      shadow: shadow.clone(),
    }) {
      console_error!(
        "WS shadow push failed for pigeon {}: {e}",
        pigeons.state.id()
      );
    }
  }
}

#[derive(serde::Deserialize)]
struct PigeonIdRow {
  #[allow(dead_code)]
  id: String,
}

/// The largest `target_config` this Nidd pigeon's next write may carry. The `SHADOW` header
/// grows with the versions, so it is counted at the version the write creates and at the device
/// once it has converged on it, the longest header the push can carry until the next write.
fn nidd_config_cap(pigeons: &Pigeons) -> usize {
  match read_shadow(pigeons) {
    Ok(before) => {
      let next = before.target_version.saturating_add(1);
      shadow_config_cap(next, before.current_version.max(next))
    }
    Err(e) => {
      console_error!("Shadow UPDATE: shadow READ error: {e}");
      NIDD_MAX_TARGET_CONFIG_BYTES
    }
  }
}

/// Whether this object already holds a pigeon.
fn pigeon_exists(pigeons: &Pigeons) -> bool {
  pigeons
    .sql
    .exec("SELECT id FROM pigeons LIMIT 1;", None)
    .and_then(|cursor| cursor.to_array::<PigeonIdRow>())
    .is_ok_and(|rows| !rows.is_empty())
}

/// A Nidd pigeon's binding: the IMEI its downlinks are addressed to and the claim key that
/// signs them. Never logged.
struct NiddIdentity {
  imei: String,
  claim_key: Option<[u8; NIDD_CLAIM_KEY_BYTES]>,
}

#[derive(serde::Deserialize)]
struct ConnectorRow {
  connector: String,
}

/// The NIDD binding of the pigeon in this object: `Ok(None)` when it holds no pigeon or one of
/// another variant. The parse error is never logged: its `Display` would quote the connector.
fn read_nidd_identity(pigeons: &Pigeons) -> Result<Option<NiddIdentity>> {
  let cursor = pigeons
    .sql
    .exec("SELECT connector FROM pigeons LIMIT 1;", None)?;
  let Some(row) = cursor.to_array::<ConnectorRow>()?.into_iter().next() else {
    return Ok(None);
  };
  match serde_json::from_str::<Connector>(&row.connector) {
    Ok(Connector::Nidd(config)) => Ok(Some(NiddIdentity {
      claim_key: config.claim_key.as_deref().and_then(claim_key_bytes),
      imei: config.imei,
    })),
    Ok(_) => Ok(None),
    Err(_) => Err(worker::Error::RustError(
      "stored connector unreadable".into(),
    )),
  }
}

/// `pigeon_nidd`, or an unclaimed default when this pigeon has none yet.
fn read_nidd_row(sql: &SqlStorage) -> Result<NiddRow> {
  let cursor = sql.exec(
    "SELECT claimed_at, line_id, awaiting_version, pushed_version, pushed_at, notice_at, seen
     FROM pigeon_nidd WHERE id = 1;",
    None,
  )?;
  Ok(
    cursor
      .to_array::<NiddSqlRow>()?
      .into_iter()
      .next()
      .map(NiddRow::from)
      .unwrap_or_default(),
  )
}

/// Writes `pigeon_nidd` in one upsert, which bills as the one row it writes.
fn write_nidd_row(sql: &SqlStorage, row: &NiddRow) -> Result<()> {
  sql.exec(
    "INSERT INTO pigeon_nidd
       (id, claimed_at, line_id, awaiting_version, pushed_version, pushed_at, notice_at, seen)
     VALUES (1, ?, ?, ?, ?, ?, ?, ?)
     ON CONFLICT(id) DO UPDATE SET
       claimed_at = excluded.claimed_at,
       line_id = excluded.line_id,
       awaiting_version = excluded.awaiting_version,
       pushed_version = excluded.pushed_version,
       pushed_at = excluded.pushed_at,
       notice_at = excluded.notice_at,
       seen = excluded.seen;",
    vec![
      row.claimed_at.into(),
      row.line_id.clone().into(),
      row.awaiting_version.into(),
      row.pushed_version.into(),
      row.pushed_at.into(),
      row.notice_at.into(),
      row.seen_json().into(),
    ],
  )?;
  Ok(())
}

/// What a Nidd device is sent after the response: one frame, or for `Chunks` up to four.
enum NiddDownlink {
  /// The shadow as it stood when the push was recorded, with the time it was recorded at.
  Shadow {
    shadow: PigeonShadow,
    pushed_at: i64,
  },
  /// A status notice; `key` signs it in place of the claim key, for a `HELLO` that presented
  /// another one.
  Status {
    code: u8,
    arg: u32,
    key: Option<[u8; NIDD_CLAIM_KEY_BYTES]>,
  },
  /// `length` bytes of the image named by `sha256` from `offset`, read from R2 at send time so
  /// no image bytes sit in the object's memory, sent as one `FOTA_CHUNK` per 1280.
  Chunks {
    sha256: String,
    total: u32,
    offset: u32,
    length: u32,
  },
}

/// Records a push of the current shadow in `row` and returns it, or `None` when the shadow
/// cannot be read. Recorded before the send, so a second trigger meanwhile sees it outstanding.
/// `awaiting_version` is taken from the same read, so a device that converged by another path
/// stops being owed one.
fn plan_shadow_push(pigeons: &Pigeons, row: &mut NiddRow, now: i64) -> Option<NiddDownlink> {
  match read_shadow(pigeons) {
    Ok(shadow) => {
      row.awaiting_version = awaiting(&shadow);
      row.pushed_version = shadow.target_version;
      row.pushed_at = now;
      Some(NiddDownlink::Shadow {
        shadow,
        pushed_at: now,
      })
    }
    Err(e) => {
      console_error!(
        "NIDD: shadow READ error for pigeon {}: {e}",
        pigeons.state.id()
      );
      None
    }
  }
}

/// Records a notice in `row` when one is due, at most one an hour.
fn plan_notice(
  row: &mut NiddRow,
  now: i64,
  code: u8,
  arg: u32,
  key: Option<[u8; NIDD_CLAIM_KEY_BYTES]>,
) -> Option<NiddDownlink> {
  if !notice_due(row, now) {
    return None;
  }
  row.notice_at = now;
  Some(NiddDownlink::Status { code, arg, key })
}

/// The newest target the device has not confirmed, or 0 when it has.
fn awaiting(shadow: &PigeonShadow) -> i32 {
  if shadow.target_version > shadow.current_version {
    shadow.target_version
  } else {
    0
  }
}

/// After a dashboard write to a Nidd pigeon: records the new target as owed and, when a push is
/// due, pushes it after the response. Never fails the write: the WebSocket push's rule.
fn plan_nidd_push(pigeons: &Pigeons, identity: NiddIdentity, shadow: &PigeonShadow) {
  let now = (Date::now().as_millis() / 1000) as i64;
  let mut row = match read_nidd_row(&pigeons.sql) {
    Ok(row) => row,
    Err(e) => {
      console_error!(
        "NIDD push: state READ error for pigeon {}: {e}",
        pigeons.state.id()
      );
      return;
    }
  };
  let before = row.clone();
  if awaiting(shadow) > row.awaiting_version {
    row.awaiting_version = awaiting(shadow);
  }
  let downlink = shadow_push_due(&row, now).then(|| {
    row.pushed_version = shadow.target_version;
    row.pushed_at = now;
    NiddDownlink::Shadow {
      shadow: shadow.clone(),
      pushed_at: now,
    }
  });
  if row != before
    && let Err(e) = write_nidd_row(&pigeons.sql, &row)
  {
    console_error!(
      "NIDD push: state WRITE error for pigeon {}: {e}",
      pigeons.state.id()
    );
    return;
  }
  spawn_nidd_tail(pigeons, Some(identity), None, downlink);
}

/// One NIDD uplink frame, from the ThingSpace callback route once its three gates passed. The
/// body is the raw frame; the headers carry ThingSpace's request id, the gateway's free-tier
/// answer, and the line the uplink came from.
///
/// Nothing from a device is stored, and nothing is sent to it, until it has claimed the pigeon
/// with a `HELLO` carrying the claim key; the claim pins the line it came from. Every read and
/// write is synchronous SQL except the telemetry enqueue, which is why the row is read again
/// after it: a dashboard write or another callback may have changed it meanwhile. A repeat of an
/// uplink (ThingSpace's retry after an answer that was not a 2xx or took over about 4 s, or a
/// support resend) is recognised by its request id and frame digest and never stored or billed
/// twice. The object serves the retry of a slow callback while the first attempt awaits its
/// enqueue, so that retry waits for the first attempt: a repeat if it stored the uplink, stored
/// here if it failed. A telemetry frame the carrier delivered twice arrives under a second
/// request id, so it is recognised by its digest alone, which its send sequence makes unique to
/// one send. It waits for an attempt storing the frame as a retry does, and is a repeat once that
/// attempt decided; a copy dropped as unclaimed makes no repeat, since nothing judged it. A
/// `FOTA_REQ` stores nothing and is never remembered, so every copy of one is answered again.
///
/// Answers 200 with the outcome as the body, 400 for a `TELEMETRY` or `LOG` frame whose sequence
/// header does not parse, 404 when no pigeon is here, and 5xx when the frame was not read or
/// stored, which the gateway answers 503 and logs as lost: ThingSpace retries once at once and
/// never later. Billing, the Postgres sync and any downlink run after the response.
async fn nidd_uplink(pigeons: &Pigeons, mut req: Request) -> Result<Response> {
  use crate::helpers::nidd::{HEADER_INGEST, HEADER_LINE, HEADER_REQUEST_ID};

  let header = |name: &str| req.headers().get(name).ok().flatten();
  let request_id = header(HEADER_REQUEST_ID).unwrap_or_default();
  let paused = header(HEADER_INGEST).as_deref() == Some("paused");
  let line = header(HEADER_LINE);
  // Not 400: the gateway reads a 400 from here as a bad sequence header, which a retry cannot fix.
  let Ok(frame) = req.bytes().await else {
    return Response::error("Internal Server Error", 500);
  };
  let pigeon_id = pigeons.state.id().to_string();
  let key = dedupe_key(&request_id, &frame);
  // A `false` means the attempt failed; loop, since another waiting copy may claim it first.
  let mut decided_elsewhere = false;
  while let Some((same_key, attempt)) = pigeons.nidd_in_flight.wait(&key) {
    if attempt.await.unwrap_or(false) {
      if same_key {
        return Response::ok("duplicate");
      }
      // Another delivery of the send: a repeat below, even if that attempt's key goes unrecorded.
      decided_elsewhere = true;
      break;
    }
  }
  let now = (Date::now().as_millis() / 1000) as i64;

  let mut row = match read_nidd_row(&pigeons.sql) {
    Ok(row) => row,
    Err(e) => {
      console_error!("NIDD uplink: state READ error for pigeon {pigeon_id}: {e}");
      return Response::error("Internal Server Error", 500);
    }
  };
  if row.has_seen(&key) {
    return Response::ok("duplicate");
  }

  let uplink = decode_uplink(&frame);
  // A transfer asks hundreds of times, which would push every telemetry key out of the window.
  let remember = !matches!(uplink, Uplink::FotaRequest(_));
  // A claimed row implies a live pigeon, since `delete` wipes both, so the steady state skips
  // this read; an unclaimed one must tell an unclaimed pigeon from none at all.
  let mut identity = None;
  if row.claimed_at.is_none() || matches!(uplink, Uplink::Hello(_)) {
    match read_nidd_identity(pigeons) {
      Ok(Some(found)) => identity = Some(found),
      Ok(None) => return Response::error("Not Found", 404),
      Err(e) => {
        console_error!("NIDD uplink: connector READ error for pigeon {pigeon_id}: {e}");
        return Response::error("Internal Server Error", 500);
      }
    }
  }

  // A claim pinned to a line admits only callbacks naming that line; one made from a callback
  // that named none admits any.
  let on_claimed_line = row.claimed_at.is_some()
    && row
      .line_id
      .as_ref()
      .is_none_or(|pinned| line.as_deref() == Some(pinned.as_str()));

  let mut downlink = None;
  let mut stored_report = None;
  let outcome = match uplink {
    // Refused like a callback body that is not JSON, so ThingSpace's archive keeps the frame for
    // a resend once a parser takes it.
    Uplink::BadHeader => {
      console_log!(
        "NIDD uplink: dropped frame type={} len={} with a malformed header for pigeon {pigeon_id}",
        frame.first().copied().unwrap_or(0),
        frame.len()
      );
      return Response::error("Bad Request: malformed sequence header", 400);
    }
    Uplink::Empty | Uplink::Unknown(_) => {
      console_log!(
        "NIDD uplink: dropped frame type={} len={} for pigeon {pigeon_id}",
        frame.first().copied().unwrap_or(0),
        frame.len()
      );
      "rejected"
    }
    Uplink::Hello(presented) => {
      let Some(presented) = hello_key(presented) else {
        let contact = nidd_is_contact("rejected", on_claimed_line);
        return finish_nidd_uplink(
          pigeons, row, key, remember, "rejected", contact, identity, None, None,
        );
      };
      let claim_key = identity.as_ref().and_then(|found| found.claim_key);
      if claim_key.is_some_and(|expected| constant_time_eq(&expected, &presented)) {
        row.claimed_at = Some(now);
        row.line_id = line.clone();
        // The device asked, so it always gets the shadow.
        downlink = plan_shadow_push(pigeons, &mut row, now);
        "claimed"
      } else {
        // Signed with the key it presented, so a device built with a stale key can verify it
        // and a forger's HELLO draws a notice the real device rejects.
        downlink = plan_notice(&mut row, now, STATUS_UNCLAIMED, 1, Some(presented));
        "unclaimed"
      }
    }
    // Argument 0 asks for a HELLO, never for silence: callbacks arrive out of order, so this
    // may answer a frame sent just before the same wake's successful HELLO.
    _ if !on_claimed_line => {
      downlink = plan_notice(&mut row, now, STATUS_UNCLAIMED, 0, None);
      "unclaimed"
    }
    // Ahead of the paused arm, since firmware flows to a paused account. Nothing is stored and
    // nothing is awaited, so a resend, a retry and a carrier repeat are each answered again, and
    // the device keeps the first chunk it gets for each offset.
    Uplink::FotaRequest(body) => match decode_fota_request(body) {
      None => {
        console_log!(
          "NIDD uplink: FOTA_REQ rejected len={} for pigeon {pigeon_id}",
          frame.len()
        );
        "rejected"
      }
      Some(request) => {
        let target = match read_firmware_target(&pigeons.sql) {
          Ok(target) => target,
          Err(FirmwareTargetError::Malformed) => None,
          // A 5xx would log a lost uplink, and the device asks again on its own anyway.
          Err(FirmwareTargetError::Read) => {
            let contact = nidd_is_contact("read_failed", on_claimed_line);
            return finish_nidd_uplink(
              pigeons,
              row,
              key,
              remember,
              "read_failed",
              contact,
              identity,
              None,
              None,
            );
          }
        };
        let target = target.and_then(|target| {
          let total = u32::try_from(target.size)
            .ok()
            .filter(|&total| total != 0 && total as usize <= MAX_FIRMWARE_BYTES)?;
          (target.sha256.get(..NIDD_FOTA_SHA_CHARS) == Some(request.sha16))
            .then_some((target.sha256, total))
        });
        match target {
          None => {
            downlink = Some(NiddDownlink::Status {
              code: STATUS_FOTA_NONE,
              arg: fota_none_arg(request.sha16),
              key: None,
            });
            "fota_none"
          }
          Some((sha256, total)) => match fota_span(request.offset, request.len, total) {
            None => "rejected",
            Some(length) => {
              downlink = Some(NiddDownlink::Chunks {
                sha256,
                total,
                offset: request.offset,
                length,
              });
              "chunk"
            }
          },
        }
      }
    },
    // One reply per uplink: the notice when due, since it is what quiets the device, else the
    // shadow it is owed, sent while this uplink's connection is up.
    Uplink::Telemetry(_) | Uplink::ShadowReport(_) | Uplink::Log(_) if paused => {
      downlink = plan_notice(&mut row, now, STATUS_PAUSED, NIDD_PAUSED_HOLD_SECS, None);
      if downlink.is_none() && shadow_reply_due(&row, now) {
        downlink = plan_shadow_push(pigeons, &mut row, now);
      }
      "paused"
    }
    // Like any uplink it shows the device awake, so it still carries the owed shadow.
    Uplink::Telemetry(_) | Uplink::Log(_) if decided_elsewhere || row.has_seen_frame(&key) => {
      if shadow_reply_due(&row, now) {
        downlink = plan_shadow_push(pigeons, &mut row, now);
      }
      "repeat"
    }
    Uplink::Telemetry(body) => {
      let outcome = match serde_json::from_slice::<capsules::TelemetryReportBody>(body) {
        Err(e) => {
          console_log!(
            "{} pigeon={pigeon_id}",
            parse_error_line("NIDD uplink: telemetry rejected", &e)
          );
          "rejected"
        }
        Ok(body) => {
          // Nothing awaited since the wait loop found no attempt, so none can hold the frame.
          pigeons.nidd_in_flight.claim(&key);
          // The callback route stamps NIDD contact at the gateway.
          let result = ingest_telemetry(pigeons, body, "NIDD", None).await;
          // Before any early return below, or a waiting retry would never be answered.
          let decided = !matches!(result, TelemetryOutcome::Failed);
          pigeons.nidd_in_flight.settle(&key, decided);
          let outcome = match result {
            TelemetryOutcome::Failed => {
              return Response::error("Service Unavailable: telemetry not stored", 503);
            }
            TelemetryOutcome::Rejected(message) => {
              console_log!("NIDD uplink: telemetry rejected for pigeon {pigeon_id}: {message}");
              "rejected"
            }
            TelemetryOutcome::Stored => "stored",
          };
          // The enqueue awaited, so the row may have moved meanwhile. A retry could not change a
          // decided outcome, only store a stored frame twice, so a failed read answers it and
          // writes nothing: the stale copy could undo a push planned during the await.
          row = match read_nidd_row(&pigeons.sql) {
            Ok(fresh) => fresh,
            Err(e) => {
              console_error!(
                "NIDD uplink: state READ error for pigeon {pigeon_id} after {outcome}: {e}"
              );
              // Still the claimed device on its line, whatever became of the frame.
              let response = Response::ok(outcome)?;
              stamp_contact(pigeons, &response);
              return Ok(response);
            }
          };
          outcome
        }
      };
      // Sent while this uplink's connection is up, since a push to an idle device can be lost. A
      // refused frame still shows the device awake, and the owed config may fix its reporting.
      if shadow_reply_due(&row, now) {
        downlink = plan_shadow_push(pigeons, &mut row, now);
      }
      outcome
    }
    // Stored with no await, so no retry can interleave and nothing is claimed in flight. A failed
    // store answers before the key is remembered, so ThingSpace's one retry can store it.
    Uplink::Log(body) => {
      let outcome = match decode_log(body) {
        None => {
          console_log!(
            "NIDD uplink: LOG rejected len={} for pigeon {pigeon_id}",
            frame.len()
          );
          "rejected"
        }
        Some(records) => {
          if let Err(e) = store_log_chunk(&pigeons.sql, &records) {
            console_error!("NIDD uplink: log chunk INSERT error for pigeon {pigeon_id}: {e}");
            return Response::error("Service Unavailable: log not stored", 503);
          }
          "stored"
        }
      };
      if shadow_reply_due(&row, now) {
        downlink = plan_shadow_push(pigeons, &mut row, now);
      }
      outcome
    }
    Uplink::ShadowReport(body) => match serde_json::from_slice::<PigeonShadowReportRequest>(body) {
      Err(e) => {
        console_log!(
          "{} pigeon={pigeon_id}",
          parse_error_line("NIDD uplink: shadow report rejected", &e)
        );
        "rejected"
      }
      Ok(report) => {
        let before = match read_shadow(pigeons) {
          Ok(shadow) => shadow,
          Err(e) => {
            console_error!("NIDD uplink: shadow READ error for pigeon {pigeon_id}: {e}");
            return Response::error("Internal Server Error", 500);
          }
        };
        let repeat = before.current_version == report.current_version
          && serde_json::from_str::<serde_json::Value>(&before.current_config.clone().into_inner())
            .is_ok_and(|stored| stored == report.current_config);
        let shadow = if repeat {
          before
        } else {
          match write_shadow_report(pigeons, &report) {
            Ok(shadow) => {
              stored_report = Some(shadow.clone());
              shadow
            }
            Err(e) => {
              console_error!("NIDD uplink: shadow report WRITE error for pigeon {pigeon_id}: {e}");
              return Response::error("Service Unavailable: shadow report not stored", 503);
            }
          }
        };
        // The report is the one confirmed call in the device library, so it always gets
        // exactly one reply.
        row.awaiting_version = awaiting(&shadow);
        downlink = if shadow.target_version > shadow.current_version {
          plan_shadow_push(pigeons, &mut row, now)
        } else {
          Some(NiddDownlink::Status {
            code: STATUS_STORED,
            arg: u32::try_from(shadow.current_version).unwrap_or(0),
            key: None,
          })
        };
        if repeat { "repeat" } else { "stored" }
      }
    },
  };

  if downlink.is_some() && identity.is_none() {
    identity = match read_nidd_identity(pigeons) {
      Ok(found) => found,
      Err(e) => {
        console_error!("NIDD uplink: connector READ error for pigeon {pigeon_id}: {e}");
        None
      }
    };
  }
  // A push that cannot be sent is marked unsent, as a failed send is, so the next uplink sends
  // it instead of waiting out the delivery window.
  if identity.is_none() && matches!(downlink, Some(NiddDownlink::Shadow { .. })) {
    row.pushed_version = 0;
    row.pushed_at = 0;
    downlink = None;
  }
  let contact = nidd_is_contact(outcome, on_claimed_line);
  finish_nidd_uplink(
    pigeons,
    row,
    key,
    remember,
    outcome,
    contact,
    identity,
    stored_report,
    downlink,
  )
}

/// A delivery report said a downlink missed this pigeon's device, so the push it owes becomes
/// pending and the device's next uplink carries it. The report does not name the frame, so a
/// missed notice marks it too, which costs at most one early re-send. Answers `pending`, or
/// `converged` when nothing is owed.
fn nidd_missed(pigeons: &Pigeons) -> Result<Response> {
  let mut row = match read_nidd_row(&pigeons.sql) {
    Ok(row) => row,
    Err(e) => {
      console_error!(
        "NIDD missed: state READ error for pigeon {}: {e}",
        pigeons.state.id()
      );
      return Response::error("Internal Server Error", 500);
    }
  };
  if !row.mark_pending() {
    return Response::ok("converged");
  }
  match write_nidd_row(&pigeons.sql, &row) {
    Ok(()) => Response::ok("pending"),
    Err(e) => {
      console_error!(
        "NIDD missed: state WRITE error for pigeon {}: {e}",
        pigeons.state.id()
      );
      Response::error("Internal Server Error", 500)
    }
  }
}

/// Whether an uplink is device contact for `last_seen_at`: a HELLO that proved the claim key, or
/// any frame the claimed line sent, refused or not, as an HTTPS 400 after a valid token is.
/// `unclaimed` proves no key, and `duplicate` (answered before this) is ThingSpace retrying a
/// callback already counted.
fn nidd_is_contact(outcome: &str, on_claimed_line: bool) -> bool {
  outcome == "claimed" || (on_claimed_line && outcome != "unclaimed")
}

/// Records the uplink's key when `remember` says to, and whatever it changed, in one write,
/// answers with the outcome, and hands billing, the Postgres sync and any downlink to the tail. A
/// failed write answers 500 so ThingSpace retries, except after a store, which a retry could only
/// repeat: that answers the outcome and still runs the tail, so a stored report is billed and
/// synced. A `contact` uplink (`nidd_is_contact`) carries the `SEEN_HEADER` when a stamp is due,
/// which the callback route copies onto its own answer for `main` to write.
#[allow(clippy::too_many_arguments)]
fn finish_nidd_uplink(
  pigeons: &Pigeons,
  mut row: NiddRow,
  key: String,
  remember: bool,
  outcome: &str,
  contact: bool,
  identity: Option<NiddIdentity>,
  stored_report: Option<PigeonShadow>,
  downlink: Option<NiddDownlink>,
) -> Result<Response> {
  // `unclaimed` drops a frame before any rule judged it, so a copy arriving once claimed still is.
  if remember {
    row.remember(key, outcome != "unclaimed");
  }
  if let Err(e) = write_nidd_row(&pigeons.sql, &row) {
    console_error!(
      "NIDD uplink: state WRITE error for pigeon {} after {outcome}: {e}",
      pigeons.state.id()
    );
    if outcome != "stored" {
      return Response::error("Internal Server Error", 500);
    }
  }
  spawn_nidd_tail(pigeons, identity, stored_report, downlink);
  let response = Response::ok(outcome)?;
  if contact {
    stamp_contact(pigeons, &response);
  }
  Ok(response)
}

/// Runs what an uplink or a dashboard write leaves for after the response, in order: the planned
/// downlink, then the bill and Postgres sync of a newly stored shadow report. The downlink goes
/// first because it must reach the device while the uplink's connection is still up, and neither
/// Postgres call is bounded. The object stays active while this I/O is pending; `waitUntil` has
/// no effect in a Durable Object.
fn spawn_nidd_tail(
  pigeons: &Pigeons,
  identity: Option<NiddIdentity>,
  stored_report: Option<PigeonShadow>,
  downlink: Option<NiddDownlink>,
) {
  if stored_report.is_none() && downlink.is_none() {
    return;
  }
  let env = pigeons.env.clone();
  let sql = pigeons.sql.clone();
  let pigeon_id = pigeons.state.id().to_string();
  wasm_bindgen_futures::spawn_local(async move {
    if let (Some(downlink), Some(identity)) = (downlink, identity) {
      send_nidd_downlink(&env, &sql, &pigeon_id, &identity, downlink).await;
    }
    if let Some(shadow) = stored_report {
      sync_shadow_report(&env, &pigeon_id, &shadow).await;
    }
  });
}

/// Builds, signs and sends a planned downlink; `Chunks` goes to `send_nidd_chunks`, which sends
/// up to four frames or a `FOTA_NONE`. A `SHADOW` that could not be sent is marked unpushed,
/// unless a newer push was planned meanwhile, so it is due again at once; one ThingSpace refused
/// is left as sent, since the same bytes would fail the same way. A failed notice is dropped.
async fn send_nidd_downlink(
  env: &Env,
  sql: &SqlStorage,
  pigeon_id: &str,
  identity: &NiddIdentity,
  downlink: NiddDownlink,
) {
  use crate::objects::thingspace::SendOutcome;

  let (kind, frame, key, pushed) = match downlink {
    NiddDownlink::Shadow { shadow, pushed_at } => (
      "shadow",
      shadow_frame(&shadow),
      identity.claim_key,
      Some((shadow.target_version, pushed_at)),
    ),
    NiddDownlink::Status { code, arg, key } => (
      "status",
      status_frame(code, arg),
      key.or(identity.claim_key),
      None,
    ),
    NiddDownlink::Chunks {
      sha256,
      total,
      offset,
      length,
    } => {
      send_nidd_chunks(env, pigeon_id, identity, &sha256, total, offset, length).await;
      return;
    }
  };

  let outcome = sign_and_send(env, pigeon_id, &identity.imei, key, frame).await;
  log_downlink(kind, "", pigeon_id, &outcome);
  if matches!(outcome, SendOutcome::Unavailable(_))
    && let Some((version, pushed_at)) = pushed
    && let Err(e) = sql.exec(
      "UPDATE pigeon_nidd SET pushed_version = 0, pushed_at = 0
       WHERE pushed_version = ? AND pushed_at = ?;",
      vec![version.into(), pushed_at.into()],
    )
  {
    console_error!("nidd_dl: marking the push unsent failed for pigeon {pigeon_id}: {e}");
  }
}

/// Reads the span from R2 and sends it as `FOTA_CHUNK` frames in order, one per 1280 bytes, each
/// awaited before the next. An image R2 does not hold, holds at another size than the target's,
/// or holds bound to another pigeon draws `FOTA_NONE`, so the device stops: objects are
/// content-addressed and never change size. A failed or short read sends nothing, since the
/// device asks again for what it did not get.
async fn send_nidd_chunks(
  env: &Env,
  pigeon_id: &str,
  identity: &NiddIdentity,
  sha256: &str,
  total: u32,
  offset: u32,
  length: u32,
) {
  // `None` draws `FOTA_NONE`.
  let bytes = match read_firmware_span(env, pigeon_id, sha256, offset, length).await {
    Ok(FirmwareSpan::Bytes(size, _)) if size != u64::from(total) => {
      console_error!(
        "nidd_dl kind=chunk outcome=size_mismatch offset={offset} size={size} total={total} \
         pigeon={pigeon_id}"
      );
      None
    }
    Ok(FirmwareSpan::Bytes(_, bytes)) if bytes.len() == length as usize => Some(bytes),
    Ok(FirmwareSpan::Bytes(_, bytes)) => {
      console_error!(
        "nidd_dl kind=chunk outcome=short_read offset={offset} got={} want={length} \
         pigeon={pigeon_id}",
        bytes.len()
      );
      return;
    }
    Ok(FirmwareSpan::NoObject) => {
      console_error!("nidd_dl kind=chunk outcome=no_object offset={offset} pigeon={pigeon_id}");
      None
    }
    Ok(FirmwareSpan::Refused) => {
      console_error!(
        "nidd_dl kind=chunk outcome=bound_elsewhere offset={offset} pigeon={pigeon_id}"
      );
      None
    }
    Err(e) => {
      console_error!(
        "nidd_dl kind=chunk outcome=read_failed offset={offset} pigeon={pigeon_id}: {e}"
      );
      return;
    }
  };
  let Some(bytes) = bytes else {
    let frame = status_frame(STATUS_FOTA_NONE, fota_none_arg(sha256));
    let outcome = sign_and_send(env, pigeon_id, &identity.imei, identity.claim_key, frame).await;
    log_downlink("status", "", pigeon_id, &outcome);
    return;
  };
  let Some(sha16) = sha256.get(..NIDD_FOTA_SHA_CHARS) else {
    return;
  };
  let pieces = bytes.chunks(NIDD_FOTA_CHUNK_BYTES as usize);
  for (at, piece) in (offset..)
    .step_by(NIDD_FOTA_CHUNK_BYTES as usize)
    .zip(pieces)
  {
    let frame = fota_chunk_frame(sha16, at, total, piece);
    let outcome = sign_and_send(env, pigeon_id, &identity.imei, identity.claim_key, frame).await;
    let digits = at.to_string();
    let mut field = String::with_capacity(8 + digits.len());
    field.push_str("offset=");
    field.push_str(&digits);
    field.push(' ');
    log_downlink("chunk", &field, pigeon_id, &outcome);
  }
}

/// What one R2 read of a firmware span found.
enum FirmwareSpan {
  /// R2 holds no such object.
  NoObject,
  /// The object is bound to another pigeon, or its binding could not be read.
  Refused,
  /// The image's whole size, and its bytes from the offset asked for.
  Bytes(u64, Vec<u8>),
}

/// `length` bytes of the stored image from `offset`, fewer when its body is shorter, if the object
/// serves `pigeon_id` (`helpers::serves`, the HTTPS download's rule). An error past
/// `NIDD_FOTA_READ_LIMIT`, since nothing else bounds the tail and a late chunk is lost anyway.
async fn read_firmware_span(
  env: &Env,
  pigeon_id: &str,
  sha256: &str,
  offset: u32,
  length: u32,
) -> Result<FirmwareSpan> {
  let bucket = env.bucket("FIRMWARE_BUCKET")?;
  let key = crate::helpers::firmware_object_key(sha256);
  let range = Range::OffsetWithLength {
    offset: offset.into(),
    length: length.into(),
  };
  let read = async {
    let Some(object) = bucket.get(&key).range(range).execute().await? else {
      return Ok(FirmwareSpan::NoObject);
    };
    if !crate::helpers::serves(object.custom_metadata().ok().as_ref(), pigeon_id) {
      return Ok(FirmwareSpan::Refused);
    }
    let size = object.size();
    match object.body() {
      Some(body) => body
        .bytes()
        .await
        .map(|bytes| FirmwareSpan::Bytes(size, bytes)),
      None => Ok(FirmwareSpan::Bytes(size, Vec::new())),
    }
  };
  within(NIDD_FOTA_READ_LIMIT, read)
    .await
    .unwrap_or_else(|| Err("R2 read timed out".into()))
}

/// Signs `frame` with `key` and sends it. No key, which a pigeon never claimed has, sends nothing.
async fn sign_and_send(
  env: &Env,
  pigeon_id: &str,
  imei: &str,
  key: Option<[u8; NIDD_CLAIM_KEY_BYTES]>,
  frame: Vec<u8>,
) -> crate::objects::thingspace::SendOutcome {
  use crate::objects::thingspace::{SendOutcome, send};

  let Some(key) = key else {
    return SendOutcome::Unavailable("no_claim_key".to_string());
  };
  match sign_frame(&key, frame).await {
    Ok(signed) => send(env, pigeon_id, imei, &signed).await,
    Err(e) => {
      console_error!("nidd_dl: signing failed for pigeon {pigeon_id}: {e}");
      SendOutcome::Unavailable("sign_failed".to_string())
    }
  }
}

/// The `nidd_dl` line for one send; `at` is empty or a `name=value ` field the frame adds.
fn log_downlink(
  kind: &str,
  at: &str,
  pigeon_id: &str,
  outcome: &crate::objects::thingspace::SendOutcome,
) {
  use crate::objects::thingspace::SendOutcome;

  match outcome {
    SendOutcome::Sent(request_id) => {
      console_log!("nidd_dl kind={kind} outcome=sent {at}pigeon={pigeon_id} request={request_id}");
    }
    SendOutcome::Refused(reason) => {
      console_error!("nidd_dl kind={kind} outcome=refused reason={reason} {at}pigeon={pigeon_id}");
    }
    SendOutcome::Unavailable(reason) => {
      console_error!(
        "nidd_dl kind={kind} outcome=unavailable reason={reason} {at}pigeon={pigeon_id}"
      );
    }
  }
}

#[cfg(test)]
mod tests {
  use super::{
    awaiting, build_nidd_endpoint, caller_rows, changes_firmware, counts_as_contact,
    host_without_port, is_device_contact_path, nidd_is_contact,
  };
  use capsules::{OrgAccess, OrgRole, OrgRoleEntry, PigeonAcl, PigeonHolder, PigeonShadow};
  use uuid::Uuid;

  const PERSON: Uuid = Uuid::from_u128(1);
  const GUEST: Uuid = Uuid::from_u128(2);
  const ORG: Uuid = Uuid::from_u128(3);
  const OTHER_ORG: Uuid = Uuid::from_u128(4);

  fn acl(entity_id: Uuid, role: &str) -> PigeonAcl {
    PigeonAcl {
      entity_id,
      role: role.to_string(),
    }
  }

  fn access(holder: Option<PigeonHolder>, roles: &[(Uuid, OrgRole)]) -> OrgAccess {
    let roles = roles
      .iter()
      .map(|(id, role)| OrgRoleEntry {
        id: *id,
        role: *role,
      })
      .collect();
    OrgAccess { holder, roles }
  }

  #[test]
  fn an_unknown_holder_counts_a_personal_row_only_when_it_is_alone() {
    let unknown = access(None, &[]);
    let alone = [acl(PERSON, "owner")];
    assert_eq!(
      caller_rows(&alone, Some(PERSON), &unknown),
      [(acl(PERSON, "owner"), true)]
    );
    let shared = [acl(PERSON, "owner"), acl(ORG, "owner")];
    assert_eq!(caller_rows(&shared, Some(PERSON), &unknown), []);
  }

  #[test]
  fn an_organizations_pigeon_counts_only_a_role_in_that_organization() {
    let holder = Some(PigeonHolder::Org(ORG));
    let rows = [
      acl(PERSON, "owner"),
      acl(OTHER_ORG, "owner"),
      acl(ORG, "owner"),
    ];
    let elsewhere = access(holder, &[(OTHER_ORG, OrgRole::Owner)]);
    assert_eq!(caller_rows(&rows, Some(PERSON), &elsewhere), []);
    let member = access(holder, &[(ORG, OrgRole::Member)]);
    assert_eq!(
      caller_rows(&rows, Some(PERSON), &member),
      [(acl(ORG, "owner"), false)]
    );
    // The organization's own row can be missing: granting it is a separate, best-effort write.
    let admin = access(holder, &[(ORG, OrgRole::Admin)]);
    assert_eq!(
      caller_rows(&[acl(PERSON, "owner")], Some(GUEST), &admin),
      [(acl(ORG, "owner"), true)]
    );
  }

  #[test]
  fn a_persons_pigeon_counts_every_row_and_caps_an_organizations_by_role() {
    let holder = Some(PigeonHolder::Person);
    let guest = [acl(PERSON, "owner"), acl(GUEST, "member")];
    assert_eq!(
      caller_rows(&guest, Some(GUEST), &access(holder, &[])),
      [(acl(GUEST, "member"), false)]
    );
    let lent = [
      acl(PERSON, "owner"),
      acl(ORG, "owner"),
      acl(OTHER_ORG, "member"),
    ];
    let roles = [(ORG, OrgRole::Member), (OTHER_ORG, OrgRole::Admin)];
    assert_eq!(
      caller_rows(&lent, Some(GUEST), &access(holder, &roles)),
      [
        (acl(ORG, "owner"), false),
        (acl(OTHER_ORG, "member"), false)
      ]
    );
    assert_eq!(
      caller_rows(
        &lent,
        Some(PERSON),
        &access(holder, &[(ORG, OrgRole::Admin)])
      ),
      [(acl(PERSON, "owner"), true), (acl(ORG, "owner"), true)]
    );
  }

  #[test]
  fn a_viewer_reaches_a_pigeon_by_a_row_that_only_views() {
    let viewer = [(ORG, OrgRole::Viewer)];
    let held = access(Some(PigeonHolder::Org(ORG)), &viewer);
    assert_eq!(
      caller_rows(&[], Some(GUEST), &held),
      [(acl(ORG, "viewer"), false)]
    );
    let lent = access(Some(PigeonHolder::Person), &viewer);
    assert_eq!(
      caller_rows(&[acl(ORG, "owner")], Some(GUEST), &lent),
      [(acl(ORG, "viewer"), false)]
    );
  }

  #[test]
  fn only_the_firmware_keys_count_as_sending_firmware() {
    let changes = |stored: &str, written: &str| {
      changes_firmware(
        &serde_json::from_str(stored).unwrap(),
        &serde_json::from_str(written).unwrap(),
      )
    };
    let image = r#"{"firmware":{"version":"1","sha256":"aa"},"log":"info"}"#;
    assert!(!changes(
      image,
      r#"{"log":"debug","firmware":{"sha256":"aa","version":"1"}}"#
    ));
    assert!(!changes("{}", r#"{"telemetry_interval":60}"#));
    assert!(changes(
      image,
      r#"{"firmware":{"version":"2","sha256":"bb"},"log":"info"}"#
    ));
    assert!(changes("{}", image));
    assert!(changes(image, r#"{"log":"info"}"#), "back to the flock's");
    assert!(changes("{}", r#"{"firmware":null}"#), "out of the flock's");
    assert!(changes(
      r#"{"firmware_repush":1}"#,
      r#"{"firmware_repush":2}"#
    ));
  }

  #[test]
  fn nidd_contact_outcomes() {
    for outcome in [
      "claimed",
      "stored",
      "paused",
      "repeat",
      "rejected",
      "chunk",
      "fota_none",
      "read_failed",
    ] {
      assert!(nidd_is_contact(outcome, true), "{outcome}");
    }
    assert!(!nidd_is_contact("unclaimed", true));
    // Before the claim only a HELLO with the key proves the device.
    assert!(nidd_is_contact("claimed", false));
    for outcome in ["unclaimed", "rejected"] {
      assert!(!nidd_is_contact(outcome, false), "{outcome}");
    }
  }

  #[test]
  fn only_authenticated_device_answers_count_as_contact() {
    for status in [101, 200, 202, 206, 400, 404, 413, 429] {
      assert!(counts_as_contact(status), "{status}");
    }
    for status in [401, 500, 503] {
      assert!(!counts_as_contact(status), "{status}");
    }
    assert!(is_device_contact_path("/pigeon/device/shadow"));
    assert!(is_device_contact_path("/pigeon/device/values"));
    assert!(is_device_contact_path("/pigeon/device/values/xml"));
    assert!(is_device_contact_path("/pigeon/device/telemetry/verify"));
    for path in [
      "/pigeon/get",
      "/pigeon/token/refresh",
      "/pigeon/internal/psk",
      "/pigeon/device/telemetry/write",
      "/pigeon/device/telemetry/endpoint",
      "/pigeon/nidd/uplink",
    ] {
      assert!(!is_device_contact_path(path), "{path}");
    }
  }

  #[test]
  fn the_nidd_endpoint_names_verizons_apn() {
    assert_eq!(build_nidd_endpoint(), "nidd://VZWSCEF");
  }

  #[test]
  fn a_device_is_awaited_only_while_behind() {
    let shadow = |target_version, current_version| PigeonShadow {
      target_version,
      current_version,
      ..Default::default()
    };
    assert_eq!(awaiting(&shadow(8, 7)), 8);
    assert_eq!(awaiting(&shadow(8, 8)), 0);
    assert_eq!(awaiting(&shadow(7, 9)), 0);
  }

  #[test]
  fn a_port_is_dropped_only_when_the_authority_carries_one() {
    assert_eq!(host_without_port("127.0.0.1:8787"), "127.0.0.1");
    assert_eq!(host_without_port("mqtt.pidgeiot.com"), "mqtt.pidgeiot.com");
    assert_eq!(
      host_without_port("dovecote-staging.workers.dev"),
      "dovecote-staging.workers.dev"
    );
  }

  #[test]
  fn an_ipv6_literal_keeps_its_address_colons() {
    assert_eq!(host_without_port("[::1]:8787"), "[::1]");
    assert_eq!(host_without_port("[::1]"), "[::1]");
    // Unbracketed, so there is no port to find: every colon is address.
    assert_eq!(host_without_port("::1"), "::1");
  }
}
