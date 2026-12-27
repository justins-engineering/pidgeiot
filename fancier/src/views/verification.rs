use crate::components::{Alert, FormBuilder, WrongAddress};
use crate::helpers::{
  DisplayError, continue_anchor_href, extract_ui_messages, kratos_return_to, parse_json_string,
  url_query_param, view_network_error,
};
use crate::{Configuration, Create};
use dioxus::prelude::*;
use ory_kratos_client_wasm::apis::frontend_api::{
  create_browser_verification_flow, get_verification_flow,
};
use ory_kratos_client_wasm::models::{UiContainer, UiNodeAttributes};

/// The address the flow's code is for. Kratos keeps it as the value of the
/// resend button.
fn code_address(ui: &UiContainer) -> Option<String> {
  ui.nodes
    .iter()
    .find_map(|node| match node.attributes.as_ref() {
      UiNodeAttributes::Input(input) if input.name == "email" => {
        Some(parse_json_string(&input.value)).filter(|address| !address.is_empty())
      }
      _ => None,
    })
}

#[component]
pub fn VerificationFlow(flow: Option<String>) -> Element {
  // 1. Fetch or initialize the verification flow
  let get_flow = use_resource(move || {
    let flow_param = flow.clone();

    async move {
      let config = Configuration::create();

      // The address bar, not the route prop, is the source of truth for
      // `?flow=`: SSG hydration restores the prerendered `flow: None` route
      // on every full-page load — see helpers::url_query_param. Without
      // this, the post-registration redirect to `?flow=<id>` mints a NEW
      // verification flow (asking for an email address) instead of showing
      // the code-entry form for the flow Kratos just created.
      let flow_param = url_query_param("flow").or(flow_param);

      if let Some(id) = flow_param {
        match get_verification_flow(&config, &id, None).await {
          Ok(res) => {
            // Kratos v26 + `use_continue_with_transitions`: once the code is
            // accepted the flow reaches `passed_challenge`, and its UI is
            // just a success message plus a manual "Continue" anchor to the
            // after-verification return URL (/session/local?state=true).
            // Follow that transition automatically, because the SPA is
            // expected to consume it, not render it. Verifying then lands on
            // the login form, or on the dashboard for someone already signed
            // in, with no extra click. The success page still renders momentarily
            // below while the browser navigates.
            if res.state.as_ref().and_then(|s| s.as_str()) == Some("passed_challenge")
              && let Some(href) = continue_anchor_href(&res.ui)
              && let Some(window) = web_sys::window()
            {
              let _ = window.location().set_href(&href);
            }
            return Ok(res);
          }
          Err(ory_kratos_client_wasm::apis::Error::ResponseError(res))
            if res.status == 410 || res.status == 404 || res.status == 403 =>
          {
            // Expired (410), unknown (404), or another browser's (403) flow
            // id: fall through and mint a fresh flow inline. Don't
            // nav.replace(flow: None) and rely on a fresh fetch instead —
            // use_resource's future does not rerun on the post-replace
            // rerender, so that approach hangs forever.
          }
          Err(ory_kratos_client_wasm::apis::Error::ResponseError(res)) => {
            return Err(res.view_response_content());
          }
          Err(e) => {
            return Err(view_network_error(&e));
          }
        }
      }

      let return_to = kratos_return_to(true);
      match create_browser_verification_flow(&config, return_to.as_deref()).await {
        Ok(res) => Ok(res),
        Err(ory_kratos_client_wasm::apis::Error::ResponseError(res)) => {
          Err(res.view_response_content())
        }
        Err(e) => Err(view_network_error(&e)),
      }
    }
  });

  // 2. Render the UI
  match &*get_flow.read() {
    Some(Ok(res)) => {
      let error_messages = extract_ui_messages(&res.ui);
      // Our own courier dispatches in about a second; a recipient's mail
      // provider can hold the message for minutes. Say so where the wait
      // happens, so the code-entry form doesn't read as a failure.
      let state = res.state.as_ref().and_then(|s| s.as_str());
      let email_sent = state == Some("sent_email");
      let code_for = email_sent.then(|| code_address(&res.ui)).flatten();

      rsx! {
        h1 { class: "text-center text-2xl mt-10", "Account Verification" }
        div { class: "mx-auto w-full max-w-lg",
          div { class: "mt-10",
            if !error_messages.is_empty() {
              div { class: "flex flex-col gap-2 mb-4",
                for (variant , msg) in error_messages {
                  Alert { variant, persistent: false, "{msg}" }
                }
              }
            }

            // A code works only in the flow that mailed it, and this one has
            // mailed none. Changing an address in settings leads here.
            if state == Some("choose_method") {
              p { class: "mb-4 text-sm",
                "If we already emailed you a code, use the button in that email to enter it. Otherwise, ask for a new code here."
              }
            }

            // Pure HTML submission.
            FormBuilder { ui: *res.ui.to_owned() }

            WrongAddress { code_for }

            if email_sent {
              p { class: "mt-4 text-center text-sm text-base-content/60",
                "Emails can take a few minutes to arrive. If the code is not in your inbox yet, check your spam folder."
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
        p { class: "animate-pulse", "Loading verification flow..." }
      }
    },
  }
}

#[cfg(test)]
mod tests {
  use super::code_address;
  use ory_kratos_client_wasm::models::UiContainer;

  fn ui(email: &str) -> UiContainer {
    let json = r#"{"action": "http://kratos/v?flow=f1", "method": "POST", "nodes": [
      { "type": "input", "group": "code", "messages": [], "meta": {},
        "attributes": { "node_type": "input", "name": "code", "type": "text", "value": "123456",
                        "disabled": false } },
      { "type": "input", "group": "code", "messages": [], "meta": {}, "attributes": EMAIL }]}"#;
    serde_json::from_str(&json.replace("EMAIL", email)).unwrap()
  }

  #[test]
  fn the_address_a_code_is_for_is_read_off_the_resend_button() {
    let resend = r#"{ "node_type": "input", "name": "email", "type": "submit",
                      "value": "a@b.co", "disabled": false }"#;
    assert_eq!(code_address(&ui(resend)), Some("a@b.co".into()));
    let blank = r#"{ "node_type": "input", "name": "email", "type": "email", "disabled": false }"#;
    assert_eq!(code_address(&ui(blank)), None);
  }
}
