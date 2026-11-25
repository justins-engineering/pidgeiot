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

/// Board declared for one flock's catalog image, looked up by content hash
/// -- the enforcement lookup behind
/// `objects/pigeons.rs::check_firmware_board_compat`'s fail-closed
/// board-compatibility check. Returns `Ok(None)` both when the column is
/// genuinely unset (untagged image) and when no catalog row matches at all
/// (e.g. a stale/foreign sha256 not in this flock's catalog) -- the
/// caller's fail-closed rule rejects either way, so this doesn't need to
/// distinguish them; use `list_flock_firmware` if you do.
pub async fn get_firmware_board(
  client: &Client,
  flock_id_str: &str,
  sha256: &str,
) -> Result<Option<String>> {
  ensure_flock_firmware_table(client).await?;

  let flock_uuid = Uuid::parse_str(flock_id_str)
    .map_err(|e| Error::RustError(format!("Invalid flock_id format: {e}")))?;

  let rows = client
    .query_typed(
      "SELECT board FROM flock_firmware WHERE flock_id = $1 AND sha256 = $2;",
      &[(&flock_uuid, Type::UUID), (&sha256, Type::TEXT)],
    )
    .await
    .map_err(|e| {
      console_error!("Firmware board lookup error: {e}");
      Error::RustError("Internal Server Error".into())
    })?;

  Ok(rows.into_iter().next().and_then(|row| row.get("board")))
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
