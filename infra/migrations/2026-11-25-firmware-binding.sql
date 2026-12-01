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
-- Also before that deploy, list the pigeons with no Postgres shadow row. That dovecote refuses
-- every firmware assign to such a pigeon with 500, since a catalog delete could not see its
-- target. Read only, one column:
--
--   SELECT p.id FROM pigeons p LEFT JOIN pigeon_shadow s ON s.id = p.id WHERE s.id IS NULL;
--
-- Restoring one is an empty row, which its next report or shadow write fills; whether to write
-- it is the owner's call for each pigeon listed:
--
--   INSERT INTO pigeon_shadow (id, updated_at) VALUES ('<pigeon id>', 0);
--
-- After `wrangler deploy` finishes, wait a few minutes before any delete or bind of a catalog
-- image. Until every gateway and pigeon object runs the new code, an old one assigns with no
-- catalog lock and serves a bound image to any pigeon.
--
-- Run as the cluster's "application" superuser with SET ROLE so anything created comes out
-- app-owned. For a staging apply, use SET ROLE dovecote_staging instead.
SET ROLE dovecote;
SET lock_timeout = '5s';

ALTER TABLE flock_firmware
  ADD COLUMN IF NOT EXISTS bound_pigeon_id TEXT REFERENCES pigeons(id) ON DELETE CASCADE;

RESET lock_timeout;
RESET ROLE;
