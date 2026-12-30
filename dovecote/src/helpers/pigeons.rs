use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use capsules::connection_state::LAST_SEEN_STAMP_SECS;
use capsules::{
  CoapConfig, Connector, HttpsConfig, MqttConfig, NiddConfig, Pigeon, PigeonAcl, PigeonDetail,
  PigeonHolder, PigeonShadow, TelemetryEndpoint,
};
use time::OffsetDateTime;
use tokio_postgres::{Client, types::Type};
use worker::{Env, Headers, Request, RequestInit, Response, console_error};

use crate::helpers::Principal;
use crate::helpers::ensure_pigeons_telemetry_endpoint_column;
use crate::helpers::flock_config::FlockLayer;
use crate::helpers::missing_schema_objects;
use crate::helpers::rule_store::delete_pigeon_rule_rows;

/// A connector with every secret removed: the token, a PSK secret, and a Nidd pigeon's claim key,
/// which signs every downlink for the device's life. What the read routes answer with. The PSK
/// identity, the endpoint and the IMEI are provisioning facts, not secrets, and stay.
pub fn connector_without_secrets(connector: &Connector) -> Connector {
  match connector {
    Connector::Https(c) => Connector::Https(HttpsConfig {
      endpoint: c.endpoint.clone(),
      token: String::new(),
    }),
    Connector::Coap(c) => Connector::Coap(CoapConfig {
      endpoint: c.endpoint.clone(),
      token: String::new(),
      tls_psk_identity: c.tls_psk_identity.clone(),
      tls_psk_secret: None,
    }),
    Connector::Mqtt(c) => Connector::Mqtt(MqttConfig {
      endpoint: c.endpoint.clone(),
      token: String::new(),
      tls_psk_identity: c.tls_psk_identity.clone(),
      tls_psk_secret: None,
    }),
    Connector::Nidd(c) => Connector::Nidd(NiddConfig {
      endpoint: c.endpoint.clone(),
      token: String::new(),
      imei: c.imei.clone(),
      claim_key: None,
    }),
  }
}

/// Proof that this pigeon's ACL check (the DO's `/pigeon/authz/check`
/// route, dispatched to `objects::pigeons::check_authorized`) has already
/// run and passed for the current request. Constructible only via
/// `check_pigeon_authz` below -- a bare `pigeon_id` string can be
/// constructed or forwarded by anyone, but a `PigeonAccess` can only come
/// from code that actually queried `pigeon_acl` and got a passing result.
pub struct PigeonAccess {
  pigeon_id: String,
  created_at: Option<i64>,
  may_change: bool,
}

/// The header the DO's authorization probe answers with the pigeon's `created_at`, unix
/// seconds, so a gateway route can tell data the pigeon owns from data an earlier pigeon left
/// under the same id.
pub const PIGEON_CREATED_AT_HEADER: &str = "X-Pigeon-Created-At";

/// Set on the same answer when the caller may do more than view the pigeon.
pub const PIGEON_MAY_CHANGE_HEADER: &str = "X-Pigeon-May-Change";

impl PigeonAccess {
  pub fn pigeon_id(&self) -> &str {
    &self.pigeon_id
  }

  /// When the pigeon was created, unix seconds: a Nidd pigeon's id repeats when its IMEI is
  /// deleted and created again, and anything stored under the id before then is not its own.
  /// `None` when the probe did not say, and for the demo allowlist.
  pub fn created_at(&self) -> Option<i64> {
    self.created_at
  }

  /// Whether the caller may change the pigeon's settings and alerts, not only view them.
  pub fn may_change(&self) -> bool {
    self.may_change
  }

  /// Alternate proof source for the public, unauthenticated demo routes
  /// (`GET /demo/pigeons/:id/telemetry/history`, `lib.rs`) -- a demo
  /// visitor has no Kratos session, so `check_pigeon_authz`'s `X-User-Id` +
  /// `pigeon_acl` check can never run. The gateway route's own
  /// `helpers::is_demo_pigeon` allowlist check IS the authorization here;
  /// this constructor just forces that check to happen at a call site the
  /// compiler can verify, instead of trusting a bare `&str`.
  pub fn from_demo_allowlist(pigeon_id: &str) -> Self {
    Self {
      pigeon_id: pigeon_id.to_string(),
      created_at: None,
      may_change: false,
    }
  }
}

/// Runs the DO's bare ACL probe (`/pigeon/authz/check`) for `pigeon_id` and
/// returns proof of a passing check, or the DO's own error response
/// unchanged for the caller to return as-is. Lets
/// `query_telemetry_history_for_pigeon`, which otherwise trusts
/// `pigeon_id` unconditionally, require this type instead of a bare `&str`
/// -- purely a compile-time guard, not a new check.
pub async fn check_pigeon_authz(
  req: Request,
  user_id_str: &str,
  org_roles_json: Option<&str>,
  stub: &worker::ObjectId<'_>,
  pigeon_id: &str,
) -> worker::Result<std::result::Result<PigeonAccess, Response>> {
  let authz_resp =
    proxy_to_pigeon_do(req, user_id_str, org_roles_json, stub, "/authz/check").await?;
  if authz_resp.status_code() >= 400 {
    return Ok(Err(authz_resp));
  }
  let created_at = authz_resp
    .headers()
    .get(PIGEON_CREATED_AT_HEADER)
    .ok()
    .flatten()
    .and_then(|value| value.parse::<i64>().ok());
  let may_change = authz_resp
    .headers()
    .has(PIGEON_MAY_CHANGE_HEADER)
    .unwrap_or(false);
  Ok(Ok(PigeonAccess {
    pigeon_id: pigeon_id.to_string(),
    created_at,
    may_change,
  }))
}

/// GETs `do_path` on each pigeon's Durable Object in parallel as the caller, for the batch
/// routes. A pigeon the caller cannot reach, or whose object fails, is left out and logged: the
/// batch routes answer with what came back and the client treats the difference as unavailable.
pub async fn fan_out_to_pigeons(
  namespace: &worker::ObjectNamespace,
  ids: Vec<String>,
  principal: &Principal,
  holders: &HashMap<String, PigeonHolder>,
  do_path: &str,
) -> Vec<(String, Response)> {
  let mut url = String::with_capacity(16 + do_path.len());
  url.push_str("https://internal");
  url.push_str(do_path);
  let url = url.as_str();

  let tasks = ids.into_iter().map(|id| async move {
    let object_id = match namespace.id_from_string(&id) {
      Ok(object_id) => object_id,
      Err(e) => {
        console_error!("Batch: {id} is not an id in this PIGEONS namespace: {e}");
        return None;
      }
    };
    let stub = match object_id.get_stub() {
      Ok(stub) => stub,
      Err(e) => {
        console_error!("Batch: no stub for {id}: {e}");
        return None;
      }
    };

    let build_req = || {
      let headers = Headers::new();
      headers.append("X-User-Id", &principal.user_id)?;
      let holder = holders.get(&id.to_ascii_lowercase()).copied();
      if let Some(org_json) = principal.header_for(holder) {
        headers.append("X-Org-Roles", &org_json)?;
      }
      let mut do_req_init = RequestInit::default();
      do_req_init.with_headers(headers);
      Request::new_with_init(url, &do_req_init)
    };
    let do_req = match build_req() {
      Ok(do_req) => do_req,
      Err(e) => {
        console_error!("Batch: could not build DO request for {id}: {e}");
        return None;
      }
    };

    match stub.fetch_with_request(do_req).await {
      Ok(resp) if resp.status_code() < 400 => Some((id, resp)),
      Ok(resp) => {
        console_error!("Batch: DO answered {} for {id}", resp.status_code());
        None
      }
      Err(e) => {
        console_error!("Batch: DO fetch failed for {id}: {e}");
        None
      }
    }
  });

  futures::future::join_all(tasks)
    .await
    .into_iter()
    .flatten()
    .collect()
}

/// `org_roles_json` is the caller's org memberships and the pigeon's holder
/// (`Principal::org_roles_header`, `helpers/orgs.rs`), forwarded as the
/// internal `X-Org-Roles` header for the DO's centralized access check
/// (`objects/pigeons.rs::authorize_dashboard`). `None` (device routes)
/// adds no header at all.
pub async fn proxy_to_pigeon_do(
  mut req: Request,
  user_id_str: &str,
  org_roles_json: Option<&str>,
  stub: &worker::ObjectId<'_>,
  do_path: &str,
) -> worker::Result<Response> {
  let stub = stub.get_stub().map_err(|e| {
    console_error!("Failed to get DO stub for pigeon {stub}: {e}");
    worker::Error::RustError("Bad Request".into())
  })?;

  let mut init = RequestInit::default();
  init.with_method(req.method().clone());
  init.headers.set("X-User-Id", user_id_str).map_err(|e| {
    console_error!("Failed to set X-User-Id: {e}");
    worker::Error::RustError("Internal Server Error".into())
  })?;

  if let Some(org_roles) = org_roles_json {
    init.headers.set("X-Org-Roles", org_roles).map_err(|e| {
      console_error!("Failed to set X-Org-Roles: {e}");
      worker::Error::RustError("Internal Server Error".into())
    })?;
  }

  // Device-facing routes carry no Kratos session — their Authorization
  // header is the credential the DO itself verifies (see
  // objects::verify_device_token). Forwarding it unconditionally is
  // harmless for user-authenticated DO routes, which never inspect it.
  if let Ok(Some(auth_header)) = req.headers().get("Authorization") {
    init
      .headers
      .set("Authorization", &auth_header)
      .map_err(|e| {
        console_error!("Failed to set Authorization: {e}");
        worker::Error::RustError("Internal Server Error".into())
      })?;
  }

  // Forward the request body if present
  if req.method() != worker::Method::Get
    && let Ok(body) = req.text().await
  {
    init.body = Some(body.into());
  }

  let do_req = Request::new_with_init(&format!("https://internal/pigeon{do_path}"), &init)
    .map_err(|e| {
      console_error!("Failed to create DO request: {e}");
      worker::Error::RustError("Internal Server Error".into())
    })?;

  stub.fetch_with_request(do_req).await
}

/// Bare internal GET against one pigeon's DO for the CoAP terminator's
/// PSK lookup (`/pigeon/internal/psk`). Deliberately NOT
/// `proxy_to_pigeon_do`: that forwards the caller's `Authorization` header
/// into the DO, which here would smuggle the terminator's service secret a
/// hop further than it needs to travel. No `X-User-Id`, no body -- the
/// gateway route has already authenticated the terminator before calling
/// this (same "gateway fully authorized first" trust argument as
/// `grant_org_acl_via_do` below).
pub async fn psk_lookup_via_do(stub: &worker::ObjectId<'_>) -> worker::Result<Response> {
  let stub = stub.get_stub().map_err(|e| {
    console_error!("Failed to get DO stub for pigeon {stub}: {e}");
    worker::Error::RustError("Bad Request".into())
  })?;

  let init = RequestInit::default();
  let do_req =
    Request::new_with_init("https://internal/pigeon/internal/psk", &init).map_err(|e| {
      console_error!("Failed to create DO request: {e}");
      worker::Error::RustError("Internal Server Error".into())
    })?;

  stub.fetch_with_request(do_req).await
}

/// Hands one NIDD uplink frame to its pigeon's Durable Object (`/pigeon/nidd/uplink`), raw bytes
/// in the binary-safe style of `proxy_binary_to_pigeon_do`. The headers are built here, never
/// copied from the caller: the callback route has already passed its three gates, which is what
/// the DO's trusted-internal path rests on.
pub async fn nidd_uplink_via_do(
  stub: &worker::ObjectId<'_>,
  frame: &[u8],
  request_id: &str,
  paused: bool,
  line: Option<&str>,
) -> worker::Result<Response> {
  use crate::helpers::nidd::{HEADER_INGEST, HEADER_LINE, HEADER_REQUEST_ID};

  let stub = stub.get_stub().map_err(|e| {
    console_error!("Failed to get DO stub for pigeon {stub}: {e}");
    worker::Error::RustError("Bad Request".into())
  })?;

  let mut init = RequestInit::default();
  init.with_method(worker::Method::Post);
  init.headers.set(HEADER_REQUEST_ID, request_id)?;
  init
    .headers
    .set(HEADER_INGEST, if paused { "paused" } else { "open" })?;
  if let Some(line) = line {
    init.headers.set(HEADER_LINE, line)?;
  }
  init.body = Some(js_sys::Uint8Array::from(frame).into());

  let do_req = Request::new_with_init("https://internal/pigeon/nidd/uplink", &init)?;
  stub.fetch_with_request(do_req).await
}

/// Writes an ORG-granted `pigeon_acl` row (`entity_id` = the org id, role
/// `owner` -- each member's effective rights are then derived from their
/// own role in that org, see `objects/pigeons.rs::authorize_dashboard`)
/// into one pigeon's Durable Object via the trusted-internal
/// `/pigeon/acl/grant` route. Dispatched by the flock-transfer route and
/// by pigeon-create inside an org-owned flock, both AFTER the gateway has
/// fully authorized the operation -- DOs are never internet-reachable, so
/// only this Worker can dispatch here.
///
/// NOT best-effort: callers treat a non-2xx here as a hard failure of the
/// primary operation -- the DO's ACL table is the authoritative
/// authorization store, unlike its best-effort Postgres mirror.
pub async fn grant_org_acl_via_do(
  stub: &worker::ObjectId<'_>,
  org_id: &str,
) -> worker::Result<Response> {
  let stub = stub.get_stub().map_err(|e| {
    console_error!("Failed to get DO stub for pigeon {stub}: {e}");
    worker::Error::RustError("Bad Request".into())
  })?;

  let body = serde_json::json!({ "entity_id": org_id, "role": "owner" });

  let mut init = RequestInit::default();
  init.with_method(worker::Method::Post);
  init.body = Some(body.to_string().into());

  let do_req = Request::new_with_init("https://internal/pigeon/acl/grant", &init).map_err(|e| {
    console_error!("Failed to create DO request: {e}");
    worker::Error::RustError("Internal Server Error".into())
  })?;

  stub.fetch_with_request(do_req).await
}

/// Binary-safe counterpart to `proxy_to_pigeon_do`, used only by `POST
/// /device/pigeons/:id/logs`. `proxy_to_pigeon_do` forwards the body via
/// `req.text()`, which is fine for JSON bodies but silently mangles
/// non-UTF-8 bytes -- device dictionary-log chunks are arbitrary binary.
/// Otherwise identical (`Authorization` header forwarding, no `X-User-Id`
/// -- this is a device-facing route, see `is_authorized_device` in
/// `objects/pigeons.rs`).
pub async fn proxy_binary_to_pigeon_do(
  mut req: Request,
  stub: &worker::ObjectId<'_>,
  do_path: &str,
) -> worker::Result<Response> {
  let stub = stub.get_stub().map_err(|e| {
    console_error!("Failed to get DO stub for pigeon {stub}: {e}");
    worker::Error::RustError("Bad Request".into())
  })?;

  let mut init = RequestInit::default();
  init.with_method(req.method().clone());

  if let Ok(Some(auth_header)) = req.headers().get("Authorization") {
    init
      .headers
      .set("Authorization", &auth_header)
      .map_err(|e| {
        console_error!("Failed to set Authorization: {e}");
        worker::Error::RustError("Internal Server Error".into())
      })?;
  }

  if req.method() != worker::Method::Get {
    let bytes = req.bytes().await.map_err(|e| {
      console_error!("Failed to read binary request body: {e}");
      worker::Error::RustError("Bad Request".into())
    })?;
    init.body = Some(js_sys::Uint8Array::from(bytes.as_slice()).into());
  }

  let do_req = Request::new_with_init(&format!("https://internal/pigeon{do_path}"), &init)
    .map_err(|e| {
      console_error!("Failed to create DO request: {e}");
      worker::Error::RustError("Internal Server Error".into())
    })?;

  stub.fetch_with_request(do_req).await
}

/// WebSocket-upgrade counterpart to `proxy_to_pigeon_do`, used only by
/// `GET /device/pigeons/:id/ws`. GET, so no body to forward. No
/// `X-User-Id` -- same device-auth model as the other
/// `/device/pigeons/:id/*` routes; the DO verifies the bearer token itself
/// BEFORE accepting the socket (see
/// `is_authorized_device`/`accept_websocket_device` in
/// `objects/pigeons.rs`). The actual protocol upgrade is driven by the
/// `Response` the DO returns (`Response::from_websocket`, carrying the
/// `webSocket` field), not by which headers reach this internal
/// `Stub::fetch_with_request` dispatch -- but the handshake headers are
/// forwarded anyway, for parity with a real HTTP proxy.
pub async fn proxy_websocket_to_pigeon_do(
  req: Request,
  stub: &worker::ObjectId<'_>,
  do_path: &str,
) -> worker::Result<Response> {
  let stub = stub.get_stub().map_err(|e| {
    console_error!("Failed to get DO stub for pigeon {stub}: {e}");
    worker::Error::RustError("Bad Request".into())
  })?;

  let mut init = RequestInit::default();
  init.with_method(worker::Method::Get);

  for header in [
    "Authorization",
    "Upgrade",
    "Connection",
    "Sec-WebSocket-Key",
    "Sec-WebSocket-Version",
    "Sec-WebSocket-Protocol",
  ] {
    if let Ok(Some(value)) = req.headers().get(header) {
      init.headers.set(header, &value).map_err(|e| {
        console_error!("Failed to forward header {header}: {e}");
        worker::Error::RustError("Internal Server Error".into())
      })?;
    }
  }

  let do_req = Request::new_with_init(&format!("https://internal/pigeon{do_path}"), &init)
    .map_err(|e| {
      console_error!("Failed to create DO request: {e}");
      worker::Error::RustError("Internal Server Error".into())
    })?;

  stub.fetch_with_request(do_req).await
}

/// Lightweight counterpart to `proxy_to_pigeon_do`, used only by the
/// telemetry queue producer path (`POST /device/pigeons/:id/telemetry` in
/// `lib.rs`, when a telemetry queue is bound for this environment) to check
/// a device's bearer token against its owning DO *before* enqueueing
/// anything. Forwards just the `Authorization` header (no body, no
/// `X-User-Id`) to `do_path` and returns the DO's raw response so the
/// caller can inspect its status code.
pub async fn verify_device_via_do(
  auth_header: Option<String>,
  stub: &worker::ObjectId<'_>,
  do_path: &str,
) -> worker::Result<Response> {
  let stub = stub.get_stub().map_err(|e| {
    console_error!("Failed to get DO stub for pigeon {stub}: {e}");
    worker::Error::RustError("Bad Request".into())
  })?;

  let mut init = RequestInit::default();
  init.with_method(worker::Method::Post);
  if let Some(auth) = auth_header {
    init.headers.set("Authorization", &auth).map_err(|e| {
      console_error!("Failed to set Authorization: {e}");
      worker::Error::RustError("Internal Server Error".into())
    })?;
  }

  let do_req = Request::new_with_init(&format!("https://internal/pigeon{do_path}"), &init)
    .map_err(|e| {
      console_error!("Failed to create DO request: {e}");
      worker::Error::RustError("Internal Server Error".into())
    })?;

  stub.fetch_with_request(do_req).await
}

/// Set once this isolate has found `pigeons.board`.
static BOARD_READY: AtomicBool = AtomicBool::new(false);

/// Ensures `pigeons.board` on the Postgres mirror once per isolate, logging it if missing: a
/// migration should already have created it. Every `insert_pigeon_pg_db`/`update_pigeon_pg_db`
/// call writes `board`, so both call this first or the write fails with "column does not exist".
pub async fn ensure_pigeons_board_column(client: &Client) -> worker::Result<()> {
  if BOARD_READY.load(Ordering::Relaxed) {
    return Ok(());
  }
  let missing = missing_schema_objects(client, &[], &[("pigeons", "board")]).await?;
  if missing.is_empty() {
    BOARD_READY.store(true, Ordering::Relaxed);
    return Ok(());
  }
  console_error!(
    "ensure_pigeons_board_column: creating missing {}",
    missing.join(", ")
  );
  client
    .batch_execute("ALTER TABLE pigeons ADD COLUMN IF NOT EXISTS board TEXT;")
    .await
    .map_err(|e| {
      console_error!("ensure_pigeons_board_column failed: {e}");
      worker::Error::RustError("Internal Server Error".into())
    })?;
  BOARD_READY.store(true, Ordering::Relaxed);
  Ok(())
}

/// Set once this isolate has found `pigeons.suspended_at`.
static SUSPENDED_READY: AtomicBool = AtomicBool::new(false);

/// Ensures `pigeons.suspended_at` on the Postgres mirror once per isolate, logging it if missing:
/// a migration should already have created it.
pub async fn ensure_pigeons_suspended_column(client: &Client) -> worker::Result<()> {
  if SUSPENDED_READY.load(Ordering::Relaxed) {
    return Ok(());
  }
  let missing = missing_schema_objects(client, &[], &[("pigeons", "suspended_at")]).await?;
  if missing.is_empty() {
    SUSPENDED_READY.store(true, Ordering::Relaxed);
    return Ok(());
  }
  console_error!(
    "ensure_pigeons_suspended_column: creating missing {}",
    missing.join(", ")
  );
  client
    .batch_execute("ALTER TABLE pigeons ADD COLUMN IF NOT EXISTS suspended_at TIMESTAMPTZ;")
    .await
    .map_err(|e| {
      console_error!("ensure_pigeons_suspended_column failed: {e}");
      worker::Error::RustError("Internal Server Error".into())
    })?;
  SUSPENDED_READY.store(true, Ordering::Relaxed);
  Ok(())
}

/// The connector as the Postgres mirror stores it. A Nidd pigeon's is stored without secrets:
/// its claim key signs every downlink for the device's life and nothing in Postgres reads it.
/// The other variants' credentials are still mirrored as they are.
fn mirrored_connector(connector: &Connector) -> String {
  let mirrored = match connector {
    Connector::Nidd(_) => connector_without_secrets(connector),
    other => other.clone(),
  };
  serde_json::to_string(&mirrored).unwrap_or_else(|_| "{}".to_string())
}

/// Mirrors a newly created pigeon (row, creator's ACL, shadow) into Postgres in one
/// transaction. A Nidd pigeon's id repeats when its IMEI is deleted and created again, and the
/// delete route's cleanup is best-effort, so for one the transaction first deletes whatever an
/// earlier pigeon left under the id; the cascades take its shadow, ACL, history and alerts. That
/// is safe because the DO has just created this pigeon, so no live one holds the id.
///
/// The pigeon's maker is the organization its flock belongs to, read under a lock a transfer of
/// the flock waits for; a repeated insert leaves a recorded maker alone.
///
/// Answers the flock's layer, read by the shadow insert itself: the pigeon row's foreign key
/// holds a key-share lock on the flock until the commit, so a flock write either committed
/// before that read or lists this pigeon among its members.
pub async fn insert_pigeon_pg_db(
  mut client: Client,
  pcr: &PigeonDetail,
) -> worker::Result<Option<FlockLayer>> {
  ensure_pigeons_board_column(&client).await?;
  crate::helpers::flock_config::ensure_flock_config_columns(&client).await?;
  crate::helpers::ensure_flock_firmware_table(&client).await?;

  // Outside the transaction: a failure here must not abort the mirror insert.
  if matches!(pcr.pigeon.connector, Connector::Nidd(_)) {
    delete_pigeon_rule_rows(&client, &pcr.pigeon.id).await;
  }

  let tx = client.transaction().await.map_err(|e| {
    console_error!("Postgres transaction error: {e}");
    worker::Error::RustError("Internal Server Error".into())
  })?;

  let pigeon = &pcr.pigeon;
  let shadow = &pcr.shadow;
  let acl = &pcr.acl;

  if matches!(pigeon.connector, Connector::Nidd(_)) {
    tx.execute_typed(
      "DELETE FROM pigeons WHERE id = $1;",
      &[(&pigeon.id, Type::TEXT)],
    )
    .await
    .map_err(|e| {
      console_error!("Postgres pigeons clean slate error: {e}");
      worker::Error::RustError("Internal Server Error".into())
    })?;
  }

  let connector_json = mirrored_connector(&pigeon.connector);

  tx.execute_typed(
    "INSERT INTO pigeons
       (id, flock_id, serial, name, tags, connector, board, updated_at, created_at, maker_org_id)
     VALUES ($1, $2, $3, $4, $5, $6::jsonb, $7, $8, $9,
       (SELECT org_id FROM flocks WHERE id = $2 FOR SHARE))
     ON CONFLICT (id) DO UPDATE SET
       flock_id = EXCLUDED.flock_id,
       serial = EXCLUDED.serial,
       name = EXCLUDED.name,
       tags = EXCLUDED.tags,
       connector = EXCLUDED.connector,
       board = EXCLUDED.board,
       updated_at = EXCLUDED.updated_at;",
    &[
      (&pigeon.id, Type::TEXT),
      (&pigeon.flock_id, Type::UUID),
      (&pigeon.serial, Type::TEXT),
      (&pigeon.name, Type::TEXT),
      (&pigeon.tags, Type::TEXT),
      (&connector_json, Type::TEXT),
      (&pigeon.board, Type::TEXT),
      (&pigeon.updated_at, Type::TIMESTAMPTZ),
      (&pigeon.created_at, Type::TIMESTAMPTZ),
    ],
  )
  .await
  .map_err(|e| {
    console_error!("Postgres pigeons sync error: {e}");
    worker::Error::RustError("Internal Server Error".into())
  })?;

  tx.execute_typed(
    "INSERT INTO pigeon_acl (id, entity_id, role)
     VALUES ($1, $2, $3)
     ON CONFLICT (id, entity_id) DO UPDATE SET
       role = EXCLUDED.role;",
    &[
      (&pigeon.id, Type::TEXT),
      (&acl.entity_id, Type::UUID),
      (&acl.role, Type::TEXT),
    ],
  )
  .await
  .map_err(|e| {
    console_error!("Postgres pigeon_acl sync error: {e}");
    worker::Error::RustError("Internal Server Error".into())
  })?;

  let rows = tx
    .query_typed(
      "INSERT INTO pigeon_shadow (id, target_version, current_version, target_config, current_config, updated_at)
       VALUES ($1, $2, $3, $4::jsonb, $5::jsonb, $6)
       ON CONFLICT (id) DO UPDATE SET
         target_version = EXCLUDED.target_version,
         current_version = EXCLUDED.current_version,
         target_config = EXCLUDED.target_config,
         current_config = EXCLUDED.current_config,
         updated_at = EXCLUDED.updated_at
       RETURNING
         (SELECT target_config::text FROM flocks WHERE id = $7) AS flock_config,
         (SELECT config_version FROM flocks WHERE id = $7) AS config_version,
         (SELECT ff.board FROM flocks f
            JOIN flock_firmware ff ON COALESCE(ff.org_id, ff.flock_id) = COALESCE(f.org_id, f.id)
          WHERE f.id = $7 AND ff.sha256 = f.target_config #>> '{firmware,sha256}')
           AS firmware_board;",
      &[
        (&pigeon.id, Type::TEXT),
        (&shadow.target_version, Type::INT4),
        (&shadow.current_version, Type::INT4),
        (&shadow.target_config.to_string(), Type::TEXT),
        (&shadow.current_config.to_string(), Type::TEXT),
        (&shadow.updated_at, Type::INT8),
        (&pigeon.flock_id, Type::UUID),
      ],
    )
    .await
    .map_err(|e| {
      console_error!("Postgres pigeon_shadow sync error: {e}");
      worker::Error::RustError("Internal Server Error".into())
    })?;
  let flock_layer = rows.first().and_then(FlockLayer::from_row);

  tx.commit().await.map_err(|e| {
    console_error!("Postgres commit error: {e}");
    worker::Error::RustError("Internal Server Error".into())
  })?;

  Ok(flock_layer)
}

/// Mirrors a pigeon's row into Postgres. `connector` is taken separately
/// rather than from `pigeon` because only the routes that mint credentials
/// hold one worth mirroring -- everything else answers with a
/// secret-stripped pigeon, and passing `None` leaves the column alone
/// instead of blanking the mirror's copy of a live device's PSK. A Nidd
/// connector is mirrored without its secrets (`mirrored_connector`).
pub async fn update_pigeon_pg_db(
  client: &Client,
  pigeon: &Pigeon,
  connector: Option<&Connector>,
) -> worker::Result<()> {
  ensure_pigeons_board_column(client).await?;

  let connector_json = connector.map(mirrored_connector);

  client
    .execute_typed(
      "UPDATE pigeons SET
         flock_id = $2,
         serial = $3,
         name = $4,
         tags = $5,
         connector = COALESCE($6::jsonb, connector),
         board = $7,
         updated_at = $8
       WHERE id = $1;",
      &[
        (&pigeon.id, Type::TEXT),
        (&pigeon.flock_id, Type::UUID),
        (&pigeon.serial, Type::TEXT),
        (&pigeon.name, Type::TEXT),
        (&pigeon.tags, Type::TEXT),
        (&connector_json, Type::TEXT),
        (&pigeon.board, Type::TEXT),
        (&pigeon.updated_at, Type::TIMESTAMPTZ),
      ],
    )
    .await
    .map_err(|e| {
      console_error!("Postgres pigeon update sync error: {e}");
      worker::Error::RustError("Internal Server Error".into())
    })?;

  Ok(())
}

/// Mirrors a pigeon's shadow. The target is taken only from a view not older than the mirror's:
/// a view read before a firmware assign must not take the assign's image back out of the mirror,
/// which a catalog delete or bind checks. The object's `target_version` never goes back.
pub async fn update_shadow_pg_db(
  client: Client,
  pigeon_id: &str,
  shadow: &PigeonShadow,
) -> worker::Result<()> {
  client
    .execute_typed(
      "UPDATE pigeon_shadow SET
         target_config = CASE WHEN target_version > $2 THEN target_config ELSE $4::jsonb END,
         target_version = GREATEST(target_version, $2),
         current_version = $3,
         current_config = $5::jsonb,
         updated_at = $6
       WHERE id = $1;",
      &[
        (&pigeon_id, Type::TEXT),
        (&shadow.target_version, Type::INT4),
        (&shadow.current_version, Type::INT4),
        (&shadow.target_config.to_string(), Type::TEXT),
        (&shadow.current_config.to_string(), Type::TEXT),
        (&shadow.updated_at, Type::INT8),
      ],
    )
    .await
    .map_err(|e| {
      console_error!("Postgres pigeon_shadow update sync error: {e}");
      worker::Error::RustError("Internal Server Error".into())
    })?;

  Ok(())
}

/// Best-effort PG sync for the dedicated `PUT
/// /pigeons/:pigeon_id/telemetry-endpoint` route -- mirrors
/// `update_shadow_pg_db`'s shape (single-column update, called after the
/// DO's own write already succeeded). Calls
/// `ensure_pigeons_telemetry_endpoint_column` first since no environment
/// has a separate migration runner (see `helpers/telemetry.rs`).
pub async fn update_telemetry_endpoint_pg_db(
  client: Client,
  pigeon_id: &str,
  telemetry_endpoint: Option<&TelemetryEndpoint>,
) -> worker::Result<()> {
  ensure_pigeons_telemetry_endpoint_column(&client).await?;

  let endpoint_json = telemetry_endpoint.map(|e| serde_json::to_string(e).unwrap_or_default());

  client
    .execute_typed(
      "UPDATE pigeons SET telemetry_endpoint = $2::jsonb WHERE id = $1;",
      &[(&pigeon_id, Type::TEXT), (&endpoint_json, Type::TEXT)],
    )
    .await
    .map_err(|e| {
      console_error!("Postgres telemetry_endpoint update sync error: {e}");
      worker::Error::RustError("Internal Server Error".into())
    })?;

  Ok(())
}

/// PG write for `PUT /pigeons/:pigeon_id/suspension`, single-column like
/// `update_telemetry_endpoint_pg_db`. Unlike the other mirrors this one is
/// load-bearing: both alert paths (`helpers/alerts.rs`) read the Postgres
/// column, so the route fails the request when this fails instead of
/// logging on. The stamp is the DO's own, read back from its row, rather
/// than a second `now()`. The general update routes never touch this
/// column, so they cannot blank it.
pub async fn update_pigeon_suspension_pg_db(
  client: &Client,
  pigeon_id: &str,
  suspended_at: Option<OffsetDateTime>,
) -> worker::Result<()> {
  ensure_pigeons_suspended_column(client).await?;

  client
    .execute_typed(
      "UPDATE pigeons SET suspended_at = $2 WHERE id = $1;",
      &[(&pigeon_id, Type::TEXT), (&suspended_at, Type::TIMESTAMPTZ)],
    )
    .await
    .map_err(|e| {
      console_error!("Postgres suspended_at update sync error: {e}");
      worker::Error::RustError("Internal Server Error".into())
    })?;

  Ok(())
}

pub async fn upsert_acl_pg_db(
  client: &Client,
  pigeon_id: &str,
  acl: &PigeonAcl,
) -> worker::Result<()> {
  client
    .execute_typed(
      "INSERT INTO pigeon_acl (id, entity_id, role)
       VALUES ($1, $2, $3)
       ON CONFLICT (id, entity_id) DO UPDATE SET
         role = EXCLUDED.role;",
      &[
        (&pigeon_id, Type::TEXT),
        (&acl.entity_id, Type::UUID),
        (&acl.role, Type::TEXT),
      ],
    )
    .await
    .map_err(|e| {
      console_error!("Postgres pigeon_acl upsert sync error: {e}");
      worker::Error::RustError("Internal Server Error".into())
    })?;

  Ok(())
}

/// Best-effort removal of a pigeon's stored log dictionary from R2; a failure is logged. What
/// keeps a leftover from being served is the dictionary route's `created_at` check, since a Nidd
/// pigeon's id repeats and the ACL alone no longer makes the object unreachable.
pub async fn delete_log_dictionary(env: &worker::Env, pigeon_id: &str) {
  match env.bucket("FIRMWARE_BUCKET") {
    Ok(bucket) => {
      let mut object_key = String::with_capacity(22 + pigeon_id.len());
      object_key.push_str("log-dictionaries/");
      object_key.push_str(pigeon_id);
      object_key.push_str(".json");
      if bucket.delete(&object_key).await.is_err() {
        console_error!("R2 log dictionary cleanup failed for {object_key}");
      }
    }
    Err(e) => console_error!("Cleanup skipped: FIRMWARE_BUCKET bind failed: {e}"),
  }
}

pub async fn delete_pigeon_pg_db(client: Client, pigeon_id: &str) -> worker::Result<()> {
  // CASCADE on the PG tables handles pigeon_acl and pigeon_shadow
  client
    .execute_typed(
      "DELETE FROM pigeons WHERE id = $1;",
      &[(&pigeon_id, Type::TEXT)],
    )
    .await
    .map_err(|e| {
      console_error!("Postgres pigeon delete sync error: {e}");
      worker::Error::RustError("Internal Server Error".into())
    })?;
  delete_pigeon_rule_rows(&client, pigeon_id).await;

  Ok(())
}

/// Internal response header a pigeon's object sets on a device contact that is due a Postgres
/// stamp, valued `<unix secs> <pigeon id>`. The gateway's `main` turns it into the write after
/// the response and strips it, so it never reaches a device, a terminator or ThingSpace.
pub const SEEN_HEADER: &str = "X-Pigeon-Seen";

/// Whether a contact at `now` is due a stamp after the last one at `prev`, at most once per
/// `LAST_SEEN_STAMP_SECS`, which bounds a chatty device to one Postgres write a minute. A clock
/// that steps back waits until it passes the stored stamp, so the stamp never moves backwards.
pub fn seen_stamp_due(prev: Option<i64>, now: i64) -> bool {
  prev.is_none_or(|prev| now >= prev + LAST_SEEN_STAMP_SECS)
}

/// The `SEEN_HEADER` value for a stamp, which `parse_seen_header` reads back.
pub fn seen_header_value(pigeon_id: &str, at: i64) -> String {
  let secs = at.to_string();
  let mut value = String::with_capacity(secs.len() + 1 + pigeon_id.len());
  value.push_str(&secs);
  value.push(' ');
  value.push_str(pigeon_id);
  value
}

/// The pigeon id and unix seconds in a `SEEN_HEADER` value; `None` for anything else.
pub fn parse_seen_header(value: &str) -> Option<(&str, i64)> {
  let (secs, pigeon_id) = value.split_once(' ')?;
  let at = secs.parse::<i64>().ok().filter(|at| *at > 0)?;
  let well_formed = !pigeon_id.is_empty() && pigeon_id.bytes().all(|b| b.is_ascii_alphanumeric());
  well_formed.then_some((pigeon_id, at))
}

/// The `SEEN_HEADER` a pigeon's object answered with, for a route that answers the device with a
/// response of its own rather than the object's.
pub fn seen_of(response: &Response) -> Option<String> {
  response.headers().get(SEEN_HEADER).ok().flatten()
}

/// Sets a carried `SEEN_HEADER` (see `seen_of`) on a route's own response headers.
pub fn set_seen(headers: &Headers, seen: Option<&str>) {
  if let Some(value) = seen
    && let Err(e) = headers.set(SEEN_HEADER, value)
  {
    console_error!("Failed to carry the device contact stamp: {e}");
  }
}

/// Mirrors a pigeon's last device contact into `pigeons.last_seen_at`, which the DeviceState
/// alert sweep reads. The pigeon's object already decided the stamp was due, so this runs at
/// most once a minute per pigeon. Monotonic, so a late `waitUntil` or a queue retry never moves
/// it back. Best-effort and logged, like every Postgres mirror.
pub async fn stamp_last_seen(env: &Env, pigeon_id: &str, at: i64) {
  let Ok(at) = OffsetDateTime::from_unix_timestamp(at) else {
    return;
  };
  let client = match crate::helpers::get_db_client(env).await {
    Ok(client) => client,
    Err(e) => {
      console_error!("Last-seen stamp skipped for '{pigeon_id}': {e}");
      return;
    }
  };
  if let Err(e) = client
    .execute_typed(
      "UPDATE pigeons SET last_seen_at = $2
       WHERE id = $1 AND (last_seen_at IS NULL OR last_seen_at < $2);",
      &[(&pigeon_id, Type::TEXT), (&at, Type::TIMESTAMPTZ)],
    )
    .await
  {
    console_error!("Last-seen stamp failed for '{pigeon_id}': {e}");
  }
}

#[cfg(test)]
mod seen_tests {
  use super::{LAST_SEEN_STAMP_SECS, parse_seen_header, seen_header_value, seen_stamp_due};

  #[test]
  fn seen_stamp_is_due_first_then_once_a_minute() {
    assert!(seen_stamp_due(None, 1_000));
    assert!(!seen_stamp_due(
      Some(1_000),
      1_000 + LAST_SEEN_STAMP_SECS - 1
    ));
    assert!(seen_stamp_due(Some(1_000), 1_000 + LAST_SEEN_STAMP_SECS));
    assert!(!seen_stamp_due(Some(1_000), 900));
  }

  #[test]
  fn seen_header_round_trips_and_garbage_is_ignored() {
    let id = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let value = seen_header_value(id, 1_760_000_000);
    assert_eq!(value.len(), value.capacity());
    assert_eq!(parse_seen_header(&value), Some((id, 1_760_000_000)));
    for garbage in [
      "",
      "1760000000",
      "x abc",
      "0 abc",
      "-5 abc",
      "1760000000 ",
      "1 a b",
      "1 a\r\nX",
    ] {
      assert_eq!(parse_seen_header(garbage), None, "{garbage:?}");
    }
  }
}

#[cfg(test)]
mod tests {
  use super::connector_without_secrets;
  use capsules::{CoapConfig, Connector, NiddConfig};

  #[test]
  fn a_nidd_connector_keeps_its_binding_and_loses_its_secrets() {
    let stripped = connector_without_secrets(&Connector::Nidd(NiddConfig {
      endpoint: "nidd://VZWSCEF".to_string(),
      token: "token".to_string(),
      imei: "490154203237518".to_string(),
      claim_key: Some("00112233445566778899aabbccddeeff".to_string()),
    }));
    assert_eq!(
      stripped,
      Connector::Nidd(NiddConfig {
        endpoint: "nidd://VZWSCEF".to_string(),
        token: String::new(),
        imei: "490154203237518".to_string(),
        claim_key: None,
      })
    );
  }

  #[test]
  fn a_psk_connector_keeps_its_identity_and_loses_its_secret() {
    let stripped = connector_without_secrets(&Connector::Coap(CoapConfig {
      endpoint: "coaps://coap.pidgeiot.com/device/pigeons/abc".to_string(),
      token: "token".to_string(),
      tls_psk_identity: Some("abc".to_string()),
      tls_psk_secret: Some("secret".to_string()),
    }));
    assert_eq!(stripped.token(), "");
    assert_eq!(stripped.psk(), None);
    let Connector::Coap(coap) = stripped else {
      panic!("variant changed");
    };
    assert_eq!(coap.tls_psk_identity.as_deref(), Some("abc"));
  }
}
