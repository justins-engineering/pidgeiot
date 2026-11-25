use std::sync::atomic::{AtomicBool, Ordering};

use capsules::FirmwareImage;
use tokio_postgres::{Client, types::Type};
use uuid::Uuid;
use worker::{Error, Result, console_error};

use crate::helpers::missing_schema_objects;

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

/// Content-addressed by `(flock_id, sha256)`: re-uploading the same binary
/// to the same flock (even under a different `version` label) updates the
/// existing catalog row in place rather than creating a duplicate — the R2
/// object itself is already deduplicated the same way (see the gateway
/// route in `lib.rs`, which always writes to the same `firmware/<sha256>.bin`
/// key regardless of how many times it's uploaded).
pub async fn upsert_flock_firmware(
  client: &Client,
  flock_id_str: &str,
  version: &str,
  size: i64,
  sha256: &str,
  board: &str,
) -> Result<FirmwareImage> {
  ensure_flock_firmware_table(client).await?;

  let flock_uuid = Uuid::parse_str(flock_id_str)
    .map_err(|e| Error::RustError(format!("Invalid flock_id format: {e}")))?;

  let row = client
    .query_typed_one(
      "INSERT INTO flock_firmware (flock_id, version, size, sha256, board)
       VALUES ($1, $2, $3, $4, $5)
       ON CONFLICT (flock_id, sha256) DO UPDATE SET
         version = EXCLUDED.version,
         board = EXCLUDED.board,
         uploaded_at = now()
       RETURNING id, flock_id, version, size, sha256, board, bound_pigeon_id, uploaded_at;",
      &[
        (&flock_uuid, Type::UUID),
        (&version, Type::TEXT),
        (&size, Type::INT8),
        (&sha256, Type::TEXT),
        (&board, Type::TEXT),
      ],
    )
    .await
    .map_err(|e| {
      console_error!("Firmware catalog insert error: {e}");
      Error::RustError("Internal Server Error".into())
    })?;

  Ok(image_from_row(&row))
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

/// One flock's catalog row for an image, looked up by content hash -- the enforcement lookup
/// behind `objects/pigeons.rs::check_firmware_board_compat`. `Ok(None)` when no row matches (a
/// stale or foreign sha256), which [`assign_check`] refuses. `now()` keeps the statement out of
/// Hyperdrive's query cache, so a row bound a moment ago is seen bound.
pub async fn get_catalog_entry(
  client: &Client,
  flock_id_str: &str,
  sha256: &str,
) -> Result<Option<CatalogEntry>> {
  ensure_flock_firmware_table(client).await?;

  let flock_uuid = Uuid::parse_str(flock_id_str)
    .map_err(|e| Error::RustError(format!("Invalid flock_id format: {e}")))?;

  let rows = client
    .query_typed(
      "SELECT board, bound_pigeon_id, now() AS read_at
       FROM flock_firmware WHERE flock_id = $1 AND sha256 = $2;",
      &[(&flock_uuid, Type::UUID), (&sha256, Type::TEXT)],
    )
    .await
    .map_err(|e| {
      console_error!("Firmware catalog entry lookup error: {e}");
      Error::RustError("Internal Server Error".into())
    })?;

  Ok(rows.first().map(|row| CatalogEntry {
    board: row.get("board"),
    bound_pigeon_id: row.get("bound_pigeon_id"),
  }))
}

/// The refusal of a pigeon-layer image built for another pigeon.
pub const BOUND_TO_ANOTHER: (u16, &str) =
  (409, "Conflict: this image is built for another pigeon only");

/// Whether `pigeon_id`, of board `pigeon_board`, may take `entry` in its own layer. Fail-closed:
/// both boards set and equal (400 otherwise, no row included), then the row unbound or bound to
/// this pigeon (409 otherwise).
pub fn assign_check(
  entry: Option<&CatalogEntry>,
  pigeon_board: Option<&str>,
  pigeon_id: &str,
) -> std::result::Result<(), (u16, &'static str)> {
  let image_board = entry.and_then(|e| e.board.as_deref());
  match (pigeon_board, image_board) {
    (Some(p), Some(i)) if p == i => {}
    _ => {
      return Err((
        400,
        "Bad Request: Firmware/pigeon board mismatch or unset (fail-closed) -- tag both the \
         pigeon and the firmware image with a matching board before assigning",
      ));
    }
  }
  match entry.and_then(|e| e.bound_pigeon_id.as_deref()) {
    Some(bound) if bound != pigeon_id => Err(BOUND_TO_ANOTHER),
    _ => Ok(()),
  }
}

/// Whether an R2 object may be served to `pigeon_id`: its metadata names no binding, or this
/// pigeon. `None` is metadata that could not be read, which refuses. An object with no metadata
/// serves anyone, as every object uploaded before bindings existed does.
pub fn serves(
  metadata: Option<&std::collections::HashMap<String, String>>,
  pigeon_id: &str,
) -> bool {
  metadata.is_some_and(|m| {
    m.get(BOUND_PIGEON_KEY)
      .is_none_or(|bound| bound == pigeon_id)
  })
}

/// The `pg_advisory_xact_lock` key every catalog write for one image takes first: the sha256's
/// first 16 hex digits as a `bigint`. No other advisory lock exists in dovecote, so keys cannot
/// collide with another use. `None` for text that is not hex there, which names no catalog row,
/// since every row's sha256 is computed by the server.
pub fn catalog_lock_key(sha256: &str) -> Option<i64> {
  let head = sha256.get(..16)?;
  if !head.bytes().all(|b| b.is_ascii_hexdigit()) {
    return None;
  }
  u64::from_str_radix(head, 16).ok().map(|key| key as i64)
}

/// Takes the image's catalog lock inside `tx`, held to its end. A separate statement from any
/// read that follows, so that read's snapshot starts after the lock is granted.
pub async fn lock_catalog_image(tx: &tokio_postgres::Transaction<'_>, key: i64) -> Result<()> {
  tx.query_typed("SELECT pg_advisory_xact_lock($1);", &[(&key, Type::INT8)])
    .await
    .map(|_| ())
    .map_err(|e| {
      console_error!("Firmware catalog lock error: {e}");
      Error::RustError("Internal Server Error".into())
    })
}

/// Hex-encoded (lowercase) SHA-256 of `bytes`, computed server-side — the
/// upload route never trusts a client-supplied hash, so the catalog's
/// `sha256` and the R2 object key ([`firmware_object_key`]) are always
/// correct by construction. Hex, not base64, to match what the device side
/// (mbedTLS/PSA sha256) naturally hex-compares — see
/// `capsules::FirmwareTarget`'s doc comment.
pub fn sha256_hex(bytes: &[u8]) -> String {
  use sha2::{Digest, Sha256};
  Sha256::digest(bytes)
    .iter()
    .map(|b| format!("{b:02x}"))
    .collect()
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
    assert_eq!(status(None, Some(BOARD)), 400, "no row in this flock");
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
