-- Migration: the queue behind the new-account digest (`POST /internal/signup`, see
-- docs/infra/activity-alerts.md).
--
-- Idempotent. dovecote's `ensure_signup_table` (helpers/signups.rs) runs the same statement, so
-- applying this at deploy time only spares the first request a DDL round trip.
--
--   psql "$DOVECOTE_PSQL_CONNECTION" -f infra/migrations/2026-12-25-signup-events.sql
--
-- Run as the cluster's "application" superuser. For a staging apply, use SET ROLE
-- dovecote_staging and the staging OWNER TO line instead.
SET ROLE dovecote;

-- One row per account no digest has named yet. The cron mails the oldest 40 and deletes them,
-- so a row lives under five minutes unless more than 40 wait. `seq` is the mailing order.
-- UNIQUE because Kratos retries a hook. `flag` says why the address stands out, if it does.
-- The address itself is never stored.
CREATE TABLE IF NOT EXISTS signup_events (
  seq BIGSERIAL PRIMARY KEY,
  identity_id UUID NOT NULL UNIQUE,
  flag TEXT,
  at TIMESTAMPTZ NOT NULL DEFAULT now()
);

ALTER TABLE signup_events OWNER TO dovecote;
-- Staging (run this line instead, against the staging database):
-- ALTER TABLE signup_events OWNER TO dovecote_staging;

RESET ROLE;
