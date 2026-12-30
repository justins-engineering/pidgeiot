use std::cell::RefCell;
use std::collections::HashMap;
use std::pin::pin;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use capsules::FirmwareImage;
use futures::StreamExt;
use sha2::{Digest, Sha256};
use tokio_postgres::{Client, Transaction, error::SqlState, types::Type};
use uuid::Uuid;
use wasm_bindgen_futures::JsFuture;
use web_sys::StreamPipeOptions;
use worker::{
  AbortController, AbortSignal, Bucket, ByteStream, Date, Error, FixedLengthStream, ResponseBody,
  Result, console_error, console_log,
};

use crate::helpers::missing_schema_objects;
use crate::helpers::nidd::within;
use crate::helpers::rule_store;

/// Set once this isolate has found the firmware catalog complete.
static TABLE_READY: AtomicBool = AtomicBool::new(false);

/// Ensures the `flock_firmware` catalog table, its index and its `board` and `bound_pigeon_id`
/// columns once per isolate, logging anything missing first: a migration should already have
/// created them.
pub async fn ensure_flock_firmware_table(client: &Client) -> Result<()> {
  if TABLE_READY.load(Ordering::Relaxed) {
    return Ok(());
  }
  let missing = missing_schema_objects(
    client,
    &["flock_firmware", "idx_flock_firmware_flock_id"],
    &[
      ("flock_firmware", "board"),
      ("flock_firmware", "bound_pigeon_id"),
    ],
  )
  .await?;
  if missing.is_empty() {
    TABLE_READY.store(true, Ordering::Relaxed);
    return Ok(());
  }
  console_error!(
    "ensure_flock_firmware_table: creating missing {}",
    missing.join(", ")
  );
  client
    .batch_execute(
      "CREATE TABLE IF NOT EXISTS flock_firmware (
        id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
        flock_id UUID NOT NULL REFERENCES flocks(id) ON DELETE CASCADE,
        version TEXT NOT NULL,
        size BIGINT NOT NULL,
        sha256 TEXT NOT NULL,
        uploaded_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        UNIQUE (flock_id, sha256)
      );
      CREATE INDEX IF NOT EXISTS idx_flock_firmware_flock_id ON flock_firmware(flock_id);",
    )
    .await
    .map_err(|e| {
      console_error!("ensure_flock_firmware_table failed: {e}");
      Error::RustError("Internal Server Error".into())
    })?;

  // Idempotent for pre-existing databases that created `flock_firmware`
  // before this column existed. Nullable at the schema level so
  // pre-existing rows don't need a backfill -- the upload route requires
  // `board` for every NEW image, but an old, already-uploaded image simply
  // stays untagged (and, under the fail-closed board-compatibility check
  // in `objects/pigeons.rs`, unassignable) until an operator tags it.
  client
    .batch_execute("ALTER TABLE flock_firmware ADD COLUMN IF NOT EXISTS board TEXT;")
    .await
    .map_err(|e| {
      console_error!("ensure_flock_firmware_table board column failed: {e}");
      Error::RustError("Internal Server Error".into())
    })?;
  // Nullable: every existing row is unbound. infra/migrations/2026-11-25-firmware-binding.sql
  // runs the same statement with a lock timeout, since the foreign key locks `pigeons`.
  client
    .batch_execute(
      "ALTER TABLE flock_firmware
         ADD COLUMN IF NOT EXISTS bound_pigeon_id TEXT REFERENCES pigeons(id) ON DELETE CASCADE;",
    )
    .await
    .map_err(|e| {
      console_error!("ensure_flock_firmware_table bound_pigeon_id column failed: {e}");
      Error::RustError("Internal Server Error".into())
    })?;
  TABLE_READY.store(true, Ordering::Relaxed);
  Ok(())
}

/// The R2 key of an image's bytes, `firmware/<sha256>.bin`: content-addressed, so identical
/// bytes uploaded to any flock share one object.
pub fn firmware_object_key(sha256: &str) -> String {
  let mut key = String::with_capacity(13 + sha256.len());
  key.push_str("firmware/");
  key.push_str(sha256);
  key.push_str(".bin");
  key
}

/// A catalog row from a statement that names `id, flock_id, version, size, sha256, board,
/// bound_pigeon_id, uploaded_at`.
fn image_from_row(row: &tokio_postgres::Row) -> FirmwareImage {
  FirmwareImage {
    id: row.get("id"),
    flock_id: row.get("flock_id"),
    version: row.get("version"),
    size: row.get("size"),
    sha256: row.get("sha256"),
    board: row.get("board"),
    bound_pigeon_id: row.get("bound_pigeon_id"),
    uploaded_at: row.get("uploaded_at"),
  }
}

/// Proof that the org-aware flock authorization check
/// (`helpers/orgs.rs::authorize_flock`) has already run and passed for the
/// current request. Constructible only via that helper's passing case --
/// same "caller must have already checked" guard as `PigeonAccess`
/// (`helpers/pigeons.rs`), applied to the flock side.
pub struct FlockAccess {
  flock_id: String,
  org_id: Option<uuid::Uuid>,
}

impl FlockAccess {
  pub fn flock_id(&self) -> &str {
    &self.flock_id
  }

  /// The organization that owns the flock; `None` for a personal flock.
  pub fn org_id(&self) -> Option<uuid::Uuid> {
    self.org_id
  }

  /// Constructible only from `helpers/orgs.rs::authorize_flock`'s passing
  /// case. Crate-private so no route can mint a proof without going
  /// through the real check.
  pub(crate) fn assert_checked(flock_id: &str, org_id: Option<uuid::Uuid>) -> Self {
    Self {
      flock_id: flock_id.to_string(),
      org_id,
    }
  }
}

/// Backs `GET /flocks/:flock_id/firmware`. Takes a `FlockAccess` proof
/// rather than a bare `flock_id_str` -- only constructible via
/// `authorize_flock`'s passing case, so a caller can't reach this query
/// without the owner-gate having run first.
pub async fn list_flock_firmware(
  client: &Client,
  access: &FlockAccess,
) -> Result<Vec<FirmwareImage>> {
  ensure_flock_firmware_table(client).await?;

  let flock_id_str = access.flock_id();
  let flock_uuid = Uuid::parse_str(flock_id_str)
    .map_err(|e| Error::RustError(format!("Invalid flock_id format: {e}")))?;

  let rows = client
    .query_typed(
      "SELECT id, flock_id, version, size, sha256, board, bound_pigeon_id, uploaded_at
       FROM flock_firmware WHERE flock_id = $1 ORDER BY uploaded_at DESC;",
      &[(&flock_uuid, Type::UUID)],
    )
    .await
    .map_err(|e| {
      console_error!("Firmware catalog list error: {e}");
      Error::RustError("Internal Server Error".into())
    })?;

  Ok(rows.iter().map(image_from_row).collect())
}

/// The R2 custom-metadata key that carries an object's binding, read on every download.
pub const BOUND_PIGEON_KEY: &str = "bound_pigeon_id";

/// What the assign check needs of one flock's catalog row.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogEntry {
  pub board: Option<String>,
  pub bound_pigeon_id: Option<String>,
}

/// Starts a pigeon-layer assign of the image `firmware` names, under the image's catalog lock:
/// reads this flock's row, runs [`assign_check`], and writes the image into the pigeon's Postgres
/// mirror, which is what a delete or bind of the image checks under the same lock. The caller
/// writes the pigeon's own target and then ends the hold with [`finish_assignment`], or with
/// [`abandon`] when it writes nothing, which rolls the mirror write back. So a delete or bind
/// either finished first and is seen here, or waits and sees this target.
pub async fn hold_assignment<'c>(
  client: &'c mut Client,
  flock_id_str: &str,
  pigeon_id: &str,
  pigeon_board: Option<&str>,
  sha256: &str,
  firmware: &serde_json::Value,
) -> Result<std::result::Result<tokio_postgres::Transaction<'c>, (u16, &'static str)>> {
  ensure_flock_firmware_table(client).await?;
  let flock_uuid = Uuid::parse_str(flock_id_str)
    .map_err(|e| Error::RustError(format!("Invalid flock_id format: {e}")))?;
  // Every row's sha256 is the server's hex, so other text names no row.
  let Some(lock_key) = catalog_lock_key(sha256) else {
    return Ok(Err(NOT_IN_CATALOG));
  };

  let tx = begin_catalog(client).await?;
  match check_assignment(
    &tx,
    &flock_uuid,
    lock_key,
    pigeon_id,
    pigeon_board,
    sha256,
    firmware,
  )
  .await
  {
    Ok(Ok(())) => Ok(Ok(tx)),
    Ok(Err(refused)) => {
      abandon(tx).await;
      Ok(Err(refused))
    }
    Err(e) => {
      abandon(tx).await;
      Err(e)
    }
  }
}

/// [`hold_assignment`]'s statements inside its transaction: the lock, the row's check and the
/// mirror write.
async fn check_assignment(
  tx: &Transaction<'_>,
  flock_uuid: &Uuid,
  lock_key: i64,
  pigeon_id: &str,
  pigeon_board: Option<&str>,
  sha256: &str,
  firmware: &serde_json::Value,
) -> Result<std::result::Result<(), (u16, &'static str)>> {
  if !lock_catalog_image(tx, lock_key).await? {
    return Ok(Err(IMAGE_BUSY));
  }
  let rows = tx
    .query_typed(
      "SELECT board, bound_pigeon_id, now() AS read_at
       FROM flock_firmware WHERE flock_id = $1 AND sha256 = $2;",
      &[(flock_uuid, Type::UUID), (&sha256, Type::TEXT)],
    )
    .await
    .map_err(|e| {
      console_error!("Firmware catalog entry lookup error: {e}");
      Error::RustError("Internal Server Error".into())
    })?;
  let entry = rows.first().map(|row| CatalogEntry {
    board: row.get("board"),
    bound_pigeon_id: row.get("bound_pigeon_id"),
  });
  if let Err(refused) = assign_check(entry.as_ref(), pigeon_board, pigeon_id) {
    return Ok(Err(refused));
  }

  let mirrored = tx
    .query_typed(
      "UPDATE pigeon_shadow
       SET target_config = jsonb_set(COALESCE(target_config, '{}'::jsonb), '{firmware}', $2::jsonb)
       WHERE id = $1 RETURNING id;",
      &[
        (&pigeon_id, Type::TEXT),
        (&firmware.to_string(), Type::TEXT),
      ],
    )
    .await
    .map_err(|e| {
      console_error!("Firmware assign mirror write error: {e}");
      Error::RustError("Internal Server Error".into())
    })?;
  if mirrored.is_empty() {
    return Ok(Err(NO_SHADOW_ROW));
  }
  Ok(Ok(()))
}

/// Ends a [`hold_assignment`] after the pigeon's object wrote its target: mirrors the object's
/// `shadow` when it could be read, then commits. The version matters as much as the config: a
/// mirror write from a view read before this one carries an older `target_version`, which
/// [`crate::helpers::update_shadow_pg_db`] then leaves this target alone for.
pub async fn finish_assignment(
  tx: Transaction<'_>,
  pigeon_id: &str,
  shadow: Option<&capsules::PigeonShadow>,
) -> Result<()> {
  let mirrored = match shadow {
    Some(shadow) => tx
      .execute_typed(
        "UPDATE pigeon_shadow SET target_version = $2, target_config = $3::jsonb WHERE id = $1;",
        &[
          (&pigeon_id, Type::TEXT),
          (&shadow.target_version, Type::INT4),
          (&shadow.target_config.to_string(), Type::TEXT),
        ],
      )
      .await
      .map(|_| ())
      .map_err(|e| {
        console_error!("Firmware assign mirror write error: {e}");
        Error::RustError("Internal Server Error".into())
      }),
    None => Ok(()),
  };
  rule_store::end(tx, mirrored, |e| {
    console_error!("Firmware assign commit error: {e}");
    Error::RustError("Internal Server Error".into())
  })
  .await
}

/// The refusal of an image this pigeon's flock's catalog does not hold: never uploaded there, or
/// deleted while the assign waited for it.
pub const NOT_IN_CATALOG: (u16, &str) = (
  400,
  "Bad Request: this image is not in this pigeon's flock's catalog; upload it there or pick \
   another image",
);

/// The refusal of an assign whose pigeon has no Postgres shadow row: a delete could not see the
/// target, so it is not written.
const NO_SHADOW_ROW: (u16, &str) = (
  500,
  "Internal Server Error: this pigeon's shadow is missing from the database, so nothing was \
   assigned; an operator must restore its row",
);

/// The refusal of a pigeon-layer image built for another pigeon.
pub const BOUND_TO_ANOTHER: (u16, &str) = (
  409,
  "Conflict: this image is built for another pigeon only; pick another image, or upload one \
   built for this pigeon",
);

/// The refusal of a device download of an image bound to another pigeon. Not 403: loft turns
/// that into CoAP 4.03, which the device reads as refused credentials and holds every request on.
pub const NOT_SERVED: (u16, &str) = (404, "Not Found: this image is built for another pigeon");

/// Whether `pigeon_id`, of board `pigeon_board`, may take `entry` in its own layer. Fail-closed:
/// a row in this flock's catalog ([`NOT_IN_CATALOG`] otherwise), both boards set and equal (400
/// otherwise), then the row unbound or bound to this pigeon ([`BOUND_TO_ANOTHER`] otherwise).
pub fn assign_check(
  entry: Option<&CatalogEntry>,
  pigeon_board: Option<&str>,
  pigeon_id: &str,
) -> std::result::Result<(), (u16, &'static str)> {
  let Some(entry) = entry else {
    return Err(NOT_IN_CATALOG);
  };
  match (pigeon_board, entry.board.as_deref()) {
    (Some(p), Some(i)) if p == i => {}
    _ => {
      return Err((
        400,
        "Bad Request: Firmware/pigeon board mismatch or unset (fail-closed) -- tag both the \
         pigeon and the firmware image with a matching board before assigning",
      ));
    }
  }
  match entry.bound_pigeon_id.as_deref() {
    Some(bound) if bound != pigeon_id => Err(BOUND_TO_ANOTHER),
    _ => Ok(()),
  }
}

/// Whether an R2 object may be served to `pigeon_id`: its metadata names no binding, or this
/// pigeon. `None` is metadata that could not be read, which refuses. An object with no metadata
/// serves anyone, as every object uploaded before bindings existed does.
pub fn serves(metadata: Option<&HashMap<String, String>>, pigeon_id: &str) -> bool {
  metadata.is_some_and(|m| {
    m.get(BOUND_PIGEON_KEY)
      .is_none_or(|bound| bound == pigeon_id)
  })
}

/// The `pg_advisory_xact_lock` key every catalog write for one image takes first: the sha256's
/// first 16 hex digits as a `bigint`. The only other advisory lock in dovecote, the org billing
/// lock (`billing_guard`), takes the two-int form, which Postgres keeps apart from this one.
/// `None` for text that is not hex there, which names no catalog row, since every row's sha256
/// is computed by the server.
pub fn catalog_lock_key(sha256: &str) -> Option<i64> {
  let head = sha256.get(..16)?;
  if !head.bytes().all(|b| b.is_ascii_hexdigit()) {
    return None;
  }
  u64::from_str_radix(head, 16).ok().map(|key| key as i64)
}

/// Takes the image's catalog lock inside `tx`, held to its end; `false` when another write of
/// the image held it past the transaction's lock timeout ([`begin_catalog`]). A separate
/// statement from any read that follows, so that read's snapshot starts after the lock is
/// granted.
pub async fn lock_catalog_image(tx: &Transaction<'_>, key: i64) -> Result<bool> {
  match tx
    .query_typed("SELECT pg_advisory_xact_lock($1);", &[(&key, Type::INT8)])
    .await
  {
    Ok(_) => Ok(true),
    Err(e) if e.code() == Some(&SqlState::LOCK_NOT_AVAILABLE) => Ok(false),
    Err(e) => {
      console_error!("Firmware catalog lock error: {e}");
      Err(Error::RustError("Internal Server Error".into()))
    }
  }
}

/// The refusal of a catalog write that waited past its lock timeout on another write of the
/// same image, such as an upload or a bind copying its bytes. An upload meets it only after its
/// body is staged.
pub const IMAGE_BUSY: (u16, &str) = (
  503,
  "Service Unavailable: this image is being changed; try again",
);

/// Opens a catalog transaction under the rule store's lock and statement timeouts, so a write
/// waiting on an image's lock answers [`IMAGE_BUSY`] instead of holding the request. End it with
/// [`end_catalog`] or [`abandon`], never by dropping it: through Hyperdrive a dropped
/// transaction's rollback lost a reply ([`rule_store::end`]).
pub async fn begin_catalog(client: &mut Client) -> Result<Transaction<'_>> {
  rule_store::begin(client).await.map_err(|e| {
    console_error!("Firmware catalog transaction error: {e}");
    Error::RustError("Internal Server Error".into())
  })
}

/// Rolls back a catalog transaction that wrote nothing it keeps, waiting for the reply.
pub async fn abandon(tx: Transaction<'_>) {
  let _ = tx.rollback().await;
}

/// Ends a catalog transaction on its body's outcome through [`rule_store::end`]: commits a
/// write, rolls back a refusal or an error, and answers the outcome.
pub async fn end_catalog<T, R>(
  tx: Transaction<'_>,
  outcome: Result<std::result::Result<T, R>>,
) -> Result<std::result::Result<T, R>> {
  let body = match outcome {
    Ok(Ok(value)) => Ok(value),
    other => Err(other),
  };
  let ended = rule_store::end(tx, body, |e| {
    console_error!("Firmware catalog commit error: {e}");
    Err(Error::RustError("Internal Server Error".into()))
  })
  .await;
  match ended {
    Ok(value) => Ok(Ok(value)),
    Err(other) => other,
  }
}

/// Lowercase hex SHA-256 of `bytes` held whole in memory. A firmware upload is hashed as it
/// streams instead ([`Intake`]). Hex, not base64, because the device compares hex
/// (`capsules::FirmwareTarget`).
pub fn sha256_hex(bytes: &[u8]) -> String {
  hex_lower(&Sha256::digest(bytes))
}

/// `bytes` as lowercase hex.
fn hex_lower(bytes: &[u8]) -> String {
  const DIGITS: &[u8; 16] = b"0123456789abcdef";
  let mut hex = String::with_capacity(2 * bytes.len());
  for byte in bytes {
    hex.push(DIGITS[usize::from(byte >> 4)] as char);
    hex.push(DIGITS[usize::from(byte & 0x0f)] as char);
  }
  hex
}

/// The 32 bytes a lowercase hex SHA-256 names, `None` for any other text. Read byte by byte: a
/// `str` slice would panic inside a multi-byte character.
fn digest_bytes(hex: &str) -> Option<[u8; 32]> {
  let hex = hex.as_bytes();
  if hex.len() != 64 {
    return None;
  }
  let nibble = |digit: u8| match digit {
    b'0'..=b'9' => Some(digit - b'0'),
    b'a'..=b'f' => Some(digit - b'a' + 10),
    _ => None,
  };
  let (pairs, _) = hex.as_chunks::<2>();
  let mut digest = [0u8; 32];
  for (byte, [high, low]) in digest.iter_mut().zip(pairs) {
    *byte = nibble(*high)? << 4 | nibble(*low)?;
  }
  Some(digest)
}

/// The size an upload declares in its `Content-Length`, ruled on before any of its body is
/// read: 411 without the header, 400 for anything but digits and for zero, 413 over `cap`.
pub fn declared_length(
  header: Option<&str>,
  cap: u64,
) -> std::result::Result<u64, (u16, &'static str)> {
  let Some(header) = header else {
    return Err((
      411,
      "Length Required: send the image with a Content-Length header",
    ));
  };
  // `u64::from_str` takes a leading `+`, so the digits are checked first.
  if header.is_empty() || !header.bytes().all(|b| b.is_ascii_digit()) {
    return Err((400, "Bad Request: Content-Length is not a number"));
  }
  // Only overflow is left to fail the parse, and that is over any cap.
  match header.parse::<u64>() {
    Ok(0) => Err((400, "Bad Request: Empty firmware image")),
    Ok(length) if length <= cap => Ok(length),
    _ => Err((413, "Payload Too Large: Firmware image exceeds size cap")),
  }
}

/// The SHA-256 and byte count of an upload's body, taken chunk by chunk as it streams to
/// storage, so the image is never held whole. The hash is the server's own: a client-supplied
/// one is never trusted, which keeps the catalog's `sha256` and the object key
/// ([`firmware_object_key`]) correct by construction.
#[derive(Default)]
struct Intake {
  hasher: Sha256,
  seen: u64,
  broken: bool,
}

impl Intake {
  fn take(&mut self, bytes: &[u8]) {
    self.hasher.update(bytes);
    self.seen += bytes.len() as u64;
  }

  /// Records that the body's source errored, which no later chunk undoes.
  fn fail(&mut self) {
    self.broken = true;
  }

  /// The body's lowercase hex SHA-256, only when its source never errored and gave exactly
  /// `declared` bytes.
  fn finish(&mut self, declared: u64) -> Option<String> {
    if self.broken || self.seen != declared {
      return None;
    }
    Some(hex_lower(&self.hasher.finalize_reset()))
  }
}

/// A refusal of a catalog write, as `(status, message)`; nothing was written.
pub type Refusal = (u16, String);

fn refusal(status: u16, message: &str) -> Refusal {
  (status, message.to_string())
}

/// An image's catalog rows, and who targets it, read under its lock.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CatalogFacts {
  /// This flock's row for the image: `None` when it holds none, else that row's binding.
  pub this_row: Option<Option<String>>,
  /// The binding of every other flock's row for the image.
  pub other_rows: Vec<Option<String>>,
  /// Whether the pigeon the write names is in this flock.
  pub pigeon_in_flock: bool,
  /// Names of this flock's pigeons, the named one left out, whose target is the image.
  pub flock_targets: Vec<String>,
  /// How many pigeons outside this flock, the named one left out, target it.
  pub other_targets: i64,
  /// Whether this flock's layer names it.
  pub flock_layer: bool,
  /// How many other flocks' layers name it.
  pub other_layers: i64,
}

impl CatalogFacts {
  fn targeted_by_others(&self) -> bool {
    !self.flock_targets.is_empty()
      || self.other_targets > 0
      || self.flock_layer
      || self.other_layers > 0
  }
}

const INCONSISTENT: &str =
  "Internal Server Error: this image's catalog rows and stored bytes disagree on its binding";
/// The 400 of an upload or a bind naming a pigeon outside the flock.
pub const NOT_IN_FLOCK: &str = "Bad Request: bound_pigeon_id names no pigeon in this flock";
const HELD_UNBOUND_ELSEWHERE: &str =
  "Conflict: another flock's catalog holds these bytes unbound; upload a different build";
/// A bind of a row another pigeon holds. Not "delete it": that would remove the other pigeon's
/// image, and the dashboard lists no row bound to another pigeon, so this one was bound since.
const BOUND_ELSEWHERE: &str =
  "Conflict: this image was just bound to another pigeon; close and reopen the list";

/// The binding the bytes carry. Every row and the R2 object agree on one; R2 holding none while
/// the rows hold one is what a re-upload through an older dovecote leaves, and the rows win
/// (the write that follows puts it back). R2 naming a pigeon the rows do not is an inconsistency.
fn stored_binding<'a>(
  facts: &'a CatalogFacts,
  r2_bound: Option<&'a str>,
) -> std::result::Result<Option<&'a str>, Refusal> {
  let mut rows = facts
    .this_row
    .iter()
    .chain(&facts.other_rows)
    .map(Option::as_deref);
  let row_binding = match rows.next() {
    None => None,
    Some(first) if rows.all(|binding| binding == first) => Some(first),
    Some(_) => return Err(refusal(500, INCONSISTENT)),
  };
  match (row_binding, r2_bound) {
    (Some(rows), Some(r2)) if rows != Some(r2) => Err(refusal(500, INCONSISTENT)),
    (Some(rows), _) => Ok(rows),
    (None, r2) => Ok(r2),
  }
}

/// Whether an upload of bytes with these facts, stating binding `requested`, may be written.
/// `r2_bound` is the stored object's binding, `None` for no object or no binding. A re-upload
/// states exactly the binding the bytes carry: it never drops, moves or adds one, so a binding
/// is changed only by deleting every row and uploading again.
pub fn decide_upload(
  facts: &CatalogFacts,
  r2_bound: Option<&str>,
  requested: Option<&str>,
) -> std::result::Result<(), Refusal> {
  if requested == Some("") {
    return Err(refusal(
      400,
      "Bad Request: 'bound_pigeon_id' cannot be empty",
    ));
  }
  if requested.is_some() && !facts.pigeon_in_flock {
    return Err(refusal(400, NOT_IN_FLOCK));
  }
  match (stored_binding(facts, r2_bound)?, requested) {
    (Some(_), None) => Err(refusal(
      409,
      "Conflict: this image is built for one pigeon only; upload it bound to that pigeon",
    )),
    (Some(stored), Some(asked)) if stored != asked => Err(refusal(
      409,
      "Conflict: this image is built for another pigeon; a binding never moves",
    )),
    (Some(_), Some(_)) | (None, None) => Ok(()),
    (None, Some(_)) if facts.this_row.is_some() => Err(refusal(
      409,
      "Conflict: this image is already in this flock's catalog unbound; bind it with \"Bind to \
       this pigeon\" on its row in the pigeon's Firmware list (API: PUT \
       /flocks/:flock_id/firmware/:firmware_id/binding), or delete it and upload again",
    )),
    (None, Some(_)) if !facts.other_rows.is_empty() => Err(refusal(409, HELD_UNBOUND_ELSEWHERE)),
    (None, Some(_)) if facts.targeted_by_others() => Err(refusal(
      409,
      "Conflict: other pigeons or a flock's config target this image",
    )),
    (None, Some(_)) => Ok(()),
  }
}

/// Who and what still names an image, for a refusal: this flock's pigeons by name, at most
/// five, then this flock's layer and the pigeons elsewhere as counts.
fn target_list(names: &[String], flock_layer: bool, others: i64) -> String {
  const SHOWN: usize = 5;
  let mut parts: Vec<String> = names.iter().take(SHOWN).cloned().collect();
  if names.len() > SHOWN {
    let more = (names.len() - SHOWN).to_string();
    let mut part = String::with_capacity(5 + more.len());
    part.push_str(&more);
    part.push_str(" more");
    parts.push(part);
  }
  if flock_layer {
    parts.push("this flock's config".to_string());
  }
  if others > 0 {
    let count = others.to_string();
    let mut part = String::with_capacity(32 + count.len());
    part.push_str(&count);
    part.push_str(if others == 1 { " pigeon" } else { " pigeons" });
    part.push_str(" outside this flock");
    parts.push(part);
  }
  let mut list = String::with_capacity(parts.iter().map(|p| p.len() + 2).sum::<usize>() + 4);
  for (at, part) in parts.iter().enumerate() {
    if at > 0 {
      list.push_str(if at + 1 == parts.len() { " and " } else { ", " });
    }
    list.push_str(part);
  }
  list
}

fn still_targeted(list: &str, advice: &str) -> Refusal {
  const PREFIX: &str = "Conflict: still the firmware target of ";
  let mut message = String::with_capacity(PREFIX.len() + list.len() + 2 + advice.len());
  message.push_str(PREFIX);
  message.push_str(list);
  message.push_str("; ");
  message.push_str(advice);
  (409, message)
}

/// What a bind writes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BindPlan {
  /// The row is already bound to this pigeon and the object carries it: nothing.
  Done,
  /// The row is bound to this pigeon but the object lost the metadata: put it back.
  Repair,
  /// Bind the row, and put the object again with the metadata.
  Bind,
}

/// Whether this flock's row for an image, currently bound to `bound` (in `facts.this_row` too),
/// may be bound to `pigeon_id`. `r2` is the stored object: `None` for none, else its binding.
pub fn decide_bind(
  facts: &CatalogFacts,
  bound: Option<&str>,
  r2: Option<Option<&str>>,
  pigeon_id: &str,
) -> std::result::Result<BindPlan, Refusal> {
  if let Some(bound) = bound {
    if bound != pigeon_id {
      return Err(refusal(409, BOUND_ELSEWHERE));
    }
    return match r2 {
      Some(Some(r2)) if r2 != pigeon_id => Err(refusal(500, INCONSISTENT)),
      Some(None) => Ok(BindPlan::Repair),
      _ => Ok(BindPlan::Done),
    };
  }
  if !facts.pigeon_in_flock {
    return Err(refusal(400, NOT_IN_FLOCK));
  }
  if !facts.other_rows.is_empty() {
    return Err(refusal(409, HELD_UNBOUND_ELSEWHERE));
  }
  if facts.targeted_by_others() {
    let list = target_list(
      &facts.flock_targets,
      facts.flock_layer,
      facts.other_targets + facts.other_layers,
    );
    return Err(still_targeted(
      &list,
      "assign them another image before binding it",
    ));
  }
  match r2 {
    None => Err(refusal(
      409,
      "Conflict: the image's bytes are missing from storage; upload it again with \"Built for \
       this pigeon only\" unchecked, then bind it",
    )),
    Some(Some(r2)) if r2 != pigeon_id => Err(refusal(500, INCONSISTENT)),
    Some(_) => Ok(BindPlan::Bind),
  }
}

/// Reads an image's [`CatalogFacts`] inside `tx`, after its lock. `pigeon` is the pigeon the
/// write names, left out of the targets. `now()` keeps it out of Hyperdrive's query cache.
async fn read_catalog_facts(
  tx: &tokio_postgres::Transaction<'_>,
  flock_id: &Uuid,
  sha256: &str,
  pigeon: Option<&str>,
) -> Result<CatalogFacts> {
  #[derive(serde::Deserialize)]
  struct RowBinding {
    flock_id: Uuid,
    bound: Option<String>,
  }

  let row = tx
    .query_typed_one(
      "SELECT
         (SELECT COALESCE(json_agg(json_build_object(
             'flock_id', ff.flock_id, 'bound', ff.bound_pigeon_id)), '[]')::text
          FROM flock_firmware ff WHERE ff.sha256 = $2) AS rows,
         EXISTS (SELECT 1 FROM pigeons p WHERE p.id = $3 AND p.flock_id = $1) AS pigeon_in_flock,
         (SELECT COALESCE(json_agg(COALESCE(p.name, p.id) ORDER BY p.name), '[]')::text
          FROM pigeon_shadow s JOIN pigeons p ON p.id = s.id
          WHERE p.flock_id = $1 AND p.id IS DISTINCT FROM $3
            AND s.target_config #>> '{firmware,sha256}' = $2) AS flock_targets,
         (SELECT count(*) FROM pigeon_shadow s JOIN pigeons p ON p.id = s.id
          WHERE p.flock_id <> $1 AND p.id IS DISTINCT FROM $3
            AND s.target_config #>> '{firmware,sha256}' = $2) AS other_targets,
         EXISTS (SELECT 1 FROM flocks f
          WHERE f.id = $1 AND f.target_config #>> '{firmware,sha256}' = $2) AS flock_layer,
         (SELECT count(*) FROM flocks f
          WHERE f.id <> $1 AND f.target_config #>> '{firmware,sha256}' = $2) AS other_layers,
         now() AS read_at;",
      &[
        (flock_id, Type::UUID),
        (&sha256, Type::TEXT),
        (&pigeon, Type::TEXT),
      ],
    )
    .await
    .map_err(|e| {
      console_error!("Firmware catalog facts error: {e}");
      Error::RustError("Internal Server Error".into())
    })?;

  let rows_text: String = row.get("rows");
  let targets_text: String = row.get("flock_targets");
  let rows: Vec<RowBinding> =
    serde_json::from_str(&rows_text).map_err(|e| Error::RustError(e.to_string()))?;
  let flock_targets: Vec<String> =
    serde_json::from_str(&targets_text).map_err(|e| Error::RustError(e.to_string()))?;
  let mut facts = CatalogFacts {
    pigeon_in_flock: row.get("pigeon_in_flock"),
    flock_targets,
    other_targets: row.get("other_targets"),
    flock_layer: row.get("flock_layer"),
    other_layers: row.get("other_layers"),
    ..CatalogFacts::default()
  };
  for binding in rows {
    if binding.flock_id == *flock_id {
      facts.this_row = Some(binding.bound);
    } else {
      facts.other_rows.push(binding.bound);
    }
  }
  Ok(facts)
}

/// The binding an R2 object's metadata names, `Err` when it cannot be read.
fn object_binding(object: &worker::Object) -> std::result::Result<Option<String>, ()> {
  object
    .custom_metadata()
    .map(|metadata| metadata.get(BOUND_PIGEON_KEY).cloned())
    .map_err(|e| console_error!("Firmware object metadata read error: {e}"))
}

/// The stored object for `key`: `None` for none, else its binding and size. `Err` is a storage
/// failure.
async fn head_stored(
  bucket: &Bucket,
  key: &str,
) -> std::result::Result<Option<(Option<String>, u64)>, ()> {
  let head = bucket
    .head(key)
    .await
    .map_err(|e| console_error!("Firmware object head error: {e}"))?;
  match head {
    None => Ok(None),
    Some(object) => object_binding(&object).map(|bound| Some((bound, object.size()))),
  }
}

const STORAGE_FAILED: &str = "Internal Server Error: the image's storage failed and nothing was \
                              written -- retry is safe";

/// Where an upload's bytes wait while the catalog rules on them. No download builds a key
/// under it ([`firmware_object_key`]), and the bucket's lifecycle rule on exactly this prefix
/// expires whatever a stopped request leaves behind.
const STAGING_PREFIX: &str = "incoming/";

/// A staging key no other upload shares, so two uploads of the same bytes never write one
/// object.
fn staging_key() -> String {
  let mut buf = Uuid::encode_buffer();
  let id = Uuid::now_v7().hyphenated().encode_lower(&mut buf);
  let mut key = String::with_capacity(STAGING_PREFIX.len() + id.len());
  key.push_str(STAGING_PREFIX);
  key.push_str(id);
  key
}

/// An upload's bytes in their staging object, with what the server measured as they passed.
pub struct Staged {
  /// The staging object's R2 key.
  pub key: String,
  /// Lowercase hex SHA-256 of the bytes.
  pub sha256: String,
  /// Their count, equal to the declared `Content-Length`.
  pub size: u64,
}

/// Streams an upload's body into a staging object, hashing it on the way ([`Intake`]): only one
/// chunk is in memory at a time, and no lock or transaction is held for the client's upload.
/// `declared` is the `Content-Length` [`declared_length`] passed. A refusal deletes the staging
/// object ([`discard_staged`]); after `Ok` the caller owns it and ends with the same call.
pub async fn stage_upload(
  bucket: &Bucket,
  body: ByteStream,
  declared: u64,
) -> std::result::Result<Staged, Refusal> {
  let key = staging_key();
  let intake = Rc::new(RefCell::new(Intake::default()));
  let tap = Rc::clone(&intake);
  let body = body.inspect(move |chunk| match chunk {
    Ok(bytes) => tap.borrow_mut().take(bytes),
    Err(_) => tap.borrow_mut().fail(),
  });
  // R2 takes a stream only with a known length, and the wrap errors one that runs over or short.
  let put = bucket
    .put(key.as_str(), FixedLengthStream::wrap(body, declared))
    .execute()
    .await;
  let sha256 = intake.borrow_mut().finish(declared);
  let stored = match &put {
    Ok(Some(object)) => Some(object.size()),
    _ => None,
  };
  if let Some(sha256) = sha256
    && stored == Some(declared)
  {
    return Ok(Staged {
      key,
      sha256,
      size: declared,
    });
  }

  // A put that answered an error can still have stored its object.
  discard_staged(bucket, &key).await;
  if intake.borrow().broken {
    return Err(refusal(
      400,
      "Bad Request: the upload ended before its Content-Length",
    ));
  }
  // A short count alone is not the client's doing: R2 failing mid-stream stops the read too.
  match put {
    Err(e) => console_error!("Firmware staging put error for {key}: {e}"),
    Ok(_) => console_error!("Firmware staging put for {key} stored {stored:?} of {declared}"),
  }
  Err(refusal(500, STORAGE_FAILED))
}

/// Deletes a staging object. A failed delete is logged and left to the bucket's lifecycle rule.
pub async fn discard_staged(bucket: &Bucket, key: &str) {
  if let Err(e) = bucket.delete(key).await {
    console_error!("Firmware staging delete error for {key}: {e}");
  }
}

/// Whether `pigeon_id` is in flock `flock_id`, so a bound upload naming a stranger is refused
/// before its body is read. Advisory: [`decide_upload`] rules again under the image's lock.
/// `now()` keeps it out of Hyperdrive's query cache.
pub async fn pigeon_in_flock(client: &Client, flock_id: &str, pigeon_id: &str) -> Result<bool> {
  let flock_uuid = Uuid::parse_str(flock_id)
    .map_err(|e| Error::RustError(format!("Invalid flock_id format: {e}")))?;
  let row = client
    .query_typed_one(
      "SELECT EXISTS (SELECT 1 FROM pigeons WHERE id = $2 AND flock_id = $1) AS in_flock,
         now() AS read_at;",
      &[(&flock_uuid, Type::UUID), (&pigeon_id, Type::TEXT)],
    )
    .await
    .map_err(|e| {
      console_error!("Firmware bound pigeon check error: {e}");
      Error::RustError("Internal Server Error".into())
    })?;
  Ok(row.get("in_flock"))
}

/// Whether an upload must write the image's object: always, unless one is stored with the
/// binding the upload decided and the same size, which under a content-addressed key is the
/// same object.
fn needs_put(stored: Option<(Option<&str>, u64)>, bound: Option<&str>, size: u64) -> bool {
  stored != Some((bound, size))
}

/// How long one copy may take. It runs under the image's lock, where every other write of the
/// image waits two seconds and answers [`IMAGE_BUSY`]. A delete of the pigeon a bind names waits
/// the copy out, because the row a bind writes before it key-shares the pigeon.
const COPY_LIMIT: Duration = Duration::from_secs(60);

/// How long a copy stopped at [`COPY_LIMIT`] gets to settle. Together they stay under
/// [`COPY_IDLE_SQL`], which leaves time to end the transaction.
const COPY_STOP_LIMIT: Duration = Duration::from_secs(20);

/// Ends the catalog transaction's session if it sits idle past a copy's limits, so a Worker
/// stopped mid-copy cannot hold the image's lock and its pooled connection.
const COPY_IDLE_SQL: &str = "SET LOCAL idle_in_transaction_session_timeout = '90s'";

/// Applies [`COPY_IDLE_SQL`] to a catalog transaction that will wait on a copy.
async fn limit_copy_idle(tx: &Transaction<'_>) -> Result<()> {
  tx.batch_execute(COPY_IDLE_SQL).await.map_err(|e| {
    console_error!("Firmware catalog idle limit error: {e}");
    Error::RustError("Internal Server Error".into())
  })
}

/// Copies the `size` bytes stored at `from` to `to`, carrying `bound` as the binding metadata
/// or none, and answers whether `to` now holds exactly the bytes `sha256` names. The Workers
/// runtime pumps the bytes outside the isolate and R2 refuses a put whose bytes do not hash to
/// `sha256`, so none of the image enters Worker memory and an altered or short read cannot
/// replace the stored copy. `from` may equal `to`: R2 has no metadata-only update, so a bind
/// copies an object onto itself. Aborting `stop` ends the pipe, which fails a put still short
/// of its bytes.
async fn copy_object(
  bucket: &Bucket,
  from: &str,
  to: &str,
  sha256: &str,
  size: u64,
  bound: Option<&str>,
  stop: &AbortSignal,
) -> bool {
  let (Some(digest), Ok(length)) = (digest_bytes(sha256), u32::try_from(size)) else {
    console_error!("Firmware copy to {to}: its sha256 or size cannot be stored");
    return false;
  };
  let started = Date::now().as_millis();
  let object = match bucket.get(from).execute().await {
    Ok(Some(object)) if object.size() == size => object,
    Ok(Some(object)) => {
      console_error!(
        "Firmware copy: {from} holds {} bytes, not {size}",
        object.size()
      );
      return false;
    }
    Ok(None) => {
      console_error!("Firmware copy: {from} is missing");
      return false;
    }
    Err(e) => {
      console_error!("Firmware copy: reading {from} failed: {e}");
      return false;
    }
  };
  let Some(Ok(ResponseBody::Stream(source))) = object.body().map(|body| body.response_body())
  else {
    console_error!("Firmware copy: {from} has no body to read");
    return false;
  };
  // A pipe given an aborted signal never touches its destination, so the put would wait forever.
  if stop.aborted() {
    console_error!("Firmware copy to {to}: stopped before its put");
    return false;
  }
  // R2 takes a stream only with a known length, which a fixed-length stream states and enforces.
  let Ok(fixed) = worker::worker_sys::FixedLengthStream::new(length) else {
    console_error!("Firmware copy to {to}: no fixed-length stream");
    return false;
  };
  let options = StreamPipeOptions::new();
  options.set_signal(stop);
  // The put alone decides the outcome: it stores nothing short of every byte, and once it has
  // them a stop fails only the pipe, a rejection the unawaited future still handles.
  let _pipe = JsFuture::from(source.pipe_to_with_options(&fixed.writable(), &options));
  let mut put = bucket.put(to, fixed.readable()).sha256(digest);
  if let Some(pigeon) = bound {
    let metadata = HashMap::from([(BOUND_PIGEON_KEY.to_string(), pigeon.to_string())]);
    put = put.custom_metadata(metadata);
  }
  let stored = match put.execute().await {
    Ok(Some(stored)) => stored,
    Ok(None) => {
      console_error!("Firmware copy to {to}: the put stored nothing");
      return false;
    }
    Err(e) => {
      console_error!("Firmware copy to {to}: put error: {e}");
      return false;
    }
  };
  if stored.size() != size || stored.checksum().sha256.as_deref() != Some(&digest[..]) {
    console_error!("Firmware copy to {to}: stored size or sha256 differs from the image's");
    return false;
  }
  let elapsed_ms = Date::now().as_millis().saturating_sub(started);
  console_log!("Firmware copy {from} to {to}: {size} bytes in {elapsed_ms} ms");
  true
}

/// [`copy_object`] under [`COPY_LIMIT`]. A copy that passes the limit is stopped and then waited
/// for, because a put that already has every byte still lands: that counts as copied, so the
/// catalog row and the object agree.
async fn copy_in_time(
  bucket: &Bucket,
  from: &str,
  to: &str,
  sha256: &str,
  size: u64,
  bound: Option<&str>,
) -> bool {
  let stop = AbortController::default();
  let signal = stop.signal();
  let mut copy = pin!(copy_object(bucket, from, to, sha256, size, bound, &signal));
  if let Some(copied) = within(COPY_LIMIT, copy.as_mut()).await {
    return copied;
  }
  console_error!("Firmware copy to {to} passed its time limit and is being stopped");
  stop.abort();
  let Some(copied) = within(COPY_STOP_LIMIT, copy).await else {
    console_error!("Firmware copy to {to} did not stop, so its put may still land");
    return false;
  };
  copied
}

/// Inserts or updates this flock's row for an image, `None` when the row exists with another
/// binding: the fence repeats [`decide_upload`]'s rule in the write itself.
async fn write_catalog_row(
  tx: &tokio_postgres::Transaction<'_>,
  flock_id: &Uuid,
  version: &str,
  size: i64,
  sha256: &str,
  board: &str,
  bound: Option<&str>,
) -> Result<Option<FirmwareImage>> {
  let rows = tx
    .query_typed(
      "INSERT INTO flock_firmware (flock_id, version, size, sha256, board, bound_pigeon_id)
       VALUES ($1, $2, $3, $4, $5, $6)
       ON CONFLICT (flock_id, sha256) DO UPDATE SET
         version = EXCLUDED.version,
         board = EXCLUDED.board,
         uploaded_at = now()
       WHERE flock_firmware.bound_pigeon_id IS NOT DISTINCT FROM EXCLUDED.bound_pigeon_id
       RETURNING id, flock_id, version, size, sha256, board, bound_pigeon_id, uploaded_at;",
      &[
        (flock_id, Type::UUID),
        (&version, Type::TEXT),
        (&size, Type::INT8),
        (&sha256, Type::TEXT),
        (&board, Type::TEXT),
        (&bound, Type::TEXT),
      ],
    )
    .await
    .map_err(|e| {
      console_error!("Firmware catalog insert error: {e}");
      Error::RustError("Internal Server Error".into())
    })?;
  Ok(rows.first().map(image_from_row))
}

/// Catalogues a staged upload under the image's lock: the facts are read, [`decide_upload`]
/// rules, the staged bytes are copied to the image's own key with the decided metadata
/// ([`copy_object`]), then the row is written through a fence that refuses a changed binding and
/// the transaction commits. The copy is skipped when that object is already stored as decided
/// ([`needs_put`]). Content-addressed by `(flock_id, sha256)`: re-uploading the same bytes to
/// the same flock, even under another `version` label, updates that row in place, and identical
/// bytes in any flock share one R2 object. A failed copy writes no row; a failed row or
/// commit after it leaves bytes with no new row, which no device is pointed at.
///
/// The body is always read and hashed first, known bytes included: a caller who knew only
/// another tenant's sha256 could otherwise catalogue that image.
pub async fn upload_firmware(
  client: &mut Client,
  bucket: &Bucket,
  flock_id_str: &str,
  version: &str,
  board: &str,
  bound: Option<&str>,
  staged: &Staged,
) -> Result<std::result::Result<FirmwareImage, Refusal>> {
  ensure_flock_firmware_table(client).await?;
  crate::helpers::flock_config::ensure_flock_config_columns(client).await?;
  let flock_uuid = Uuid::parse_str(flock_id_str)
    .map_err(|e| Error::RustError(format!("Invalid flock_id format: {e}")))?;
  let sha256 = staged.sha256.as_str();
  let Some(lock_key) = catalog_lock_key(sha256) else {
    return Err(Error::RustError("sha256 is not hex".into()));
  };
  let Ok(size) = i64::try_from(staged.size) else {
    return Err(Error::RustError("image size is out of range".into()));
  };
  let object_key = firmware_object_key(sha256);

  let tx = begin_catalog(client).await?;
  let outcome = async {
    if !lock_catalog_image(&tx, lock_key).await? {
      return Ok(Err(refusal(IMAGE_BUSY.0, IMAGE_BUSY.1)));
    }
    limit_copy_idle(&tx).await?;
    let Ok(stored) = head_stored(bucket, &object_key).await else {
      return Ok(Err(refusal(500, STORAGE_FAILED)));
    };
    let stored = stored
      .as_ref()
      .map(|(binding, size)| (binding.as_deref(), *size));
    let r2_bound = stored.and_then(|(binding, _)| binding);
    let facts = read_catalog_facts(&tx, &flock_uuid, sha256, bound).await?;
    if let Err(refused) = decide_upload(&facts, r2_bound, bound) {
      return Ok(Err(refused));
    }

    // The row key-shares its flock and pigeon until the commit, so writing it before the copy
    // would hold up a flock config save or a delete for as long as the copy takes.
    if needs_put(stored, bound, staged.size)
      && !copy_in_time(bucket, &staged.key, &object_key, sha256, staged.size, bound).await
    {
      return Ok(Err(refusal(500, STORAGE_FAILED)));
    }

    let Some(image) =
      write_catalog_row(&tx, &flock_uuid, version, size, sha256, board, bound).await?
    else {
      return Ok(Err(refusal(
        409,
        "Conflict: this image's binding differs from the upload's; read the catalog again",
      )));
    };

    Ok::<_, Error>(Ok(image))
  }
  .await;
  end_catalog(tx, outcome).await
}

/// Binds this flock's catalog row `firmware_id` to `pigeon_id` under the image's lock, by
/// [`decide_bind`]. The object is copied onto itself with the metadata ([`copy_object`]), R2
/// checking the bytes against the row's sha256, since R2 has no metadata-only update.
/// `Ok(Ok(None))` is an unknown row.
pub async fn bind_firmware(
  client: &mut Client,
  bucket: &Bucket,
  flock_id: &Uuid,
  firmware_id: &Uuid,
  pigeon_id: &str,
) -> Result<std::result::Result<Option<FirmwareImage>, Refusal>> {
  ensure_flock_firmware_table(client).await?;
  crate::helpers::flock_config::ensure_flock_config_columns(client).await?;
  let tx = begin_catalog(client).await?;
  let outcome = async {
    // The lock's key is the row's sha256, so it is read first and the row read again after.
    let Some(sha256) = catalog_row_sha(&tx, flock_id, firmware_id).await? else {
      return Ok(Ok(None));
    };
    let Some(lock_key) = catalog_lock_key(&sha256) else {
      return Err(Error::RustError("catalog sha256 is not hex".into()));
    };
    if !lock_catalog_image(&tx, lock_key).await? {
      return Ok(Err(refusal(IMAGE_BUSY.0, IMAGE_BUSY.1)));
    }
    limit_copy_idle(&tx).await?;
    let rows = tx
      .query_typed(
        "SELECT id, flock_id, version, size, sha256, board, bound_pigeon_id, uploaded_at,
           now() AS read_at
         FROM flock_firmware WHERE id = $1 AND flock_id = $2;",
        &[(firmware_id, Type::UUID), (flock_id, Type::UUID)],
      )
      .await
      .map_err(|e| {
        console_error!("Firmware bind read error: {e}");
        Error::RustError("Internal Server Error".into())
      })?;
    let Some(current) = rows.first().map(image_from_row) else {
      return Ok(Ok(None));
    };

    let object_key = firmware_object_key(&sha256);
    let Ok(stored) = head_stored(bucket, &object_key).await else {
      return Ok(Err(refusal(500, STORAGE_FAILED)));
    };
    let r2 = stored.map(|(bound, _)| bound);
    let facts = read_catalog_facts(&tx, flock_id, &sha256, Some(pigeon_id)).await?;
    let plan = match decide_bind(
      &facts,
      current.bound_pigeon_id.as_deref(),
      r2.as_ref().map(Option::as_deref),
      pigeon_id,
    ) {
      Ok(plan) => plan,
      Err(refused) => return Ok(Err(refused)),
    };

    let image = match plan {
      BindPlan::Done => return Ok(Ok(Some(current))),
      BindPlan::Repair => current,
      BindPlan::Bind => {
        let rows = tx
          .query_typed(
            "UPDATE flock_firmware SET bound_pigeon_id = $3
             WHERE id = $1 AND flock_id = $2 AND bound_pigeon_id IS NULL
             RETURNING id, flock_id, version, size, sha256, board, bound_pigeon_id, uploaded_at;",
            &[
              (firmware_id, Type::UUID),
              (flock_id, Type::UUID),
              (&pigeon_id, Type::TEXT),
            ],
          )
          .await
          .map_err(|e| {
            console_error!("Firmware bind write error: {e}");
            Error::RustError("Internal Server Error".into())
          })?;
        let Some(row) = rows.first() else {
          return Ok(Err(refusal(409, BOUND_ELSEWHERE)));
        };
        image_from_row(row)
      }
    };

    let Ok(size) = u64::try_from(image.size) else {
      console_error!("Firmware bind: the row for {object_key} has a negative size");
      return Ok(Err(refusal(500, STORAGE_FAILED)));
    };
    let bound = Some(pigeon_id);
    if !copy_in_time(bucket, &object_key, &object_key, &sha256, size, bound).await {
      return Ok(Err(refusal(500, STORAGE_FAILED)));
    }
    Ok::<_, Error>(Ok(Some(image)))
  }
  .await;
  end_catalog(tx, outcome).await
}

/// The sha256 of this flock's catalog row `firmware_id`, `None` for none. Inside the write's
/// transaction and carrying `now()`, so a row deleted a moment ago is not found.
async fn catalog_row_sha(
  tx: &tokio_postgres::Transaction<'_>,
  flock_id: &Uuid,
  firmware_id: &Uuid,
) -> Result<Option<String>> {
  let rows = tx
    .query_typed(
      "SELECT sha256, now() AS read_at FROM flock_firmware WHERE id = $1 AND flock_id = $2;",
      &[(firmware_id, Type::UUID), (flock_id, Type::UUID)],
    )
    .await
    .map_err(|e| {
      console_error!("Firmware catalog row read error: {e}");
      Error::RustError("Internal Server Error".into())
    })?;
  Ok(rows.first().map(|row| row.get("sha256")))
}

/// What still names an image as one of its catalog rows is deleted, from the delete's own
/// `RETURNING`, whose subqueries see the rows as they were before it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DeleteFacts {
  /// Names of this flock's pigeons whose target is the image.
  pub flock_targets: Vec<String>,
  /// How many pigeons outside this flock target it.
  pub other_targets: i64,
  /// Whether this flock's layer names it.
  pub flock_layer: bool,
  /// How many other flocks' layers name it.
  pub other_layers: i64,
  /// How many other catalog rows, in any flock, hold the same bytes.
  pub other_rows: i64,
}

/// Whether a catalog row may be deleted, and `Ok(true)` when its bytes go too. This flock's
/// pigeons and layer always hold it. Pigeons elsewhere download by sha256, not through this row,
/// so they hold it only when it is the last row and its bytes would go.
pub fn decide_delete(facts: &DeleteFacts) -> std::result::Result<bool, Refusal> {
  if !facts.flock_targets.is_empty() || facts.flock_layer {
    let list = target_list(&facts.flock_targets, facts.flock_layer, 0);
    return Err(still_targeted(&list, "assign another image first"));
  }
  let last = facts.other_rows == 0;
  if last && facts.other_targets + facts.other_layers > 0 {
    return Err(refusal(
      409,
      "Conflict: pigeons outside this flock still download this image",
    ));
  }
  Ok(last)
}

/// Deletes this flock's row `firmware_id` inside `tx` and answers what still names its bytes,
/// `None` for no such row.
async fn delete_catalog_row(
  tx: &tokio_postgres::Transaction<'_>,
  flock_id: &Uuid,
  firmware_id: &Uuid,
) -> Result<Option<DeleteFacts>> {
  let rows = tx
    .query_typed(
      "DELETE FROM flock_firmware WHERE id = $1 AND flock_id = $2
       RETURNING
         (SELECT COALESCE(json_agg(COALESCE(p.name, p.id) ORDER BY p.name), '[]')::text
          FROM pigeon_shadow s JOIN pigeons p ON p.id = s.id
          WHERE p.flock_id = $2
            AND s.target_config #>> '{firmware,sha256}' = flock_firmware.sha256)
           AS flock_targets,
         (SELECT count(*) FROM pigeon_shadow s JOIN pigeons p ON p.id = s.id
          WHERE p.flock_id <> $2
            AND s.target_config #>> '{firmware,sha256}' = flock_firmware.sha256)
           AS other_targets,
         EXISTS (SELECT 1 FROM flocks f WHERE f.id = $2
           AND f.target_config #>> '{firmware,sha256}' = flock_firmware.sha256) AS flock_layer,
         (SELECT count(*) FROM flocks f WHERE f.id <> $2
           AND f.target_config #>> '{firmware,sha256}' = flock_firmware.sha256) AS other_layers,
         (SELECT count(*) FROM flock_firmware o
          WHERE o.sha256 = flock_firmware.sha256 AND o.id <> flock_firmware.id) AS other_rows;",
      &[(firmware_id, Type::UUID), (flock_id, Type::UUID)],
    )
    .await
    .map_err(|e| {
      console_error!("Firmware catalog delete error: {e}");
      Error::RustError("Internal Server Error".into())
    })?;
  let Some(row) = rows.first() else {
    return Ok(None);
  };
  let targets_text: String = row.get("flock_targets");
  Ok(Some(DeleteFacts {
    flock_targets: serde_json::from_str(&targets_text)
      .map_err(|e| Error::RustError(e.to_string()))?,
    other_targets: row.get("other_targets"),
    flock_layer: row.get("flock_layer"),
    other_layers: row.get("other_layers"),
    other_rows: row.get("other_rows"),
  }))
}

/// Deletes this flock's catalog row `firmware_id` under its image's lock, by [`decide_delete`],
/// and commits. When no other row anywhere held the bytes, the R2 object goes after the commit
/// ([`remove_unheld_bytes`]): bytes deleted before a commit that then failed would leave a row
/// an assign passes and a device cannot download. `Ok(Ok(None))` is an unknown row.
pub async fn delete_firmware(
  client: &mut Client,
  bucket: &Bucket,
  flock_id: &Uuid,
  firmware_id: &Uuid,
) -> Result<std::result::Result<Option<()>, Refusal>> {
  ensure_flock_firmware_table(client).await?;
  crate::helpers::flock_config::ensure_flock_config_columns(client).await?;
  let tx = begin_catalog(client).await?;
  let outcome = async {
    let Some(sha256) = catalog_row_sha(&tx, flock_id, firmware_id).await? else {
      return Ok(Ok(None));
    };
    let Some(lock_key) = catalog_lock_key(&sha256) else {
      return Err(Error::RustError("catalog sha256 is not hex".into()));
    };
    if !lock_catalog_image(&tx, lock_key).await? {
      return Ok(Err(refusal(IMAGE_BUSY.0, IMAGE_BUSY.1)));
    }
    let Some(facts) = delete_catalog_row(&tx, flock_id, firmware_id).await? else {
      return Ok(Ok(None));
    };
    match decide_delete(&facts) {
      Ok(remove_bytes) => Ok::<_, Error>(Ok(Some((sha256, lock_key, remove_bytes)))),
      Err(refused) => Ok(Err(refused)),
    }
  }
  .await;
  match end_catalog(tx, outcome).await? {
    Ok(Some((sha256, lock_key, true))) => {
      remove_unheld_bytes(client, bucket, &sha256, lock_key).await;
      Ok(Ok(Some(())))
    }
    Ok(Some(_)) => Ok(Ok(Some(()))),
    Ok(None) => Ok(Ok(None)),
    Err(refused) => Ok(Err(refused)),
  }
}

/// Whether any catalog row, in any flock, holds the bytes `sha256` names.
async fn bytes_held(tx: &Transaction<'_>, sha256: &str) -> Result<bool> {
  let row = tx
    .query_typed_one(
      "SELECT EXISTS (SELECT 1 FROM flock_firmware WHERE sha256 = $1) AS held, now() AS read_at;",
      &[(&sha256, Type::TEXT)],
    )
    .await
    .map_err(|e| {
      console_error!("Firmware bytes check error: {e}");
      Error::RustError("Internal Server Error".into())
    })?;
  Ok(row.get("held"))
}

/// The second step of a delete that removed the last row of some bytes: under the image's lock
/// again, the R2 object goes unless an upload stored a row for the bytes in between. A failure
/// here leaves bytes no row names, which no assign can reach, so it is logged, not answered.
async fn remove_unheld_bytes(client: &mut Client, bucket: &Bucket, sha256: &str, lock_key: i64) {
  let object_key = firmware_object_key(sha256);
  let Ok(tx) = begin_catalog(client).await else {
    console_error!("Firmware delete: {object_key} kept, no transaction");
    return;
  };
  let removed = async {
    if !lock_catalog_image(&tx, lock_key).await? {
      return Ok(Err("its lock timed out"));
    }
    if bytes_held(&tx, sha256).await? {
      return Ok(Err("a row holds it again"));
    }
    if let Err(e) = bucket.delete(&object_key).await {
      console_error!("Firmware object delete error for {object_key}: {e}");
      return Ok(Err("R2 refused the delete"));
    }
    Ok::<_, Error>(Ok(()))
  }
  .await;
  match end_catalog(tx, removed).await {
    Ok(Ok(())) => {}
    Ok(Err(why)) => console_error!("Firmware delete: {object_key} kept, {why}"),
    Err(e) => console_error!("Firmware delete: {object_key} kept: {e}"),
  }
}

/// Backs `GET /pigeons/:pigeon_id/firmware`: the rows of the pigeon's flock it may take, unbound
/// or bound to it, newest first. One statement through the Postgres mirror's flock, so a row
/// bound to another pigeon is never sent; `now()` keeps a fresh bind from being hidden by
/// Hyperdrive's cache. Takes the pigeon's `PigeonAccess` proof, as the other pigeon reads do.
pub async fn list_pigeon_firmware(
  client: &Client,
  access: &crate::helpers::PigeonAccess,
) -> Result<Vec<FirmwareImage>> {
  ensure_flock_firmware_table(client).await?;
  let pigeon_id = access.pigeon_id();
  let rows = client
    .query_typed(
      "SELECT ff.id, ff.flock_id, ff.version, ff.size, ff.sha256, ff.board, ff.bound_pigeon_id,
         ff.uploaded_at, now() AS read_at
       FROM pigeons p JOIN flock_firmware ff ON ff.flock_id = p.flock_id
       WHERE p.id = $1 AND (ff.bound_pigeon_id IS NULL OR ff.bound_pigeon_id = $1)
       ORDER BY ff.uploaded_at DESC;",
      &[(&pigeon_id, Type::TEXT)],
    )
    .await
    .map_err(|e| {
      console_error!("Pigeon firmware list error: {e}");
      Error::RustError("Internal Server Error".into())
    })?;
  Ok(rows.iter().map(image_from_row).collect())
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::collections::HashMap;

  const BOARD: &str = "circuitdojo_feather/nrf9160/ns";

  fn entry(board: Option<&str>, bound: Option<&str>) -> CatalogEntry {
    CatalogEntry {
      board: board.map(str::to_string),
      bound_pigeon_id: bound.map(str::to_string),
    }
  }

  #[test]
  fn an_image_bound_to_this_pigeon_is_assignable() {
    let own = entry(Some(BOARD), Some("p1"));
    assert_eq!(assign_check(Some(&own), Some(BOARD), "p1"), Ok(()));
  }

  #[test]
  fn an_image_bound_to_another_pigeon_is_refused() {
    let other = entry(Some(BOARD), Some("p2"));
    assert_eq!(
      assign_check(Some(&other), Some(BOARD), "p1"),
      Err(BOUND_TO_ANOTHER)
    );
  }

  #[test]
  fn an_unbound_image_keeps_the_board_rule() {
    let unbound = entry(Some(BOARD), None);
    assert_eq!(assign_check(Some(&unbound), Some(BOARD), "p1"), Ok(()));
    let status = |e: Option<&CatalogEntry>, board| assign_check(e, board, "p1").unwrap_err().0;
    assert_eq!(
      status(Some(&unbound), Some("esp32c6_devkitc/esp32c6/hpcore")),
      400
    );
    assert_eq!(status(Some(&unbound), None), 400);
    assert_eq!(status(Some(&entry(None, None)), Some(BOARD)), 400);
  }

  // The orderings of an assign against a delete or a bind of the same image. Each holds the
  // image's catalog lock, so the second sees the first's committed result; these are the
  // decisions it then makes.

  #[test]
  fn an_assign_after_a_delete_finds_no_row_and_says_what_to_do() {
    assert_eq!(assign_check(None, Some(BOARD), "p1"), Err(NOT_IN_CATALOG));
    assert_eq!(assign_check(None, None, "p1"), Err(NOT_IN_CATALOG));
    assert!(
      NOT_IN_CATALOG
        .1
        .contains("upload it there or pick another image")
    );
  }

  #[test]
  fn a_delete_after_an_assign_is_refused_naming_the_pigeon() {
    let (code, message) = decide_delete(&DeleteFacts {
      flock_targets: vec!["devstack170 A".to_string()],
      other_rows: 0,
      ..DeleteFacts::default()
    })
    .unwrap_err();
    assert_eq!(code, 409);
    assert_eq!(
      message,
      "Conflict: still the firmware target of devstack170 A; assign another image first"
    );
  }

  #[test]
  fn an_assign_after_a_bind_to_another_pigeon_is_refused() {
    let bound = entry(Some(BOARD), Some("pA"));
    assert_eq!(
      assign_check(Some(&bound), Some(BOARD), "pB"),
      Err(BOUND_TO_ANOTHER)
    );
    assert!(BOUND_TO_ANOTHER.1.contains("pick another image"));
  }

  #[test]
  fn a_bind_after_an_assign_to_another_pigeon_is_refused_naming_it() {
    let targeted = CatalogFacts {
      this_row: Some(None),
      pigeon_in_flock: true,
      flock_targets: vec!["devstack170 B".to_string()],
      ..CatalogFacts::default()
    };
    let (code, message) = decide_bind(&targeted, None, Some(None), "pA").unwrap_err();
    assert_eq!(code, 409);
    assert_eq!(
      message,
      "Conflict: still the firmware target of devstack170 B; assign them another image before \
       binding it"
    );
  }

  #[test]
  fn a_board_mismatch_is_named_before_the_binding() {
    let other = entry(Some("esp32c6_devkitc/esp32c6/hpcore"), Some("p2"));
    assert_eq!(
      assign_check(Some(&other), Some(BOARD), "p1").unwrap_err().0,
      400
    );
  }

  fn meta(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
      .iter()
      .map(|(k, v)| (k.to_string(), v.to_string()))
      .collect()
  }

  #[test]
  fn an_object_with_no_binding_serves_anyone() {
    assert!(serves(Some(&meta(&[])), "p1"));
    assert!(serves(Some(&meta(&[("other", "p2")])), "p1"));
  }

  #[test]
  fn a_bound_object_serves_its_own_pigeon_only() {
    let bound = meta(&[(BOUND_PIGEON_KEY, "p1")]);
    assert!(serves(Some(&bound), "p1"));
    assert!(!serves(Some(&bound), "p2"));
  }

  #[test]
  fn unreadable_metadata_serves_nobody() {
    assert!(!serves(None, "p1"));
  }

  #[test]
  fn a_refused_download_is_not_a_credential_refusal() {
    assert_eq!(
      NOT_SERVED.0, 404,
      "loft maps 403 to CoAP 4.03, and pigeon holds every request on it"
    );
  }

  const ABC_SHA256: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

  #[test]
  fn a_missing_length_is_refused_before_the_body() {
    assert_eq!(
      declared_length(None, 100),
      Err((
        411,
        "Length Required: send the image with a Content-Length header"
      ))
    );
  }

  #[test]
  fn a_length_must_be_digits() {
    for header in ["", "abc", "-1", "+5", "1e3", "5, 5", " 5", "5 "] {
      assert_eq!(
        declared_length(Some(header), 100),
        Err((400, "Bad Request: Content-Length is not a number")),
        "{header:?}"
      );
    }
  }

  #[test]
  fn an_empty_or_oversize_length_is_refused() {
    let cap = capsules::MAX_FIRMWARE_BYTES as u64;
    assert_eq!(
      declared_length(Some("0"), cap),
      Err((400, "Bad Request: Empty firmware image"))
    );
    assert_eq!(declared_length(Some("1"), cap), Ok(1));
    assert_eq!(declared_length(Some("100000000"), cap), Ok(cap));
    let too_large = Err((413, "Payload Too Large: Firmware image exceeds size cap"));
    assert_eq!(declared_length(Some("100000001"), cap), too_large);
    let overflows_u64 = "9".repeat(30);
    assert_eq!(declared_length(Some(&overflows_u64), cap), too_large);
  }

  fn intake_of(chunks: &[&[u8]]) -> Intake {
    let mut intake = Intake::default();
    for chunk in chunks {
      intake.take(chunk);
    }
    intake
  }

  #[test]
  fn the_intake_hashes_any_chunking_alike() {
    assert_eq!(intake_of(&[b"abc"]).finish(3).as_deref(), Some(ABC_SHA256));
    assert_eq!(
      intake_of(&[b"a", b"", b"bc"]).finish(3).as_deref(),
      Some(ABC_SHA256)
    );
    let whole: Vec<u8> = (0..=255u8).cycle().take(10_000).collect();
    let (head, rest) = whole.split_at(1);
    let (middle, tail) = rest.split_at(4096);
    assert_eq!(
      intake_of(&[head, middle, tail]).finish(10_000),
      Some("3421d9aa928a94decb191ab8e8b76c1d8434bf602c5b3ba10ad42f54c8199c34".to_string())
    );
  }

  #[test]
  fn a_short_long_or_broken_intake_has_no_digest() {
    assert_eq!(intake_of(&[b"abc"]).finish(4), None, "short");
    assert_eq!(intake_of(&[b"abc"]).finish(2), None, "long");
    let mut broken = intake_of(&[b"abc"]);
    broken.fail();
    assert_eq!(broken.finish(3), None);
    let mut broken_then_fed = Intake::default();
    broken_then_fed.fail();
    broken_then_fed.take(b"abc");
    assert_eq!(broken_then_fed.finish(3), None);
  }

  #[test]
  fn hex_round_trips_and_refuses_non_digests() {
    let digest: [u8; 32] = std::array::from_fn(|at| (at as u8).wrapping_mul(37));
    let hex = hex_lower(&digest);
    assert_eq!(hex.len(), 64);
    assert_eq!(digest_bytes(&hex), Some(digest));
    assert_eq!(hex_lower(&[0x00, 0x0f, 0xa0, 0xff]), "000fa0ff");

    assert_eq!(digest_bytes(&hex[..63]), None);
    assert_eq!(digest_bytes(&[hex.as_str(), "0"].concat()), None);
    assert_eq!(digest_bytes(&hex.to_uppercase()), None);
    assert_eq!(digest_bytes(&["g", &hex[1..]].concat()), None);
    assert_eq!(digest_bytes(&["0g", &hex[2..]].concat()), None);
    let multi_byte = "\u{e9}".repeat(32);
    assert_eq!(multi_byte.len(), 64);
    assert_eq!(digest_bytes(&multi_byte), None);
  }

  #[test]
  fn sha256_hex_matches_the_known_vector() {
    assert_eq!(sha256_hex(b"abc"), ABC_SHA256);
  }

  #[test]
  fn a_staging_key_stays_out_of_served_prefixes() {
    let key = staging_key();
    assert!(key.starts_with("incoming/"));
    assert!(!firmware_object_key(ABC_SHA256).starts_with(STAGING_PREFIX));
    assert_eq!(key.len(), 45);
    assert_eq!(key.len(), key.capacity());
    assert_ne!(key, staging_key());
  }

  #[test]
  fn the_final_object_is_written_only_when_it_differs() {
    assert!(needs_put(None, None, 10), "no object");
    assert!(!needs_put(Some((None, 10)), None, 10));
    assert!(!needs_put(Some((Some("p1"), 10)), Some("p1"), 10));
    assert!(needs_put(Some((None, 9)), None, 10), "another size");
    assert!(
      needs_put(Some((None, 10)), Some("p1"), 10),
      "metadata to add"
    );
    assert!(
      needs_put(Some((Some("p1"), 10)), None, 10),
      "metadata to drop"
    );
    assert!(needs_put(Some((Some("p1"), 10)), Some("p2"), 10));
  }

  #[test]
  fn the_nidd_cap_stays_below_the_upload_cap() {
    use crate::helpers::nidd::NIDD_FOTA_MAX_IMAGE_BYTES;
    assert_eq!(NIDD_FOTA_MAX_IMAGE_BYTES, 2 * 1024 * 1024);
    assert!((NIDD_FOTA_MAX_IMAGE_BYTES as usize) < capsules::MAX_FIRMWARE_BYTES);
  }

  fn facts() -> CatalogFacts {
    CatalogFacts {
      pigeon_in_flock: true,
      ..CatalogFacts::default()
    }
  }

  fn bound(id: &str) -> Option<String> {
    Some(id.to_string())
  }

  fn status<T: std::fmt::Debug>(result: std::result::Result<T, Refusal>) -> u16 {
    result.unwrap_err().0
  }

  #[test]
  fn a_new_upload_unbound_or_bound_to_a_member_is_written() {
    assert_eq!(decide_upload(&facts(), None, None), Ok(()));
    assert_eq!(decide_upload(&facts(), None, Some("p1")), Ok(()));
  }

  #[test]
  fn an_upload_binding_must_name_a_pigeon_of_this_flock() {
    assert_eq!(status(decide_upload(&facts(), None, Some(""))), 400);
    let outsider = CatalogFacts {
      pigeon_in_flock: false,
      ..facts()
    };
    assert_eq!(status(decide_upload(&outsider, None, Some("p9"))), 400);
  }

  #[test]
  fn a_re_upload_keeps_exactly_the_binding_the_bytes_carry() {
    let held = CatalogFacts {
      this_row: Some(bound("p1")),
      ..facts()
    };
    assert_eq!(decide_upload(&held, Some("p1"), Some("p1")), Ok(()));
    assert_eq!(
      decide_upload(&held, Some("p1"), None),
      Err(refusal(
        409,
        "Conflict: this image is built for one pigeon only; upload it bound to that pigeon"
      )),
      "drop"
    );
    assert_eq!(
      status(decide_upload(&held, Some("p1"), Some("p2"))),
      409,
      "move"
    );
    let unbound = CatalogFacts {
      this_row: Some(None),
      ..facts()
    };
    assert_eq!(decide_upload(&unbound, None, None), Ok(()));
    assert_eq!(
      decide_upload(&unbound, None, Some("p1")),
      Err(refusal(
        409,
        "Conflict: this image is already in this flock's catalog unbound; bind it with \
         \"Bind to this pigeon\" on its row in the pigeon's Firmware list (API: PUT \
         /flocks/:flock_id/firmware/:firmware_id/binding), or delete it and upload again"
      )),
      "add"
    );
  }

  #[test]
  fn a_binding_cannot_be_added_to_bytes_another_flock_holds_unbound() {
    let elsewhere = CatalogFacts {
      other_rows: vec![None],
      ..facts()
    };
    assert_eq!(
      decide_upload(&elsewhere, None, Some("p1")),
      Err((
        409,
        "Conflict: another flock's catalog holds these bytes unbound; upload a different build"
          .to_string()
      ))
    );
    assert_eq!(decide_upload(&elsewhere, None, None), Ok(()));
  }

  #[test]
  fn bytes_bound_in_another_flock_to_the_same_pigeon_may_follow_it() {
    let moved = CatalogFacts {
      other_rows: vec![bound("p1")],
      ..facts()
    };
    assert_eq!(decide_upload(&moved, Some("p1"), Some("p1")), Ok(()));
    assert_eq!(status(decide_upload(&moved, Some("p1"), None)), 409);
  }

  #[test]
  fn a_new_binding_is_refused_while_others_target_the_bytes() {
    let targeted = CatalogFacts {
      flock_targets: vec!["Sign 73".to_string()],
      ..facts()
    };
    assert_eq!(status(decide_upload(&targeted, None, Some("p1"))), 409);
    let outside = CatalogFacts {
      other_targets: 1,
      ..facts()
    };
    assert_eq!(status(decide_upload(&outside, None, Some("p1"))), 409);
    let layer = CatalogFacts {
      flock_layer: true,
      ..facts()
    };
    assert_eq!(status(decide_upload(&layer, None, Some("p1"))), 409);
    let other_layer = CatalogFacts {
      other_layers: 1,
      ..facts()
    };
    assert_eq!(status(decide_upload(&other_layer, None, Some("p1"))), 409);
    assert_eq!(
      decide_upload(&targeted, None, None),
      Ok(()),
      "unbound is today's upload"
    );
  }

  #[test]
  fn bytes_whose_object_alone_is_bound_stay_bound() {
    assert_eq!(status(decide_upload(&facts(), Some("p1"), None)), 409);
    assert_eq!(status(decide_upload(&facts(), Some("p1"), Some("p2"))), 409);
    assert_eq!(decide_upload(&facts(), Some("p1"), Some("p1")), Ok(()));
  }

  #[test]
  fn rows_and_metadata_that_disagree_write_nothing() {
    let unbound = CatalogFacts {
      this_row: Some(None),
      ..facts()
    };
    assert_eq!(status(decide_upload(&unbound, Some("p2"), None)), 500);
    let split = CatalogFacts {
      this_row: Some(bound("p1")),
      other_rows: vec![bound("p2")],
      ..facts()
    };
    assert_eq!(status(decide_upload(&split, None, Some("p1"))), 500);
    let held = CatalogFacts {
      this_row: Some(bound("p1")),
      ..facts()
    };
    assert_eq!(status(decide_upload(&held, Some("p2"), Some("p1"))), 500);
  }

  #[test]
  fn metadata_an_older_dovecote_stripped_is_put_back_by_the_same_binding() {
    let held = CatalogFacts {
      this_row: Some(bound("p1")),
      ..facts()
    };
    assert_eq!(decide_upload(&held, None, Some("p1")), Ok(()));
    assert_eq!(status(decide_upload(&held, None, None)), 409);
  }

  fn unbound_row() -> CatalogFacts {
    CatalogFacts {
      this_row: Some(None),
      ..facts()
    }
  }

  #[test]
  fn an_unbound_row_binds_to_a_member() {
    assert_eq!(
      decide_bind(&unbound_row(), None, Some(None), "p1"),
      Ok(BindPlan::Bind)
    );
  }

  #[test]
  fn binding_again_to_the_same_pigeon_writes_only_to_repair() {
    let held = CatalogFacts {
      this_row: Some(bound("p1")),
      ..facts()
    };
    assert_eq!(
      decide_bind(&held, Some("p1"), Some(Some("p1")), "p1"),
      Ok(BindPlan::Done)
    );
    assert_eq!(
      decide_bind(&held, Some("p1"), Some(None), "p1"),
      Ok(BindPlan::Repair)
    );
    assert_eq!(
      status(decide_bind(&held, Some("p1"), Some(Some("p2")), "p1")),
      500
    );
  }

  #[test]
  fn a_bound_row_never_moves() {
    let held = CatalogFacts {
      this_row: Some(bound("p2")),
      ..facts()
    };
    assert_eq!(
      decide_bind(&held, Some("p2"), Some(Some("p2")), "p1"),
      Err((
        409,
        "Conflict: this image was just bound to another pigeon; close and reopen the list"
          .to_string()
      ))
    );
  }

  #[test]
  fn a_bind_is_refused_when_it_would_strand_others() {
    let outsider = CatalogFacts {
      pigeon_in_flock: false,
      ..unbound_row()
    };
    assert_eq!(status(decide_bind(&outsider, None, Some(None), "p9")), 400);
    let elsewhere = CatalogFacts {
      other_rows: vec![None],
      ..unbound_row()
    };
    assert_eq!(status(decide_bind(&elsewhere, None, Some(None), "p1")), 409);
    let layer = CatalogFacts {
      flock_layer: true,
      ..unbound_row()
    };
    let (code, message) = decide_bind(&layer, None, Some(None), "p1").unwrap_err();
    assert_eq!(code, 409);
    assert!(message.contains("this flock's config"), "{message}");
  }

  #[test]
  fn a_bind_refusal_names_who_still_targets_the_image() {
    let targeted = CatalogFacts {
      flock_targets: vec!["Sign 73".to_string()],
      other_targets: 1,
      ..unbound_row()
    };
    let (code, message) = decide_bind(&targeted, None, Some(None), "p1").unwrap_err();
    assert_eq!(code, 409);
    assert!(
      message.starts_with("Conflict: still the firmware target of Sign 73 and 1 pigeon outside"),
      "{message}"
    );
  }

  #[test]
  fn a_bind_after_a_member_takes_the_flock_layer_is_refused_naming_the_member() {
    // A member's apply mirrors its target under the image's lock, so the bind reads it.
    let taken = CatalogFacts {
      flock_targets: vec!["Lobby".to_string()],
      flock_layer: true,
      ..unbound_row()
    };
    assert_eq!(
      decide_bind(&taken, None, Some(None), "p1"),
      Err((
        409,
        "Conflict: still the firmware target of Lobby and this flock's config; assign them \
         another image before binding it"
          .to_string()
      ))
    );
    let layer_moved_on = CatalogFacts {
      flock_layer: false,
      ..taken
    };
    assert_eq!(
      decide_bind(&layer_moved_on, None, Some(None), "p1"),
      Err((
        409,
        "Conflict: still the firmware target of Lobby; assign them another image before \
         binding it"
          .to_string()
      ))
    );
  }

  #[test]
  fn a_bind_needs_the_stored_bytes_and_agreeing_metadata() {
    // A bound upload of an unbound row is refused, so the way back is an unbound one first.
    assert_eq!(
      decide_bind(&unbound_row(), None, None, "p1").unwrap_err(),
      (
        409,
        "Conflict: the image's bytes are missing from storage; upload it again with \"Built for \
         this pigeon only\" unchecked, then bind it"
          .to_string()
      )
    );
    assert_eq!(
      status(decide_bind(&unbound_row(), None, Some(Some("p2")), "p1")),
      500
    );
    assert_eq!(
      decide_bind(&unbound_row(), None, Some(Some("p1")), "p1"),
      Ok(BindPlan::Bind)
    );
  }

  #[test]
  fn an_image_nothing_names_is_deleted_with_its_last_bytes() {
    assert_eq!(decide_delete(&DeleteFacts::default()), Ok(true));
    let shared = DeleteFacts {
      other_rows: 1,
      ..DeleteFacts::default()
    };
    assert_eq!(
      decide_delete(&shared),
      Ok(false),
      "another row keeps the bytes"
    );
  }

  #[test]
  fn an_upload_after_a_delete_removed_the_last_bytes_stores_them_afresh() {
    assert_eq!(
      decide_delete(&DeleteFacts::default()),
      Ok(true),
      "the bytes go"
    );
    // The upload then finds no row, no target and no object: whatever binding the deleted row
    // had went with it, so the bytes are written again unbound or bound to any member.
    assert_eq!(decide_upload(&facts(), None, None), Ok(()));
    assert_eq!(decide_upload(&facts(), None, Some("p2")), Ok(()));
  }

  #[test]
  fn a_delete_is_refused_while_this_flock_names_the_image() {
    let targeted = DeleteFacts {
      flock_targets: vec!["Sign 73".to_string()],
      other_rows: 1,
      ..DeleteFacts::default()
    };
    let (code, message) = decide_delete(&targeted).unwrap_err();
    assert_eq!(code, 409);
    assert_eq!(
      message,
      "Conflict: still the firmware target of Sign 73; assign another image first"
    );
    let layer = DeleteFacts {
      flock_layer: true,
      other_rows: 1,
      ..DeleteFacts::default()
    };
    let (code, message) = decide_delete(&layer).unwrap_err();
    assert_eq!(code, 409);
    assert!(message.contains("this flock's config"), "{message}");
  }

  #[test]
  fn pigeons_elsewhere_hold_only_the_last_row() {
    let outside = DeleteFacts {
      other_targets: 1,
      ..DeleteFacts::default()
    };
    assert_eq!(status(decide_delete(&outside)), 409);
    let other_layer = DeleteFacts {
      other_layers: 1,
      ..DeleteFacts::default()
    };
    assert_eq!(status(decide_delete(&other_layer)), 409);
    let shared = DeleteFacts {
      other_targets: 1,
      other_rows: 1,
      ..DeleteFacts::default()
    };
    assert_eq!(decide_delete(&shared), Ok(false));
  }

  #[test]
  fn a_delete_refusal_names_at_most_five_pigeons() {
    let crowd = DeleteFacts {
      flock_targets: (1..=8).map(|n| n.to_string()).collect(),
      ..DeleteFacts::default()
    };
    let (_, message) = decide_delete(&crowd).unwrap_err();
    assert!(message.contains("1, 2, 3, 4, 5 and 3 more;"), "{message}");
    assert!(!message.contains('6'), "{message}");
  }

  #[test]
  fn a_target_list_names_five_then_counts() {
    let names: Vec<String> = (1..=7).map(|n| n.to_string()).collect();
    assert_eq!(target_list(&names, false, 0), "1, 2, 3, 4, 5 and 2 more");
    assert_eq!(
      target_list(&names[..1], true, 0),
      "1 and this flock's config"
    );
    assert_eq!(target_list(&[], false, 2), "2 pigeons outside this flock");
    assert_eq!(
      target_list(&names[..2], true, 1),
      "1, 2, this flock's config and 1 pigeon outside this flock"
    );
  }

  #[test]
  fn the_lock_key_is_the_first_sixteen_hex_digits() {
    let sha = "1234abcd000000010000000000000000000000000000000000000000000000ff";
    assert_eq!(catalog_lock_key(sha), Some(0x1234abcd_00000001));
    assert_eq!(catalog_lock_key("0000000000000001ab"), Some(1));
    assert_eq!(catalog_lock_key("abc"), None, "too short");
    assert_eq!(
      catalog_lock_key("+000000000000001"),
      None,
      "a sign is not hex"
    );
    assert_eq!(catalog_lock_key("zzzzzzzzzzzzzzzzzz"), None);
  }
}

/// The catalog statements against the dev Postgres, as [`super::rule_store`]'s `pg` tests run
/// them. R2 is not reached here: the bytes' half of each write is staging's to prove.
#[cfg(all(test, not(target_arch = "wasm32")))]
mod pg {
  use super::*;
  use crate::helpers::PigeonAccess;
  use crate::helpers::rule_store::pg::{
    Scratch, new_flock, new_pigeon, pid, run, wait_until_blocked,
  };

  const SHA: &str = "1234abcd00000000000000000000000000000000000000000000000000000000";

  async fn image(client: &Client, flock: Uuid, sha: &str, bound: Option<&str>) -> Uuid {
    client
      .query_one(
        "INSERT INTO flock_firmware (flock_id, version, size, sha256, board, bound_pigeon_id)
         VALUES ($1, '1.0.0', 10, $2, 'nrf9160', $3) RETURNING id",
        &[&flock, &sha, &bound],
      )
      .await
      .expect("image")
      .get(0)
  }

  async fn target(client: &Client, pigeon: &str, sha: &str) {
    let config =
      serde_json::json!({"firmware": {"version": "1.0.0", "size": 10, "sha256": sha}}).to_string();
    client
      .execute(
        "INSERT INTO pigeon_shadow (id, updated_at, target_config) VALUES ($1, 0, $2::text::jsonb)",
        &[&pigeon, &config],
      )
      .await
      .expect("shadow");
  }

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn the_facts_read_every_row_target_and_layer_of_the_image() {
    run(async {
      let db = Scratch::new("firmware_facts").await;
      let mut client = db.client().await;
      let here = new_flock(&client, None).await;
      let there = new_flock(&client, None).await;
      for (flock, id) in [(here, "p1"), (here, "p2"), (there, "p3")] {
        new_pigeon(&client, flock, id).await;
      }
      client
        .execute("UPDATE pigeons SET name = 'Sign 73' WHERE id = 'p2'", &[])
        .await
        .expect("name");
      image(&client, here, SHA, None).await;
      image(&client, there, SHA, None).await;
      target(&client, "p1", SHA).await;
      target(&client, "p2", SHA).await;
      target(&client, "p3", SHA).await;
      let layer = serde_json::json!({"firmware": {"version": "1.0.0", "size": 10, "sha256": SHA}})
        .to_string();
      client
        .execute(
          "UPDATE flocks SET target_config = $2::text::jsonb WHERE id = $1",
          &[&there, &layer],
        )
        .await
        .expect("layer");

      let tx = client.transaction().await.expect("begin");
      let facts = read_catalog_facts(&tx, &here, SHA, Some("p1"))
        .await
        .expect("facts");
      assert_eq!(
        facts,
        CatalogFacts {
          this_row: Some(None),
          other_rows: vec![None],
          pigeon_in_flock: true,
          flock_targets: vec!["Sign 73".to_string()],
          other_targets: 1,
          flock_layer: false,
          other_layers: 1,
        },
        "the named pigeon's own target is left out"
      );
      let none = read_catalog_facts(&tx, &here, SHA, None)
        .await
        .expect("facts");
      assert_eq!(none.flock_targets.len(), 2);
      assert!(!none.pigeon_in_flock);
      drop(tx);
      drop(client);
      db.drop().await;
    });
  }

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn the_upsert_fence_refuses_a_dropped_or_moved_binding() {
    run(async {
      let db = Scratch::new("firmware_fence").await;
      let mut client = db.client().await;
      let flock = new_flock(&client, None).await;
      new_pigeon(&client, flock, "p1").await;
      new_pigeon(&client, flock, "p2").await;
      image(&client, flock, SHA, Some("p1")).await;

      let tx = client.transaction().await.expect("begin");
      let write = |bound| write_catalog_row(&tx, &flock, "1.0.1", 10, SHA, "nrf9160", bound);
      assert_eq!(write(None).await.expect("write"), None, "drop");
      assert_eq!(write(Some("p2")).await.expect("write"), None, "move");
      let same = write(Some("p1"))
        .await
        .expect("write")
        .expect("same binding");
      assert_eq!(
        (same.version.as_str(), same.bound_pigeon_id.as_deref()),
        ("1.0.1", Some("p1"))
      );
      drop(tx);
      drop(client);
      db.drop().await;
    });
  }

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn a_pigeon_lists_only_unbound_rows_and_its_own() {
    run(async {
      let db = Scratch::new("firmware_pigeon_list").await;
      let client = db.client().await;
      let flock = new_flock(&client, None).await;
      new_pigeon(&client, flock, "p1").await;
      new_pigeon(&client, flock, "p2").await;
      let open = image(&client, flock, "aa", None).await;
      let own = image(&client, flock, "bb", Some("p1")).await;
      image(&client, flock, "cc", Some("p2")).await;

      let listed = list_pigeon_firmware(&client, &PigeonAccess::from_demo_allowlist("p1"))
        .await
        .expect("list");
      let mut ids: Vec<Uuid> = listed.iter().map(|image| image.id).collect();
      ids.sort();
      let mut want = vec![open, own];
      want.sort();
      assert_eq!(ids, want);
      drop(client);
      db.drop().await;
    });
  }

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn a_row_is_found_only_through_its_own_flock() {
    run(async {
      let db = Scratch::new("firmware_row_flock").await;
      let mut client = db.client().await;
      let here = new_flock(&client, None).await;
      let there = new_flock(&client, None).await;
      let row = image(&client, there, SHA, None).await;
      let tx = client.transaction().await.expect("begin");
      assert_eq!(catalog_row_sha(&tx, &here, &row).await.expect("read"), None);
      assert_eq!(
        catalog_row_sha(&tx, &there, &row)
          .await
          .expect("read")
          .as_deref(),
        Some(SHA)
      );
      drop(tx);
      drop(client);
      db.drop().await;
    });
  }

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn a_delete_returns_what_still_names_the_image_from_before_it() {
    run(async {
      let db = Scratch::new("firmware_delete").await;
      let mut client = db.client().await;
      let here = new_flock(&client, None).await;
      let there = new_flock(&client, None).await;
      new_pigeon(&client, here, "p1").await;
      new_pigeon(&client, there, "p2").await;
      let row = image(&client, here, SHA, None).await;
      let other = image(&client, there, SHA, None).await;
      target(&client, "p1", SHA).await;
      target(&client, "p2", SHA).await;

      let tx = client.transaction().await.expect("begin");
      let facts = delete_catalog_row(&tx, &here, &row)
        .await
        .expect("delete")
        .expect("row found");
      assert_eq!(
        facts,
        DeleteFacts {
          flock_targets: vec!["p1".to_string()],
          other_targets: 1,
          flock_layer: false,
          other_layers: 0,
          other_rows: 1,
        }
      );
      assert_eq!(
        delete_catalog_row(&tx, &here, &other)
          .await
          .expect("delete"),
        None,
        "another flock's row is not found through this one"
      );
      drop(tx);
      drop(client);
      db.drop().await;
    });
  }

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn a_deleted_pigeon_takes_its_bound_rows_and_nothing_else() {
    run(async {
      let db = Scratch::new("firmware_cascade").await;
      let client = db.client().await;
      let flock = new_flock(&client, None).await;
      new_pigeon(&client, flock, "p1").await;
      new_pigeon(&client, flock, "p2").await;
      image(&client, flock, "aa", None).await;
      image(&client, flock, "bb", Some("p1")).await;
      image(&client, flock, "cc", Some("p2")).await;
      client
        .execute("DELETE FROM pigeons WHERE id = 'p1'", &[])
        .await
        .expect("delete");
      let left: Vec<String> = client
        .query("SELECT sha256 FROM flock_firmware ORDER BY sha256", &[])
        .await
        .expect("rows")
        .iter()
        .map(|row| row.get(0))
        .collect();
      assert_eq!(left, ["aa", "cc"]);
      drop(client);
      db.drop().await;
    });
  }

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn a_flock_write_waits_on_an_upload_of_its_image_without_a_deadlock() {
    run(async {
      let db = Scratch::new("firmware_lock_order").await;
      let mut uploader = db.client().await;
      let flock = new_flock(&uploader, None).await;

      // An upload's database half: the image's lock, then its row, which key-shares the flock.
      let upload = uploader.transaction().await.expect("begin");
      lock_catalog_image(&upload, catalog_lock_key(SHA).expect("hex"))
        .await
        .expect("lock");
      write_catalog_row(&upload, &flock, "1.0.0", 10, SHA, "nrf9160", None)
        .await
        .expect("write")
        .expect("row");

      let mut writer = db.client().await;
      let writer_pid = pid(&writer).await;
      let layer = serde_json::json!({"firmware": {"version": "1.0.0", "size": 10, "sha256": SHA}})
        .to_string();
      let write = tokio::spawn(async move {
        crate::helpers::flock_config::write_flock_config(
          &mut writer,
          &flock,
          &layer,
          0,
          Some(SHA),
          |_, image_board, image_bound| {
            assert_eq!(
              image_board,
              Some(Some("nrf9160")),
              "the committed upload is seen"
            );
            assert!(!image_bound);
            Ok(())
          },
        )
        .await
        .expect("write")
        .expect("not refused")
        .expect("flock found")
        .config_version
      });
      wait_until_blocked(writer_pid).await;
      upload.commit().await.expect("commit");
      assert_eq!(write.await.expect("flock write"), 1);
      drop(uploader);
      db.drop().await;
    });
  }

  async fn empty_shadow(client: &Client, pigeon: &str) {
    client
      .execute(
        "INSERT INTO pigeon_shadow (id, updated_at, target_config) VALUES ($1, 0, '{}')",
        &[&pigeon],
      )
      .await
      .expect("shadow");
  }

  /// The image a pigeon's mirrored target names, as a delete and a bind read it.
  async fn mirrored(client: &Client, pigeon: &str) -> Option<String> {
    client
      .query_one(
        "SELECT target_config #>> '{firmware,sha256}' FROM pigeon_shadow WHERE id = $1",
        &[&pigeon],
      )
      .await
      .expect("mirror")
      .get(0)
  }

  fn firmware(sha: &str) -> serde_json::Value {
    serde_json::json!({"version": "1.0.0", "size": 10, "sha256": sha})
  }

  /// One flock holding pigeons `p1` and `p2`, each with an empty mirrored target, and an unbound
  /// image of board `nrf9160`.
  async fn assign_fixture(client: &Client) -> (Uuid, Uuid) {
    let flock = new_flock(client, None).await;
    for id in ["p1", "p2"] {
      new_pigeon(client, flock, id).await;
      empty_shadow(client, id).await;
    }
    let row = image(client, flock, SHA, None).await;
    (flock, row)
  }

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn a_delete_waits_on_an_assign_of_its_image_and_then_refuses() {
    run(async {
      let db = Scratch::new("firmware_assign_delete").await;
      let mut assigner = db.client().await;
      let (flock, row) = assign_fixture(&assigner).await;
      let held = hold_assignment(
        &mut assigner,
        &flock.to_string(),
        "p1",
        Some("nrf9160"),
        SHA,
        &firmware(SHA),
      )
      .await
      .expect("hold")
      .expect("assignable");

      let mut deleter = db.client().await;
      let deleter_pid = pid(&deleter).await;
      let delete = tokio::spawn(async move {
        let tx = deleter.transaction().await.expect("begin");
        lock_catalog_image(&tx, catalog_lock_key(SHA).expect("hex"))
          .await
          .expect("lock");
        let facts = delete_catalog_row(&tx, &flock, &row)
          .await
          .expect("delete")
          .expect("row found");
        decide_delete(&facts)
      });
      wait_until_blocked(deleter_pid).await;
      held.commit().await.expect("commit");
      let (code, message) = delete.await.expect("delete ran").unwrap_err();
      assert_eq!(code, 409);
      assert!(message.contains("p1"), "{message}");
      drop(assigner);
      db.drop().await;
    });
  }

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn an_assign_waits_on_a_delete_of_its_image_and_then_refuses() {
    run(async {
      let db = Scratch::new("firmware_delete_assign").await;
      let mut deleter = db.client().await;
      let (flock, row) = assign_fixture(&deleter).await;
      let tx = deleter.transaction().await.expect("begin");
      lock_catalog_image(&tx, catalog_lock_key(SHA).expect("hex"))
        .await
        .expect("lock");
      let facts = delete_catalog_row(&tx, &flock, &row)
        .await
        .expect("delete")
        .expect("row found");
      assert_eq!(decide_delete(&facts), Ok(true), "nothing names it yet");

      let mut assigner = db.client().await;
      let assigner_pid = pid(&assigner).await;
      let assign = tokio::spawn(async move {
        let flock = flock.to_string();
        let held = hold_assignment(
          &mut assigner,
          &flock,
          "p1",
          Some("nrf9160"),
          SHA,
          &firmware(SHA),
        )
        .await
        .expect("hold");
        held.map(drop)
      });
      wait_until_blocked(assigner_pid).await;
      tx.commit().await.expect("commit");
      assert_eq!(assign.await.expect("assign ran"), Err(NOT_IN_CATALOG));
      assert_eq!(
        mirrored(&deleter, "p1").await,
        None,
        "no target was mirrored"
      );
      drop(deleter);
      db.drop().await;
    });
  }

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn an_assign_waits_on_a_bind_of_its_image_to_another_pigeon_and_then_refuses() {
    run(async {
      let db = Scratch::new("firmware_bind_assign").await;
      let mut binder = db.client().await;
      let (flock, row) = assign_fixture(&binder).await;
      let tx = binder.transaction().await.expect("begin");
      lock_catalog_image(&tx, catalog_lock_key(SHA).expect("hex"))
        .await
        .expect("lock");
      tx.execute(
        "UPDATE flock_firmware SET bound_pigeon_id = 'p1' WHERE id = $1",
        &[&row],
      )
      .await
      .expect("bind");

      let mut assigner = db.client().await;
      let assigner_pid = pid(&assigner).await;
      let assign = tokio::spawn(async move {
        let flock = flock.to_string();
        let held = hold_assignment(
          &mut assigner,
          &flock,
          "p2",
          Some("nrf9160"),
          SHA,
          &firmware(SHA),
        )
        .await
        .expect("hold");
        held.map(drop)
      });
      wait_until_blocked(assigner_pid).await;
      tx.commit().await.expect("commit");
      assert_eq!(assign.await.expect("assign ran"), Err(BOUND_TO_ANOTHER));
      assert_eq!(
        mirrored(&binder, "p2").await,
        None,
        "no target was mirrored"
      );
      drop(binder);
      db.drop().await;
    });
  }

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn a_bind_waits_on_an_assign_of_its_image_to_another_pigeon_and_then_refuses() {
    run(async {
      let db = Scratch::new("firmware_assign_bind").await;
      let mut assigner = db.client().await;
      let (flock, _) = assign_fixture(&assigner).await;
      let held = hold_assignment(
        &mut assigner,
        &flock.to_string(),
        "p2",
        Some("nrf9160"),
        SHA,
        &firmware(SHA),
      )
      .await
      .expect("hold")
      .expect("assignable");

      let mut binder = db.client().await;
      let binder_pid = pid(&binder).await;
      let bind = tokio::spawn(async move {
        let tx = binder.transaction().await.expect("begin");
        lock_catalog_image(&tx, catalog_lock_key(SHA).expect("hex"))
          .await
          .expect("lock");
        let facts = read_catalog_facts(&tx, &flock, SHA, Some("p1"))
          .await
          .expect("facts");
        decide_bind(&facts, None, Some(None), "p1")
      });
      wait_until_blocked(binder_pid).await;
      held.commit().await.expect("commit");
      let (code, message) = bind.await.expect("bind ran").unwrap_err();
      assert_eq!(code, 409);
      assert!(message.contains("p2"), "{message}");
      assert_eq!(mirrored(&assigner, "p2").await.as_deref(), Some(SHA));
      drop(assigner);
      db.drop().await;
    });
  }

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn a_refused_assign_leaves_the_mirror_as_it_was() {
    run(async {
      let db = Scratch::new("firmware_assign_refused").await;
      let mut client = db.client().await;
      let (flock, _) = assign_fixture(&client).await;
      let flock = flock.to_string();
      let wrong_board = hold_assignment(
        &mut client,
        &flock,
        "p1",
        Some("esp32c6"),
        SHA,
        &firmware(SHA),
      )
      .await
      .expect("hold");
      assert_eq!(wrong_board.map(drop).unwrap_err().0, 400);
      let no_row = hold_assignment(
        &mut client,
        &flock,
        "p9",
        Some("nrf9160"),
        SHA,
        &firmware(SHA),
      )
      .await
      .expect("hold");
      assert_eq!(
        no_row.map(drop),
        Err(NO_SHADOW_ROW),
        "a pigeon with no mirror row"
      );
      // A held assign the object then fails to write is dropped, which rolls it back.
      drop(
        hold_assignment(
          &mut client,
          &flock,
          "p1",
          Some("nrf9160"),
          SHA,
          &firmware(SHA),
        )
        .await
        .expect("hold")
        .expect("assignable"),
      );
      assert_eq!(mirrored(&client, "p1").await, None);
      drop(client);
      db.drop().await;
    });
  }

  /// A shadow view at `version` whose target names `sha`, as an object answers it.
  fn view(version: i32, sha: &str) -> capsules::PigeonShadow {
    let config = serde_json::json!({ "firmware": firmware(sha) }).to_string();
    capsules::PigeonShadow {
      target_version: version,
      target_config: capsules::JsonString::new(config).expect("json"),
      ..capsules::PigeonShadow::default()
    }
  }

  const OTHER: &str = "9999abcd00000000000000000000000000000000000000000000000000000000";

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn a_mirror_write_from_before_an_assign_does_not_let_a_delete_through() {
    run(async {
      let db = Scratch::new("firmware_stale_mirror").await;
      let mut assigner = db.client().await;
      let (flock, row) = assign_fixture(&assigner).await;
      let held = hold_assignment(
        &mut assigner,
        &flock.to_string(),
        "p1",
        Some("nrf9160"),
        SHA,
        &firmware(SHA),
      )
      .await
      .expect("hold")
      .expect("assignable");

      // A device report whose view the object read before the assign wrote.
      let reporter = db.client().await;
      let reporter_pid = pid(&reporter).await;
      let report = tokio::spawn(async move {
        crate::helpers::update_shadow_pg_db(reporter, "p1", &view(0, OTHER))
          .await
          .expect("mirror write")
      });
      wait_until_blocked(reporter_pid).await;

      let mut deleter = db.client().await;
      let deleter_pid = pid(&deleter).await;
      let delete = tokio::spawn(async move {
        let tx = deleter.transaction().await.expect("begin");
        lock_catalog_image(&tx, catalog_lock_key(SHA).expect("hex"))
          .await
          .expect("lock");
        let facts = delete_catalog_row(&tx, &flock, &row)
          .await
          .expect("delete")
          .expect("row found");
        decide_delete(&facts)
      });
      wait_until_blocked(deleter_pid).await;

      finish_assignment(held, "p1", Some(&view(1, SHA)))
        .await
        .expect("commit");
      report.await.expect("report ran");
      let deleted = delete.await.expect("delete ran");
      assert_eq!(mirrored(&assigner, "p1").await.as_deref(), Some(SHA));
      let (code, message) = deleted.unwrap_err();
      assert_eq!(code, 409);
      assert!(message.contains("p1"), "{message}");
      drop(assigner);
      db.drop().await;
    });
  }

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn an_older_mirror_write_keeps_the_target_and_takes_the_report() {
    run(async {
      let db = Scratch::new("firmware_older_mirror").await;
      let client = db.client().await;
      let (flock, _) = assign_fixture(&client).await;
      client
        .execute(
          "UPDATE pigeon_shadow SET target_version = 2, flock_version = 5,
             target_config = $2::text::jsonb WHERE id = $1",
          &[&"p1", &view(2, SHA).target_config.to_string()],
        )
        .await
        .expect("assigned");
      async fn read(client: &Client) -> tokio_postgres::Row {
        client
          .query_one(
            "SELECT target_version, flock_version, target_config #>> '{firmware,sha256}',
               current_config::text
             FROM pigeon_shadow WHERE id = 'p1'",
            &[],
          )
          .await
          .expect("mirror")
      }

      let mut older = view(1, OTHER);
      older.current_version = 1;
      older.current_config = capsules::JsonString::new(r#"{"a":1}"#.to_string()).expect("json");
      crate::helpers::update_shadow_pg_db(db.client().await, "p1", &older)
        .await
        .expect("mirror write");
      crate::helpers::flock_config::mirror_flock_apply_pg_db(&client, "p1", &flock, &older, 1)
        .await
        .expect("flock mirror write");
      let row = read(&client).await;
      assert_eq!(row.get::<_, i32>(0), 2, "the version stays");
      assert_eq!(row.get::<_, i32>(1), 5, "the flock version stays");
      assert_eq!(row.get::<_, Option<String>>(2).as_deref(), Some(SHA));
      assert_eq!(row.get::<_, String>(3), r#"{"a": 1}"#, "the report lands");

      crate::helpers::update_shadow_pg_db(db.client().await, "p1", &view(3, OTHER))
        .await
        .expect("mirror write");
      let row = read(&client).await;
      assert_eq!(row.get::<_, i32>(0), 3);
      assert_eq!(row.get::<_, Option<String>>(2).as_deref(), Some(OTHER));
      drop(client);
      db.drop().await;
    });
  }

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn a_flock_layer_whose_image_left_the_catalog_is_not_held() {
    use crate::helpers::flock_config::hold_flock_apply;
    run(async {
      let db = Scratch::new("firmware_flock_apply_gone").await;
      let mut client = db.client().await;
      let (flock, row) = assign_fixture(&client).await;
      client
        .execute(
          "UPDATE flock_firmware SET bound_pigeon_id = 'p2' WHERE id = $1",
          &[&row],
        )
        .await
        .expect("bind");
      let held = hold_flock_apply(&mut client, &flock, "p1", SHA)
        .await
        .expect("hold")
        .is_some();
      assert!(!held, "bound to another member");
      let held = hold_flock_apply(&mut client, &flock, "p2", SHA)
        .await
        .expect("hold")
        .is_some();
      assert!(held, "bound to this member");
      client
        .execute("DELETE FROM flock_firmware WHERE id = $1", &[&row])
        .await
        .expect("delete");
      let held = hold_flock_apply(&mut client, &flock, "p2", SHA)
        .await
        .expect("hold")
        .is_some();
      assert!(!held, "deleted");
      assert_eq!(mirrored(&client, "p1").await, None);
      assert_eq!(mirrored(&client, "p2").await, None);
      drop(client);
      db.drop().await;
    });
  }

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn a_delete_waits_on_a_member_taking_a_flock_layer_of_its_image_and_then_refuses() {
    use crate::helpers::flock_config::{hold_flock_apply, mirror_flock_apply_pg_db};
    run(async {
      let db = Scratch::new("firmware_flock_apply_delete").await;
      let mut consumer = db.client().await;
      let (flock, row) = assign_fixture(&consumer).await;
      let held = hold_flock_apply(&mut consumer, &flock, "p1", SHA)
        .await
        .expect("hold")
        .expect("in the catalog");

      let mut deleter = db.client().await;
      let deleter_pid = pid(&deleter).await;
      let delete = tokio::spawn(async move {
        let tx = deleter.transaction().await.expect("begin");
        lock_catalog_image(&tx, catalog_lock_key(SHA).expect("hex"))
          .await
          .expect("lock");
        let facts = delete_catalog_row(&tx, &flock, &row)
          .await
          .expect("delete")
          .expect("row found");
        decide_delete(&facts)
      });
      wait_until_blocked(deleter_pid).await;

      mirror_flock_apply_pg_db(held.client(), "p1", &flock, &view(1, SHA), 5)
        .await
        .expect("mirror");
      held.commit().await.expect("commit");
      let (code, message) = delete.await.expect("delete ran").unwrap_err();
      assert_eq!(code, 409);
      assert!(message.contains("p1"), "{message}");
      drop(consumer);
      db.drop().await;
    });
  }

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn a_write_held_past_the_lock_timeout_answers_busy_and_keeps_no_lock() {
    run(async {
      let db = Scratch::new("firmware_lock_timeout").await;
      let mut holder = db.client().await;
      let (flock, _) = assign_fixture(&holder).await;
      let tx = holder.transaction().await.expect("begin");
      lock_catalog_image(&tx, catalog_lock_key(SHA).expect("hex"))
        .await
        .expect("lock");

      let mut assigner = db.client().await;
      let assigner_pid = pid(&assigner).await;
      let flock = flock.to_string();
      let held = tokio::time::timeout(
        std::time::Duration::from_secs(8),
        hold_assignment(
          &mut assigner,
          &flock,
          "p1",
          Some("nrf9160"),
          SHA,
          &firmware(SHA),
        ),
      )
      .await
      .expect("answered within the lock timeout")
      .expect("hold");
      assert_eq!(held.map(drop), Err(IMAGE_BUSY));
      let locks: i64 = tx
        .query_one(
          "SELECT count(*) FROM pg_locks WHERE locktype = 'advisory' AND pid = $1",
          &[&assigner_pid],
        )
        .await
        .expect("locks")
        .get(0);
      assert_eq!(locks, 0);
      assigner
        .execute("SELECT 1", &[])
        .await
        .expect("the connection answers its next statement");
      drop(tx);
      drop(holder);
      db.drop().await;
    });
  }

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn the_second_step_of_a_delete_keeps_bytes_a_row_holds_again() {
    run(async {
      let db = Scratch::new("firmware_bytes_held").await;
      let mut client = db.client().await;
      let here = new_flock(&client, None).await;
      let there = new_flock(&client, None).await;
      let row = image(&client, here, SHA, None).await;
      let tx = client.transaction().await.expect("begin");
      assert!(bytes_held(&tx, SHA).await.expect("read"));
      let facts = delete_catalog_row(&tx, &here, &row)
        .await
        .expect("delete")
        .expect("row found");
      assert_eq!(decide_delete(&facts), Ok(true), "its last row");
      tx.commit().await.expect("commit");

      let tx = client.transaction().await.expect("begin");
      assert!(!bytes_held(&tx, SHA).await.expect("read"));
      drop(tx);
      // An upload to another flock between the two steps stores a row for the same bytes.
      image(&client, there, SHA, None).await;
      let tx = client.transaction().await.expect("begin");
      assert!(bytes_held(&tx, SHA).await.expect("read"));
      drop(tx);
      drop(client);
      db.drop().await;
    });
  }

  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn a_second_write_of_one_image_waits_for_the_first() {
    run(async {
      let db = Scratch::new("firmware_lock").await;
      let mut first = db.client().await;
      let key = catalog_lock_key(SHA).expect("hex");
      let tx = first.transaction().await.expect("begin");
      lock_catalog_image(&tx, key).await.expect("lock");

      let mut second = db.client().await;
      let second_pid = pid(&second).await;
      let waiter = tokio::spawn(async move {
        let tx = second.transaction().await.expect("begin");
        lock_catalog_image(&tx, key).await.expect("lock");
      });
      wait_until_blocked(second_pid).await;
      tx.commit().await.expect("commit");
      waiter.await.expect("second write ran");
      drop(first);
      db.drop().await;
    });
  }
}
