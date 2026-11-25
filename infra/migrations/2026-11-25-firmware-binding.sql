-- Migration: a firmware catalog row can be bound to one pigeon. An image that carries one
-- pigeon's endpoint and token built in gives any other pigeon that identity, so a bound row is
-- assignable to, and its bytes served to, that pigeon only (docs/api.md, Firmware). NULL means
-- unbound, which is every existing row, so nothing changes until a row is bound.
--
-- No index: a catalog is tens of rows per flock, so the sha256 lookups across flocks and the
-- cascade from a pigeon delete scan a small table.
--
-- Idempotent -- safe to run repeatedly. dovecote's runtime `ensure_flock_firmware_table` runs
-- the same ALTER when the column is missing, but inside a live request; run this before
-- deploying the dovecote that reads the column:
--
--   psql "$DOVECOTE_PSQL_CONNECTION" -f infra/migrations/2026-11-25-firmware-binding.sql
--
-- The foreign key's ALTER locks `pigeons`, which every last-seen stamp writes, so the lock wait
-- is bounded: on a timeout nothing changed, and running it again is safe.
--
-- Run as the cluster's "application" superuser with SET ROLE so anything created comes out
-- app-owned. For a staging apply, use SET ROLE dovecote_staging instead.
SET ROLE dovecote;
SET lock_timeout = '5s';

ALTER TABLE flock_firmware
  ADD COLUMN IF NOT EXISTS bound_pigeon_id TEXT REFERENCES pigeons(id) ON DELETE CASCADE;

RESET lock_timeout;
RESET ROLE;
