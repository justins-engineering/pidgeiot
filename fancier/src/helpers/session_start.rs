use crate::helpers::{url_query_param, write_session_hint_cookie};
use crate::models::AuthState;
use crate::{Configuration, Create, Route, Session};
use dioxus::logger::tracing::error;
use dioxus::prelude::*;
use ory_kratos_client_wasm::apis::Error;
use ory_kratos_client_wasm::apis::frontend_api::to_session;
use ory_kratos_client_wasm::models::Session as KratosSession;

/// How an attempt to adopt the browser's Kratos session ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Adoption {
  Adopted,
  /// A live session on an address nobody has verified. dovecote answers it
  /// 401, so the tab must not call itself signed in on it.
  Unverified,
  /// Kratos holds no session for this browser, so signing in is what is left.
  NoSession,
  /// No usable answer. A session may still exist, such as one waiting for its
  /// second factor, and the login page would hand that one straight back.
  Failed,
}

/// Brings this tab into its signed-in state from a session Kratos has
/// already established for the browser, and reports how that went.
///
/// The cookie that actually authenticates a request is Kratos's, `HttpOnly`
/// and invisible to script, so the only way to learn a session exists (and
/// when it lapses) is to ask -- hence the `whoami` round trip. What comes
/// back is recorded the one way the rest of the app reads it: the hint
/// cookie carrying the expiry, plus the auth signal. Every entry into a
/// signed-in state goes through here, so a session picked up mid-flow is
/// indistinguishable from one that came from the login form.
pub async fn adopt_kratos_session(mut session: Session) -> Adoption {
  let config = Configuration::create();

  match to_session(&config, None, None, None).await {
    Ok(kratos_session) => {
      if !has_verified_address(&kratos_session) {
        return Adoption::Unverified;
      }

      let Some(expires_at) = kratos_session.expires_at else {
        // Nothing to write a hint from, and an authenticated shell with no
        // deadline would never notice the session ending.
        error!("Kratos returned a valid session, but missing expiry.");
        return Adoption::Failed;
      };

      write_session_hint_cookie(&expires_at);
      // A fresh session is no longer a lapsed one, so the login view stops
      // explaining a sign-out that has been undone.
      session.signed_out.set(false);
      session.state.set(AuthState::Authenticated);
      Adoption::Adopted
    }
    Err(Error::ResponseError(res)) if res.status == 401 => Adoption::NoSession,
    Err(err) => {
      error!("Kratos session validation failed: {err:?}");
      Adoption::Failed
    }
  }
}

/// Whether the session's identity has proven at least one of its addresses,
/// the same rule dovecote and Kratos's login hook apply.
fn has_verified_address(session: &KratosSession) -> bool {
  session
    .identity
    .as_ref()
    .and_then(|identity| identity.verifiable_addresses.as_ref())
    .is_some_and(|addresses| addresses.iter().any(|address| address.verified))
}

/// Where Kratos should send the browser once the flow it is running ends:
/// this page's own origin, at the route that adopts (`state = true`) or
/// tears down (`state = false`) the session.
///
/// One Kratos instance serves every deployment of the dashboard, and the
/// after-flow URLs in its config name a single host. Left to that default,
/// a sign-in started on any other host is handed back to the configured
/// one and never adopts its session where it began. Kratos checks the value
/// against its own allowlist, so an origin it does not know is refused when
/// the flow is created rather than silently followed.
///
/// `None` where there is no browser to ask, which leaves Kratos to its
/// configured default.
pub fn kratos_return_to(state: bool) -> Option<String> {
  let origin = web_sys::window()?.location().origin().ok()?;
  Some(session_handoff_url(&origin, state))
}

/// Pure half of `kratos_return_to`. The route is spelled by the router so
/// the hand-back can never drift from what `SetSessionCookie` parses.
fn session_handoff_url(origin: &str, state: bool) -> String {
  format!("{origin}{}", Route::SetSessionCookie { state })
}

/// Whether the address bar shows Kratos handing this browser off to the
/// settings UI mid-flow.
///
/// Completing account recovery does not come back through
/// `/session/local?state=true` the way login and verification do: Kratos
/// issues the session itself and 303s straight to the settings UI with a
/// flow id, so the user can set a new password while the session is still
/// privileged. The SPA therefore arrives at a guarded route holding a real
/// session it has never heard of, and without this would bounce the user
/// back out to the login page it just recovered them past.
///
/// Narrow on purpose: a settings flow id in the URL is something only
/// Kratos puts there, and every other route keeps deciding it is signed out
/// from the hint cookie alone, at no network cost.
pub fn kratos_settings_handoff() -> bool {
  let Some(window) = web_sys::window() else {
    return false;
  };
  let Ok(path) = window.location().pathname() else {
    return false;
  };

  is_settings_handoff(&path, url_query_param("flow").as_deref())
}

/// Pure half of `kratos_settings_handoff`, split out to be testable off a
/// browser. Both slash forms count: wrangler serves the prerendered page at
/// `/settings/` and 307s the bare form to it.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
fn is_settings_handoff(path: &str, flow: Option<&str>) -> bool {
  matches!(path.trim_end_matches('/'), "/settings") && flow.is_some()
}

/// Whether a Kratos error body is its refusal to start a login or
/// registration flow because this browser already holds a valid session.
///
/// That refusal is not an error to the person reading it: they are signed
/// in, and the dashboard is where they meant to go.
pub fn session_already_available(body: &str) -> bool {
  body.contains("\"session_already_available\"")
}

#[cfg(test)]
mod tests {
  use super::{
    KratosSession, has_verified_address, is_settings_handoff, session_already_available,
    session_handoff_url,
  };
  use ory_kratos_client_wasm::models::verifiable_identity_address::ViaEnum;
  use ory_kratos_client_wasm::models::{Identity, VerifiableIdentityAddress};

  fn session_with(addresses: Option<&[bool]>) -> KratosSession {
    let mut identity = Identity::new("id".into(), "user".into(), "url".into(), None);
    identity.verifiable_addresses = addresses.map(|flags| {
      flags
        .iter()
        .map(|&verified| {
          VerifiableIdentityAddress::new("s".into(), "a@b.co".into(), verified, ViaEnum::Email)
        })
        .collect()
    });
    let mut session = KratosSession::new("sid".into());
    session.identity = Some(Box::new(identity));
    session
  }

  #[test]
  fn a_session_counts_only_with_a_verified_address() {
    assert!(has_verified_address(&session_with(Some(&[true]))));
    assert!(has_verified_address(&session_with(Some(&[false, true]))));
    assert!(!has_verified_address(&session_with(Some(&[false]))));
    assert!(!has_verified_address(&session_with(Some(&[]))));
    assert!(!has_verified_address(&session_with(None)));
    assert!(!has_verified_address(&KratosSession::new("sid".into())));
  }

  #[test]
  fn the_hand_back_names_the_origin_it_started_from() {
    assert_eq!(
      session_handoff_url("https://staging.pidgeiot.com", true),
      "https://staging.pidgeiot.com/session/local?state=true"
    );
    assert_eq!(
      session_handoff_url("http://localhost:4455", false),
      "http://localhost:4455/session/local?state=false"
    );
  }

  #[test]
  fn kratos_refusing_a_flow_for_a_live_session_is_recognised() {
    let body = r#"{"error":{"id":"session_already_available","code":400,"status":"Bad Request","reason":"A valid session was detected and thus login is not possible.","message":"The request was malformed or contained invalid parameters"}}"#;
    assert!(session_already_available(body));
    // Any other refusal still renders as the error it is.
    let other = r#"{"error":{"id":"security_csrf_violation","code":400,"status":"Bad Request","message":"A security violation was detected."}}"#;
    assert!(!session_already_available(other));
    assert!(!session_already_available(""));
  }

  #[test]
  fn settings_with_a_flow_id_is_a_handoff() {
    assert!(is_settings_handoff("/settings", Some("abc")));
    assert!(is_settings_handoff("/settings/", Some("abc")));
  }

  #[test]
  fn settings_without_a_flow_id_is_not() {
    assert!(!is_settings_handoff("/settings", None));
  }

  #[test]
  fn other_routes_are_not_handoffs() {
    // A flow id on a public Kratos route belongs to a flow that has not
    // established anything yet.
    assert!(!is_settings_handoff("/login", Some("abc")));
    assert!(!is_settings_handoff("/recovery", Some("abc")));
    assert!(!is_settings_handoff("/", Some("abc")));
    // Nothing that merely starts the same way counts either.
    assert!(!is_settings_handoff("/settings-export", Some("abc")));
  }
}
