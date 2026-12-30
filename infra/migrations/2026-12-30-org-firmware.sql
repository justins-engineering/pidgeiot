-- Migration: an organization's flocks share one firmware catalog, an image can be marked released,
-- and each pigeon records the organization that made it (docs/api.md, Firmware).
--
-- The rows of an organization's flocks move to the organization, one per image: where two of its
-- flocks hold the same bytes, the newest upload stays. A personal flock keeps its own rows. A
-- pigeon already registered gets the organization that holds it as its maker. Nothing a pigeon
-- runs or targets changes.
--
-- Run it right before deploying the dovecote that reads these columns, which has no runtime
-- fallback for them, and once more right after:
--
--   psql "$DOVECOTE_PSQL_CONNECTION" -f infra/migrations/2026-12-30-org-firmware.sql
--
-- Between the two, the older dovecote lists an organization's catalogs as empty, refuses to assign
-- from them, and files an upload under its flock; the second run moves that upload over. Going
-- back to an older dovecote has the same effect for as long as it runs.
--
-- Idempotent -- safe to run repeatedly. The ALTERs lock `pigeons`, which every last-seen stamp
-- writes, so the lock wait is bounded: on a timeout nothing changed, and running it again is safe.
--
-- Run as the cluster's "application" superuser with SET ROLE so anything created comes out
-- app-owned. For a staging apply, use SET ROLE dovecote_staging instead.
\set ON_ERROR_STOP on
SET ROLE dovecote;
SET lock_timeout = '5s';

BEGIN;

ALTER TABLE pigeons
  ADD COLUMN IF NOT EXISTS maker_org_id UUID REFERENCES organizations(id) ON DELETE SET NULL;

UPDATE pigeons SET maker_org_id = flocks.org_id
  FROM flocks
  WHERE flocks.id = pigeons.flock_id AND pigeons.maker_org_id IS NULL
    AND flocks.org_id IS NOT NULL;

ALTER TABLE flock_firmware ALTER COLUMN flock_id DROP NOT NULL;
ALTER TABLE flock_firmware
  ADD COLUMN IF NOT EXISTS org_id UUID REFERENCES organizations(id) ON DELETE CASCADE,
  ADD COLUMN IF NOT EXISTS released BOOLEAN NOT NULL DEFAULT false;

DELETE FROM flock_firmware WHERE id IN (
  SELECT id FROM (
    SELECT ff.id, row_number() OVER (
      PARTITION BY COALESCE(ff.org_id, f.org_id), ff.sha256
      ORDER BY ff.released DESC, ff.uploaded_at DESC, ff.id
    ) AS place
    FROM flock_firmware ff LEFT JOIN flocks f ON f.id = ff.flock_id
    WHERE COALESCE(ff.org_id, f.org_id) IS NOT NULL
  ) ranked WHERE place > 1
);
UPDATE flock_firmware SET org_id = flocks.org_id, flock_id = NULL
  FROM flocks
  WHERE flocks.id = flock_firmware.flock_id AND flocks.org_id IS NOT NULL;

ALTER TABLE flock_firmware DROP CONSTRAINT IF EXISTS flock_firmware_one_owner;
ALTER TABLE flock_firmware ADD CONSTRAINT flock_firmware_one_owner
  CHECK ((flock_id IS NULL) <> (org_id IS NULL));
ALTER TABLE flock_firmware DROP CONSTRAINT IF EXISTS flock_firmware_released_unbound;
ALTER TABLE flock_firmware ADD CONSTRAINT flock_firmware_released_unbound
  CHECK (NOT released OR bound_pigeon_id IS NULL);
CREATE UNIQUE INDEX IF NOT EXISTS idx_flock_firmware_catalog
  ON flock_firmware (COALESCE(org_id, flock_id), sha256);

COMMIT;

RESET lock_timeout;
RESET ROLE;
