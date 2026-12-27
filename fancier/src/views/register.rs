use crate::components::{Alert, FormBuilder, TermsNotice};
use crate::helpers::flow_expiry::{FlowTimes, use_flow_refresh};
use crate::helpers::{
  DisplayError, adopting_session, extract_ui_messages, kratos_return_to, session_already_available,
  url_query_param, view_network_error,
};
use crate::{Configuration, Create, Route};
use dioxus::prelude::*;
use dioxus::router::Navigator;
use ory_kratos_client_wasm::apis::frontend_api::{
  create_browser_registration_flow, get_registration_flow,
};
use ory_kratos_client_wasm::models::RegistrationFlow;
use ory_kratos_client_wasm::models::ui_node::GroupEnum;

/// Whether this registration step is the one that creates the account.
///
/// Kratos's default registration takes the profile traits first and asks
/// for a credential on a second step, with a full page load between them
/// that resets every signal, so a tick on the first step is gone by the
/// second. The credential step is the one carrying nodes outside the
/// default and profile groups; on a one-step flow that is the only step.
fn creates_the_identity(groups: impl Iterator<Item = GroupEnum>) -> bool {
  groups
    .into_iter()
    .any(|group| !matches!(group, GroupEnum::Default | GroupEnum::Profile))
}

/// Starts a new registration flow, the one request both a first visit and a
/// stale form make.
async fn new_registration_flow(nav: Navigator) -> Result<RegistrationFlow, Element> {
  let config = Configuration::create();
  // The same hand-back for the verification step Kratos runs after
  // registration, so that step ends on this host too.
  let return_to = kratos_return_to(true);
  match create_browser_registration_flow(
    &config,
    return_to.as_deref(),
    None,
    return_to.as_deref(),
    None,
    None,
  )
  .await
  {
    Ok(res) => Ok(res),
    // Already signed in, perhaps with the verification mail still
    // unread: adopt that session instead of showing Kratos's refusal,
    // which offers no way out.
    Err(ory_kratos_client_wasm::apis::Error::ResponseError(res))
      if session_already_available(&res.content) =>
    {
      nav.replace(Route::SetSessionCookie { state: true });
      Err(adopting_session())
    }
    Err(ory_kratos_client_wasm::apis::Error::ResponseError(res)) => {
      Err(res.view_response_content())
    }
    Err(e) => Err(view_network_error(&e)),
  }
}

#[component]
pub fn RegisterFlow(flow: Option<String>) -> Element {
  // Hoisted above the match below, which renders the form in only one of
  // its arms: a hook called from one arm would shift this scope's hook
  // indices as the flow resolves.
  let terms_ok = use_signal(|| false);
  let nav = use_navigator();

  // 1. Fetch or initialize the flow natively
  let get_flow = use_resource(move || {
    let flow_param = flow.clone();

    async move {
      let config = Configuration::create();

      // The address bar, not the route prop, is the source of truth for
      // `?flow=`: SSG hydration restores the prerendered `flow: None` route
      // on every full-page load — see helpers::url_query_param. Without
      // this, Kratos's 303 back to `?flow=<id>` after each form POST loses
      // its id here, so the SPA mints a brand-new flow and re-renders a
      // fresh empty form with no error, every time.
      let flow_param = url_query_param("flow").or(flow_param);

      if let Some(id) = flow_param {
        match get_registration_flow(&config, &id, None).await {
          Ok(res) => return Ok(res),
          Err(ory_kratos_client_wasm::apis::Error::ResponseError(res))
            if res.status == 410 || res.status == 404 || res.status == 403 =>
          {
            // Expired (410), unknown (404), or another browser's (403) flow
            // id: fall through and mint a fresh flow inline. Don't
            // nav.replace(flow: None) and rely on a fresh fetch instead —
            // use_resource's future does not rerun on the post-replace
            // rerender, so that approach hangs forever.
          }
          Err(ory_kratos_client_wasm::apis::Error::ResponseError(res))
            if session_already_available(&res.content) =>
          {
            nav.replace(Route::SetSessionCookie { state: true });
            return Err(adopting_session());
          }
          Err(ory_kratos_client_wasm::apis::Error::ResponseError(res)) => {
            return Err(res.view_response_content());
          }
          Err(e) => {
            return Err(view_network_error(&e));
          }
        }
      }

      new_registration_flow(nav).await
    }
  });

  // A form left open outlives its flow; swap in a fresh one when it lapses,
  // as the login page does. Only on the first step: the credential step's
  // flow carries the traits already entered, and replacing it would put the
  // person back on the first step without a word, so that step is left to
  // Kratos's own expiry handling.
  let mut replaced = use_signal(|| None::<RegistrationFlow>);
  let replaced_flow = replaced.read();
  let fetched = get_flow.read();
  let shown = match (&*replaced_flow, &*fetched) {
    (Some(flow), _) | (None, Some(Ok(flow))) => Some(Ok(flow)),
    (None, Some(Err(err))) => Some(Err(err)),
    (None, None) => None,
  };
  use_flow_refresh(
    shown
      .and_then(|s| s.ok())
      .filter(|flow| !creates_the_identity(flow.ui.nodes.iter().map(|node| node.group)))
      .map(|flow| FlowTimes {
        id: flow.id.clone(),
        issued_at: flow.issued_at.clone(),
        expires_at: flow.expires_at.clone(),
      }),
    move || async move {
      let flow = new_registration_flow(nav).await.ok()?;
      let id = flow.id.clone();
      replaced.set(Some(flow));
      Some(id)
    },
  );

  // 2. Render the UI
  match shown {
    Some(Ok(res)) => {
      let error_messages = extract_ui_messages(&res.ui);
      let credential_step = creates_the_identity(res.ui.nodes.iter().map(|node| node.group));

      rsx! {
        h1 { class: "text-center text-2xl mt-10", "Sign Up" }
        div { class: "mx-auto w-full max-w-lg",
          div { class: "mt-10",
            if !error_messages.is_empty() {
              div { class: "flex flex-col gap-2 mb-4",
                for (variant , msg) in error_messages {
                  Alert { variant, persistent: false, "{msg}" }
                }
              }
            }

            // Notice on every step, the box only on the one that creates
            // the account. Asking twice for the same act reads as a bug,
            // and the earlier step binds nobody to anything.
            div { class: "mb-6",
              TermsNotice { accepted: credential_step.then_some(terms_ok) }
            }

            // Pure HTML submission. `inert` is the whole enforcement here,
            // and it is allowed to be only a browser behaviour: an account
            // created without the tick meets the gate on its first
            // dashboard entry, which is where the record is written.
            div {
              "inert": (credential_step && !terms_ok()).then_some(""),
              class: if credential_step && !terms_ok() { "opacity-60" } else { "" },
              FormBuilder { ui: *res.ui.to_owned() }
            }
            p { class: "text-sm leading-6 mt-4",
              "Already have an account? "
              Link {
                to: Route::LoginFlow { flow: None },
                class: "link-primary link-hover",
                "Login →"
              }
            }
          }
        }
      }
    }
    Some(Err(err_elem)) => rsx! {
      div { class: "mx-auto max-w-lg mt-10", {err_elem.clone()} }
    },
    None => rsx! {
      div { class: "flex justify-center mt-10",
        p { class: "animate-pulse", "Loading registration flow..." }
      }
    },
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn only_the_step_that_asks_for_a_credential_creates_the_identity() {
    let profile_step = [GroupEnum::Default, GroupEnum::Default, GroupEnum::Profile];
    assert!(!creates_the_identity(profile_step.into_iter()));

    let password_step = [GroupEnum::Default, GroupEnum::Password, GroupEnum::Profile];
    assert!(creates_the_identity(password_step.into_iter()));

    // A passkey-only deployment asks for its credential on that step too.
    let passkey_step = [GroupEnum::Default, GroupEnum::Passkey];
    assert!(creates_the_identity(passkey_step.into_iter()));
  }

  const IDENTITY_SCHEMA: &str = include_str!("../../../schemas/kratos/identity.user.schema.json");

  /// One of the two patterns under the email trait's `not`, read from the schema that ships.
  fn address_pattern(pointer: &str) -> regex::Regex {
    let schema: serde_json::Value =
      serde_json::from_str(IDENTITY_SCHEMA).expect("Could not parse the identity schema");
    let source = schema
      .pointer(pointer)
      .and_then(|pattern| pattern.as_str())
      .expect("The email trait no longer carries its address rule");
    regex::Regex::new(source).expect("Could not compile the schema's address pattern")
  }

  /// Whether the schema refuses `email`: at our domain, and not the staging fixture.
  fn refused(email: &str) -> bool {
    let schema: serde_json::Value =
      serde_json::from_str(IDENTITY_SCHEMA).expect("Could not parse the identity schema");
    let rule = schema.pointer("/properties/traits/properties/email/not/allOf");
    // A third condition would loosen the rule without touching either pattern.
    assert_eq!(rule.and_then(|rule| rule.as_array()).map(Vec::len), Some(2));
    let ours = address_pattern("/properties/traits/properties/email/not/allOf/0/pattern");
    let fixture = address_pattern("/properties/traits/properties/email/not/allOf/1/not/pattern");
    ours.is_match(email) && !fixture.is_match(email)
  }

  #[test]
  fn signup_refuses_our_own_domain_in_any_case_and_on_any_subdomain() {
    for email in [
      "admin@pidgeiot.com",
      "Support@PidgeIoT.COM",
      "x@mail.pidgeiot.com",
      "x@a.b.pidgeiot.com",
      "\"jane@acme.io\"@pidgeiot.com",
    ] {
      assert!(refused(email), "{email}");
    }
  }

  #[test]
  fn only_the_exact_staging_fixture_gets_past_the_rule() {
    assert!(!refused("staging-catch@pidgeiot.com"));
    assert!(!refused("staging-catch+e2e.1_a-b@pidgeiot.com"));
    for email in [
      "Staging-Catch@pidgeiot.com",
      "staging-catch+@pidgeiot.com",
      "staging-catch+a b@pidgeiot.com",
      "staging-catch+x@mail.pidgeiot.com",
      "xstaging-catch@pidgeiot.com",
      "staging-catch.x@pidgeiot.com",
    ] {
      assert!(refused(email), "{email}");
    }
  }

  #[test]
  fn an_address_that_only_looks_like_ours_is_not_refused() {
    for email in [
      "jane@acme.io",
      "x@notpidgeiot.com",
      "x@pidgeiot.com.acme.io",
      "\"admin@pidgeiot.com\"@acme.io",
    ] {
      assert!(!refused(email), "{email}");
    }
  }
}
