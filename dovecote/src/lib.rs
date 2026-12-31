use crate::helpers::cf_api::busy_response;
use crate::helpers::flock_config::{
  FLOCK_CONFIG_QUEUE, FlockConfigApply, FlockLayer, FlockMoveAnswer, apply_messages,
  check_flock_write, enqueue_flock_applies, is_field_pigeon, layer_firmware_sha,
  mirror_flock_apply_pg_db, read_flock_config, read_flock_layer, write_flock_config,
};
use crate::helpers::nidd::{nidd_object_name, nidd_org_allowed};
use crate::helpers::rule_admin::{
  DeleteOutcome, RULES_ORG_REFUSED, SaveOutcome, UpdateOutcome, bundle_uploaded, create_rule,
  delete_unscripted_rule, deploy_refusal, latest_values, list_rules, list_runs, read_release,
  read_version, rule_detail, rules_org_allowed, save_version, test_refusal, update_rule,
  watch_rule,
};
use crate::helpers::rule_dry_run::test_version;
use crate::helpers::rule_namespace::{
  Namespace, Refusal, delete_flock_script, delete_scripted_rule, deploy_version,
};
use crate::helpers::rule_store::ensure_rule_tables;
use crate::helpers::{
  BILLING_BUSY, CHECKOUT_NOT_STARTED, LiveCustomer, ORG_GONE, OrgCustomer, attached_customer,
  checkout_under_lock, lock_org_billing, lock_still_held, rule_store,
};
use crate::helpers::{
  CONNECTED_HEADER, FlockAccess, FlockAction, authorize_flock, check_rule_cap,
  stamp_connected_activity,
};
use crate::helpers::{
  DEVICE_FIRMWARE_LIMITER, DEVICE_SHADOW_LIMITER, DEVICE_VALUES_LIMITER, DashboardAccess,
  DashboardOwner, DeviceAuthGuard, EntitlementCap, INGEST_PAUSED_MESSAGE, IngestFuse,
  OrgBillingState, PigeonAccess, Principal, SEEN_HEADER, STRIPE_WEBHOOK_SECRET,
  StripeCheckoutSessionRow, StripeInvoiceFailureRow, StripeWebhookEvent, TelemetryHistoryPage,
  TurnstileVerdict, WebhookAction, WebhookClaim, accept_invite, allowed_alert_recipients,
  apply_subscription, attach_stripe_customer, authenticate_browser, authorize_alert,
  backfill_owner_email, bill_values_poll, build_invite_url, canonical_timezone, change_member_role,
  check_device_cap, check_flock_alert_cap, check_ingest_fuse, check_org_cap,
  check_pigeon_alert_cap, check_pigeon_authz, check_seat_cap, claim_webhook_event,
  constant_time_eq, copy_name, count_billable_messages, create_checkout_session, create_customer,
  create_dashboard, create_flock_alert, create_invite, create_organization, create_pigeon_alert,
  create_portal_session, create_user_flock, dashboard_access, delete_alert_definition,
  delete_dashboard, delete_dashboard_state, delete_flock_if_empty, delete_log_dictionary,
  delete_org_guarded, delete_pigeon_pg_db, device_surface_limit, ensure_billing_tables,
  ensure_billing_usage_tables, ensure_business_details_columns, erase_user_error_reports,
  fan_out_to_pigeons, fetch_subscription, flock_shadow_versions, get_db_client,
  get_flock_with_pigeons, get_hyperdrive_conn, get_organization, get_user_flocks,
  grant_org_acl_via_do, hide_alert_recipients, ingest_error_report, insert_pigeon_pg_db,
  is_allowed_coap_service_ip, is_allowed_thingspace_ip, is_demo_pigeon, is_local_dev,
  list_dashboards, list_demo_pigeon_alerts, list_flock_alert_state, list_flock_alerts,
  list_flock_firmware, list_org_invites, list_org_members, list_pigeon_alert_state,
  list_pigeon_alerts, list_user_organizations, load_business_details, load_dashboard,
  load_dashboard_state, load_org_access, load_org_billing_overview, load_org_billing_state,
  load_pigeon_holders, load_terms_assent, mark_webhook_event_processed, mint_invite_token,
  nidd_uplink_via_do, notify_contact_submission, ops_alert_email, org_role_of, parse_seen_header,
  pigeon_move_shares_owner, plan_business_details, proxy_binary_to_pigeon_do, proxy_to_pigeon_do,
  proxy_websocket_to_pigeon_do, psk_lookup_via_do, query_telemetry_history_buckets_for_flock,
  query_telemetry_history_buckets_for_pigeon, query_telemetry_history_for_flock,
  query_telemetry_history_for_pigeon, raise_message_allowance_floor, readings_from_body,
  record_consent_event, record_signup, record_terms_assent, remove_member,
  reset_pigeon_alert_state, resolve_checkout_prices, resolve_dashboard_access, revoke_invite,
  root_url, seen_header_value, seen_of, send_feedback_email, send_invite_email, send_ops_email,
  set_seen, sha256_hex, shadow_key_list, stamp_last_seen, store_contact_submission,
  store_dashboard_state, stored_layout, stripe_configured, sync_customer_tax_identity,
  update_alert_definition, update_dashboard, update_organization, update_pigeon_pg_db,
  update_pigeon_suspension_pg_db, update_shadow_pg_db, update_subscription_tier,
  update_telemetry_endpoint_pg_db, upsert_acl_pg_db, values_limit_key, values_request,
  verify_cf_access, verify_device_via_do, verify_turnstile, verify_webhook_signature,
  webhook_action, write_business_details,
};
use crate::helpers::{close_after_response, open_activity, read_activity};
use crate::queue::TelemetryMessage;
use capsules::consent::{ConsentSource, TermsAssentStatus};
use capsules::{
  AlertDefinitionCreateRequest, AlertDefinitionUpdateRequest, BillingCheckoutRequest, BillingPlan,
  BillingPlanChangeRequest, BillingSessionUrl, Dashboard, DashboardCreateRequest,
  DashboardUpdateRequest, FirmwareTarget, FirmwareUploadQuery, FlockConfigUpdateRequest,
  FlockCreateRequest, JsonString, MAX_DASHBOARD_STATE_BYTES, MAX_TELEMETRY_BATCH_BYTES,
  MAX_TELEMETRY_BATCH_PIGEONS, NUL_REFUSED, OrgAccess, OrgRole, OrganizationBusinessDetailsRequest,
  OrganizationCreateRequest, OrganizationDetail, OrganizationInviteAcceptRequest,
  OrganizationInviteCreateRequest, OrganizationInviteCreated, OrganizationMemberRoleUpdateRequest,
  OrganizationNotice, OrganizationUpdateRequest, Pigeon, PigeonAcl, PigeonDetail,
  PigeonFlockUpdateRequest, PigeonLatestTelemetry, PigeonShadow, PigeonShadowView,
  PigeonSuspensionRequest, PigeonTelemetryBatchRequest, TELEMETRY_HISTORY_TRUNCATED_HEADER,
  TERMS_VERSION, TelemetryEndpoint, TelemetryHistoryBucket, TelemetryHistoryQuery,
  TelemetryReportBody, holds_nul, json_holds_nul, normalize_dashboard_name, tax_id_log_label,
  valid_scope_key,
};
use capsules::{
  RuleCreateRequest, RuleDeployRequest, RuleTestRequest, RuleUpdateRequest,
  RuleVersionCreateRequest, normalize_rule_name, prepare_rule_version,
};
use ory_kratos_client_wasm::models::VerifiableIdentityAddress;
use worker::{
  Context, Date, Env, Headers, Method, Range, Request, RequestInit, Response, ResponseBuilder,
  RouteContext, Router, console_error, console_log, event,
};

mod helpers;
mod objects;
mod queue;
mod scheduled;

/// `worker::Cors` comma-joins every configured origin into
/// `Access-Control-Allow-Origin` instead of matching per-request — invalid
/// per the CORS spec, so browsers reject it once more than one origin is
/// configured. Match `Origin` against `ROOT_URL` ourselves and hand
/// `Cors::with_origins` exactly one value; can't be computed once and
/// shared by reference since each route is a separate `async move` closure
/// and `Cors` isn't `Copy`.
fn build_cors(env: &Env, req: &Request) -> worker::Cors {
  let root_origin = root_url(env);

  let origin = req
    .headers()
    .get("Origin")
    .ok()
    .flatten()
    .filter(|o| *o == root_origin)
    .unwrap_or(root_origin);

  worker::Cors::new()
    .with_origins(vec![origin])
    .with_methods(vec![
      Method::Get,
      Method::Post,
      Method::Put,
      Method::Delete,
      Method::Options,
    ])
    .with_allowed_headers(vec!["Content-Type", "Accept", "Authorization"])
    .with_exposed_headers(vec!["Location", TELEMETRY_HISTORY_TRUNCATED_HEADER])
    .with_credentials(true)
}

/// History responses keep a bare `TelemetryHistoryPoint` array as their
/// body -- the newest-window cap rides in a header instead, so a dashboard
/// build that doesn't know about it yet keeps parsing these unchanged.
fn telemetry_history_response(page: TelemetryHistoryPage) -> worker::Result<Response> {
  let mut response = Response::from_json(&page.points)?;
  response.headers_mut().set(
    TELEMETRY_HISTORY_TRUNCATED_HEADER,
    if page.truncated { "true" } else { "false" },
  )?;
  Ok(response)
}

/// The default (non-`raw`) history response -- a bare `TelemetryHistoryBucket`
/// array, no truncation header. Unlike `telemetry_history_response`'s page,
/// there is nothing to flag: bucketing bounds the response by construction
/// (`capsules::TELEMETRY_HISTORY_BUCKET_TARGET`'s doc comment), so
/// `truncated` would always be `false` and isn't worth a header no client
/// needs to check.
fn telemetry_history_bucket_response(
  buckets: Vec<TelemetryHistoryBucket>,
) -> worker::Result<Response> {
  Response::from_json(&buckets)
}

/// RFC 9727 API catalog handler for `/.well-known/api-catalog`, shared by
/// the GET and HEAD registrations below. API origin comes from the
/// request's own URL so prod/staging/dev each describe themselves; doc
/// links reuse `ROOT_URL` (the frontend origin) instead of a new config
/// var.
async fn api_catalog(req: Request, ctx: RouteContext<()>) -> worker::Result<Response> {
  let cors = build_cors(&ctx.env, &req);
  let Ok(url) = req.url() else {
    return Response::error("Internal Server Error", 500)
      .unwrap()
      .with_cors(&cors);
  };
  let api_origin = url.origin().ascii_serialization();
  let root_url = ctx
    .env
    .var("ROOT_URL")
    .map(|v| v.to_string())
    .unwrap_or_else(|_| "https://pidgeiot.com".to_string());

  let catalog = serde_json::json!({
    "linkset": [
      {
        "anchor": format!("{api_origin}/.well-known/api-catalog"),
        "item": [{ "href": format!("{api_origin}/") }]
      },
      {
        "anchor": format!("{api_origin}/"),
        "service-doc": [
          { "href": format!("{root_url}/api-reference/"), "type": "text/html" },
          { "href": format!("{root_url}/api-reference/index.md"), "type": "text/markdown" }
        ],
        "service-meta": [
          { "href": format!("{root_url}/auth.md"), "type": "text/markdown" },
          { "href": format!("{root_url}/llms.txt"), "type": "text/plain" }
        ]
      }
    ]
  });

  let headers = Headers::new();
  if headers
    .set(
      "Content-Type",
      "application/linkset+json; profile=\"https://www.rfc-editor.org/info/rfc9727\"",
    )
    .is_err()
  {
    console_error!("Failed to set api-catalog response headers");
    return Response::error("Internal Server Error", 500)
      .unwrap()
      .with_cors(&cors);
  }

  let Ok(response) = Response::from_json(&catalog) else {
    return Response::error("Internal Server Error", 500)
      .unwrap()
      .with_cors(&cors);
  };

  response.with_headers(headers).with_cors(&cors)
}

/// The served form of the RFC 9116 disclosure document: either a copy of
/// `security.txt.unsigned` beside it or a cleartext OpenPGP signature over
/// that source. fancier serves the same file as a static asset and the
/// status worker imports it as a text module, so every origin the file's
/// own `Canonical` fields name answers with identical bytes, signature
/// included. Baking it in at compile time rather than fetching it keeps the
/// API origin's copy from depending on the site being up, and makes a drift
/// between origins impossible instead of merely unlikely. Cross-crate
/// `include_str!` matches how fancier already reads `docs/api.md` and
/// dovecote's own license inventory.
const SECURITY_TXT: &str = include_str!("../../fancier/public/.well-known/security.txt");

/// Answer for a suspend whose Durable Object row was stamped but whose
/// Postgres side was not: the dashboard already shows the hold, alerts do
/// not honor it yet, and repeating the request completes it.
const SUSPEND_UNAPPLIED: &str =
  "The pigeon is marked suspended but alerts still evaluate it; suspend it again";

/// `/.well-known/security.txt` handler, shared by the GET and HEAD
/// registrations below. Unauthenticated by design: the document is public
/// contact metadata and nothing else. Registered for HEAD as well because
/// scanners probe with it and `worker::Router` has no automatic
/// HEAD->GET fallback, the same reason the api-catalog route above is
/// registered twice.
async fn security_txt(req: Request, ctx: RouteContext<()>) -> worker::Result<Response> {
  let cors = build_cors(&ctx.env, &req);

  let headers = Headers::new();
  // RFC 9116 §3 requires this exact media type, charset included.
  if headers
    .set("Content-Type", "text/plain; charset=utf-8")
    .is_err()
  {
    console_error!("Failed to set security.txt response headers");
    return Response::error("Internal Server Error", 500)
      .unwrap()
      .with_cors(&cors);
  }

  let Ok(response) = Response::ok(SECURITY_TXT) else {
    return Response::error("Internal Server Error", 500)
      .unwrap()
      .with_cors(&cors);
  };

  response.with_headers(headers).with_cors(&cors)
}

/// A validated Kratos session's user id plus (if resolvable) email trait.
/// Named rather than a bare tuple to match this codebase's proof-of-check
/// style (`PigeonAccess`/`FlockAccess`/`AlertAccess`), though this isn't
/// itself an authorization proof.
pub struct AuthSession {
  pub user_id: String,
  pub email: Option<String>,
  /// `name.first` and `name.last` from the identity traits joined with a
  /// space, `None` when both are absent or blank. Optional in the schema,
  /// so most accounts carry only an email.
  pub name: Option<String>,
  /// Identity's VERIFIED addresses (lowercased), from
  /// `identity.verifiable_addresses` -- the only addresses an alert's
  /// per-alert email override may name (open signup means an unrestricted
  /// override could turn alert delivery into a spam relay). Distinct from
  /// `email` above, which is unverified.
  pub verified_emails: Vec<String>,
}

/// Validates the Kratos cookie and returns the full session identity.
///
/// A session whose identity has no verified address is refused like no
/// session at all. Kratos's login hook already keeps an unverified account
/// from signing in, but changing the address in settings leaves a live
/// session on an address nobody has proven.
///
/// `identity.traits` is a loosely-typed `Option<Value>`, not a generated
/// struct, so email is read via `.get("email")` -- matches
/// `schemas/kratos/identity.user.schema.json`'s top-level `traits.email`
/// trait, not `traits.identity.email`. A session that can't resolve an
/// email still yields `Ok` with `email: None` rather than failing -- most
/// callers never need it, and the routes that do treat a missing email as
/// "nothing to write yet."
pub async fn require_auth_session(req: &Request, env: &Env) -> worker::Result<AuthSession> {
  let session = crate::authenticate_browser(req, env)
    .await
    .map_err(|_| worker::Error::RustError("Unauthorized".to_string()))?;

  let identity = session
    .identity
    .ok_or_else(|| worker::Error::RustError("Session missing identity".to_string()))?;

  let email = identity
    .traits
    .as_ref()
    .and_then(|traits| traits.get("email"))
    .and_then(|v| v.as_str())
    .map(|s| s.to_string());

  let name = identity
    .traits
    .as_ref()
    .and_then(|traits| traits.get("name"))
    .map(|name| {
      ["first", "last"]
        .iter()
        .filter_map(|part| name.get(part).and_then(|v| v.as_str()))
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
    })
    .filter(|name| !name.is_empty());

  let verified_emails = verified_addresses(identity.verifiable_addresses);

  if verified_emails.is_empty() {
    return Err(worker::Error::RustError("Unauthorized".to_string()));
  }

  Ok(AuthSession {
    user_id: identity.id,
    email,
    name,
    verified_emails,
  })
}

/// The verified ones among an identity's addresses, lowercased.
fn verified_addresses(addresses: Option<Vec<VerifiableIdentityAddress>>) -> Vec<String> {
  addresses
    .unwrap_or_default()
    .into_iter()
    .filter(|a| a.verified)
    .map(|a| a.value.to_lowercase())
    .collect()
}

/// An alert's per-alert email override may only name an address the
/// caller's identity has VERIFIED -- otherwise open signup turns alert
/// delivery into a spam relay (point `channel.Email.to` at any stranger,
/// feed it telemetry). `None` (deliver to flock owner_email) is always
/// fine. Returns the user-facing rejection message so both create routes
/// and the update route emit the same 400 body. Case-insensitive;
/// `verified_emails` is already lowercased at construction.
fn normalize_alert_channel(
  channel: &mut capsules::AlertChannel,
  allowed: &[String],
) -> std::result::Result<(), &'static str> {
  let capsules::AlertChannel::Email { to } = channel;
  match capsules::normalize_alert_recipients(to, allowed) {
    Ok(normalized) => *to = normalized,
    Err(rejection) => return Err(rejection.message()),
  }
  Ok(())
}

fn check_alert_notes(notes: Option<&str>) -> std::result::Result<(), &'static str> {
  match capsules::normalize_alert_notes(notes) {
    Ok(_) => Ok(()),
    Err(()) => Err("Bad Request: alert notes are too long"),
  }
}

fn check_alert_hold(condition: &capsules::AlertCondition) -> std::result::Result<(), &'static str> {
  if condition.hold_in_range() {
    Ok(())
  } else {
    Err("Bad Request: 'hold_secs' must be between 0 and 86400")
  }
}

/// The 503 text of a rule route that needs the rules namespace where this Worker has none.
const RULES_UNAVAILABLE: &str = "Service Unavailable: rules do not run in this environment";

const NO_SUCH_RULE: &str = "Not Found: no such rule in this flock";
const NO_SUCH_VERSION: &str = "Not Found: no such version of this rule";

/// The rules namespace a rule route uploads to, or its 503 where this Worker has no `RULES`
/// binding or the binding's account and namespace vars are wrong. Read raw, the way dispatch
/// reads it: `Env::dynamic_dispatcher` also checks the binding's JS class name, which nothing has
/// yet shown the namespace binding to carry.
fn rules_namespace(env: &Env) -> std::result::Result<Namespace, Response> {
  let bound = js_sys::Reflect::get(env, &wasm_bindgen::JsValue::from_str("RULES"))
    .is_ok_and(|binding| !binding.is_undefined());
  match (bound, Namespace::of(env)) {
    (true, Some(ns)) => Ok(ns),
    (true, None) => {
      console_error!("rules: RULES is bound but RULES_ACCOUNT_ID or RULES_NAMESPACE is not");
      Err(Response::error(RULES_UNAVAILABLE, 503).unwrap())
    }
    (false, _) => Err(Response::error(RULES_UNAVAILABLE, 503).unwrap()),
  }
}

/// The response for a rule route the namespace step refused.
fn rule_refusal_response(cors: &worker::Cors, refusal: Refusal) -> worker::Result<Response> {
  match refusal {
    Refusal::NotFound => Response::error(NO_SUCH_RULE, 404).unwrap().with_cors(cors),
    Refusal::Busy(wait_secs) => busy_response(cors, wait_secs),
    Refusal::Status(status, text) => Response::error(text, status).unwrap().with_cors(cors),
  }
}

/// The flock a rule route acts on, when the caller may `action` it and `RULES_ALLOWED_ORG_IDS`
/// lists its organization: 400 for a malformed id, 403 without access or outside the list (never
/// 401, which signs the dashboard out), 500 when the check fails.
async fn rule_flock_access(
  env: &Env,
  client: &tokio_postgres::Client,
  flock_id: &str,
  principal: &Principal,
  action: FlockAction,
) -> std::result::Result<FlockAccess, Response> {
  if uuid::Uuid::parse_str(flock_id).is_err() {
    return Err(Response::error("Flock ID cannot be empty or invalid", 400).unwrap());
  }
  let refusal = match action {
    FlockAction::View | FlockAction::Alert => "Forbidden: You do not have access to this flock",
    FlockAction::Manage => "Forbidden: Only flock managers can change its rules",
  };
  let access = match authorize_flock(client, flock_id, principal, action).await {
    Ok(Some(access)) => access,
    Ok(None) => return Err(Response::error(refusal, 403).unwrap()),
    Err(_) => return Err(Response::error("Internal Server Error", 500).unwrap()),
  };
  let listed = env
    .var("RULES_ALLOWED_ORG_IDS")
    .ok()
    .map(|raw| raw.to_string());
  if !rules_org_allowed(listed.as_deref(), access.org_id()) {
    let (status, message) = RULES_ORG_REFUSED;
    return Err(Response::error(message, status).unwrap());
  }
  Ok(access)
}

/// The route's `:rule_id`, when it is a UUID.
fn rule_id_param(ctx: &RouteContext<()>) -> Option<uuid::Uuid> {
  ctx
    .param("rule_id")
    .and_then(|id| uuid::Uuid::parse_str(id).ok())
}

/// The route's `:version`, when it is a positive integer.
fn rule_version_param(ctx: &RouteContext<()>) -> Option<i32> {
  ctx
    .param("version")
    .and_then(|v| v.parse::<i32>().ok())
    .filter(|v| *v > 0)
}

/// The rule's recipients, normalized and checked against the addresses this flock's account
/// may mail, as an alert's are.
async fn rule_recipients(
  client: &tokio_postgres::Client,
  access: &FlockAccess,
  principal: &Principal,
  to: &[String],
) -> std::result::Result<Vec<String>, Response> {
  let Ok(flock) = uuid::Uuid::parse_str(access.flock_id()) else {
    return Err(Response::error("Internal Server Error", 500).unwrap());
  };
  let scope = capsules::AlertScope::Flock(flock);
  let Ok(allowed) = allowed_alert_recipients(client, &scope, &principal.verified_emails).await
  else {
    return Err(Response::error("Internal Server Error", 500).unwrap());
  };
  capsules::normalize_alert_recipients(to, &allowed)
    .map_err(|rejection| Response::error(rejection.message(), 400).unwrap())
}

/// Validates the Kratos cookie and returns just the user id. Thin wrapper
/// over `require_auth_session` for the many call sites that only need the
/// id.
pub async fn require_auth(req: &Request, env: &Env) -> worker::Result<String> {
  require_auth_session(req, env).await.map(|s| s.user_id)
}

/// Validates the Kratos cookie AND loads the caller's org-membership set
/// in one Postgres query (`load_org_access`), with the holder of the pigeon
/// a `/pigeons/:id` route names, producing the `Principal`
/// every org-aware route forwards to Durable Objects as `X-User-Id` +
/// `X-Org-Roles` and hands to `authorize_flock`.
///
/// A failed org-membership load (PG blip, tables not migrated) degrades to
/// an empty org set and no known holder -- fail-closed for org-granted
/// access, fail-open for a pigeon only its owner is listed on -- rather
/// than failing the whole request. Pure-DO
/// pigeon routes have no Postgres dependency otherwise; a Hyperdrive
/// outage must not 500 a personal pigeon read that never needed Postgres.
pub async fn require_principal(req: &Request, env: &Env) -> worker::Result<Principal> {
  let auth = require_auth_session(req, env).await?;

  let path = req.path();
  let pigeon_id = pigeon_id_in_path(&path);

  let access = match get_db_client(env).await {
    Ok(client) => match load_org_access(&client, &auth.user_id, pigeon_id.as_deref()).await {
      Ok(access) => access,
      Err(e) => {
        console_error!(
          "Org membership load failed for user {} (degrading to personal-only access): {e}",
          auth.user_id
        );
        OrgAccess::default()
      }
    },
    Err(e) => {
      console_error!("Org membership load skipped: Hyperdrive connection failed: {e}");
      OrgAccess::default()
    }
  };

  Ok(
    Principal::new(auth.user_id, auth.email, auth.verified_emails, access.roles)
      .with_holder(access.holder),
  )
}

/// The pigeon a `/pigeons/:id...` path names, in the lowercase Postgres stores: the Durable
/// Object namespace also accepts an uppercase id.
fn pigeon_id_in_path(path: &str) -> Option<String> {
  let id = path.strip_prefix("/pigeons/")?.split('/').next()?;
  Some(id.to_ascii_lowercase())
}

/// `GET /orgs/:org_id/activity`'s query.
#[derive(serde::Deserialize)]
struct ActivityQuery {
  /// The last entry the caller has; the page starts after it.
  before: Option<uuid::Uuid>,
}

/// The 400 body when an owner already holds `capsules::MAX_DASHBOARDS_PER_OWNER` dashboards.
const DASHBOARD_CAP_MESSAGE: &str = "Bad Request: an owner holds at most 50 dashboards";

/// The 500 body for a write or a copy of a dashboard whose stored layout this server cannot read.
const DASHBOARD_UNREADABLE_MESSAGE: &str =
  "Internal Server Error: this dashboard's stored layout cannot be read here, so it was left as is";

/// Raw bytes a dashboard write may carry: the layout cap plus room for a name and a revision.
const MAX_DASHBOARD_BODY_BYTES: usize = capsules::MAX_DASHBOARD_LAYOUT_BYTES + 1024;

/// Reads and parses a dashboard write's body, or the message and status that refuse it. A
/// declared length over the cap is refused unread; a body without one is measured once read.
async fn dashboard_body<T: serde::de::DeserializeOwned>(
  req: &mut Request,
) -> std::result::Result<T, (&'static str, u16)> {
  const TOO_LARGE: (&str, u16) = (
    "Payload Too Large: a dashboard layout is at most 32 KiB",
    413,
  );
  let declared = req
    .headers()
    .get("Content-Length")
    .ok()
    .flatten()
    .and_then(|len| len.parse::<usize>().ok());
  if declared.is_some_and(|len| len > MAX_DASHBOARD_BODY_BYTES) {
    return Err(TOO_LARGE);
  }
  let Ok(body) = req.text().await else {
    return Err(("Bad Request: unreadable body", 400));
  };
  if body.len() > MAX_DASHBOARD_BODY_BYTES {
    return Err(TOO_LARGE);
  }
  serde_json::from_str(&body).map_err(|_| ("Bad Request: Invalid JSON", 400))
}

/// The 201 for a dashboard just stored, with its `Location`.
fn dashboard_created(
  principal: &Principal,
  caller: &uuid::Uuid,
  created: Dashboard,
  cors: &worker::Cors,
) -> worker::Result<Response> {
  let (dashboard, _) = resolve_dashboard_access(principal, caller, created);
  let mut location = String::with_capacity(48);
  location.push_str("/dashboards/");
  location.push_str(&dashboard.id.to_string());
  let headers = Headers::new();
  if headers.set("Location", &location).is_err() {
    console_error!(
      "Failed to set Location header for dashboard {}",
      dashboard.id
    );
  }
  Response::from_json(&dashboard)?
    .with_status(201)
    .with_headers(headers)
    .with_cors(cors)
}

// --- MACROS & HELPERS ---

/// Declares `pigeon_id`, `namespace`, and `obj_id` in the caller's scope.
/// This prevents the borrow checker from panicking over `ObjectId`'s lifetime
/// constraint, which dictates it must not outlive the `ObjectNamespace`.
macro_rules! get_pigeon_do {
  ($ctx:expr, $pigeon_id:ident, $namespace:ident, $obj_id:ident, $cors:expr) => {
    let Some($pigeon_id) = $ctx.param("pigeon_id").cloned() else {
      return Response::error("Pigeon ID cannot be empty or invalid", 400)
        .unwrap()
        .with_cors($cors);
    };

    let Ok($namespace) = $ctx.durable_object("PIGEONS") else {
      return Response::error("Failed to bind to PIGEONS namespace", 500)
        .unwrap()
        .with_cors($cors);
    };

    let Ok($obj_id) = $namespace.id_from_string(&$pigeon_id) else {
      return Response::error("Malformed Pigeon ID string", 400)
        .unwrap()
        .with_cors($cors);
    };
  };
}

/// Helper to establish a DB client, mapping failures to HTTP 500 responses.
macro_rules! get_db {
  ($env:expr, $client:ident, $cors:expr) => {
    let Ok($client) = get_db_client(&$env).await else {
      console_error!("Failed to establish Hyperdrive connection");
      return Response::error("DB Error", 500).unwrap().with_cors($cors);
    };
  };
}

/// Safely attempts to parse JSON from a DO response payload, surfacing internal server errors.
async fn parse_do_response<T: serde::de::DeserializeOwned>(
  mut resp: Response,
) -> worker::Result<T> {
  resp.json::<T>().await.map_err(|e| {
    console_error!("Failed to parse DO response: {e}");
    worker::Error::RustError("Internal Server Error".into())
  })
}

/// A bodied request for `proxy_to_pigeon_do`, which takes the method and body and builds the
/// internal URL itself.
fn internal_json_request<T: serde::Serialize>(method: Method, body: &T) -> worker::Result<Request> {
  let mut init = RequestInit::default();
  init.with_method(method);
  init.with_body(Some(serde_json::to_string(body)?.into()));
  Request::new_with_init("https://internal/", &init)
}

/// Queues one pigeon's apply of its flock's layer. Best-effort and logged: the flock page shows
/// a member left behind, and writing the layer again repairs it.
async fn enqueue_one_apply(env: &Env, pigeon_id: &str, flock_id: &uuid::Uuid, layer: &FlockLayer) {
  let ids = [pigeon_id.to_string()];
  let applies = apply_messages(
    flock_id,
    layer.version,
    &layer.config_json,
    layer.firmware_board.as_deref(),
    &[],
    &ids,
  );
  if let Err(e) = enqueue_flock_applies(env, applies).await {
    console_error!("Flock layer apply for {pigeon_id} not queued: {e}");
  }
}

/// Parses a standard HTTP `Range` header (`bytes=<start>-<end>`,
/// `bytes=<start>-` open-ended, or `bytes=-<suffix>` trailing slice) into
/// an R2 [`Range`]. The nRF9160 downloads firmware in small chunks straight
/// to flash rather than buffering ~300KB-1MB in its ~256KB of RAM, so
/// ranged reads are required, not an optimization. Only a single range is
/// supported (multi-range requests just use the first) since the device
/// downloads sequentially. Returns `None` on anything malformed so the
/// caller falls back to serving the whole object.
fn parse_range_header(header: &str) -> Option<Range> {
  let spec = header.strip_prefix("bytes=")?;
  let spec = spec.split(',').next()?.trim();
  let (start, end) = spec.split_once('-')?;

  if start.is_empty() {
    let suffix: u64 = end.parse().ok()?;
    return Some(Range::Suffix { suffix });
  }

  let offset: u64 = start.parse().ok()?;
  if end.is_empty() {
    return Some(Range::OffsetToEnd { offset });
  }

  let end: u64 = end.parse().ok()?;
  if end < offset {
    return None;
  }
  Some(Range::OffsetWithLength {
    offset,
    length: end - offset + 1,
  })
}

/// Computes the inclusive `(start, end)` byte range actually served for
/// `Content-Range`/`Content-Length`, using the shadow-assigned
/// `FirmwareTarget`'s size as authoritative rather than R2's own
/// `Object::size()`/`Object::range()` (ambiguous for a ranged fetch per the
/// `worker` crate's docs). Clamps an out-of-bounds request to the object's
/// end instead of a hard 416 -- a device racing a shrinking/reassigned
/// image is a rare edge case.
fn resolve_serve_range(range: &Range, total: u64) -> (u64, u64) {
  let last = total.saturating_sub(1);
  match *range {
    Range::OffsetWithLength { offset, length } => (
      offset.min(last),
      (offset + length.saturating_sub(1)).min(last),
    ),
    Range::OffsetToEnd { offset } => (offset.min(last), last),
    Range::Prefix { length } => (0, length.saturating_sub(1).min(last)),
    Range::Suffix { suffix } => (total.saturating_sub(suffix), last),
  }
}

/// Serves both names of the service-internal PSK route. NOT a device or
/// dashboard route: the only legitimate callers are the protocol
/// terminators themselves, gated by two independent layers -- a
/// source-address allowlist (COAP_SERVICE_ALLOWED_IPS, their egress
/// addresses) and the COAP_SERVICE_SECRET Worker secret (set via `wrangler
/// secret put` per env, never [vars], like every credential here; local
/// dev reads it from dovecote/.dev.vars). The var and secret keep
/// their CoAP-era names: one gate, one shared value, and renaming a
/// deployed secret buys nothing. The `:pigeon_id` path param IS the PSK
/// identity -- `create`/`refresh_token` mint `tls_psk_identity` as the
/// pigeon's own DO id. An environment where either layer is unconfigured
/// refuses every call (fail closed), so this route is inert until a
/// terminator is actually provisioned.
async fn internal_psk_lookup(req: Request, ctx: RouteContext<()>) -> worker::Result<Response> {
  let cors = build_cors(&ctx.env, &req);

  // Address gate first: the secret grants unscoped PSK resolution for
  // every pigeon, so a leaked copy must not be usable from anywhere
  // but the terminator host -- and a disallowed caller gets no timing
  // signal from the secret comparison either.
  if !is_allowed_coap_service_ip(&ctx.env, &req) {
    console_error!(
      "Internal PSK lookup from disallowed address {:?}",
      req.headers().get("CF-Connecting-IP").ok().flatten()
    );
    return Response::error("Forbidden", 403).unwrap().with_cors(&cors);
  }

  let Ok(expected) = ctx.env.secret("COAP_SERVICE_SECRET") else {
    console_error!("COAP_SERVICE_SECRET not configured; refusing internal PSK lookup");
    return Response::error("Forbidden", 403).unwrap().with_cors(&cors);
  };
  // An empty or whitespace-only secret counts as unconfigured -- the
  // same definition loft's config guard applies on its side -- because
  // a bare "Bearer " header would otherwise satisfy the constant-time
  // compare below and open every pigeon's PSK to anyone.
  let expected = expected.to_string();
  if expected.trim().is_empty() {
    console_error!("COAP_SERVICE_SECRET is empty; refusing internal PSK lookup");
    return Response::error("Forbidden", 403).unwrap().with_cors(&cors);
  }

  let presented = req
    .headers()
    .get("Authorization")
    .ok()
    .flatten()
    .and_then(|h| h.strip_prefix("Bearer ").map(str::to_string));
  let Some(presented) = presented else {
    return Response::error("Unauthorized", 401)
      .unwrap()
      .with_cors(&cors);
  };
  if !constant_time_eq(presented.as_bytes(), expected.as_bytes()) {
    console_error!("Internal PSK lookup with wrong service secret");
    return Response::error("Forbidden", 403).unwrap().with_cors(&cors);
  }

  get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);

  // 200 with capsules::CoapPskLookup, or the DO's own 404 for an
  // unknown identity or a connector that mints no PSK -- passed through
  // unchanged so the terminator's negative cache keys off a real 404.
  psk_lookup_via_do(&obj_id).await?.with_cors(&cors)
}

/// Whether the request carries `KRATOS_HOOK_SECRET`, compared in constant time. An unset or
/// blank secret refuses every call, because an absent header would otherwise match it.
fn kratos_hook_authorized(req: &Request, env: &Env) -> bool {
  let Ok(expected) = env.secret("KRATOS_HOOK_SECRET") else {
    console_error!("KRATOS_HOOK_SECRET not configured; refusing Kratos hook");
    return false;
  };
  let expected = expected.to_string();
  if expected.trim().is_empty() {
    console_error!("KRATOS_HOOK_SECRET is empty; refusing Kratos hook");
    return false;
  }

  let presented = req
    .headers()
    .get("X-Kratos-Hook-Secret")
    .ok()
    .flatten()
    .unwrap_or_default();
  if !constant_time_eq(presented.as_bytes(), expected.as_bytes()) {
    console_error!("Kratos hook presented the wrong secret");
    return false;
  }
  true
}

/// Whether `key` has spent its `FEEDBACK_LIMITER` allowance. A limiter fault is logged and
/// counts as under the limit, so it never refuses feedback.
async fn feedback_over_limit(env: &Env, key: String) -> bool {
  let Ok(limiter) = env
    .rate_limiter("FEEDBACK_LIMITER")
    .inspect_err(|e| console_error!("feedback: rate limiter binding unavailable: {e}"))
  else {
    return false;
  };
  let Ok(outcome) = limiter
    .limit(key)
    .await
    .inspect_err(|e| console_error!("feedback: rate limiter check failed: {e}"))
  else {
    return false;
  };
  !outcome.success
}

/// Kratos's after-registration hook: queues the new account for the next signup digest.
/// Refuses with 403, never 401, which signs the dashboard out.
async fn internal_signup_record(
  mut req: Request,
  ctx: RouteContext<()>,
) -> worker::Result<Response> {
  let cors = build_cors(&ctx.env, &req);

  if !kratos_hook_authorized(&req, &ctx.env) {
    return Response::error("Forbidden", 403).unwrap().with_cors(&cors);
  }

  let Ok(payload) = req.json::<capsules::SignupHookPayload>().await else {
    return Response::error("Bad Request: Invalid signup hook payload", 400)
      .unwrap()
      .with_cors(&cors);
  };
  if holds_nul(&payload) {
    return Response::error(NUL_REFUSED, 400).unwrap().with_cors(&cors);
  }
  // No digest is mailed without a recipient, so nothing is stored either.
  if ops_alert_email(&ctx.env).is_none() {
    return Response::ok("ignored").unwrap().with_cors(&cors);
  }

  get_db!(ctx.env, client, &cors);

  let flag = capsules::signup_flag(&payload.email);
  if let Err(e) = record_signup(&client, payload.identity_id, flag).await {
    console_error!("Signup hook failed to record: {e}");
    return Response::error("Internal Server Error", 500)
      .unwrap()
      .with_cors(&cors);
  }
  Response::ok("recorded").unwrap().with_cors(&cors)
}

/// Records a marketing-consent change reported by Kratos.
///
/// NOT a dashboard or device route. The only legitimate caller is our own
/// Kratos instance, whose after-registration and after-settings web hooks
/// post here (`docs/consent.md` has the config block for both
/// environments). Gated by the `KRATOS_HOOK_SECRET` Worker secret,
/// presented in the `X-Kratos-Hook-Secret` header -- Kratos's `api_key`
/// hook auth sends a bare value rather than a `Bearer` credential, so this
/// is its own header rather than `Authorization`.
///
/// **Never answers 401.** The dashboard treats a 401 from this API as
/// "the session is gone" and signs the tab out, so a misconfigured hook
/// secret must not be able to reach that path from a browser that
/// happens to be signed in. A refused call is 403, matching the other
/// service-internal route.
///
/// Unconfigured means refuse, like `internal_psk_lookup`: this route
/// writes the evidence for a legal claim, and a deploy that forgot the
/// secret should record nothing rather than record whatever it is told.
/// The secret is checked before the body is read, so an unauthenticated
/// caller never causes a parse.
async fn internal_consent_record(
  mut req: Request,
  ctx: RouteContext<()>,
) -> worker::Result<Response> {
  let cors = build_cors(&ctx.env, &req);

  if !kratos_hook_authorized(&req, &ctx.env) {
    return Response::error("Forbidden", 403).unwrap().with_cors(&cors);
  }

  let Ok(payload) = req.json::<capsules::ConsentHookPayload>().await else {
    return Response::error("Bad Request: Invalid consent hook payload", 400)
      .unwrap()
      .with_cors(&cors);
  };
  // This route only ever writes marketing rows, and `gate` and `checkout`
  // are Terms assent surfaces. The `source` CHECK used to reject the
  // combination; it holds all five values table-wide now, so the refusal
  // has to be here or a row could claim a surface with no marketing
  // checkbox on it.
  if matches!(
    payload.source,
    ConsentSource::Gate | ConsentSource::Checkout
  ) {
    return Response::error("Bad Request: Invalid consent hook payload", 400)
      .unwrap()
      .with_cors(&cors);
  }

  if holds_nul(&payload) {
    return Response::error(NUL_REFUSED, 400).unwrap().with_cors(&cors);
  }

  get_db!(ctx.env, client, &cors);

  // `record_consent_event` decides in SQL whether this is a transition at
  // all, so a hook that fires on a save which changed nothing (or the
  // same hook delivered twice) writes nothing and still answers 200.
  match record_consent_event(
    &client,
    payload.identity_id,
    payload.granted,
    payload.source,
    payload.flow_id,
    payload.ip.as_deref(),
    payload.user_agent.as_deref(),
  )
  .await
  {
    Ok(Some(seq)) => {
      console_log!(
        "Recorded consent event {seq} from {}",
        payload.source.as_str()
      );
      Response::ok("recorded").unwrap().with_cors(&cors)
    }
    Ok(None) => Response::ok("unchanged").unwrap().with_cors(&cors),
    Err(e) => {
      console_error!("Consent hook failed to record event: {e}");
      Response::error("Internal Server Error", 500)
        .unwrap()
        .with_cors(&cors)
    }
  }
}

/// A configured secret's value, or `None` when it is unset or only whitespace, the definition
/// the other service-internal routes use.
fn configured_secret(env: &Env, name: &str) -> Option<String> {
  env
    .secret(name)
    .ok()
    .map(|value| value.to_string())
    .filter(|value| !value.trim().is_empty())
}

/// A request id fit for a header and a log line: printable ASCII, bounded. ThingSpace's are
/// UUIDs; anything else is replaced by nothing rather than forwarded.
fn header_safe(value: Option<String>) -> String {
  value
    .filter(|v| v.len() <= 128 && v.bytes().all(|b| b.is_ascii_graphic()))
    .unwrap_or_default()
}

/// `value`, or `none` when it is empty, for a log field.
fn or_none(value: &str) -> &str {
  if value.is_empty() { "none" } else { value }
}

/// ThingSpace's `callbackCount` for a log field, or `none` when the body carried none.
fn attempt_field(callback_count: Option<i64>) -> String {
  callback_count.map_or_else(|| "none".to_string(), |count| count.to_string())
}

/// A NIDD callback refused before it was trusted. The request id and attempt are the body's own
/// and unverified, logged so a refusal can be matched to ThingSpace's next attempt.
fn log_nidd_refusal(outcome: &str, request_id: &str, attempt: &str) {
  console_error!(
    "nidd_cb outcome={outcome} request={} attempt={attempt}",
    or_none(request_id)
  );
}

/// Names a callback answered 503 as lost. ThingSpace retries a refused callback once, about a
/// second later, and never after, so unless that retry lands only a support resend by request id
/// can recover it.
fn log_nidd_loss(pigeon_id: &str, request_id: &str, attempt: &str) {
  console_error!(
    "nidd_cb lost pigeon={} request={} attempt={attempt}: answered 503, and no later resend comes",
    or_none(pigeon_id),
    or_none(request_id)
  );
}

/// Undoes a Nidd create the Durable Object accepted but the route could not finish, and answers
/// 503 so the operator retries. The id repeats after a delete, so a pigeon left standing would
/// live over rows an earlier pigeon left under it and hold its IMEI against every retry.
async fn undo_nidd_create(
  principal: &Principal,
  obj_id: &worker::ObjectId<'_>,
  cors: &worker::Cors,
) -> worker::Result<Response> {
  let undone = match Request::new("https://internal/pigeon/delete", Method::Delete) {
    Ok(undo) => {
      proxy_to_pigeon_do(
        undo,
        &principal.user_id,
        principal.org_roles_header(),
        obj_id,
        "/delete",
      )
      .await
    }
    Err(e) => Err(e),
  };
  if !undone.is_ok_and(|resp| resp.status_code() < 400) {
    console_error!("Nidd create: undo failed for pigeon {obj_id}");
  }
  Response::error(
    "Service Unavailable: the pigeon could not be recorded; try again",
    503,
  )
  .unwrap()
  .with_cors(cors)
}

/// Has a Nidd pigeon's object mark the push it owes pending after a delivery report said a
/// downlink missed the device: `pending` when something was owed, else `logged`. A failure is
/// only logged, since the push's delivery window lapses into the same state.
async fn mark_nidd_push_pending(obj_id: &worker::ObjectId<'_>, pigeon_id: &str) -> &'static str {
  let dispatched = match (
    obj_id.get_stub(),
    Request::new("https://internal/pigeon/nidd/missed", Method::Post),
  ) {
    (Ok(stub), Ok(req)) => stub.fetch_with_request(req).await,
    (Err(e), _) | (_, Err(e)) => Err(e),
  };
  match dispatched {
    Ok(mut response) if response.status_code() == 200 => {
      if response.text().await.is_ok_and(|body| body == "pending") {
        "pending"
      } else {
        "logged"
      }
    }
    Ok(response) => {
      console_error!(
        "nidd_cb: pigeon {pigeon_id} answered {} to a missed downlink",
        response.status_code()
      );
      "logged"
    }
    Err(e) => {
      console_error!("nidd_cb: marking a missed downlink failed for pigeon {pigeon_id}: {e}");
      "logged"
    }
  }
}

/// The one line every NIDD callback logs. Never a body, password, frame, account name, IMEI,
/// ICCID or IMSI: only what kind of callback it was, what became of it (for a delivery report or
/// configuration result, its status and reason too), the derived pigeon id, ThingSpace's request
/// id and attempt, and the latency, watched against an acknowledgement deadline Verizon does not
/// publish.
fn log_nidd_callback(
  kind: &str,
  outcome: &str,
  pigeon_id: &str,
  request_id: &str,
  attempt: &str,
  started_ms: u64,
) {
  let ms = Date::now().as_millis().saturating_sub(started_ms);
  console_log!(
    "nidd_cb kind={kind} outcome={outcome} pigeon={} request={} attempt={attempt} ms={ms}",
    or_none(pigeon_id),
    or_none(request_id),
  );
}

/// `POST /internal/thingspace/nidd`: Verizon ThingSpace's `NiddService` callback, carrying every
/// uplink from a `Nidd` pigeon, every downlink delivery report and every line-configuration
/// result. Not a device or dashboard route; the only legitimate caller is ThingSpace.
///
/// Three gates, cheapest first, each failing closed: the source address against
/// `THINGSPACE_CALLBACK_ALLOWED_IPS`, the body's `password` against the
/// `THINGSPACE_CALLBACK_PASSWORD` secret in constant time (or, for a day after a rotation,
/// `THINGSPACE_CALLBACK_PASSWORD_PREVIOUS`), and the inner `accountName` against
/// `THINGSPACE_ACCOUNT_NAME`. ThingSpace sends the password in clear, which is why the other two
/// are not optional; the account gate is what stops another ThingSpace customer who registered
/// this URL. Refusals are 403, **never 401**, which the dashboard reads as a lost session.
///
/// A 2xx says the callback is handled, so it is answered only once a retry could not change the
/// outcome: after the pigeon's Durable Object stored the uplink and enqueued its history, or for
/// anything a retry would repeat identically. A `TELEMETRY` or `LOG` frame whose sequence header
/// does not parse answers 400, as a body that is not JSON does. A store that failed, or a deploy
/// with NIDD half configured, answers 503, which is the truth but loses the callback: ThingSpace
/// retries once, about a second later, and never after, so each such answer is logged as lost. It
/// also retries a callback unanswered for about 4 s while the first attempt still runs; the
/// Durable Object holds that retry until the first attempt has stored the uplink or failed.
/// The Postgres sync and every downlink run in the Durable Object after it answers. A `TELEMETRY`
/// frame bills in the queue consumer, a `SHADOW_REPORT` in the object's tail, and a stored `LOG`
/// and an answered `FOTA_REQ` here, after the response, through `main`, each by its own constant.
async fn nidd_callback(mut req: Request, ctx: RouteContext<()>) -> worker::Result<Response> {
  use crate::helpers::nidd::{
    CallbackAuth, FRAME_FOTA_REQ, FRAME_LOG, HEADER_BILLED, NIDD_CALLBACK_MAX_BYTES,
    NIDD_FOTA_BILLED_MESSAGES, NIDD_LOG_BILLED_MESSAGES, NiddCallback, NiddResponse, PasswordMatch,
    callback_imei, callback_line, delivery_missed, is_ingest, match_callback_password,
    parse_error_line, within,
  };
  use base64::Engine as _;
  use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};

  /// ThingSpace's standard-alphabet base64, whether or not it pads.
  const MESSAGE_BASE64: GeneralPurpose = GeneralPurpose::new(
    &base64::alphabet::STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
  );
  /// How long the free-tier fuse may hold the acknowledgement before it fails open.
  const FUSE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(1);

  let cors = build_cors(&ctx.env, &req);
  let started = Date::now().as_millis();

  if !is_allowed_thingspace_ip(&ctx.env, &req) {
    console_error!(
      "ThingSpace callback from disallowed address {:?}",
      req.headers().get("CF-Connecting-IP").ok().flatten()
    );
    return Response::error("Forbidden", 403).unwrap().with_cors(&cors);
  }

  let Ok(raw) = req.text().await else {
    return Response::error("Bad Request: Failed to read body", 400)
      .unwrap()
      .with_cors(&cors);
  };
  if raw.len() > NIDD_CALLBACK_MAX_BYTES {
    console_error!("nidd_cb outcome=too_large size={}", raw.len());
    return Response::error("Payload Too Large: callback body exceeds size cap", 413)
      .unwrap()
      .with_cors(&cors);
  }

  let auth = match serde_json::from_str::<CallbackAuth>(&raw) {
    Ok(auth) => auth,
    Err(e) => {
      console_error!(
        "{}",
        parse_error_line("nidd_cb outcome=bad_body parse=auth", &e)
      );
      return Response::error("Bad Request: Invalid JSON", 400)
        .unwrap()
        .with_cors(&cors);
    }
  };
  let request_id = header_safe(auth.request_id);
  let attempt = attempt_field(auth.callback_count);
  let Some(password) = auth.password else {
    log_nidd_refusal("no_password", &request_id, &attempt);
    return Response::error("Bad Request: Missing password", 400)
      .unwrap()
      .with_cors(&cors);
  };

  // 503 rather than 403: the service is what is missing, not the caller's right to it.
  let (Some(expected_password), Some(account_name)) = (
    configured_secret(&ctx.env, "THINGSPACE_CALLBACK_PASSWORD"),
    configured_secret(&ctx.env, "THINGSPACE_ACCOUNT_NAME"),
  ) else {
    log_nidd_refusal("not_configured", &request_id, &attempt);
    log_nidd_loss("", &request_id, &attempt);
    return Response::error("Service Unavailable: NIDD is not configured", 503)
      .unwrap()
      .with_cors(&cors);
  };
  let previous_password = configured_secret(&ctx.env, "THINGSPACE_CALLBACK_PASSWORD_PREVIOUS");
  match match_callback_password(&password, &expected_password, previous_password.as_deref()) {
    PasswordMatch::Current => {}
    PasswordMatch::Previous => {
      console_log!(
        "nidd_cb password=previous request={} attempt={attempt}",
        or_none(&request_id)
      );
    }
    PasswordMatch::Neither => {
      log_nidd_refusal("wrong_password", &request_id, &attempt);
      return Response::error("Forbidden", 403).unwrap().with_cors(&cors);
    }
  }

  let callback = match serde_json::from_str::<NiddCallback>(&raw) {
    Ok(callback) => callback,
    Err(e) => {
      let shown_id = or_none(&request_id);
      let mut context = String::with_capacity(53 + shown_id.len());
      context.push_str("nidd_cb outcome=unknown_shape request=");
      context.push_str(shown_id);
      context.push_str(" parse=callback");
      console_error!("{}", parse_error_line(&context, &e));
      return Response::ok("").unwrap().with_cors(&cors);
    }
  };
  let kind = callback.kind();

  let Ok(namespace) = ctx.durable_object("PIGEONS") else {
    console_error!("nidd_cb: PIGEONS binding unavailable");
    log_nidd_loss("", &request_id, &attempt);
    return Response::error("Service Unavailable", 503)
      .unwrap()
      .with_cors(&cors);
  };
  let imei = callback_imei(&callback);
  let obj_id = match imei.as_deref() {
    Some(imei) => match namespace.id_from_name(&nidd_object_name(imei)) {
      Ok(id) => Some(id),
      Err(e) => {
        console_error!("nidd_cb: deriving a pigeon id failed: {e}");
        log_nidd_loss("", &request_id, &attempt);
        return Response::error("Service Unavailable", 503)
          .unwrap()
          .with_cors(&cors);
      }
    },
    None => None,
  };
  let pigeon_id = obj_id.as_ref().map(|id| id.to_string()).unwrap_or_default();

  // Not secret, since every holder of the API credentials sees it, but ThingSpace writes it:
  // another customer's registration of this URL cannot carry ours.
  if callback.account_name() != Some(account_name.as_str()) {
    log_nidd_callback(
      kind,
      "foreign_account",
      &pigeon_id,
      &request_id,
      &attempt,
      started,
    );
    return Response::ok("").unwrap().with_cors(&cors);
  }

  let uplink = match &callback.nidd_response {
    NiddResponse::Uplink(uplink) => uplink,
    // A downlink that missed the device leaves the push it owes pending for its next uplink;
    // nothing else in a report bears on the device's path, whose own reported version is the
    // convergence signal.
    NiddResponse::Delivery(report) | NiddResponse::Config(report) => {
      let missed = matches!(callback.nidd_response, NiddResponse::Delivery(_))
        && delivery_missed(callback.status.as_deref());
      let verb = match &obj_id {
        Some(obj_id) if missed => mark_nidd_push_pending(obj_id, &pigeon_id).await,
        _ => "logged",
      };
      let status = header_safe(callback.status.clone());
      let reason = header_safe(report.reason.clone().map(|r| r.replace(' ', "_")));
      let (status, reason) = (or_none(&status), or_none(&reason));
      let mut outcome = String::with_capacity(verb.len() + 16 + status.len() + reason.len());
      outcome.push_str(verb);
      outcome.push_str(" status=");
      outcome.push_str(status);
      outcome.push_str(" reason=");
      outcome.push_str(reason);
      log_nidd_callback(kind, &outcome, &pigeon_id, &request_id, &attempt, started);
      return Response::ok("").unwrap().with_cors(&cors);
    }
  };

  let Some(obj_id) = obj_id else {
    log_nidd_callback(kind, "no_imei", "", &request_id, &attempt, started);
    return Response::ok("").unwrap().with_cors(&cors);
  };
  let frame = match uplink
    .message
    .as_deref()
    .map(|message| MESSAGE_BASE64.decode(message.trim()))
  {
    Some(Ok(frame)) if !frame.is_empty() && frame.len() <= capsules::NIDD_MAX_FRAME_BYTES => frame,
    _ => {
      log_nidd_callback(
        kind,
        "bad_message",
        &pigeon_id,
        &request_id,
        &attempt,
        started,
      );
      return Response::ok("").unwrap().with_cors(&cors);
    }
  };

  // Checked here, as the HTTP telemetry route does, so the Durable Object opens no Postgres
  // connection on the uplink path. The fuse has no deadline of its own and sits before the
  // acknowledgement, so it is raced against a second and fails open, its own error rule.
  let mut paused = false;
  if is_ingest(frame[0]) {
    match within(FUSE_TIMEOUT, check_ingest_fuse(&ctx.env, &pigeon_id)).await {
      Some(fuse) => paused = matches!(fuse, IngestFuse::Pause),
      None => {
        console_error!("nidd_cb: ingest fuse timed out for pigeon {pigeon_id} (failing open)")
      }
    }
  }

  let line = callback_line(&callback);
  let dispatched = nidd_uplink_via_do(&obj_id, &frame, &request_id, paused, line.as_deref()).await;
  // The object decides whether this uplink is due a contact stamp; `main` writes it.
  let mut seen = None;
  let stored = match dispatched {
    Ok(mut response) => {
      seen = seen_of(&response);
      let status = response.status_code();
      let body = response.text().await.unwrap_or_default();
      match status {
        200..=299 => Ok(body),
        // No pigeon behind that IMEI: an unprovisioned line, which a resend cannot help.
        404 => Ok("no_pigeon".to_string()),
        // A sequence header that does not parse, refused like a body that is not JSON.
        400 => {
          log_nidd_callback(
            kind,
            "malformed",
            &pigeon_id,
            &request_id,
            &attempt,
            started,
          );
          return Response::error("Bad Request: malformed frame", 400)
            .unwrap()
            .with_cors(&cors);
        }
        _ => {
          console_error!("nidd_cb: pigeon {pigeon_id} answered {status}");
          Err("store_failed")
        }
      }
    }
    Err(e) => {
      console_error!("nidd_cb: dispatch to pigeon {pigeon_id} failed: {e}");
      Err("dispatch_failed")
    }
  };

  match stored {
    Ok(outcome) => {
      let outcome = header_safe(Some(outcome));
      let outcome = if outcome.is_empty() {
        "stored"
      } else {
        &outcome
      };
      log_nidd_callback(kind, outcome, &pigeon_id, &request_id, &attempt, started);
      let acknowledged = Response::ok("").unwrap();
      set_seen(acknowledged.headers(), seen.as_deref());
      // TELEMETRY bills in the queue consumer and SHADOW_REPORT in the object's tail. A stored
      // LOG and an answered FOTA_REQ have neither, so they bill here, after the response,
      // through `main`, each by its own constant; both are 0, so neither bills today.
      let billed_messages = match (frame[0], outcome) {
        (FRAME_LOG, "stored") => NIDD_LOG_BILLED_MESSAGES,
        (FRAME_FOTA_REQ, "chunk") => NIDD_FOTA_BILLED_MESSAGES,
        _ => 0,
      };
      if billed_messages != 0 {
        let billed = seen_header_value(&pigeon_id, i64::from(billed_messages));
        if let Err(e) = acknowledged.headers().set(HEADER_BILLED, &billed) {
          console_error!("nidd_cb: failed to carry the bill for pigeon {pigeon_id}: {e}");
        }
      }
      acknowledged.with_cors(&cors)
    }
    Err(outcome) => {
      log_nidd_callback(kind, outcome, &pigeon_id, &request_id, &attempt, started);
      log_nidd_loss(&pigeon_id, &request_id, &attempt);
      Response::error("Service Unavailable", 503)
        .unwrap()
        .with_cors(&cors)
    }
  }
}

/// The Terms assent status both `/account/terms` routes answer with, read
/// back from the row rather than assumed.
///
/// One copy because the two routes answered it identically: a field added
/// to `TermsAssentStatus` would otherwise have to be written twice, and
/// forgetting one would make `GET` and `POST` on the same path disagree
/// with nothing to catch it.
async fn terms_assent_response(
  client: &tokio_postgres::Client,
  user_uuid: &uuid::Uuid,
  cors: &worker::Cors,
) -> worker::Result<Response> {
  let Ok(assent) = load_terms_assent(client, user_uuid).await else {
    return Response::error("Internal Server Error", 500)
      .unwrap()
      .with_cors(cors);
  };
  let status = TermsAssentStatus {
    current_version: TERMS_VERSION.to_string(),
    accepted_version: assent.as_ref().map(|(version, _)| version.clone()),
    accepted_at: assent.map(|(_, at)| at),
  };
  let Ok(response) = Response::from_json(&status) else {
    return Response::error("Internal Server Error", 500)
      .unwrap()
      .with_cors(cors);
  };
  response.with_cors(cors)
}

/// Turns a pigeon object's `SEEN_HEADER` into its Postgres stamp, made after the response so a
/// device never waits on it, and strips the header so it never leaves dovecote. Here rather than
/// per route because only `main` holds the `Context`.
fn stamp_seen_after_response(ctx: &Context, env: Env, response: &mut Response) {
  let Ok(Some(value)) = response.headers().get(SEEN_HEADER) else {
    return;
  };
  if let Err(e) = response.headers_mut().delete(SEEN_HEADER) {
    console_error!("Failed to strip the device contact stamp header: {e}");
  }
  let Some((pigeon_id, at)) = parse_seen_header(&value) else {
    return;
  };
  let pigeon_id = pigeon_id.to_string();
  ctx.wait_until(async move { stamp_last_seen(&env, &pigeon_id, at).await });
}

/// Turns a values poll's `CONNECTED_HEADER` into its connected stamp after the response, and
/// strips the header so it never reaches the sign. The stamp takes Postgres's own `now()`, as the
/// billable tally's does, so the time the header carries is not used.
fn stamp_connected_after_response(ctx: &Context, env: Env, response: &mut Response) {
  let Ok(Some(value)) = response.headers().get(CONNECTED_HEADER) else {
    return;
  };
  if let Err(e) = response.headers_mut().delete(CONNECTED_HEADER) {
    console_error!("Failed to strip the connected stamp header: {e}");
  }
  let Some((pigeon_id, _)) = parse_seen_header(&value) else {
    return;
  };
  let pigeon_id = pigeon_id.to_string();
  ctx.wait_until(async move { stamp_connected_activity(&env, &pigeon_id).await });
}

/// Turns the callback route's `HEADER_BILLED` into its tally after the response, and strips the
/// header so it never reaches ThingSpace.
fn bill_after_response(ctx: &Context, env: Env, response: &mut Response) {
  use crate::helpers::nidd::HEADER_BILLED;

  let Ok(Some(value)) = response.headers().get(HEADER_BILLED) else {
    return;
  };
  if let Err(e) = response.headers_mut().delete(HEADER_BILLED) {
    console_error!("Failed to strip the NIDD bill header: {e}");
  }
  let Some((pigeon_id, count)) = parse_seen_header(&value) else {
    return;
  };
  let pigeon_id = pigeon_id.to_string();
  ctx.wait_until(async move { count_billable_messages(&env, &pigeon_id, count).await });
}

#[event(fetch, respond_with_errors)]
async fn main(req: Request, env: Env, ctx: Context) -> worker::Result<Response> {
  // Used only by the catch-all panic guard below, after `env` is moved
  // into `.run()` — every route closure computes its own from `ctx.env`
  // instead (see `build_cors`), since a single `Cors` can't be shared
  // by-reference across multiple `async move` closures.
  let fallback_cors = build_cors(&env, &req);
  let stamp_env = env.clone();

  // Only enforced when CF_ACCESS_AUD/CF_ACCESS_CERTS_URL are configured
  // (staging's uploaded-version vars) — dev and production don't set
  // these, so verify_cf_access is a no-op there and this block never
  // runs. Rejects before the router sees the request at all.
  if let Err(reason) = verify_cf_access(&req, &env).await {
    console_error!("Cloudflare Access rejected request: {reason}");
    return Response::error("Forbidden", 403)
      .unwrap()
      .with_cors(&fallback_cors);
  }

  let activity = match open_activity(&req, &env).await {
    Ok(entry) => entry,
    Err(refusal) => return refusal.with_cors(&fallback_cors),
  };

  let router = Router::new()
    .options_async("/*any", |req, ctx: RouteContext<()>| async move {
      let cors = build_cors(&ctx.env, &req);
      Response::empty()?.with_cors(&cors)
    })
    // RFC 9727 API catalog: a machine-readable linkset describing this API
    // host at the standard well-known path (Cloudflare Agent Readiness
    // checklist). Unauthenticated by design -- discovery metadata only,
    // links to the public docs; no data, no secrets. Registered for both
    // GET and HEAD (RFC 9727 §3 requires HEAD to resolve; worker::Router
    // has no automatic HEAD->GET fallback -- the runtime strips the body
    // from the HEAD variant's response itself).
    .get_async("/.well-known/api-catalog", |req, ctx| async move {
      api_catalog(req, ctx).await
    })
    .head_async("/.well-known/api-catalog", |req, ctx| async move {
      api_catalog(req, ctx).await
    })
    // RFC 9116 disclosure document, served identically here and by the
    // site so a researcher who found the API first never has to guess
    // which origin to trust. Unauthenticated by design.
    .get_async("/.well-known/security.txt", |req, ctx| async move {
      security_txt(req, ctx).await
    })
    .head_async("/.well-known/security.txt", |req, ctx| async move {
      security_txt(req, ctx).await
    })
    .post_async("/pigeons/:pigeon_id/token/refresh", |req, ctx| async move {
      let cors = build_cors(&ctx.env, &req);
      let Ok(principal) = require_principal(&req, &ctx.env).await else {
        return Response::error("Unauthorized", 401)
          .unwrap()
          .with_cors(&cors);
      };

      get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);

      let mut do_response = proxy_to_pigeon_do(req, &principal.user_id, principal.org_roles_header(), &obj_id, "/token/refresh").await?;

      if do_response.status_code() >= 400 {
        return do_response.with_cors(&cors);
      }

      let pigeon = do_response.json::<Pigeon>().await.map_err(|e| {
        console_error!("Failed to parse DO response: {e}");
        worker::Error::RustError("Internal Server Error".into())
      })?;

      match get_db_client(&ctx.env).await {
        Ok(client) => {
          // The connector this response carries is the one just minted, so
          // the mirror takes it too.
          if let Err(e) = update_pigeon_pg_db(&client, &pigeon, Some(&pigeon.connector)).await {
            console_error!("External DB Sync Error for pigeon {}: {e}", pigeon.id);
          }
        }
        Err(err) => console_error!("Sync skipped: Hyperdrive connection failed: {err}"),
      }

      Response::from_json(&pigeon)?.with_cors(&cors)
    })
    .get_async("/device/pigeons/:pigeon_id/shadow", |req, ctx| async move {
      let cors = build_cors(&ctx.env, &req);

      // Ahead of every step that costs anything: an address already over
      // its failed-auth budget is refused without a Durable Object round
      // trip, which is the cost this limiter exists to bound.
      let auth_guard = DeviceAuthGuard::new(&ctx.env, &req);
      if let Some(limited) = auth_guard.blocked_response(&cors) {
        return limited;
      }

      get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);

      // Poll traffic is neither billed nor counted, so nothing else bounds
      // how often one pigeon can ask. Sized in wrangler.toml above what any
      // configurable device cadence can reach.
      if let Some(limited) =
        device_surface_limit(&ctx.env, &DEVICE_SHADOW_LIMITER, &pigeon_id, &cors).await
      {
        return limited;
      }

      // No X-User-Id / Kratos session here — the DO verifies the device's
      // own Authorization header (forwarded by proxy_to_pigeon_do) against
      // this pigeon's stored public key.
      let do_response = proxy_to_pigeon_do(req, "", None, &obj_id, "/device/shadow").await?;
      if do_response.status_code() == 401 {
        auth_guard.note_failure(&ctx.env).await;
      }
      do_response.with_cors(&cors)
    })
    .get_async("/device/pigeons/:pigeon_id/values", |req, ctx| async move {
      let cors = build_cors(&ctx.env, &req);

      let auth_guard = DeviceAuthGuard::new(&ctx.env, &req);
      if let Some(limited) = auth_guard.blocked_response(&cors) {
        return limited;
      }

      get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);

      let Ok(url) = req.url() else {
        return Response::error("Bad Request", 400).unwrap().with_cors(&cors);
      };
      let format = match values_request(&url, is_local_dev(&ctx.env)) {
        Ok(format) => format,
        Err(message) => return Response::error(message, 400).unwrap().with_cors(&cors),
      };

      // A sign polls on whatever cadence its web UI was given, and nothing else bounds it.
      let limit_key = values_limit_key(&pigeon_id, auth_guard.address());
      if let Some(limited) =
        device_surface_limit(&ctx.env, &DEVICE_VALUES_LIMITER, &limit_key, &cors).await
      {
        return limited;
      }

      let Ok(do_response) = proxy_to_pigeon_do(req, "", None, &obj_id, format.do_path()).await
      else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };
      if do_response.status_code() == 401 {
        auth_guard.note_failure(&ctx.env).await;
      }
      bill_values_poll(do_response).with_cors(&cors)
    })
    .post_async("/device/pigeons/:pigeon_id/shadow", |req, ctx| async move {
      let cors = build_cors(&ctx.env, &req);

      // Ahead of every step that costs anything: an address already over
      // its failed-auth budget is refused without a Durable Object round
      // trip, which is the cost this limiter exists to bound.
      let auth_guard = DeviceAuthGuard::new(&ctx.env, &req);
      if let Some(limited) = auth_guard.blocked_response(&cors) {
        return limited;
      }

      get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);

      // Same device-auth model as the GET route above — no X-User-Id here.
      let do_response = proxy_to_pigeon_do(req, "", None, &obj_id, "/device/shadow/report").await?;
      if do_response.status_code() >= 400 {
        if do_response.status_code() == 401 {
          auth_guard.note_failure(&ctx.env).await;
        }
        return do_response.with_cors(&cors);
      }

      // An accepted report-back is one billable device message, same as a
      // telemetry report. Telemetry defers its tally to the queue
      // consumer, but this path has no queue leg, so it's tallied here --
      // after the DO has verified the token and stored the report, so a
      // rejected request never counts. Best-effort inside: a failed tally
      // undercounts in the customer's favour, never fails the device's
      // confirmation.
      count_billable_messages(&ctx.env, &pigeon_id, 1).await;

      let seen = seen_of(&do_response);
      let shadow = parse_do_response::<PigeonShadow>(do_response).await?;

      match get_db_client(&ctx.env).await {
        Ok(client) => {
          if let Err(e) = update_shadow_pg_db(client, &pigeon_id, &shadow).await {
            console_error!("External DB Sync Error for shadow {}: {e}", pigeon_id);
          }
        }
        Err(err) => console_error!("Sync skipped: Hyperdrive connection failed: {err}"),
      }

      let response = Response::from_json(&shadow)?;
      set_seen(response.headers(), seen.as_deref());
      response.with_cors(&cors)
    })
    // Real-time channel for non-cellular (WiFi/mains-powered) devices -- a
    // persistent, hibernation-backed WebSocket in place of the poll/report
    // pattern above. `GET` matches the standard WebSocket-upgrade
    // convention (the upgrade is a GET with an `Upgrade: websocket`
    // header, not a distinct HTTP method).
    .get_async("/device/pigeons/:pigeon_id/ws", |req, ctx| async move {
      let cors = build_cors(&ctx.env, &req);

      // Ahead of every step that costs anything: an address already over
      // its failed-auth budget is refused without a Durable Object round
      // trip, which is the cost this limiter exists to bound.
      let auth_guard = DeviceAuthGuard::new(&ctx.env, &req);
      if let Some(limited) = auth_guard.blocked_response(&cors) {
        return limited;
      }

      let is_upgrade = req
        .headers()
        .get("Upgrade")
        .ok()
        .flatten()
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
      if !is_upgrade {
        return Response::error("Bad Request: expected a WebSocket Upgrade request", 400)
          .unwrap()
          .with_cors(&cors);
      }

      get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);

      // Same device-auth model as the other /device/pigeons/:id/* routes —
      // no X-User-Id here. The DO verifies the bearer token itself, BEFORE
      // accepting the socket, against this pigeon's own device_public_key
      // (see is_authorized_device/accept_websocket_device,
      // objects/pigeons.rs) — a rejected token comes back as a normal 401
      // response instead of a 101 upgrade.
      let do_response = proxy_websocket_to_pigeon_do(req, &obj_id, "/device/ws").await?;
      if do_response.status_code() == 401 {
        auth_guard.note_failure(&ctx.env).await;
      }
      do_response.with_cors(&cors)
    })
    .post_async(
      "/device/pigeons/:pigeon_id/telemetry",
      |mut req, ctx| async move {
        let cors = build_cors(&ctx.env, &req);

        // Ahead of every step that costs anything: an address already over
        // its failed-auth budget is refused without a Durable Object round
        // trip, which is the cost this limiter exists to bound.
        let auth_guard = DeviceAuthGuard::new(&ctx.env, &req);
        if let Some(limited) = auth_guard.blocked_response(&cors) {
          return limited;
        }

        get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);

        // Telemetry queue -- bound in both env.staging.queues and the
        // default/production [[queues.*]] blocks of wrangler.toml. Only
        // dev has no TELEMETRY_QUEUE binding and falls through to the
        // synchronous direct-DO-write path below.
        //
        // Anywhere else that fallback would be a silent regression rather
        // than a local convenience: it moves every report's history write
        // back onto the request's own critical path, so ingestion quietly
        // becomes slower and more expensive per message while still
        // answering 200. A deployed environment that has lost this
        // binding is a deployment fault, and answering 500 is what makes
        // it visible -- the device keeps its unsent readings queued and
        // retries, so the reports are delayed rather than lost.
        let telemetry_queue = match ctx.env.queue("TELEMETRY_QUEUE") {
          Ok(queue) => queue,
          Err(e) => {
            if !is_local_dev(&ctx.env) {
              console_error!(
                "TELEMETRY_QUEUE binding unavailable in a deployed environment: {e}"
              );
              return Response::error("Internal Server Error", 500)
                .unwrap()
                .with_cors(&cors);
            }
            // Same device-auth model as the shadow device routes above.
            return proxy_to_pigeon_do(req, "", None, &obj_id, "/device/telemetry")
              .await?
              .with_cors(&cors);
          }
        };

        // The queue has no authentication of its own, so the device's
        // bearer token must be verified against the DO *before* anything
        // is enqueued — an unauthenticated/forged report must never reach
        // the queue. This costs one extra DO round trip (verify) on top of
        // the eventual consumer write, versus one combined round trip in
        // the non-queue path above.
        let auth_header = req.headers().get("Authorization").ok().flatten();

        // Read as text first: the batch form has a raw-body cap, and the
        // only way to enforce a byte cap is to measure the bytes before
        // deciding what they are.
        let Ok(raw) = req.text().await else {
          return Response::error("Bad Request: Invalid JSON", 400)
            .unwrap()
            .with_cors(&cors);
        };

        let Ok(body) = serde_json::from_str::<TelemetryReportBody>(&raw) else {
          return Response::error("Bad Request: Invalid JSON", 400)
            .unwrap()
            .with_cors(&cors);
        };

        // The cap applies to the batch form only. A flat report has always
        // been bounded by the key and value caps alone, and narrowing that
        // retroactively would refuse bodies devices in the field already
        // send.
        if matches!(body, TelemetryReportBody::Batch(_)) && raw.len() > MAX_TELEMETRY_BATCH_BYTES {
          return Response::error(
            format!(
              "Payload Too Large: telemetry batch over {MAX_TELEMETRY_BATCH_BYTES} bytes"
            ),
            413,
          )
          .unwrap()
          .with_cors(&cors);
        }

        // Resolved here, at the edge, because this is where the receive
        // time is known -- a device's own timestamps are clamped against
        // it (see helpers::resolve_batch) and nothing downstream re-derives
        // one. Refused here rather than at the consumer so the device
        // learns its report was rejected: past this point the route answers
        // 202 and the write happens off the queue, where nothing can reach
        // the device. A report is applied whole or not at all.
        let now_secs = (Date::now().as_millis() / 1000) as i64;
        let readings = match readings_from_body(body, now_secs) {
          Ok(readings) => readings,
          Err(message) => {
            return Response::error(message, 400).unwrap().with_cors(&cors);
          }
        };

        let verify_resp =
          verify_device_via_do(auth_header, &obj_id, "/device/telemetry/verify").await?;
        if verify_resp.status_code() >= 400 {
          if verify_resp.status_code() == 401 {
            auth_guard.note_failure(&ctx.env).await;
          }
          return verify_resp.with_cors(&cors);
        }
        // The verify hop decided the contact stamp, and every answer below replaces its response.
        let seen = seen_of(&verify_resp);

        // Free-tier fuse, checked after auth so only a real device ever
        // sees it: a free account past its monthly message allowance gets
        // a 429 -- the pigeon library backs off and keeps unsent readings
        // queued, so data is delayed rather than lost. Deliberately never
        // 401 (that status is reserved for "session gone") and fail-open
        // inside the check, so a lookup failure can't brick ingestion.
        if matches!(
          check_ingest_fuse(&ctx.env, &pigeon_id).await,
          IngestFuse::Pause
        ) {
          let paused = Response::error(INGEST_PAUSED_MESSAGE, 429).unwrap();
          set_seen(paused.headers(), seen.as_deref());
          return paused.with_cors(&cors);
        }

        if json_holds_nul(&raw) {
          let refused = Response::error(NUL_REFUSED, 400).unwrap();
          set_seen(refused.headers(), seen.as_deref());
          return refused.with_cors(&cors);
        }

        // Pre-serialize the readings here: a Vec round-tripped through
        // Queue::send arrives at the consumer as an empty object
        // (serde-wasm-bindgen map -> JS Map -> JSON.stringify == "{}"),
        // so the queue message carries a JSON string instead -- see
        // TelemetryMessage in queue.rs.
        let Ok(readings_json) = serde_json::to_string(&readings) else {
          console_error!("Failed to serialize telemetry for pigeon {pigeon_id}");
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        let message = TelemetryMessage {
          pigeon_id: pigeon_id.clone(),
          reported_at_ms: Date::now().as_millis(),
          readings_json: Some(readings_json),
          // This route enqueues right after a bare auth check -- no DO
          // round trip has happened yet that could merge the readings or
          // capture a previous value, so the consumer's own write hop
          // (write_telemetry_device, via queue.rs::dispatch_write) does
          // both.
          pre_merged: false,
          metrics_json: String::new(),
          previous_values_json: None,
          // The verify hop's header carries this route's stamp to `main`.
          seen_at: None,
        };

        if telemetry_queue.send(message).await.is_err() {
          console_error!("Failed to enqueue telemetry for pigeon {pigeon_id}");
          // The object already advanced its stamp, so the mirror write must not be dropped too.
          let failed = Response::error("Internal Server Error", 500).unwrap();
          set_seen(failed.headers(), seen.as_deref());
          return failed.with_cors(&cors);
        }

        let accepted = Response::ok("{}").unwrap().with_status(202);
        set_seen(accepted.headers(), seen.as_deref());
        accepted.with_cors(&cors)
      },
    )
    .post_async("/device/pigeons/:pigeon_id/logs", |req, ctx| async move {
      let cors = build_cors(&ctx.env, &req);

      // Ahead of every step that costs anything: an address already over
      // its failed-auth budget is refused without a Durable Object round
      // trip, which is the cost this limiter exists to bound.
      let auth_guard = DeviceAuthGuard::new(&ctx.env, &req);
      if let Some(limited) = auth_guard.blocked_response(&cors) {
        return limited;
      }

      get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);

      // Same device-auth model as the other /device/pigeons/:id/* routes —
      // no X-User-Id here, the DO verifies the bearer token itself. Body is
      // a raw binary dictionary-log chunk, not JSON — proxy_binary_to_pigeon_do
      // forwards it byte-for-byte instead of through proxy_to_pigeon_do's
      // text()-based forwarding, which would corrupt non-UTF-8 bytes.
      let do_response = proxy_binary_to_pigeon_do(req, &obj_id, "/device/logs").await?;
      if do_response.status_code() >= 400 {
        if do_response.status_code() == 401 {
          auth_guard.note_failure(&ctx.env).await;
        }
        return do_response.with_cors(&cors);
      }

      // An accepted log chunk is one billable device message, same as a
      // telemetry report. No queue leg on this path either, so it's
      // tallied here, only after the DO has verified the token and stored
      // the chunk; best-effort inside, so a failed tally undercounts
      // rather than failing the upload.
      count_billable_messages(&ctx.env, &pigeon_id, 1).await;

      do_response.with_cors(&cors)
    })
    .get_async(
      "/device/pigeons/:pigeon_id/firmware",
      |req, ctx| async move {
        let cors = build_cors(&ctx.env, &req);

        // Ahead of every step that costs anything: an address already over
        // its failed-auth budget is refused without a Durable Object round
        // trip, which is the cost this limiter exists to bound.
        let auth_guard = DeviceAuthGuard::new(&ctx.env, &req);
        if let Some(limited) = auth_guard.blocked_response(&cors) {
          return limited;
        }

        get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);

        // One Range request per chunk, and each one costs a DO round trip
        // to resolve the target plus an R2 read. Sized in wrangler.toml
        // above the fastest cadence the device library's own chunking can
        // produce, because a false 429 here is expensive: the device
        // aborts the whole transfer on its first chunk error, and gives up
        // on a version entirely after three aborts.
        if let Some(limited) =
          device_surface_limit(&ctx.env, &DEVICE_FIRMWARE_LIMITER, &pigeon_id, &cors).await
        {
          return limited;
        }

        // Extracted before proxy_to_pigeon_do consumes `req` below.
        let range = req
          .headers()
          .get("Range")
          .ok()
          .flatten()
          .and_then(|h| parse_range_header(&h));

        // Same device-auth model as the other /device/pigeons/:id/* routes —
        // no X-User-Id here. The DO verifies the bearer token itself and, on
        // success, hands back this pigeon's currently-assigned firmware
        // target (from its own shadow's target_config.firmware) in this one
        // round trip, so a second DO call isn't needed just to resolve which
        // R2 object to stream.
        let do_response = proxy_to_pigeon_do(req, "", None, &obj_id, "/device/firmware/target").await?;
        if do_response.status_code() >= 400 {
          if do_response.status_code() == 401 {
            auth_guard.note_failure(&ctx.env).await;
          }
          return do_response.with_cors(&cors);
        }

        let seen = seen_of(&do_response);
        // The object already advanced its stamp, so a refusal of our own still carries it.
        let refuse = |message: &str, status: u16| {
          let response = Response::error(message, status).unwrap();
          set_seen(response.headers(), seen.as_deref());
          response.with_cors(&cors)
        };
        let target = parse_do_response::<FirmwareTarget>(do_response).await?;

        let Ok(bucket) = ctx.env.bucket("FIRMWARE_BUCKET") else {
          console_error!("Failed to bind FIRMWARE_BUCKET");
          return refuse("Internal Server Error", 500);
        };

        let object_key = crate::helpers::firmware_object_key(&target.sha256);
        let mut get_builder = bucket.get(&object_key);
        if let Some(r) = range.clone() {
          get_builder = get_builder.range(r);
        }

        let Ok(Some(object)) = get_builder.execute().await else {
          console_error!("Firmware object missing from R2: {object_key}");
          return refuse("Not Found: Firmware object missing from storage", 404);
        };

        // Read on the same get: an image built for another pigeon carries its identity, so it
        // is refused whatever this pigeon's target says. The object's canonical id, never the
        // path's spelling of it, is what a binding names.
        let pigeon_key = obj_id.to_string();
        if !crate::helpers::serves(object.custom_metadata().ok().as_ref(), &pigeon_key) {
          console_error!("Firmware REFUSED: {object_key} is not bound to pigeon {pigeon_key}");
          let (status, message) = crate::helpers::NOT_SERVED;
          return refuse(message, status);
        }

        let Some(body) = object.body() else {
          console_error!("R2 object body unexpectedly absent for {object_key}");
          return refuse("Internal Server Error", 500);
        };

        let Ok(response_body) = body.response_body() else {
          console_error!("Failed to build streamed response body for {object_key}");
          return refuse("Internal Server Error", 500);
        };

        // target.size is the total from the pigeon's own shadow — treated as
        // authoritative for Content-Range/Content-Length rather than R2's own
        // Object::size()/Object::range() (ambiguous for a ranged fetch; see
        // resolve_serve_range's doc comment).
        let total = target.size.max(0) as u64;
        let headers = Headers::new();
        let mut ok = headers.set("Accept-Ranges", "bytes").is_ok();
        ok &= headers
          .set("Content-Type", "application/octet-stream")
          .is_ok();
        ok &= headers.set("ETag", &object.http_etag()).is_ok();
        ok &= headers.set("X-Firmware-Sha256", &target.sha256).is_ok();
        ok &= headers.set("X-Firmware-Version", &target.version).is_ok();
        ok &= headers.set("X-Firmware-Size", &total.to_string()).is_ok();
        set_seen(&headers, seen.as_deref());

        let status = match range {
          Some(r) => {
            let (start, end) = resolve_serve_range(&r, total);
            ok &= headers
              .set("Content-Length", &(end + 1 - start).to_string())
              .is_ok();
            ok &= headers
              .set("Content-Range", &format!("bytes {start}-{end}/{total}"))
              .is_ok();
            206
          }
          None => {
            ok &= headers.set("Content-Length", &total.to_string()).is_ok();
            200
          }
        };

        if !ok {
          console_error!("Failed to set one or more firmware response headers");
          return refuse("Internal Server Error", 500);
        }

        let Ok(builder) = ResponseBuilder::new()
          .with_status(status)
          .with_headers(headers)
          .with_cors(&cors)
        else {
          return refuse("Internal Server Error", 500);
        };

        Ok(builder.body(response_body))
      },
    )
    .get_async("/pigeons/:pigeon_id/logs", |req, ctx| async move {
      let cors = build_cors(&ctx.env, &req);
      let Ok(principal) = require_principal(&req, &ctx.env).await else {
        return Response::error("Unauthorized", 401)
          .unwrap()
          .with_cors(&cors);
      };
      get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);
      proxy_to_pigeon_do(req, &principal.user_id, principal.org_roles_header(), &obj_id, "/logs/get")
        .await?
        .with_cors(&cors)
    })
    // Service-internal PSK resolution for the protocol terminators: the
    // CoAP one (`loft`) and the MQTT broker (`pigeonhole`), each in its
    // own repo. Two names, one handler -- `device-psk` is what a
    // terminator that is not CoAP asks for, and the older `coap-psk` name
    // stays because loft is deployed against it and moves over on its own
    // schedule.
    .get_async("/internal/device-psk/:pigeon_id", |req, ctx| async move {
      internal_psk_lookup(req, ctx).await
    })
    .get_async("/internal/coap-psk/:pigeon_id", |req, ctx| async move {
      internal_psk_lookup(req, ctx).await
    })
    // Kratos's after-registration and after-settings web hooks land here.
    // Service-internal like the PSK routes above, and secret-gated the
    // same way; unlike them it writes rather than reads.
    .post_async("/internal/consent", |req, ctx| async move {
      internal_consent_record(req, ctx).await
    })
    .post_async("/internal/signup", |req, ctx| async move {
      internal_signup_record(req, ctx).await
    })
    // Verizon ThingSpace's NiddService callback: NIDD uplinks, delivery reports and line
    // results. Gated by source address, callback password and account, never a session.
    .post_async("/internal/thingspace/nidd", |req, ctx| async move {
      nidd_callback(req, ctx).await
    })
    .get_async("/flocks", |req, ctx: RouteContext<()>| async move {
      let cors = build_cors(&ctx.env, &req);
      let Ok(auth) = require_auth_session(&req, &ctx.env).await else {
        return Response::error("Unauthorized", 401)
          .unwrap()
          .with_cors(&cors);
      };

      get_db!(ctx.env, client, &cors);

      let user_flocks = get_user_flocks(&client, &auth.user_id).await?;

      // Best-effort backfill of `owner_email` (alerts recipient) for flocks
      // created before that column was populated on create -- never fails
      // this request, same fire-and-log convention as every PG-sync side
      // effect in this codebase.
      if let Some(email) = &auth.email
        && let Err(e) = backfill_owner_email(&client, &auth.user_id, email).await
      {
        console_error!("owner_email backfill failed for user {}: {e}", auth.user_id);
      }

      Response::from_json(&user_flocks)?.with_cors(&cors)
    })
    .post_async("/flocks", |mut req, ctx| async move {
      let cors = build_cors(&ctx.env, &req);
      let Ok(auth) = require_auth_session(&req, &ctx.env).await else {
        return Response::error("Unauthorized", 401)
          .unwrap()
          .with_cors(&cors);
      };

      let Ok(payload) = req.json::<FlockCreateRequest>().await else {
        return Response::error("Invalid JSON payload", 400)
          .unwrap()
          .with_cors(&cors);
      };

      if payload.name.trim().is_empty() {
        return Response::error("Flock name cannot be empty", 400)
          .unwrap()
          .with_cors(&cors);
      }

      if holds_nul(&payload) {
        return Response::error(NUL_REFUSED, 400)
          .unwrap()
          .with_cors(&cors);
      }

      get_db!(ctx.env, client, &cors);

      let flock = create_user_flock(
        &client,
        &auth.user_id,
        &payload.name,
        auth.email.as_deref(),
      )
      .await?;

      let headers = Headers::new();
      if headers
        .set("Location", &format!("/flocks/{}", flock.id))
        .is_err()
      {
        console_error!("Failed to set Location header for flock {}", flock.id);
      }

      Response::from_json(&flock)?
        .with_status(201)
        .with_headers(headers)
        .with_cors(&cors)
    })
    .delete_async("/flocks/:flock_id", |req, ctx: RouteContext<()>| async move {
      let cors = build_cors(&ctx.env, &req);
      let Ok(principal) = require_principal(&req, &ctx.env).await else {
        return Response::error("Unauthorized", 401)
          .unwrap()
          .with_cors(&cors);
      };

      let Some(flock_id_str) = ctx.param("flock_id").cloned() else {
        return Response::error("Flock ID cannot be empty or invalid", 400)
          .unwrap()
          .with_cors(&cors);
      };
      let Ok(flock_id) = uuid::Uuid::parse_str(&flock_id_str) else {
        return Response::error("Flock ID cannot be empty or invalid", 400)
          .unwrap()
          .with_cors(&cors);
      };

      get_db!(ctx.env, client, &cors);

      let Ok(access) = crate::helpers::authorize_flock(
        &client,
        &flock_id_str,
        &principal,
        crate::helpers::FlockAction::Manage,
      )
      .await
      else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };
      if access.is_none() {
        return Response::error("Forbidden: You do not have access to this flock", 403)
          .unwrap()
          .with_cors(&cors);
      }

      // The flock's rules cascade with it; its script is deleted after the commit, and the
      // daily sweep deletes it if that fails.
      let rules_script = match rules_namespace(&ctx.env) {
        Ok(ns) => matches!(bundle_uploaded(&client, flock_id).await, Ok(true)).then_some(ns),
        Err(_) => None,
      };

      let Ok(outcome) = delete_flock_if_empty(&client, &flock_id).await else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };
      if let Err(message) = outcome {
        return Response::error(message, 409).unwrap().with_cors(&cors);
      }
      if let Some(ns) = rules_script {
        delete_flock_script(&ctx.env, &ns, flock_id).await;
      }

      Response::empty()?.with_cors(&cors)
    })
    .post_async("/pigeons/batch", |mut req, ctx| async move {
      let cors = build_cors(&ctx.env, &req);
      let Ok(principal) = require_principal(&req, &ctx.env).await else {
        return Response::error("Unauthorized", 401)
          .unwrap()
          .with_cors(&cors);
      };

      let Ok(pigeon_ids) = req.json::<Vec<String>>().await else {
        return Response::error("Pigeon IDs cannot be empty or invalid", 400)
          .unwrap()
          .with_cors(&cors);
      };

      if pigeon_ids.len() > 48 {
        return Response::error("Batch size exceeds subrequest limits", 400)
          .unwrap()
          .with_cors(&cors);
      }

      let Ok(pigeon_namespace) = ctx.durable_object("PIGEONS") else {
        return Response::error("Failed to bind to PIGEONS namespace", 500)
          .unwrap()
          .with_cors(&cors);
      };

      // An id the caller cannot reach is simply absent from the response (docs/api.md) -- the
      // client renders the difference as unavailable, so the reason only ever exists in the log.
      let holders = load_pigeon_holders(&ctx.env, &pigeon_ids).await;
      let responses = fan_out_to_pigeons(
        &pigeon_namespace,
        pigeon_ids,
        &principal,
        &holders,
        "/pigeon/get",
      )
      .await;
      let mut pigeons: Vec<Pigeon> = Vec::with_capacity(responses.len());

      for (id, mut resp) in responses {
        match resp.json::<Pigeon>().await {
          Ok(pigeon) => pigeons.push(pigeon),
          Err(e) => console_error!("Batch: unparsable DO response for {id}: {e}"),
        }
      }

      Response::from_json(&pigeons)?.with_cors(&cors)
    })
    .post_async("/pigeons/batch/telemetry", |mut req, ctx| async move {
      let cors = build_cors(&ctx.env, &req);
      let Ok(principal) = require_principal(&req, &ctx.env).await else {
        return Response::error("Unauthorized", 401)
          .unwrap()
          .with_cors(&cors);
      };
      let Ok(request) = req.json::<PigeonTelemetryBatchRequest>().await else {
        return Response::error("Bad Request: Invalid JSON", 400)
          .unwrap()
          .with_cors(&cors);
      };
      if request.ids.len() > MAX_TELEMETRY_BATCH_PIGEONS {
        return Response::error("Batch size exceeds subrequest limits", 400)
          .unwrap()
          .with_cors(&cors);
      }
      if request.keys.len() > capsules::MAX_TELEMETRY_KEYS {
        return Response::error("Bad Request: too many keys", 400)
          .unwrap()
          .with_cors(&cors);
      }
      if request
        .keys
        .iter()
        .any(|k| k.len() > capsules::MAX_TELEMETRY_KEY_BYTES)
      {
        return Response::error("Bad Request: a telemetry key is at most 128 bytes", 400)
          .unwrap()
          .with_cors(&cors);
      }
      if holds_nul(&request.keys) {
        return Response::error(NUL_REFUSED, 400)
          .unwrap()
          .with_cors(&cors);
      }
      let Ok(pigeon_namespace) = ctx.durable_object("PIGEONS") else {
        return Response::error("Failed to bind to PIGEONS namespace", 500)
          .unwrap()
          .with_cors(&cors);
      };

      let holders = load_pigeon_holders(&ctx.env, &request.ids).await;
      let responses = fan_out_to_pigeons(
        &pigeon_namespace,
        request.ids,
        &principal,
        &holders,
        "/pigeon/telemetry/get",
      )
      .await;
      let mut answer: Vec<PigeonLatestTelemetry> = Vec::with_capacity(responses.len());
      for (pigeon_id, mut resp) in responses {
        match resp.json::<Vec<capsules::TelemetryLatest>>().await {
          Ok(mut telemetry) => {
            if !request.keys.is_empty() {
              telemetry.retain(|t| request.keys.contains(&t.key));
            }
            answer.push(PigeonLatestTelemetry {
              pigeon_id,
              telemetry,
            });
          }
          Err(e) => console_error!("Batch: unparsable DO telemetry for {pigeon_id}: {e}"),
        }
      }

      Response::from_json(&answer)?.with_cors(&cors)
    })
    .post_async("/flock/pigeons", |req, ctx| async move {
      let cors = build_cors(&ctx.env, &req);
      let Ok(principal) = require_principal(&req, &ctx.env).await else {
        return Response::error("Unauthorized", 401)
          .unwrap()
          .with_cors(&cors);
      };

      // Peek the payload for flock authorization without consuming the
      // original request's body (same clone pattern as POST
      // /pigeons/:id/alerts) -- the DO's own /create handler still parses
      // the original below.
      let Ok(mut peek_req) = req.clone() else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };
      let Ok(payload) = peek_req.json::<capsules::PigeonCreateRequest>().await else {
        return Response::error("Bad Request: Invalid JSON", 400)
          .unwrap()
          .with_cors(&cors);
      };

      get_db!(ctx.env, client, &cors);

      // Pigeon creation is gated on the TARGET FLOCK -- personal flock: its
      // owner only; org-owned flock: org owner/admin (plain members are
      // read/telemetry-level, see docs/api.md's matrix).
      let Ok(flock_row) = get_flock_with_pigeons(&client, &payload.flock_id).await else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };
      let Some((flock, _)) = flock_row else {
        return Response::error("Forbidden: You do not have access to this flock", 403)
          .unwrap()
          .with_cors(&cors);
      };
      let allowed = match flock.org_id {
        None => flock.user_id.to_string() == principal.user_id,
        Some(org) => principal.org_role(&org).is_some_and(|r| r.is_manager()),
      };
      if !allowed {
        return Response::error(
          "Forbidden: Only the flock owner (or an org owner/admin) can create pigeons here",
          403,
        )
        .unwrap()
        .with_cors(&cors);
      }

      // Every NIDD line rides JES's one ThingSpace account, so a Nidd pigeon needs NIDD
      // configured here and an allowlisted organization, both checked before the IMEI is read:
      // an account outside the list never learns from a 409 which IMEIs are taken.
      let nidd_imei = match &payload.connector {
        capsules::Connector::Nidd(requested) => {
          if configured_secret(&ctx.env, "THINGSPACE_ACCOUNT_NAME").is_none() {
            return Response::error("Forbidden: NIDD is not enabled in this environment", 403)
              .unwrap()
              .with_cors(&cors);
          }
          if !flock
            .org_id
            .is_some_and(|org| nidd_org_allowed(&ctx.env, &org))
          {
            return Response::error("Forbidden: NIDD is not enabled for this organization", 403)
              .unwrap()
              .with_cors(&cors);
          }
          if !capsules::imei_is_valid(&requested.imei) {
            return Response::error(
              "Bad Request: IMEI must be 15 digits ending in its check digit",
              400,
            )
            .unwrap()
            .with_cors(&cors);
          }
          Some(requested.imei.clone())
        }
        _ => None,
      };

      // Device-count entitlement, status-gated before plan inside
      // check_device_cap. A refusal blocks growth only -- existing devices
      // keep ingesting -- and the check fails open on lookup errors, so a
      // Postgres blip can't block provisioning.
      if let EntitlementCap::Refuse(message) = check_device_cap(&client, &payload.flock_id).await {
        return Response::error(message, 403).unwrap().with_cors(&cors);
      }

      if holds_nul(&payload) {
        return Response::error(NUL_REFUSED, 400)
          .unwrap()
          .with_cors(&cors);
      }

      let Ok(namespace) = ctx.durable_object("PIGEONS") else {
        return Response::error("Failed to bind to PIGEONS namespace", 500)
          .unwrap()
          .with_cors(&cors);
      };

      // A Nidd pigeon's object is named by its IMEI, so a callback carrying the IMEI reaches it
      // with no index, and a second create for the same IMEI lands in it and answers 409.
      let obj_id = match &nidd_imei {
        Some(imei) => namespace.id_from_name(&nidd_object_name(imei)),
        None => namespace.unique_id(),
      };
      let obj_id = match obj_id {
        Ok(obj_id) => obj_id,
        Err(e) => {
          console_error!("Failed to create DO ID: {e}");
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        }
      };

      let do_response = match proxy_to_pigeon_do(
        req,
        &principal.user_id,
        principal.org_roles_header(),
        &obj_id,
        "/create",
      )
      .await
      {
        Ok(do_response) => do_response,
        // The create may have landed with its answer lost, or the answer lost may have been a
        // 409 for a pigeon that already held the IMEI, which this principal's undo could delete.
        // So nothing is undone: if it landed, a retry answers 409, and the id logged here is
        // deleted only once Postgres shows no row for it, since a row may be a live pigeon.
        Err(e) if nidd_imei.is_some() => {
          console_error!("Nidd create: dispatch failed for pigeon {obj_id}: {e}");
          return Response::error(
            "Service Unavailable: the pigeon's object did not answer; try again",
            503,
          )
          .unwrap()
          .with_cors(&cors);
        }
        Err(_) => {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        }
      };
      if do_response.status_code() >= 400 {
        return do_response.with_cors(&cors);
      }

      // From here on the Durable Object holds the pigeon, so a Nidd create that cannot finish
      // is undone rather than left over its id's leftovers.
      let Ok(pcr) = parse_do_response::<PigeonDetail>(do_response).await else {
        if nidd_imei.is_some() {
          return undo_nidd_create(&principal, &obj_id, &cors).await;
        }
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };

      // Org-owned flock: seed the org's own ACL row alongside the
      // creator's. The DO write is authoritative, not best-effort -- a
      // failed grant fails the request loudly (the pigeon exists with the
      // creator as owner; retry via POST /pigeons/:id/acl), except that a
      // Nidd create is undone.
      let org_acl = match flock.org_id {
        Some(org) => {
          let org_id_str = org.to_string();
          let Ok(grant_resp) = grant_org_acl_via_do(&obj_id, &org_id_str).await else {
            console_error!("Org ACL grant dispatch failed for pigeon {}", pcr.pigeon.id);
            if nidd_imei.is_some() {
              return undo_nidd_create(&principal, &obj_id, &cors).await;
            }
            return Response::error(
              "Internal Server Error: pigeon created but org access grant failed -- retry via POST /pigeons/:id/acl",
              500,
            )
            .unwrap()
            .with_cors(&cors);
          };
          if grant_resp.status_code() >= 400 {
            console_error!(
              "Org ACL grant failed ({}) for pigeon {}",
              grant_resp.status_code(),
              pcr.pigeon.id
            );
            if nidd_imei.is_some() {
              return undo_nidd_create(&principal, &obj_id, &cors).await;
            }
            return Response::error(
              "Internal Server Error: pigeon created but org access grant failed -- retry via POST /pigeons/:id/acl",
              500,
            )
            .unwrap()
            .with_cors(&cors);
          }
          Some(PigeonAcl {
            entity_id: org,
            role: "owner".to_string(),
          })
        }
        None => None,
      };

      let mut flock_layer = None;
      let mirrored = match get_db_client(&ctx.env).await {
        Ok(client) => match insert_pigeon_pg_db(client, &pcr).await {
          Ok(layer) => {
            flock_layer = layer;
            true
          }
          Err(e) => {
            console_error!("External DB Sync Error for pigeon {}: {e}", pcr.pigeon.id);
            false
          }
        },
        Err(err) => {
          console_error!("Sync skipped: Hyperdrive connection failed: {err}");
          false
        }
      };

      // A Nidd pigeon's mirror insert is also what clears an earlier pigeon's leftovers under
      // its reused id, so it is the one mirror that may not fail quietly: the create is undone
      // and the operator retries, and no pigeon answered 201 lives over leftovers it could read.
      if nidd_imei.is_some() {
        if !mirrored {
          return undo_nidd_create(&principal, &obj_id, &cors).await;
        }
        delete_log_dictionary(&ctx.env, &pcr.pigeon.id).await;
      }

      // Best-effort PG mirror of the org ACL row (the client from the
      // authz check above is still usable here) -- same fire-and-log
      // convention as every other PG sync.
      if let Some(acl) = &org_acl
        && let Err(e) = upsert_acl_pg_db(&client, &pcr.pigeon.id, acl).await
      {
        console_error!("External DB Sync Error for org ACL {}: {e}", pcr.pigeon.id);
      }

      // A pigeon created into a configured flock takes the flock's layer like any member, through
      // the queue. One whose mirror insert failed is missing from the flock's member list too,
      // and misses the layer the same way.
      if let Some(layer) = flock_layer
        && layer.version > 0
      {
        enqueue_one_apply(&ctx.env, &pcr.pigeon.id, &payload.flock_id, &layer).await;
      }

      let headers = Headers::new();
      if headers
        .set("Location", &format!("/pigeons/{}", pcr.pigeon.id))
        .is_err()
      {
        console_error!(
          "Failed to set Location header for pigeon {}",
          pcr.pigeon.id
        );
      }

      Response::from_json(&pcr)?
        .with_status(201)
        .with_headers(headers)
        .with_cors(&cors)
    })
    // --- Flock transfer ---
    // Moves a PERSONAL flock into an org the caller manages. The org ACL
    // row is propagated into every member pigeon's Durable Object FIRST
    // (authoritative, not best-effort -- any failure aborts before the
    // flock is marked org-owned; the DO grant is an idempotent upsert, so
    // a retry after a partial failure is safe), then flocks.org_id flips,
    // then the Postgres pigeon_acl mirror is synced best-effort per the
    // usual convention.
    .post_async(
      "/flocks/:flock_id/transfer",
      |mut req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };

        let Some(flock_id) = ctx
          .param("flock_id")
          .and_then(|s| uuid::Uuid::parse_str(s).ok())
        else {
          return Response::error("Flock ID cannot be empty or invalid", 400)
            .unwrap()
            .with_cors(&cors);
        };

        let Ok(payload) = req.json::<capsules::FlockTransferRequest>().await else {
          return Response::error("Bad Request: Invalid JSON payload", 400)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);

        let Ok(flock_row) = get_flock_with_pigeons(&client, &flock_id).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let Some((flock, pigeon_ids)) = flock_row else {
          return Response::error("Forbidden: You do not have access to this flock", 403)
            .unwrap()
            .with_cors(&cors);
        };

        if flock.org_id.is_some() {
          return Response::error("Conflict: flock is already owned by an organization", 409)
            .unwrap()
            .with_cors(&cors);
        }
        if flock.user_id.to_string() != principal.user_id {
          return Response::error("Forbidden: only the flock owner can transfer it", 403)
            .unwrap()
            .with_cors(&cors);
        }
        if !principal
          .org_role(&payload.org_id)
          .is_some_and(|r| r.is_manager())
        {
          return Response::error(
            "Forbidden: you must be an owner/admin of the target organization",
            403,
          )
          .unwrap()
          .with_cors(&cors);
        }

        let Ok(namespace) = ctx.durable_object("PIGEONS") else {
          return Response::error("Failed to bind to PIGEONS namespace", 500)
            .unwrap()
            .with_cors(&cors);
        };

        let org_id_str = payload.org_id.to_string();
        for pid in &pigeon_ids {
          let Ok(obj_id) = namespace.id_from_string(pid) else {
            console_error!("Transfer: malformed pigeon id {pid} in flock {flock_id}");
            return Response::error(
              "Internal Server Error: transfer aborted before completion -- retry is safe",
              500,
            )
            .unwrap()
            .with_cors(&cors);
          };
          let Ok(grant_resp) = grant_org_acl_via_do(&obj_id, &org_id_str).await else {
            console_error!("Transfer: org ACL grant dispatch failed for pigeon {pid}");
            return Response::error(
              "Internal Server Error: transfer aborted before completion -- retry is safe",
              500,
            )
            .unwrap()
            .with_cors(&cors);
          };
          if grant_resp.status_code() >= 400 {
            console_error!(
              "Transfer: org ACL grant failed ({}) for pigeon {pid}",
              grant_resp.status_code()
            );
            return Response::error(
              "Internal Server Error: transfer aborted before completion -- retry is safe",
              500,
            )
            .unwrap()
            .with_cors(&cors);
          }
        }

        let mut client = client;
        let Ok(marked) =
          crate::helpers::transfer_flock(&mut client, &flock_id, &payload.org_id).await
        else {
          return Response::error(
            "Internal Server Error: org access granted but flock not yet marked -- retry is safe",
            500,
          )
          .unwrap()
          .with_cors(&cors);
        };
        let Some(transferred) = marked else {
          return Response::error("Conflict: the flock was just transferred or deleted", 409)
            .unwrap()
            .with_cors(&cors);
        };

        // Best-effort PG mirror of the new org ACL rows.
        let org_acl = PigeonAcl {
          entity_id: payload.org_id,
          role: "owner".to_string(),
        };
        for pid in &pigeon_ids {
          if let Err(e) = upsert_acl_pg_db(&client, pid, &org_acl).await {
            console_error!("External DB Sync Error for org ACL {pid}: {e}");
          }
        }

        Response::from_json(&transferred)?.with_cors(&cors)
      },
    )
    // --- Flock config ---
    // One JSON object every member inherits, merged under each pigeon's own layer one top-level
    // key at a time (capsules::flock_config). The layer lives on the flocks row; each member's
    // object holds the copy it last took, delivered through the flock-config queue.
    .get_async(
      "/flocks/:flock_id/config",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(flock_id) = ctx
          .param("flock_id")
          .and_then(|s| uuid::Uuid::parse_str(s).ok())
        else {
          return Response::error("Flock ID cannot be empty or invalid", 400)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);

        let Ok(access) =
          authorize_flock(&client, &flock_id.to_string(), &principal, FlockAction::View).await
        else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        if access.is_none() {
          return Response::error("Forbidden: You do not have access to this flock", 403)
            .unwrap()
            .with_cors(&cors);
        }

        match read_flock_config(&client, &flock_id).await {
          Ok(Some(config)) => Response::from_json(&config)?.with_cors(&cors),
          Ok(None) => Response::error("Forbidden: You do not have access to this flock", 403)
            .unwrap()
            .with_cors(&cors),
          Err(_) => Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors),
        }
      },
    )
    .put_async(
      "/flocks/:flock_id/config",
      |mut req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(flock_id) = ctx
          .param("flock_id")
          .and_then(|s| uuid::Uuid::parse_str(s).ok())
        else {
          return Response::error("Flock ID cannot be empty or invalid", 400)
            .unwrap()
            .with_cors(&cors);
        };

        let Ok(body) = req.json::<FlockConfigUpdateRequest>().await else {
          return Response::error("Bad Request: Invalid JSON", 400)
            .unwrap()
            .with_cors(&cors);
        };
        let (layer, config_json) =
          match capsules::validate_flock_layer(&body.target_config, &body.adopt) {
            Ok(valid) => valid,
            Err(rejection) => {
              return Response::error(rejection.message(), rejection.status())
                .unwrap()
                .with_cors(&cors);
            }
          };
        let Ok(firmware_sha) = layer_firmware_sha(&layer) else {
          return Response::error("Bad Request: Malformed firmware target", 400)
            .unwrap()
            .with_cors(&cors);
        };

        // Checked before anything is written, so a missing binding never stores a layer that no
        // member will take.
        if ctx.env.queue(FLOCK_CONFIG_QUEUE).is_err() {
          console_error!("Flock config: the {FLOCK_CONFIG_QUEUE} binding is missing");
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        }

        get_db!(ctx.env, client, &cors);
        let mut client = client;

        let Ok(access) =
          authorize_flock(&client, &flock_id.to_string(), &principal, FlockAction::Manage).await
        else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        if access.is_none() {
          return Response::error("Forbidden: You do not manage this flock", 403)
            .unwrap()
            .with_cors(&cors);
        }

        if holds_nul(&body) {
          return Response::error(NUL_REFUSED, 400)
            .unwrap()
            .with_cors(&cors);
        }

        let layer_bytes = config_json.len();
        let written = match write_flock_config(
          &mut client,
          &flock_id,
          &config_json,
          body.config_version,
          firmware_sha.as_deref(),
          |members, image_board, image_bound| {
            check_flock_write(members, layer_bytes, image_board, image_bound)
          },
        )
        .await
        {
          Ok(Ok(Some(written))) => written,
          Ok(Ok(None)) => {
            return Response::error("Forbidden: You do not manage this flock", 403)
              .unwrap()
              .with_cors(&cors);
          }
          Ok(Err((status, message))) => {
            return Response::error(message, status).unwrap().with_cors(&cors);
          }
          Err(_) => {
            return Response::error("Internal Server Error", 500)
              .unwrap()
              .with_cors(&cors);
          }
        };

        let member_ids: Vec<String> = written.members.iter().map(|m| m.id.clone()).collect();
        let applies = apply_messages(
          &flock_id,
          written.config_version,
          &written.config_json,
          written.image_board.as_deref(),
          &body.adopt,
          &member_ids,
        );
        let queued = applies.len() as i64;
        let other_board = firmware_sha.is_some().then(|| {
          let image = written.image_board.as_deref();
          let fits = |board: Option<&str>| capsules::flock_firmware_fits(image, board);
          let others = written.members.iter().filter(|m| !fits(m.board.as_deref()));
          others.count() as i64
        });
        if let Err(e) = enqueue_flock_applies(&ctx.env, applies).await {
          let version = written.config_version;
          console_error!("Flock config {flock_id} v{version}: fan-out failed: {e}");
          return Response::error(
            "Service Unavailable: the flock config was saved but not sent to every pigeon; \
             save it again",
            503,
          )
          .unwrap()
          .with_cors(&cors);
        }

        let Ok(target_config) = JsonString::new(written.config_json) else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        Response::from_json(&capsules::FlockConfig {
          flock_id,
          target_config,
          config_version: written.config_version,
          members: queued,
          members_on_version: 0,
          queued: Some(queued),
          other_board,
        })?
        .with_cors(&cors)
      },
    )
    .get_async(
      "/pigeons/:pigeon_id",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);
        proxy_to_pigeon_do(req, &principal.user_id, principal.org_roles_header(), &obj_id, "/get")
          .await?
          .with_cors(&cors)
      },
    )
    .get_async(
      "/pigeons/:pigeon_id/detail",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);
        proxy_to_pigeon_do(req, &principal.user_id, principal.org_roles_header(), &obj_id, "/detail")
          .await?
          .with_cors(&cors)
      },
    )
    .put_async("/pigeons/:pigeon_id", |req, ctx| async move {
      let cors = build_cors(&ctx.env, &req);
      let Ok(principal) = require_principal(&req, &ctx.env).await else {
        return Response::error("Unauthorized", 401)
          .unwrap()
          .with_cors(&cors);
      };
      get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);

      let do_response = proxy_to_pigeon_do(req, &principal.user_id, principal.org_roles_header(), &obj_id, "/update").await?;
      if do_response.status_code() >= 400 {
        return do_response.with_cors(&cors);
      }

      let pigeon = parse_do_response::<Pigeon>(do_response).await?;

      match get_db_client(&ctx.env).await {
        Ok(client) => {
          if let Err(e) = update_pigeon_pg_db(&client, &pigeon, None).await {
            console_error!("External DB Sync Error for pigeon {}: {e}", pigeon.id);
          }
        }
        Err(err) => console_error!("Sync skipped: Hyperdrive connection failed: {err}"),
      }

      Response::from_json(&pigeon)?.with_cors(&cors)
    })
    .put_async("/pigeons/:pigeon_id/flock", |req, ctx| async move {
      let cors = build_cors(&ctx.env, &req);
      let Ok(principal) = require_principal(&req, &ctx.env).await else {
        return Response::error("Unauthorized", 401)
          .unwrap()
          .with_cors(&cors);
      };

      // Peek the destination out without consuming the body the DO's own
      // handler parses below (same clone pattern as POST /flock/pigeons).
      let Ok(mut peek_req) = req.clone() else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };
      let Ok(payload) = peek_req.json::<PigeonFlockUpdateRequest>().await else {
        return Response::error("Bad Request: Invalid JSON", 400)
          .unwrap()
          .with_cors(&cors);
      };

      get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);

      // The pigeon's own ACL gates the route before any of the destination
      // checks below, so a caller with no claim on this pigeon learns
      // nothing about which flock it is in.
      let Ok(probe_req) = req.clone() else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };
      let Ok(authorized) = check_pigeon_authz(
        probe_req,
        &principal.user_id,
        principal.org_roles_header(),
        &obj_id,
        &pigeon_id,
      )
      .await
      else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };
      if let Err(denied) = authorized {
        return denied.with_cors(&cors);
      }

      get_db!(ctx.env, client, &cors);

      // The destination flock is only known here, so it is gated before
      // anything is written.
      let Ok(access) = crate::helpers::authorize_flock(
        &client,
        &payload.flock_id.to_string(),
        &principal,
        crate::helpers::FlockAction::Manage,
      )
      .await
      else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };
      if access.is_none() {
        return Response::error("Forbidden: You do not manage the destination flock", 403)
          .unwrap()
          .with_cors(&cors);
      }

      let Ok(shares_owner) = pigeon_move_shares_owner(&client, &pigeon_id, &payload.flock_id).await
      else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };
      match shares_owner {
        None => {
          return Response::error("Not Found: unknown pigeon or destination flock", 404)
            .unwrap()
            .with_cors(&cors);
        }
        Some(false) => {
          return Response::error(
            "Conflict: a pigeon can only move between flocks with the same owner",
            409,
          )
          .unwrap()
          .with_cors(&cors);
        }
        Some(true) => {}
      }

      // The destination's layer goes in with the move, so the device sees one new version. A
      // stale cached read here is caught after the mirror below.
      let Ok(Some(layer)) = read_flock_layer(&client, &payload.flock_id).await else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };
      let apply = FlockConfigApply {
        pigeon_id: pigeon_id.clone(),
        flock_id: payload.flock_id.to_string(),
        flock_version: layer.version,
        config_json: layer.config_json,
        firmware_board: layer.firmware_board,
        adopt_json: None,
      };
      let Ok(move_req) = internal_json_request(Method::Put, &apply) else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };

      let do_response = proxy_to_pigeon_do(
        move_req,
        &principal.user_id,
        principal.org_roles_header(),
        &obj_id,
        "/flock/update",
      )
      .await?;
      if do_response.status_code() >= 400 {
        return do_response.with_cors(&cors);
      }

      let moved = parse_do_response::<FlockMoveAnswer>(do_response).await?;

      if let Err(e) = update_pigeon_pg_db(&client, &moved.pigeon, None).await {
        console_error!("External DB Sync Error for pigeon {}: {e}", moved.pigeon.id);
      }

      // A production sign moves without a layer, so it has no layer to mirror or catch up on.
      if is_field_pigeon(&moved.pigeon.id) {
        return Response::from_json(&moved.pigeon)?.with_cors(&cors);
      }

      // After the flock_id mirror: a flock write either listed this pigeon or committed a version
      // this statement sees, so a newer one than the move installed is applied now.
      match mirror_flock_apply_pg_db(
        &client,
        &moved.pigeon.id,
        &payload.flock_id,
        &moved.shadow.shadow,
        moved.shadow.flock_version,
      )
      .await
      {
        Ok(Some(layer)) if layer.version > moved.shadow.flock_version => {
          enqueue_one_apply(&ctx.env, &moved.pigeon.id, &payload.flock_id, &layer).await;
        }
        Ok(_) => {}
        Err(e) => console_error!("External DB Sync Error for shadow {}: {e}", moved.pigeon.id),
      }

      Response::from_json(&moved.pigeon)?.with_cors(&cors)
    })
    .put_async("/pigeons/:pigeon_id/suspension", |req, ctx| async move {
      let cors = build_cors(&ctx.env, &req);
      let Ok(principal) = require_principal(&req, &ctx.env).await else {
        return Response::error("Unauthorized", 401)
          .unwrap()
          .with_cors(&cors);
      };

      // Peek the direction without consuming the body the DO's own handler
      // parses below.
      let Ok(mut peek_req) = req.clone() else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };
      let Ok(payload) = peek_req.json::<PigeonSuspensionRequest>().await else {
        return Response::error("Bad Request: Invalid JSON", 400)
          .unwrap()
          .with_cors(&cors);
      };

      get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);
      get_db!(ctx.env, client, &cors);

      // The dashboard reads the DO's row and the alert evaluator reads the
      // Postgres copy, so the order of the two writes decides how a
      // half-applied toggle fails. Each direction is ordered so the only
      // reachable split is a DO row that says suspended while Postgres
      // still evaluates: a hold the dashboard shows and alert mail
      // contradicts, which is what prompts the retry that converges it.
      // A resume therefore clears Postgres first, behind the DO's access
      // check since the ACL lives only there; a suspend stamps the DO
      // first and mirrors after.
      if !payload.suspended {
        let Ok(probe_req) = req.clone() else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let access = match check_pigeon_authz(
          probe_req,
          &principal.user_id,
          principal.org_roles_header(),
          &obj_id,
          &pigeon_id,
        )
        .await?
        {
          Ok(access) => access,
          Err(resp) => return resp.with_cors(&cors),
        };
        if !access.may_change() {
          return Response::error("Forbidden: You can only view this Pigeon", 403)
            .unwrap()
            .with_cors(&cors);
        }
        if let Err(e) = update_pigeon_suspension_pg_db(&client, &pigeon_id, None).await {
          console_error!("Alert hold not released for pigeon {pigeon_id}: {e}");
          return Response::error("Alert hold not released; resume again", 500)
            .unwrap()
            .with_cors(&cors);
        }
      }

      let do_response = proxy_to_pigeon_do(
        req,
        &principal.user_id,
        principal.org_roles_header(),
        &obj_id,
        "/suspension",
      )
      .await?;
      if do_response.status_code() >= 400 {
        return do_response.with_cors(&cors);
      }

      let pigeon = parse_do_response::<Pigeon>(do_response).await?;

      // The mirror lands before the state reset, so a failure between the
      // two leaves a still-firing row (a no-op on its next evaluation)
      // rather than a re-armed one.
      if payload.suspended {
        if let Err(e) =
          update_pigeon_suspension_pg_db(&client, &pigeon.id, pigeon.suspended_at).await
        {
          console_error!("Alert hold not applied for pigeon {}: {e}", pigeon.id);
          return Response::error(SUSPEND_UNAPPLIED, 500)
            .unwrap()
            .with_cors(&cors);
        }
        if let Err(e) = reset_pigeon_alert_state(&client, &pigeon.id).await {
          console_error!("Alert state reset failed for suspended pigeon {}: {e}", pigeon.id);
          return Response::error(SUSPEND_UNAPPLIED, 500)
            .unwrap()
            .with_cors(&cors);
        }
      }

      Response::from_json(&pigeon)?.with_cors(&cors)
    })
    .delete_async(
      "/pigeons/:pigeon_id",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);

        let do_response = proxy_to_pigeon_do(req, &principal.user_id, principal.org_roles_header(), &obj_id, "/delete").await?;
        if do_response.status_code() >= 400 {
          return do_response.with_cors(&cors);
        }

        match get_db_client(&ctx.env).await {
          Ok(client) => {
            if let Err(e) = delete_pigeon_pg_db(client, &pigeon_id).await {
              console_error!("External DB Sync Error for pigeon {}: {e}", pigeon_id);
            }
          }
          Err(err) => console_error!("Sync skipped: Hyperdrive connection failed: {err}"),
        }

        // Best-effort, like the PG sync above. A Nidd pigeon's id comes back when its IMEI is
        // created again, so a leftover is not unreachable by the ACL alone: the dictionary
        // route's created_at check is what keeps it from the next pigeon.
        delete_log_dictionary(&ctx.env, &pigeon_id).await;

        Response::empty()?.with_cors(&cors)
      },
    )
    // --- Shadow Routes ---
    .get_async("/pigeons/:pigeon_id/shadow", |req, ctx| async move {
      let cors = build_cors(&ctx.env, &req);
      let Ok(principal) = require_principal(&req, &ctx.env).await else {
        return Response::error("Unauthorized", 401)
          .unwrap()
          .with_cors(&cors);
      };
      get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);
      proxy_to_pigeon_do(req, &principal.user_id, principal.org_roles_header(), &obj_id, "/shadow/get")
        .await?
        .with_cors(&cors)
    })
    .put_async("/pigeons/:pigeon_id/shadow", |req, ctx| async move {
      let cors = build_cors(&ctx.env, &req);
      let Ok(principal) = require_principal(&req, &ctx.env).await else {
        return Response::error("Unauthorized", 401)
          .unwrap()
          .with_cors(&cors);
      };
      get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);

      let do_response = proxy_to_pigeon_do(req, &principal.user_id, principal.org_roles_header(), &obj_id, "/shadow/update").await?;
      if do_response.status_code() >= 400 {
        return do_response.with_cors(&cors);
      }

      let shadow = parse_do_response::<PigeonShadowView>(do_response).await?;

      match get_db_client(&ctx.env).await {
        Ok(client) => {
          if let Err(e) = update_shadow_pg_db(client, &pigeon_id, &shadow.shadow).await {
            console_error!("External DB Sync Error for shadow {}: {e}", pigeon_id);
          }
        }
        Err(err) => console_error!("Sync skipped: Hyperdrive connection failed: {err}"),
      }

      Response::from_json(&shadow)?.with_cors(&cors)
    })
    .get_async(
      "/flocks/:flock_id/shadow/versions",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(flock_id) = ctx.param("flock_id").cloned() else {
          return Response::error("Flock ID cannot be empty or invalid", 400)
            .unwrap()
            .with_cors(&cors);
        };
        if uuid::Uuid::parse_str(&flock_id).is_err() {
          return Response::error("Flock ID cannot be empty or invalid", 400)
            .unwrap()
            .with_cors(&cors);
        }
        let Ok(url) = req.url() else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let raw_keys = url
          .query_pairs()
          .find(|(name, _)| name == "keys")
          .map(|(_, value)| value.into_owned());
        let Some(keys) = shadow_key_list(raw_keys.as_deref()) else {
          return Response::error(
            "Bad Request: keys is a comma list of at most 8 config keys",
            400,
          )
          .unwrap()
          .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);
        let Ok(access) = crate::helpers::authorize_flock(
          &client,
          &flock_id,
          &principal,
          crate::helpers::FlockAction::View,
        )
        .await
        else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(access) = access else {
          return Response::error("Forbidden: You do not have access to this flock", 403)
            .unwrap()
            .with_cors(&cors);
        };

        if holds_nul(&keys) {
          return Response::error(NUL_REFUSED, 400)
            .unwrap()
            .with_cors(&cors);
        }

        let Ok(versions) = flock_shadow_versions(&client, &access, &keys).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        Response::from_json(&versions)?.with_cors(&cors)
      },
    )
    // --- ACL Routes ---
    .get_async("/pigeons/:pigeon_id/acl", |req, ctx| async move {
      let cors = build_cors(&ctx.env, &req);
      let Ok(principal) = require_principal(&req, &ctx.env).await else {
        return Response::error("Unauthorized", 401)
          .unwrap()
          .with_cors(&cors);
      };
      get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);
      proxy_to_pigeon_do(req, &principal.user_id, principal.org_roles_header(), &obj_id, "/acl/list")
        .await?
        .with_cors(&cors)
    })
    .post_async("/pigeons/:pigeon_id/acl", |req, ctx| async move {
      let cors = build_cors(&ctx.env, &req);
      let Ok(principal) = require_principal(&req, &ctx.env).await else {
        return Response::error("Unauthorized", 401)
          .unwrap()
          .with_cors(&cors);
      };
      get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);

      let do_response = proxy_to_pigeon_do(req, &principal.user_id, principal.org_roles_header(), &obj_id, "/acl/update").await?;
      if do_response.status_code() >= 400 {
        return do_response.with_cors(&cors);
      }

      let acl = parse_do_response::<PigeonAcl>(do_response).await?;

      match get_db_client(&ctx.env).await {
        Ok(client) => {
          if let Err(e) = upsert_acl_pg_db(&client, &pigeon_id, &acl).await {
            console_error!("External DB Sync Error for ACL {}: {e}", pigeon_id);
          }
        }
        Err(err) => console_error!("Sync skipped: Hyperdrive connection failed: {err}"),
      }

      Response::from_json(&acl)?.with_cors(&cors)
    })
    // --- Telemetry Routes ---
    .get_async("/pigeons/:pigeon_id/telemetry", |req, ctx| async move {
      let cors = build_cors(&ctx.env, &req);
      let Ok(principal) = require_principal(&req, &ctx.env).await else {
        return Response::error("Unauthorized", 401)
          .unwrap()
          .with_cors(&cors);
      };
      get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);
      proxy_to_pigeon_do(req, &principal.user_id, principal.org_roles_header(), &obj_id, "/telemetry/get")
        .await?
        .with_cors(&cors)
    })
    .put_async(
      "/pigeons/:pigeon_id/telemetry-endpoint",
      |req, ctx| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);

        let do_response =
          proxy_to_pigeon_do(req, &principal.user_id, principal.org_roles_header(), &obj_id, "/telemetry-endpoint/update").await?;
        if do_response.status_code() >= 400 {
          return do_response.with_cors(&cors);
        }

        let endpoint = parse_do_response::<Option<TelemetryEndpoint>>(do_response).await?;

        match get_db_client(&ctx.env).await {
          Ok(client) => {
            if let Err(e) =
              update_telemetry_endpoint_pg_db(client, &pigeon_id, endpoint.as_ref()).await
            {
              console_error!(
                "External DB Sync Error for telemetry endpoint {}: {e}",
                pigeon_id
              );
            }
          }
          Err(err) => console_error!("Sync skipped: Hyperdrive connection failed: {err}"),
        }

        Response::from_json(&endpoint)?.with_cors(&cors)
      },
    )
    // --- Shell Route ---
    // v1: request/response diagnostic shell over the device WebSocket
    // channel, not a new persistent connection of its own. See
    // objects/pigeons.rs::execute_shell_command for relay/timeout/owner-gate
    // details.
    .post_async("/pigeons/:pigeon_id/shell", |req, ctx| async move {
      let cors = build_cors(&ctx.env, &req);
      let Ok(principal) = require_principal(&req, &ctx.env).await else {
        return Response::error("Unauthorized", 401)
          .unwrap()
          .with_cors(&cors);
      };
      get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);

      // No Postgres sync afterward -- unlike shadow/ACL/telemetry-endpoint
      // writes, a shell command's result isn't persisted state, just a
      // one-shot response the DO relays back from the device. The DO's own
      // handler already enforces owner-only auth, the "device not
      // connected"/"already in flight" 409s, and the timeout -> 504; this
      // route just forwards its response (success or error) unchanged.
      proxy_to_pigeon_do(req, &principal.user_id, principal.org_roles_header(), &obj_id, "/shell/execute")
        .await?
        .with_cors(&cors)
    })
    .get_async(
      "/pigeons/:pigeon_id/telemetry/history",
      |req, ctx| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };

        // Extracted before the ACL-probe proxy call below consumes `req`.
        let Ok(query) = req.query::<TelemetryHistoryQuery>() else {
          return Response::error("Bad Request: Invalid query parameters", 400)
            .unwrap()
            .with_cors(&cors);
        };

        get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);

        // Authorization lives in the DO's pigeon_acl table, but the data
        // itself is in Postgres/Greptime -- check the DO first via the ACL
        // probe. `check_pigeon_authz` returns a `PigeonAccess` proof on
        // success, which is what makes `query_telemetry_history_for_pigeon`
        // below callable at all (its signature requires the proof, not a
        // bare pigeon_id).
        let authz_result =
          check_pigeon_authz(req, &principal.user_id, principal.org_roles_header(), &obj_id, &pigeon_id).await?;
        let access = match authz_result {
          Ok(access) => access,
          Err(resp) => return resp.with_cors(&cors),
        };

        let keys = query.key_list();
        if holds_nul(&keys) {
          return Response::error(NUL_REFUSED, 400)
            .unwrap()
            .with_cors(&cors);
        }

        // `raw=true` serves the flat/truncating shape, Greptime-first
        // fallback and all -- see TelemetryHistoryQuery::raw's doc comment
        // for who still needs it. The default bucketed path below skips
        // Greptime entirely: it's unconfigured everywhere but dev (see
        // CLAUDE.md's Postgres-consolidation note), and bucketing it too
        // would mean a second, parallel implementation over Greptime's own
        // SQL dialect for a store this platform no longer writes to outside
        // local dev.
        if query.raw {
          // Greptime-first, PG-fallback-on-error -- see helpers/greptime.rs
          // for the full reasoning. `greptime_origin` returning `None`
          // (unconfigured for this env) skips straight to the PG path
          // below.
          if crate::helpers::greptime_origin(&ctx.env).is_some() {
            match crate::helpers::query_greptime_history_for_pigeon(
              &ctx.env,
              &pigeon_id,
              keys.as_deref(),
              query.since,
              query.until,
            )
            .await
            {
              Ok(page) => return telemetry_history_response(page)?.with_cors(&cors),
              Err(e) => console_error!(
                "Greptime history query failed for pigeon {pigeon_id}, falling back to PG: {e}"
              ),
            }
          }

          get_db!(ctx.env, client, &cors);

          let Ok(page) = query_telemetry_history_for_pigeon(
            &client,
            &access,
            keys.as_deref(),
            query.since,
            query.until,
          )
          .await
          else {
            return Response::error("Internal Server Error", 500)
              .unwrap()
              .with_cors(&cors);
          };

          return telemetry_history_response(page)?.with_cors(&cors);
        }

        get_db!(ctx.env, client, &cors);

        let Ok(buckets) = query_telemetry_history_buckets_for_pigeon(
          &client,
          &access,
          keys.as_deref(),
          query.since,
          query.until,
        )
        .await
        else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        telemetry_history_bucket_response(buckets)?.with_cors(&cors)
      },
    )
    .get_async(
      "/flocks/:flock_id/telemetry/history",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };

        let Some(flock_id) = ctx.param("flock_id").cloned() else {
          return Response::error("Flock ID cannot be empty or invalid", 400)
            .unwrap()
            .with_cors(&cors);
        };

        let Ok(query) = req.query::<TelemetryHistoryQuery>() else {
          return Response::error("Bad Request: Invalid query parameters", 400)
            .unwrap()
            .with_cors(&cors);
        };

        // Flocks have no per-entity ACL table (unlike pigeons) --
        // authorization goes through `authorize_flock` (helpers/orgs.rs),
        // which returns the FlockAccess proof the query helpers below
        // require. This PG round-trip is needed regardless of whether
        // Greptime is configured -- Greptime has no pigeons/flocks tables
        // to resolve membership/ownership from.
        get_db!(ctx.env, client, &cors);

        let Ok(access) = crate::helpers::authorize_flock(
          &client,
          &flock_id,
          &principal,
          crate::helpers::FlockAction::View,
        )
        .await
        else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(flock_access) = access else {
          return Response::error("Forbidden: You do not have access to this flock", 403)
            .unwrap()
            .with_cors(&cors);
        };

        let keys = query.key_list();
        if holds_nul(&keys) {
          return Response::error(NUL_REFUSED, 400)
            .unwrap()
            .with_cors(&cors);
        }

        // Same raw/bucketed split as the pigeon-scoped route above -- see
        // its comment for why the bucketed default skips Greptime.
        if query.raw {
          if crate::helpers::greptime_origin(&ctx.env).is_some() {
            match crate::helpers::get_flock_pigeon_ids(&client, &flock_access).await {
              Ok(pigeon_ids) => {
                match crate::helpers::query_greptime_history_for_pigeons(
                  &ctx.env,
                  &pigeon_ids,
                  keys.as_deref(),
                  query.since,
                  query.until,
                )
                .await
                {
                  Ok(page) => return telemetry_history_response(page)?.with_cors(&cors),
                  Err(e) => console_error!(
                    "Greptime flock history query failed for flock {flock_id}, falling back to PG: {e}"
                  ),
                }
              }
              Err(e) => console_error!(
                "Flock pigeon-id lookup failed for {flock_id}, falling back to PG: {e}"
              ),
            }
          }

          let Ok(page) = query_telemetry_history_for_flock(
            &client,
            &flock_access,
            keys.as_deref(),
            query.since,
            query.until,
            &[],
          )
          .await
          else {
            return Response::error("Internal Server Error", 500)
              .unwrap()
              .with_cors(&cors);
          };

          return telemetry_history_response(page)?.with_cors(&cors);
        }

        let Ok(buckets) = query_telemetry_history_buckets_for_flock(
          &client,
          &flock_access,
          keys.as_deref(),
          query.since,
          query.until,
        )
        .await
        else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        telemetry_history_bucket_response(buckets)?.with_cors(&cors)
      },
    )
    // --- Public Demo Routes ---
    // Deliberately unauthenticated -- read-only, gated by exact membership
    // in DEMO_PIGEON_IDS (helpers::is_demo_pigeon) rather than any
    // session/ACL/device-token check. An unallowlisted pigeon_id 404s,
    // matching how authenticated pigeon routes 404 rather than 403 on an
    // unknown id -- this surface must not leak which ids exist.
    .get_async("/demo/pigeons/:pigeon_id/telemetry", |req, ctx| async move {
      let cors = build_cors(&ctx.env, &req);

      let Some(pigeon_id) = ctx.param("pigeon_id").cloned() else {
        return Response::error("Not Found", 404).unwrap().with_cors(&cors);
      };
      if !is_demo_pigeon(&ctx.env, &pigeon_id) {
        return Response::error("Not Found", 404).unwrap().with_cors(&cors);
      }

      get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);

      // No X-User-Id here -- the allowlist check above is the
      // authorization; the DO's /pigeon/demo/telemetry handler skips its
      // own ACL check accordingly (objects/pigeons.rs::
      // get_telemetry_latest_demo).
      proxy_to_pigeon_do(req, "", None, &obj_id, "/demo/telemetry")
        .await?
        .with_cors(&cors)
    })
    .get_async(
      "/demo/pigeons/:pigeon_id/telemetry/history",
      |req, ctx| async move {
        let cors = build_cors(&ctx.env, &req);

        let Some(pigeon_id) = ctx.param("pigeon_id").cloned() else {
          return Response::error("Not Found", 404).unwrap().with_cors(&cors);
        };
        if !is_demo_pigeon(&ctx.env, &pigeon_id) {
          return Response::error("Not Found", 404).unwrap().with_cors(&cors);
        }

        let Ok(query) = req.query::<TelemetryHistoryQuery>() else {
          return Response::error("Bad Request: Invalid query parameters", 400)
            .unwrap()
            .with_cors(&cors);
        };

        // No DO round-trip needed for authorization here (contrast the
        // authenticated route's check_pigeon_authz probe) -- the allowlist
        // check above already is the proof. from_demo_allowlist exists
        // specifically so query_telemetry_history_for_pigeon still can't
        // be called from a call site that skipped some form of check.
        let access = PigeonAccess::from_demo_allowlist(&pigeon_id);
        let keys = query.key_list();
        if holds_nul(&keys) {
          return Response::error(NUL_REFUSED, 400)
            .unwrap()
            .with_cors(&cors);
        }

        // Same raw/bucketed split as the authenticated pigeon-scoped route
        // -- the demo pigeon is the exact case that motivates bucketing
        // (5 keys at 30s, ~3.5h drawable from a truncate-at-5000 flat
        // response against a page that asks for 6h -- see capsules'
        // TELEMETRY_HISTORY_BUCKET_TARGET doc comment).
        if query.raw {
          if crate::helpers::greptime_origin(&ctx.env).is_some() {
            match crate::helpers::query_greptime_history_for_pigeon(
              &ctx.env,
              &pigeon_id,
              keys.as_deref(),
              query.since,
              query.until,
            )
            .await
            {
              Ok(page) => return telemetry_history_response(page)?.with_cors(&cors),
              Err(e) => console_error!(
                "Greptime demo history query failed for pigeon {pigeon_id}, falling back to PG: {e}"
              ),
            }
          }

          get_db!(ctx.env, client, &cors);

          let Ok(page) = query_telemetry_history_for_pigeon(
            &client,
            &access,
            keys.as_deref(),
            query.since,
            query.until,
          )
          .await
          else {
            return Response::error("Internal Server Error", 500)
              .unwrap()
              .with_cors(&cors);
          };

          return telemetry_history_response(page)?.with_cors(&cors);
        }

        get_db!(ctx.env, client, &cors);

        let Ok(buckets) = query_telemetry_history_buckets_for_pigeon(
          &client,
          &access,
          keys.as_deref(),
          query.since,
          query.until,
        )
        .await
        else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        telemetry_history_bucket_response(buckets)?.with_cors(&cors)
      },
    )
    // Lets the demo page draw its threshold line from the alert that is
    // really enforcing it rather than from a number typed into the page.
    //
    // Answers with `DemoAlert`, never `AlertDefinition` -- see that type's
    // doc comment and `list_demo_pigeon_alerts`. The definition carries a
    // recipient email address and the owner's account UUID, and this route
    // has no session to withhold them from.
    .get_async("/demo/pigeons/:pigeon_id/alerts", |req, ctx| async move {
      let cors = build_cors(&ctx.env, &req);

      let Some(pigeon_id) = ctx.param("pigeon_id").cloned() else {
        return Response::error("Not Found", 404).unwrap().with_cors(&cors);
      };
      if !is_demo_pigeon(&ctx.env, &pigeon_id) {
        return Response::error("Not Found", 404).unwrap().with_cors(&cors);
      }

      // Alerts live only in Postgres, so unlike the demo telemetry route
      // beside this one there is no DO to proxy to. Same allowlist-as-proof
      // construction the demo history route uses.
      let access = PigeonAccess::from_demo_allowlist(&pigeon_id);

      get_db!(ctx.env, client, &cors);

      let Ok(alerts) = list_demo_pigeon_alerts(&client, &access).await else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };

      Response::from_json(&alerts)?.with_cors(&cors)
    })
    // --- Firmware Routes ---
    .post_async(
      "/flocks/:flock_id/firmware",
      |mut req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };

        let Some(flock_id) = ctx.param("flock_id").cloned() else {
          return Response::error("Flock ID cannot be empty or invalid", 400)
            .unwrap()
            .with_cors(&cors);
        };

        // `board` is required, same as `version` -- every new upload must
        // declare the Zephyr `CONFIG_BOARD_TARGET` it was built for, so
        // `objects/pigeons.rs::check_firmware_board_compat` has something
        // to enforce against.
        let Ok(query) = req.query::<FirmwareUploadQuery>() else {
          return Response::error(
            "Bad Request: Missing 'version' or 'board' query parameter",
            400,
          )
          .unwrap()
          .with_cors(&cors);
        };

        if query.version.trim().is_empty() {
          return Response::error("Bad Request: 'version' cannot be empty", 400)
            .unwrap()
            .with_cors(&cors);
        }

        if query.board.trim().is_empty() {
          return Response::error("Bad Request: 'board' cannot be empty", 400)
            .unwrap()
            .with_cors(&cors);
        }

        let Ok(bytes) = req.bytes().await else {
          return Response::error("Bad Request: Failed to read body", 400)
            .unwrap()
            .with_cors(&cors);
        };

        if bytes.is_empty() {
          return Response::error("Bad Request: Empty firmware image", 400)
            .unwrap()
            .with_cors(&cors);
        }

        if bytes.len() > capsules::MAX_FIRMWARE_BYTES {
          return Response::error("Payload Too Large: Firmware image exceeds size cap", 413)
            .unwrap()
            .with_cors(&cors);
        }

        get_db!(ctx.env, client, &cors);
        let mut client = client;

        // authorize_flock (helpers/orgs.rs) is the single flock-authz
        // helper -- Manage = personal-flock owner, or org owner/admin on
        // an org-owned flock. `upload_firmware` doesn't need the
        // returned proof itself, so it's discarded here.
        let Ok(owner) = crate::helpers::authorize_flock(
          &client,
          &flock_id,
          &principal,
          crate::helpers::FlockAction::Manage,
        )
        .await
        else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        if owner.is_none() {
          return Response::error("Forbidden: Only flock managers can upload firmware", 403)
            .unwrap()
            .with_cors(&cors);
        }

        if holds_nul(&query) {
          return Response::error(NUL_REFUSED, 400)
            .unwrap()
            .with_cors(&cors);
        }

        let sha256 = sha256_hex(&bytes);

        let Ok(bucket) = ctx.env.bucket("FIRMWARE_BUCKET") else {
          console_error!("Failed to bind FIRMWARE_BUCKET");
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        let image = match crate::helpers::upload_firmware(
          &mut client,
          &bucket,
          &flock_id,
          &query.version,
          &query.board,
          query.bound_pigeon_id.as_deref(),
          &sha256,
          bytes,
        )
        .await
        {
          Ok(Ok(image)) => image,
          Ok(Err((status, message))) => {
            if status >= 500 {
              console_error!("Firmware upload refused for flock {flock_id}: {message}");
            }
            return Response::error(message, status).unwrap().with_cors(&cors);
          }
          Err(_) => {
            console_error!("Firmware catalog insert failed for flock {flock_id}");
            return Response::error("Internal Server Error", 500)
              .unwrap()
              .with_cors(&cors);
          }
        };

        Response::from_json(&image)?.with_cors(&cors)
      },
    )
    .get_async(
      "/flocks/:flock_id/firmware",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };

        let Some(flock_id) = ctx.param("flock_id").cloned() else {
          return Response::error("Flock ID cannot be empty or invalid", 400)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);

        // View-level: any org member may browse an org flock's firmware
        // catalog (metadata only); a personal flock stays owner-only.
        let Ok(owner) = crate::helpers::authorize_flock(
          &client,
          &flock_id,
          &principal,
          crate::helpers::FlockAction::View,
        )
        .await
        else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        // `list_flock_firmware` requires a `FlockAccess` proof rather than
        // a bare `flock_id`, so the check's `Some` case is threaded
        // straight through instead of being collapsed back into a `bool`
        // first.
        let Some(flock_access) = owner else {
          return Response::error("Forbidden: You do not have access to this flock", 403)
            .unwrap()
            .with_cors(&cors);
        };

        let Ok(images) = list_flock_firmware(&client, &flock_access).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        Response::from_json(&images)?.with_cors(&cors)
      },
    )
    .put_async(
      "/flocks/:flock_id/firmware/:firmware_id/binding",
      |mut req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(flock_id) = ctx
          .param("flock_id")
          .and_then(|s| uuid::Uuid::parse_str(s).ok())
        else {
          return Response::error("Flock ID cannot be empty or invalid", 400)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(firmware_id) = ctx
          .param("firmware_id")
          .and_then(|s| uuid::Uuid::parse_str(s).ok())
        else {
          return Response::error("Firmware ID cannot be empty or invalid", 400)
            .unwrap()
            .with_cors(&cors);
        };
        let Ok(body) = req.json::<capsules::FirmwareBindingRequest>().await else {
          return Response::error("Bad Request: Invalid JSON", 400)
            .unwrap()
            .with_cors(&cors);
        };
        if body.pigeon_id.trim().is_empty() {
          return Response::error("Bad Request: 'pigeon_id' cannot be empty", 400)
            .unwrap()
            .with_cors(&cors);
        }
        let Ok(bucket) = ctx.env.bucket("FIRMWARE_BUCKET") else {
          console_error!("Failed to bind FIRMWARE_BUCKET");
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);
        let mut client = client;
        let Ok(access) = crate::helpers::authorize_flock(
          &client,
          &flock_id.to_string(),
          &principal,
          crate::helpers::FlockAction::Manage,
        )
        .await
        else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        if access.is_none() {
          return Response::error("Forbidden: Only flock managers can bind firmware", 403)
            .unwrap()
            .with_cors(&cors);
        }

        if holds_nul(&body) {
          return Response::error(NUL_REFUSED, 400)
            .unwrap()
            .with_cors(&cors);
        }

        match crate::helpers::bind_firmware(
          &mut client,
          &bucket,
          &flock_id,
          &firmware_id,
          &body.pigeon_id,
        )
        .await
        {
          Ok(Ok(Some(image))) => Response::from_json(&image)?.with_cors(&cors),
          Ok(Ok(None)) => Response::error("Not Found: no such image in this flock's catalog", 404)
            .unwrap()
            .with_cors(&cors),
          Ok(Err((status, message))) => {
            if status >= 500 {
              console_error!("Firmware bind refused for flock {flock_id}: {message}");
            }
            Response::error(message, status).unwrap().with_cors(&cors)
          }
          Err(_) => Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors),
        }
      },
    )
    .put_async(
      "/flocks/:flock_id/firmware/:firmware_id/release",
      |mut req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(flock_id) = ctx
          .param("flock_id")
          .and_then(|s| uuid::Uuid::parse_str(s).ok())
        else {
          return Response::error("Flock ID cannot be empty or invalid", 400)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(firmware_id) = ctx
          .param("firmware_id")
          .and_then(|s| uuid::Uuid::parse_str(s).ok())
        else {
          return Response::error("Firmware ID cannot be empty or invalid", 400)
            .unwrap()
            .with_cors(&cors);
        };
        let Ok(body) = req.json::<capsules::FirmwareReleaseRequest>().await else {
          return Response::error("Bad Request: Invalid JSON", 400)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);
        let Ok(access) = crate::helpers::authorize_flock(
          &client,
          &flock_id.to_string(),
          &principal,
          crate::helpers::FlockAction::Manage,
        )
        .await
        else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        if access.is_none() {
          return Response::error("Forbidden: Only flock managers can release firmware", 403)
            .unwrap()
            .with_cors(&cors);
        }

        let Ok(outcome) =
          crate::helpers::release_firmware(&client, &flock_id, &firmware_id, body.released).await
        else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        match outcome {
          Ok(Some(image)) => Response::from_json(&image)?.with_cors(&cors),
          Ok(None) => Response::error("Not Found: no such image in this flock's catalog", 404)
            .unwrap()
            .with_cors(&cors),
          Err((status, message)) => Response::error(message, status).unwrap().with_cors(&cors),
        }
      },
    )
    .delete_async(
      "/flocks/:flock_id/firmware/:firmware_id",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(flock_id) = ctx
          .param("flock_id")
          .and_then(|s| uuid::Uuid::parse_str(s).ok())
        else {
          return Response::error("Flock ID cannot be empty or invalid", 400)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(firmware_id) = ctx
          .param("firmware_id")
          .and_then(|s| uuid::Uuid::parse_str(s).ok())
        else {
          return Response::error("Firmware ID cannot be empty or invalid", 400)
            .unwrap()
            .with_cors(&cors);
        };
        let Ok(bucket) = ctx.env.bucket("FIRMWARE_BUCKET") else {
          console_error!("Failed to bind FIRMWARE_BUCKET");
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);
        let mut client = client;
        let Ok(access) = crate::helpers::authorize_flock(
          &client,
          &flock_id.to_string(),
          &principal,
          crate::helpers::FlockAction::Manage,
        )
        .await
        else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        if access.is_none() {
          return Response::error("Forbidden: Only flock managers can delete firmware", 403)
            .unwrap()
            .with_cors(&cors);
        }

        match crate::helpers::delete_firmware(&mut client, &bucket, &flock_id, &firmware_id).await
        {
          Ok(Ok(Some(()))) => Response::empty()?.with_cors(&cors),
          Ok(Ok(None)) => Response::error("Not Found: no such image in this flock's catalog", 404)
            .unwrap()
            .with_cors(&cors),
          Ok(Err((status, message))) => Response::error(message, status).unwrap().with_cors(&cors),
          Err(_) => Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors),
        }
      },
    )
    .get_async(
      "/pigeons/:pigeon_id/firmware",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };

        get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);

        // The pigeon's ACL lives in its object; the catalog in Postgres.
        let authz_result = check_pigeon_authz(
          req,
          &principal.user_id,
          principal.org_roles_header(),
          &obj_id,
          &pigeon_id,
        )
        .await?;
        let access = match authz_result {
          Ok(access) => access,
          Err(resp) => return resp.with_cors(&cors),
        };

        get_db!(ctx.env, client, &cors);

        let Ok(images) = crate::helpers::list_pigeon_firmware(&client, &access).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        Response::from_json(&images)?.with_cors(&cors)
      },
    )
    // --- Log Dictionary Routes ---
    // Per-pigeon storage of a firmware build's log_dictionary.json so the
    // dashboard's log viewer can decode this pigeon's dictionary-encoded
    // ring-buffer chunks (GET /pigeons/:id/logs) client-side. Stored in R2
    // under the existing FIRMWARE_BUCKET binding at
    // `log-dictionaries/<pigeon_id>.json` -- per-pigeon, not per-flock,
    // because a dictionary only decodes the exact build that produced it,
    // and pigeons in one flock can run different builds. Member-gated (any
    // ACL row); the check runs via the DO's /pigeon/authz/check probe
    // (check_pigeon_authz) since the data itself lives in R2, not the DO.
    // The R2 key is derived from the PigeonAccess proof, so an unchecked
    // pigeon_id can never name the object.
    .put_async(
      "/pigeons/:pigeon_id/log-dictionary",
      |mut req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };

        get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);

        // Cloned before the body is read below -- same rationale as
        // POST /pigeons/:pigeon_id/alerts: the ACL probe consumes the
        // clone's body (which it never inspects), leaving the original
        // intact for the dictionary payload read.
        let Ok(authz_req) = req.clone() else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        let authz_result =
          check_pigeon_authz(authz_req, &principal.user_id, principal.org_roles_header(), &obj_id, &pigeon_id).await?;
        let access = match authz_result {
          Ok(access) => access,
          Err(resp) => return resp.with_cors(&cors),
        };
        if !access.may_change() {
          return Response::error("Forbidden: You can only view this Pigeon", 403)
            .unwrap()
            .with_cors(&cors);
        }

        let Ok(bytes) = req.bytes().await else {
          return Response::error("Bad Request: Failed to read body", 400)
            .unwrap()
            .with_cors(&cors);
        };

        if bytes.is_empty() {
          return Response::error("Bad Request: Empty log dictionary", 400)
            .unwrap()
            .with_cors(&cors);
        }

        if bytes.len() > capsules::MAX_LOG_DICTIONARY_BYTES {
          return Response::error("Payload Too Large: Log dictionary exceeds size cap", 413)
            .unwrap()
            .with_cors(&cors);
        }

        // Must be a real JSON document (Zephyr's database_gen.py output) --
        // the viewer parses it client-side, but rejecting garbage here
        // keeps the stored object always-parseable and lets this route
        // report the build_id/version it found.
        let Ok(doc) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
          return Response::error("Bad Request: Body is not valid JSON", 400)
            .unwrap()
            .with_cors(&cors);
        };

        // `build_id` is a string in current Zephyr databases but has been
        // an integer in older tooling -- stringify whatever's there.
        let build_id = doc.get("build_id").and_then(|v| match v {
          serde_json::Value::String(s) => Some(s.clone()),
          serde_json::Value::Number(n) => Some(n.to_string()),
          _ => None,
        });
        let version = doc.get("version").and_then(|v| v.as_i64());

        let Ok(bucket) = ctx.env.bucket("FIRMWARE_BUCKET") else {
          console_error!("Failed to bind FIRMWARE_BUCKET");
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        let object_key = format!("log-dictionaries/{}.json", access.pigeon_id());
        if bucket.put(&object_key, bytes.clone()).execute().await.is_err() {
          console_error!("R2 log dictionary upload failed for {object_key}");
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        }

        let info = capsules::LogDictionaryInfo {
          size: bytes.len() as i64,
          build_id,
          version,
        };

        Response::from_json(&info)?.with_cors(&cors)
      },
    )
    .get_async(
      "/pigeons/:pigeon_id/log-dictionary",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };

        get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);

        // GET carries no body, so the original request feeds the ACL probe
        // directly (same as GET /pigeons/:pigeon_id/alerts).
        let authz_result =
          check_pigeon_authz(req, &principal.user_id, principal.org_roles_header(), &obj_id, &pigeon_id).await?;
        let access = match authz_result {
          Ok(access) => access,
          Err(resp) => return resp.with_cors(&cors),
        };

        let Ok(bucket) = ctx.env.bucket("FIRMWARE_BUCKET") else {
          console_error!("Failed to bind FIRMWARE_BUCKET");
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        let object_key = format!("log-dictionaries/{}.json", access.pigeon_id());
        let Ok(Some(object)) = bucket.get(&object_key).execute().await else {
          return Response::error("Not Found: No log dictionary uploaded for this pigeon", 404)
            .unwrap()
            .with_cors(&cors);
        };
        // Uploaded before this pigeon existed: an earlier pigeon's under the same id, which a
        // Nidd pigeon's IMEI-derived id can have.
        let uploaded_secs = (object.uploaded().as_millis() / 1000) as i64;
        if access.created_at().is_some_and(|created| uploaded_secs < created) {
          return Response::error("Not Found: No log dictionary uploaded for this pigeon", 404)
            .unwrap()
            .with_cors(&cors);
        }

        let Some(body) = object.body() else {
          console_error!("R2 object body unexpectedly absent for {object_key}");
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        let Ok(response_body) = body.response_body() else {
          console_error!("Failed to build streamed response body for {object_key}");
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        let headers = Headers::new();
        let mut ok = headers.set("Content-Type", "application/json").is_ok();
        ok &= headers
          .set("Content-Length", &object.size().to_string())
          .is_ok();
        if !ok {
          console_error!("Failed to set log dictionary response headers");
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        }

        let Ok(builder) = ResponseBuilder::new().with_headers(headers).with_cors(&cors) else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        Ok(builder.body(response_body))
      },
    )
    .delete_async(
      "/pigeons/:pigeon_id/log-dictionary",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };

        get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);

        let authz_result =
          check_pigeon_authz(req, &principal.user_id, principal.org_roles_header(), &obj_id, &pigeon_id).await?;
        let access = match authz_result {
          Ok(access) => access,
          Err(resp) => return resp.with_cors(&cors),
        };
        if !access.may_change() {
          return Response::error("Forbidden: You can only view this Pigeon", 403)
            .unwrap()
            .with_cors(&cors);
        }

        let Ok(bucket) = ctx.env.bucket("FIRMWARE_BUCKET") else {
          console_error!("Failed to bind FIRMWARE_BUCKET");
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        // R2 delete is idempotent -- deleting an absent key succeeds, so a
        // double-delete (or a delete before any upload) is a clean 200, not
        // an error worth distinguishing.
        let object_key = format!("log-dictionaries/{}.json", access.pigeon_id());
        if bucket.delete(&object_key).await.is_err() {
          console_error!("R2 log dictionary delete failed for {object_key}");
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        }

        Response::empty()?.with_cors(&cors)
      },
    )
    // --- Alert Routes ---
    // Owner-gated CRUD for user-defined alert definitions. Scope (pigeon
    // vs. flock) is implied by which of the two create/list route pairs
    // was hit, never trusted from the request body -- see
    // capsules::AlertDefinitionCreateRequest's doc comment. Update/delete
    // are flat `/alerts/:alert_id` routes gated by `authorize_alert`, which
    // reads the scope off the stored alert.
    .post_async(
      "/pigeons/:pigeon_id/alerts",
      |mut req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        // Full principal: the ACL probe needs the org-membership set, and
        // channel validation below needs the identity's verified
        // addresses.
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        let user_id = principal.user_id.clone();

        get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);

        // Cloned before the body is read below -- `check_pigeon_authz`
        // proxies to the DO's bare ACL probe route, which forwards
        // whatever body the request carries even though it never inspects
        // it. Cloning lets the probe consume that copy's body without
        // disturbing the original `req`, still needed for the create
        // payload below.
        let Ok(authz_req) = req.clone() else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        let authz_result =
          check_pigeon_authz(authz_req, &principal.user_id, principal.org_roles_header(), &obj_id, &pigeon_id).await?;
        let access = match authz_result {
          Ok(access) => access,
          Err(resp) => return resp.with_cors(&cors),
        };
        if !access.may_change() {
          return Response::error("Forbidden: You can only view this Pigeon", 403)
            .unwrap()
            .with_cors(&cors);
        }

        let Ok(mut payload) = req.json::<AlertDefinitionCreateRequest>().await else {
          return Response::error("Bad Request: Invalid JSON payload", 400)
            .unwrap()
            .with_cors(&cors);
        };

        if payload.name.trim().is_empty() {
          return Response::error("Bad Request: 'name' cannot be empty", 400)
            .unwrap()
            .with_cors(&cors);
        }

        get_db!(ctx.env, client, &cors);

        let scope = capsules::AlertScope::Pigeon(pigeon_id.clone());
        let Ok(allowed) =
          allowed_alert_recipients(&client, &scope, &principal.verified_emails).await
        else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        if let Err(msg) = normalize_alert_channel(&mut payload.channel, &allowed)
          .and_then(|()| check_alert_notes(payload.notes.as_deref()))
          .and_then(|()| check_alert_hold(&payload.condition))
        {
          return Response::error(msg, 400).unwrap().with_cors(&cors);
        }

        // Alert-count entitlement. The limit is per account across every
        // flock and pigeon it owns, not per pigeon.
        if let EntitlementCap::Refuse(message) = check_pigeon_alert_cap(&client, &access).await {
          return Response::error(message, 403).unwrap().with_cors(&cors);
        }

        if holds_nul(&payload) {
          return Response::error(NUL_REFUSED, 400)
            .unwrap()
            .with_cors(&cors);
        }

        let Ok(alert) = create_pigeon_alert(&client, &access, &user_id, &payload).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        Response::from_json(&alert)?
          .with_status(201)
          .with_cors(&cors)
      },
    )
    .get_async(
      "/pigeons/:pigeon_id/alerts",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };

        get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);

        // GET carries no body, so the original `req` can be reused directly
        // for the ACL probe (unlike the POST route above).
        let authz_result =
          check_pigeon_authz(req, &principal.user_id, principal.org_roles_header(), &obj_id, &pigeon_id).await?;
        let access = match authz_result {
          Ok(access) => access,
          Err(resp) => return resp.with_cors(&cors),
        };

        get_db!(ctx.env, client, &cors);

        let Ok(mut alerts) = list_pigeon_alerts(&client, &access).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        if !access.may_change() {
          hide_alert_recipients(&mut alerts);
        }

        Response::from_json(&alerts)?.with_cors(&cors)
      },
    )
    // Current fired/ok status per alert (gap G3) -- deliberately a
    // separate route rather than folded into the definitions list above:
    // a flock-scoped alert can carry several `AlertState` rows (one per
    // pigeon it currently fires/clears for, see the type's own doc
    // comment), so there is no single state value to attach to one
    // `AlertDefinition`. Same auth as the list route it sits beside.
    .get_async(
      "/pigeons/:pigeon_id/alerts/state",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };

        get_pigeon_do!(ctx, pigeon_id, namespace, obj_id, &cors);

        let authz_result =
          check_pigeon_authz(req, &principal.user_id, principal.org_roles_header(), &obj_id, &pigeon_id).await?;
        let access = match authz_result {
          Ok(access) => access,
          Err(resp) => return resp.with_cors(&cors),
        };

        get_db!(ctx.env, client, &cors);

        let Ok(states) = list_pigeon_alert_state(&client, &access).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        Response::from_json(&states)?.with_cors(&cors)
      },
    )
    .post_async(
      "/flocks/:flock_id/alerts",
      |mut req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        // Full principal for org-aware flock authz + verified-address
        // channel validation.
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        let user_id = principal.user_id.clone();

        let Some(flock_id) = ctx.param("flock_id").cloned() else {
          return Response::error("Flock ID cannot be empty or invalid", 400)
            .unwrap()
            .with_cors(&cors);
        };

        let Ok(mut payload) = req.json::<AlertDefinitionCreateRequest>().await else {
          return Response::error("Bad Request: Invalid JSON payload", 400)
            .unwrap()
            .with_cors(&cors);
        };

        if payload.name.trim().is_empty() {
          return Response::error("Bad Request: 'name' cannot be empty", 400)
            .unwrap()
            .with_cors(&cors);
        }

        get_db!(ctx.env, client, &cors);

        let Ok(owner) = crate::helpers::authorize_flock(
          &client,
          &flock_id,
          &principal,
          crate::helpers::FlockAction::Alert,
        )
        .await
        else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        let Some(flock_access) = owner else {
          return Response::error("Forbidden: You do not have access to this flock", 403)
            .unwrap()
            .with_cors(&cors);
        };

        let Ok(flock_uuid) = uuid::Uuid::parse_str(&flock_id) else {
          return Response::error("Flock ID cannot be empty or invalid", 400)
            .unwrap()
            .with_cors(&cors);
        };
        let scope = capsules::AlertScope::Flock(flock_uuid);
        let Ok(allowed) =
          allowed_alert_recipients(&client, &scope, &principal.verified_emails).await
        else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        if let Err(msg) = normalize_alert_channel(&mut payload.channel, &allowed)
          .and_then(|()| check_alert_notes(payload.notes.as_deref()))
          .and_then(|()| check_alert_hold(&payload.condition))
        {
          return Response::error(msg, 400).unwrap().with_cors(&cors);
        }

        // Alert-count entitlement, same per-account limit as the
        // pigeon-scoped route.
        if let EntitlementCap::Refuse(message) = check_flock_alert_cap(&client, &flock_access).await
        {
          return Response::error(message, 403).unwrap().with_cors(&cors);
        }

        if holds_nul(&payload) {
          return Response::error(NUL_REFUSED, 400)
            .unwrap()
            .with_cors(&cors);
        }

        let Ok(alert) = create_flock_alert(&client, &flock_access, &user_id, &payload).await
        else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        Response::from_json(&alert)?
          .with_status(201)
          .with_cors(&cors)
      },
    )
    .get_async(
      "/flocks/:flock_id/alerts",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };

        let Some(flock_id) = ctx.param("flock_id").cloned() else {
          return Response::error("Flock ID cannot be empty or invalid", 400)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);

        let Ok(owner) = crate::helpers::authorize_flock(
          &client,
          &flock_id,
          &principal,
          crate::helpers::FlockAction::View,
        )
        .await
        else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        let Some(flock_access) = owner else {
          return Response::error("Forbidden: You do not have access to this flock", 403)
            .unwrap()
            .with_cors(&cors);
        };

        let Ok(mut alerts) = list_flock_alerts(&client, &flock_access).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        if flock_access
          .org_id()
          .is_some_and(|org| principal.org_role(&org) == Some(OrgRole::Viewer)) {
          hide_alert_recipients(&mut alerts);
        }

        Response::from_json(&alerts)?.with_cors(&cors)
      },
    )
    // Flock counterpart of the pigeon `/alerts/state` route above -- same
    // reasoning (a flock-scoped alert's state is per-pigeon, not
    // per-definition) and the same `FlockAction::View` auth as the
    // definitions list it sits beside.
    .get_async(
      "/flocks/:flock_id/alerts/state",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };

        let Some(flock_id) = ctx.param("flock_id").cloned() else {
          return Response::error("Flock ID cannot be empty or invalid", 400)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);

        let Ok(owner) = crate::helpers::authorize_flock(
          &client,
          &flock_id,
          &principal,
          crate::helpers::FlockAction::View,
        )
        .await
        else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        let Some(flock_access) = owner else {
          return Response::error("Forbidden: You do not have access to this flock", 403)
            .unwrap()
            .with_cors(&cors);
        };

        let Ok(states) = list_flock_alert_state(&client, &flock_access).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        Response::from_json(&states)?.with_cors(&cors)
      },
    )
    .put_async(
      "/alerts/:alert_id",
      |mut req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };

        let Some(alert_id) = ctx.param("alert_id").cloned() else {
          return Response::error("Alert ID cannot be empty or invalid", 400)
            .unwrap()
            .with_cors(&cors);
        };

        let Ok(mut payload) = req.json::<AlertDefinitionUpdateRequest>().await else {
          return Response::error("Bad Request: Invalid JSON payload", 400)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);

        let Ok(access) = authorize_alert(&client, &alert_id, &principal).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        let Some(alert_access) = access else {
          return Response::error("Forbidden: You cannot update this alert", 403)
            .unwrap()
            .with_cors(&cors);
        };

        // The allowlist is the definition's own scope, so an alert moved
        // between organizations is checked against where it lives now.
        let Ok(allowed) =
          allowed_alert_recipients(&client, alert_access.scope(), &principal.verified_emails).await
        else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        if let Some(channel) = &mut payload.channel
          && let Err(msg) = normalize_alert_channel(channel, &allowed)
        {
          return Response::error(msg, 400).unwrap().with_cors(&cors);
        }

        if let Err(msg) = check_alert_notes(payload.notes.as_deref()) {
          return Response::error(msg, 400).unwrap().with_cors(&cors);
        }

        if let Some(condition) = &payload.condition
          && let Err(msg) = check_alert_hold(condition)
        {
          return Response::error(msg, 400).unwrap().with_cors(&cors);
        }

        if holds_nul(&payload) {
          return Response::error(NUL_REFUSED, 400)
            .unwrap()
            .with_cors(&cors);
        }

        let Ok(alert) = update_alert_definition(&client, &alert_access, &payload).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        Response::from_json(&alert)?.with_cors(&cors)
      },
    )
    .delete_async(
      "/alerts/:alert_id",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };

        let Some(alert_id) = ctx.param("alert_id").cloned() else {
          return Response::error("Alert ID cannot be empty or invalid", 400)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);

        let Ok(access) = authorize_alert(&client, &alert_id, &principal).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        let Some(alert_access) = access else {
          return Response::error("Forbidden: You cannot delete this alert", 403)
            .unwrap()
            .with_cors(&cors);
        };

        let Ok(()) = delete_alert_definition(&client, &alert_access).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        Response::empty()?.with_cors(&cors)
      },
    )
    // --- Rule Routes ---
    // User-authored rules, one flock each: its members read, its managers write. Test, deploy
    // and the delete of a rule the flock's script holds end at the rules namespace.
    .get_async(
      "/flocks/:flock_id/rules",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(flock_id) = ctx.param("flock_id").cloned() else {
          return Response::error("Flock ID cannot be empty or invalid", 400)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);
        let access = match rule_flock_access(
          &ctx.env,
          &client,
          &flock_id,
          &principal,
          FlockAction::View,
        )
        .await
        {
          Ok(access) => access,
          Err(resp) => return resp.with_cors(&cors),
        };

        let Ok(rules) = list_rules(&client, &access).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        Response::from_json(&rules)?.with_cors(&cors)
      },
    )
    .post_async(
      "/flocks/:flock_id/rules",
      |mut req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(flock_id) = ctx.param("flock_id").cloned() else {
          return Response::error("Flock ID cannot be empty or invalid", 400)
            .unwrap()
            .with_cors(&cors);
        };
        let Ok(payload) = req.json::<RuleCreateRequest>().await else {
          return Response::error("Bad Request: Invalid JSON payload", 400)
            .unwrap()
            .with_cors(&cors);
        };
        let name = match normalize_rule_name(&payload.name) {
          Ok(name) => name,
          Err(rejection) => {
            return Response::error(rejection.message(), 400)
              .unwrap()
              .with_cors(&cors);
          }
        };
        let Ok(author) = uuid::Uuid::parse_str(&principal.user_id) else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);
        let access = match rule_flock_access(
          &ctx.env,
          &client,
          &flock_id,
          &principal,
          FlockAction::Manage,
        )
        .await
        {
          Ok(access) => access,
          Err(resp) => return resp.with_cors(&cors),
        };
        let recipients =
          match rule_recipients(&client, &access, &principal, &payload.recipients).await {
            Ok(recipients) => recipients,
            Err(resp) => return resp.with_cors(&cors),
          };
        // The cap fails open on a database error, so the tables must exist before it counts.
        let Ok(()) = ensure_rule_tables(&client).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        if let EntitlementCap::Refuse(message) = check_rule_cap(&client, &access).await {
          return Response::error(message, 403).unwrap().with_cors(&cors);
        }

        let Ok(rule) = create_rule(&client, &access, author, &name, &recipients).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        Response::from_json(&rule)?
          .with_status(201)
          .with_cors(&cors)
      },
    )
    .get_async(
      "/flocks/:flock_id/rules/:rule_id",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        let (Some(flock_id), Some(rule_id)) = (ctx.param("flock_id").cloned(), rule_id_param(&ctx))
        else {
          return Response::error("Bad Request: invalid flock or rule id", 400)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);
        let access = match rule_flock_access(
          &ctx.env,
          &client,
          &flock_id,
          &principal,
          FlockAction::View,
        )
        .await
        {
          Ok(access) => access,
          Err(resp) => return resp.with_cors(&cors),
        };

        let Ok(detail) = rule_detail(&client, &access, rule_id).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(detail) = detail else {
          return Response::error(NO_SUCH_RULE, 404)
            .unwrap()
            .with_cors(&cors);
        };
        Response::from_json(&detail)?.with_cors(&cors)
      },
    )
    .put_async(
      "/flocks/:flock_id/rules/:rule_id",
      |mut req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        let (Some(flock_id), Some(rule_id)) = (ctx.param("flock_id").cloned(), rule_id_param(&ctx))
        else {
          return Response::error("Bad Request: invalid flock or rule id", 400)
            .unwrap()
            .with_cors(&cors);
        };
        let Ok(payload) = req.json::<RuleUpdateRequest>().await else {
          return Response::error("Bad Request: Invalid JSON payload", 400)
            .unwrap()
            .with_cors(&cors);
        };
        let name = match payload.name.as_deref().map(normalize_rule_name) {
          None => None,
          Some(Ok(name)) => Some(name),
          Some(Err(rejection)) => {
            return Response::error(rejection.message(), 400)
              .unwrap()
              .with_cors(&cors);
          }
        };

        get_db!(ctx.env, client, &cors);
        let mut client = client;
        let access = match rule_flock_access(
          &ctx.env,
          &client,
          &flock_id,
          &principal,
          FlockAction::Manage,
        )
        .await
        {
          Ok(access) => access,
          Err(resp) => return resp.with_cors(&cors),
        };
        let recipients = match &payload.recipients {
          None => None,
          Some(to) => match rule_recipients(&client, &access, &principal, to).await {
            Ok(recipients) => Some(recipients),
            Err(resp) => return resp.with_cors(&cors),
          },
        };

        let Ok(outcome) = update_rule(
          &mut client,
          &access,
          rule_id,
          name.as_deref(),
          recipients.as_deref(),
          payload.enabled,
        )
        .await
        else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        match outcome {
          UpdateOutcome::Updated(rule) => Response::from_json(&rule)?.with_cors(&cors),
          UpdateOutcome::NotFound => Response::error(NO_SUCH_RULE, 404)
            .unwrap()
            .with_cors(&cors),
          UpdateOutcome::Refused(refusal) => {
            let (status, message) = refusal.response();
            Response::error(message, status).unwrap().with_cors(&cors)
          }
        }
      },
    )
    .delete_async(
      "/flocks/:flock_id/rules/:rule_id",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        let (Some(flock_id), Some(rule_id)) = (ctx.param("flock_id").cloned(), rule_id_param(&ctx))
        else {
          return Response::error("Bad Request: invalid flock or rule id", 400)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);
        let mut client = client;
        let access = match rule_flock_access(
          &ctx.env,
          &client,
          &flock_id,
          &principal,
          FlockAction::Manage,
        )
        .await
        {
          Ok(access) => access,
          Err(resp) => return resp.with_cors(&cors),
        };

        let Ok(outcome) = delete_unscripted_rule(&client, &access, rule_id).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        match outcome {
          DeleteOutcome::Deleted => Response::empty()?.with_cors(&cors),
          DeleteOutcome::NotFound => Response::error(NO_SUCH_RULE, 404)
            .unwrap()
            .with_cors(&cors),
          DeleteOutcome::InScript => {
            let ns = match rules_namespace(&ctx.env) {
              Ok(ns) => ns,
              Err(resp) => return resp.with_cors(&cors),
            };
            match delete_scripted_rule(&ctx.env, &ns, &mut client, &access, rule_id).await {
              Ok(()) => Response::empty()?.with_cors(&cors),
              Err(refusal) => rule_refusal_response(&cors, refusal),
            }
          }
        }
      },
    )
    .post_async(
      "/flocks/:flock_id/rules/:rule_id/versions",
      |mut req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        let (Some(flock_id), Some(rule_id)) = (ctx.param("flock_id").cloned(), rule_id_param(&ctx))
        else {
          return Response::error("Bad Request: invalid flock or rule id", 400)
            .unwrap()
            .with_cors(&cors);
        };
        let Ok(payload) = req.json::<RuleVersionCreateRequest>().await else {
          return Response::error("Bad Request: Invalid JSON payload", 400)
            .unwrap()
            .with_cors(&cors);
        };
        let version = match prepare_rule_version(&payload) {
          Ok(version) => version,
          Err(rejection) => {
            return Response::error(rejection.message(), rejection.status())
              .unwrap()
              .with_cors(&cors);
          }
        };
        let Ok(author) = uuid::Uuid::parse_str(&principal.user_id) else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);
        let mut client = client;
        let access = match rule_flock_access(
          &ctx.env,
          &client,
          &flock_id,
          &principal,
          FlockAction::Manage,
        )
        .await
        {
          Ok(access) => access,
          Err(resp) => return resp.with_cors(&cors),
        };

        let Ok(outcome) = save_version(
          &mut client,
          &access,
          rule_id,
          author,
          &version,
          payload.based_on,
        )
        .await
        else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        match outcome {
          SaveOutcome::Saved(version) => Response::from_json(&version)?
            .with_status(201)
            .with_cors(&cors),
          SaveOutcome::NotFound => Response::error(NO_SUCH_RULE, 404)
            .unwrap()
            .with_cors(&cors),
          SaveOutcome::NoBase => {
            Response::error("Bad Request: 'based_on' names no version of this rule", 400)
              .unwrap()
              .with_cors(&cors)
          }
        }
      },
    )
    .get_async(
      "/flocks/:flock_id/rules/:rule_id/versions/:version",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        let (Some(flock_id), Some(rule_id), Some(version)) = (
          ctx.param("flock_id").cloned(),
          rule_id_param(&ctx),
          rule_version_param(&ctx),
        ) else {
          return Response::error("Bad Request: invalid flock, rule or version", 400)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);
        let access = match rule_flock_access(
          &ctx.env,
          &client,
          &flock_id,
          &principal,
          FlockAction::View,
        )
        .await
        {
          Ok(access) => access,
          Err(resp) => return resp.with_cors(&cors),
        };

        let Ok(found) = read_version(&client, &access, rule_id, version).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(found) = found else {
          return Response::error(NO_SUCH_VERSION, 404)
            .unwrap()
            .with_cors(&cors);
        };
        Response::from_json(&found)?.with_cors(&cors)
      },
    )
    .post_async(
      "/flocks/:flock_id/rules/:rule_id/versions/:version/test",
      |mut req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        let (Some(flock_id), Some(rule_id), Some(version)) = (
          ctx.param("flock_id").cloned(),
          rule_id_param(&ctx),
          rule_version_param(&ctx),
        ) else {
          return Response::error("Bad Request: invalid flock, rule or version", 400)
            .unwrap()
            .with_cors(&cors);
        };
        // The body is optional: no body tests without synthetic cases.
        let Ok(body) = req.text().await else {
          return Response::error("Bad Request: Failed to read body", 400)
            .unwrap()
            .with_cors(&cors);
        };
        if body.len() > capsules::MAX_RULE_TEST_BODY_BYTES {
          return Response::error("Payload Too Large: test body exceeds size cap", 413)
            .unwrap()
            .with_cors(&cors);
        }
        let request = if body.trim().is_empty() {
          RuleTestRequest::default()
        } else {
          let Ok(request) = serde_json::from_str::<RuleTestRequest>(&body) else {
            return Response::error("Bad Request: Invalid JSON payload", 400)
              .unwrap()
              .with_cors(&cors);
          };
          request
        };

        get_db!(ctx.env, client, &cors);
        let mut client = client;
        let access = match rule_flock_access(
          &ctx.env,
          &client,
          &flock_id,
          &principal,
          FlockAction::Manage,
        )
        .await
        {
          Ok(access) => access,
          Err(resp) => return resp.with_cors(&cors),
        };

        let Ok(release) = read_release(&mut client, &access, rule_id, version).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(release) = release else {
          return Response::error(NO_SUCH_VERSION, 404)
            .unwrap()
            .with_cors(&cors);
        };
        if let Some(refusal) = test_refusal(&release) {
          let (status, message) = refusal.response();
          return Response::error(message, status).unwrap().with_cors(&cors);
        }
        let ns = match rules_namespace(&ctx.env) {
          Ok(ns) => ns,
          Err(resp) => return resp.with_cors(&cors),
        };
        let tested = match test_version(&ctx.env, &ns, &client, &access, &release, &request).await
        {
          Ok(tested) => tested,
          Err(refusal) => return rule_refusal_response(&cors, refusal),
        };
        let Ok(resp) = Response::from_json(&tested) else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        resp.with_cors(&cors)
      },
    )
    .post_async(
      "/flocks/:flock_id/rules/:rule_id/versions/:version/deploy",
      |mut req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        let (Some(flock_id), Some(rule_id), Some(version)) = (
          ctx.param("flock_id").cloned(),
          rule_id_param(&ctx),
          rule_version_param(&ctx),
        ) else {
          return Response::error("Bad Request: invalid flock, rule or version", 400)
            .unwrap()
            .with_cors(&cors);
        };
        // The body is optional: no body deploys without resetting state.
        let Ok(body) = req.text().await else {
          return Response::error("Bad Request: Failed to read body", 400)
            .unwrap()
            .with_cors(&cors);
        };
        let request = if body.trim().is_empty() {
          RuleDeployRequest::default()
        } else {
          let Ok(request) = serde_json::from_str::<RuleDeployRequest>(&body) else {
            return Response::error("Bad Request: Invalid JSON payload", 400)
              .unwrap()
              .with_cors(&cors);
          };
          request
        };

        get_db!(ctx.env, client, &cors);
        let mut client = client;
        let access = match rule_flock_access(
          &ctx.env,
          &client,
          &flock_id,
          &principal,
          FlockAction::Manage,
        )
        .await
        {
          Ok(access) => access,
          Err(resp) => return resp.with_cors(&cors),
        };

        let Ok(release) = read_release(&mut client, &access, rule_id, version).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(release) = release else {
          return Response::error(NO_SUCH_VERSION, 404)
            .unwrap()
            .with_cors(&cors);
        };
        if let Some(refusal) = deploy_refusal(&release) {
          let (status, message) = refusal.response();
          return Response::error(message, status).unwrap().with_cors(&cors);
        }
        let ns = match rules_namespace(&ctx.env) {
          Ok(ns) => ns,
          Err(resp) => return resp.with_cors(&cors),
        };
        match deploy_version(
          &ctx.env,
          &ns,
          &mut client,
          &access,
          rule_id,
          version,
          request.reset_state,
        )
        .await
        {
          Ok(rule) => Response::from_json(&rule)?.with_cors(&cors),
          Err(refusal) => rule_refusal_response(&cors, refusal),
        }
      },
    )
    .get_async(
      "/flocks/:flock_id/rules/:rule_id/runs",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        let (Some(flock_id), Some(rule_id)) = (ctx.param("flock_id").cloned(), rule_id_param(&ctx))
        else {
          return Response::error("Bad Request: invalid flock or rule id", 400)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);
        let access = match rule_flock_access(
          &ctx.env,
          &client,
          &flock_id,
          &principal,
          FlockAction::View,
        )
        .await
        {
          Ok(access) => access,
          Err(resp) => return resp.with_cors(&cors),
        };

        let Ok(runs) = list_runs(&client, &access, rule_id).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(runs) = runs else {
          return Response::error(NO_SUCH_RULE, 404)
            .unwrap()
            .with_cors(&cors);
        };
        Response::from_json(&runs)?.with_cors(&cors)
      },
    )
    .post_async(
      "/flocks/:flock_id/rules/:rule_id/watch",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        let (Some(flock_id), Some(rule_id)) = (ctx.param("flock_id").cloned(), rule_id_param(&ctx))
        else {
          return Response::error("Bad Request: invalid flock or rule id", 400)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);
        let access = match rule_flock_access(
          &ctx.env,
          &client,
          &flock_id,
          &principal,
          FlockAction::Manage,
        )
        .await
        {
          Ok(access) => access,
          Err(resp) => return resp.with_cors(&cors),
        };

        let Ok(rule) = watch_rule(&client, &access, rule_id).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(rule) = rule else {
          return Response::error(NO_SUCH_RULE, 404)
            .unwrap()
            .with_cors(&cors);
        };
        Response::from_json(&rule)?.with_cors(&cors)
      },
    )
    .get_async(
      "/flocks/:flock_id/rules/:rule_id/values",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        let (Some(flock_id), Some(rule_id)) = (ctx.param("flock_id").cloned(), rule_id_param(&ctx))
        else {
          return Response::error("Bad Request: invalid flock or rule id", 400)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);
        let access = match rule_flock_access(
          &ctx.env,
          &client,
          &flock_id,
          &principal,
          FlockAction::View,
        )
        .await
        {
          Ok(access) => access,
          Err(resp) => return resp.with_cors(&cors),
        };

        let Ok(values) = latest_values(&client, &access, rule_id).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(values) = values else {
          return Response::error(NO_SUCH_RULE, 404)
            .unwrap()
            .with_cors(&cors);
        };
        Response::from_json(&values)?.with_cors(&cors)
      },
    )
    // --- Feedback Route ---
    // Public, optionally-authenticated: the feedback form is linked from
    // marketing pages too, so no session is required, but a present Kratos
    // session is resolved server-side and included in the notification
    // email (never trusted from the body). Abuse protection: a per-IP
    // limiter, Content-Type must be JSON, body and each field are
    // size-capped (capsules::MAX_FEEDBACK_*), and delivery reuses the
    // prod-only OPS_ALERT_EMAIL var, so staging/dev degrade to a logged
    // no-op.
    .post_async("/feedback", |mut req, ctx: RouteContext<()>| async move {
      let cors = build_cors(&ctx.env, &req);

      // Every accepted post is one email to ops. The limiter slows one address and does not
      // bound the inbox. The key is checked and discarded. Over the limit is 429, never 401,
      // which signs the dashboard out. A limiter fault fails open.
      let client_ip = req.headers().get("CF-Connecting-IP").ok().flatten();
      if feedback_over_limit(&ctx.env, client_ip.clone().unwrap_or_default()).await {
        return Response::error("Too Many Requests", 429)
          .unwrap()
          .with_cors(&cors);
      }

      let is_json = req
        .headers()
        .get("Content-Type")
        .ok()
        .flatten()
        .is_some_and(|v| v.to_ascii_lowercase().starts_with("application/json"));
      if !is_json {
        return Response::error("Bad Request: Content-Type must be application/json", 400)
          .unwrap()
          .with_cors(&cors);
      }

      // Optional session -- anonymous feedback is allowed, so a failed
      // session check just means "no submitter context", never a 401.
      let submitter = require_auth_session(&req, &ctx.env)
        .await
        .ok()
        .map(|auth| capsules::FeedbackSubmitter {
          user_id: auth.user_id,
          email: auth.email,
        });

      // Raw-body cap checked before JSON parsing even starts, so oversized
      // garbage is rejected without being deserialized.
      let Ok(body_text) = req.text().await else {
        return Response::error("Bad Request: Failed to read body", 400)
          .unwrap()
          .with_cors(&cors);
      };

      if body_text.len() > capsules::MAX_FEEDBACK_BODY_BYTES {
        return Response::error("Payload Too Large: Feedback body exceeds size cap", 413)
          .unwrap()
          .with_cors(&cors);
      }

      let Ok(payload) = serde_json::from_str::<capsules::FeedbackRequest>(&body_text) else {
        return Response::error("Bad Request: Invalid JSON payload", 400)
          .unwrap()
          .with_cors(&cors);
      };

      if payload.message.trim().is_empty() {
        return Response::error("Bad Request: 'message' cannot be empty", 400)
          .unwrap()
          .with_cors(&cors);
      }

      if payload.message.len() > capsules::MAX_FEEDBACK_MESSAGE_BYTES {
        return Response::error("Payload Too Large: 'message' exceeds size cap", 413)
          .unwrap()
          .with_cors(&cors);
      }

      if payload
        .contact_email
        .as_ref()
        .is_some_and(|e| e.len() > capsules::MAX_FEEDBACK_CONTACT_EMAIL_BYTES)
      {
        return Response::error("Bad Request: 'contact_email' is too long", 400)
          .unwrap()
          .with_cors(&cors);
      }

      if payload
        .page_context
        .as_ref()
        .is_some_and(|p| p.len() > capsules::MAX_FEEDBACK_PAGE_CONTEXT_BYTES)
      {
        return Response::error("Bad Request: 'page_context' is too long", 400)
          .unwrap()
          .with_cors(&cors);
      }

      if payload
        .diagnostics
        .as_ref()
        .is_some_and(|d| d.len() > capsules::MAX_FEEDBACK_DIAGNOSTICS_BYTES)
      {
        return Response::error("Bad Request: 'diagnostics' is too long", 400)
          .unwrap()
          .with_cors(&cors);
      }

      if json_holds_nul(&body_text) {
        return Response::error(NUL_REFUSED, 400)
          .unwrap()
          .with_cors(&cors);
      }

      // The site's form always sends the page path, and a browser can only post JSON here
      // from the site's own origin. Anything else was sent straight to the API. A script can
      // send both, so this is a hint and every post is logged.
      let from_site = payload
        .page_context
        .as_deref()
        .is_some_and(|p| !p.trim().is_empty())
        && req.headers().get("Origin").ok().flatten() == Some(root_url(&ctx.env));
      let ray_id = req.headers().get("CF-Ray").ok().flatten();
      // Where a post came from stays in the Worker's logs. The Ray ID in the email finds it.
      console_log!("feedback: from site {from_site}, ray {ray_id:?}, address {client_ip:?}");
      if !from_site && let Some(cf) = req.cf() {
        console_log!(
          "feedback: ray {ray_id:?}, country {:?}, asn {:?}, network {:?}",
          cf.country(),
          cf.asn(),
          cf.as_organization()
        );
      }

      let (subject, text) = capsules::format_feedback_email(
        &payload,
        submitter.as_ref(),
        from_site,
        ray_id.as_deref(),
        time::OffsetDateTime::now_utc(),
      );

      // Fire-and-log, same convention as every other notification path --
      // the submitter's 202 never depends on delivery succeeding (and in
      // staging/dev, where OPS_ALERT_EMAIL is unset by design, delivery is
      // a logged no-op).
      send_feedback_email(&ctx.env, &subject, &text).await;

      Response::ok("{}").unwrap().with_status(202).with_cors(&cors)
    })
    // --- Contact Route ---
    // The public "talk to us" form (`/contact/` in fancier). Public and
    // unauthenticated by definition -- the people it exists for do not
    // have accounts yet -- so it carries real abuse controls rather than
    // the size caps alone that `POST /feedback` gets away with: a per-IP
    // limiter, a honeypot field, a minimum fill time
    // (`capsules::contact::validate`) and a Turnstile token
    // (`helpers/turnstile.rs`). A session is resolved if one
    // happens to be present, purely so an enquiry from an existing user
    // is recognisable, and never trusted from the body.
    //
    // Unlike /feedback this route PERSISTS before it notifies. A contact
    // form that answers 202 and then loses the message to a mail-transport
    // outage drops business the sender believes reached us.
    .post_async("/contact", |mut req, ctx: RouteContext<()>| async move {
      let cors = build_cors(&ctx.env, &req);

      // The connecting address serves two checks below -- the limiter's
      // key and Turnstile's `remoteip` -- and is never stored.
      let client_ip = req.headers().get("CF-Connecting-IP").ok().flatten();

      // Cloudflare's rate-limiter binding, keyed on the connecting
      // address; the key is checked and discarded, never stored. Over the
      // limit answers 429 -- never 401, which the dashboard treats as
      // "session gone" and would sign a signed-in visitor out for using a
      // marketing page. A limiter fault fails open for the same reason
      // `POST /errors` does, weighed the same way: one enquiry lost costs
      // more than one window of junk that the honeypot and fill-time
      // floor still have to get past.
      match ctx.env.rate_limiter("CONTACT_LIMITER") {
        Ok(limiter) => match limiter.limit(client_ip.clone().unwrap_or_default()).await {
          Ok(outcome) if !outcome.success => {
            return Response::error("Too Many Requests", 429)
              .unwrap()
              .with_cors(&cors);
          }
          Ok(_) => {}
          Err(e) => console_error!("contact: rate limiter check failed (failing open): {e}"),
        },
        Err(e) => console_error!("contact: rate limiter binding unavailable (failing open): {e}"),
      }

      let is_json = req
        .headers()
        .get("Content-Type")
        .ok()
        .flatten()
        .is_some_and(|v| v.to_ascii_lowercase().starts_with("application/json"));
      if !is_json {
        return Response::error("Bad Request: Content-Type must be application/json", 400)
          .unwrap()
          .with_cors(&cors);
      }

      // Raw-body cap checked before JSON parsing starts, so oversized
      // garbage is rejected without being deserialized.
      let Ok(body_text) = req.text().await else {
        return Response::error("Bad Request: Failed to read body", 400)
          .unwrap()
          .with_cors(&cors);
      };
      if body_text.len() > capsules::MAX_CONTACT_BODY_BYTES {
        return Response::error("Payload Too Large: Contact body exceeds size cap", 413)
          .unwrap()
          .with_cors(&cors);
      }

      let Ok(payload) = serde_json::from_str::<capsules::ContactRequest>(&body_text) else {
        return Response::error("Bad Request: Invalid JSON payload", 400)
          .unwrap()
          .with_cors(&cors);
      };

      // One definition of valid, shared with the form that produced this
      // (capsules::contact::validate) -- including the honeypot and the
      // fill-time floor, so no abuse control here can be one the client
      // knows nothing about or vice versa.
      if let Err(rejection) = capsules::contact::validate(&payload) {
        let status = rejection.status();
        if status < 400 {
          // The honeypot. Answering exactly like a success is the point:
          // telling a script which control caught it tells it what to
          // change. Nothing is stored and nothing is emailed.
          console_log!("contact: honeypot tripped, submission dropped");
          return Response::ok("{}")
            .unwrap()
            .with_status(status)
            .with_cors(&cors);
        }
        return Response::error(rejection.message(), status)
          .unwrap()
          .with_cors(&cors);
      }

      if json_holds_nul(&body_text) {
        return Response::error(NUL_REFUSED, 400)
          .unwrap()
          .with_cors(&cors);
      }

      // Turnstile comes after the local checks, not before them: a token
      // is single-use, so spending it on a submission a field error is
      // about to bounce would make the corrected resend fail as well, and
      // the honeypot's silent 202 stays silent instead of becoming a 403
      // that names the control that fired. No secret configured means the
      // check passes (see `verify_turnstile`); with one, anything short of
      // Cloudflare vouching for the token is a 403 -- never 401, the
      // dashboard's sign-out signal -- and Cloudflare being unreachable is
      // a 503, since that says nothing about the sender.
      match verify_turnstile(
        &ctx.env,
        payload.turnstile_token.as_deref(),
        client_ip.as_deref(),
      )
      .await
      {
        TurnstileVerdict::Passed => {}
        TurnstileVerdict::Refused => {
          return Response::error(
            "Forbidden: could not confirm that this message came from a person",
            403,
          )
          .unwrap()
          .with_cors(&cors);
        }
        TurnstileVerdict::Unavailable => {
          return Response::error(
            "Service Unavailable: verification is temporarily unavailable",
            503,
          )
          .unwrap()
          .with_cors(&cors);
        }
      }

      // Optional session, same as /feedback: a signed-out visitor's
      // enquiry is stored without an identity, and a failed session check
      // is never a 401.
      let user_id = require_auth_session(&req, &ctx.env)
        .await
        .ok()
        .and_then(|auth| uuid::Uuid::parse_str(&auth.user_id).ok());

      get_db!(ctx.env, client, &cors);
      let Ok(submission_id) = store_contact_submission(&client, &payload, user_id).await else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };

      let (subject, text) =
        capsules::format_contact_email(&payload, time::OffsetDateTime::now_utc());

      // Fire-and-log, same convention as every other notification path.
      // Safe to be best-effort only because the row above is not: the
      // enquiry is already durable, and `notified_at` stays NULL until a
      // send actually succeeds.
      notify_contact_submission(&ctx.env, &client, submission_id, &subject, &text).await;

      Response::ok("{}").unwrap().with_status(202).with_cors(&cors)
    })
    // --- Error Reporting Routes ---
    // Ingest for the dashboard's crash/error reports (docs/api.md "Error
    // reporting"). Two content types, and the split carries the identity
    // policy: `text/plain` is what `sendBeacon` can send from a dying wasm
    // module without a CORS preflight -- but text/plain is CORS-safelisted,
    // so ANY page on the internet can POST it here cross-origin with
    // cookies attached; that branch therefore never resolves a session and
    // its envelope rejects unknown fields, making automatic reports
    // anonymous by construction. `application/json` is not safelisted --
    // the preflight gates it to ROOT_URL -- so it alone may carry the
    // identified manual note, with identity resolved from the session and
    // never from the body.
    .post_async("/errors", |mut req, ctx: RouteContext<()>| async move {
      let cors = build_cors(&ctx.env, &req);

      // Cloudflare's rate-limiter binding, keyed on the connecting
      // address; the key is checked and discarded, never stored. Over the
      // limit answers 429 -- and never 401, because the dashboard treats
      // 401 as "session gone" and signs the tab out, which must not happen
      // to someone mid-bug-report. A limiter fault fails open: dropping
      // real crash reports costs more than a window of unthrottled junk.
      match ctx.env.rate_limiter("ERROR_INGEST_LIMITER") {
        Ok(limiter) => {
          let key = req
            .headers()
            .get("CF-Connecting-IP")
            .ok()
            .flatten()
            .unwrap_or_default();
          match limiter.limit(key).await {
            Ok(outcome) if !outcome.success => {
              return Response::error("Too Many Requests", 429)
                .unwrap()
                .with_cors(&cors);
            }
            Ok(_) => {}
            Err(e) => console_error!("error ingest: rate limiter check failed (failing open): {e}"),
          }
        }
        Err(e) => {
          console_error!("error ingest: rate limiter binding unavailable (failing open): {e}")
        }
      }

      let content_type = req
        .headers()
        .get("Content-Type")
        .ok()
        .flatten()
        .map(|v| v.to_ascii_lowercase())
        .unwrap_or_default();
      let is_json = content_type.starts_with("application/json");
      let is_text = content_type.starts_with("text/plain");
      if !is_json && !is_text {
        return Response::error(
          "Bad Request: Content-Type must be text/plain or application/json",
          400,
        )
        .unwrap()
        .with_cors(&cors);
      }

      let Ok(body_text) = req.text().await else {
        return Response::error("Bad Request: Failed to read body", 400)
          .unwrap()
          .with_cors(&cors);
      };
      if body_text.len() > capsules::MAX_ERROR_REPORT_BYTES {
        return Response::error("Payload Too Large: report exceeds size cap", 413)
          .unwrap()
          .with_cors(&cors);
      }

      let (report, user_id, note) = if is_json {
        let Ok(payload) = serde_json::from_str::<capsules::ErrorNoteRequest>(&body_text) else {
          return Response::error("Bad Request: Invalid JSON payload", 400)
            .unwrap()
            .with_cors(&cors);
        };
        let note = payload.note.trim().to_string();
        if note.is_empty() {
          return Response::error("Bad Request: 'note' cannot be empty", 400)
            .unwrap()
            .with_cors(&cors);
        }
        if note.len() > capsules::MAX_FEEDBACK_MESSAGE_BYTES {
          return Response::error("Payload Too Large: 'note' exceeds size cap", 413)
            .unwrap()
            .with_cors(&cors);
        }
        // Optional session, same as /feedback: a signed-out visitor's note
        // is stored anonymously; a failed session check is never a 401.
        let user_id = require_auth_session(&req, &ctx.env)
          .await
          .ok()
          .and_then(|auth| uuid::Uuid::parse_str(&auth.user_id).ok());
        (payload.report, user_id, Some(note))
      } else {
        // Anonymous automatic branch: structurally cookie-blind -- no code
        // path here reads the session, and `ErrorReport`'s
        // deny_unknown_fields makes a body claiming an identity fail to
        // parse rather than be partially honored.
        let Ok(report) = serde_json::from_str::<capsules::ErrorReport>(&body_text) else {
          return Response::error("Bad Request: Invalid report payload", 400)
            .unwrap()
            .with_cors(&cors);
        };
        (report, None, None)
      };

      if json_holds_nul(&body_text) {
        return Response::error(NUL_REFUSED, 400)
          .unwrap()
          .with_cors(&cors);
      }

      get_db!(ctx.env, client, &cors);
      let Ok(()) = ingest_error_report(&ctx.env, &client, &report, user_id, note.as_deref()).await
      else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };

      Response::ok("{}").unwrap().with_status(202).with_cors(&cors)
    })
    // Erasure of the caller's identified report rows -- the automatic rows
    // never carried an identity to erase. The manual account-deletion
    // runbook runs the same statement directly (see the migration file).
    .delete_async("/errors", |req, ctx: RouteContext<()>| async move {
      let cors = build_cors(&ctx.env, &req);
      let Ok(auth) = require_auth_session(&req, &ctx.env).await else {
        return Response::error("Unauthorized", 401)
          .unwrap()
          .with_cors(&cors);
      };
      let Ok(user_uuid) = uuid::Uuid::parse_str(&auth.user_id) else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };

      get_db!(ctx.env, client, &cors);
      let Ok(deleted) = erase_user_error_reports(&client, &user_uuid).await else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };

      Response::from_json(&serde_json::json!({ "deleted": deleted }))
        .unwrap()
        .with_cors(&cors)
    })
    // --- Dashboard State Routes ---
    // Opaque per-account preference documents, keyed by scope. Scoped to
    // the caller's own Kratos identity and nothing else: there is no id in
    // the path to authorize against, which is why these are the only
    // dashboard routes with no role check beyond a live session.
    .get_async(
      "/dashboard-state/:scope_key",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(auth) = require_auth_session(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        let Ok(user_uuid) = uuid::Uuid::parse_str(&auth.user_id) else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(scope_key) = ctx.param("scope_key").filter(|k| valid_scope_key(k)).cloned() else {
          return Response::error("Bad Request: invalid scope key", 400)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);
        let Ok(entry) = load_dashboard_state(&client, &user_uuid, &scope_key).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(entry) = entry else {
          return Response::error("Not Found", 404).unwrap().with_cors(&cors);
        };

        Response::from_json(&entry)?.with_cors(&cors)
      },
    )
    .put_async(
      "/dashboard-state/:scope_key",
      |mut req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(auth) = require_auth_session(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        let Ok(user_uuid) = uuid::Uuid::parse_str(&auth.user_id) else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(scope_key) = ctx.param("scope_key").filter(|k| valid_scope_key(k)).cloned() else {
          return Response::error("Bad Request: invalid scope key", 400)
            .unwrap()
            .with_cors(&cors);
        };

        // The body is the document itself, not a wrapper around it -- the
        // platform stores it verbatim and never looks inside.
        let Ok(value) = req.text().await else {
          return Response::error("Bad Request: unreadable body", 400)
            .unwrap()
            .with_cors(&cors);
        };
        if value.len() > MAX_DASHBOARD_STATE_BYTES {
          return Response::error("Payload Too Large: document exceeds size cap", 413)
            .unwrap()
            .with_cors(&cors);
        }
        if serde_json::from_str::<serde_json::Value>(&value).is_err() {
          return Response::error("Bad Request: body is not JSON", 400)
            .unwrap()
            .with_cors(&cors);
        }

        if json_holds_nul(&value) {
          return Response::error(NUL_REFUSED, 400)
            .unwrap()
            .with_cors(&cors);
        }

        get_db!(ctx.env, client, &cors);
        let Ok(stored) = store_dashboard_state(&client, &user_uuid, &scope_key, &value).await
        else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(stored) = stored else {
          return Response::error("Bad Request: too many saved dashboard scopes", 400)
            .unwrap()
            .with_cors(&cors);
        };

        Response::from_json(&stored)?.with_cors(&cors)
      },
    )
    .delete_async(
      "/dashboard-state/:scope_key",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(auth) = require_auth_session(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        let Ok(user_uuid) = uuid::Uuid::parse_str(&auth.user_id) else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(scope_key) = ctx.param("scope_key").filter(|k| valid_scope_key(k)).cloned() else {
          return Response::error("Bad Request: invalid scope key", 400)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);
        if delete_dashboard_state(&client, &user_uuid, &scope_key)
          .await
          .is_err()
        {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        }

        Response::empty()?.with_status(204).with_cors(&cors)
      },
    )
    // --- Dashboards ---
    // Named pages of widgets, personal or an organization's. A layout holds only references,
    // so these routes guard the layout and nothing else: every widget reads its data through
    // the routes above with the viewer's own session. A dashboard the caller cannot see is a
    // 404, never a 401, which would sign the tab out.
    .get_async("/dashboards", |req, ctx: RouteContext<()>| async move {
      let cors = build_cors(&ctx.env, &req);
      let Ok(principal) = require_principal(&req, &ctx.env).await else {
        return Response::error("Unauthorized", 401)
          .unwrap()
          .with_cors(&cors);
      };
      let Ok(caller) = uuid::Uuid::parse_str(&principal.user_id) else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };
      let org_ids: Vec<uuid::Uuid> = principal.org_roles.iter().map(|e| e.id).collect();

      get_db!(ctx.env, client, &cors);
      let Ok(mut summaries) = list_dashboards(&client, &caller, &org_ids).await else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };
      for summary in &mut summaries {
        let role = summary.org_id.and_then(|org| principal.org_role(&org));
        summary.can_edit = matches!(
          dashboard_access(summary.user_id, summary.org_id, &caller, role),
          DashboardAccess::Edit
        );
      }

      Response::from_json(&summaries)?.with_cors(&cors)
    })
    .post_async("/dashboards", |mut req, ctx: RouteContext<()>| async move {
      let cors = build_cors(&ctx.env, &req);
      let Ok(principal) = require_principal(&req, &ctx.env).await else {
        return Response::error("Unauthorized", 401)
          .unwrap()
          .with_cors(&cors);
      };
      let Ok(caller) = uuid::Uuid::parse_str(&principal.user_id) else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };
      let payload = match dashboard_body::<DashboardCreateRequest>(&mut req).await {
        Ok(payload) => payload,
        Err((message, status)) => {
          return Response::error(message, status).unwrap().with_cors(&cors);
        }
      };
      let name = match normalize_dashboard_name(&payload.name) {
        Ok(name) => name,
        Err(rejection) => {
          return Response::error(rejection.message(), 400)
            .unwrap()
            .with_cors(&cors);
        }
      };
      let owner = match payload.org_id {
        None => DashboardOwner::Personal(caller),
        Some(org) => {
          let role = principal.org_role(&org);
          if dashboard_access(None, Some(org), &caller, role) != DashboardAccess::Edit {
            // Roles come through Hyperdrive's cache, so a role or org made in the last minute
            // can still be refused here.
            return Response::error(
              "Forbidden: only an organization's owners, admins and members create its \
               dashboards. A role or organization made in the last minute can take that long to count.",
              403,
            )
            .unwrap()
            .with_cors(&cors);
          }
          DashboardOwner::Org(org)
        }
      };
      let layout_json = match stored_layout(&payload.layout.unwrap_or_default()) {
        Ok(json) => json,
        Err((message, status)) => {
          return Response::error(message, status).unwrap().with_cors(&cors);
        }
      };

      if holds_nul(&name) || json_holds_nul(&layout_json) {
        return Response::error(NUL_REFUSED, 400)
          .unwrap()
          .with_cors(&cors);
      }

      get_db!(ctx.env, client, &cors);
      let Ok(created) = create_dashboard(&client, owner, &caller, &name, &layout_json).await else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };
      let Some(created) = created else {
        return Response::error(DASHBOARD_CAP_MESSAGE, 400)
          .unwrap()
          .with_cors(&cors);
      };
      dashboard_created(&principal, &caller, created, &cors)
    })
    .get_async(
      "/dashboards/:dashboard_id",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        let Ok(caller) = uuid::Uuid::parse_str(&principal.user_id) else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(id) = ctx
          .param("dashboard_id")
          .and_then(|id| uuid::Uuid::parse_str(id).ok())
        else {
          return Response::error("Not Found", 404).unwrap().with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);
        let Ok(stored) = load_dashboard(&client, &id).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let Some((dashboard, DashboardAccess::View | DashboardAccess::Edit)) =
          stored.map(|d| resolve_dashboard_access(&principal, &caller, d))
        else {
          return Response::error("Not Found", 404).unwrap().with_cors(&cors);
        };

        Response::from_json(&dashboard)?.with_cors(&cors)
      },
    )
    .put_async(
      "/dashboards/:dashboard_id",
      |mut req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        let Ok(caller) = uuid::Uuid::parse_str(&principal.user_id) else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(id) = ctx
          .param("dashboard_id")
          .and_then(|id| uuid::Uuid::parse_str(id).ok())
        else {
          return Response::error("Not Found", 404).unwrap().with_cors(&cors);
        };
        let payload = match dashboard_body::<DashboardUpdateRequest>(&mut req).await {
          Ok(payload) => payload,
          Err((message, status)) => {
            return Response::error(message, status).unwrap().with_cors(&cors);
          }
        };

        get_db!(ctx.env, client, &cors);
        let Ok(stored) = load_dashboard(&client, &id).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        match stored.map(|d| resolve_dashboard_access(&principal, &caller, d)) {
          Some((stored, DashboardAccess::Edit)) if stored.unreadable => {
            return Response::error(DASHBOARD_UNREADABLE_MESSAGE, 500)
              .unwrap()
              .with_cors(&cors);
          }
          Some((_, DashboardAccess::Edit)) => {}
          Some((_, DashboardAccess::View)) => {
            return Response::error(
              "Forbidden: only an organization's owners and admins edit its dashboards",
              403,
            )
            .unwrap()
            .with_cors(&cors);
          }
          _ => return Response::error("Not Found", 404).unwrap().with_cors(&cors),
        }

        let name = match normalize_dashboard_name(&payload.name) {
          Ok(name) => name,
          Err(rejection) => {
            return Response::error(rejection.message(), 400)
              .unwrap()
              .with_cors(&cors);
          }
        };
        let layout_json = match stored_layout(&payload.layout) {
          Ok(json) => json,
          Err((message, status)) => {
            return Response::error(message, status).unwrap().with_cors(&cors);
          }
        };

        if holds_nul(&payload) {
          return Response::error(NUL_REFUSED, 400)
            .unwrap()
            .with_cors(&cors);
        }

        let Ok(updated) =
          update_dashboard(&client, &id, payload.revision, &name, &layout_json).await
        else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        if let Some(updated) = updated {
          let (dashboard, _) = resolve_dashboard_access(&principal, &caller, updated);
          return Response::from_json(&dashboard)?.with_cors(&cors);
        }

        // Someone saved since this tab loaded: answer what is stored, so the page can show it
        // rather than write over it.
        let Ok(current) = load_dashboard(&client, &id).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(current) = current else {
          return Response::error("Not Found", 404).unwrap().with_cors(&cors);
        };
        let (dashboard, _) = resolve_dashboard_access(&principal, &caller, current);
        Response::from_json(&dashboard)?
          .with_status(409)
          .with_cors(&cors)
      },
    )
    .delete_async(
      "/dashboards/:dashboard_id",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        let Ok(caller) = uuid::Uuid::parse_str(&principal.user_id) else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(id) = ctx
          .param("dashboard_id")
          .and_then(|id| uuid::Uuid::parse_str(id).ok())
        else {
          return Response::error("Not Found", 404).unwrap().with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);
        let Ok(stored) = load_dashboard(&client, &id).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        match stored.map(|d| resolve_dashboard_access(&principal, &caller, d)) {
          Some((_, DashboardAccess::Edit)) => {}
          Some((_, DashboardAccess::View)) => {
            return Response::error(
              "Forbidden: only an organization's owners and admins delete its dashboards",
              403,
            )
            .unwrap()
            .with_cors(&cors);
          }
          _ => return Response::error("Not Found", 404).unwrap().with_cors(&cors),
        }

        if delete_dashboard(&client, &id).await.is_err() {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        }
        Response::empty()?.with_status(204).with_cors(&cors)
      },
    )
    .post_async(
      "/dashboards/:dashboard_id/copy",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(principal) = require_principal(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };
        let Ok(caller) = uuid::Uuid::parse_str(&principal.user_id) else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(id) = ctx
          .param("dashboard_id")
          .and_then(|id| uuid::Uuid::parse_str(id).ok())
        else {
          return Response::error("Not Found", 404).unwrap().with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);
        let Ok(stored) = load_dashboard(&client, &id).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let Some((source, DashboardAccess::View | DashboardAccess::Edit)) =
          stored.map(|d| resolve_dashboard_access(&principal, &caller, d))
        else {
          return Response::error("Not Found", 404).unwrap().with_cors(&cors);
        };

        // A stored layout passed validation when it was written, so one that fails it now, or
        // does not parse, is this server's to fix, not the caller's.
        let layout_json = match stored_layout(&source.layout) {
          Ok(json) if !source.unreadable => json,
          _ => {
            return Response::error(DASHBOARD_UNREADABLE_MESSAGE, 500)
              .unwrap()
              .with_cors(&cors);
          }
        };
        let name = copy_name(&source.name);
        let Ok(created) = create_dashboard(
          &client,
          DashboardOwner::Personal(caller),
          &caller,
          &name,
          &layout_json,
        )
        .await
        else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(created) = created else {
          return Response::error(DASHBOARD_CAP_MESSAGE, 400)
            .unwrap()
            .with_cors(&cors);
        };
        dashboard_created(&principal, &caller, created, &cors)
      },
    )
    // --- Terms assent ---
    // The record the liability cap, the forum clause and the incorporated
    // DPA are relied on against: version, account and time, all stamped by
    // the server. Neither route answers 401 for anything but a session that
    // no longer resolves -- the dashboard reads 401 as "signed out".
    .get_async("/account/terms", |req, ctx: RouteContext<()>| async move {
      let cors = build_cors(&ctx.env, &req);
      let Ok(auth) = require_auth_session(&req, &ctx.env).await else {
        return Response::error("Unauthorized", 401)
          .unwrap()
          .with_cors(&cors);
      };
      let Ok(user_uuid) = uuid::Uuid::parse_str(&auth.user_id) else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };

      get_db!(ctx.env, client, &cors);
      terms_assent_response(&client, &user_uuid, &cors).await
    })
    // Empty body on purpose: a client that could name its own source could
    // claim a surface whose wording we cannot produce. The gate is the only
    // thing this route records.
    .post_async("/account/terms", |req, ctx: RouteContext<()>| async move {
      let cors = build_cors(&ctx.env, &req);
      let Ok(auth) = require_auth_session(&req, &ctx.env).await else {
        return Response::error("Unauthorized", 401)
          .unwrap()
          .with_cors(&cors);
      };
      let Ok(user_uuid) = uuid::Uuid::parse_str(&auth.user_id) else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };

      get_db!(ctx.env, client, &cors);
      if record_terms_assent(&client, user_uuid, ConsentSource::Gate, None)
        .await
        .is_err()
      {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      }

      // Read back rather than assume: the row carries the database's clock,
      // not this isolate's, and the statement is uncacheable, so it reflects
      // the insert above. The client takes this body as the new state and
      // never refetches.
      terms_assent_response(&client, &user_uuid, &cors).await
    })
    // --- Organization Routes ---
    // Shared-org access for teams: individual Kratos accounts, org-level
    // RBAC, membership-row revocation. Authorization funnels through
    // helpers/orgs.rs::org_role_of + the per-route minimum-role rules
    // below; the full permission matrix lives in docs/api.md's
    // "Organizations" section. Member listing is part of GET /orgs/:org_id
    // (no separate members GET).
    .post_async("/orgs", |mut req, ctx: RouteContext<()>| async move {
      let cors = build_cors(&ctx.env, &req);
      let Ok(auth) = require_auth_session(&req, &ctx.env).await else {
        return Response::error("Unauthorized", 401)
          .unwrap()
          .with_cors(&cors);
      };

      let Ok(payload) = req.json::<OrganizationCreateRequest>().await else {
        return Response::error("Bad Request: Invalid JSON payload", 400)
          .unwrap()
          .with_cors(&cors);
      };

      if payload.name.trim().is_empty() {
        return Response::error("Bad Request: organization name cannot be empty", 400)
          .unwrap()
          .with_cors(&cors);
      }

      get_db!(ctx.env, client, &cors);
      // The org insert runs in a transaction, which needs the client
      // mutably; the details write below then reuses the same connection.
      let mut client = client;

      // Organization-count entitlement. Counts the organizations this
      // person already owns, so being a member of somebody else's spends
      // none of their own allowance.
      if let EntitlementCap::Refuse(message) = check_org_cap(&client, &auth.user_id).await {
        return Response::error(message, 403).unwrap().with_cors(&cors);
      }

      if holds_nul(&payload) {
        return Response::error(NUL_REFUSED, 400)
          .unwrap()
          .with_cors(&cors);
      }

      // Business details are optional here, and settled BEFORE the org is
      // inserted: a VAT ID that VIES definitively rejects should refuse the
      // whole creation rather than leave an org behind carrying a number we
      // already know is wrong. A VIES outage is not a rejection -- the plan
      // comes back `pending` and the sweep finishes the job.
      //
      // After the entitlement gate, not before it: a request that is going
      // to be refused anyway must not spend a VIES call, which would also
      // make org creation a VAT-lookup oracle for anyone past their cap.
      let details_request = OrganizationBusinessDetailsRequest {
        business_name: payload.business_name.clone(),
        tax_id: payload.tax_id.clone(),
        tax_id_type: payload.tax_id_type,
      };
      let plan = match plan_business_details(&details_request).await {
        Ok(plan) => plan,
        Err(message) => return Response::error(message, 400).unwrap().with_cors(&cors),
      };

      if !plan.is_empty() && ensure_business_details_columns(&client).await.is_err() {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      }

      let Ok(org) = create_organization(
        &mut client,
        &auth.user_id,
        auth.email.as_deref(),
        payload.name.trim(),
      )
      .await
      else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };

      // Best-effort, and deliberately so: the org exists and the caller
      // owns it, so failing the whole creation over a details write would
      // strand them with an org they were told they do not have. A failure
      // here leaves the details blank and editable.
      if !plan.is_empty()
        && let Err(e) = write_business_details(&client, &org.id, &plan).await
      {
        console_error!("Failed to store business details on new org {}: {e}", org.id);
      }

      let headers = Headers::new();
      if headers.set("Location", &format!("/orgs/{}", org.id)).is_err() {
        console_error!("Failed to set Location header for org {}", org.id);
      }

      Response::from_json(&org)?
        .with_status(201)
        .with_headers(headers)
        .with_cors(&cors)
    })
    .get_async("/orgs", |req, ctx: RouteContext<()>| async move {
      let cors = build_cors(&ctx.env, &req);
      let Ok(auth) = require_auth_session(&req, &ctx.env).await else {
        return Response::error("Unauthorized", 401)
          .unwrap()
          .with_cors(&cors);
      };

      get_db!(ctx.env, client, &cors);

      let Ok(orgs) = list_user_organizations(&client, &auth.user_id).await else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };

      Response::from_json(&orgs)?.with_cors(&cors)
    })
    .get_async("/orgs/:org_id", |req, ctx: RouteContext<()>| async move {
      let cors = build_cors(&ctx.env, &req);
      let Ok(auth) = require_auth_session(&req, &ctx.env).await else {
        return Response::error("Unauthorized", 401)
          .unwrap()
          .with_cors(&cors);
      };

      let Some(org_id) = ctx
        .param("org_id")
        .and_then(|s| uuid::Uuid::parse_str(s).ok())
      else {
        return Response::error("Bad Request: invalid organization id", 400)
          .unwrap()
          .with_cors(&cors);
      };

      get_db!(ctx.env, client, &cors);

      let Ok(caller_role) = org_role_of(&client, &org_id, &auth.user_id).await else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };
      let Some(caller_role) = caller_role else {
        return Response::error("Forbidden: not a member of this organization", 403)
          .unwrap()
          .with_cors(&cors);
      };

      let Ok(Some(organization)) = get_organization(&client, &org_id).await else {
        return Response::error("Not Found", 404).unwrap().with_cors(&cors);
      };

      let Ok(mut members) = list_org_members(&client, &org_id).await else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };
      if caller_role == OrgRole::Viewer {
        members.retain(|member| member.user_id.to_string() == auth.user_id);
      }

      // Pending invites are management-level information (they carry
      // invited addresses) -- plain members see an empty list.
      let invites = if caller_role.is_manager() {
        let Ok(invites) = list_org_invites(&client, &org_id).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        invites
      } else {
        Vec::new()
      };

      Response::from_json(&OrganizationDetail {
        organization,
        caller_role,
        members,
        invites,
      })?
      .with_cors(&cors)
    })
    .put_async("/orgs/:org_id", |mut req, ctx: RouteContext<()>| async move {
      let cors = build_cors(&ctx.env, &req);
      let Ok(auth) = require_auth_session(&req, &ctx.env).await else {
        return Response::error("Unauthorized", 401)
          .unwrap()
          .with_cors(&cors);
      };

      let Some(org_id) = ctx
        .param("org_id")
        .and_then(|s| uuid::Uuid::parse_str(s).ok())
      else {
        return Response::error("Bad Request: invalid organization id", 400)
          .unwrap()
          .with_cors(&cors);
      };

      let Ok(payload) = req.json::<OrganizationUpdateRequest>().await else {
        return Response::error("Bad Request: Invalid JSON payload", 400)
          .unwrap()
          .with_cors(&cors);
      };

      let name = payload.name.as_deref().map(str::trim);
      if name.is_some_and(str::is_empty) {
        return Response::error("Bad Request: organization name cannot be empty", 400)
          .unwrap()
          .with_cors(&cors);
      }

      // Stored canonical, so what comes back out matches the zone list
      // the dashboard offers and the emails can look it up again.
      let timezone = match payload.timezone.as_deref() {
        Some(raw) => match canonical_timezone(raw) {
          Some(canonical) => Some(canonical),
          None => {
            return Response::error(
              "Bad Request: unknown timezone, expected an IANA zone name such as America/New_York",
              400,
            )
            .unwrap()
            .with_cors(&cors);
          }
        },
        None => None,
      };

      if name.is_none() && timezone.is_none() {
        return Response::error("Bad Request: no organization fields to update", 400)
          .unwrap()
          .with_cors(&cors);
      }

      get_db!(ctx.env, client, &cors);

      let Ok(caller_role) = org_role_of(&client, &org_id, &auth.user_id).await else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };
      if !caller_role.is_some_and(|r| r.is_manager()) {
        return Response::error(
          "Forbidden: only owners/admins can change an organization's settings",
          403,
        )
        .unwrap()
        .with_cors(&cors);
      }

      if holds_nul(&payload) {
        return Response::error(NUL_REFUSED, 400)
          .unwrap()
          .with_cors(&cors);
      }

      let Ok(org) = update_organization(&client, &org_id, name, timezone.as_deref()).await else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };

      Response::from_json(&org)?.with_cors(&cors)
    })
    .delete_async("/orgs/:org_id", |req, ctx: RouteContext<()>| async move {
      let cors = build_cors(&ctx.env, &req);
      let Ok(auth) = require_auth_session(&req, &ctx.env).await else {
        return Response::error("Unauthorized", 401)
          .unwrap()
          .with_cors(&cors);
      };

      let Some(org_id) = ctx
        .param("org_id")
        .and_then(|s| uuid::Uuid::parse_str(s).ok())
      else {
        return Response::error("Bad Request: invalid organization id", 400)
          .unwrap()
          .with_cors(&cors);
      };

      get_db!(ctx.env, client, &cors);

      let Ok(caller_role) = org_role_of(&client, &org_id, &auth.user_id).await else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };
      if caller_role != Some(OrgRole::Owner) {
        return Response::error("Forbidden: only an owner can delete an organization", 403)
          .unwrap()
          .with_cors(&cors);
      }

      // Under the org's billing lock, so no checkout can start between the billing check and
      // the delete (see billing_guard).
      let mut client = client;
      let Ok(tx) = rule_store::begin(&mut client).await else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };
      let body = match delete_org_guarded(&tx, &ctx.env, &org_id).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(refused)) => Err(Some(refused)),
        Err(_) => Err(None),
      };
      let ended = rule_store::end(tx, body, |e| {
        console_error!("Org delete commit error: {e}");
        None
      })
      .await;
      match ended {
        Ok(()) => Response::empty()?.with_cors(&cors),
        Err(Some((status, message))) => Response::error(message, status)
          .unwrap()
          .with_cors(&cors),
        Err(None) => Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors),
      }
    })
    .put_async(
      "/orgs/:org_id/members/:user_id",
      |mut req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(auth) = require_auth_session(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };

        let Some(org_id) = ctx
          .param("org_id")
          .and_then(|s| uuid::Uuid::parse_str(s).ok())
        else {
          return Response::error("Bad Request: invalid organization id", 400)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(target_user) = ctx
          .param("user_id")
          .and_then(|s| uuid::Uuid::parse_str(s).ok())
        else {
          return Response::error("Bad Request: invalid user id", 400)
            .unwrap()
            .with_cors(&cors);
        };

        let Ok(payload) = req.json::<OrganizationMemberRoleUpdateRequest>().await else {
          return Response::error("Bad Request: Invalid JSON payload", 400)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);

        // An admin's reach stops at owners, both ways: `change_member_role`
        // refuses one who changes an owner's role or makes someone an owner.
        let Ok(caller_role) = org_role_of(&client, &org_id, &auth.user_id).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(caller_role) = caller_role.filter(OrgRole::is_manager) else {
          return Response::error("Forbidden: only owners/admins can change member roles", 403)
            .unwrap()
            .with_cors(&cors);
        };

        let Ok(outcome) =
          change_member_role(client, &org_id, &target_user, payload.role, caller_role).await
        else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        match outcome {
          Ok(member) => Response::from_json(&member)?.with_cors(&cors),
          Err(msg) if msg.starts_with("Not Found") => {
            Response::error(msg, 404).unwrap().with_cors(&cors)
          }
          Err(msg) if msg.starts_with("Forbidden") => {
            Response::error(msg, 403).unwrap().with_cors(&cors)
          }
          Err(msg) => Response::error(msg, 409).unwrap().with_cors(&cors),
        }
      },
    )
    .delete_async(
      "/orgs/:org_id/members/:user_id",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(auth) = require_auth_session(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };

        let Some(org_id) = ctx
          .param("org_id")
          .and_then(|s| uuid::Uuid::parse_str(s).ok())
        else {
          return Response::error("Bad Request: invalid organization id", 400)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(target_user) = ctx
          .param("user_id")
          .and_then(|s| uuid::Uuid::parse_str(s).ok())
        else {
          return Response::error("Bad Request: invalid user id", 400)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);

        let Ok(caller_role) = org_role_of(&client, &org_id, &auth.user_id).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(caller_role) = caller_role else {
          return Response::error("Forbidden: not a member of this organization", 403)
            .unwrap()
            .with_cors(&cors);
        };

        // Removal rules (docs/api.md matrix): anyone may remove
        // THEMSELVES (leave); owners may remove anyone; admins may remove
        // members/admins but never owners. Last-owner protection is
        // enforced inside remove_member regardless of who asks.
        let is_self = auth.user_id == target_user.to_string();
        if !is_self {
          if !caller_role.is_manager() {
            return Response::error("Forbidden: only owners/admins can remove members", 403)
              .unwrap()
              .with_cors(&cors);
          }
          if caller_role == OrgRole::Admin {
            let Ok(target_role) = org_role_of(&client, &org_id, &target_user.to_string()).await
            else {
              return Response::error("Internal Server Error", 500)
                .unwrap()
                .with_cors(&cors);
            };
            if target_role == Some(OrgRole::Owner) {
              return Response::error("Forbidden: admins cannot remove owners", 403)
                .unwrap()
                .with_cors(&cors);
            }
          }
        }

        let Ok(outcome) = remove_member(client, &org_id, &target_user).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        match outcome {
          Ok(()) => Response::empty()?.with_cors(&cors),
          Err(msg) if msg.starts_with("Not Found") => {
            Response::error(msg, 404).unwrap().with_cors(&cors)
          }
          Err(msg) => Response::error(msg, 409).unwrap().with_cors(&cors),
        }
      },
    )
    .post_async(
      "/orgs/:org_id/invites",
      |mut req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(auth) = require_auth_session(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };

        let Some(org_id) = ctx
          .param("org_id")
          .and_then(|s| uuid::Uuid::parse_str(s).ok())
        else {
          return Response::error("Bad Request: invalid organization id", 400)
            .unwrap()
            .with_cors(&cors);
        };

        let Ok(payload) = req.json::<OrganizationInviteCreateRequest>().await else {
          return Response::error("Bad Request: Invalid JSON payload", 400)
            .unwrap()
            .with_cors(&cors);
        };

        let email = payload.email.trim().to_lowercase();
        if !email.contains('@') {
          return Response::error("Bad Request: invalid invite email address", 400)
            .unwrap()
            .with_cors(&cors);
        }

        get_db!(ctx.env, client, &cors);

        let Ok(caller_role) = org_role_of(&client, &org_id, &auth.user_id).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(caller_role) = caller_role else {
          return Response::error("Forbidden: not a member of this organization", 403)
            .unwrap()
            .with_cors(&cors);
        };
        if !caller_role.is_manager() {
          return Response::error("Forbidden: only owners/admins can invite members", 403)
            .unwrap()
            .with_cors(&cors);
        }
        // Granting the owner role is itself owner-only, same rationale as
        // the role-change route above.
        if payload.role == OrgRole::Owner && caller_role != OrgRole::Owner {
          return Response::error("Forbidden: only an owner can invite another owner", 403)
            .unwrap()
            .with_cors(&cors);
        }

        let Ok(Some(organization)) = get_organization(&client, &org_id).await else {
          return Response::error("Not Found", 404).unwrap().with_cors(&cors);
        };

        // Seat entitlement, checked after authorization so a non-manager
        // learns they may not invite rather than how full the org is.
        // Pending invites count as spent seats -- see check_seat_cap.
        if let EntitlementCap::Refuse(message) = check_seat_cap(&client, &org_id).await {
          return Response::error(message, 403).unwrap().with_cors(&cors);
        }

        if holds_nul(&payload) {
          return Response::error(NUL_REFUSED, 400)
            .unwrap()
            .with_cors(&cors);
        }

        // After authorization, like the check for a NUL in any request.
        if email.chars().any(char::is_control) {
          return Response::error("Bad Request: invalid invite email address", 400)
            .unwrap()
            .with_cors(&cors);
        }

        let Ok((token, token_hash)) = mint_invite_token() else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        let Ok(invite) = create_invite(
          &client,
          &org_id,
          &email,
          payload.role,
          &auth.user_id,
          &token_hash,
        )
        .await
        else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        let invite_url = build_invite_url(&ctx.env, &token);

        // Best-effort delivery through Cloudflare Email Service; an
        // environment without the binding logs the link instead. Either way
        // the response below carries the token/URL once -- write-once,
        // same convention as device connector tokens.
        send_invite_email(
          &ctx.env,
          &email,
          &organization,
          auth.name.as_deref(),
          auth.email.as_deref(),
          payload.role,
          &invite_url,
          invite.expires_at,
        )
        .await;

        Response::from_json(&OrganizationInviteCreated {
          invite,
          token,
          invite_url,
        })?
        .with_status(201)
        .with_cors(&cors)
      },
    )
    .get_async(
      "/orgs/:org_id/invites",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(auth) = require_auth_session(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };

        let Some(org_id) = ctx
          .param("org_id")
          .and_then(|s| uuid::Uuid::parse_str(s).ok())
        else {
          return Response::error("Bad Request: invalid organization id", 400)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);

        let Ok(caller_role) = org_role_of(&client, &org_id, &auth.user_id).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        if !caller_role.is_some_and(|r| r.is_manager()) {
          return Response::error("Forbidden: only owners/admins can view invites", 403)
            .unwrap()
            .with_cors(&cors);
        }

        let Ok(invites) = list_org_invites(&client, &org_id).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        Response::from_json(&invites)?.with_cors(&cors)
      },
    )
    .delete_async(
      "/orgs/:org_id/invites/:invite_id",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(auth) = require_auth_session(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };

        let Some(org_id) = ctx
          .param("org_id")
          .and_then(|s| uuid::Uuid::parse_str(s).ok())
        else {
          return Response::error("Bad Request: invalid organization id", 400)
            .unwrap()
            .with_cors(&cors);
        };
        let Some(invite_id) = ctx
          .param("invite_id")
          .and_then(|s| uuid::Uuid::parse_str(s).ok())
        else {
          return Response::error("Bad Request: invalid invite id", 400)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);

        let Ok(caller_role) = org_role_of(&client, &org_id, &auth.user_id).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        if !caller_role.is_some_and(|r| r.is_manager()) {
          return Response::error("Forbidden: only owners/admins can revoke invites", 403)
            .unwrap()
            .with_cors(&cors);
        }

        let Ok(()) = revoke_invite(&client, &org_id, &invite_id).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        Response::empty()?.with_cors(&cors)
      },
    )
    // Deliberately NOT under /orgs/:org_id -- the accepting user knows only
    // the token, not the org id (and must not need to). See
    // helpers/orgs.rs::accept_invite for the tradeoff.
    .post_async("/invites/accept", |mut req, ctx: RouteContext<()>| async move {
      let cors = build_cors(&ctx.env, &req);
      let Ok(auth) = require_auth_session(&req, &ctx.env).await else {
        return Response::error("Unauthorized", 401)
          .unwrap()
          .with_cors(&cors);
      };

      let Ok(payload) = req.json::<OrganizationInviteAcceptRequest>().await else {
        return Response::error("Bad Request: Invalid JSON payload", 400)
          .unwrap()
          .with_cors(&cors);
      };

      if payload.token.trim().is_empty() {
        return Response::error("Bad Request: missing invite token", 400)
          .unwrap()
          .with_cors(&cors);
      }

      if holds_nul(&payload) {
        return Response::error(NUL_REFUSED, 400)
          .unwrap()
          .with_cors(&cors);
      }

      get_db!(ctx.env, client, &cors);

      let Ok(outcome) = accept_invite(
        client,
        payload.token.trim(),
        &auth.user_id,
        auth.email.as_deref(),
      )
      .await
      else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };

      match outcome {
        Ok(membership) => Response::from_json(&membership)?
          .with_status(201)
          .with_cors(&cors),
        Err(msg) if msg.starts_with("Not Found") => {
          Response::error(msg, 404).unwrap().with_cors(&cors)
        }
        Err(msg) => Response::error(msg, 409).unwrap().with_cors(&cors),
      }
    })
    // Stripe's delivery target. Unauthenticated by design -- the HMAC over
    // the raw body IS the authentication, so nothing here consults a Kratos
    // session or a device token. Registered as an exact path with no
    // trailing-slash variant: Stripe counts a 3xx as a failed delivery and
    // would retry for three days against a redirect.
    // --- Billing (org-scoped) ---
    // Read side is member-visible; the mutating session mints (checkout,
    // and portal below) are manager-only, same split as the rest of the
    // org surface. Stripe hosts every payment page -- these routes only
    // mint redirect URLs, so card data never touches this Worker.
    .get_async(
      "/orgs/:org_id/billing",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(auth) = require_auth_session(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };

        let Some(org_id) = ctx
          .param("org_id")
          .and_then(|s| uuid::Uuid::parse_str(s).ok())
        else {
          return Response::error("Bad Request: invalid organization id", 400)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);

        let Ok(caller_role) = org_role_of(&client, &org_id, &auth.user_id).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        if !caller_role.is_some_and(|r| r.is_manager()) {
          return Response::error("Forbidden: only owners/admins can view the plan", 403)
            .unwrap()
            .with_cors(&cors);
        }

        // Both ensures: the overview reads the billing columns AND the
        // usage table.
        if ensure_billing_tables(&client).await.is_err()
          || ensure_billing_usage_tables(&client).await.is_err()
        {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        }

        match load_org_billing_overview(&client, &org_id).await {
          Ok(Some(overview)) => Response::from_json(&overview)?.with_cors(&cors),
          Ok(None) => Response::error("Not Found: no such organization", 404)
            .unwrap()
            .with_cors(&cors),
          Err(_) => Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors),
        }
      },
    )
    .get_async(
      "/orgs/:org_id/activity",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(auth) = require_auth_session(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };

        let Some(org_id) = ctx
          .param("org_id")
          .and_then(|s| uuid::Uuid::parse_str(s).ok())
        else {
          return Response::error("Bad Request: invalid organization id", 400)
            .unwrap()
            .with_cors(&cors);
        };
        let Ok(query) = req.query::<ActivityQuery>() else {
          return Response::error("Bad Request: invalid 'before'", 400)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);

        let Ok(caller_role) = org_role_of(&client, &org_id, &auth.user_id).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        if !caller_role.is_some_and(|r| r.is_manager()) {
          return Response::error(
            "Forbidden: only owners/admins can read the activity record",
            403,
          )
          .unwrap()
          .with_cors(&cors);
        }

        let Ok(page) = read_activity(&client, &org_id, query.before).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let Ok(response) = Response::from_json(&page) else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        response.with_cors(&cors)
      },
    )
    .get_async(
      "/orgs/:org_id/notice",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(auth) = require_auth_session(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };

        let Some(org_id) = ctx
          .param("org_id")
          .and_then(|s| uuid::Uuid::parse_str(s).ok())
        else {
          return Response::error("Bad Request: invalid organization id", 400)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);

        let Ok(caller_role) = org_role_of(&client, &org_id, &auth.user_id).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        if caller_role.is_none() {
          return Response::error("Forbidden: not a member of this organization", 403)
            .unwrap()
            .with_cors(&cors);
        }

        if ensure_billing_tables(&client).await.is_err()
          || ensure_billing_usage_tables(&client).await.is_err()
        {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        }

        match load_org_billing_overview(&client, &org_id).await {
          Ok(Some(overview)) => Response::from_json(&OrganizationNotice {
            notice: overview.notice(),
          })?
          .with_cors(&cors),
          Ok(None) => Response::error("Not Found: no such organization", 404)
            .unwrap()
            .with_cors(&cors),
          Err(_) => Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors),
        }
      },
    )
    // --- Business details / tax identity ---
    // The org is the billing entity, so its tax registration lives here
    // rather than on the Kratos identity: one person can belong to two orgs
    // with two different registrations, and an identity trait could not
    // express that. Owners alone read and change it, as the rest of billing.
    .get_async(
      "/orgs/:org_id/business-details",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(auth) = require_auth_session(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };

        let Some(org_id) = ctx
          .param("org_id")
          .and_then(|s| uuid::Uuid::parse_str(s).ok())
        else {
          return Response::error("Bad Request: invalid organization id", 400)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);

        let Ok(caller_role) = org_role_of(&client, &org_id, &auth.user_id).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        if caller_role != Some(OrgRole::Owner) {
          return Response::error("Forbidden: only an owner can view billing details", 403)
            .unwrap()
            .with_cors(&cors);
        }

        if ensure_business_details_columns(&client).await.is_err() {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        }

        match load_business_details(&client, &org_id).await {
          Ok(Some(details)) => Response::from_json(&details)?.with_cors(&cors),
          Ok(None) => Response::error("Not Found: no such organization", 404)
            .unwrap()
            .with_cors(&cors),
          Err(_) => Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors),
        }
      },
    )
    .put_async(
      "/orgs/:org_id/business-details",
      |mut req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(auth) = require_auth_session(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };

        let Some(org_id) = ctx
          .param("org_id")
          .and_then(|s| uuid::Uuid::parse_str(s).ok())
        else {
          return Response::error("Bad Request: invalid organization id", 400)
            .unwrap()
            .with_cors(&cors);
        };

        let Ok(payload) = req.json::<OrganizationBusinessDetailsRequest>().await else {
          return Response::error("Bad Request: Invalid JSON payload", 400)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);

        let Ok(caller_role) = org_role_of(&client, &org_id, &auth.user_id).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        if caller_role != Some(OrgRole::Owner) {
          return Response::error(
            "Forbidden: only an owner can change billing details",
            403,
          )
          .unwrap()
          .with_cors(&cors);
        }

        if holds_nul(&payload) {
          return Response::error(NUL_REFUSED, 400)
            .unwrap()
            .with_cors(&cors);
        }

        // Authorization first, then the VIES call -- a non-member must not
        // be able to use this route as a free VAT-lookup oracle.
        let plan = match plan_business_details(&payload).await {
          Ok(plan) => plan,
          Err(message) => return Response::error(message, 400).unwrap().with_cors(&cors),
        };

        if ensure_business_details_columns(&client).await.is_err() {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        }

        match write_business_details(&client, &org_id, &plan).await {
          Ok(Some(details)) => Response::from_json(&details)?.with_cors(&cors),
          Ok(None) => Response::error("Not Found: no such organization", 404)
            .unwrap()
            .with_cors(&cors),
          Err(_) => Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors),
        }
      },
    )
    .post_async(
      "/orgs/:org_id/billing/checkout",
      |mut req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(auth) = require_auth_session(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };

        let Some(org_id) = ctx
          .param("org_id")
          .and_then(|s| uuid::Uuid::parse_str(s).ok())
        else {
          return Response::error("Bad Request: invalid organization id", 400)
            .unwrap()
            .with_cors(&cors);
        };

        let Ok(payload) = req.json::<BillingCheckoutRequest>().await else {
          return Response::error("Bad Request: Invalid JSON payload", 400)
            .unwrap()
            .with_cors(&cors);
        };
        if payload.plan == BillingPlan::Perch {
          return Response::error("Bad Request: the free tier is not purchasable", 400)
            .unwrap()
            .with_cors(&cors);
        }

        get_db!(ctx.env, client, &cors);

        let Ok(caller_role) = org_role_of(&client, &org_id, &auth.user_id).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        if caller_role != Some(OrgRole::Owner) {
          return Response::error("Forbidden: only an owner can manage billing", 403)
            .unwrap()
            .with_cors(&cors);
        }

        // A session that resolved but whose id will not parse is our bug,
        // not the caller's.
        let Ok(user_uuid) = uuid::Uuid::parse_str(&auth.user_id) else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        // Both of these sit above every Stripe call: we do not take money
        // against terms we cannot show were accepted, and a refusal must
        // happen before any Customer or Session object exists. 409 rather
        // than 401, which the dashboard reads as a lost session.
        let Ok(assent) = load_terms_assent(&client, &user_uuid).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        if assent.as_ref().map(|(version, _)| version.as_str()) != Some(TERMS_VERSION) {
          let mut message = String::with_capacity(63 + TERMS_VERSION.len());
          message.push_str("Conflict: accept the Terms of Service dated ");
          message.push_str(TERMS_VERSION);
          message.push_str(" before subscribing");
          return Response::error(message, 409).unwrap().with_cors(&cors);
        }
        // The organization is the one fact this assent carries that the
        // identity cannot reconstruct after an abandoned checkout: it is
        // the entity the buyer represents they may bind.
        if record_terms_assent(&client, user_uuid, ConsentSource::Checkout, Some(org_id))
          .await
          .is_err()
        {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        }

        // One uncacheable read for the customer id and the tax identity
        // (see load_org_billing_state): a registration saved a moment ago
        // decides the name a brand-new Customer is created under and what
        // is forwarded to Stripe before the session is minted.
        let state = match load_org_billing_state(&client, &org_id).await {
          Ok(Some(state)) => state,
          Ok(None) => {
            return Response::error("Not Found: no such organization", 404)
              .unwrap()
              .with_cors(&cors);
          }
          Err(_) => {
            return Response::error("Internal Server Error", 500)
              .unwrap()
              .with_cors(&cors);
          }
        };
        let business_details = state.business_details;

        let customer_id = match state.stripe_customer_id {
          Some(id) => id,
          None => {
            // The registered legal name is what an invoice is made out to;
            // the org's display name is only a fallback for an org that
            // never filled the form in.
            let customer_name = business_details
              .business_name
              .as_deref()
              .map(str::trim)
              .filter(|n| !n.is_empty())
              .unwrap_or(&state.name);
            let created = match create_customer(
              &ctx.env,
              &org_id.to_string(),
              customer_name,
              auth.email.as_deref(),
            )
            .await
            {
              Ok(created) => created,
              Err(e) => {
                console_error!("Stripe customer create failed for org {org_id}: {e}");
                return Response::error("Bad Gateway: billing provider unavailable", 502)
                  .unwrap()
                  .with_cors(&cors);
              }
            };
            // Keep-the-first COALESCE decides the winner if two managers
            // race; the loser's customer is an orphan on Stripe's side,
            // harmless and visible there. An attach failure refuses: the
            // guard below finds earlier sessions and subscriptions by the
            // stored customer, so one it cannot see must not be billed.
            match attached_customer(attach_stripe_customer(&client, &org_id, &created).await) {
              Ok(winner) => winner,
              Err((status, message)) => {
                console_error!("Stripe customer attach failed for org {org_id}");
                return Response::error(message, status).unwrap().with_cors(&cors);
              }
            }
          }
        };

        // Forward the registration before the session exists: Checkout
        // asks for a tax ID only when the Customer has none, so this is
        // what spares a customer typing a number they already gave us, and
        // what makes Stripe Tax reverse-charge an EU business sale rather
        // than add VAT. Best-effort on purpose -- if Stripe refuses the
        // number or is unreachable, the session still opens and Checkout
        // collects the ID itself.
        let label = business_details
          .tax_id
          .as_deref()
          .map(|stored| tax_id_log_label(business_details.tax_id_type, stored));
        match sync_customer_tax_identity(&ctx.env, &customer_id, &business_details).await {
          Ok(done) if done.changed() => console_log!(
            "Stripe tax identity for org {org_id} ({}): renamed={} removed={} forwarded={}",
            label.as_deref().unwrap_or("none"),
            done.renamed,
            done.deleted,
            done.created
          ),
          Ok(done) => {
            if let (Some(label), Some(reason)) = (label.as_deref(), done.left) {
              console_log!(
                "Stripe tax identity for org {org_id} ({label}): not forwarded, {reason}"
              );
            }
          }
          // Status, kind and code only: Stripe's message for a refused
          // tax ID echoes the number, and logs never carry one in full.
          Err(e) => console_error!(
            "Stripe tax identity sync failed for org {org_id} ({}): stripe {} {} {} -- Checkout will collect",
            label.as_deref().unwrap_or("none"),
            e.status.map(|s| s.to_string()).unwrap_or_default(),
            e.kind,
            e.code.as_deref().unwrap_or("")
          ),
        }

        let prices = match resolve_checkout_prices(&ctx.env, payload.plan).await {
          Ok(prices) => prices,
          Err(e) => {
            console_error!("Checkout price resolution failed for org {org_id}: {e}");
            return Response::error("Bad Gateway: billing provider unavailable", 502)
              .unwrap()
              .with_cors(&cors);
          }
        };

        let root_url = ctx
          .env
          .var("ROOT_URL")
          .map(|v| v.to_string())
          .unwrap_or_else(|_| "https://pidgeiot.com".to_string());
        let success_url = format!("{root_url}/orgs/{org_id}?billing=success");
        let cancel_url = format!("{root_url}/orgs/{org_id}?billing=cancelled");

        // One checkout at a time per org, and none while Stripe holds a subscription for it:
        // under the org's billing lock, every open session is expired and Stripe is asked what
        // the customer holds before a session is made (billing_guard). The transaction writes
        // nothing; it carries the lock and is rolled back to release it.
        let mut client = client;
        let Ok(tx) = rule_store::begin(&mut client).await else {
          let (status, message) = CHECKOUT_NOT_STARTED;
          return Response::error(message, status).unwrap().with_cors(&cors);
        };
        let outcome = match lock_org_billing(&tx, &org_id).await {
          Ok(OrgCustomer::Customer(locked_customer)) => {
            let org_ref = org_id.to_string();
            let stripe = LiveCustomer {
              env: &ctx.env,
              customer_id: &locked_customer,
              deleting: false,
            };
            let lock_held = async || {
              let held = lock_still_held(&tx).await;
              if !held {
                console_error!("Org billing lock lost during checkout for org {org_id}");
              }
              held
            };
            checkout_under_lock(state.status, &stripe, async || {
              create_checkout_session(
                &ctx.env,
                &locked_customer,
                &org_ref,
                payload.plan,
                &prices,
                &success_url,
                &cancel_url,
              )
              .await
              .map_err(|e| console_error!("Checkout session create failed for org {org_id}: {e}"))
              .ok()
            }, lock_held)
            .await
          }
          Ok(OrgCustomer::Busy) => Err(BILLING_BUSY),
          Ok(OrgCustomer::Gone) => Err(ORG_GONE),
          Ok(OrgCustomer::NoCustomer) | Err(_) => Err(CHECKOUT_NOT_STARTED),
        };
        let _ = tx.rollback().await;

        match outcome {
          Ok(url) => Response::from_json(&BillingSessionUrl { url })?.with_cors(&cors),
          Err((status, message)) => Response::error(message, status).unwrap().with_cors(&cors),
        }
      },
    )
    .post_async(
      "/orgs/:org_id/billing/portal",
      |req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(auth) = require_auth_session(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };

        let Some(org_id) = ctx
          .param("org_id")
          .and_then(|s| uuid::Uuid::parse_str(s).ok())
        else {
          return Response::error("Bad Request: invalid organization id", 400)
            .unwrap()
            .with_cors(&cors);
        };

        get_db!(ctx.env, client, &cors);

        let Ok(caller_role) = org_role_of(&client, &org_id, &auth.user_id).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        if caller_role != Some(OrgRole::Owner) {
          return Response::error("Forbidden: only an owner can manage billing", 403)
            .unwrap()
            .with_cors(&cors);
        }

        // The uncacheable billing-state read, not a plain customer-id
        // lookup: the customer was attached by the checkout that just
        // returned, and a cached lookup answered "no billing account yet"
        // for a minute after it.
        let customer_id = match load_org_billing_state(&client, &org_id).await {
          Ok(Some(OrgBillingState {
            stripe_customer_id: Some(customer_id),
            ..
          })) => customer_id,
          // No Stripe customer yet: nothing for the portal to manage --
          // checkout is the flow that creates one.
          Ok(Some(_)) => {
            return Response::error(
              "Conflict: this organization has no billing account yet",
              409,
            )
            .unwrap()
            .with_cors(&cors);
          }
          Ok(None) => {
            return Response::error("Not Found: no such organization", 404)
              .unwrap()
              .with_cors(&cors);
          }
          Err(_) => {
            return Response::error("Internal Server Error", 500)
              .unwrap()
              .with_cors(&cors);
          }
        };

        let root_url = ctx
          .env
          .var("ROOT_URL")
          .map(|v| v.to_string())
          .unwrap_or_else(|_| "https://pidgeiot.com".to_string());
        let return_url = format!("{root_url}/orgs/{org_id}");

        let url = match create_portal_session(&ctx.env, &customer_id, &return_url).await {
          Ok(url) => url,
          Err(e) => {
            console_error!("Portal session create failed for org {org_id}: {e}");
            return Response::error("Bad Gateway: billing provider unavailable", 502)
              .unwrap()
              .with_cors(&cors);
          }
        };

        Response::from_json(&BillingSessionUrl { url })?.with_cors(&cors)
      },
    )
    // Moves a subscribed org between paid tiers in place. This exists
    // because Stripe's Billing Portal cannot switch a multi-product
    // subscription, and every checkout-minted subscription here is
    // multi-product (licensed tier + two metered overage prices) -- so
    // self-service tier changes have to be ours. One Subscriptions Update
    // call re-prices the licensed item and the tier-specific device-overage
    // item together, prorated immediately in both directions.
    .put_async(
      "/orgs/:org_id/billing/plan",
      |mut req, ctx: RouteContext<()>| async move {
        let cors = build_cors(&ctx.env, &req);
        let Ok(auth) = require_auth_session(&req, &ctx.env).await else {
          return Response::error("Unauthorized", 401)
            .unwrap()
            .with_cors(&cors);
        };

        let Some(org_id) = ctx
          .param("org_id")
          .and_then(|s| uuid::Uuid::parse_str(s).ok())
        else {
          return Response::error("Bad Request: invalid organization id", 400)
            .unwrap()
            .with_cors(&cors);
        };

        let Ok(payload) = req.json::<BillingPlanChangeRequest>().await else {
          return Response::error("Bad Request: Invalid JSON payload", 400)
            .unwrap()
            .with_cors(&cors);
        };
        if payload.plan == BillingPlan::Perch {
          return Response::error(
            "Bad Request: moving to the free tier is a cancellation -- use the Stripe billing portal (Manage billing) to cancel",
            400,
          )
          .unwrap()
          .with_cors(&cors);
        }

        get_db!(ctx.env, client, &cors);

        let Ok(caller_role) = org_role_of(&client, &org_id, &auth.user_id).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        if caller_role != Some(OrgRole::Owner) {
          return Response::error("Forbidden: only an owner can manage billing", 403)
            .unwrap()
            .with_cors(&cors);
        }

        // Checkout's rule, on the other route that takes money: a
        // reprice is a fresh commitment at a new price, so it refuses
        // without an assent to the published Terms and records its own.
        // A session that resolved but whose id will not parse is our bug.
        let Ok(user_uuid) = uuid::Uuid::parse_str(&auth.user_id) else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        let Ok(assent) = load_terms_assent(&client, &user_uuid).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        if assent.as_ref().map(|(version, _)| version.as_str()) != Some(TERMS_VERSION) {
          let mut message = String::with_capacity(65 + TERMS_VERSION.len());
          message.push_str("Conflict: accept the Terms of Service dated ");
          message.push_str(TERMS_VERSION);
          message.push_str(" before changing plan");
          return Response::error(message, 409).unwrap().with_cors(&cors);
        }

        // The allowance-floor write below wants the usage table; the
        // state read ensures its own columns.
        if ensure_billing_usage_tables(&client).await.is_err() {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        }

        let state = match load_org_billing_state(&client, &org_id).await {
          Ok(Some(state)) => state,
          Ok(None) => {
            return Response::error("Not Found: no such organization", 404)
              .unwrap()
              .with_cors(&cors);
          }
          Err(_) => {
            return Response::error("Internal Server Error", 500)
              .unwrap()
              .with_cors(&cors);
          }
        };

        let subscription_id = match state.stripe_subscription_id {
          Some(ref id) if state.status.is_entitled() => id.clone(),
          _ => {
            return Response::error(
              "Conflict: this organization has no live subscription to change -- checkout is the flow that starts one",
              409,
            )
            .unwrap()
            .with_cors(&cors);
          }
        };
        if state.plan == payload.plan {
          return Response::error(
            "Conflict: this organization is already on that plan",
            409,
          )
          .unwrap()
          .with_cors(&cors);
        }

        // Below every refusal and above every Stripe call: the row says a
        // purchase was made under this version for this organization, so
        // a request that turns out to change nothing must not write one.
        if record_terms_assent(&client, user_uuid, ConsentSource::Checkout, Some(org_id))
          .await
          .is_err()
        {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        }

        let prices = match resolve_checkout_prices(&ctx.env, payload.plan).await {
          Ok(prices) => prices,
          Err(e) => {
            console_error!("Plan change price resolution failed for org {org_id}: {e}");
            return Response::error("Bad Gateway: billing provider unavailable", 502)
              .unwrap()
              .with_cors(&cors);
          }
        };

        let subscription = match fetch_subscription(&ctx.env, &subscription_id).await {
          Ok(subscription) => subscription,
          Err(e) => {
            console_error!("Plan change subscription fetch failed for org {org_id}: {e}");
            return Response::error("Bad Gateway: billing provider unavailable", 502)
              .unwrap()
              .with_cors(&cors);
          }
        };

        // No licensed item means our own provisioning invariant is broken,
        // not that Stripe is misbehaving -- a 500, and loudly.
        let Some(licensed_item_id) = subscription.licensed_item_id().map(str::to_string) else {
          console_error!(
            "Plan change refused for org {org_id}: subscription {subscription_id} carries no licensed tier item"
          );
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };
        // A missing device-overage item (a subscription predating the
        // metered composition) is added by the same update rather than
        // refused -- the change is exactly the moment to converge on the
        // designed composition.
        let device_overage_item_id = subscription.device_overage_item_id().map(str::to_string);

        // Floor before Stripe: a failure here refuses the change, so a
        // downgrade can never bill the in-flight period at the new, lower
        // message allowance.
        if raise_message_allowance_floor(
          &client,
          &org_id,
          state.usage_period_start,
          state.usage_period_end,
          state.plan.included_messages(),
        )
        .await
        .is_err()
        {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        }

        let updated = match update_subscription_tier(
          &ctx.env,
          &subscription_id,
          &licensed_item_id,
          device_overage_item_id.as_deref(),
          &prices,
          payload.plan,
        )
        .await
        {
          Ok(updated) => updated,
          Err(e) => {
            console_error!("Plan change update failed for org {org_id}: {e}");
            return Response::error("Bad Gateway: billing provider unavailable", 502)
              .unwrap()
              .with_cors(&cors);
          }
        };

        // The org row itself is written by the webhook's
        // customer.subscription.updated (idempotent, out-of-order-safe);
        // the response reflects Stripe's own post-update state so the
        // dashboard doesn't have to wait for that delivery.
        let billing: capsules::OrganizationBilling = updated.into();
        Response::from_json(&billing)?.with_cors(&cors)
      },
    )
    .post_async("/billing/webhook", |mut req, ctx: RouteContext<()>| async move {
      let cors = build_cors(&ctx.env, &req);

      let Ok(secret) = ctx.env.secret(STRIPE_WEBHOOK_SECRET).map(|s| s.to_string()) else {
        console_error!("Stripe webhook: {STRIPE_WEBHOOK_SECRET} is not configured");
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };

      let Ok(Some(signature)) = req.headers().get("Stripe-Signature") else {
        return Response::error("Bad Request: missing Stripe-Signature", 400)
          .unwrap()
          .with_cors(&cors);
      };

      // Raw bytes, never req.json() -- the signature covers exactly these
      // bytes, and any reparse-and-reserialize round trip invalidates it.
      let Ok(body) = req.bytes().await else {
        return Response::error("Bad Request: could not read body", 400)
          .unwrap()
          .with_cors(&cors);
      };

      let now = (Date::now().as_millis() / 1000) as i64;
      if let Err(e) = verify_webhook_signature(&secret, &signature, &body, now).await {
        console_error!("Stripe webhook: rejected -- {e}");
        return Response::error("Bad Request: signature verification failed", 400)
          .unwrap()
          .with_cors(&cors);
      }

      let Ok(event) = serde_json::from_slice::<StripeWebhookEvent>(&body) else {
        console_error!("Stripe webhook: signature valid but envelope did not parse");
        return Response::error("Bad Request: unrecognized event envelope", 400)
          .unwrap()
          .with_cors(&cors);
      };

      let Ok(event_created) = time::OffsetDateTime::from_unix_timestamp(event.created) else {
        console_error!("Stripe webhook: event {} has an unusable created time", event.id);
        return Response::error("Bad Request: unusable event timestamp", 400)
          .unwrap()
          .with_cors(&cors);
      };

      get_db!(ctx.env, client, &cors);

      if ensure_billing_tables(&client).await.is_err() {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      }

      let Ok(claim) = claim_webhook_event(
        &client,
        &event.id,
        &event.kind,
        event_created,
        event.livemode,
        event.api_version.as_deref(),
      )
      .await
      else {
        return Response::error("Internal Server Error", 500)
          .unwrap()
          .with_cors(&cors);
      };

      if claim == WebhookClaim::AlreadyProcessed {
        console_log!(
          "Stripe webhook: {} ({}) already applied, acking redelivery",
          event.id,
          event.kind
        );
        return Response::from_json(&serde_json::json!({"received": true, "duplicate": true}))?
          .with_cors(&cors);
      }

      // Applied inline rather than enqueued: this is one indexed UPDATE,
      // far inside Stripe's delivery timeout. Anything heavier belongs on
      // the existing queue, with the 200 returned before the work.
      match webhook_action(&event.kind) {
        WebhookAction::ApplySubscription => {
        let Ok(subscription) =
          serde_json::from_value::<capsules::StripeSubscriptionRow>(event.data.object.clone())
        else {
          console_error!(
            "Stripe webhook: {} carried an unreadable subscription object",
            event.id
          );
          return Response::error("Bad Request: unreadable subscription object", 400)
            .unwrap()
            .with_cors(&cors);
        };

        let billing: capsules::OrganizationBilling = subscription.into();
        let Ok(applied) = apply_subscription(&client, &billing, event_created).await else {
          return Response::error("Internal Server Error", 500)
            .unwrap()
            .with_cors(&cors);
        };

        if !applied {
          // Either no org claims this Stripe customer, or a newer event
          // already wrote this row. Both are ack-worthy -- retrying cannot
          // change either -- but the first means provisioning and Stripe
          // have diverged, so it must be visible.
          console_error!(
            "Stripe webhook: {} ({}) matched no organization row",
            event.id,
            event.kind
          );
        }
        }
        WebhookAction::ApplyCheckoutCompletion => {
        let Ok(session) =
          serde_json::from_value::<StripeCheckoutSessionRow>(event.data.object.clone())
        else {
          console_error!(
            "Stripe webhook: {} carried an unreadable checkout session object",
            event.id
          );
          return Response::error("Bad Request: unreadable checkout session object", 400)
            .unwrap()
            .with_cors(&cors);
        };

        // Bind the customer to the originating org first: the
        // subscription lifecycle events can arrive in any order relative
        // to this one, and they match org rows by customer id.
        if let (Some(org_id), Some(customer_id)) = (
          session
            .client_reference_id
            .as_deref()
            .and_then(|s| uuid::Uuid::parse_str(s).ok()),
          session.customer.as_deref(),
        ) && attach_stripe_customer(&client, &org_id, customer_id)
          .await
          .is_err()
        {
          console_error!(
            "Stripe webhook: {} could not attach customer to org {org_id}",
            event.id
          );
        }

        match session.subscription.as_deref() {
          Some(subscription_id) if stripe_configured(&ctx.env) => {
            match fetch_subscription(&ctx.env, subscription_id).await {
              Ok(subscription) => {
                let billing: capsules::OrganizationBilling = subscription.into();
                match apply_subscription(&client, &billing, event_created).await {
                  Ok(true) => {}
                  Ok(false) => console_error!(
                    "Stripe webhook: {} checkout completion matched no organization row",
                    event.id
                  ),
                  Err(_) => {
                    return Response::error("Internal Server Error", 500)
                      .unwrap()
                      .with_cors(&cors);
                  }
                }
              }
              // The subscription's own lifecycle events carry the same
              // state, so a fetch failure here is logged and acked rather
              // than earning a retry loop.
              Err(e) => console_error!(
                "Stripe webhook: {} could not fetch its subscription: {e}",
                event.id
              ),
            }
          }
          Some(_) => console_error!(
            "Stripe webhook: {} names a subscription but STRIPE_SECRET_KEY is not configured -- relying on subscription events alone",
            event.id
          ),
          None => {}
        }
        }
        WebhookAction::ReportInvoiceFinalizationFailure => {
          // Stripe keeps the subscription active while an invoice cannot
          // be finalized, so entitlement continues while nothing is
          // collected until somebody looks. Reported, then acked: a retry
          // could change nothing, and the fix is in the Dashboard.
          let invoice =
            serde_json::from_value::<StripeInvoiceFailureRow>(event.data.object.clone())
              .unwrap_or_default();
          let summary = invoice.summary();
          console_error!(
            "Stripe webhook: {} invoice finalization failed -- {summary}",
            event.id
          );
          send_ops_email(
            &ctx.env,
            "[OPS] Stripe invoice failed to finalize",
            &format!(
              "Stripe event {} ({}, livemode={}).\n\n{summary}\n\nStripe keeps the subscription active while its invoice cannot be finalized, so nothing is collected until the cause is fixed. Check the customer's billing address and tax settings in the Stripe Dashboard, then finalize the invoice there.",
              event.id, event.kind, event.livemode
            ),
          )
          .await;
        }
        // Both are delayed-notification outcomes for a session that
        // already completed. The subscription's own lifecycle events carry
        // the state this code acts on; these arrive first and say plainly
        // whether the customer's first debit cleared.
        WebhookAction::ReportAsyncPaymentSucceeded => {
          let session =
            serde_json::from_value::<StripeCheckoutSessionRow>(event.data.object.clone()).ok();
          console_log!(
            "Stripe webhook: {} delayed payment succeeded -- {}",
            event.id,
            session.map(|s| s.summary()).unwrap_or_else(|| "unreadable session".into())
          );
        }
        WebhookAction::ReportAsyncPaymentFailed => {
          let summary = serde_json::from_value::<StripeCheckoutSessionRow>(event.data.object.clone())
            .map(|s| s.summary())
            .unwrap_or_else(|_| "unreadable session".into());
          console_error!(
            "Stripe webhook: {} first debit FAILED after checkout -- {summary}",
            event.id
          );
          send_ops_email(
            &ctx.env,
            "[OPS] Stripe: a customer's first debit failed after checkout",
            &format!(
              "Stripe event {} ({}, livemode={}).\n\n{summary}\n\nThe checkout completed but the delayed-notification payment (ACH Direct Debit) was returned. The subscription is entitled until Stripe's dunning changes its status; expect past_due and then unpaid through customer.subscription.updated. Consider contacting the customer.",
              event.id, event.kind, event.livemode
            ),
          )
          .await;
        }
        WebhookAction::Acknowledge => {}
      }

      if mark_webhook_event_processed(&client, &event.id).await.is_err() {
        // The state change already landed. Reporting failure would earn a
        // redelivery that the idempotency row can no longer suppress, so
        // ack and leave the row visible in the unprocessed index instead.
        console_error!(
          "Stripe webhook: {} applied but could not be marked processed",
          event.id
        );
      }

      Response::from_json(&serde_json::json!({"received": true}))?.with_cors(&cors)
    })
    .or_else_any_method_async("/*any", |mut req, ctx: RouteContext<()>| async move {
      let cors = build_cors(&ctx.env, &req);
      match req.text().await {
        Ok(b) => console_log!("{b}"),
        Err(e) => console_error!("{e}"),
      }
      Response::error("Not Found", 404).unwrap().with_cors(&cors)
    })
    .run(req, env);

  // Global Framework Escape Catchment Guard
  match router.await {
    Ok(mut response) => {
      bill_after_response(&ctx, stamp_env.clone(), &mut response);
      stamp_connected_after_response(&ctx, stamp_env.clone(), &mut response);
      close_after_response(&ctx, stamp_env.clone(), activity, response.status_code());
      stamp_seen_after_response(&ctx, stamp_env, &mut response);
      Ok(response)
    }
    Err(err) => {
      console_error!("Gateway Isolation Panic Intercepted: {:?}", err);
      Response::error("Internal Server Error", 500)
        .unwrap()
        .with_cors(&fallback_cors)
    }
  }
}

#[cfg(test)]
mod verified_address_tests {
  use super::verified_addresses;
  use ory_kratos_client_wasm::models::VerifiableIdentityAddress;
  use ory_kratos_client_wasm::models::verifiable_identity_address::ViaEnum;

  fn address(value: &str, verified: bool) -> VerifiableIdentityAddress {
    VerifiableIdentityAddress::new("sent".into(), value.into(), verified, ViaEnum::Email)
  }

  #[test]
  fn an_identity_with_no_proven_address_has_none() {
    assert!(verified_addresses(None).is_empty());
    assert!(verified_addresses(Some(Vec::new())).is_empty());
    assert!(verified_addresses(Some(vec![address("a@b.co", false)])).is_empty());
  }

  #[test]
  fn only_proven_addresses_count_and_they_are_lowercased() {
    let addresses = vec![
      address("Moved@BigCorp.io", false),
      address("Jane@Acme.io", true),
    ];
    assert_eq!(verified_addresses(Some(addresses)), ["jane@acme.io"]);
  }

  /// Kratos reports `status: completed` only with `verified: true`. The flag is the rule.
  #[test]
  fn a_completed_status_without_the_flag_is_not_proof() {
    let mut claimed = address("a@b.co", false);
    claimed.status = "completed".into();
    claimed.verified_at = Some("2026-12-25T00:00:00Z".into());
    assert!(verified_addresses(Some(vec![claimed])).is_empty());
  }
}

/// The dev Kratos config and identity schema hold the rules the verified-address check leans on.
/// `docs/infra/kratos-verified-email.md` carries the same rules to production by hand.
#[cfg(test)]
mod kratos_config_tests {
  const KRATOS_YML: &str = include_str!("../../schemas/kratos/kratos.yml");
  const IDENTITY_SCHEMA: &str = include_str!("../../schemas/kratos/identity.user.schema.json");

  /// The lines of one self-service flow's block, comments dropped.
  fn flow(name: &str) -> Vec<&'static str> {
    let mut head = String::with_capacity(5 + name.len());
    head.push_str("    ");
    head.push_str(name);
    head.push(':');
    KRATOS_YML
      .lines()
      .skip_while(|line| *line != head)
      .skip(1)
      .take_while(|line| line.starts_with("      ") || line.trim().is_empty())
      .map(str::trim)
      .filter(|line| !line.is_empty() && !line.starts_with('#'))
      .collect()
  }

  fn count(lines: &[&str], wanted: &str) -> usize {
    lines.iter().filter(|line| **line == wanted).count()
  }

  #[test]
  fn every_login_hook_list_refuses_an_unverified_address() {
    let login = flow("login");
    let lists = login
      .iter()
      .filter(|line| line.starts_with("hooks:"))
      .count();
    assert_eq!(count(&login, "- hook: require_verified_address"), lists);
    // The global list, which every method without its own runs.
    assert!(KRATOS_YML.contains("\n        hooks:\n          - hook: require_verified_address\n"));
  }

  /// Whole file, not one block: a `session` entry is wrong wherever a merge puts it back.
  #[test]
  fn no_hook_list_issues_a_session_at_signup() {
    for line in KRATOS_YML.lines() {
      let entry = line.split('#').next().unwrap_or_default();
      let entry = entry.replace([' ', '"', '\''], "");
      assert!(!entry.contains("hook:session"), "{line}");
    }
  }

  /// A method without its own list falls back to the global one, which has no redirect, and its
  /// signup ends on the login page with nowhere to enter the code.
  #[test]
  fn password_and_passkey_signups_record_consent_first_and_redirect_last() {
    let registration = flow("registration");
    for method in ["password:", "passkey:"] {
      let list: Vec<&str> = registration
        .iter()
        .copied()
        .skip_while(|line| *line != method)
        .skip(2)
        .take_while(|line| line.starts_with("- "))
        .collect();
      assert_eq!(list.first(), Some(&"- *consent_registration_hook_entry"));
      assert_eq!(list.last(), Some(&"- hook: show_verification_ui"));
    }
    for line in [
      "url: http://host.docker.internal:8787/internal/consent",
      "body: file:///opt/kratos/hooks/consent-registration.jsonnet",
    ] {
      assert!(registration.contains(&line), "{line}");
    }
  }

  #[test]
  fn verification_is_on_and_mails_a_code() {
    let verification = flow("verification");
    assert!(verification.contains(&"enabled: true"));
    assert!(verification.contains(&"use: code"));
    // The method that makes the codes.
    assert!(KRATOS_YML.contains("\n    code:\n      enabled: true\n"));
  }

  /// One address per identity is what lets "has a verified address" stand for "this email is
  /// verified". A second verifiable trait would let one proven address vouch for another.
  #[test]
  fn email_is_the_only_trait_kratos_verifies() {
    let schema: serde_json::Value =
      serde_json::from_str(IDENTITY_SCHEMA).expect("Failed to parse the identity schema");
    let traits = schema["properties"]["traits"]["properties"]
      .as_object()
      .expect("Failed to find the schema's traits");
    let verified: Vec<&str> = traits
      .iter()
      .filter(|(_, spec)| !spec["ory.sh/kratos"]["verification"].is_null())
      .map(|(name, _)| name.as_str())
      .collect();
    assert_eq!(verified, ["email"]);
    // Nor one nested deeper.
    assert_eq!(IDENTITY_SCHEMA.matches("\"verification\"").count(), 1);
    assert_eq!(
      traits["email"]["ory.sh/kratos"]["verification"]["via"],
      "email"
    );
  }
}

#[cfg(test)]
mod alert_hold_tests {
  use super::check_alert_hold;
  use capsules::{AlertCondition, Comparator, MAX_ALERT_HOLD_SECS};

  fn held(hold_secs: Option<i64>) -> AlertCondition {
    AlertCondition::Threshold {
      key: "reset_cause".to_string(),
      comparator: Comparator::Eq,
      value: 16.0,
      hold_secs,
    }
  }

  #[test]
  fn a_hold_outside_zero_to_a_day_is_a_bad_request_naming_the_bound() {
    assert_eq!(check_alert_hold(&held(None)), Ok(()));
    assert_eq!(check_alert_hold(&held(Some(0))), Ok(()));
    let Err(message) = check_alert_hold(&held(Some(-1))) else {
      panic!("a negative hold was accepted");
    };
    assert!(message.starts_with("Bad Request"));
    assert!(message.ends_with(&MAX_ALERT_HOLD_SECS.to_string()));
    assert!(check_alert_hold(&held(Some(MAX_ALERT_HOLD_SECS + 1))).is_err());
  }
}

#[cfg(test)]
mod tests {
  use super::SECURITY_TXT;
  use time::{OffsetDateTime, format_description::well_known::Rfc3339};

  /// The editable source `SECURITY_TXT` is a copy of, or a signature over.
  /// Only the tests read it: the worker serves the signed form, and this is
  /// here to prove the two still say the same thing.
  const SECURITY_TXT_SOURCE: &str =
    include_str!("../../fancier/public/.well-known/security.txt.unsigned");

  /// The OpenPGP key the document's `Encryption` field sends a reporter to.
  /// fancier serves it, not dovecote, but the rest of the document's checks
  /// live here and a key nobody checks is the failure worth avoiding.
  const PGP_KEY: &str = include_str!("../../fancier/public/.well-known/pgp-key.txt");

  /// Which key that file is supposed to hold. Recomputed from the key
  /// material below rather than read off the export's filename, so a
  /// swapped file has something to fail against.
  const PGP_KEY_FINGERPRINT: &str = "2ADE9368178A62EE99B35615DDE1CA3CE883F7B2";

  /// The policy the disclosure document's `Policy` field points at. Read
  /// here only to keep the fingerprint it publishes honest.
  const SECURITY_POLICY: &str = include_str!("../../SECURITY.md");

  /// The lines a reader is meant to act on, from either form of the
  /// document. RFC 4880's cleartext framework wraps the text in an armor
  /// header block and a signature block, and escapes every line that opens
  /// with a dash, so the signed and unsigned forms of one document differ
  /// byte for byte while carrying identical content.
  fn payload(document: &str) -> Vec<&str> {
    let mut lines = document.lines();
    if document.starts_with("-----BEGIN PGP SIGNED MESSAGE-----") {
      lines.next();
      // The armor headers the signer emitted (Hash, and whatever else) run
      // until the blank line that opens the covered text.
      for line in lines.by_ref() {
        if line.trim().is_empty() {
          break;
        }
      }
    }
    let mut body: Vec<&str> = lines
      .take_while(|line| *line != "-----BEGIN PGP SIGNATURE-----")
      .map(|line| line.strip_prefix("- ").unwrap_or(line))
      .collect();
    // The blank line before the signature block belongs to the armor rather
    // than to the document, and neither does a missing final newline.
    while body.last().is_some_and(|line| line.trim().is_empty()) {
      body.pop();
    }
    body
  }

  /// The bytes inside an ASCII armored block: the base64 body alone,
  /// without the armor headers, the CRC24 line or the delimiters.
  fn dearmor(document: &str) -> Vec<u8> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    let body: String = document
      .lines()
      .skip_while(|line| !line.starts_with("-----BEGIN "))
      .skip(1)
      // Armor headers, if the exporting tool wrote any, run to the blank
      // line that opens the body.
      .skip_while(|line| !line.trim().is_empty())
      .skip(1)
      .take_while(|line| !line.starts_with('=') && !line.starts_with("-----END"))
      .collect();

    STANDARD
      .decode(body)
      .expect("an armored block's body must be base64")
  }

  /// The tag and body of the first OpenPGP packet in `packets`. Both header
  /// formats RFC 4880 defines are handled, because the framing depends on
  /// the exporting tool and the key's size rather than on anything this
  /// repository controls, and a check that only understood today's export
  /// would report a perfectly good replacement key as the wrong key.
  fn first_packet(packets: &[u8]) -> (u8, &[u8]) {
    assert_eq!(packets[0] & 0x80, 0x80, "not an OpenPGP packet header");

    if packets[0] & 0x40 == 0x40 {
      // New format: the tag is the low six bits, then one, two or five
      // octets of length.
      let (start, length) = match packets[1] {
        first @ 0..=191 => (2, usize::from(first)),
        first @ 192..=223 => (
          3,
          (usize::from(first) - 192) * 256 + usize::from(packets[2]) + 192,
        ),
        255 => (
          6,
          u32::from_be_bytes([packets[2], packets[3], packets[4], packets[5]]) as usize,
        ),
        _ => panic!("a partial length body cannot be a key packet"),
      };
      (packets[0] & 0x3F, &packets[start..start + length])
    } else {
      // Old format: the tag is bits five to two, the length type the low
      // two bits.
      let (start, length) = match packets[0] & 0x03 {
        0 => (2, usize::from(packets[1])),
        1 => (3, usize::from(u16::from_be_bytes([packets[1], packets[2]]))),
        2 => (
          5,
          u32::from_be_bytes([packets[1], packets[2], packets[3], packets[4]]) as usize,
        ),
        _ => panic!("an indeterminate length body cannot be a key packet"),
      };
      ((packets[0] & 0x3C) >> 2, &packets[start..start + length])
    }
  }

  /// The v4 fingerprint of an armored key's primary key, as RFC 4880
  /// defines it: SHA-1 over a constant, the public key packet body's length
  /// in two octets, and the body. Computed rather than parsed out of the
  /// file, because the fingerprint is the one property of a key file that a
  /// wrong file cannot fake.
  fn primary_key_fingerprint(armored: &str) -> String {
    use sha1::{Digest, Sha1};

    let packets = dearmor(armored);
    let (tag, body) = first_packet(&packets);
    assert_eq!(tag, 6, "an exported key opens with its primary key packet");

    let mut hash = Sha1::new();
    hash.update([0x99]);
    hash.update(
      u16::try_from(body.len())
        .expect("a public key packet is far short of 64KiB")
        .to_be_bytes(),
    );
    hash.update(body);
    hash
      .finalize()
      .iter()
      .map(|byte| format!("{byte:02X}"))
      .collect()
  }

  /// Field values for `name`, in file order. RFC 9116 fields are
  /// case-insensitive and separated from their value by a colon. Read
  /// through `payload` so every test below describes the served document
  /// whether or not it is signed: the armor around a cleartext signature
  /// carries colon-separated headers of its own, which would otherwise read
  /// as fields, and dash escaping renames any field whose line opens with a
  /// dash.
  fn field(name: &str) -> Vec<&'static str> {
    payload(SECURITY_TXT)
      .into_iter()
      .filter(|line| !line.starts_with('#'))
      .filter_map(|line| line.split_once(':'))
      .filter(|(key, _)| key.trim().eq_ignore_ascii_case(name))
      .map(|(_, value)| value.trim())
      .collect()
  }

  #[test]
  fn security_txt_carries_the_required_fields() {
    assert_eq!(
      field("Expires").len(),
      1,
      "Expires must appear exactly once"
    );
    assert_eq!(
      field("Preferred-Languages").len(),
      1,
      "Preferred-Languages must appear at most once"
    );
    assert!(!field("Contact").is_empty(), "Contact is required");
    for contact in field("Contact") {
      assert!(
        contact.starts_with("mailto:") || contact.starts_with("https://"),
        "a Contact URI must be a scheme RFC 9116 allows"
      );
    }
    for policy in field("Policy") {
      assert!(policy.starts_with("https://"), "Policy must be https");
    }
  }

  /// The two origins that serve this document have to name themselves, or
  /// a scanner that fetched it from one of them is told by the file itself
  /// not to trust what it just read.
  #[test]
  fn security_txt_canonical_names_every_serving_origin() {
    let canonical = field("Canonical");
    for origin in [
      "https://pidgeiot.com/.well-known/security.txt",
      "https://api.pidgeiot.com/.well-known/security.txt",
      "https://status.pidgeiot.com/.well-known/security.txt",
    ] {
      assert!(
        canonical.contains(&origin),
        "Canonical is missing an origin that serves this file"
      );
    }
  }

  /// A deliberate tripwire rather than a warning. A security.txt past its
  /// own Expires is stale by its own terms, and nothing else in the build
  /// would ever notice the date passing; failing here is what forces the
  /// renewal while there is still someone looking.
  #[test]
  fn security_txt_has_not_expired() {
    let raw = field("Expires");
    let expires = OffsetDateTime::parse(raw[0], &Rfc3339).expect("Expires must be RFC 3339");
    assert!(
      expires > OffsetDateTime::now_utc(),
      "security.txt has expired: renew Expires in \
       fancier/public/.well-known/security.txt.unsigned and re-sign (see SECURITY.md)"
    );
  }
  /// The two files are edited in separate steps by separate hands: the text
  /// changes in the repository, the signature is produced interactively
  /// against a key the build never sees. Nothing but a comparison catches a
  /// served copy an edit left behind, and a stale one is worse than an
  /// unsigned document, because it carries a checkable signature over text
  /// the project has already replaced.
  #[test]
  fn the_served_security_txt_matches_its_unsigned_source() {
    assert_eq!(
      payload(SECURITY_TXT),
      payload(SECURITY_TXT_SOURCE),
      "fancier/public/.well-known/security.txt no longer matches \
       security.txt.unsigned: re-copy or re-sign it (see SECURITY.md)"
    );
  }

  /// That comparison has to keep holding once the served file is a real
  /// signature rather than a copy, and nothing here can produce one: signing
  /// needs a private key that lives nowhere near a build. Wrap the source by
  /// hand instead, dash escaping included, and check the payload survives.
  #[test]
  fn security_txt_in_cleartext_form_reduces_to_the_document_it_covers() {
    let mut signed = String::from("-----BEGIN PGP SIGNED MESSAGE-----\nHash: SHA512\n\n");
    for line in SECURITY_TXT_SOURCE.lines() {
      if line.starts_with('-') {
        signed.push_str("- ");
      }
      signed.push_str(line);
      signed.push('\n');
    }
    signed.push_str(
      "-----BEGIN PGP SIGNATURE-----\n\n\
       iHUEARYKAB0WIQSm9vSGN0dGVzdGZpeHR1cmVvbmx5AAoJEKb29IY3R0ZX\n\
       c3RmaXh0dXJlb25seU5vdEFSZWFsU2lnbmF0dXJlAAAAAAAAAAAAAAAAAA==\n\
       =Ab3d\n\
       -----END PGP SIGNATURE-----\n",
    );
    assert_eq!(payload(&signed), payload(SECURITY_TXT_SOURCE));

    // No line of the document opens with a dash today, so the escape rule
    // needs a case of its own rather than riding on the fixture above.
    let escaped = "-----BEGIN PGP SIGNED MESSAGE-----\nHash: SHA512\n\n\
                   Contact: mailto:security@pidgeiot.com\n\
                   - -----BEGIN SOMETHING ELSE-----\n\
                   -----BEGIN PGP SIGNATURE-----\n\n=Ab3d\n\
                   -----END PGP SIGNATURE-----\n";
    assert_eq!(
      payload(escaped),
      vec![
        "Contact: mailto:security@pidgeiot.com",
        "-----BEGIN SOMETHING ELSE-----",
      ]
    );
  }

  /// The `Encryption` field and the key file are edited apart and neither
  /// knows about the other, so state the address that has to keep naming
  /// the file the build ships.
  #[test]
  fn security_txt_encryption_points_at_the_published_key() {
    assert_eq!(
      field("Encryption"),
      vec!["https://pidgeiot.com/.well-known/pgp-key.txt"],
      "Encryption must name the key fancier serves"
    );
  }

  /// A wrong file at that address is not a broken link. It is a document
  /// telling a reporter to encrypt to a key nobody here can read, or, in
  /// the case worth being blunt about, one publishing private key material.
  /// Both are checked from the bytes rather than from the file's name.
  #[test]
  fn pgp_key_is_a_single_public_key_and_the_expected_one() {
    assert_eq!(
      PGP_KEY
        .matches("-----BEGIN PGP PUBLIC KEY BLOCK-----")
        .count(),
      1,
      "pgp-key.txt must hold exactly one public key block"
    );
    assert_eq!(
      PGP_KEY
        .matches("-----END PGP PUBLIC KEY BLOCK-----")
        .count(),
      1,
      "pgp-key.txt must hold exactly one public key block"
    );
    assert!(
      !PGP_KEY.contains("PRIVATE KEY BLOCK"),
      "pgp-key.txt must never carry private key material"
    );
    // A block whose delimiters are right and whose body is empty passes
    // every check above it, and would otherwise reach the fingerprint by
    // way of an index panic rather than something a reader can act on.
    assert!(
      !dearmor(PGP_KEY).is_empty(),
      "pgp-key.txt's armor decodes to no key material"
    );
    assert_eq!(
      primary_key_fingerprint(PGP_KEY),
      PGP_KEY_FINGERPRINT,
      "pgp-key.txt holds a different key than this repository expects"
    );
  }

  /// The policy publishes the fingerprint as a second channel, so a reader
  /// who distrusts the site can compare what it served against what the
  /// repository says. That only helps while the two agree, and they are
  /// edited in different files by different hands.
  #[test]
  fn pgp_key_fingerprint_is_published_in_the_policy() {
    let policy: String = SECURITY_POLICY
      .chars()
      .filter(|c| !c.is_whitespace())
      .collect();
    assert!(
      policy.contains(PGP_KEY_FINGERPRINT),
      "SECURITY.md must publish the fingerprint of the key fancier serves"
    );
  }

  #[test]
  fn the_pigeon_named_in_a_path() {
    for (path, named) in [
      ("/pigeons/AB12/detail", Some("ab12")),
      ("/pigeons/batch", Some("batch")),
      ("/pigeons/", Some("")),
      ("/flocks/x", None),
    ] {
      assert_eq!(super::pigeon_id_in_path(path).as_deref(), named, "{path}");
    }
  }
}
