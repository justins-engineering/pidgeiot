//! The gateway and queue halves of flock-level config (`capsules::flock_config` holds the merge):
//! the Postgres layer on the `flocks` row, the checks a flock write runs against its members, the
//! fan-out of one apply message per member, and the decision each pigeon's Durable Object makes
//! when one arrives.

use std::sync::atomic::{AtomicBool, Ordering};

use capsules::{
  FLOCK_FIRMWARE_SKIPPED, FirmwareTarget, FlockConfig, JsonString, NIDD_MAX_TARGET_CONFIG_BYTES,
  PigeonShadow, effective_text, firmware_from_flock, flock_firmware_fits, parse_layer,
};
use serde_json::{Map, Value};
use tokio_postgres::{Client, types::Type};
use uuid::Uuid;
use worker::{Env, Error, Result, console_error};

use crate::helpers::missing_schema_objects;
use crate::helpers::rules::FIELD_PIGEONS;

/// The fan-out queue's binding. A queue of its own, so a large flock's fan-out never sits in
/// front of live telemetry.
pub const FLOCK_CONFIG_QUEUE: &str = "FLOCK_CONFIG_QUEUE";

/// Every environment's flock-config queue name starts with this; the one queue handler routes on
/// it.
pub const FLOCK_CONFIG_QUEUE_PREFIX: &str = "pidgeiot-flock-config";

/// Messages per `sendBatch` call, and the bytes one call may carry, kept under Cloudflare's
/// published 100 messages and 256 KB per batch.
const SEND_BATCH_MESSAGES: usize = 100;
const SEND_BATCH_BYTES: usize = 200 * 1024;

/// Added to each message's measured length, for whatever the queue counts beyond its body.
const MESSAGE_MARGIN_BYTES: usize = 128;

/// One member's apply, both the queue message and the body of the pigeon object's internal
/// `/pigeon/shadow/flock` route; the move route sends it to `/pigeon/flock/update` too.
///
/// Every field is a string or an integer: `Queue::send` serializes through serde-wasm-bindgen,
/// which turns a Rust map into a JS `Map` that the queue then stringifies as `{}`.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub struct FlockConfigApply {
  pub pigeon_id: String,
  pub flock_id: String,
  pub flock_version: i32,
  /// The flock layer as stored.
  pub config_json: String,
  /// The board of the image the layer's `firmware` names, when it names one.
  #[serde(default)]
  pub firmware_board: Option<String>,
  /// Keys to delete from this pigeon's layer, a JSON array; `None` for none.
  #[serde(default)]
  pub adopt_json: Option<String>,
}

/// What a pigeon's object did with an apply, for the consumer: it mirrors `shadow` when one is
/// answered and acks every outcome, since none of them changes on a retry.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub struct FlockApplyAnswer {
  pub outcome: String,
  #[serde(default)]
  pub shadow: Option<PigeonShadow>,
  pub flock_version: i32,
}

/// The pigeon object's answer to a move: the pigeon, and the shadow the gateway mirrors.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct FlockMoveAnswer {
  pub pigeon: capsules::Pigeon,
  pub shadow: capsules::PigeonShadowView,
}

/// Whether `pigeon_id` is one of the production signs' pigeons, whose config is only ever set by
/// hand: a flock write over one is refused and an apply to one is dropped.
pub fn is_field_pigeon(pigeon_id: &str) -> bool {
  FIELD_PIGEONS.contains(&pigeon_id)
}

/// One member as a flock write checks it. `variant` is the connector's tag alone.
#[derive(serde::Deserialize, Debug, Clone, PartialEq)]
pub struct FlockMember {
  pub id: String,
  #[serde(default)]
  pub board: Option<String>,
  #[serde(default)]
  pub variant: Option<String>,
}

/// The checks a flock write runs against its members, as `(status, message)`: no field pigeon,
/// the NIDD floor when any member is a Nidd pigeon, and for a layer naming firmware
/// (`image_board` is `Some`, holding `None` for an untagged image or no catalog row) a tagged
/// image bound to no pigeon (`image_bound`), since a layer reaches every member, now and later. A
/// member of another board skips the image ([`decide_apply`]).
pub fn check_flock_write(
  members: &[FlockMember],
  layer_bytes: usize,
  image_board: Option<Option<&str>>,
  image_bound: bool,
) -> std::result::Result<(), (u16, &'static str)> {
  if members.iter().any(|member| is_field_pigeon(&member.id)) {
    return Err((
      409,
      "Conflict: this flock holds a production sign whose config is only set by hand",
    ));
  }
  let has_nidd = members
    .iter()
    .any(|member| member.variant.as_deref() == Some("Nidd"));
  if has_nidd && layer_bytes > NIDD_MAX_TARGET_CONFIG_BYTES {
    return Err((
      413,
      "Payload Too Large: a flock holding a NIDD pigeon takes a target_config of at most 1319 bytes",
    ));
  }
  if let Some(image_board) = image_board {
    if image_board.is_none() {
      return Err((
        400,
        "Bad Request: flock firmware needs an image in this flock's catalog that is tagged with a \
         board",
      ));
    }
    if image_bound {
      return Err((
        409,
        "Conflict: a flock's config cannot name an image built for one pigeon; give it to that \
         pigeon in its own config",
      ));
    }
  }
  Ok(())
}

/// The `sha256` a layer's `firmware` names, `Ok(None)` for no firmware, `Err` for a malformed one.
pub fn layer_firmware_sha(layer: &Map<String, Value>) -> std::result::Result<Option<String>, ()> {
  match layer.get("firmware") {
    None => Ok(None),
    Some(value) => serde_json::from_value::<FirmwareTarget>(value.clone())
      .map(|target| Some(target.sha256))
      .map_err(|_| ()),
  }
}

/// One apply per member, all carrying the same layer.
pub fn apply_messages(
  flock_id: &Uuid,
  flock_version: i32,
  config_json: &str,
  firmware_board: Option<&str>,
  adopt: &[String],
  member_ids: &[String],
) -> Vec<FlockConfigApply> {
  let flock_id = flock_id.to_string();
  let adopt_json = (!adopt.is_empty()).then(|| Value::from(adopt.to_vec()).to_string());
  member_ids
    .iter()
    .map(|pigeon_id| FlockConfigApply {
      pigeon_id: pigeon_id.clone(),
      flock_id: flock_id.clone(),
      flock_version,
      config_json: config_json.to_string(),
      firmware_board: firmware_board.map(str::to_string),
      adopt_json: adopt_json.clone(),
    })
    .collect()
}

/// How many messages of `message_bytes` go in one `sendBatch` call.
pub fn send_batch_size(message_bytes: usize) -> usize {
  (SEND_BATCH_BYTES / message_bytes.max(1)).clamp(1, SEND_BATCH_MESSAGES)
}

/// The longest of `applies` as the queue carries it, JSON with the layer and the adopt list
/// escaped as strings, plus a margin. Every message of one write differs only in its pigeon id,
/// so one is serialized and the longest id swapped in.
pub fn apply_message_bytes(applies: &[FlockConfigApply]) -> usize {
  let Some(first) = applies.first() else {
    return 0;
  };
  let Ok(text) = serde_json::to_string(first) else {
    return SEND_BATCH_BYTES;
  };
  let longest_id = applies.iter().map(|a| a.pigeon_id.len()).max().unwrap_or(0);
  text.len() - first.pigeon_id.len() + longest_id + MESSAGE_MARGIN_BYTES
}

/// Enqueues `applies` in as few `sendBatch` calls as the limits allow. An error means some may
/// not have been sent; a second write of the same layer re-sends them all.
pub async fn enqueue_flock_applies(env: &Env, applies: Vec<FlockConfigApply>) -> Result<()> {
  if applies.is_empty() {
    return Ok(());
  }
  let queue = env.queue(FLOCK_CONFIG_QUEUE)?;
  let size = send_batch_size(apply_message_bytes(&applies));
  let mut applies = applies.into_iter().peekable();
  while applies.peek().is_some() {
    let batch: Vec<FlockConfigApply> = applies.by_ref().take(size).collect();
    queue.send_batch(batch).await?;
  }
  Ok(())
}

/// What a pigeon's object makes of one apply, decided from what it holds.
pub struct ApplyInput<'a> {
  pub pigeon_id: &'a str,
  /// The message names this pigeon's flock, or the apply is a move into it.
  pub flock_matches: bool,
  /// The message's version is newer than the one stored, or the apply is a move.
  pub newer: bool,
  pub flock_layer: &'a Map<String, Value>,
  /// The stored pigeon layer; `None` when it is not a JSON object.
  pub pigeon_layer: Option<Map<String, Value>>,
  pub adopt: &'a [String],
  pub pigeon_board: Option<&'a str>,
  pub firmware_board: Option<&'a str>,
  /// For a Nidd pigeon, the largest `target_config` a write that moves its version may carry.
  pub nidd_cap: Option<usize>,
  pub current_target: &'a str,
}

/// What [`decide_apply`] tells the pigeon's object to do.
#[derive(Debug, PartialEq)]
pub enum ApplyDecision {
  /// Nothing to do and nothing recorded: a field pigeon, or a stale or repeated message.
  Drop(&'static str),
  /// The layer cannot apply here; the reason is recorded and the old layer kept.
  Refuse(&'static str),
  /// Take the layer: store `flock_layer` (less an image this pigeon cannot take) and
  /// `pigeon_layer` (less any adopted keys) and, when `changed`, write `effective` as the
  /// shadow's `target_config`. `skipped` is recorded when the flock's image was left out.
  Apply {
    flock_layer: Map<String, Value>,
    skipped: Option<&'static str>,
    pigeon_layer: Map<String, Value>,
    effective: String,
    changed: bool,
  },
}

/// Recorded as `flock_apply_error` when this pigeon's own layer is not a JSON object.
pub const REFUSED_NOT_AN_OBJECT: &str = "this pigeon's own config is not a JSON object";
/// Recorded when a Nidd pigeon's merged config would not fit one `SHADOW` frame.
pub const REFUSED_NIDD_CAP: &str = "the merged config is too large for one NIDD downlink frame";

/// Decides one apply. An image for another board than this pigeon's is left out of the layer it
/// stores, and said to be, also while its own `firmware` overrides it: dropping that key later
/// does not bring the image in. An image already in its target is not checked again.
pub fn decide_apply(input: ApplyInput<'_>) -> ApplyDecision {
  if is_field_pigeon(input.pigeon_id) {
    return ApplyDecision::Drop("field");
  }
  if !input.flock_matches || !input.newer {
    return ApplyDecision::Drop("stale");
  }
  let Some(mut pigeon_layer) = input.pigeon_layer else {
    return ApplyDecision::Refuse(REFUSED_NOT_AN_OBJECT);
  };
  for key in input.adopt {
    pigeon_layer.remove(key);
  }
  let mut flock_layer = input.flock_layer.clone();
  let mut skipped = None;
  if !flock_firmware_fits(input.firmware_board, input.pigeon_board)
    && !targets_flock_image(input.current_target, input.flock_layer)
  {
    skipped = flock_layer
      .remove("firmware")
      .filter(|image| !image.is_null())
      .map(|_| FLOCK_FIRMWARE_SKIPPED);
  }
  let effective = effective_text(&flock_layer, &pigeon_layer);
  let changed = effective != input.current_target;
  if changed && input.nidd_cap.is_some_and(|cap| effective.len() > cap) {
    return ApplyDecision::Refuse(REFUSED_NIDD_CAP);
  }
  ApplyDecision::Apply {
    flock_layer,
    skipped,
    pigeon_layer,
    effective,
    changed,
  }
}

/// Whether `current_target` already names the image `flock_layer` does, or neither names one.
pub fn targets_flock_image(current_target: &str, flock_layer: &Map<String, Value>) -> bool {
  parse_layer(current_target)
    .is_some_and(|target| target.get("firmware") == flock_layer.get("firmware"))
}

/// The flock's image, when writing `pigeon_layer` would put it in the target and it is not there
/// now: the write drops the pigeon's own image or its opt-out. Only then is it checked against
/// the pigeon again.
pub fn returning_flock_image<'a>(
  current_target: &str,
  flock_layer: &'a Map<String, Value>,
  pigeon_layer: &Map<String, Value>,
) -> Option<&'a Value> {
  if !firmware_from_flock(flock_layer, pigeon_layer)
    || targets_flock_image(current_target, flock_layer)
  {
    return None;
  }
  flock_layer.get("firmware")
}

/// Set once this isolate has found the flock-config columns.
static FLOCK_CONFIG_READY: AtomicBool = AtomicBool::new(false);

/// Ensures `flocks.target_config`, `flocks.config_version` and `pigeon_shadow.flock_version`
/// once per isolate, logging them if missing: `infra/migrations/2026-11-06-flock-config.sql`
/// should already have created them.
pub async fn ensure_flock_config_columns(client: &Client) -> Result<()> {
  if FLOCK_CONFIG_READY.load(Ordering::Relaxed) {
    return Ok(());
  }
  let missing = missing_schema_objects(
    client,
    &[],
    &[
      ("flocks", "target_config"),
      ("flocks", "config_version"),
      ("pigeon_shadow", "flock_version"),
    ],
  )
  .await?;
  if missing.is_empty() {
    FLOCK_CONFIG_READY.store(true, Ordering::Relaxed);
    return Ok(());
  }
  console_error!(
    "ensure_flock_config_columns: creating missing {}",
    missing.join(", ")
  );
  client
    .batch_execute(
      "ALTER TABLE flocks ADD COLUMN IF NOT EXISTS target_config JSONB NOT NULL DEFAULT '{}';
       ALTER TABLE flocks ADD COLUMN IF NOT EXISTS config_version INTEGER NOT NULL DEFAULT 0;
       ALTER TABLE pigeon_shadow ADD COLUMN IF NOT EXISTS flock_version INTEGER NOT NULL DEFAULT 0;",
    )
    .await
    .map_err(|e| {
      console_error!("ensure_flock_config_columns failed: {e}");
      Error::RustError("Internal Server Error".into())
    })?;
  FLOCK_CONFIG_READY.store(true, Ordering::Relaxed);
  Ok(())
}

fn db_error(context: &str, e: tokio_postgres::Error) -> Error {
  console_error!("{context}: {e}");
  Error::RustError("Internal Server Error".into())
}

/// A flock's layer with its member counts, `None` for an unknown flock. A plain read, so the
/// counts may be served from Hyperdrive's cache for about a minute.
pub async fn read_flock_config(client: &Client, flock_id: &Uuid) -> Result<Option<FlockConfig>> {
  ensure_flock_config_columns(client).await?;
  let rows = client
    .query_typed(
      "SELECT f.target_config::text AS target_config, f.config_version,
         count(p.id) AS members,
         count(p.id) FILTER (WHERE s.flock_version = f.config_version) AS members_on_version
       FROM flocks f
       LEFT JOIN pigeons p ON p.flock_id = f.id
       LEFT JOIN pigeon_shadow s ON s.id = p.id
       WHERE f.id = $1
       GROUP BY f.id;",
      &[(flock_id, Type::UUID)],
    )
    .await
    .map_err(|e| db_error("Flock config read error", e))?;
  let Some(row) = rows.into_iter().next() else {
    return Ok(None);
  };
  let text: String = row.get("target_config");
  Ok(Some(FlockConfig {
    flock_id: *flock_id,
    target_config: JsonString::new(text).map_err(|e| Error::RustError(e.to_string()))?,
    config_version: row.get("config_version"),
    members: row.get("members"),
    members_on_version: row.get("members_on_version"),
    queued: None,
    other_board: None,
  }))
}

/// What a flock write stored, and the members it found under the flock's row lock.
pub struct FlockWrite {
  /// The layer as Postgres renders it, the one text every member takes: a create or a move reads
  /// this same rendering, so a member never differs by how it joined.
  pub config_json: String,
  pub config_version: i32,
  pub members: Vec<FlockMember>,
  /// The board of the image the layer's `firmware` names, when it names a tagged one.
  pub image_board: Option<String>,
}

/// The refusal of a write edited from a version other than the stored one.
pub const STALE_VERSION: (u16, &str) = (
  409,
  "Conflict: this flock's config changed since it was read; wait a minute, reload and edit it again",
);

/// Writes a flock layer after `check` passes against the members, in one transaction:
/// the flock row is locked first, which waits out any pigeon create or move into the flock (both
/// take a key-share lock on it through their foreign key), so every member is listed and none
/// joins unlisted before the commit. A layer naming an image takes that image's catalog lock
/// before the flock row, the order every catalog write keeps: an upload holds the catalog lock and
/// then key-shares the flock row, so the other order could deadlock. The member list, the image's
/// board and whether it is bound come back from the write statement itself, never from a cached
/// read, and the statement writes only over `expected_version`, which a cached read cannot fake.
/// `Ok(Err(..))` is a refusal, nothing written; `Ok(Ok(None))` an unknown flock.
pub async fn write_flock_config<F>(
  client: &mut Client,
  flock_id: &Uuid,
  config_json: &str,
  expected_version: i32,
  firmware_sha: Option<&str>,
  check: F,
) -> Result<std::result::Result<Option<FlockWrite>, (u16, &'static str)>>
where
  F: FnOnce(
    &[FlockMember],
    Option<Option<&str>>,
    bool,
  ) -> std::result::Result<(), (u16, &'static str)>,
{
  ensure_flock_config_columns(client).await?;
  crate::helpers::ensure_flock_firmware_table(client).await?;

  let tx = crate::helpers::begin_catalog(client).await?;
  let outcome = async {
    if let Some(key) = firmware_sha.and_then(crate::helpers::catalog_lock_key)
      && !crate::helpers::lock_catalog_image(&tx, key).await?
    {
      return Ok(Err(crate::helpers::IMAGE_BUSY));
    }

    let locked = tx
      .query_typed(
        "SELECT id FROM flocks WHERE id = $1 FOR UPDATE;",
        &[(flock_id, Type::UUID)],
      )
      .await
      .map_err(|e| db_error("Flock config lock error", e))?;
    if locked.is_empty() {
      return Ok(Ok(None));
    }

    let rows = tx
      .query_typed(
        "UPDATE flocks SET target_config = $2::jsonb, config_version = config_version + 1
         WHERE id = $1 AND config_version = $4
         RETURNING target_config::text AS target_config, config_version,
           (SELECT COALESCE(json_agg(json_build_object(
               'id', p.id,
               'board', p.board,
               'variant', (SELECT k FROM jsonb_object_keys(p.connector) AS k LIMIT 1)
             )), '[]')::text
            FROM pigeons p WHERE p.flock_id = $1) AS members,
           (SELECT ff.board FROM flock_firmware ff WHERE ff.sha256 = $3
              AND COALESCE(ff.org_id, ff.flock_id) = COALESCE(flocks.org_id, flocks.id))
             AS image_board,
           (SELECT ff.bound_pigeon_id IS NOT NULL FROM flock_firmware ff WHERE ff.sha256 = $3
              AND COALESCE(ff.org_id, ff.flock_id) = COALESCE(flocks.org_id, flocks.id))
             AS image_bound;",
        &[
          (flock_id, Type::UUID),
          (&config_json, Type::TEXT),
          (&firmware_sha, Type::TEXT),
          (&expected_version, Type::INT4),
        ],
      )
      .await
      .map_err(|e| db_error("Flock config write error", e))?;

    let Some(row) = rows.into_iter().next() else {
      return Ok(Err(STALE_VERSION));
    };
    let members_text: String = row.get("members");
    let members: Vec<FlockMember> =
      serde_json::from_str(&members_text).map_err(|e| Error::RustError(e.to_string()))?;
    let image_board: Option<String> = row.get("image_board");
    // No row reads NULL, which the board rule already refuses.
    let image_bound: Option<bool> = row.get("image_bound");

    if let Err(refused) = check(
      &members,
      firmware_sha.map(|_| image_board.as_deref()),
      image_bound.unwrap_or(false),
    ) {
      return Ok(Err(refused));
    }

    Ok::<_, Error>(Ok(Some(FlockWrite {
      config_json: row.get("target_config"),
      config_version: row.get("config_version"),
      members,
      image_board,
    })))
  }
  .await;
  crate::helpers::end_catalog(tx, outcome).await
}

/// A flock's layer as a create, a move or a mirror reads it, with the board of the image its
/// `firmware` names (`None` for none or an untagged image). One statement reads both, so the
/// board always belongs to this layer, however stale a cached read of it is.
#[derive(Debug, Clone, PartialEq)]
pub struct FlockLayer {
  pub config_json: String,
  pub version: i32,
  pub firmware_board: Option<String>,
}

impl FlockLayer {
  /// From a row carrying `flock_config`, `config_version` and `firmware_board`; `None` when the
  /// flock is gone.
  pub fn from_row(row: &tokio_postgres::Row) -> Option<Self> {
    let config: Option<String> = row.get("flock_config");
    let version: Option<i32> = row.get("config_version");
    config.zip(version).map(|(config_json, version)| Self {
      config_json,
      version,
      firmware_board: row.get("firmware_board"),
    })
  }
}

/// A flock's layer, `None` for an unknown flock. A plain read: a caller that must not act on a
/// stale one checks again with [`mirror_flock_apply_pg_db`]'s answer.
pub async fn read_flock_layer(client: &Client, flock_id: &Uuid) -> Result<Option<FlockLayer>> {
  ensure_flock_config_columns(client).await?;
  crate::helpers::ensure_flock_firmware_table(client).await?;
  let rows = client
    .query_typed(
      "SELECT f.target_config::text AS flock_config, f.config_version,
         (SELECT ff.board FROM flock_firmware ff
          WHERE COALESCE(ff.org_id, ff.flock_id) = COALESCE(f.org_id, f.id)
            AND ff.sha256 = f.target_config #>> '{firmware,sha256}')
           AS firmware_board
       FROM flocks f WHERE f.id = $1;",
      &[(flock_id, Type::UUID)],
    )
    .await
    .map_err(|e| db_error("Flock layer read error", e))?;
  Ok(rows.first().and_then(FlockLayer::from_row))
}

/// The sha256 of the image a stored flock layer's `firmware` names, `None` for none.
pub fn layer_image(config_json: &str) -> Option<String> {
  let layer: Value = serde_json::from_str(config_json).ok()?;
  Some(layer.get("firmware")?.get("sha256")?.as_str()?.to_string())
}

/// Whether a member may take a flock layer naming an image whose row in the flock's catalog is
/// `row` (`None` for no row, else its binding): the row is there, unbound or bound to it.
pub fn layer_image_held(row: Option<Option<&str>>, pigeon_id: &str) -> bool {
  row.is_some_and(|bound| bound.is_none_or(|bound| bound == pigeon_id))
}

/// Starts a member's apply of a flock layer naming image `sha256` under the image's catalog
/// lock, as a shadow PUT naming one does. `None` when the flock's catalog no longer holds the
/// image for this member ([`layer_image_held`]): a delete or bind refuses while the flock's
/// current layer names the image, so this is a layer the flock has moved past, and the caller
/// drops it for the newer apply that follows. Otherwise the caller applies, mirrors the answer
/// inside the returned transaction and commits, so a delete or bind waiting on the lock sees
/// the member's target. `Err` includes a lock wait past [`crate::helpers::begin_catalog`]'s
/// timeout, which the caller retries.
pub async fn hold_flock_apply<'c>(
  client: &'c mut Client,
  flock_id: &Uuid,
  pigeon_id: &str,
  sha256: &str,
) -> Result<Option<tokio_postgres::Transaction<'c>>> {
  let Some(key) = crate::helpers::catalog_lock_key(sha256) else {
    return Ok(None);
  };
  let tx = crate::helpers::begin_catalog(client).await?;
  let held = async {
    if !crate::helpers::lock_catalog_image(&tx, key).await? {
      return Err(Error::RustError(
        "the image's catalog lock timed out".into(),
      ));
    }
    let rows = tx
      .query_typed(
        "SELECT bound_pigeon_id, now() AS read_at
         FROM flock_firmware
         WHERE sha256 = $2 AND COALESCE(org_id, flock_id) =
           (SELECT COALESCE(f.org_id, f.id) FROM flocks f WHERE f.id = $1);",
        &[(flock_id, Type::UUID), (&sha256, Type::TEXT)],
      )
      .await
      .map_err(|e| db_error("Flock apply image read error", e))?;
    let row = rows
      .first()
      .map(|row| row.get::<_, Option<String>>("bound_pigeon_id"));
    Ok::<_, Error>(layer_image_held(
      row.as_ref().map(Option::as_deref),
      pigeon_id,
    ))
  }
  .await;
  match held {
    Ok(true) => Ok(Some(tx)),
    Ok(false) => {
      crate::helpers::abandon(tx).await;
      Ok(None)
    }
    Err(e) => {
      crate::helpers::abandon(tx).await;
      Err(e)
    }
  }
}

/// Mirrors a pigeon's shadow and the flock version it took, and answers the layer its flock
/// holds now. A write, so the answer is never a cached one: a move compares it with the version
/// it installed, which closes the window a flock write could otherwise slip through. The target
/// and the flock version are taken only from a view not older than the mirror's, as
/// [`crate::helpers::update_shadow_pg_db`] takes them.
pub async fn mirror_flock_apply_pg_db(
  client: &Client,
  pigeon_id: &str,
  flock_id: &Uuid,
  shadow: &PigeonShadow,
  flock_version: i32,
) -> Result<Option<FlockLayer>> {
  ensure_flock_config_columns(client).await?;
  crate::helpers::ensure_flock_firmware_table(client).await?;
  let rows = client
    .query_typed(
      "UPDATE pigeon_shadow SET
         target_config = CASE WHEN target_version > $2 THEN target_config ELSE $4::jsonb END,
         flock_version = CASE WHEN target_version > $2 THEN flock_version ELSE $7 END,
         target_version = GREATEST(target_version, $2),
         current_version = $3,
         current_config = $5::jsonb,
         updated_at = $6
       WHERE id = $1
       RETURNING
         (SELECT target_config::text FROM flocks WHERE id = $8) AS flock_config,
         (SELECT config_version FROM flocks WHERE id = $8) AS config_version,
         (SELECT ff.board FROM flocks f
            JOIN flock_firmware ff ON COALESCE(ff.org_id, ff.flock_id) = COALESCE(f.org_id, f.id)
          WHERE f.id = $8 AND ff.sha256 = f.target_config #>> '{firmware,sha256}')
           AS firmware_board;",
      &[
        (&pigeon_id, Type::TEXT),
        (&shadow.target_version, Type::INT4),
        (&shadow.current_version, Type::INT4),
        (&shadow.target_config.to_string(), Type::TEXT),
        (&shadow.current_config.to_string(), Type::TEXT),
        (&shadow.updated_at, Type::INT8),
        (&flock_version, Type::INT4),
        (flock_id, Type::UUID),
      ],
    )
    .await
    .map_err(|e| db_error("Postgres flock apply mirror error", e))?;
  Ok(rows.first().and_then(FlockLayer::from_row))
}

#[cfg(test)]
mod tests {
  use super::*;
  use serde_json::json;

  const FIELD: &str = "fa8a80551f1818392b2929f8dc4cf0efb05155e7b7316692ce944eae6ce7a33f";
  const BOARD: &str = "circuitdojo_feather/nrf9160/ns";

  fn map(value: Value) -> Map<String, Value> {
    match value {
      Value::Object(map) => map,
      _ => panic!("test layer is not an object"),
    }
  }

  fn member(id: &str, board: Option<&str>, variant: &str) -> FlockMember {
    FlockMember {
      id: id.to_string(),
      board: board.map(str::to_string),
      variant: Some(variant.to_string()),
    }
  }

  fn input<'a>(flock: &'a Map<String, Value>, pigeon: Value, current: &'a str) -> ApplyInput<'a> {
    ApplyInput {
      pigeon_id: "p1",
      flock_matches: true,
      newer: true,
      flock_layer: flock,
      pigeon_layer: match pigeon {
        Value::Object(map) => Some(map),
        _ => None,
      },
      adopt: &[],
      pigeon_board: Some(BOARD),
      firmware_board: Some(BOARD),
      nidd_cap: None,
      current_target: current,
    }
  }

  #[test]
  fn every_field_pigeon_is_recognized_and_nothing_else() {
    for id in FIELD_PIGEONS {
      assert!(is_field_pigeon(id));
    }
    assert!(
      !is_field_pigeon(&FIELD[..8]),
      "matched whole, never by prefix"
    );
    assert!(!is_field_pigeon("p1"));
  }

  #[test]
  fn a_member_takes_a_layer_image_only_while_the_catalog_holds_it_for_it() {
    let layer = r#"{"log":1,"firmware":{"version":"1.0.0","size":10,"sha256":"ab"}}"#;
    assert_eq!(layer_image(layer).as_deref(), Some("ab"));
    assert_eq!(layer_image(r#"{"log":1}"#), None);
    assert_eq!(layer_image(r#"{"firmware":null}"#), None);
    assert!(layer_image_held(Some(None), "p1"));
    assert!(layer_image_held(Some(Some("p1")), "p1"));
    assert!(
      !layer_image_held(Some(Some("p2")), "p1"),
      "bound to another"
    );
    assert!(!layer_image_held(None, "p1"), "deleted");
  }

  #[test]
  fn a_flock_write_refuses_a_field_pigeon_member() {
    let members = [member("p1", None, "Https"), member(FIELD, None, "Https")];
    assert_eq!(
      check_flock_write(&members, 10, None, false).unwrap_err().0,
      409
    );
  }

  #[test]
  fn a_nidd_member_holds_the_layer_to_the_frame_floor() {
    let members = [member("p1", None, "Https"), member("p2", None, "Nidd")];
    assert!(check_flock_write(&members, NIDD_MAX_TARGET_CONFIG_BYTES, None, false).is_ok());
    assert_eq!(
      check_flock_write(&members, NIDD_MAX_TARGET_CONFIG_BYTES + 1, None, false)
        .unwrap_err()
        .0,
      413
    );
    let https = [member("p1", None, "Https")];
    assert!(check_flock_write(&https, 4096, None, false).is_ok());
  }

  #[test]
  fn flock_firmware_needs_a_tagged_image_and_no_board_of_its_members() {
    let same = [
      member("p1", Some(BOARD), "Https"),
      member("p2", Some(BOARD), "Coap"),
    ];
    assert!(check_flock_write(&same, 10, Some(Some(BOARD)), false).is_ok());
    // No catalog row reads as an untagged image: one deleted while this write waited on its
    // lock is refused with a message that names the catalog.
    let (code, message) = check_flock_write(&same, 10, Some(None), false).unwrap_err();
    assert_eq!(code, 400);
    assert!(
      message.contains("an image in this flock's catalog"),
      "{message}"
    );
    let mixed = [
      member("p1", Some(BOARD), "Https"),
      member("p2", None, "Https"),
    ];
    assert!(
      check_flock_write(&mixed, 10, Some(Some(BOARD)), false).is_ok(),
      "a member that cannot take the image skips it"
    );
    assert!(
      check_flock_write(&mixed, 10, None, false).is_ok(),
      "no firmware, no board rule"
    );
  }

  #[test]
  fn a_flock_layer_cannot_name_an_image_bound_to_one_pigeon() {
    let same = [
      member("p1", Some(BOARD), "Https"),
      member("p2", Some(BOARD), "Https"),
    ];
    assert_eq!(
      check_flock_write(&same, 10, Some(Some(BOARD)), true)
        .unwrap_err()
        .0,
      409
    );
    let one = [member("p1", Some(BOARD), "Https")];
    assert_eq!(
      check_flock_write(&one, 10, Some(Some(BOARD)), true)
        .unwrap_err()
        .0,
      409,
      "a later member would take it too"
    );
    assert!(check_flock_write(&same, 10, Some(Some(BOARD)), false).is_ok());
  }

  #[test]
  fn the_field_pigeon_guard_answers_before_the_bound_image_rule() {
    let members = [member(FIELD, Some(BOARD), "Https")];
    let refused = check_flock_write(&members, 10, Some(Some(BOARD)), true).unwrap_err();
    assert_eq!(refused.0, 409);
    assert!(refused.1.contains("production sign"), "{}", refused.1);
  }

  #[test]
  fn a_malformed_firmware_key_is_told_apart_from_none() {
    assert_eq!(layer_firmware_sha(&map(json!({}))), Ok(None));
    let good = json!({"firmware": {"version": "1.0.0", "size": 10, "sha256": "ab"}});
    assert_eq!(layer_firmware_sha(&map(good)), Ok(Some("ab".to_string())));
    assert!(layer_firmware_sha(&map(json!({"firmware": "1.0.0"}))).is_err());
  }

  #[test]
  fn one_message_per_member_with_the_adopt_list_as_text() {
    let flock = Uuid::nil();
    let ids = ["a".to_string(), "b".to_string()];
    let none = apply_messages(&flock, 3, "{}", None, &[], &ids);
    assert_eq!(none.len(), 2);
    assert_eq!(none[1].pigeon_id, "b");
    assert_eq!(none[0].adopt_json, None);

    let adopt = apply_messages(&flock, 3, "{}", Some(BOARD), &["stop_id".to_string()], &ids);
    assert_eq!(adopt[0].adopt_json.as_deref(), Some(r#"["stop_id"]"#));
    assert_eq!(adopt[0].firmware_board.as_deref(), Some(BOARD));
    let text = serde_json::to_string(&adopt[0]).unwrap();
    assert_eq!(
      serde_json::from_str::<FlockConfigApply>(&text).unwrap(),
      adopt[0]
    );
  }

  #[test]
  fn a_send_batch_stays_inside_both_limits() {
    assert_eq!(send_batch_size(600), 100);
    assert_eq!(send_batch_size(4096 + 512), 44);
    assert_eq!(send_batch_size(usize::MAX), 1);
    assert_eq!(send_batch_size(0), 100);
  }

  #[test]
  fn the_worst_layer_to_a_large_flock_fits_every_send_batch() {
    // Quote-dense values double in the layer's own text and again as the message's string,
    // and adopting every key repeats the key names.
    let mut layer = Map::new();
    for i in 0..40 {
      layer.insert(format!("k{i:02}"), Value::from("\"".repeat(40)));
    }
    let value = Value::Object(layer);
    let adopt: Vec<String> = value.as_object().unwrap().keys().cloned().collect();
    let (_, config_json) = capsules::validate_flock_layer(&value, &adopt).expect("valid layer");
    assert!(config_json.len() > 3500, "layer near the cap");

    let ids: Vec<String> = (0..1000).map(|i| format!("{i:064x}")).collect();
    let applies = apply_messages(&Uuid::nil(), 1, &config_json, Some(BOARD), &adopt, &ids);
    let size = send_batch_size(apply_message_bytes(&applies));
    for batch in applies.chunks(size) {
      let bytes: usize = batch
        .iter()
        .map(|a| serde_json::to_string(a).unwrap().len())
        .sum();
      assert!(bytes <= 256 * 1024, "{bytes} bytes in one sendBatch");
    }
  }

  #[test]
  fn the_measured_length_covers_the_longest_id() {
    let ids = ["short".to_string(), "a".repeat(64)];
    let applies = apply_messages(&Uuid::nil(), 1, "{}", None, &[], &ids);
    let longest = serde_json::to_string(&applies[1]).unwrap().len();
    assert_eq!(
      apply_message_bytes(&applies),
      longest + MESSAGE_MARGIN_BYTES
    );
    assert_eq!(apply_message_bytes(&[]), 0);
  }

  #[test]
  fn a_field_pigeon_drops_every_apply() {
    let flock = map(json!({"a": 1}));
    let mut field = input(&flock, json!({}), "{}");
    field.pigeon_id = FIELD;
    assert_eq!(decide_apply(field), ApplyDecision::Drop("field"));
  }

  #[test]
  fn a_message_for_another_flock_or_an_older_version_is_dropped() {
    let flock = map(json!({"a": 1}));
    let mut moved = input(&flock, json!({}), "{}");
    moved.flock_matches = false;
    assert_eq!(decide_apply(moved), ApplyDecision::Drop("stale"));
    let mut repeat = input(&flock, json!({}), "{}");
    repeat.newer = false;
    assert_eq!(decide_apply(repeat), ApplyDecision::Drop("stale"));
  }

  #[test]
  fn a_newer_layer_merges_and_reports_whether_the_text_changed() {
    let flock = map(json!({"telemetry_interval": 60}));
    let ApplyDecision::Apply {
      effective, changed, ..
    } = decide_apply(input(&flock, json!({"stop_id": "1"}), "{}"))
    else {
      panic!("not applied");
    };
    assert_eq!(effective, r#"{"stop_id":"1","telemetry_interval":60}"#);
    assert!(changed);

    let same = decide_apply(input(&flock, json!({"stop_id": "1"}), &effective));
    assert!(matches!(same, ApplyDecision::Apply { changed: false, .. }));
  }

  #[test]
  fn a_pigeon_that_overrides_the_changed_key_sees_no_change() {
    let flock = map(json!({"telemetry_interval": 30}));
    let current = r#"{"telemetry_interval":10}"#;
    let decision = decide_apply(input(&flock, json!({"telemetry_interval": 10}), current));
    assert!(matches!(
      decision,
      ApplyDecision::Apply { changed: false, .. }
    ));
  }

  #[test]
  fn adopt_deletes_the_named_keys_from_the_pigeon_layer() {
    let flock = map(json!({"telemetry_interval": 60, "stop_id": "flock"}));
    let mut adopting = input(
      &flock,
      json!({"telemetry_interval": 10, "stop_id": "7"}),
      "{}",
    );
    let adopt = ["telemetry_interval".to_string()];
    adopting.adopt = &adopt;
    let ApplyDecision::Apply {
      pigeon_layer,
      effective,
      ..
    } = decide_apply(adopting)
    else {
      panic!("not applied");
    };
    assert_eq!(pigeon_layer, map(json!({"stop_id": "7"})));
    assert_eq!(effective, r#"{"stop_id":"7","telemetry_interval":60}"#);
  }

  #[test]
  fn flock_firmware_is_checked_against_this_pigeons_board() {
    let flock = map(json!({"a": 1, "firmware": {"version": "1", "size": 1, "sha256": "a"}}));
    let without = || ApplyDecision::Apply {
      flock_layer: map(json!({"a": 1})),
      skipped: Some("skipped the flock's firmware, which is not built for this pigeon's board"),
      pigeon_layer: Map::new(),
      effective: r#"{"a":1}"#.to_string(),
      changed: true,
    };
    let mut other = input(&flock, json!({}), "{}");
    other.pigeon_board = Some("esp32c6_devkitc");
    assert_eq!(decide_apply(other), without());

    let mut untagged = input(&flock, json!({}), "{}");
    untagged.pigeon_board = None;
    untagged.firmware_board = None;
    assert_eq!(decide_apply(untagged), without());

    assert_eq!(
      decide_apply(input(&flock, json!({}), "{}")),
      ApplyDecision::Apply {
        flock_layer: flock.clone(),
        skipped: None,
        pigeon_layer: Map::new(),
        effective: r#"{"a":1,"firmware":{"sha256":"a","size":1,"version":"1"}}"#.to_string(),
        changed: true,
      }
    );
  }

  #[test]
  fn an_image_already_targeted_is_not_checked_against_the_board_again() {
    let flock = map(json!({"a": 1, "firmware": {"version": "1", "size": 1, "sha256": "a"}}));
    let held = r#"{"firmware":{"sha256":"a","size":1,"version":"1"}}"#;
    let mut retagged = input(&flock, json!({}), held);
    retagged.pigeon_board = Some("esp32c6_devkitc");
    let ApplyDecision::Apply {
      flock_layer,
      skipped,
      ..
    } = decide_apply(retagged)
    else {
      panic!("not applied");
    };
    assert_eq!(flock_layer, flock);
    assert_eq!(skipped, None);

    let bare = map(json!({"a": 1}));
    let mut none = input(&bare, json!({}), "{}");
    none.pigeon_board = None;
    let ApplyDecision::Apply { skipped, .. } = decide_apply(none) else {
      panic!("not applied");
    };
    assert_eq!(skipped, None, "no image to skip");
  }

  #[test]
  fn an_overridden_image_for_another_board_is_said_to_be_left_out() {
    let flock = map(json!({"firmware": {"version": "1", "size": 1, "sha256": "a"}}));
    let own = json!({"firmware": {"version": "0", "size": 1, "sha256": "b"}});
    let mut other = input(&flock, own, "{}");
    other.pigeon_board = Some("esp32c6_devkitc");
    let ApplyDecision::Apply {
      flock_layer,
      skipped,
      ..
    } = decide_apply(other)
    else {
      panic!("not applied");
    };
    assert_eq!(flock_layer, Map::new());
    assert_eq!(
      skipped,
      Some("skipped the flock's firmware, which is not built for this pigeon's board")
    );
  }

  #[test]
  fn a_pigeons_own_firmware_or_opt_out_skips_the_flock_board_check() {
    let flock = map(json!({"firmware": {"version": "1", "size": 1, "sha256": "a"}}));
    for pigeon in [
      json!({"firmware": {"version": "0", "size": 1, "sha256": "b"}}),
      json!({"firmware": null}),
    ] {
      let mut own = input(&flock, pigeon, "{}");
      own.pigeon_board = Some("esp32c6_devkitc");
      assert!(matches!(decide_apply(own), ApplyDecision::Apply { .. }));
    }
  }

  #[test]
  fn a_nidd_pigeon_refuses_a_merged_config_over_its_cap_only_when_it_changes() {
    let flock = map(json!({"pad": "x".repeat(40)}));
    let mut nidd = input(&flock, json!({"stop_id": "1"}), "{}");
    nidd.nidd_cap = Some(20);
    assert_eq!(decide_apply(nidd), ApplyDecision::Refuse(REFUSED_NIDD_CAP));

    let effective = effective_text(&flock, &map(json!({"stop_id": "1"})));
    let mut same = input(&flock, json!({"stop_id": "1"}), &effective);
    same.nidd_cap = Some(20);
    assert!(matches!(
      decide_apply(same),
      ApplyDecision::Apply { changed: false, .. }
    ));
  }

  #[test]
  fn a_pigeon_layer_that_is_not_an_object_refuses() {
    let flock = map(json!({"a": 1}));
    assert_eq!(
      decide_apply(input(&flock, json!([1]), "[1]")),
      ApplyDecision::Refuse(REFUSED_NOT_AN_OBJECT)
    );
  }
}

/// The flock write against the dev Postgres, as [`super::rule_store`]'s `pg` tests run them.
#[cfg(all(test, not(target_arch = "wasm32")))]
mod pg {
  use super::*;
  use crate::helpers::rule_store::pg::{
    Scratch, new_flock, new_pigeon, pid, run, wait_until_blocked,
  };

  fn pass(
    _: &[FlockMember],
    _: Option<Option<&str>>,
    _: bool,
  ) -> std::result::Result<(), (u16, &'static str)> {
    Ok(())
  }

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn a_write_edited_from_an_older_version_is_refused_and_writes_nothing() {
    run(async {
      let db = Scratch::new("flock_config_version").await;
      let mut client = db.client().await;
      let flock = new_flock(&client, None).await;

      let first = write_flock_config(&mut client, &flock, r#"{"a":1}"#, 0, None, pass)
        .await
        .expect("write")
        .expect("not refused")
        .expect("flock found");
      assert_eq!(first.config_version, 1);
      assert_eq!(first.config_json, r#"{"a": 1}"#, "the stored rendering");

      let stale = write_flock_config(&mut client, &flock, r#"{"a":2}"#, 0, None, pass)
        .await
        .expect("write");
      assert_eq!(stale.err(), Some(STALE_VERSION));
      let stored = read_flock_layer(&client, &flock)
        .await
        .expect("read")
        .expect("flock found");
      assert_eq!(
        (stored.config_json.as_str(), stored.version),
        (r#"{"a": 1}"#, 1)
      );

      let unknown = write_flock_config(&mut client, &Uuid::nil(), "{}", 0, None, pass)
        .await
        .expect("write");
      assert!(matches!(unknown, Ok(None)));
      drop(client);
      db.drop().await;
    });
  }

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn the_layer_reads_carry_the_board_of_the_image_it_names() {
    run(async {
      let db = Scratch::new("flock_config_board").await;
      let mut client = db.client().await;
      let flock = new_flock(&client, None).await;
      new_pigeon(&client, flock, "p1").await;
      client
        .execute(
          "INSERT INTO pigeon_shadow (id, updated_at) VALUES ('p1', 0)",
          &[],
        )
        .await
        .expect("shadow");
      client
        .execute(
          "INSERT INTO flock_firmware (flock_id, version, size, sha256, board)
           VALUES ($1, '1.0.0', 10, 'ab', 'nrf9160')",
          &[&flock],
        )
        .await
        .expect("image");

      let none = read_flock_layer(&client, &flock).await.expect("read");
      assert_eq!(none.expect("flock found").firmware_board, None);

      let layer = r#"{"firmware":{"version":"1.0.0","size":10,"sha256":"ab"}}"#;
      write_flock_config(&mut client, &flock, layer, 0, Some("ab"), pass)
        .await
        .expect("write")
        .expect("not refused")
        .expect("flock found");
      let read = read_flock_layer(&client, &flock)
        .await
        .expect("read")
        .expect("flock found");
      assert_eq!(
        (read.version, read.firmware_board.as_deref()),
        (1, Some("nrf9160"))
      );

      let shadow = PigeonShadow {
        target_version: 1,
        current_version: 0,
        target_config: JsonString::new("{}".to_string()).unwrap(),
        current_config: JsonString::new("{}".to_string()).unwrap(),
        updated_at: 0,
      };
      let mirrored = mirror_flock_apply_pg_db(&client, "p1", &flock, &shadow, 0)
        .await
        .expect("mirror")
        .expect("flock found");
      assert_eq!(mirrored, read);
      drop(client);
      db.drop().await;
    });
  }

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn a_flock_write_naming_a_bound_image_is_refused_and_writes_nothing() {
    run(async {
      let db = Scratch::new("flock_config_bound").await;
      let mut client = db.client().await;
      let flock = new_flock(&client, None).await;
      new_pigeon(&client, flock, "p1").await;
      client
        .execute("UPDATE pigeons SET board = 'nrf9160' WHERE id = 'p1'", &[])
        .await
        .expect("board");
      client
        .execute(
          "INSERT INTO flock_firmware (flock_id, version, size, sha256, board, bound_pigeon_id)
           VALUES ($1, '1.0.0', 10, 'ab', 'nrf9160', 'p1')",
          &[&flock],
        )
        .await
        .expect("image");

      let layer = r#"{"firmware":{"version":"1.0.0","size":10,"sha256":"ab"}}"#;
      let refused = write_flock_config(
        &mut client,
        &flock,
        layer,
        0,
        Some("ab"),
        |members, image_board, image_bound| {
          check_flock_write(members, layer.len(), image_board, image_bound)
        },
      )
      .await
      .expect("write");
      assert_eq!(refused.err().map(|(status, _)| status), Some(409));
      let stored = read_flock_layer(&client, &flock)
        .await
        .expect("read")
        .expect("flock found");
      assert_eq!(stored.version, 0, "nothing written");
      drop(client);
      db.drop().await;
    });
  }

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn a_flock_write_waits_out_a_pigeon_joining_and_lists_it() {
    run(async {
      let db = Scratch::new("flock_config_join").await;
      let mut joining = db.client().await;
      let flock = new_flock(&joining, None).await;

      // The create's pigeon row holds a key-share lock on the flock until it commits.
      let tx = joining.transaction().await.expect("begin");
      tx.execute(
        "INSERT INTO pigeons (id, flock_id, connector, created_at, updated_at)
         VALUES ('p1', $1, '{}', now(), now())",
        &[&flock],
      )
      .await
      .expect("pigeon");

      let mut writer = db.client().await;
      let writer_pid = pid(&writer).await;
      let write = tokio::spawn(async move {
        write_flock_config(&mut writer, &flock, r#"{"a":1}"#, 0, None, pass)
          .await
          .expect("write")
          .expect("not refused")
          .expect("flock found")
          .members
      });
      wait_until_blocked(writer_pid).await;
      tx.commit().await.expect("commit");

      let members = write.await.expect("write task");
      assert_eq!(members.len(), 1);
      assert_eq!(members[0].id, "p1");
      drop(joining);
      db.drop().await;
    });
  }
}
