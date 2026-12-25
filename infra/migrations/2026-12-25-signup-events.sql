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

-- One row per account registered since the last digest. The cron mails the rows and deletes
-- them, so a row normally lives under five minutes and account deletion has nothing to erase
-- here. `flag` is `capsules::signups::SignupFlag::rank`, 0 for an ordinary address, and sorts
-- the digest. UNIQUE because Kratos retries a hook.
CREATE TABLE IF NOT EXISTS signup_events (
  seq BIGSERIAL PRIMARY KEY,
  identity_id UUID NOT NULL UNIQUE,
  email TEXT NOT NULL,
  flag SMALLINT NOT NULL DEFAULT 0,
  at TIMESTAMPTZ NOT NULL DEFAULT now()
);

ALTER TABLE signup_events OWNER TO dovecote;
-- Staging (run this line instead, against the staging database):
-- ALTER TABLE signup_events OWNER TO dovecote_staging;

RESET ROLE;
