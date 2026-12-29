-- Migration: an organization has a fourth role, `viewer`, which sees its pigeons, readings and
-- dashboards and changes nothing (docs/api.md, Organizations).
--
-- Idempotent -- safe to run repeatedly. No runtime check looks at this constraint, so run it
-- before deploying the dovecote that offers the role; until then, choosing it fails with a 500:
--
--   psql "$DOVECOTE_PSQL_CONNECTION" -f infra/migrations/2026-12-29-viewer-role.sql
--
-- A dovecote from before the role reads it as `member`, which may change settings. Before going
-- back to one, make every viewer something else or remove them.

BEGIN;

ALTER TABLE organization_members DROP CONSTRAINT IF EXISTS organization_members_role_check;
ALTER TABLE organization_members ADD CONSTRAINT organization_members_role_check
  CHECK (role IN ('owner', 'admin', 'member', 'viewer'));

ALTER TABLE organization_invites DROP CONSTRAINT IF EXISTS organization_invites_role_check;
ALTER TABLE organization_invites ADD CONSTRAINT organization_invites_role_check
  CHECK (role IN ('owner', 'admin', 'member', 'viewer'));

COMMIT;
