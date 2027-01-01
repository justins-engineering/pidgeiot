-- Migration: each organization's activity record (helpers/activity.rs, docs/api.md).
--
-- Idempotent. dovecote's `ensure_activity_table` runs the same statements, but apply this before
-- deploying it: remote shell, firmware, deletes and access changes are refused while there is
-- nowhere to record them.
--
--   psql "$DOVECOTE_PSQL_CONNECTION" -f infra/migrations/2026-12-30-org-activity.sql
--
-- Run as the cluster's "application" superuser. For a staging apply, use SET ROLE
-- dovecote_staging and the staging OWNER TO line instead.
SET ROLE dovecote;

-- The subject's name and the person's address are copies, so an entry still reads after either
-- is gone. No foreign key on `user_id` or `subject_id` for the same reason. `went_through` is
-- NULL until the change ends, and stays NULL when the backend cannot say.
CREATE TABLE IF NOT EXISTS organization_activity (
  id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  org_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
  at TIMESTAMPTZ NOT NULL DEFAULT now(),
  user_id UUID NOT NULL,
  email TEXT,
  action TEXT NOT NULL,
  subject_id TEXT,
  subject TEXT,
  detail TEXT,
  went_through BOOLEAN
);
CREATE INDEX IF NOT EXISTS idx_organization_activity_org
  ON organization_activity(org_id, at DESC, id DESC);
-- The sweep that ends the 12 months reads across organizations.
CREATE INDEX IF NOT EXISTS idx_organization_activity_at ON organization_activity(at);
-- The one that drops invited people's addresses after 7 days.
CREATE INDEX IF NOT EXISTS idx_organization_activity_address
  ON organization_activity(at) WHERE subject LIKE '%@%';

ALTER TABLE organization_activity OWNER TO dovecote;
-- Staging (run this line instead, against the staging database):
-- ALTER TABLE organization_activity OWNER TO dovecote_staging;

RESET ROLE;
