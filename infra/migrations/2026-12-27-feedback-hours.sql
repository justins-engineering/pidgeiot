-- Migration: the hourly cap on feedback email (`POST /feedback`, see
-- docs/infra/activity-alerts.md).
--
-- Idempotent. dovecote's `ensure_feedback_table` (helpers/feedback.rs) runs the same statement,
-- so applying this at deploy time only spares the first request a DDL round trip.
--
--   psql "$DOVECOTE_PSQL_CONNECTION" -f infra/migrations/2026-12-27-feedback-hours.sql
--
-- Run as the cluster's "application" superuser. Production only: nothing is counted where
-- OPS_ALERT_EMAIL is unset, so staging never reads the table.
SET ROLE dovecote;

-- One row per clock hour that had feedback, and how many posts it had. The count stops one past
-- the cap. Nothing about the post or its sender is kept.
CREATE TABLE IF NOT EXISTS feedback_hours (
  hour TIMESTAMPTZ PRIMARY KEY,
  posts INTEGER NOT NULL
);

ALTER TABLE feedback_hours OWNER TO dovecote;

RESET ROLE;
