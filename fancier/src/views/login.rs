use crate::components::{Alert, FormBuilder};
use crate::helpers::flow_expiry::{FlowTimes, use_flow_refresh};
use crate::helpers::{
  DisplayError, adopting_session, extract_ui_messages, kratos_return_to, session_already_available,
  url_query_param, view_network_error,
};
use crate::models::AlertVariant;
use crate::{Configuration, Create, Route, Session};
use dioxus::prelude::*;
use dioxus::router::Navigator;
use ory_kratos_client_wasm::apis::frontend_api::{create_browser_login_flow, get_login_flow};
use ory_kratos_client_wasm::models::AuthenticatorAssuranceLevel as Aal;
use ory_kratos_client_wasm::models::LoginFlow as KratosLoginFlow;

/// Starts a new login flow, the one request both a first visit and a stale form make.
async fn new_login_flow(nav: Navigator) -> Result<KratosLoginFlow, Element> {
  let config = Configuration::create();
  let return_to = kratos_return_to(true);
  match create_browser_login_flow(
    &config,
    None,
    None,
    return_to.as_deref(),
    None,
    None,
    None,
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
pub fn LoginFlow(flow: Option<String>) -> Element {
  // Someone sent here by their session lapsing gets told that, rather than
  // being dropped on a login form with no explanation for why the page
  // they asked for went away. Read outside the flow-fetch match so the
  // notice is up while the flow is still loading, not just after.
  let session = use_context::<Session>();
  let signed_out = (session.signed_out)();
  let nav = use_navigator();

  // 1. Fetch or initialize the flow natively
  let get_flow = use_resource(move || {
    let flow_param = flow.clone();

    async move {
      let config = Configuration::create();

      // The address bar, not the route prop, is the source of truth for
      // `?flow=`: SSG hydration restores the prerendered `flow: None` route
      // on every full-page load — see helpers::url_query_param.
      let flow_param = url_query_param("flow").or(flow_param);

      if let Some(id) = flow_param {
        match get_login_flow(&config, &id, None).await {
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

      new_login_flow(nav).await
    }
  });

  // A page left open outlives its flow, and the first submit after that
  // meets Kratos's "flow expired" message. Swap in a fresh flow when the
  // held one lapses; the form stays mounted, so typed text stays too.
  let mut replaced = use_signal(|| None::<KratosLoginFlow>);
  let replaced_flow = replaced.read();
  let fetched = get_flow.read();
  let shown = match (&*replaced_flow, &*fetched) {
    (Some(flow), _) | (None, Some(Ok(flow))) => Some(Ok(flow)),
    (None, Some(Err(err))) => Some(Err(err)),
    (None, None) => None,
  };
  // Only a plain sign-in. A re-authentication or second-factor flow is one
  // Kratos made for a live session; a plain new flow cannot stand in for it
  // and would hand the page to the adopt-a-session path, dropping the step.
  use_flow_refresh(
    shown
      .and_then(|s| s.ok())
      .filter(|flow| {
        flow.refresh != Some(true) && !matches!(flow.requested_aal, Some(Aal::Aal2 | Aal::Aal3))
      })
      .map(|flow| FlowTimes {
        id: flow.id.clone(),
        issued_at: flow.issued_at.clone(),
        expires_at: flow.expires_at.clone(),
      }),
    move || async move {
      let flow = new_login_flow(nav).await.ok()?;
      let id = flow.id.clone();
      replaced.set(Some(flow));
      Some(id)
    },
  );

  // 2. Render the UI
  rsx! {
    if signed_out {
      div { class: "mx-auto w-full max-w-lg mt-10",
        Alert { variant: AlertVariant::Warning,
          "Your session ended, so you were signed out. Sign in again to pick up where you left off."
        }
      }
    }
    match shown {
      Some(Ok(res)) => {
        let error_messages = extract_ui_messages(&res.ui);

        rsx! {
          h1 { class: "text-center text-2xl mt-10", "Sign In" }
          div { class: "mx-auto w-full max-w-lg",
            div { class: "mt-10",
              if !error_messages.is_empty() {
                div { class: "flex flex-col gap-2 mb-4",
                  for (variant , msg) in error_messages {
                    Alert { variant, persistent: false, "{msg}" }
                  }
                }
              }

              // Pure HTML submission. Browser handles the POST, strategy injection, and 303 Redirect.
              FormBuilder { ui: *res.ui.to_owned() }
              p { class: "text-sm leading-6 mt-4",
                "Don't have an account? "
                Link {
                  to: Route::RegisterFlow { flow: None },
                  class: "link-primary link-hover",
                  "Register →"
                }
              }
              // The recovery flow is reachable only from here; someone who
              // cannot sign in has no other way to find it.
              p { class: "text-sm leading-6",
                "Forgot your password? "
                Link {
                  to: Route::RecoveryFlow { flow: None },
                  class: "link-primary link-hover",
                  "Recover your account →"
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
          p { class: "animate-pulse", "Loading login flow..." }
        }
      },
    }
  }
}
