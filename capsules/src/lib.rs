use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

// Shared by fancier's connection badge and dovecote's scheduled alert
// evaluator -- see that module's own doc comment for the rationale.
pub mod connection_state;

// Request/category types shared with fancier's feedback modal, plus the
// notification-email formatter dovecote's `POST /feedback` route uses.
// Re-exported at the crate root so consumers name them like every other
// capsules type.
pub mod feedback;
pub use feedback::{
  FeedbackCategory, FeedbackRequest, FeedbackSubmitter, MAX_FEEDBACK_BODY_BYTES,
  MAX_FEEDBACK_CONTACT_EMAIL_BYTES, MAX_FEEDBACK_DIAGNOSTICS_BYTES, MAX_FEEDBACK_MESSAGE_BYTES,
  MAX_FEEDBACK_PAGE_CONTEXT_BYTES, format_feedback_email,
};

// The customer-facing transactional emails (organization invitations and
// alert notifications): one shared layout rendered as HTML and as plain
// text. Pure string logic, so it is testable here on a host target.
pub mod email;
pub use email::{
  AlertEmail, AlertObservation, Clock, EmailMessage, InviteEmail, LocalTime, LocalZone,
  format_alert_email, format_invite_email, html_escape,
};

// Marketing-consent wording, the evidence row's shape, and the one rule
// that decides whether a flow writes a row. Shared because the words on
// the form and the record behind them have to describe the same event.
pub mod consent;
pub use consent::{
  ConsentHookPayload, ConsentKind, ConsentSource, MARKETING_CONSENT_HELPER,
  MARKETING_CONSENT_LABEL, MARKETING_CONSENT_NODE, MARKETING_CONSENT_WITHDRAWAL,
  MARKETING_EMAIL_PURPOSE, MAX_CONSENT_CONTEXT_BYTES, consent_transition,
};

/// An organization's activity record, and its actions in words.
pub mod activity;
pub use activity::{ActivityEntry, ActivityPage, activity_label};

// Cloudflare Access login alerts: one record of Access's authentication log and the ops email.
pub mod access_logins;
pub use access_logins::{AccessLogin, format_access_login_email};

// New-account alerts: the registration hook's body, the address flags and the ops digest.
pub mod signups;
pub use signups::{NewAccount, SignupHookPayload, format_signup_digest, signup_flag};

// Contact-form request/validation/email types shared with fancier's
// `/contact/` page. Validation lives in the shared crate on purpose: the
// form and dovecote's route must agree on what a valid enquiry is, and
// calling one function is the only way that stays true.
pub mod contact;
pub use contact::{
  ContactFleetSize, ContactRejection, ContactRequest, MAX_CONTACT_ABOUT_BYTES,
  MAX_CONTACT_BODY_BYTES, MAX_CONTACT_COMPANY_BYTES, MAX_CONTACT_EMAIL_BYTES,
  MAX_CONTACT_MESSAGE_BYTES, MAX_CONTACT_NAME_BYTES, MIN_CONTACT_FILL_MS,
  MIN_CONTACT_MESSAGE_BYTES, format_contact_email, is_plausible_email,
};

// Rule contract 1: the event a user-authored rule receives, the result it may return, and the
// validation dovecote applies to that untrusted result. Here so dovecote's dispatch path and its
// dry run, and fancier's rule pages, read one definition of the contract and its caps.
pub mod rules;
pub use rules::{
  MAX_RULE_ALERT_BODY_BYTES, MAX_RULE_ALERT_KEY_BYTES, MAX_RULE_ALERT_SUBJECT_BYTES,
  MAX_RULE_ALERTS, MAX_RULE_ERROR_BYTES, MAX_RULE_FLOCK_STATE_BYTES, MAX_RULE_LOG_LINE_BYTES,
  MAX_RULE_LOG_LINES, MAX_RULE_PIGEON_STATE_BYTES, MAX_RULE_RESULT_BYTES,
  MAX_RULE_STATE_TOTAL_BYTES, MAX_RULE_VALUES, RESERVED_RULE_RESULT_FIELDS, RULE_CONTRACT,
  RuleAlert, RuleAlertKind, RuleAlertScope, RuleEvent, RuleHook, RuleNamedRef, RulePrevious,
  RuleProblem, RuleReading, RuleResult, RuleResultValue, RuleSeverity, RuleState, RuleStatePatch,
  RuleVersionRef, RuleViolation, merge_state, state_doc_bytes, validate_result,
};

// The dashboard's rule routes: their bodies, their answers and the name and source checks the
// editor and the routes both apply.
pub mod rule_api;
pub use rule_api::{
  MAX_ENABLED_RULES_PER_FLOCK, MAX_RULE_NAME_BYTES, MAX_RULE_RUNS_PER_PAGE, MAX_RULE_SOURCE_BYTES,
  MAX_RULE_VALUES_RETURNED, MAX_RULE_VERSIONS, PreparedRuleVersion, RULE_HELPERS_IMPORT, Rule,
  RuleCreateRequest, RuleDeployRequest, RuleDetail, RuleNameRejection, RuleOrigin, RuleRow,
  RuleRun, RuleRunRow, RuleSourceRejection, RuleUpdateRequest, RuleValue, RuleValueRow,
  RuleVersion, RuleVersionCreateRequest, RuleVersionRejection, RuleVersionRow, check_rule_source,
  first_refused_import, normalize_rule_name, prepare_rule_version,
};

// The rule builder's model: the rows a person fills in, their checks, their words, the test
// cases made from them and the module that runs them, shared so the form and the route agree.
pub mod rule_model;
pub use rule_model::{
  MAX_MODEL_ACTIONS, MAX_MODEL_BANDS, MAX_MODEL_CONDITIONS, MAX_MODEL_COUNT, MAX_MODEL_COUNTED,
  MAX_MODEL_MAILS, MAX_MODEL_WINDOW_SECS, MAX_RULE_MODEL_BYTES, RULE_BUILDER_IMPORT,
  RULE_MODEL_VERSION, RuleAction, RuleBand, RuleBranch, RuleCompareOp, RuleCondition,
  RuleMailRepeat, RuleMatch, RuleModel, RuleModelError, RuleModelPlace, RuleModelProblem,
  RuleOperand, RuleTrigger, action_words, compare_words, compile_rule_model, condition_words,
  duration_words, mail_action_for_key, mail_alert_key, rule_model_sentence, rule_model_test_cases,
  severity_words, validate_rule_model,
};

// A rule's dry run: the synthetic cases the test route takes and the result it records.
pub mod rule_dry_run;
pub use rule_dry_run::{
  DRY_RUN_MAIL_MATCH_SECS, MAX_DRY_RUN_ERRORS, MAX_DRY_RUN_LOGS, MAX_DRY_RUN_MAILS,
  MAX_RULE_TEST_BODY_BYTES, RuleCaseEvent, RuleCaseMail, RuleCaseMetric, RuleCaseOutcome,
  RuleCasePigeon, RuleCaseReading, RuleCpuCheck, RuleCpuResult, RuleDryMail, RuleDryRun,
  RuleErrorGroup, RuleMailChange, RuleReplayWindow, RuleReplayed, RuleTestCase, RuleTestRequest,
};

// Tax identity for the billing entity -- the identifier types, the status
// a lookup lands on, and the format rules dovecote's routes and fancier's
// billing form both apply. Shared for the same reason `contact` is: one
// definition of "well-formed" or the two drift.
pub mod tax_id;
pub use tax_id::{
  EuVatId, MAX_BUSINESS_NAME_CHARS, MAX_TAX_ID_CHARS, PreparedTaxId, TaxIdDecision,
  TaxIdFormatError, TaxIdStatus, TaxIdType, ViesOutcome, decide_status, normalize_other_tax_id,
  normalize_tax_id, parse_eu_vat, prepare_tax_id, recheck_status, tax_id_log_label,
};

// Client error-report envelope plus the normalizer/signature functions
// dovecote's `POST /errors` route and fancier's capture hooks share --
// see that module's own header for why the pure logic lives here.
pub mod errors;
pub use errors::{
  Breadcrumb, BreadcrumbKind, ErrorKind, ErrorNoteRequest, ErrorReport, ErrorSource,
  MAX_ERROR_BREADCRUMB_DETAIL_BYTES, MAX_ERROR_BREADCRUMBS, MAX_ERROR_FIELD_BYTES,
  MAX_ERROR_MESSAGE_BYTES, MAX_ERROR_REPORT_BYTES, MAX_ERROR_REPORTS_PER_PAGE,
  MAX_ERROR_STACK_BYTES, SessionKind, error_signature, error_source, is_link_scanner_noise,
  is_valid_build, normalize_message, normalize_route, truncate_bytes,
};

// Flock-level config: the per-key merge of a flock's layer under each pigeon's own, the write
// checks, and the dashboard's view of both layers. Shared so dovecote's apply and the dashboard's
// preview cannot disagree on what a device will be sent.
pub mod flock_config;
pub use flock_config::{
  FLOCK_FIRMWARE_REPUSH_KEY, FLOCK_FIRMWARE_SKIPPED, FLOCK_REFUSED_KEYS, FlockConfig,
  FlockConfigUpdateRequest, FlockLayerRejection, KeySource, MAX_FLOCK_CONFIG_BYTES,
  PigeonShadowView, PigeonShadowViewRow, effective_config, effective_text, firmware_from_flock,
  flock_firmware_fits, key_sources, parse_layer, validate_flock_layer,
};

// Data items: what a sign polling `GET /device/pigeons/:pigeon_id/values` is served from its
// effective config. Shared so a dashboard preview can show exactly what the sign is sent.
pub mod data_items;
pub use data_items::{DATA_ITEM_PREFIX, data_items, data_items_json, data_items_xml};

// Opaque per-account dashboard preferences, keyed by scope. Shared so the
// dashboard and the route storing its documents agree on what a key and a
// document may be.
pub mod dashboard_state;
pub use dashboard_state::{
  DashboardStateEntry, DashboardStateEntryRow, MAX_DASHBOARD_STATE_BYTES,
  MAX_DASHBOARD_STATE_KEY_BYTES, MAX_DASHBOARD_STATE_KEYS, valid_scope_key,
};

pub mod dashboards;
pub use dashboards::{
  DASHBOARD_LAYOUT_VERSION, Dashboard, DashboardCreateRequest, DashboardLayout, DashboardRejection,
  DashboardRow, DashboardSummary, DashboardUpdateRequest, FlockShadowVersions,
  MAX_DASHBOARD_LAYOUT_BYTES, MAX_DASHBOARD_NAME_CHARS, MAX_DASHBOARD_WIDGETS,
  MAX_DASHBOARDS_PER_OWNER, MAX_FLOCK_SHADOW_ROWS, MAX_TELEMETRY_BATCH_PIGEONS, MAX_WIDGET_KEYS,
  MAX_WIDGET_TEXT_CHARS, PigeonLatestTelemetry, PigeonShadowSummary, PigeonTelemetryBatchRequest,
  Widget, WidgetBody, WidgetChart, WidgetRange, WidgetScope, WidgetSize, normalize_dashboard_name,
  validate_layout,
};

/// The date the published privacy notice last changed, ISO 8601 so it sorts.
///
/// It feeds the notice's own "Last updated" line and every marketing consent
/// row we record, and it lives in the shared crate because those are the two
/// things that must never disagree: a stored consent naming a version the page
/// no longer shows resolves only through `docs/legal/archive/`.
pub const PRIVACY_NOTICE_VERSION: &str = "2026-10-26";

/// The date the published Terms of Service last changed, ISO 8601 so it sorts.
///
/// It feeds the Terms page's own "Last updated" line and every Terms assent we
/// record. Bumping it is the decision that a version needs fresh assent: every
/// account is asked again on its next sign-in, so a wording fix that needs no
/// re-assent must not move it. It dates the Terms alone: the DPA and the
/// sub-processor list carry their own constants, so dating a change to either
/// cannot re-ask the question.
pub const TERMS_VERSION: &str = "2026-09-21";

/// The date the published Data Processing Agreement last changed, ISO 8601 so
/// it sorts.
///
/// Moved by a change to `docs/legal/dpa.md`, re-dated to the day that change
/// deploys. The DPA changes under its own Section 12.2 without fresh assent to
/// the Terms, which is why it does not take `TERMS_VERSION`.
pub const DPA_VERSION: &str = "2026-10-26";

/// The date the published sub-processor list last changed, ISO 8601 so it
/// sorts.
///
/// Moved by a change to `docs/legal/subprocessors.md`, re-dated to the day that
/// change deploys. The list is maintained under the DPA's own Section 6 and
/// moves far more often than either document it serves.
pub const SUBPROCESSORS_VERSION: &str = "2026-09-21";

#[cfg(test)]
mod version_tests {
  use super::{DPA_VERSION, PRIVACY_NOTICE_VERSION, SUBPROCESSORS_VERSION, TERMS_VERSION};

  /// Every constant dates a published page and two of them are stamped into
  /// rows, so a malformed one would ship silently and sort wrongly against
  /// the rest.
  #[test]
  fn version_constants_are_iso_dates() {
    for version in [
      PRIVACY_NOTICE_VERSION,
      TERMS_VERSION,
      DPA_VERSION,
      SUBPROCESSORS_VERSION,
    ] {
      let parts: Vec<&str> = version.split('-').collect();
      assert_eq!(parts.len(), 3, "{version} is not YYYY-MM-DD");
      assert!(
        [4, 2, 2]
          .iter()
          .zip(&parts)
          .all(|(len, part)| part.len() == *len && part.bytes().all(|b| b.is_ascii_digit())),
        "{version} is not YYYY-MM-DD"
      );
    }
  }
}

#[macro_export]
macro_rules! unwrap_or_return_response {
  ($expr:expr) => {
    match $expr {
      Ok(val) => val,
      Err(err_resp) => return err_resp,
    }
  };
}

pub fn deserialize_unix_float_to_i64<'de, D>(deserializer: D) -> Result<i64, D::Error>
where
  D: serde::Deserializer<'de>,
{
  let raw = f64::deserialize(deserializer)?;
  Ok(raw as i64)
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
pub struct Flock {
  pub id: Uuid,
  pub user_id: Uuid,
  /// Owning organization -- `Some` makes this an org-owned flock governed by
  /// `organization_members` roles; `None` keeps it a personal flock governed
  /// by `user_id` alone. Exactly one model applies at a time: once `org_id`
  /// is set, `user_id` is historical provenance (who created/transferred
  /// it), not an access grant -- see dovecote's
  /// `helpers/orgs.rs::authorize_flock`.
  #[serde(default)]
  pub org_id: Option<Uuid>,
  pub name: String,
  pub service_plan: String,
  pub pigeon_ids: Vec<String>,
  #[serde(with = "time::serde::rfc3339")]
  pub updated_at: OffsetDateTime,
  #[serde(with = "time::serde::rfc3339")]
  pub created_at: OffsetDateTime,
}

impl Default for Flock {
  fn default() -> Flock {
    Flock {
      id: Uuid::default(),
      user_id: Uuid::default(),
      org_id: None,
      name: String::with_capacity(64),
      service_plan: "free".to_string(),
      pigeon_ids: Vec::default(),
      updated_at: OffsetDateTime::UNIX_EPOCH,
      created_at: OffsetDateTime::UNIX_EPOCH,
    }
  }
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
pub struct FlockCreateRequest {
  pub name: String,
}

impl Default for FlockCreateRequest {
  fn default() -> FlockCreateRequest {
    FlockCreateRequest {
      name: String::with_capacity(64),
    }
  }
}

#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct FlockUpdateRequest {
  pub name: String,
  pub service_plan: String,
}

impl Default for FlockUpdateRequest {
  fn default() -> FlockUpdateRequest {
    FlockUpdateRequest {
      name: String::with_capacity(64),
      service_plan: String::with_capacity(8),
    }
  }
}

// DB model — deserializes from SQLite's integer timestamps
#[derive(Deserialize, Debug)]
pub struct PigeonRow {
  pub id: String,
  pub flock_id: Uuid,
  pub serial: Option<String>,
  pub name: Option<String>,
  pub tags: Option<String>,
  pub connector: String,
  #[serde(deserialize_with = "deserialize_unix_float_to_i64")]
  pub token_expires_at: i64,
  // JSON text like `connector`, NULL/absent when no user-defined endpoint is
  // configured — most pigeons never set this.
  pub telemetry_endpoint: Option<String>,
  // This pigeon's own Zephyr `CONFIG_BOARD_TARGET` string, e.g.
  // "circuitdojo_feather/nrf9160/ns" -- operator-set at provisioning/update
  // time (device self-report may come later). `None` until an operator
  // tags it -- see `objects/pigeons.rs::check_firmware_board_compat` in
  // dovecote for where this is enforced against a firmware image's board.
  pub board: Option<String>,
  // Unix seconds while an operator holds this pigeon out of alert
  // evaluation, NULL while live.
  pub suspended_at: Option<f64>,
  // Unix seconds of the last accepted device contact, NULL until the first;
  // absent from a fresh pigeon's `RETURNING` row.
  #[serde(default)]
  pub last_seen_at: Option<f64>,
  // The shadow's `current_config` text, read beside `last_seen_at` only for
  // the `telemetry_interval` that calibrates it; never sent as-is.
  #[serde(default)]
  pub current_config: Option<String>,
  #[serde(deserialize_with = "deserialize_unix_float_to_i64")]
  pub updated_at: i64,
  #[serde(deserialize_with = "deserialize_unix_float_to_i64")]
  pub created_at: i64,
}

impl From<PigeonRow> for Pigeon {
  fn from(row: PigeonRow) -> Self {
    Self {
      id: row.id,
      flock_id: row.flock_id,
      serial: row.serial,
      name: row.name,
      tags: row.tags,
      connector: serde_json::from_str(&row.connector).unwrap_or_default(),
      token_expires_at: OffsetDateTime::from_unix_timestamp(row.token_expires_at)
        .unwrap_or(OffsetDateTime::UNIX_EPOCH),
      telemetry_endpoint: row
        .telemetry_endpoint
        .and_then(|s| serde_json::from_str(&s).ok()),
      board: row.board,
      suspended_at: row
        .suspended_at
        .and_then(|t| OffsetDateTime::from_unix_timestamp(t as i64).ok()),
      last_seen_at: row
        .last_seen_at
        .and_then(|t| OffsetDateTime::from_unix_timestamp(t as i64).ok()),
      telemetry_interval_secs: row
        .current_config
        .and_then(|raw| JsonString::new(raw).ok())
        .and_then(|config| connection_state::telemetry_interval_secs(&config)),
      updated_at: OffsetDateTime::from_unix_timestamp(row.updated_at)
        .unwrap_or(OffsetDateTime::UNIX_EPOCH),
      created_at: OffsetDateTime::from_unix_timestamp(row.created_at)
        .unwrap_or(OffsetDateTime::UNIX_EPOCH),
    }
  }
}

// API model — serializes/deserializes as RFC 3339
#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
pub struct Pigeon {
  pub id: String,
  pub flock_id: Uuid,
  pub serial: Option<String>,
  pub name: Option<String>,
  pub tags: Option<String>,
  pub connector: Connector,
  #[serde(with = "time::serde::rfc3339")]
  pub token_expires_at: OffsetDateTime,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub telemetry_endpoint: Option<TelemetryEndpoint>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub board: Option<String>,
  /// Set while an operator holds this pigeon out of every alert evaluation;
  /// the device keeps reporting. Absent while live.
  #[serde(
    default,
    with = "time::serde::rfc3339::option",
    skip_serializing_if = "Option::is_none"
  )]
  pub suspended_at: Option<OffsetDateTime>,
  /// Last accepted device contact on any transport, at most 60 s behind; absent until the first.
  #[serde(
    default,
    with = "time::serde::rfc3339::option",
    skip_serializing_if = "Option::is_none"
  )]
  pub last_seen_at: Option<OffsetDateTime>,
  /// The `telemetry_interval` the device is running, which calibrates how `last_seen_at` is
  /// classified (`connection_state::classify`); absent when unset or on a fresh pigeon.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub telemetry_interval_secs: Option<i64>,
  #[serde(with = "time::serde::rfc3339")]
  pub updated_at: OffsetDateTime,
  #[serde(with = "time::serde::rfc3339")]
  pub created_at: OffsetDateTime,
}

impl Default for Pigeon {
  fn default() -> Pigeon {
    Pigeon {
      id: String::with_capacity(64),
      flock_id: Uuid::default(),
      serial: None,
      name: None,
      tags: None,
      connector: Connector::default(),
      token_expires_at: OffsetDateTime::UNIX_EPOCH,
      telemetry_endpoint: None,
      board: None,
      suspended_at: None,
      last_seen_at: None,
      telemetry_interval_secs: None,
      updated_at: OffsetDateTime::UNIX_EPOCH,
      created_at: OffsetDateTime::UNIX_EPOCH,
    }
  }
}

/// User-definable forwarding target for a pigeon's telemetry: when set, the
/// queue consumer forwards each report to `url` as an InfluxDB line
/// protocol v2 HTTP write (GreptimeDB-compatible) instead of our own
/// `pigeon_telemetry_history` Postgres mirror — the DO's latest-value-per-key
/// `pigeon_telemetry` upsert always happens either way. Stored as JSON text
/// in the same column pattern as `connector` (no separate `*Row` variant
/// needed — no DB-native timestamp fields to convert). `auth_token` is
/// stripped on GET the same as `connector`'s `token`/`tls_psk_secret` — only
/// ever accepted on the dashboard PUT that sets it.
#[derive(Serialize, Deserialize, Debug, Default, PartialEq, Clone)]
pub struct TelemetryEndpoint {
  pub url: String,
  pub db: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub auth_token: Option<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default)]
pub struct PigeonTelemetryEndpointUpdateRequest {
  // `None` clears the endpoint (reverts to our own PG history); `Some`
  // sets/replaces it.
  pub telemetry_endpoint: Option<TelemetryEndpoint>,
}

/// Body of `POST /flock/pigeons`. The connector names the variant; its contents are ignored,
/// except a `Nidd` connector's `imei`, which binds the pigeon to its modem.
#[derive(Deserialize, Serialize, Debug, Clone, Default)]
pub struct PigeonCreateRequest {
  pub flock_id: Uuid,
  pub serial: Option<String>,
  pub name: Option<String>,
  pub tags: Option<String>,
  pub connector: Connector,
  // Operator-declared board at provisioning time -- optional, same
  // "unset until an operator tags it" story as `Pigeon::board`.
  #[serde(default)]
  pub board: Option<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct PigeonDetail {
  pub pigeon: Pigeon,
  pub acl: PigeonAcl,
  pub shadow: PigeonShadowView,
}

/// Partial update of a pigeon's own fields. Two things are deliberately
/// absent: flock membership, because moving a pigeon is authorized against
/// the destination flock, which only [`PigeonFlockUpdateRequest`]'s route
/// checks; and the connector, because its credentials are minted server-side
/// and a caller-supplied one would overwrite a live device's PSK. A connector
/// key in the body is ignored, as any unknown field is.
#[derive(Deserialize, Serialize, Debug, Clone, Default)]
pub struct PigeonUpdateRequest {
  pub serial: Option<String>,
  pub name: Option<String>,
  pub tags: Option<String>,
  // Same COALESCE/partial-update semantics as every other field here --
  // omitted keeps the current value, `Some` replaces it. No way to
  // explicitly clear an already-set board via this route today, same
  // limitation every other `Option<String>` field on this struct has.
  #[serde(default)]
  pub board: Option<String>,
}

/// Body of the dedicated flock-move route. Separate from
/// [`PigeonUpdateRequest`] because moving a pigeon is authorized against the
/// destination flock, not just the pigeon's own ACL.
#[derive(Deserialize, Serialize, Debug, Clone, Default)]
pub struct PigeonFlockUpdateRequest {
  pub flock_id: Uuid,
}

/// Body of `PUT /pigeons/:pigeon_id/suspension`. `true` holds the pigeon
/// out of every alert evaluation (idempotent: an already-suspended pigeon
/// keeps its first stamp), `false` releases it.
#[derive(Deserialize, Serialize, Debug, Clone, Default)]
pub struct PigeonSuspensionRequest {
  pub suspended: bool,
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
pub struct PigeonAcl {
  pub entity_id: Uuid,
  pub role: String,
}

impl Default for PigeonAcl {
  fn default() -> PigeonAcl {
    PigeonAcl {
      entity_id: Uuid::default(),
      role: String::with_capacity(8),
    }
  }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct PigeonAclUpdateRequest {
  pub entity_id: Uuid,
  pub role: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct JsonString(String);

impl JsonString {
  pub fn new(value: String) -> Result<Self, serde_json::Error> {
    serde_json::from_str::<serde_json::Value>(&value)?; // validate only
    Ok(Self(value))
  }

  pub fn into_inner(self) -> String {
    self.0
  }
}

impl std::fmt::Display for JsonString {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(f, "{}", self.0)
  }
}

impl JsonString {
  pub fn to_pretty(&self) -> String {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(&self.0) {
      serde_json::to_string_pretty(&value).unwrap_or_else(|_| self.0.clone())
    } else {
      self.0.clone()
    }
  }
}

#[derive(Deserialize, Debug)]
pub struct PigeonShadowRow {
  pub target_version: i32,
  pub current_version: i32,
  pub target_config: JsonString,
  pub current_config: JsonString,
  #[serde(deserialize_with = "deserialize_unix_float_to_i64")]
  pub updated_at: i64,
}

impl From<PigeonShadowRow> for PigeonShadow {
  fn from(row: PigeonShadowRow) -> Self {
    Self {
      target_version: row.target_version,
      current_version: row.current_version,
      target_config: row.target_config,
      current_config: row.current_config,
      updated_at: row.updated_at,
    }
  }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct PigeonShadow {
  pub target_version: i32,
  pub current_version: i32,
  pub target_config: JsonString,
  pub current_config: JsonString,
  // Intentionally i64 unix seconds, not OffsetDateTime like other public API
  // variants in this crate: this field is parsed by device-side Zephyr firmware,
  // and a minimal wire size is a priority. Do not convert.
  pub updated_at: i64,
}

impl Default for PigeonShadow {
  fn default() -> PigeonShadow {
    PigeonShadow {
      target_version: i32::default(),
      current_version: i32::default(),
      target_config: JsonString("{}".to_string()),
      current_config: JsonString("{}".to_string()),
      updated_at: i64::default(),
    }
  }
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct PigeonShadowUpdateRequest {
  pub target_config: serde_json::Value,
}

// Device-facing report-back: the device echoes the `target_version` it just
// applied (read from an earlier shadow GET) alongside the resulting
// `current_config`, so the two stay associated even if `target_config`
// changes again before the device catches up.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct PigeonShadowReportRequest {
  pub current_config: serde_json::Value,
  pub current_version: i32,
}

#[derive(Serialize, Deserialize, Debug, Default, PartialEq, Clone)]
pub struct HttpsConfig {
  pub endpoint: String,
  // Base64url-encoded Ed25519-signed binary bearer token (version | expires_at | signature),
  // not a JWT. Persisted as part of the DO's/Postgres's `connector` column, but stripped from
  // every API response except create/token-refresh (see dovecote's get/get_detail).
  pub token: String,
}

// CoAP connector, terminated by `loft` on both transports: DTLS/UDP (coaps://, the primary --
// the scheme minted endpoints carry) and TLS/TCP (RFC 8323, coaps+tcp://); the sibling
// ~/pigeon Zephyr library speaks both, chosen at build time. tls_psk_secret
// is a 32-char hex PSK minted alongside `token` (one refresh rotates both together), NOT the
// token itself: RFC 4279 only requires stacks to support PSKs up to 64 bytes, mbedTLS's
// default MBEDTLS_PSK_MAX_LEN is 32, and libcoap's client caps at 64 -- the 92-char token
// would be unusable as a PSK on exactly the constrained stacks CoAP exists for. The PSK
// authenticates the DTLS/TLS handshake; `token` remains what authorizes every proxied device
// request upstream.
#[derive(Serialize, Deserialize, Debug, Default, PartialEq, Clone)]
pub struct CoapConfig {
  pub endpoint: String,
  pub token: String,
  pub tls_psk_identity: Option<String>,
  pub tls_psk_secret: Option<String>,
}

// MQTT connector, terminated by `pigeonhole` (its own repo) on one TLS
// listener that accepts both handshakes. A certificate session presents the
// pigeon's id as the CONNECT username and `token` as the password; a PSK
// session completes the handshake with `tls_psk_secret` under
// `tls_psk_identity` and the broker resolves the token for itself. Same
// two-credential split as `CoapConfig`, for the same reason: the 92-char
// token cannot serve as a PSK on constrained stacks. The endpoint carries
// no path -- MQTT names resources with topics (`MQTT_TOPIC_*`) and the
// session is bound to one pigeon by its handshake, not by a URL.
#[derive(Serialize, Deserialize, Debug, Default, PartialEq, Clone)]
pub struct MqttConfig {
  pub endpoint: String,
  pub token: String,
  pub tls_psk_identity: Option<String>,
  pub tls_psk_secret: Option<String>,
}

/// NIDD connector: the device's traffic rides Verizon ThingSpace's Non-IP Data Delivery, so the
/// carrier terminates the radio side. Uplink reaches dovecote as a ThingSpace callback and
/// downlink leaves through ThingSpace's API; no PidgeIoT terminator is involved.
///
/// `imei` binds the carrier's callbacks to this pigeon and fixes its id. `claim_key` is what the
/// device presents once per boot to prove it was built for this pigeon. `token` never rides
/// NIDD: it authorizes the HTTPS device routes, which a board reaches only over a second, IP PDN.
#[derive(Serialize, Deserialize, Debug, Default, PartialEq, Clone)]
#[serde(default)]
pub struct NiddConfig {
  /// `nidd://VZWSCEF`: the APN the Non-IP PDN attaches to, written as a URI so the device
  /// library can check the scheme against the transport it was built with.
  pub endpoint: String,
  /// Bearer token for the HTTPS device routes. Empty on every read route.
  pub token: String,
  /// The modem's 15-digit IMEI, supplied at create and fixed for the pigeon's life.
  pub imei: String,
  /// 32 lowercase hex characters (16 bytes). Returned by create and token refresh only, and
  /// never a TLS-PSK. It also keys the HMAC tag on every platform frame the device receives.
  pub claim_key: Option<String>,
}

/// A pigeon's transport and the credentials it carries, externally tagged on the wire
/// (`{"Https":{...}}`).
#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
pub enum Connector {
  Https(HttpsConfig),
  Coap(CoapConfig),
  Mqtt(MqttConfig),
  /// Verizon ThingSpace Non-IP Data Delivery. The minimum create body is
  /// `{"Nidd":{"imei":"<imei>"}}`; every other field defaults.
  Nidd(NiddConfig),
}

impl Connector {
  /// The device bearer token, whichever transport carries it. Every
  /// variant has one: the transport differs, the credential that
  /// authorizes the device's upstream requests does not. For `Nidd` it
  /// authorizes only the HTTPS device routes; the carrier and the claim key
  /// authenticate the NIDD path. Empty on any `Pigeon` that came back from
  /// a read route, which strip secrets.
  pub fn token(&self) -> &str {
    match self {
      Connector::Https(c) => &c.token,
      Connector::Coap(c) => &c.token,
      Connector::Mqtt(c) => &c.token,
      Connector::Nidd(c) => &c.token,
    }
  }

  /// The TLS-PSK pair as `(identity, secret)`, for the variants that mint
  /// one. `None` for `Https`, whose transport authenticates the platform
  /// with its own certificate and the device with the bearer token alone;
  /// for `Nidd`, whose claim key is not a TLS-PSK and must never reach a
  /// terminator; and for any connector read back with its secrets stripped.
  pub fn psk(&self) -> Option<(&str, &str)> {
    let (identity, secret) = match self {
      Connector::Coap(c) => (&c.tls_psk_identity, &c.tls_psk_secret),
      Connector::Mqtt(c) => (&c.tls_psk_identity, &c.tls_psk_secret),
      Connector::Https(_) | Connector::Nidd(_) => return None,
    };
    Some((identity.as_deref()?, secret.as_deref()?))
  }

  /// The address the device dials (for `Nidd`, the APN it attaches to),
  /// whichever transport carries it. Unlike the token and the PSK this is
  /// not a secret and survives every read route, but it still belongs
  /// beside them wherever a device is being provisioned: it is the other
  /// half of what has to be baked into a build.
  pub fn endpoint(&self) -> &str {
    match self {
      Connector::Https(c) => &c.endpoint,
      Connector::Coap(c) => &c.endpoint,
      Connector::Mqtt(c) => &c.endpoint,
      Connector::Nidd(c) => &c.endpoint,
    }
  }
}

// --- MQTT wire contract ---
//
// The topic names and port below are the halves of the `pigeonhole`
// contract this repo needs: dovecote mints the endpoint that names the
// port, and the dashboard shows a device's topics. The broker mirrors
// these in its own wire crate, the same way `loft` carries its own copy of
// `CoapPskLookup` -- changing one means changing both.

/// Port every minted `mqtts://` endpoint names and the broker listens on
/// (IANA `secure-mqtt`). Stated in the endpoint rather than left implicit
/// the way `coaps://`'s 5684 is, because there is deliberately no
/// cleartext 1883 listener for a client to fall back to.
pub const MQTT_TLS_PORT: u16 = 8883;

/// Device -> platform, the body `POST /device/pigeons/:id/telemetry`
/// takes. QoS 0 rides the pigeon's device WebSocket, QoS 1 the HTTP route.
pub const MQTT_TOPIC_TELEMETRY: &str = "pigeon/telemetry";

/// Device -> platform, the body `POST /device/pigeons/:id/shadow` takes.
pub const MQTT_TOPIC_SHADOW_REPORT: &str = "pigeon/shadow/report";

/// Device -> platform, one dictionary-log chunk, capped at
/// [`MAX_LOG_CHUNK_BYTES`] exactly as the HTTP log route is.
pub const MQTT_TOPIC_LOGS: &str = "pigeon/logs";

/// Platform -> device, retained: the pigeon's shadow as
/// `GET /device/pigeons/:id/shadow` returns it. The retained value is the
/// Durable Object's own live shadow, republished when `target_version`
/// changes.
pub const MQTT_TOPIC_SHADOW_TARGET: &str = "pigeon/shadow/target";

// --- NIDD wire contract ---
//
// The halves of the NIDD contract `~/pigeon` mirrors, the way `pigeonhole` mirrors the MQTT
// topics above. The frame layout itself lives in docs/api.md, which both sides follow.

/// APN of Verizon's NIDD service, and the authority of every minted `nidd://` endpoint.
pub const NIDD_APN: &str = "VZWSCEF";

/// Largest NIDD frame dovecote sends or accepts: Verizon's downlink cap of 10864 bits, counted
/// before base64. The modem's own uplink ceiling is lower (1273 bytes accepted, 1283 refused, on
/// an nRF9160 with mfw 1.3.7), so the device library holds its frames to 1273; docs/api.md states
/// that cap.
pub const NIDD_MAX_FRAME_BYTES: usize = 1358;

/// Largest serialized `target_config` a Nidd pigeon always accepts: one frame less the downlink
/// `SHADOW` frame's type byte, its version header at its longest (22 bytes, two ten-digit
/// versions) and its 16-character tag, all laid out under docs/api.md's NIDD frames. A write while
/// the versions are shorter may carry a little more.
pub const NIDD_MAX_TARGET_CONFIG_BYTES: usize = NIDD_MAX_FRAME_BYTES - 1 - 22 - 16;

/// Whether `imei` is 15 ASCII digits whose last digit is the Luhn check over the first 14.
/// Catches the single-digit slips an IMEI copied off a module label invites.
pub fn imei_is_valid(imei: &str) -> bool {
  let bytes = imei.as_bytes();
  if bytes.len() != 15 || !bytes.iter().all(u8::is_ascii_digit) {
    return false;
  }
  let sum: u32 = bytes
    .iter()
    .rev()
    .enumerate()
    .map(|(i, b)| {
      let d = u32::from(b - b'0');
      match i % 2 {
        0 => d,
        _ if d * 2 > 9 => d * 2 - 9,
        _ => d * 2,
      }
    })
    .sum();
  sum.is_multiple_of(10)
}

impl Default for Connector {
  fn default() -> Self {
    Connector::Https(HttpsConfig {
      endpoint: String::new(),
      token: String::new(),
    })
  }
}

// --- Telemetry ---

/// Most distinct keys one pigeon's latest-value store will hold. The store
/// is a single JSON object in a single Durable Object SQLite row, so this
/// is what bounds that row against a device that renames its keys across
/// firmware versions: past the cap the least-recently-reported keys are
/// evicted, and a report carrying more than this many keys is refused
/// whole (`400`) rather than partly applied. Sized well above the device
/// library's own per-report ceiling (`~/pigeon`'s
/// `CONFIG_PIGEON_TELEMETRY_MAX_KEYS`, default 8, range max 64) so a
/// fleet's accumulated key set has room, while the worst-case row stays a
/// small fraction of the platform's 2 MB row limit.
pub const MAX_TELEMETRY_KEYS: usize = 128;

/// Longest single telemetry key accepted, in bytes. `~/pigeon` truncates
/// keys at 31 bytes (`PIGEON_TELEMETRY_KEY_MAX`); this leaves headroom for
/// other clients while keeping the worst-case stored row bounded.
pub const MAX_TELEMETRY_KEY_BYTES: usize = 128;

/// Longest single telemetry value accepted, in bytes. `~/pigeon` truncates
/// values at 127 bytes (`PIGEON_TELEMETRY_VAL_MAX`); the same headroom
/// rationale as `MAX_TELEMETRY_KEY_BYTES`. Values are opaque strings to
/// dovecote, so this is the only thing bounding one.
pub const MAX_TELEMETRY_VALUE_BYTES: usize = 1024;

/// Most readings one batched telemetry report may carry. A device that
/// accumulates locally and sends periodically pays one worker request, one
/// Durable Object round trip and one queue message for the whole batch
/// instead of one of each per reading, which is the entire point of the
/// batch form -- see `docs/api.md`'s Telemetry section for the arithmetic.
///
/// 64 rather than a larger number because the win is already almost
/// entirely banked by then (64x fewer messages leaves the per-message
/// component at 1.6% of its original share) while the batch stays small
/// enough to survive one WebSocket frame, and because a device buffering
/// more than this many readings has a reporting-cadence problem that a
/// deeper buffer only hides.
pub const MAX_TELEMETRY_BATCH_READINGS: usize = 64;

/// Largest raw body a batched telemetry report may occupy, matching
/// [`MAX_LOG_CHUNK_BYTES`] and `objects/ws::MAX_WS_FRAME_BYTES` -- the
/// batch form is offered over the device WebSocket as well as HTTP, and a
/// batch that fits one transport but not the other would be a trap. It is
/// also what keeps the fan-out bounded: the per-reading key cap alone
/// would allow a batch expanding to thousands of history rows, while a 16
/// KiB body cannot express more than a couple of thousand key/value pairs
/// however they are distributed.
pub const MAX_TELEMETRY_BATCH_BYTES: usize = 16 * 1024;

/// How far into the past a batched reading's own timestamp may reach
/// before the server clamps it. Device-supplied timestamps are advisory:
/// an older reading is pulled forward to this boundary rather than
/// refused, so a device that was offline longer than this still delivers
/// its buffer (visibly stacked at the boundary) instead of losing it.
/// A day covers any realistic accumulate-while-offline window while
/// bounding how far a device can rewrite its own history.
pub const MAX_TELEMETRY_BACKDATE_SECS: i64 = 86_400;

/// One reading inside a batched telemetry report: the metrics a device
/// sampled at one moment, plus when it sampled them.
///
/// Two spellings of "when", because the devices that need this feature
/// most cannot express the obvious one. `~/pigeon` has no wall clock at
/// all -- no NTP, no RTC -- so `k_uptime_get()`
/// (monotonic milliseconds since boot) is the only time source on the
/// device -- which makes [`age_secs`](Self::age_secs), "this many seconds
/// before I sent the batch", the form real firmware can actually fill in.
/// [`at`](Self::at) is for clients that do have a clock (the pigeonhole
/// bridge, a gateway, a test harness) and is the more natural shape when
/// one is available.
///
/// Neither is trusted: both resolve against the server's own receive time
/// and are clamped into `[now - MAX_TELEMETRY_BACKDATE_SECS, now]`. A
/// reading with neither field is treated as "now".
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct TelemetryReading {
  /// Absolute unix seconds. Clamped, never trusted; a future timestamp
  /// resolves to the receive time.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub at: Option<i64>,
  /// Seconds before the batch was sent, for a device with no wall clock.
  /// Takes precedence over `at` if a client somehow sends both: a client
  /// filling this in is telling us it does not trust its own clock, and
  /// the relative form is the one that survives a wrong one.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub age_secs: Option<i64>,
  pub metrics: std::collections::HashMap<String, String>,
}

/// The batched form of a telemetry report body. Deliberately a struct with
/// one named field rather than a bare array so it can be told apart from
/// the flat `{"key":"value"}` form by shape alone -- see
/// [`TelemetryReportBody`].
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct TelemetryBatch {
  pub reports: Vec<TelemetryReading>,
}

/// What `POST /device/pigeons/:id/telemetry` (and the WebSocket
/// `telemetry` frame's `metrics`) accepts: the original flat map of one
/// reading's key/value pairs, or a batch of timestamped readings.
///
/// `#[serde(untagged)]` with `Batch` first is what makes the two
/// distinguishable without a version field. A flat report can only ever be
/// a map of strings to strings, so a body whose `reports` field holds an
/// array of objects cannot be a flat report, and a device that happens to
/// use `reports` as a telemetry key sends a *string* there, which fails
/// the batch shape and falls through to `Flat` unharmed.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(untagged)]
pub enum TelemetryReportBody {
  Batch(TelemetryBatch),
  Flat(std::collections::HashMap<String, String>),
}

#[cfg(test)]
mod connector_tests {
  use super::*;

  fn coap(identity: Option<&str>, secret: Option<&str>) -> Connector {
    Connector::Coap(CoapConfig {
      endpoint: "coaps://coap.pidgeiot.com:5684/device/pigeons/abc".to_string(),
      token: "tok".to_string(),
      tls_psk_identity: identity.map(str::to_string),
      tls_psk_secret: secret.map(str::to_string),
    })
  }

  fn nidd(claim_key: Option<&str>) -> Connector {
    Connector::Nidd(NiddConfig {
      endpoint: "nidd://VZWSCEF".to_string(),
      token: "tok".to_string(),
      imei: "490154203237518".to_string(),
      claim_key: claim_key.map(str::to_string),
    })
  }

  #[test]
  fn every_variant_reports_its_endpoint() {
    assert_eq!(
      Connector::Https(HttpsConfig {
        endpoint: "https://api.pidgeiot.com/device/pigeons/abc".to_string(),
        token: "tok".to_string(),
      })
      .endpoint(),
      "https://api.pidgeiot.com/device/pigeons/abc"
    );
    assert_eq!(
      coap(None, None).endpoint(),
      "coaps://coap.pidgeiot.com:5684/device/pigeons/abc"
    );
    assert_eq!(
      Connector::Mqtt(MqttConfig {
        endpoint: "mqtts://mqtt.pidgeiot.com:8883".to_string(),
        token: "tok".to_string(),
        tls_psk_identity: None,
        tls_psk_secret: None,
      })
      .endpoint(),
      "mqtts://mqtt.pidgeiot.com:8883"
    );
    assert_eq!(nidd(None).endpoint(), "nidd://VZWSCEF");
  }

  #[test]
  fn a_psk_pair_needs_both_halves() {
    assert_eq!(coap(Some("abc"), Some("hex")).psk(), Some(("abc", "hex")));
    // What a read route hands back: the identity survives, the secret does not.
    assert_eq!(coap(Some("abc"), None).psk(), None);
  }

  #[test]
  fn a_nidd_connector_round_trips() {
    let full = nidd(Some("00112233445566778899aabbccddeeff"));
    let json = serde_json::to_string(&full).unwrap();
    assert_eq!(serde_json::from_str::<Connector>(&json).unwrap(), full);

    // The minimum create body: everything but the IMEI is minted server-side.
    let minimal = serde_json::from_str::<Connector>(r#"{"Nidd":{"imei":"490154203237518"}}"#);
    assert_eq!(
      minimal.unwrap(),
      Connector::Nidd(NiddConfig {
        imei: "490154203237518".to_string(),
        ..NiddConfig::default()
      })
    );
  }

  #[test]
  fn a_nidd_pigeon_row_parses() {
    // A connector the build cannot parse reads back as the default `Https`
    // without a word, so the stored form has to survive the row conversion.
    let row = serde_json::from_value::<PigeonRow>(serde_json::json!({
      "id": "abc",
      "flock_id": Uuid::nil(),
      "connector": r#"{"Nidd":{"endpoint":"nidd://VZWSCEF","token":"","imei":"490154203237518","claim_key":null}}"#,
      "token_expires_at": 0.0,
      "updated_at": 0.0,
      "created_at": 0.0,
    }))
    .unwrap();
    let Connector::Nidd(config) = Pigeon::from(row).connector else {
      panic!("a stored Nidd connector should not fall back to the default");
    };
    assert_eq!(config.imei, "490154203237518");
    assert_eq!(config.endpoint, "nidd://VZWSCEF");
  }

  #[test]
  fn nidd_has_no_psk() {
    // The claim key must never reach a terminator as if it were one.
    assert_eq!(nidd(Some("00112233445566778899aabbccddeeff")).psk(), None);
  }

  #[test]
  fn imei_check_digit() {
    assert!(imei_is_valid("490154203237518"));
    assert!(!imei_is_valid("490154203237519"));
    assert!(!imei_is_valid("49015420323751"));
    assert!(!imei_is_valid("4901542032375180"));
    assert!(!imei_is_valid("49015420323751a"));
    assert!(!imei_is_valid(""));
  }
}

#[cfg(test)]
mod pigeon_update_request_tests {
  use super::*;

  #[test]
  fn a_connector_in_the_body_is_ignored() {
    // What a client built against the old shape still sends: it has to save
    // the rest of the form rather than fail the request.
    let body = r#"{"name":"renamed","connector":{"Https":{"endpoint":"","token":""}}}"#;
    let request = serde_json::from_str::<PigeonUpdateRequest>(body).unwrap();

    let round_tripped = serde_json::to_string(&request).unwrap();

    assert_eq!(request.name.as_deref(), Some("renamed"));
    assert!(!round_tripped.contains("connector"));
  }
}

#[cfg(test)]
mod pigeon_suspension_tests {
  use super::*;

  #[test]
  fn the_request_round_trips() {
    let request = serde_json::from_str::<PigeonSuspensionRequest>(r#"{"suspended":true}"#).unwrap();
    assert!(request.suspended);
    assert_eq!(
      serde_json::to_string(&request).unwrap(),
      r#"{"suspended":true}"#
    );
  }

  #[test]
  fn a_pigeon_without_the_key_is_live() {
    // What a dovecote deployed before the column answers with, and what
    // every cached row looks like: the key is omitted, not null.
    let json = serde_json::to_string(&Pigeon::default()).unwrap();
    assert!(!json.contains("suspended_at"));
    let pigeon = serde_json::from_str::<Pigeon>(&json).unwrap();
    assert_eq!(pigeon.suspended_at, None);
  }

  #[test]
  fn a_suspended_pigeon_carries_an_rfc3339_stamp() {
    let pigeon = Pigeon {
      suspended_at: Some(OffsetDateTime::UNIX_EPOCH),
      ..Pigeon::default()
    };
    let json = serde_json::to_string(&pigeon).unwrap();
    assert!(json.contains(r#""suspended_at":"1970-01-01T00:00:00Z""#));
    assert_eq!(serde_json::from_str::<Pigeon>(&json).unwrap(), pigeon);
  }
}

#[cfg(test)]
mod pigeon_last_seen_tests {
  use super::*;

  #[test]
  fn last_seen_at_is_absent_until_set_and_round_trips() {
    let json = serde_json::to_string(&Pigeon::default()).unwrap();
    assert!(!json.contains("last_seen_at"));
    assert_eq!(
      serde_json::from_str::<Pigeon>(&json).unwrap().last_seen_at,
      None
    );

    let pigeon = Pigeon {
      last_seen_at: Some(OffsetDateTime::UNIX_EPOCH),
      ..Pigeon::default()
    };
    let json = serde_json::to_string(&pigeon).unwrap();
    assert!(json.contains(r#""last_seen_at":"1970-01-01T00:00:00Z""#));
    assert_eq!(serde_json::from_str::<Pigeon>(&json).unwrap(), pigeon);
  }

  fn row(extra: &str) -> PigeonRow {
    let mut json = String::from(
      r#"{"id":"p","flock_id":"00000000-0000-0000-0000-000000000000","serial":null,"name":null,"tags":null,"connector":"{}","token_expires_at":0,"telemetry_endpoint":null,"board":null,"suspended_at":null,"updated_at":0,"created_at":0"#,
    );
    json.push_str(extra);
    json.push('}');
    serde_json::from_str(&json).unwrap()
  }

  #[test]
  fn a_row_without_a_stamp_reads_none() {
    assert_eq!(Pigeon::from(row("")).last_seen_at, None);
    assert_eq!(
      Pigeon::from(row(r#","last_seen_at":null"#)).last_seen_at,
      None
    );
    assert_eq!(
      Pigeon::from(row(r#","last_seen_at":1760000000"#)).last_seen_at,
      Some(OffsetDateTime::from_unix_timestamp(1_760_000_000).unwrap())
    );
  }

  #[test]
  fn the_running_interval_rides_the_row_and_nothing_else_does() {
    let interval = |extra: &str| Pigeon::from(row(extra)).telemetry_interval_secs;
    assert_eq!(interval(""), None);
    assert_eq!(interval(r#","current_config":null"#), None);
    assert_eq!(interval(r#","current_config":"{}""#), None);
    assert_eq!(interval(r#","current_config":"not json""#), None);
    let running = r#","current_config":"{\"telemetry_interval\":600,\"log\":\"inf\"}""#;
    assert_eq!(interval(running), Some(600));

    let json = serde_json::to_string(&Pigeon::from(row(running))).unwrap();
    assert!(json.contains(r#""telemetry_interval_secs":600"#));
    assert!(!json.contains("current_config"));
    assert!(
      !serde_json::to_string(&Pigeon::default())
        .unwrap()
        .contains("telemetry_interval")
    );
  }
}

#[cfg(test)]
mod telemetry_report_body_tests {
  use super::*;

  fn parse(json: &str) -> TelemetryReportBody {
    serde_json::from_str(json).expect("body should parse")
  }

  #[test]
  fn a_flat_map_still_parses_as_a_flat_report() {
    let TelemetryReportBody::Flat(metrics) = parse(r#"{"temp":"21.5","status":"ok"}"#) else {
      panic!("flat body should not parse as a batch");
    };
    assert_eq!(metrics["temp"], "21.5");
  }

  #[test]
  fn a_reports_array_parses_as_a_batch() {
    let TelemetryReportBody::Batch(batch) = parse(
      r#"{"reports":[{"age_secs":10,"metrics":{"temp":"21.5"}},{"at":1784390937,"metrics":{"temp":"21.6"}}]}"#,
    ) else {
      panic!("batch body should not parse as a flat report");
    };
    assert_eq!(batch.reports.len(), 2);
    assert_eq!(batch.reports[0].age_secs, Some(10));
    assert_eq!(batch.reports[0].at, None);
    assert_eq!(batch.reports[1].at, Some(1784390937));
    assert_eq!(batch.reports[1].metrics["temp"], "21.6");
  }

  #[test]
  fn a_reading_may_omit_both_timestamp_forms() {
    let TelemetryReportBody::Batch(batch) = parse(r#"{"reports":[{"metrics":{"temp":"21.5"}}]}"#)
    else {
      panic!("batch body should not parse as a flat report");
    };
    assert_eq!(batch.reports[0].at, None);
    assert_eq!(batch.reports[0].age_secs, None);
  }

  #[test]
  fn a_device_reporting_a_key_named_reports_is_not_mistaken_for_a_batch() {
    // The whole basis for telling the two forms apart without a version
    // field: a telemetry value is always a string, never an array.
    let TelemetryReportBody::Flat(metrics) = parse(r#"{"reports":"3","temp":"21.5"}"#) else {
      panic!("a string-valued `reports` key is a flat report, not a batch");
    };
    assert_eq!(metrics["reports"], "3");
    assert_eq!(metrics.len(), 2);
  }

  #[test]
  fn an_empty_batch_parses_and_is_left_for_the_caller_to_refuse() {
    let TelemetryReportBody::Batch(batch) = parse(r#"{"reports":[]}"#) else {
      panic!("an empty batch is still a batch");
    };
    assert!(batch.reports.is_empty());
  }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct TelemetryLatest {
  pub key: String,
  pub value: String,
  #[serde(with = "time::serde::rfc3339")]
  pub reported_at: OffsetDateTime,
}

impl TelemetryLatest {
  /// The DO stores each key's timestamp as unix seconds (`unixepoch()`),
  /// while the public shape is RFC 3339. This is the only conversion
  /// between the two.
  pub fn from_unix_seconds(key: String, value: String, reported_at: i64) -> Self {
    Self {
      key,
      value,
      reported_at: OffsetDateTime::from_unix_timestamp(reported_at)
        .unwrap_or(OffsetDateTime::UNIX_EPOCH),
    }
  }
}

// Postgres already hands back a native `OffsetDateTime` (unlike the DO's
// SQLite bindings), so `pigeon_telemetry_history` rows populate this
// directly — no `*Row` variant needed, same as `Flock`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct TelemetryHistoryPoint {
  pub pigeon_id: String,
  pub key: String,
  pub value: String,
  pub value_num: Option<f64>,
  #[serde(with = "time::serde::rfc3339")]
  pub reported_at: OffsetDateTime,
}

/// Most points either history read route will return for one request.
/// History stores one row per reported key, so a handful of keys at a
/// short interval reaches this within a day -- the cap is spent on the
/// newest points in range, and a response that hit it says so via
/// `TELEMETRY_HISTORY_TRUNCATED_HEADER`.
pub const TELEMETRY_HISTORY_MAX_POINTS: usize = 5000;

/// Set to `true`/`false` on every history response. The body stays a bare
/// `TelemetryHistoryPoint` array, so this is the only way a caller can
/// tell a complete range from the newest slice of a longer one -- an
/// absent header means a backend too old to report either way.
pub const TELEMETRY_HISTORY_TRUNCATED_HEADER: &str = "X-Telemetry-Truncated";

// Query params shared by both history read routes (GET
// /pigeons/:id/telemetry/history, GET /flocks/:id/telemetry/history).
// All optional: no key filter returns every key, no range returns
// everything within `TELEMETRY_HISTORY_MAX_POINTS`.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct TelemetryHistoryQuery {
  pub key: Option<String>,
  /// Comma-separated keys, for a caller drawing several series at once (a
  /// GPS track needs `gps_lat,gps_lon` and nothing else). Separate from
  /// `key` rather than replacing it because query strings deserialize
  /// through `serde_urlencoded`, which has no repeated-parameter form --
  /// and because `key` is already a shipped parameter.
  pub keys: Option<String>,
  #[serde(default, with = "time::serde::rfc3339::option")]
  pub since: Option<OffsetDateTime>,
  #[serde(default, with = "time::serde::rfc3339::option")]
  pub until: Option<OffsetDateTime>,
  /// Opts into the pre-bucketing response shape: flat `TelemetryHistoryPoint`s
  /// (one per key per report), capped at `TELEMETRY_HISTORY_MAX_POINTS` and
  /// flagged via `TELEMETRY_HISTORY_TRUNCATED_HEADER` when a range holds
  /// more. The default (this absent/false) is bucketed instead --
  /// `TelemetryHistoryBucket`s, unbounded range, no truncation -- see that
  /// type's doc comment. This backstop exists for callers that need real
  /// per-report values rather than a bucket's aggregate: `fancier`'s GPS
  /// track widget needs `gps_lat`/`gps_lon` paired from the same report,
  /// which a bucket mean can't reconstruct, and the connection-badge
  /// "last seen" check needs the true latest timestamp, not a bucket's
  /// start. Both stay on `raw=true` deliberately -- see dovecote's
  /// `helpers/telemetry.rs`.
  #[serde(default)]
  pub raw: bool,
}

impl TelemetryHistoryQuery {
  /// The union of `key` and `keys` as one filter list, or `None` for "every
  /// key". Blank entries are dropped so a trailing comma or an empty
  /// `keys=` behaves like no filter at all rather than matching a key named
  /// "" and returning nothing.
  pub fn key_list(&self) -> Option<Vec<String>> {
    let mut keys: Vec<String> = self
      .key
      .iter()
      .map(String::as_str)
      .chain(self.keys.iter().flat_map(|k| k.split(',')))
      .map(str::trim)
      .filter(|k| !k.is_empty())
      .map(str::to_string)
      .collect();
    keys.sort();
    keys.dedup();
    (!keys.is_empty()).then_some(keys)
  }
}

#[cfg(test)]
mod telemetry_history_query_tests {
  use super::*;

  fn query(key: Option<&str>, keys: Option<&str>) -> TelemetryHistoryQuery {
    TelemetryHistoryQuery {
      key: key.map(str::to_string),
      keys: keys.map(str::to_string),
      ..Default::default()
    }
  }

  #[test]
  fn no_filter_means_every_key() {
    assert_eq!(query(None, None).key_list(), None);
  }

  #[test]
  fn blank_entries_do_not_become_a_filter() {
    assert_eq!(query(None, Some("")).key_list(), None);
    assert_eq!(query(None, Some(" , ,")).key_list(), None);
  }

  #[test]
  fn csv_is_split_and_trimmed() {
    assert_eq!(
      query(None, Some("gps_lat, gps_lon ,")).key_list(),
      Some(vec!["gps_lat".to_string(), "gps_lon".to_string()])
    );
  }

  #[test]
  fn single_key_and_csv_merge_without_duplicates() {
    assert_eq!(
      query(Some("gps_lat"), Some("gps_lon,gps_lat")).key_list(),
      Some(vec!["gps_lat".to_string(), "gps_lon".to_string()])
    );
  }
}

/// The default telemetry-history response bounds itself by BUCKETING
/// instead of truncating: a point is one key at one timestamp, so a
/// handful of keys reported every reporting cycle blows past
/// `TELEMETRY_HISTORY_MAX_POINTS` within a day regardless of how long a
/// range was asked for, and truncating always drops the same thing --
/// everything before the newest slice. Downsampling to a fixed target
/// bucket count instead makes every range drawable and the response size
/// roughly constant, at the cost of the bucket's own width standing in for
/// individual timestamps. `raw=true` (`TelemetryHistoryQuery::raw`) keeps
/// the old flat/truncating shape for callers that need real per-report
/// values.
pub const TELEMETRY_HISTORY_BUCKET_TARGET: usize = 360;

/// One time bucket's aggregate for one pigeon/key -- the bucketed history
/// routes' response element (`Vec<TelemetryHistoryBucket>`, ascending by
/// `bucket_start`, no cap and no truncation: see
/// `TELEMETRY_HISTORY_BUCKET_TARGET`'s doc comment for why bucketing makes
/// both unnecessary).
///
/// `min`/`max`/`mean` are `None` for a bucket whose values never parsed as
/// numeric (a non-numeric key, e.g. a firmware version string) -- `last`
/// still carries the raw string either way, since a bucket always has at
/// least one report backing it. `count` is how many reports landed in the
/// bucket, not how many of those were numeric.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct TelemetryHistoryBucket {
  pub pigeon_id: String,
  pub key: String,
  /// Where the bucket's grid slot begins, which can be up to one bucket before any reading in it.
  #[serde(with = "time::serde::rfc3339")]
  pub bucket_start: OffsetDateTime,
  /// When the bucket's newest reading was reported, the one `last` holds. `None` only from a
  /// server that predates the field.
  #[serde(default, with = "time::serde::rfc3339::option")]
  pub last_at: Option<OffsetDateTime>,
  pub min: Option<f64>,
  pub max: Option<f64>,
  pub mean: Option<f64>,
  pub last: String,
  pub count: i64,
}

impl TelemetryHistoryBucket {
  /// The time a chart draws this bucket at: its newest reading, so a lone reading lands on its
  /// own time rather than on the slot's start.
  pub fn plotted_at(&self) -> OffsetDateTime {
    self.last_at.unwrap_or(self.bucket_start)
  }
}

/// Bucket width (seconds) for a since/until range, aimed at
/// `TELEMETRY_HISTORY_BUCKET_TARGET` buckets across it. Floored at one
/// second -- a sub-second span (or a defensively-handled inverted range,
/// `until` before `since`) would otherwise divide down to zero or
/// negative, which `date_bin` can't use as a stride. Pure so the bucket
/// math is testable without a database; the SQL side (dovecote's
/// `helpers/telemetry.rs`) passes this straight into Postgres's
/// `make_interval(secs => ...)`.
pub fn telemetry_bucket_width_secs(since: OffsetDateTime, until: OffsetDateTime) -> f64 {
  let span = (until - since).as_seconds_f64();
  (span / TELEMETRY_HISTORY_BUCKET_TARGET as f64).max(1.0)
}

#[cfg(test)]
mod telemetry_bucket_width_tests {
  use super::*;
  use time::macros::datetime;

  /// A dashboard deployed ahead of its server must still parse every bucket, or each live graph
  /// falls back to the preview.
  #[test]
  fn a_bucket_without_last_at_parses_and_plots_at_its_start() {
    let bucket: TelemetryHistoryBucket = serde_json::from_str(
      r#"{"pigeon_id":"p","key":"temp","bucket_start":"2026-07-17T15:30:00Z",
          "min":1.0,"max":2.0,"mean":1.5,"last":"2","count":2}"#,
    )
    .expect("a bucket without last_at");
    assert_eq!(bucket.last_at, None);
    assert_eq!(bucket.plotted_at(), datetime!(2026-07-17 15:30:00 UTC));
  }

  #[test]
  fn one_day_divides_evenly() {
    let since = datetime!(2026-08-17 00:00:00 UTC);
    let until = datetime!(2026-08-18 00:00:00 UTC);
    assert_eq!(telemetry_bucket_width_secs(since, until), 240.0);
  }

  #[test]
  fn short_range_floors_at_one_second() {
    let since = datetime!(2026-08-17 00:00:00 UTC);
    let until = since + time::Duration::seconds(60);
    assert_eq!(telemetry_bucket_width_secs(since, until), 1.0);
  }

  #[test]
  fn zero_width_range_floors_at_one_second() {
    let t = datetime!(2026-08-17 00:00:00 UTC);
    assert_eq!(telemetry_bucket_width_secs(t, t), 1.0);
  }

  #[test]
  fn inverted_range_floors_at_one_second_instead_of_going_negative() {
    let since = datetime!(2026-08-17 00:00:00 UTC);
    let until = since - time::Duration::seconds(60);
    assert_eq!(telemetry_bucket_width_secs(since, until), 1.0);
  }

  #[test]
  fn thirteen_months_stays_a_sane_width() {
    let since = datetime!(2025-07-17 00:00:00 UTC);
    let until = datetime!(2026-08-17 00:00:00 UTC);
    let width = telemetry_bucket_width_secs(since, until);
    // ~13 months / 360 buckets is on the order of a day -- just a sanity
    // bound, not a pinned exact value that would break on leap-day drift.
    assert!(width > 60.0 * 60.0 * 12.0 && width < 60.0 * 60.0 * 48.0);
  }
}

// --- Device logs ---

/// Size cap enforced by dovecote's `POST /device/pigeons/:id/logs` route
/// (`objects/pigeons.rs::report_logs_device`) on a single log chunk body --
/// Zephyr `CONFIG_LOG_DICTIONARY_SUPPORT` records are compact by design, so
/// this is generous headroom, not a tuned limit. Exported so any future
/// device-side or dashboard-side caller can pre-check without duplicating
/// the number.
pub const MAX_LOG_CHUNK_BYTES: usize = 16 * 1024;

// DB model for the DO's `pigeon_log_chunks` bounded ring buffer (SQLite
// integer timestamp, like the other `*Row` types in this file). `data` is
// already base64 text in storage (see `objects/pigeons.rs`) -- same
// convention as `device_public_key`/device tokens elsewhere in this
// codebase -- so no bytes<->base64 conversion happens at this boundary.
#[derive(Deserialize, Debug)]
pub struct PigeonLogChunkRow {
  pub id: i64,
  pub data: String,
  #[serde(deserialize_with = "deserialize_unix_float_to_i64")]
  pub received_at: i64,
}

impl From<PigeonLogChunkRow> for PigeonLogChunk {
  fn from(row: PigeonLogChunkRow) -> Self {
    Self {
      id: row.id,
      data: row.data,
      received_at: OffsetDateTime::from_unix_timestamp(row.received_at)
        .unwrap_or(OffsetDateTime::UNIX_EPOCH),
    }
  }
}

/// One stored device dictionary-log chunk, returned base64-encoded for
/// host-side decode (`GET /pigeons/:id/logs`) -- the backend has no access
/// to the firmware's own dictionary/ELF needed to decode these itself; see
/// the sibling `~/pigeon` Zephyr library's `CLAUDE.md`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct PigeonLogChunk {
  pub id: i64,
  pub data: String,
  #[serde(with = "time::serde::rfc3339")]
  pub received_at: OffsetDateTime,
}

// --- Device log dictionary ---

/// Size cap enforced by dovecote's `PUT /pigeons/:pigeon_id/log-dictionary`
/// route on an uploaded `log_dictionary.json` -- a real build's database is
/// tens-to-hundreds of KB (string mappings dominate; optional base64 ELF
/// string sections can add more), so 4MB is generous headroom, not a tuned
/// limit. Exported so the dashboard can pre-check a selected file without
/// duplicating the number, same convention as `MAX_FIRMWARE_BYTES` below.
pub const MAX_LOG_DICTIONARY_BYTES: usize = 4 * 1024 * 1024;

/// Response of `PUT /pigeons/:pigeon_id/log-dictionary` -- lightweight
/// metadata about the dictionary just stored, extracted server-side from the
/// uploaded JSON itself (never trusted separately from it). The dictionary
/// body is only ever read back via the `GET` route, which returns the raw
/// JSON document unwrapped -- Zephyr's own schema, not a capsules type, so
/// the dashboard's decoder and Zephyr's `log_parser.py` read the same bytes.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct LogDictionaryInfo {
  /// Stored size in bytes.
  pub size: i64,
  /// The database's own `build_id` field, if present -- ties the dictionary
  /// back to the firmware build that produced it (a dictionary only decodes
  /// the build it came from; a mismatched one yields garbage strings).
  pub build_id: Option<String>,
  /// The database's own `version` field (Zephyr dictionary DB format
  /// version, 3 as of Zephyr v4.x), if present.
  pub version: Option<i64>,
}

// --- Firmware / FOTA ---

/// Size cap enforced by dovecote's `POST /flocks/:flock_id/firmware` route
/// -- this fleet's signed MCUboot application images run ~300KB-1MB
/// (`~/pigeon-examples/build/dfu_application.zip`), so 2MB is generous
/// headroom, not a tuned limit. Exported so any future device-side or
/// dashboard-side caller can pre-check without duplicating the number.
pub const MAX_FIRMWARE_BYTES: usize = 2 * 1024 * 1024;

/// Shape embedded at `target_config.firmware` in a pigeon's shadow -- the
/// shadow-driven update signal. A nested object, not a flat key, since
/// Zephyr's `json_obj_parse` supports nested objects via
/// `JSON_OBJ_DESCR_OBJECT`, and old firmware ignores unknown top-level keys
/// either way, so this is backward-compatible with devices that predate
/// FOTA. `sha256` is lowercase hex (not base64) -- mbedTLS/PSA sha256 on the
/// device side naturally produces raw bytes to hex-compare, and hex is more
/// debuggable from the dashboard. This is also the exact response shape of
/// the DO-internal `/pigeon/device/firmware/target` route (see
/// `objects/pigeons.rs::get_firmware_target_device`), which the gateway's
/// `GET /device/pigeons/:id/firmware` route (`lib.rs`) uses to resolve
/// which R2 object to stream back -- the firmware bytes themselves never
/// pass through the pigeon's Durable Object (SQLite is not viable for
/// MB-sized blobs).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct FirmwareTarget {
  pub version: String,
  pub size: i64,
  pub sha256: String,
}

/// One uploaded firmware image, in the Postgres catalog its organization's
/// flocks share (a personal flock has its own), unlike per-pigeon state
/// (connector, telemetry_endpoint, etc.) which lives in that pigeon's own
/// Durable Object. No `*Row` variant is needed since Postgres hands back a
/// native `OffsetDateTime` directly (same as `Flock`). The actual binary lives in R2,
/// content-addressed by `sha256` (key `firmware/<sha256>.bin`) --
/// re-uploading identical bytes to the same catalog (even under a new
/// `version` label) updates this row in place rather than duplicating the
/// R2 object. A pigeon's *assigned* firmware is a separate, per-pigeon
/// concern living in that pigeon's own shadow (see `FirmwareTarget` above),
/// not here.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct FirmwareImage {
  pub id: Uuid,
  /// The flock the catalog was read through.
  pub flock_id: Uuid,
  pub version: String,
  pub size: i64,
  pub sha256: String,
  // The Zephyr `CONFIG_BOARD_TARGET` string this image was built for (e.g.
  // "circuitdojo_feather/nrf9160/ns") -- required on every NEW upload via
  // `FirmwareUploadQuery::board` below, but `Option` here since
  // pre-existing catalog rows predate the column and stay untagged
  // (`NULL`) until an operator retags them. Enforced against
  // `Pigeon::board` before a shadow assignment is accepted -- see
  // `objects/pigeons.rs::check_firmware_board_compat` in `dovecote`.
  pub board: Option<String>,
  /// The one pigeon this image is built for, when its endpoint and token are in the bytes;
  /// `None` for an image any pigeon of the catalog may take. dovecote assigns and serves a bound
  /// image to that pigeon only.
  pub bound_pigeon_id: Option<String>,
  /// Whether its maker offers this image to the organizations that hold pigeons it made.
  #[serde(default)]
  pub released: bool,
  #[serde(with = "time::serde::rfc3339")]
  pub uploaded_at: OffsetDateTime,
}

/// Query params for `POST /flocks/:flock_id/firmware` -- `size`/`sha256`
/// are deliberately absent: both are computed server-side from the
/// uploaded bytes, never trusted from the client (see
/// `helpers/firmware.rs::sha256_hex`). `board` is required, unlike
/// `FirmwareImage::board` above being `Option` -- every NEW upload must
/// declare what it was built for; only pre-existing rows from before this
/// field existed are allowed to stay untagged.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct FirmwareUploadQuery {
  pub version: String,
  pub board: String,
  /// Binds the image to this pigeon of the flock. A re-upload of the same bytes must state the
  /// binding they already carry, so a binding is never dropped, moved or added by one.
  pub bound_pigeon_id: Option<String>,
}

/// Body of `PUT /flocks/:flock_id/firmware/:firmware_id/binding`: binds an unbound catalog row
/// to one pigeon of its flock, for good.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct FirmwareBindingRequest {
  pub pigeon_id: String,
}

/// Body of `PUT /flocks/:flock_id/firmware/:firmware_id/release`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct FirmwareReleaseRequest {
  pub released: bool,
}

#[cfg(test)]
mod firmware_tests {
  use super::*;

  #[test]
  fn an_image_from_a_dovecote_without_bindings_reads_unbound() {
    let image: FirmwareImage = serde_json::from_str(
      r#"{"id":"00000000-0000-0000-0000-000000000001",
          "flock_id":"00000000-0000-0000-0000-000000000002",
          "version":"1.0.0","size":10,"sha256":"ab","board":null,
          "uploaded_at":"2026-07-17T15:21:08Z"}"#,
    )
    .expect("parses");
    assert_eq!(image.bound_pigeon_id, None);
  }

  #[test]
  fn an_upload_names_no_binding_unless_asked() {
    let query: FirmwareUploadQuery =
      serde_json::from_str(r#"{"version":"1.0.0","board":"b"}"#).expect("parses");
    assert_eq!(query.bound_pigeon_id, None);
  }
}

// --- Alerts ---
//
// Model follows docs/design/alerts-triggers.md §1, with one deliberate
// simplification (see `AlertCondition::MissingReport`'s own doc comment).
// `Threshold` and `RateOfChange` are both evaluated by dovecote's
// ingest-hook evaluator (`check_telemetry_alerts_batch`,
// `dovecote/src/helpers/alerts.rs`); `DeviceState`/`MissingReport` are both
// evaluated by its Cron-Trigger-driven scheduled sweep instead
// (`evaluate_scheduled_alerts`, same file) -- see the design doc §2.2/§2.4
// for why absence-of-signal conditions can't be decided at ingest time.

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum Comparator {
  Gt,
  Gte,
  Lt,
  Lte,
  Eq,
}

impl Comparator {
  pub fn evaluate(&self, observed: f64, threshold: f64) -> bool {
    match self {
      Comparator::Gt => observed > threshold,
      Comparator::Gte => observed >= threshold,
      Comparator::Lt => observed < threshold,
      Comparator::Lte => observed <= threshold,
      Comparator::Eq => observed == threshold,
    }
  }
}

impl Default for Comparator {
  fn default() -> Self {
    Comparator::Eq
  }
}

/// Mirrors `fancier::helpers::connection_state::ConnectionState` today,
/// minus `Unknown` -- an alert on "we've never heard from this pigeon" is
/// exactly what `MissingReport` already models, and it needs different
/// semantics anyway (an `Unknown` pigeon has no `interval_secs` to compute
/// an age against). See design doc §1.1/§1.3.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum ConnectionStateKind {
  Offline,
  Stale,
}

/// A boolean predicate over one pigeon's (or one flock's) observable state
/// (design doc §1.1). `Threshold` and `RateOfChange` are both fully
/// evaluated by `check_telemetry_alerts_batch` at every telemetry ingest,
/// against each reading that carries the key as a number: a reading
/// without it decides nothing, so a true episode stays open across it;
/// `DeviceState` and `MissingReport` are both absence-of-signal conditions
/// by definition (design doc §2.4) -- "went offline/stale" or "nothing
/// arrived in N seconds" can't be usefully decided at the moment a report
/// just arrived (that arrival itself proves the pigeon is online), so
/// neither is evaluated by the ingest-triggered hook. Both are instead
/// evaluated by dovecote's Cron-Trigger-driven scheduled sweep
/// (`helpers/alerts.rs::evaluate_scheduled_alerts`) -- see that function's
/// own doc comment for how it derives a pigeon's last-seen signal.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum AlertCondition {
  /// `key`'s numeric value compares true against `value`, and still does on a reading at least
  /// `hold_secs` after the one that opened the episode, which is the one that fires. The hold is
  /// counted between readings of `key`, so a key sent once (a boot's `reset_cause`) fires on its
  /// own reading only with a hold of 0. A hold under 60 seconds also holds the resolve: a firing
  /// alert resolves on the first reading back across the bound at least 60 seconds after its
  /// last crossing reading, so a noisy key mails one fire and one resolve per noisy spell.
  Threshold {
    key: String,
    comparator: Comparator,
    value: f64,
    /// Seconds the bound must stay crossed before firing, from 0 to `MAX_ALERT_HOLD_SECS`;
    /// absent means 60. `0` fires on the crossing reading.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hold_secs: Option<i64>,
  },
  /// The pigeon's connection state is `state`, held for at least `min_duration_secs` when set,
  /// counted from when its silence crossed that state's threshold
  /// (`connection_state::thresholds`), not from its last contact.
  DeviceState {
    state: ConnectionStateKind,
    min_duration_secs: Option<i64>,
  },
  /// No telemetry (any key) reported in at least `max_silence_secs` -- a
  /// simplification of the design doc's `MissingReport { key:
  /// Option<String>, window_secs: i64 }` sketch (§1.1): dropping the
  /// optional per-key scoping keeps this a straightforward "heartbeat"
  /// check (has this pigeon reported *anything* recently) rather than a
  /// per-metric absence check, which `Threshold` combined with a
  /// dashboard-side "hasn't crossed in a while" isn't really a fit for
  /// anyway. Evaluated by the same sweep as `DeviceState` -- see
  /// `evaluate_scheduled_alerts`'s doc comment (`dovecote/src/helpers/alerts.rs`)
  /// -- but fires on the first sweep that sees the window crossed, since
  /// `max_silence_secs` is already the duration a fixed debounce would
  /// otherwise re-impose on top.
  MissingReport { max_silence_secs: i64 },
  /// `key`'s numeric value has moved by more than `max_delta` (`|new - old| > max_delta`) since
  /// the previous report of that same key (design doc §1.1/§2.2). A step cannot stay true, so
  /// this fires on the step itself, and resolves on the first report that does not step, at
  /// least 60 seconds after the last step. A noisy spell is therefore one fire and one resolve
  /// however long it lasts, unless a report that does not step lands a minute after a step.
  ///
  /// `window_secs`, if set, bounds how far apart the two samples may be: across a longer gap
  /// (a pigeon offline for a day resuming at a very different reading) the comparison is skipped
  /// rather than fired. `None` compares against the previous report however old it is.
  ///
  /// The previous value is the latest-value store's entry from just before the reading
  /// overwrote it (dovecote's `merge_batch`), so inside a batch each reading is compared with
  /// the one before it. A key with no previous entry, this pigeon's first report of it, decides
  /// nothing.
  RateOfChange {
    key: String,
    max_delta: f64,
    window_secs: Option<i64>,
  },
}

impl Default for AlertCondition {
  fn default() -> Self {
    AlertCondition::Threshold {
      key: String::new(),
      comparator: Comparator::default(),
      value: 0.0,
      hold_secs: None,
    }
  }
}

/// Longest `Threshold` hold an alert may ask for, so a typo cannot keep an episode from ever
/// firing.
pub const MAX_ALERT_HOLD_SECS: i64 = 86_400;

impl AlertCondition {
  /// Whether a `Threshold`'s `hold_secs`, when set, lies in `0..=MAX_ALERT_HOLD_SECS`. Every
  /// other condition has no hold and passes.
  pub fn hold_in_range(&self) -> bool {
    match self {
      AlertCondition::Threshold {
        hold_secs: Some(secs),
        ..
      } => (0..=MAX_ALERT_HOLD_SECS).contains(secs),
      _ => true,
    }
  }
}

/// Upper bound on `AlertChannel::Email`'s recipient list. One transition
/// sends one message per address, so this is the fan-out a single threshold
/// crossing can buy; eight covers an on-call rotation and a shared inbox
/// without letting one alert become a mailing list.
pub const MAX_ALERT_RECIPIENTS: usize = 8;

/// Upper bound on `AlertDefinition::notes`. The notes ride in every
/// notification the definition sends and in every list response that
/// carries it, so this is sized for the operator context that belongs next
/// to an alert -- a runbook link, which cabinet to check first -- not for a
/// procedure document.
pub const MAX_ALERT_NOTES_BYTES: usize = 1024;

/// Delivery channel for a fired/cleared alert (design doc §3). `Email` is
/// the only variant today -- kept as an enum (rather than a bare struct) so
/// adding `Webhook`/`Sms`/`Push` later is additive, matching how
/// `Connector` already lets `Pigeon` support more than one protocol without
/// a rewrite. An empty `to` means "use the owning flock's stored
/// `owner_email`" (design doc §3.4); a non-empty one names the addresses
/// explicitly, each of which must already be tied to the account (see
/// `docs/api.md`).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum AlertChannel {
  Email {
    /// Also accepts the single-address shapes stored before this was a
    /// list (`null`, or one bare string), so definitions written by the
    /// earlier model keep loading without a backfill.
    #[serde(default, deserialize_with = "deserialize_recipients")]
    to: Vec<String>,
  },
}

fn deserialize_recipients<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
  D: serde::Deserializer<'de>,
{
  #[derive(Deserialize)]
  #[serde(untagged)]
  enum Recipients {
    One(String),
    Many(Vec<String>),
  }

  Ok(match Option::<Recipients>::deserialize(deserializer)? {
    Some(Recipients::One(one)) if !one.trim().is_empty() => vec![one],
    Some(Recipients::Many(many)) => many,
    _ => Vec::new(),
  })
}

impl Default for AlertChannel {
  fn default() -> Self {
    AlertChannel::Email { to: Vec::new() }
  }
}

/// Normalizes and checks a recipient list against the addresses this
/// account may aim an alert at. Trims, lowercases and drops duplicates and
/// blanks, then refuses the whole list if it is too long or names an
/// address that is neither plausibly formed nor in `allowed`. Shared so the
/// dashboard can refuse a list before sending it and the routes can refuse
/// the same list on arrival.
pub fn normalize_alert_recipients(
  to: &[String],
  allowed: &[String],
) -> Result<Vec<String>, AlertRecipientRejection> {
  let mut normalized: Vec<String> = Vec::with_capacity(to.len());
  for address in to {
    let address = address.trim().to_lowercase();
    if address.is_empty() {
      continue;
    }
    if !contact::is_plausible_email(&address) {
      return Err(AlertRecipientRejection::Malformed);
    }
    if !allowed
      .iter()
      .any(|a| a.trim().eq_ignore_ascii_case(&address))
    {
      return Err(AlertRecipientRejection::NotAllowed);
    }
    if !normalized.contains(&address) {
      normalized.push(address);
    }
  }
  if normalized.len() > MAX_ALERT_RECIPIENTS {
    return Err(AlertRecipientRejection::TooMany);
  }
  Ok(normalized)
}

/// Why a recipient list was refused. Carries no address, so a route can
/// log or return the reason without echoing what was submitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertRecipientRejection {
  Malformed,
  NotAllowed,
  TooMany,
}

impl AlertRecipientRejection {
  pub fn message(&self) -> &'static str {
    match self {
      AlertRecipientRejection::Malformed => {
        "Bad Request: one of the alert's email recipients is not a valid address"
      }
      AlertRecipientRejection::NotAllowed => {
        "Bad Request: alert email recipients must be your account's verified address or a \
         member of the organization that owns this flock"
      }
      AlertRecipientRejection::TooMany => "Bad Request: too many alert email recipients",
    }
  }
}

/// Trims an alert's notes and drops them entirely when empty, so "no notes"
/// has one representation. `Err` when past `MAX_ALERT_NOTES_BYTES`.
pub fn normalize_alert_notes(notes: Option<&str>) -> Result<Option<String>, ()> {
  let Some(notes) = notes.map(str::trim).filter(|n| !n.is_empty()) else {
    return Ok(None);
  };
  if notes.len() > MAX_ALERT_NOTES_BYTES {
    return Err(());
  }
  Ok(Some(notes.to_string()))
}

/// Mirrors ThingsBoard's alarm severity framing (design doc §2.3) -- carried
/// through to the notification email's subject/badge color. Stored as plain
/// `TEXT` in Postgres (not JSONB like `condition`/`channel`), so this has
/// its own `FromStr`/`as_str` rather than going through `serde_json`.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum AlertSeverity {
  Warning,
  Critical,
}

impl AlertSeverity {
  pub fn as_str(&self) -> &'static str {
    match self {
      AlertSeverity::Warning => "warning",
      AlertSeverity::Critical => "critical",
    }
  }
}

impl std::str::FromStr for AlertSeverity {
  type Err = String;

  fn from_str(s: &str) -> Result<Self, Self::Err> {
    match s {
      "warning" => Ok(AlertSeverity::Warning),
      "critical" => Ok(AlertSeverity::Critical),
      other => Err(format!("invalid alert severity '{other}'")),
    }
  }
}

impl Default for AlertSeverity {
  fn default() -> Self {
    AlertSeverity::Warning
  }
}

/// Which pigeon(s) an `AlertDefinition` applies to (design doc §1.2) --
/// mutually exclusive, mirrors how `Connector`/`TelemetryEndpoint` are
/// already per-pigeon while `FirmwareImage` is already per-flock in this
/// same codebase. A flock-scoped alert evaluates independently per pigeon
/// currently in that flock (one `AlertState` row per `(definition_id,
/// pigeon_id)` -- see `AlertState` below), not one combined state for the
/// whole flock.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum AlertScope {
  Pigeon(String),
  Flock(Uuid),
}

/// DB model for one row of Postgres's `alert_definitions` table (design doc
/// §1.4) -- `condition`/`channel` arrive as `::text`-cast JSONB (see
/// `dovecote/src/helpers/alerts.rs`, which SELECTs them cast to text since
/// this workspace's `tokio-postgres` isn't built with the
/// `with-serde_json-1` feature), `severity` as its own plain-text column.
/// Postgres already hands back a native `OffsetDateTime` for
/// `TIMESTAMPTZ` columns (unlike the DO's SQLite bindings elsewhere in this
/// crate), so no epoch-float `deserialize_with` is needed here, same as
/// `Flock`/`FirmwareImage`.
#[derive(Deserialize, Debug)]
pub struct AlertDefinitionRow {
  pub id: Uuid,
  pub user_id: Uuid,
  pub flock_id: Option<Uuid>,
  pub pigeon_id: Option<String>,
  pub name: String,
  pub condition: String,
  pub severity: String,
  pub channel: String,
  pub notes: Option<String>,
  pub enabled: bool,
  pub created_at: OffsetDateTime,
  pub updated_at: OffsetDateTime,
}

impl From<AlertDefinitionRow> for AlertDefinition {
  fn from(row: AlertDefinitionRow) -> Self {
    // Postgres's CHECK constraint (see init-db.sql) guarantees exactly one
    // of pigeon_id/flock_id is set for any real row -- the (None, None) arm
    // below should be unreachable, but falls back to an empty pigeon scope
    // rather than panicking, matching this crate's existing
    // permissive-on-malformed-stored-data convention (e.g. PigeonRow's
    // `connector` parse).
    let scope = match (row.pigeon_id, row.flock_id) {
      (Some(id), _) => AlertScope::Pigeon(id),
      (None, Some(id)) => AlertScope::Flock(id),
      (None, None) => AlertScope::Pigeon(String::new()),
    };

    Self {
      id: row.id,
      user_id: row.user_id,
      scope,
      name: row.name,
      condition: serde_json::from_str(&row.condition).unwrap_or_default(),
      severity: row.severity.parse().unwrap_or_default(),
      channel: serde_json::from_str(&row.channel).unwrap_or_default(),
      notes: row.notes,
      enabled: row.enabled,
      created_at: row.created_at,
      updated_at: row.updated_at,
    }
  }
}

/// Public API model for one user-defined alert (design doc §1.4) --
/// Postgres-only, not DO-mirrored (same reasoning already applied to
/// `FirmwareImage`: this is dashboard-authored config with no device-facing
/// counterpart, and a flock-scoped alert has no DO to live in at all).
/// Debounce/fired-state deliberately does NOT live on this struct -- see
/// `AlertState` below for why a flock-scoped alert needs one state row per
/// pigeon it applies to, not one shared state on the definition itself.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct AlertDefinition {
  pub id: Uuid,
  pub user_id: Uuid,
  pub scope: AlertScope,
  pub name: String,
  pub condition: AlertCondition,
  pub severity: AlertSeverity,
  pub channel: AlertChannel,
  /// Free text the operator wrote for whoever reads the notification --
  /// what to check first, a runbook link. Never interpreted, only shown.
  #[serde(default)]
  pub notes: Option<String>,
  pub enabled: bool,
  #[serde(with = "time::serde::rfc3339")]
  pub created_at: OffsetDateTime,
  #[serde(with = "time::serde::rfc3339")]
  pub updated_at: OffsetDateTime,
}

/// Body for `POST /pigeons/:pigeon_id/alerts` and `POST
/// /flocks/:flock_id/alerts` -- scope is deliberately NOT part of this
/// request body; it's implied by which route was hit (and which
/// owner-gate, `PigeonAccess`/`FlockAccess`, already passed), not trusted
/// from the client.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct AlertDefinitionCreateRequest {
  pub name: String,
  pub condition: AlertCondition,
  #[serde(default)]
  pub severity: AlertSeverity,
  pub channel: AlertChannel,
  #[serde(default)]
  pub notes: Option<String>,
}

/// Body for `PUT /alerts/:alert_id` -- `None` keeps the current value for
/// that field, same partial-update convention as `PigeonUpdateRequest`.
/// Notes are cleared by sending an empty string, since an omitted `notes`
/// already means "leave them alone".
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct AlertDefinitionUpdateRequest {
  pub name: Option<String>,
  pub condition: Option<AlertCondition>,
  pub severity: Option<AlertSeverity>,
  pub channel: Option<AlertChannel>,
  pub notes: Option<String>,
  pub enabled: Option<bool>,
}

/// Debounce/hysteresis + fired-state tracking (design doc §2.3) -- one row
/// per `(alert_definition_id, pigeon_id)` pair, NOT per definition, because
/// a flock-scoped alert fires/clears independently per pigeon it applies to
/// (five pigeons going offline is five clear notifications, not one
/// ambiguous one). `status` mirrors ThingsBoard's raise/clear alarm
/// lifecycle: `Ok -> Firing` only once the condition has been continuously
/// true for the definition's own debounce window (none for `MissingReport`,
/// whose window is the debounce, or for `RateOfChange`, which fires on the
/// step), sending exactly one "fired" email on that transition;
/// `Firing -> Ok` sends exactly one "cleared" email on the reverse
/// transition, which a `RateOfChange` takes no sooner than 60 seconds after
/// its last step. No `*Row` variant needed -- same as `Flock`/`FirmwareImage`,
/// Postgres hands back native `OffsetDateTime`s directly.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum AlertStatus {
  Ok,
  Firing,
}

impl AlertStatus {
  pub fn as_str(&self) -> &'static str {
    match self {
      AlertStatus::Ok => "ok",
      AlertStatus::Firing => "firing",
    }
  }
}

impl std::str::FromStr for AlertStatus {
  type Err = String;

  fn from_str(s: &str) -> Result<Self, Self::Err> {
    match s {
      "ok" => Ok(AlertStatus::Ok),
      "firing" => Ok(AlertStatus::Firing),
      other => Err(format!("invalid alert status '{other}'")),
    }
  }
}

impl Default for AlertStatus {
  fn default() -> Self {
    AlertStatus::Ok
  }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct AlertState {
  pub alert_definition_id: Uuid,
  pub pigeon_id: String,
  pub status: AlertStatus,
  #[serde(default, with = "time::serde::rfc3339::option")]
  pub first_true_at: Option<OffsetDateTime>,
  #[serde(default, with = "time::serde::rfc3339::option")]
  pub last_notified_at: Option<OffsetDateTime>,
}

/// Everything the public demo page is allowed to know about an alert, and
/// nothing else.
///
/// A separate struct rather than `AlertDefinition` with fields skipped:
/// that type carries `user_id` (a real account UUID) and `channel` (an
/// `AlertChannel::Email` holding a real address), and the demo route
/// answers anyone who asks it, with no session. A `#[serde(skip)]` leaves
/// those one careless edit away from being published; a struct that never
/// holds them cannot publish them at all. Same reasoning as the connector
/// token stripping the pigeon `GET` routes already do.
///
/// `key`/`comparator`/`value` are `Some` only for `AlertCondition::
/// Threshold`, the one condition carrying a number a chart can draw a line
/// at. Other conditions are still listed, with all three `None`, so the
/// page can say an alert exists rather than inventing a line for it or
/// pretending it isn't there.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct DemoAlert {
  pub name: String,
  pub severity: AlertSeverity,
  pub status: AlertStatus,
  pub key: Option<String>,
  pub comparator: Option<Comparator>,
  pub value: Option<f64>,
}

impl DemoAlert {
  /// Takes the individual fields rather than an `AlertDefinition` so that
  /// this function has no access to the ones that must not be published —
  /// the restriction is in the signature, not in the author's memory.
  pub fn project(
    name: String,
    severity: AlertSeverity,
    status: AlertStatus,
    condition: &AlertCondition,
  ) -> Self {
    let (key, comparator, value) = match condition {
      AlertCondition::Threshold {
        key,
        comparator,
        value,
        ..
      } => (Some(key.clone()), Some(*comparator), Some(*value)),
      _ => (None, None, None),
    };

    Self {
      name,
      severity,
      status,
      key,
      comparator,
      value,
    }
  }
}

#[cfg(test)]
mod alert_channel_tests {
  use super::*;

  fn channel(json: &str) -> AlertChannel {
    serde_json::from_str(json).expect("channel parses")
  }

  #[test]
  fn the_single_address_shapes_written_before_the_list_still_load() {
    let AlertChannel::Email { to } = channel(r#"{"Email":{"to":"ops@example.com"}}"#);
    assert_eq!(to, vec!["ops@example.com".to_string()]);

    let AlertChannel::Email { to } = channel(r#"{"Email":{"to":null}}"#);
    assert!(to.is_empty());

    let AlertChannel::Email { to } = channel(r#"{"Email":{}}"#);
    assert!(to.is_empty());

    let AlertChannel::Email { to } = channel(r#"{"Email":{"to":["a@x.com","b@x.com"]}}"#);
    assert_eq!(to.len(), 2);
  }

  #[test]
  fn recipients_are_lowercased_deduplicated_and_bounded() {
    let allowed = vec!["Ops@Example.com".to_string(), "b@example.com".to_string()];
    assert_eq!(
      normalize_alert_recipients(
        &[
          " OPS@example.com ".to_string(),
          "ops@example.com".to_string(),
          String::new(),
          "b@example.com".to_string(),
        ],
        &allowed
      ),
      Ok(vec![
        "ops@example.com".to_string(),
        "b@example.com".to_string()
      ])
    );

    let many: Vec<String> = (0..MAX_ALERT_RECIPIENTS + 1)
      .map(|i| {
        let mut a = String::with_capacity(16);
        a.push('a');
        a.push_str(&i.to_string());
        a.push_str("@example.com");
        a
      })
      .collect();
    assert_eq!(
      normalize_alert_recipients(&many, &many),
      Err(AlertRecipientRejection::TooMany)
    );
  }

  #[test]
  fn a_recipient_the_account_does_not_own_is_refused() {
    let allowed = vec!["ops@example.com".to_string()];
    assert_eq!(
      normalize_alert_recipients(&["stranger@example.com".to_string()], &allowed),
      Err(AlertRecipientRejection::NotAllowed)
    );
    assert_eq!(
      normalize_alert_recipients(&["not an address".to_string()], &allowed),
      Err(AlertRecipientRejection::Malformed)
    );
  }

  #[test]
  fn blank_notes_are_absent_and_oversized_notes_are_refused() {
    assert_eq!(normalize_alert_notes(Some("  \n ")), Ok(None));
    assert_eq!(normalize_alert_notes(None), Ok(None));
    assert_eq!(
      normalize_alert_notes(Some(" check the breaker ")),
      Ok(Some("check the breaker".to_string()))
    );
    let long = "x".repeat(MAX_ALERT_NOTES_BYTES + 1);
    assert_eq!(normalize_alert_notes(Some(&long)), Err(()));
  }
}

#[cfg(test)]
mod alert_hold_tests {
  use super::*;

  fn threshold(hold_secs: Option<i64>) -> AlertCondition {
    AlertCondition::Threshold {
      key: "reset_cause".into(),
      comparator: Comparator::Eq,
      value: 16.0,
      hold_secs,
    }
  }

  #[test]
  fn a_stored_threshold_without_a_hold_loads_as_the_default() {
    let stored = r#"{"Threshold":{"key":"reset_cause","comparator":"Eq","value":16.0}}"#;
    let condition: AlertCondition = serde_json::from_str(stored).expect("condition parses");
    assert_eq!(condition, threshold(None));
  }

  #[test]
  fn an_absent_hold_stays_absent_on_the_wire() {
    let json = serde_json::to_string(&threshold(None)).expect("condition serializes");
    assert!(!json.contains("hold_secs"));
    let json = serde_json::to_string(&threshold(Some(0))).expect("condition serializes");
    assert!(json.contains(r#""hold_secs":0"#));
  }

  #[test]
  fn a_hold_is_refused_outside_zero_to_a_day() {
    assert!(threshold(None).hold_in_range());
    assert!(threshold(Some(0)).hold_in_range());
    assert!(threshold(Some(MAX_ALERT_HOLD_SECS)).hold_in_range());
    assert!(!threshold(Some(-1)).hold_in_range());
    assert!(!threshold(Some(MAX_ALERT_HOLD_SECS + 1)).hold_in_range());
  }
}

#[cfg(test)]
mod demo_alert_tests {
  use super::*;

  fn threshold() -> AlertCondition {
    AlertCondition::Threshold {
      key: "temp_c".into(),
      comparator: Comparator::Gt,
      value: 30.0,
      hold_secs: None,
    }
  }

  #[test]
  fn threshold_projects_the_numbers_a_chart_draws() {
    let alert = DemoAlert::project(
      "Too hot".into(),
      AlertSeverity::Warning,
      AlertStatus::Firing,
      &threshold(),
    );

    assert_eq!(alert.key.as_deref(), Some("temp_c"));
    assert_eq!(alert.comparator, Some(Comparator::Gt));
    assert_eq!(alert.value, Some(30.0));
    assert_eq!(alert.status, AlertStatus::Firing);
  }

  #[test]
  fn conditions_with_no_drawable_number_are_still_listed() {
    for condition in [
      AlertCondition::MissingReport {
        max_silence_secs: 600,
      },
      AlertCondition::DeviceState {
        state: ConnectionStateKind::Offline,
        min_duration_secs: None,
      },
      AlertCondition::RateOfChange {
        key: "temp_c".into(),
        max_delta: 5.0,
        window_secs: None,
      },
    ] {
      let alert = DemoAlert::project(
        "Went quiet".into(),
        AlertSeverity::Critical,
        AlertStatus::Ok,
        &condition,
      );

      assert_eq!(alert.name, "Went quiet");
      assert!(alert.key.is_none(), "{condition:?} leaked a key");
      assert!(alert.comparator.is_none(), "{condition:?} leaked an op");
      assert!(alert.value.is_none(), "{condition:?} leaked a value");
    }
  }

  /// A tripwire rather than a shape assertion. The route serving this type
  /// is unauthenticated, so any field added here is published to whoever
  /// asks; comparing the whole key set means a new field fails this test
  /// and has to be justified here before it can ship.
  #[test]
  fn serialized_form_carries_no_account_or_recipient_identifiers() {
    let json = serde_json::to_value(DemoAlert::project(
      "Too hot".into(),
      AlertSeverity::Warning,
      AlertStatus::Firing,
      &threshold(),
    ))
    .expect("DemoAlert serializes");

    let mut keys: Vec<&str> = json
      .as_object()
      .expect("DemoAlert serializes to a JSON object")
      .keys()
      .map(String::as_str)
      .collect();
    keys.sort_unstable();

    assert_eq!(
      keys,
      ["comparator", "key", "name", "severity", "status", "value"]
    );
  }
}

// --- Organizations & RBAC ---
//
// Shared-org access for teams (the PVTA departure-board case): individual
// Kratos accounts, one `organizations` row per team, membership rows in
// `organization_members` carrying a per-user role. A flock is EXACTLY one
// of user-owned (`Flock::org_id == None`) or org-owned (`Some`); an
// org-owned flock's pigeons additionally carry a `pigeon_acl` row whose
// `entity_id` IS the org id, so the existing per-pigeon ACL model extends
// to orgs without a new table -- see dovecote's `helpers/orgs.rs` (gateway
// side) and `objects/pigeons.rs::authorize_dashboard` (DO side) for the
// two centralized authorization helpers, and `docs/api.md`'s
// "Organizations" section for the full permission matrix.

/// A member's role within an organization. Stored as lowercase TEXT in
/// Postgres (`organization_members.role`, CHECK-constrained), serialized
/// lowercase on the wire.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum OrgRole {
  Owner,
  Admin,
  Member,
  Viewer,
}

impl OrgRole {
  pub fn as_str(&self) -> &'static str {
    match self {
      OrgRole::Owner => "owner",
      OrgRole::Admin => "admin",
      OrgRole::Member => "member",
      OrgRole::Viewer => "viewer",
    }
  }

  /// What people are told the role is called.
  pub fn label(&self) -> &'static str {
    match self {
      OrgRole::Viewer => "view-only",
      named => named.as_str(),
    }
  }

  /// Whether this role carries org-management rights (rename, invites,
  /// member removal, flock transfer target, owner-level pigeon rights on
  /// org-shared pigeons). `Member` reads, sets up alerts, and changes a
  /// pigeon's settings but not its firmware or where its telemetry goes;
  /// `Viewer` only reads -- see the permission matrix in `docs/api.md`.
  pub fn is_manager(&self) -> bool {
    matches!(self, OrgRole::Owner | OrgRole::Admin)
  }
}

impl std::str::FromStr for OrgRole {
  type Err = String;

  fn from_str(s: &str) -> Result<Self, Self::Err> {
    match s {
      "owner" => Ok(OrgRole::Owner),
      "admin" => Ok(OrgRole::Admin),
      "member" => Ok(OrgRole::Member),
      "viewer" => Ok(OrgRole::Viewer),
      other => Err(format!("invalid org role '{other}'")),
    }
  }
}

impl std::fmt::Display for OrgRole {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(self.as_str())
  }
}

/// The zone an org is read in until somebody sets one, and the fallback
/// wherever a timestamp has no org behind it at all.
pub const DEFAULT_TIMEZONE: &str = "UTC";

fn default_timezone() -> String {
  DEFAULT_TIMEZONE.to_string()
}

/// One org. Postgres hands back native `OffsetDateTime`s directly (same as
/// `Flock`/`FirmwareImage`), so no `*Row` variant is needed.
///
/// `timezone` is an IANA zone name (`America/New_York`), validated against
/// a real timezone database before it is stored. It is what the emails
/// this org's members receive are stamped in; nothing else reads it, and
/// the dashboard keeps rendering times in the reader's own browser zone.
/// It carries a default so a response from a dovecote that predates the
/// column still parses rather than collapsing the whole org list.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Organization {
  pub id: Uuid,
  pub name: String,
  #[serde(default = "default_timezone")]
  pub timezone: String,
  #[serde(with = "time::serde::rfc3339")]
  pub created_at: OffsetDateTime,
  #[serde(with = "time::serde::rfc3339")]
  pub updated_at: OffsetDateTime,
}

/// `GET /orgs` list item: an org plus the CALLER's own role in it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct OrganizationMembership {
  pub organization: Organization,
  pub role: OrgRole,
}

/// One membership row (`organization_members`). `email` is denormalized at
/// join time (same convention as `flocks.owner_email`) so the dashboard can
/// show who a member is without a Kratos admin-API call from the edge;
/// `invited_by` is the inviting user's id (`None` for the founding owner),
/// giving the per-person audit trail the org model exists for.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct OrganizationMember {
  pub org_id: Uuid,
  pub user_id: Uuid,
  pub role: OrgRole,
  pub email: Option<String>,
  pub invited_by: Option<Uuid>,
  #[serde(with = "time::serde::rfc3339")]
  pub created_at: OffsetDateTime,
}

/// One pending invite (`organization_invites`). The invite token itself is
/// NEVER stored or returned here -- only its sha256 hash is persisted, and
/// the cleartext token appears exactly once, in
/// `OrganizationInviteCreated::token` (write-once, same convention as
/// device connector tokens).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct OrganizationInvite {
  pub id: Uuid,
  pub org_id: Uuid,
  pub email: String,
  pub role: OrgRole,
  #[serde(with = "time::serde::rfc3339")]
  pub expires_at: OffsetDateTime,
  pub created_by: Uuid,
  #[serde(with = "time::serde::rfc3339")]
  pub created_at: OffsetDateTime,
}

/// Response of `POST /orgs/:org_id/invites` -- the ONLY place the cleartext
/// invite token (and the ready-made accept URL built from it) is ever
/// returned; every later read (`GET /orgs/:org_id/invites`) carries only
/// the hash-backed `OrganizationInvite` metadata.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct OrganizationInviteCreated {
  pub invite: OrganizationInvite,
  pub token: String,
  pub invite_url: String,
}

/// `GET /orgs/:org_id` -- `members` holds everyone, or only the caller when
/// they are a `Viewer`; `invites` is populated only for owner/admin callers
/// (empty vec otherwise).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct OrganizationDetail {
  pub organization: Organization,
  pub caller_role: OrgRole,
  pub members: Vec<OrganizationMember>,
  pub invites: Vec<OrganizationInvite>,
}

/// Body for `POST /orgs`. The business-detail fields are optional and
/// default to absent, so a client that predates them keeps working; they
/// exist here because the org IS the billing entity, and the cheapest
/// moment to ask for a VAT registration is the moment somebody declares
/// they are a business.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct OrganizationCreateRequest {
  pub name: String,
  #[serde(default)]
  pub business_name: Option<String>,
  #[serde(default)]
  pub tax_id: Option<String>,
  #[serde(default)]
  pub tax_id_type: TaxIdType,
}

/// Body for `PUT /orgs/:org_id`. Both fields are optional and an absent
/// one means unchanged: the name and the timezone are edited from
/// different controls, so a caller changing one has nothing sensible to
/// say about the other. (The wholesale replacement
/// `OrganizationBusinessDetailsRequest` does is right for a form somebody
/// sees in full; this is not that.)
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct OrganizationUpdateRequest {
  #[serde(default)]
  pub name: Option<String>,
  /// An IANA zone name; dovecote validates it against a real timezone
  /// database and answers 400 for anything the database does not know.
  #[serde(default)]
  pub timezone: Option<String>,
}

/// An org's tax identity: who the invoice is made out to and under which
/// registration, plus what we currently believe about that registration.
///
/// `tax_id` is NOT stripped on read, unlike connector tokens and invite
/// tokens -- a VAT number is printed on every invoice its owner issues and
/// is publicly checkable by anyone, so hiding it from the org's own members
/// would protect nothing and would stop them noticing a typo.
///
/// `tax_id_validated_at` is when VIES last confirmed the number; it stays
/// put when a later re-check comes back inconclusive, because "confirmed on
/// the 3rd, could not reach VIES since" is the truth. `tax_id_checked_at`
/// is when we last ASKED, answer or not, and is what paces the retry sweep.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct OrganizationBusinessDetails {
  pub org_id: Uuid,
  pub business_name: Option<String>,
  pub tax_id: Option<String>,
  pub tax_id_type: TaxIdType,
  pub tax_id_status: TaxIdStatus,
  #[serde(default, with = "time::serde::rfc3339::option")]
  pub tax_id_validated_at: Option<OffsetDateTime>,
  #[serde(default, with = "time::serde::rfc3339::option")]
  pub tax_id_checked_at: Option<OffsetDateTime>,
}

/// Body for `PUT /orgs/:org_id/business-details`. Every field is replaced
/// wholesale: this is a small form the customer sees in full, so a partial
/// update would mean guessing which blank meant "unchanged" and which meant
/// "delete this".
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct OrganizationBusinessDetailsRequest {
  pub business_name: Option<String>,
  pub tax_id: Option<String>,
  #[serde(default)]
  pub tax_id_type: TaxIdType,
}

/// Body for `PUT /orgs/:org_id/members/:user_id`.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct OrganizationMemberRoleUpdateRequest {
  pub role: OrgRole,
}

/// Body for `POST /orgs/:org_id/invites`.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct OrganizationInviteCreateRequest {
  pub email: String,
  pub role: OrgRole,
}

/// Body for `POST /orgs/invites/accept` -- token-alone (bearer) acceptance:
/// any authenticated session presenting a live, unconsumed token joins,
/// regardless of which email it registered under. Tradeoff vs. requiring
/// an email match is documented on the route in `docs/api.md`.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct OrganizationInviteAcceptRequest {
  pub token: String,
}

/// Body for `POST /flocks/:flock_id/transfer` -- moves a personal flock
/// into an org the caller manages (see `docs/api.md`).
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct FlockTransferRequest {
  pub org_id: Uuid,
}

/// Whose flock a pigeon is in.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum PigeonHolder {
  Person,
  Org(Uuid),
}

/// The internal `X-Org-Roles` header (gateway -> Durable Object), forwarded alongside
/// `X-User-Id` so the DO's access check needs no Postgres round trip of its own. Never exposed
/// to clients.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct OrgAccess {
  /// `None` when Postgres did not answer or has no row for the pigeon.
  pub holder: Option<PigeonHolder>,
  pub roles: Vec<OrgRoleEntry>,
}

/// One of the caller's org memberships in [`OrgAccess`].
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
pub struct OrgRoleEntry {
  pub id: Uuid,
  pub role: OrgRole,
}

// --- Billing (Stripe) ---
//
// Billing attaches to `organizations`, not to `flocks`: an org is the only
// entity that already survives a change of individual owner and can hold a
// team's payment relationship. Usage aggregation stays in our own Postgres
// and Stripe's meter is a reporting sink, so nothing here treats Stripe as
// authoritative for anything we can compute ourselves -- these types carry
// only the state Stripe genuinely owns (who the customer is, whether the
// subscription is paid, when the period rolls).

/// The five subscription tiers. Stored lowercase in `organizations.plan`,
/// serialized lowercase on the wire. `Perch` is the free tier and the
/// resting state of an org that has never subscribed. Variants are declared
/// in ascending price order, which is what the derived `Ord` means -- it
/// lets the dashboard phrase a plan change as an upgrade or a downgrade
/// without carrying a separate rank table.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
#[serde(rename_all = "lowercase")]
pub enum BillingPlan {
  #[default]
  Perch,
  Builder,
  Growth,
  Scale,
  Fleet,
}

impl BillingPlan {
  pub fn as_str(&self) -> &'static str {
    match self {
      BillingPlan::Perch => "perch",
      BillingPlan::Builder => "builder",
      BillingPlan::Growth => "growth",
      BillingPlan::Scale => "scale",
      BillingPlan::Fleet => "fleet",
    }
  }

  /// Devices included before per-device overage applies. Perch is a hard
  /// cap rather than an overage floor -- the free tier never bills, it
  /// stops.
  pub fn included_devices(&self) -> i64 {
    match self {
      BillingPlan::Perch => 10,
      BillingPlan::Builder => 50,
      BillingPlan::Growth => 250,
      BillingPlan::Scale => 1_500,
      BillingPlan::Fleet => 10_000,
    }
  }

  /// Pooled device->platform messages included per month, account-wide.
  /// Counts telemetry reports, shadow report-backs and log uploads; shadow
  /// polls, firmware chunks, dashboard calls and WebSocket pings are not
  /// billable and never counted.
  pub fn included_messages(&self) -> i64 {
    match self {
      BillingPlan::Perch => 300_000,
      BillingPlan::Builder => 1_500_000,
      BillingPlan::Growth => 7_500_000,
      BillingPlan::Scale => 45_000_000,
      BillingPlan::Fleet => 300_000_000,
    }
  }

  /// Whether exceeding the message allowance bills overage or pauses
  /// ingestion. The free tier has no payment method to bill, so it is the
  /// one tier that must stop instead.
  pub fn bills_overage(&self) -> bool {
    !matches!(self, BillingPlan::Perch)
  }

  /// Members an organization may hold, counting seats already filled and
  /// invites still outstanding. `None` is unlimited -- a seat costs us
  /// nothing to serve (Kratos is our own), so from Growth up the ceiling
  /// is deliberately absent rather than merely large.
  pub fn included_seats(&self) -> Option<i64> {
    match self {
      BillingPlan::Perch => Some(1),
      BillingPlan::Builder => Some(3),
      BillingPlan::Growth | BillingPlan::Scale | BillingPlan::Fleet => None,
    }
  }

  /// Alert definitions an account may hold across all of its flocks and
  /// pigeons, pigeon- and flock-scoped alike. `None` is unlimited.
  pub fn included_alerts(&self) -> Option<i64> {
    match self {
      BillingPlan::Perch => Some(1),
      BillingPlan::Builder => Some(10),
      BillingPlan::Growth | BillingPlan::Scale | BillingPlan::Fleet => None,
    }
  }

  /// Rules an account may hold across all of its flocks, enabled or not. `None` is unlimited.
  pub fn included_rules(&self) -> Option<i64> {
    match self {
      BillingPlan::Perch => Some(1),
      BillingPlan::Builder => Some(10),
      BillingPlan::Growth | BillingPlan::Scale | BillingPlan::Fleet => None,
    }
  }

  /// Pooled messages one billed extra device adds to the account's
  /// allowance. It is not a separate figure to keep in step with the
  /// ladder: every tier's own allowance divided by its own device count is
  /// exactly this number, so a device bought as overage carries the same
  /// message budget as one included in the tier
  /// (`every_tier_budgets_the_same_messages_per_device` pins that).
  ///
  /// Without it an account a little past its device count bills device
  /// overage and message overage for a single behavior -- two meters
  /// ticking for one act of growth, which is the opacity we criticize
  /// competitors for.
  pub const MESSAGES_PER_BILLED_DEVICE: i64 = 30_000;

  /// Devices billed as overage at this connected-device count: those
  /// beyond what the tier includes. A tier that bills no overage has no
  /// billed extras by definition, which is what keeps the free tier's
  /// allowance -- and so its ingest fuse -- out of reach of this
  /// arithmetic entirely. Perch's device count is a hard cap rather than
  /// an overage floor, so there is nothing above it to bill for.
  ///
  /// Connected, not provisioned: the count belongs to the caller, and the
  /// only counts passed in are the connected-device counts the per-device
  /// meter itself charges on.
  pub fn billed_extra_devices(&self, connected_devices: i64) -> i64 {
    if !self.bills_overage() {
      return 0;
    }
    (connected_devices - self.included_devices()).max(0)
  }

  /// Pooled messages the billed extra devices add on top of the tier's own
  /// allowance.
  pub fn extra_device_messages(&self, connected_devices: i64) -> i64 {
    self
      .billed_extra_devices(connected_devices)
      .saturating_mul(Self::MESSAGES_PER_BILLED_DEVICE)
  }
}

impl std::str::FromStr for BillingPlan {
  type Err = String;

  fn from_str(s: &str) -> Result<Self, Self::Err> {
    match s {
      "perch" => Ok(BillingPlan::Perch),
      "builder" => Ok(BillingPlan::Builder),
      "growth" => Ok(BillingPlan::Growth),
      "scale" => Ok(BillingPlan::Scale),
      "fleet" => Ok(BillingPlan::Fleet),
      other => Err(format!("invalid billing plan '{other}'")),
    }
  }
}

impl std::fmt::Display for BillingPlan {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(self.as_str())
  }
}

/// Mirrors Stripe's own subscription status vocabulary verbatim, plus
/// `None` for an org that has never had a subscription. Kept verbatim
/// rather than collapsed into "paid/unpaid" because dunning distinguishes
/// them: `PastDue` is a customer Stripe is still retrying, `Unpaid` is one
/// it has given up on, and treating those the same would either cut off a
/// recoverable customer or keep serving an unrecoverable one.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionStatus {
  #[default]
  None,
  Incomplete,
  IncompleteExpired,
  Trialing,
  Active,
  PastDue,
  Canceled,
  Unpaid,
  Paused,
}

impl SubscriptionStatus {
  pub fn as_str(&self) -> &'static str {
    match self {
      SubscriptionStatus::None => "none",
      SubscriptionStatus::Incomplete => "incomplete",
      SubscriptionStatus::IncompleteExpired => "incomplete_expired",
      SubscriptionStatus::Trialing => "trialing",
      SubscriptionStatus::Active => "active",
      SubscriptionStatus::PastDue => "past_due",
      SubscriptionStatus::Canceled => "canceled",
      SubscriptionStatus::Unpaid => "unpaid",
      SubscriptionStatus::Paused => "paused",
    }
  }

  /// Whether a paid tier's entitlements should currently be served.
  /// `PastDue` stays entitled deliberately: Stripe is still retrying the
  /// card, and cutting a fleet of devices off mid-dunning turns a recovered
  /// payment into a churned customer.
  pub fn is_entitled(&self) -> bool {
    matches!(
      self,
      SubscriptionStatus::Trialing | SubscriptionStatus::Active | SubscriptionStatus::PastDue
    )
  }
}

impl std::str::FromStr for SubscriptionStatus {
  type Err = String;

  fn from_str(s: &str) -> Result<Self, Self::Err> {
    match s {
      "none" => Ok(SubscriptionStatus::None),
      "incomplete" => Ok(SubscriptionStatus::Incomplete),
      "incomplete_expired" => Ok(SubscriptionStatus::IncompleteExpired),
      "trialing" => Ok(SubscriptionStatus::Trialing),
      "active" => Ok(SubscriptionStatus::Active),
      "past_due" => Ok(SubscriptionStatus::PastDue),
      "canceled" => Ok(SubscriptionStatus::Canceled),
      "unpaid" => Ok(SubscriptionStatus::Unpaid),
      "paused" => Ok(SubscriptionStatus::Paused),
      other => Err(format!("invalid subscription status '{other}'")),
    }
  }
}

impl std::fmt::Display for SubscriptionStatus {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(self.as_str())
  }
}

/// One price on a subscription item, as Stripe sends it. Only the two
/// fields that identify which tier was bought are modeled; everything else
/// on a Stripe price is Stripe's to know.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct StripePriceRow {
  #[serde(default)]
  pub id: String,
  /// The stable, human-chosen handle set when the price is created. This is
  /// what maps a Stripe price back to a `BillingPlan`, in preference to the
  /// generated `id`, so re-creating a price at a new amount doesn't orphan
  /// every subscription on it.
  #[serde(default)]
  pub lookup_key: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct StripeSubscriptionItemRow {
  /// The subscription item's own id (`si_…`) -- what the Subscriptions
  /// Update API addresses when swapping an item's price in place.
  #[serde(default)]
  pub id: String,
  #[serde(default)]
  pub price: StripePriceRow,
  /// Stripe API version 2026-07-29.dahlia moved the billing period bounds
  /// here from the subscription's own top level -- see
  /// `StripeSubscriptionRow::period_start`.
  #[serde(default)]
  pub current_period_start: Option<i64>,
  #[serde(default)]
  pub current_period_end: Option<i64>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct StripeSubscriptionItemsRow {
  #[serde(default)]
  pub data: Vec<StripeSubscriptionItemRow>,
}

/// A Stripe subscription object as it arrives on the wire -- the `*Row`
/// half of the pair, in the same sense as `PigeonRow`/`PigeonShadowRow`:
/// timestamps are unix-epoch integers and `status` is a bare string,
/// because that is what the source hands us. `OrganizationBilling` below is
/// the RFC 3339 / typed-enum public variant, produced by the `From` impl.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct StripeSubscriptionRow {
  pub id: String,
  pub customer: String,
  #[serde(default)]
  pub status: String,
  #[serde(default)]
  pub current_period_start: Option<i64>,
  #[serde(default)]
  pub current_period_end: Option<i64>,
  #[serde(default)]
  pub cancel_at_period_end: bool,
  /// When a scheduled cancel takes effect, unix seconds. The customer portal records a cancel
  /// here and leaves `cancel_at_period_end` false; see [`Self::cancelling`].
  #[serde(default)]
  pub cancel_at: Option<i64>,
  #[serde(default)]
  pub items: StripeSubscriptionItemsRow,
  #[serde(default)]
  pub metadata: std::collections::HashMap<String, String>,
}

impl StripeSubscriptionRow {
  /// The item selling the licensed tier -- the one whose price
  /// `lookup_key` names a `BillingPlan`. A checkout-created subscription
  /// also carries metered overage items (message overage, device overage),
  /// and Stripe guarantees nothing about item order, so "the first item"
  /// can be a meter: tier resolution has to select by lookup_key, never by
  /// position.
  fn licensed_item(&self) -> Option<&StripeSubscriptionItemRow> {
    self.items.data.iter().find(|item| {
      item
        .price
        .lookup_key
        .as_deref()
        .is_some_and(|key| key.parse::<BillingPlan>().is_ok())
    })
  }

  /// Which tier this subscription sells, from `metadata.plan` first and the
  /// licensed item's price `lookup_key` second. `None` means the
  /// subscription named neither, in which case the caller must leave the
  /// org's stored plan alone -- guessing would silently downgrade a paying
  /// customer on a provisioning typo.
  pub fn plan(&self) -> Option<BillingPlan> {
    self
      .metadata
      .get("plan")
      .and_then(|raw| raw.parse().ok())
      .or_else(|| {
        self
          .licensed_item()
          .and_then(|item| item.price.lookup_key.as_deref())
          .and_then(|key| key.parse().ok())
      })
  }

  /// When the current billing period started. Stripe API version
  /// 2026-07-29.dahlia stopped sending this on the subscription itself and
  /// moved it onto the items, so this reads the licensed item first (the
  /// item this subscription's tier actually rides on), then any item that
  /// carries the field, then the subscription's own top level -- the only
  /// place an account still pinned to a pre-dahlia API version sends it.
  /// `items.data` being empty (or lacking the field) falls through the same
  /// way, rather than panicking.
  pub fn period_start(&self) -> Option<i64> {
    self
      .licensed_item()
      .and_then(|item| item.current_period_start)
      .or_else(|| {
        self
          .items
          .data
          .iter()
          .find_map(|item| item.current_period_start)
      })
      .or(self.current_period_start)
  }

  /// See `period_start`.
  pub fn period_end(&self) -> Option<i64> {
    self
      .licensed_item()
      .and_then(|item| item.current_period_end)
      .or_else(|| {
        self
          .items
          .data
          .iter()
          .find_map(|item| item.current_period_end)
      })
      .or(self.current_period_end)
  }

  /// Whether the subscription ends when this period ends: `cancel_at_period_end`, or a
  /// `cancel_at` no later than the period end, which is how the portal records a cancel. A
  /// `cancel_at` further out does not count yet, because the period end is the only end date
  /// stored and shown; the renewal that brings it within a period sends its own event.
  pub fn cancelling(&self) -> bool {
    self.cancel_at_period_end
      || self
        .cancel_at
        .is_some_and(|at| self.period_end().is_none_or(|end| at <= end))
  }

  /// The `si_…` id of the licensed tier item -- the item a plan change
  /// re-prices. Selection is by lookup_key, never by position, for the
  /// reason on `licensed_item`.
  pub fn licensed_item_id(&self) -> Option<&str> {
    self.licensed_item().map(|item| item.id.as_str())
  }

  /// The `si_…` id of the per-device overage item, whose rate is
  /// tier-specific (`device-overage-<tier>`) and so must be re-priced
  /// alongside the licensed item on a plan change. The pooled
  /// message-overage item shares one rate across tiers and is never
  /// touched. `None` on a subscription that predates the metered
  /// composition.
  pub fn device_overage_item_id(&self) -> Option<&str> {
    self
      .items
      .data
      .iter()
      .find(|item| {
        item
          .price
          .lookup_key
          .as_deref()
          .is_some_and(|key| key.starts_with("device-overage-"))
      })
      .map(|item| item.id.as_str())
  }
}

/// An organization's billing state: everything Stripe owns about the
/// subscription, in the shapes the rest of the codebase uses. `plan` is
/// optional for the reason given on `StripeSubscriptionRow::plan`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct OrganizationBilling {
  pub plan: Option<BillingPlan>,
  pub status: SubscriptionStatus,
  pub stripe_customer_id: Option<String>,
  pub stripe_subscription_id: Option<String>,
  #[serde(default, with = "time::serde::rfc3339::option")]
  pub current_period_start: Option<OffsetDateTime>,
  #[serde(default, with = "time::serde::rfc3339::option")]
  pub current_period_end: Option<OffsetDateTime>,
  /// The subscription ends at `current_period_end`, however Stripe recorded the cancel
  /// ([`StripeSubscriptionRow::cancelling`]).
  pub cancel_at_period_end: bool,
}

impl Default for OrganizationBilling {
  fn default() -> Self {
    OrganizationBilling {
      plan: Some(BillingPlan::Perch),
      status: SubscriptionStatus::None,
      stripe_customer_id: None,
      stripe_subscription_id: None,
      current_period_start: None,
      current_period_end: None,
      cancel_at_period_end: false,
    }
  }
}

impl From<StripeSubscriptionRow> for OrganizationBilling {
  fn from(row: StripeSubscriptionRow) -> Self {
    let plan = row.plan();
    // Resolved before `row.customer`/`row.id` move below -- both read all
    // of `row` by reference, so they have to run while it's still whole.
    let period_start = row.period_start();
    let period_end = row.period_end();
    let cancelling = row.cancelling();
    OrganizationBilling {
      plan,
      // An unrecognized status string means Stripe added a state we don't
      // model yet. Falling back to `None` would read as "never subscribed"
      // and strip entitlements from a live customer, so hold `Incomplete`
      // instead: unentitled, but visibly a subscription in a state needing
      // a human.
      status: row.status.parse().unwrap_or(SubscriptionStatus::Incomplete),
      stripe_customer_id: Some(row.customer),
      stripe_subscription_id: Some(row.id),
      current_period_start: period_start.and_then(|t| OffsetDateTime::from_unix_timestamp(t).ok()),
      current_period_end: period_end.and_then(|t| OffsetDateTime::from_unix_timestamp(t).ok()),
      cancel_at_period_end: cancelling,
    }
  }
}

/// Body of `POST /orgs/:org_id/billing/checkout` -- which paid tier the
/// caller wants a Stripe Checkout session for. The free tier is not
/// purchasable, so `plan: perch` is a 400 at the route.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct BillingCheckoutRequest {
  pub plan: BillingPlan,
}

/// Body of `PUT /orgs/:org_id/billing/plan` -- which paid tier an already
/// subscribed org should move to. Separate from `BillingCheckoutRequest`
/// because the two requests' refusals differ: here `perch` means
/// cancellation (the portal's job, `400`) and the org's current tier is a
/// no-op (`409`).
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct BillingPlanChangeRequest {
  pub plan: BillingPlan,
}

/// A hosted Stripe session URL (Checkout or the customer Billing Portal),
/// minted server-side for the dashboard to redirect to. Card data never
/// touches our own surfaces.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct BillingSessionUrl {
  pub url: String,
}

/// `GET /orgs/:org_id/billing` -- an org's billing state plus its usage
/// against the allowance, in one read. `plan` is the stored tier;
/// `effective_plan` is the tier actually served (entitlement-gated, so a
/// cancelled org shows its old `plan` but an `effective_plan` of the free
/// tier -- or of a complimentary grant, if one is carrying it; see
/// `comp_plan`). Usage-period bounds are the org's Stripe period while a live
/// subscription covers now, the calendar month otherwise -- matching how
/// usage itself is tallied.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct OrganizationBillingOverview {
  pub plan: BillingPlan,
  pub status: SubscriptionStatus,
  pub entitled: bool,
  pub effective_plan: BillingPlan,
  /// Set only when a complimentary grant is what actually decided
  /// `effective_plan` -- so the dashboard can say "Complimentary
  /// (Builder)" rather than leaving an unpaid org looking either paid or
  /// free. A grant sitting on an org whose live subscription outranks it
  /// reads as `None` here, because nothing is being served on it.
  ///
  /// The grant's note stays server-side on purpose: it is our own record
  /// of why the favour was extended, not something the recipient asked to
  /// be shown.
  pub comp_plan: Option<BillingPlan>,
  /// The subscription ends at the close of this period, however it was cancelled; while it is
  /// entitled, `usage_period_end` is that date.
  pub cancel_at_period_end: bool,
  /// Whether a Stripe customer exists for this org -- the precondition for
  /// the Billing Portal button.
  pub has_billing_account: bool,
  #[serde(with = "time::serde::rfc3339")]
  pub usage_period_start: OffsetDateTime,
  #[serde(with = "time::serde::rfc3339")]
  pub usage_period_end: OffsetDateTime,
  pub billable_messages: i64,
  /// The allowance this period is actually charged against, which is the
  /// tier's pooled messages plus the 30 K each billed extra device carries
  /// (and never below the floor a mid-period downgrade recorded) -- so it
  /// can legitimately exceed `effective_plan.included_messages()`.
  pub included_messages: i64,
  pub device_count: i64,
  /// How many of those devices sent a billable message or polled their values
  /// route during this period, which is the number the per-device overage is
  /// charged on -- provisioned stock that did neither is free. `device_count`
  /// still drives the free tier's hard cap, so the two legitimately differ.
  pub connected_device_count: i64,
  pub included_devices: i64,
}

/// What an organization with no metered plan has run into.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OrgNotice {
  /// The month's messages are spent, so its devices' reports are refused.
  Paused,
  /// No more devices can be registered.
  AtLimit,
}

/// `GET /orgs/:org_id/notice`: all that someone who may not see the plan learns about it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct OrganizationNotice {
  pub notice: Option<OrgNotice>,
}

impl OrganizationBillingOverview {
  /// The worst of the limits the organization is at. A paid plan has none: it bills what goes over.
  pub fn notice(&self) -> Option<OrgNotice> {
    if self.effective_plan != BillingPlan::Perch && self.comp_plan.is_none() {
      return None;
    }
    if self.billable_messages >= self.included_messages {
      return Some(OrgNotice::Paused);
    }
    (self.device_count >= self.included_devices).then_some(OrgNotice::AtLimit)
  }
}

/// Internal wire shape for the CoAP terminator's PSK resolution call --
/// dovecote's `GET /internal/coap-psk/:identity` (service-secret gated,
/// never CORS-exposed to browsers) returns this to `loft` (and only to
/// `loft`). `identity` is the pigeon's DO id
/// (`CoapConfig::tls_psk_identity`); `secret` is the short PSK its
/// DTLS/TLS handshake is keyed with; `token` is the pigeon's device bearer
/// token, which `loft` presents on every proxied `/device/pigeons/:id/*`
/// request -- the owning DO still verifies it cryptographically, so
/// possession grants exactly "act as this one device". Never returned by
/// any dashboard/device route; strip-on-read conventions for `Pigeon`
/// responses are unaffected.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct CoapPskLookup {
  pub identity: String,
  pub secret: String,
  pub token: String,
}

#[cfg(test)]
mod billing_tests {
  use super::{
    BillingPlan, OrgNotice, OrganizationBilling, OrganizationBillingOverview,
    StripeSubscriptionRow, SubscriptionStatus,
  };
  use time::OffsetDateTime;

  // No top-level period fields: this is the shape Stripe sends under API
  // version 2026-07-29.dahlia and later. Tests that care about the
  // period fields supply them explicitly, either on an item (current shape)
  // or at the top level (`legacy_subscription_json`, pre-dahlia shape).
  fn subscription_json(extra: &str) -> StripeSubscriptionRow {
    serde_json::from_str(&format!(
      r#"{{"id":"sub_123","customer":"cus_123","status":"active",
          "cancel_at_period_end":false{extra}}}"#
    ))
    .expect("subscription fixture should deserialize")
  }

  #[test]
  fn plan_comes_from_metadata_first() {
    let row = subscription_json(
      r#","metadata":{"plan":"growth"},
         "items":{"data":[{"price":{"id":"price_1","lookup_key":"scale"}}]}"#,
    );
    assert_eq!(row.plan(), Some(BillingPlan::Growth));
  }

  #[test]
  fn plan_falls_back_to_price_lookup_key() {
    let row =
      subscription_json(r#","items":{"data":[{"price":{"id":"price_1","lookup_key":"fleet"}}]}"#);
    assert_eq!(row.plan(), Some(BillingPlan::Fleet));
  }

  #[test]
  fn unnamed_or_unknown_plan_stays_none_rather_than_guessing() {
    assert_eq!(subscription_json("").plan(), None);
    assert_eq!(
      subscription_json(r#","metadata":{"plan":"enterprise"}"#).plan(),
      None
    );
    assert_eq!(
      subscription_json(r#","items":{"data":[{"price":{"id":"price_1"}}]}"#).plan(),
      None
    );
    // Only meters, no licensed tier item: still a refusal to guess.
    assert_eq!(
      subscription_json(
        r#","items":{"data":[
          {"price":{"id":"price_1","lookup_key":"message-overage"}},
          {"price":{"id":"price_2","lookup_key":"device-overage-growth"}}]}"#
      )
      .plan(),
      None
    );
  }

  #[test]
  fn plan_and_period_come_from_the_licensed_item_not_slot_zero() {
    // Checkout puts the metered overage prices on the same subscription,
    // and Stripe guarantees nothing about item order -- a meter in slot 0
    // must not decide the tier or the billing period.
    let row = subscription_json(
      r#","items":{"data":[
        {"price":{"id":"price_m","lookup_key":"message-overage"},
         "current_period_start":1,"current_period_end":2},
        {"price":{"id":"price_g","lookup_key":"growth"},
         "current_period_start":1754956800,"current_period_end":1757635200},
        {"price":{"id":"price_d","lookup_key":"device-overage-growth"}}]}"#,
    );
    assert_eq!(row.plan(), Some(BillingPlan::Growth));
    assert_eq!(row.period_start(), Some(1754956800));
    assert_eq!(row.period_end(), Some(1757635200));
  }

  #[test]
  fn period_without_a_licensed_item_falls_back_to_any_item_carrying_it() {
    // No tier item at all (metadata named the plan instead): the period is
    // still better read from an item than dropped, since only pre-dahlia
    // accounts send it at the top level.
    let row = subscription_json(
      r#","metadata":{"plan":"scale"},
         "items":{"data":[
        {"price":{"id":"price_m","lookup_key":"message-overage"},
         "current_period_start":1754956800,"current_period_end":1757635200}]}"#,
    );
    assert_eq!(row.plan(), Some(BillingPlan::Scale));
    assert_eq!(row.period_start(), Some(1754956800));
    assert_eq!(row.period_end(), Some(1757635200));
  }

  #[test]
  fn row_converts_to_typed_public_variant() {
    // Current wire shape: period bounds live on the item, not the
    // subscription. This is the exact shape a real staging webhook
    // delivered; a fixture with top-level period fields instead would pass
    // against code that can no longer read a real payload correctly.
    let billing: OrganizationBilling = subscription_json(
      r#","metadata":{"plan":"builder"},
         "items":{"data":[{"price":{"id":"price_1"},
           "current_period_start":1754956800,"current_period_end":1757635200}]}"#,
    )
    .into();
    assert_eq!(billing.plan, Some(BillingPlan::Builder));
    assert_eq!(billing.status, SubscriptionStatus::Active);
    assert_eq!(billing.stripe_customer_id.as_deref(), Some("cus_123"));
    assert_eq!(billing.stripe_subscription_id.as_deref(), Some("sub_123"));
    assert_eq!(
      billing.current_period_start.map(|t| t.unix_timestamp()),
      Some(1754956800)
    );
    assert_eq!(
      billing.current_period_end.map(|t| t.unix_timestamp()),
      Some(1757635200)
    );
    assert!(billing.status.is_entitled());
  }

  #[test]
  fn period_falls_back_to_subscription_level_for_older_api_versions() {
    // An account still pinned to a pre-dahlia Stripe API version sends
    // period bounds only at the top level -- no item carries them at all.
    let row = subscription_json(
      r#","current_period_start":1754956800,"current_period_end":1757635200,
         "items":{"data":[{"price":{"id":"price_1"}}]}"#,
    );
    assert_eq!(row.period_start(), Some(1754956800));
    assert_eq!(row.period_end(), Some(1757635200));
  }

  #[test]
  fn period_prefers_item_value_over_subscription_level() {
    // Both present and disagreeing: the item wins, since that's what the
    // current API version considers authoritative.
    let row = subscription_json(
      r#","current_period_start":1,"current_period_end":2,
         "items":{"data":[{"price":{"id":"price_1"},
           "current_period_start":1754956800,"current_period_end":1757635200}]}"#,
    );
    assert_eq!(row.period_start(), Some(1754956800));
    assert_eq!(row.period_end(), Some(1757635200));
  }

  #[test]
  fn empty_items_does_not_panic_and_falls_back() {
    let row = subscription_json(
      r#","current_period_start":1754956800,"current_period_end":1757635200,
         "items":{"data":[]}"#,
    );
    assert_eq!(row.period_start(), Some(1754956800));
    assert_eq!(row.period_end(), Some(1757635200));
    assert_eq!(subscription_json("").period_start(), None);
    assert_eq!(subscription_json("").period_end(), None);
  }

  /// A portal cancel as the live account recorded it: still active, the flag false, `cancel_at`
  /// on the period end, `canceled_at` and a reason set.
  const PORTAL_CANCEL: &str = r#","cancel_at":1798925053,"canceled_at":1796249053,
     "cancellation_details":{"reason":"cancellation_requested"},
     "metadata":{"plan":"builder"},
     "items":{"data":[{"price":{"id":"price_1","lookup_key":"builder"},
       "current_period_start":1796246653,"current_period_end":1798925053}]}"#;

  #[test]
  fn cancel_at_marks_cancelling() {
    let row = subscription_json(PORTAL_CANCEL);
    assert!(!row.cancel_at_period_end);
    assert!(row.cancelling());
    let billing: OrganizationBilling = row.into();
    assert!(billing.cancel_at_period_end);
    assert_eq!(billing.status, SubscriptionStatus::Active);
    assert_eq!(
      billing.current_period_end.map(|t| t.unix_timestamp()),
      Some(1798925053)
    );
  }

  #[test]
  fn no_cancel_at_not_cancelling() {
    let row = subscription_json(
      r#","items":{"data":[{"price":{"id":"price_1","lookup_key":"builder"},
           "current_period_start":1796246653,"current_period_end":1798925053}]}"#,
    );
    assert!(!row.cancelling());
    let billing: OrganizationBilling = row.into();
    assert!(!billing.cancel_at_period_end);
    // An explicit null is what Stripe sends while nothing is scheduled.
    assert!(!subscription_json(r#","cancel_at":null"#).cancelling());
  }

  #[test]
  fn period_end_flag_still_cancelling() {
    let mut row = subscription_json("");
    row.cancel_at_period_end = true;
    assert!(row.cancelling());
    let billing: OrganizationBilling = row.into();
    assert!(billing.cancel_at_period_end);
  }

  #[test]
  fn cancel_at_past_the_period_end_waits_for_its_period() {
    // A Dashboard cancel set months out: this period renews, so saying it ends at this
    // period's end would be false.
    let row = subscription_json(
      r#","cancel_at":1830000000,
         "items":{"data":[{"price":{"id":"price_1","lookup_key":"builder"},
           "current_period_start":1796246653,"current_period_end":1798925053}]}"#,
    );
    assert!(!row.cancelling());
    // Before the period end, as a Dashboard "cancel on a date" can set it: still ending.
    let early = subscription_json(
      r#","cancel_at":1797000000,
         "items":{"data":[{"price":{"id":"price_1","lookup_key":"builder"},
           "current_period_start":1796246653,"current_period_end":1798925053}]}"#,
    );
    assert!(early.cancelling());
    // No period known: a scheduled cancel is not hidden.
    assert!(subscription_json(r#","cancel_at":1830000000"#).cancelling());
  }

  #[test]
  fn unknown_status_holds_unentitled_instead_of_reading_as_never_subscribed() {
    let mut row = subscription_json("");
    row.status = "some_future_state".into();
    let billing: OrganizationBilling = row.into();
    assert_eq!(billing.status, SubscriptionStatus::Incomplete);
    assert!(!billing.status.is_entitled());
    assert_ne!(billing.status, SubscriptionStatus::None);
  }

  #[test]
  fn past_due_stays_entitled_while_stripe_retries() {
    assert!(SubscriptionStatus::PastDue.is_entitled());
    assert!(!SubscriptionStatus::Unpaid.is_entitled());
    assert!(!SubscriptionStatus::Canceled.is_entitled());
  }

  #[test]
  fn free_tier_pauses_rather_than_billing_overage() {
    assert!(!BillingPlan::Perch.bills_overage());
    assert!(BillingPlan::Builder.bills_overage());
  }

  #[test]
  fn every_tier_budgets_the_same_messages_per_device() {
    // What makes MESSAGES_PER_BILLED_DEVICE the right figure rather than a
    // chosen one: it is the ladder's own per-device budget, identical on
    // every rung. A future tier that breaks the ratio has to decide here
    // whether the constant or the tier is wrong, instead of quietly
    // selling an extra device a budget the tier never promised.
    for plan in [
      BillingPlan::Perch,
      BillingPlan::Builder,
      BillingPlan::Growth,
      BillingPlan::Scale,
      BillingPlan::Fleet,
    ] {
      assert_eq!(
        plan.included_messages() / plan.included_devices(),
        BillingPlan::MESSAGES_PER_BILLED_DEVICE,
        "{plan} budgets a different message count per included device"
      );
    }
  }

  #[test]
  fn billed_extras_count_only_devices_past_the_included_count() {
    assert_eq!(BillingPlan::Builder.billed_extra_devices(150), 100);
    assert_eq!(BillingPlan::Builder.extra_device_messages(150), 3_000_000);
    // At and below the included count there is nothing billed, so nothing
    // added.
    assert_eq!(BillingPlan::Builder.billed_extra_devices(50), 0);
    assert_eq!(BillingPlan::Builder.extra_device_messages(50), 0);
    assert_eq!(BillingPlan::Builder.extra_device_messages(3), 0);
  }

  #[test]
  fn the_free_tier_has_no_billed_extras_at_any_device_count() {
    // The guard that keeps the free-tier fuse out of reach of the extra
    // pool. A Perch account cannot legitimately exceed 10 devices at all
    // (check_device_cap refuses), and even if a count above the cap
    // reached here it must not widen the allowance the fuse trips on.
    assert_eq!(BillingPlan::Perch.billed_extra_devices(10_000), 0);
    assert_eq!(BillingPlan::Perch.extra_device_messages(10_000), 0);
  }

  #[test]
  fn plan_ordering_follows_the_tier_ladder() {
    // The derived Ord rides on variant declaration order; this pins that
    // order so a reordering refactor can't silently flip every
    // upgrade/downgrade phrasing in the dashboard.
    assert!(BillingPlan::Perch < BillingPlan::Builder);
    assert!(BillingPlan::Builder < BillingPlan::Growth);
    assert!(BillingPlan::Growth < BillingPlan::Scale);
    assert!(BillingPlan::Scale < BillingPlan::Fleet);
  }

  #[test]
  fn plan_change_item_ids_select_by_lookup_key_not_position() {
    // Meter in slot 0, tier in slot 1: the same ordering trap the plan
    // resolution guards against, now for the item ids a plan change
    // re-prices.
    let row = subscription_json(
      r#","items":{"data":[
        {"id":"si_msg","price":{"id":"price_m","lookup_key":"message-overage"}},
        {"id":"si_tier","price":{"id":"price_g","lookup_key":"growth"}},
        {"id":"si_dev","price":{"id":"price_d","lookup_key":"device-overage-growth"}}]}"#,
    );
    assert_eq!(row.licensed_item_id(), Some("si_tier"));
    assert_eq!(row.device_overage_item_id(), Some("si_dev"));
  }

  #[test]
  fn missing_items_yield_none_rather_than_grabbing_the_wrong_item() {
    // A licensed-only subscription (predates the metered composition) has
    // no device-overage item to re-price; the message-overage item must
    // never be mistaken for one.
    let row = subscription_json(
      r#","items":{"data":[
        {"id":"si_tier","price":{"id":"price_g","lookup_key":"growth"}},
        {"id":"si_msg","price":{"id":"price_m","lookup_key":"message-overage"}}]}"#,
    );
    assert_eq!(row.licensed_item_id(), Some("si_tier"));
    assert_eq!(row.device_overage_item_id(), None);
    assert_eq!(subscription_json("").licensed_item_id(), None);
    assert_eq!(subscription_json("").device_overage_item_id(), None);
  }

  #[test]
  fn a_notice_starts_at_the_limit_and_only_without_a_metered_plan() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let notice = |plan, comp_plan, messages, devices| {
      OrganizationBillingOverview {
        plan,
        status: SubscriptionStatus::Active,
        entitled: true,
        effective_plan: plan,
        comp_plan,
        cancel_at_period_end: false,
        has_billing_account: false,
        usage_period_start: now,
        usage_period_end: now,
        billable_messages: messages,
        included_messages: 100,
        device_count: devices,
        connected_device_count: 0,
        included_devices: 5,
      }
      .notice()
    };
    let free = BillingPlan::Perch;
    let growth = BillingPlan::Growth;
    assert_eq!(notice(free, None, 99, 4), None);
    assert_eq!(notice(free, None, 99, 5), Some(OrgNotice::AtLimit));
    assert_eq!(notice(free, None, 100, 4), Some(OrgNotice::Paused));
    assert_eq!(notice(free, None, 100, 5), Some(OrgNotice::Paused));
    assert_eq!(
      notice(growth, Some(growth), 100, 4),
      Some(OrgNotice::Paused)
    );
    assert_eq!(notice(growth, Some(growth), 99, 4), None);
    assert_eq!(notice(growth, None, 101, 6), None);
  }
}
