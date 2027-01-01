mod hyperdrive;
pub use hyperdrive::get_db_client;
pub use hyperdrive::get_hyperdrive_conn;

mod schema;
pub use schema::missing_schema_objects;

mod auth;
pub use auth::authenticate_browser;

mod access;
pub use access::verify_cf_access;

mod crypto;
pub use crypto::constant_time_eq;

mod stripe_api;
pub use stripe_api::StripeCheckoutSessionRow;
pub use stripe_api::create_checkout_session;
pub use stripe_api::create_customer;
pub use stripe_api::create_portal_session;
pub use stripe_api::fetch_subscription;
pub use stripe_api::resolve_checkout_prices;
pub use stripe_api::stripe_configured;
pub use stripe_api::update_subscription_tier;

mod stripe_tax_identity;
pub use stripe_tax_identity::sync_customer_tax_identity;

mod stripe_webhook;
pub use stripe_webhook::STRIPE_WEBHOOK_SECRET;
pub use stripe_webhook::StripeInvoiceFailureRow;
pub use stripe_webhook::StripeWebhookEvent;
pub use stripe_webhook::WebhookAction;
pub use stripe_webhook::verify_webhook_signature;
pub use stripe_webhook::webhook_action;

mod billing;
pub use billing::OrgBillingState;
pub use billing::WebhookClaim;
pub use billing::apply_subscription;
pub use billing::attach_stripe_customer;
pub use billing::claim_webhook_event;
pub use billing::ensure_billing_tables;
pub use billing::load_org_billing_overview;
pub use billing::load_org_billing_state;
pub use billing::mark_webhook_event_processed;

mod billing_guard;
pub use billing_guard::BILLING_BUSY;
pub use billing_guard::CHECKOUT_NOT_STARTED;
pub(crate) use billing_guard::LiveCustomer;
pub use billing_guard::ORG_GONE;
pub use billing_guard::OrgCustomer;
pub use billing_guard::attached_customer;
pub(crate) use billing_guard::checkout_under_lock;
pub use billing_guard::delete_org_guarded;
pub use billing_guard::lock_org_billing;
pub use billing_guard::lock_still_held;

pub mod vies;

pub mod nidd;

pub mod rules;

pub mod rule_store;

pub mod rule_admin;

pub mod cf_api;

pub mod rule_namespace;

pub mod rule_dispatch;

pub mod rule_dry_run;

mod business_details;
pub use business_details::ensure_business_details_columns;
pub use business_details::load_business_details;
pub use business_details::plan_business_details;
pub use business_details::sweep_pending_tax_ids;
pub use business_details::write_business_details;

mod usage;
pub use usage::EntitlementCap;
pub use usage::INGEST_PAUSED_MESSAGE;
pub use usage::IngestFuse;
pub use usage::check_device_cap;
pub use usage::check_flock_alert_cap;
pub use usage::check_ingest_fuse;
pub use usage::check_org_cap;
pub use usage::check_pigeon_alert_cap;
pub use usage::check_rule_cap;
pub use usage::check_seat_cap;
pub use usage::count_billable_messages;
pub use usage::ensure_billing_usage_tables;
pub use usage::raise_message_allowance_floor;
pub use usage::report_billing_meters;
pub use usage::stamp_connected_activity;

pub mod flock_config;

mod flocks;
pub use flocks::backfill_owner_email;
pub use flocks::create_user_flock;
pub use flocks::delete_flock_if_empty;
pub use flocks::flock_shadow_versions;
pub use flocks::get_user_flocks;
pub use flocks::pigeon_move_shares_owner;
pub use flocks::shadow_key_list;

mod pigeons;
pub use pigeons::PIGEON_CREATED_AT_HEADER;
pub use pigeons::PIGEON_MAY_CHANGE_HEADER;
pub use pigeons::PigeonAccess;
pub use pigeons::SEEN_HEADER;
pub use pigeons::check_pigeon_authz;
pub use pigeons::connector_without_secrets;
pub use pigeons::delete_log_dictionary;
pub use pigeons::delete_pigeon_pg_db;
pub use pigeons::fan_out_to_pigeons;
pub use pigeons::grant_org_acl_via_do;
pub use pigeons::insert_pigeon_pg_db;
pub use pigeons::nidd_uplink_via_do;
pub use pigeons::parse_seen_header;
pub use pigeons::proxy_binary_to_pigeon_do;
pub use pigeons::proxy_to_pigeon_do;
pub use pigeons::proxy_websocket_to_pigeon_do;
pub use pigeons::psk_lookup_via_do;
pub use pigeons::seen_header_value;
pub use pigeons::seen_of;
pub use pigeons::seen_stamp_due;
pub use pigeons::set_seen;
pub use pigeons::stamp_last_seen;
pub use pigeons::update_pigeon_pg_db;
pub use pigeons::update_pigeon_suspension_pg_db;
pub use pigeons::update_shadow_pg_db;
pub use pigeons::update_telemetry_endpoint_pg_db;
pub use pigeons::upsert_acl_pg_db;
pub use pigeons::verify_device_via_do;

mod demo;
pub use demo::demo_pigeon_ids;
pub use demo::is_demo_pigeon;

mod retention;
pub use retention::sweep_telemetry_history_retention;

mod coap_service;
pub use coap_service::is_allowed_coap_service_ip;
pub use coap_service::is_allowed_thingspace_ip;
pub use coap_service::thingspace_callbacks_configured;

mod device_limits;
pub use device_limits::DEVICE_FIRMWARE_LIMITER;
pub use device_limits::DEVICE_SHADOW_LIMITER;
pub use device_limits::DEVICE_VALUES_LIMITER;
pub use device_limits::DeviceAuthGuard;
pub use device_limits::device_surface_limit;

mod device_values;
pub use device_values::CONNECTED_HEADER;
pub use device_values::ValuesFormat;
pub use device_values::bill_values_poll;
pub use device_values::values_limit_key;
pub use device_values::values_request;

mod environment;
pub use environment::is_local_dev;
pub use environment::root_url;

mod telemetry;
pub use telemetry::TelemetryHistoryPage;
pub use telemetry::ensure_pigeons_telemetry_endpoint_column;
pub use telemetry::get_flock_pigeon_ids;
pub use telemetry::query_telemetry_history_buckets_for_flock;
pub use telemetry::query_telemetry_history_buckets_for_pigeon;
pub use telemetry::query_telemetry_history_for_flock;
pub use telemetry::query_telemetry_history_for_pigeon;
pub use telemetry::stamp_forwarded_report;
pub use telemetry::write_telemetry_history_batch;

mod telemetry_batch;
pub use telemetry_batch::ResolvedReading;
pub use telemetry_batch::merge_batch;
pub use telemetry_batch::readings_from_body;

mod telemetry_latest;
pub use telemetry_latest::LegacyTelemetryRow;
pub use telemetry_latest::TelemetryBlob;
pub use telemetry_latest::fold_legacy_rows;
pub use telemetry_latest::parse_blob;
pub use telemetry_latest::to_latest;
pub use telemetry_latest::validate_telemetry_report;

mod greptime;
pub use greptime::build_line_protocol_batch;
pub use greptime::greptime_origin;
pub use greptime::post_line_protocol;
pub use greptime::query_greptime_history_for_pigeon;
pub use greptime::query_greptime_history_for_pigeons;
pub use greptime::url_encode_component;
pub use greptime::write_telemetry_default_batch;

mod firmware;
pub use firmware::FlockAccess;
pub use firmware::ensure_flock_firmware_table;
pub use firmware::firmware_object_key;
pub use firmware::list_flock_firmware;
pub use firmware::sha256_hex;
pub use firmware::{
  IMAGE_BUSY, NOT_SERVED, abandon, begin_catalog, bind_firmware, catalog_lock_key, delete_firmware,
  end_catalog, finish_assignment, hold_assignment, list_pigeon_firmware, lock_catalog_image,
  may_take_image, release_firmware, serves, upload_firmware,
};

mod ops_probe;
pub(crate) use ops_probe::ops_alert_email;
pub use ops_probe::probe_kratos_health;
pub use ops_probe::send_ops_email;

mod access_logins;
pub use access_logins::report_access_logins;

mod signups;
pub use signups::record_signup;
pub use signups::send_signup_digest;

mod consent;
pub use consent::load_terms_assent;
pub use consent::record_consent_event;
pub use consent::record_terms_assent;

mod contact;
pub use contact::notify_contact_submission;
pub use contact::store_contact_submission;

mod turnstile;
pub use turnstile::TurnstileVerdict;
pub use turnstile::verify_turnstile;

mod feedback;
pub use feedback::send_feedback_email;

mod errors;
pub use errors::erase_user_error_reports;
pub use errors::ingest_error_report;
pub use errors::sweep_error_retention;

mod dashboard_state;
pub use dashboard_state::delete_dashboard_state;
pub use dashboard_state::load_dashboard_state;
pub use dashboard_state::store_dashboard_state;

mod dashboards;
pub use dashboards::DashboardAccess;
pub use dashboards::DashboardOwner;
pub use dashboards::copy_name;
pub use dashboards::create_dashboard;
pub use dashboards::dashboard_access;
pub use dashboards::delete_dashboard;
pub use dashboards::list_dashboards;
pub use dashboards::load_dashboard;
pub use dashboards::resolve_dashboard_access;
pub use dashboards::stored_layout;
pub use dashboards::update_dashboard;

mod activity;
pub use activity::{close_after_response, open_activity, read_activity, sweep_activity};

mod orgs;
pub use orgs::FlockAction;
pub use orgs::Principal;
pub use orgs::accept_invite;
pub use orgs::authorize_flock;
pub use orgs::build_invite_url;
pub use orgs::change_member_role;
pub use orgs::create_invite;
pub use orgs::create_organization;
pub use orgs::ensure_org_tables;
pub use orgs::get_flock_with_pigeons;
pub use orgs::get_organization;
pub use orgs::list_org_invites;
pub use orgs::list_org_members;
pub use orgs::list_user_organizations;
pub use orgs::load_org_access;
pub use orgs::load_pigeon_holders;
pub use orgs::mint_invite_token;
pub use orgs::org_role_of;
pub use orgs::remove_member;
pub use orgs::revoke_invite;
pub use orgs::send_invite_email;
pub use orgs::transfer_flock;
pub use orgs::update_organization;

mod timezone;
pub use timezone::canonical_timezone;

mod alerts;
pub use alerts::allowed_alert_recipients;
pub use alerts::authorize_alert;
pub use alerts::check_telemetry_alerts_batch;
pub use alerts::create_flock_alert;
pub use alerts::create_pigeon_alert;
pub use alerts::delete_alert_definition;
pub use alerts::evaluate_scheduled_alerts;
pub use alerts::hide_alert_recipients;
pub use alerts::list_demo_pigeon_alerts;
pub use alerts::list_flock_alert_state;
pub use alerts::list_flock_alerts;
pub use alerts::list_pigeon_alert_state;
pub use alerts::list_pigeon_alerts;
pub use alerts::reset_pigeon_alert_state;
pub use alerts::update_alert_definition;
