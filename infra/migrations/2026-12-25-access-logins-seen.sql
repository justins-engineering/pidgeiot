-- Migration: which Cloudflare Access logins the login alert has already mailed
-- (helpers/access_logins.rs, see docs/infra/activity-alerts.md).
--
-- Idempotent. dovecote's `ensure_seen_table` runs the same statement, so applying this at
-- deploy time only spares the first cron run a DDL round trip.
--
--   psql "$DOVECOTE_PSQL_CONNECTION" -f infra/migrations/2026-12-25-access-logins-seen.sql
--
-- Run as the cluster's "application" superuser. For a staging apply, use SET ROLE
-- dovecote_staging and the staging OWNER TO line instead.
SET ROLE dovecote;

-- `key` is the login's Ray ID and time, nothing about the person. Three more keys hold the
-- alert's own state: `last read` for where the next run reads from, and `read failed` and
-- `cut short` for fault notices mailed at most once a day. Rows older than a day are swept,
-- since no run reads further back.
CREATE TABLE IF NOT EXISTS access_logins_seen (
  key TEXT PRIMARY KEY,
  at TIMESTAMPTZ NOT NULL DEFAULT now()
);

ALTER TABLE access_logins_seen OWNER TO dovecote;
-- Staging (run this line instead, against the staging database):
-- ALTER TABLE access_logins_seen OWNER TO dovecote_staging;

RESET ROLE;
