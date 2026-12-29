mod ory_ui;
pub use ory_ui::autocomplete_token;
pub use ory_ui::continue_anchor_href;
pub use ory_ui::extract_ui_messages;
pub use ory_ui::field_message;
pub use ory_ui::input_type_token;
pub use ory_ui::onclick_trigger_fn;
pub use ory_ui::onload_trigger_fn;

mod ory_webauthn;
pub use ory_webauthn::invoke_webauthn_trigger;

mod ory_error;
pub use ory_error::{DisplayError, adopting_session, view_network_error};

mod lang;
pub use lang::set_lang;

mod json;
pub use json::parse_json_bool;
pub use json::parse_json_string;

mod url_query;
pub use url_query::url_query_param;

mod session_cookie;
pub use session_cookie::remove_session_cookie;
pub use session_cookie::session_cookie_valid;
pub use session_cookie::session_hint_seconds_remaining;
pub use session_cookie::write_session_hint_cookie;

mod session_end;
pub use session_end::{session_lost, watch_session_expiry};

mod session_start;
pub use session_start::{
  Adoption, adopt_kratos_session, kratos_return_to, kratos_settings_handoff,
  session_already_available,
};

mod return_to;
pub use return_to::{clear_return_to, stash_return_to, take_return_to};

pub mod browser;

mod download;
pub use download::{decode_base64, download_bytes, download_text_parts};

mod tar;
pub use tar::build_tar;

mod crypto;
pub use crypto::sha256_hex;

pub mod api_doc;

pub mod legal_doc;

pub mod connection_state;

pub mod flow_expiry;

pub mod firmware_repush;

pub mod config_layers;

pub mod move_flock;

pub mod device_credentials;

pub mod dict_log;

pub mod org_detail;

pub mod timezone;

pub mod gps_track;

pub mod svg_hover;

pub mod graph_store;

pub mod dashboard_layout;

pub mod telemetry_export;

mod page_meta;
pub use page_meta::page_title;

pub mod error_report;

mod timer;
pub use timer::sleep_ms;

mod visibility;
pub use visibility::is_page_hidden;

pub mod payment_note;

pub mod pricing_cards;

pub mod pricing_data;

pub mod tco_data;

pub mod rule_view;

pub mod rule_dry_run_view;

pub mod rule_builder_form;

/// Whether the caller can change a flock's alerts: anyone who reaches the flock but a viewer.
pub fn can_change_flock(session: &crate::LocalSession, flock_id: uuid::Uuid) -> bool {
  use dioxus::prelude::ReadableExt;
  match session.flocks.read().get(&flock_id).map(|f| f.org_id) {
    Some(None) => true,
    Some(Some(org)) => session
      .orgs
      .read()
      .get(&org)
      .is_some_and(|m| m.role != capsules::OrgRole::Viewer),
    None => false,
  }
}

/// Whether the caller can manage a flock: its own personal flock, or an org flock where it is an
/// owner or admin. dovecote makes the same check and has the last word.
pub fn can_manage_flock(session: &crate::LocalSession, flock_id: uuid::Uuid) -> bool {
  use dioxus::prelude::ReadableExt;
  match session.flocks.read().get(&flock_id).map(|f| f.org_id) {
    Some(None) => true,
    Some(Some(org)) => session
      .orgs
      .read()
      .get(&org)
      .is_some_and(|m| m.role.is_manager()),
    None => false,
  }
}
