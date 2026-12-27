//! The way back for someone whose address cannot be verified because it is
//! wrong. Kratos sends the code only to the address on file, and the settings
//! page is out of reach: dovecote refuses an unverified session, and signup
//! creates none.

use crate::components::{Alert, OryLogOut};
use crate::config::KRATOS_BROWSER_URL;
use crate::helpers::{field_message, kratos_return_to};
use crate::models::AlertVariant;
use crate::{Configuration, Create, Route};
use dioxus::prelude::*;
use ory_kratos_client_wasm::apis::frontend_api::{create_browser_settings_flow, to_session};
use ory_kratos_client_wasm::models::{SettingsFlow, UiNodeAttributes};
use serde_json::{Value, json};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Headers, Request, RequestCredentials, RequestInit, RequestMode, Response};

/// How Kratos answered an address change.
#[derive(Clone, Debug, PartialEq)]
enum Outcome {
  /// Saved, with the verification flow Kratos opened for the new address
  /// when its reply names one.
  Saved(Option<String>),
  /// Refused, with Kratos's own reasons.
  Refused(Vec<String>),
  /// Kratos wants a fresh sign-in before an identifier changes, and an
  /// unverified account cannot sign in.
  SignInTooOld,
  Failed,
}

/// The profile submission that moves the address. Kratos writes the submitted
/// traits wholesale, so the others ride along, but only those the identity
/// schema still names: it refuses the whole change over a retired one.
fn profile_body(flow: &SettingsFlow, email: &str) -> Value {
  let stored = flow.identity.traits.clone().unwrap_or_default();
  let mut traits = json!({ "email": email });
  for key in ["phone", "marketing_emails"] {
    if let Some(value) = stored.get(key) {
      traits[key] = value.clone();
    }
  }
  for key in ["first", "last"] {
    if let Some(value) = stored["name"].get(key) {
      traits["name"][key] = value.clone();
    }
  }

  let csrf_token = flow
    .ui
    .nodes
    .iter()
    .find_map(|node| match node.attributes.as_ref() {
      UiNodeAttributes::Input(input) if input.name == "csrf_token" => input.value.clone(),
      _ => None,
    });

  json!({ "method": "profile", "csrf_token": csrf_token, "traits": traits })
}

/// Reads Kratos's reply to the submission, as plain JSON: the client's
/// `ContinueWith` model cannot parse a reply that carries one.
fn outcome(status: u16, body: &str) -> Outcome {
  let Ok(reply) = serde_json::from_str::<Value>(body) else {
    return Outcome::Failed;
  };

  match status {
    200 => Outcome::Saved(
      reply["continue_with"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|next| next["action"] == "show_verification_ui")
        .and_then(|next| next["flow"]["id"].as_str())
        .map(str::to_owned),
    ),
    400 => {
      let mut reasons = message_texts(&reply["ui"]["messages"]);
      for node in reply["ui"]["nodes"].as_array().into_iter().flatten() {
        reasons.extend(message_texts(&node["messages"]));
      }
      if reasons.is_empty() {
        Outcome::Failed
      } else {
        Outcome::Refused(reasons)
      }
    }
    403 if reply["error"]["id"] == "session_refresh_required" => Outcome::SignInTooOld,
    _ => Outcome::Failed,
  }
}

fn message_texts(messages: &Value) -> Vec<String> {
  messages
    .as_array()
    .into_iter()
    .flatten()
    .filter_map(|message| message["text"].as_str())
    .map(|text| field_message(text).to_owned())
    .collect()
}

/// Moves the signed-in identity's address through Kratos's settings flow.
async fn change_address(email: &str) -> Outcome {
  let return_to = kratos_return_to(true);
  let Ok(flow) =
    create_browser_settings_flow(&Configuration::create(), return_to.as_deref(), None).await
  else {
    return Outcome::Failed;
  };

  let mut url = String::with_capacity(KRATOS_BROWSER_URL.len() + 28 + flow.id.len());
  url.push_str(KRATOS_BROWSER_URL);
  url.push_str("/self-service/settings?flow=");
  url.push_str(&flow.id);

  submit(&url, &profile_body(&flow, email).to_string())
    .await
    .unwrap_or(Outcome::Failed)
}

async fn submit(url: &str, body: &str) -> Option<Outcome> {
  let headers = Headers::new().ok()?;
  headers.append("Accept", "application/json").ok()?;
  headers.append("Content-Type", "application/json").ok()?;

  let init = RequestInit::new();
  init.set_method("POST");
  init.set_mode(RequestMode::Cors);
  init.set_credentials(RequestCredentials::Include);
  init.set_headers(&headers);
  init.set_body(&JsValue::from_str(body));

  let request = Request::new_with_str_and_init(url, &init).ok()?;
  let response = JsFuture::from(web_sys::window()?.fetch_with_request(&request))
    .await
    .ok()?;
  let response = response.dyn_into::<Response>().ok()?;
  let text = JsFuture::from(response.text().ok()?)
    .await
    .ok()?
    .as_string()?;

  Some(outcome(response.status(), &text))
}

/// Whose verification page this is.
#[derive(Clone)]
enum Viewer {
  /// Signed in, on this unverified address.
  Unverified(String),
  SignedOut,
  Verified,
}

async fn viewer() -> Viewer {
  let Ok(session) = to_session(&Configuration::create(), None, None, None).await else {
    return Viewer::SignedOut;
  };
  let addresses = session
    .identity
    .and_then(|identity| identity.verifiable_addresses)
    .unwrap_or_default();
  if addresses.iter().any(|address| address.verified) {
    return Viewer::Verified;
  }
  match addresses.into_iter().next() {
    Some(address) => Viewer::Unverified(address.value),
    None => Viewer::Verified,
  }
}

/// Names the address of an unverified account and says how to correct it.
/// `code_for` is the address the page's flow made its code for, the only one
/// known for someone who is not signed in. Renders nothing for a verified account.
#[component]
pub fn WrongAddress(code_for: Option<String>) -> Element {
  let viewer = use_resource(viewer);
  let mut email = use_signal(String::new);
  let mut result = use_signal(|| None::<Outcome>);
  let mut busy = use_signal(|| false);

  let address = match (viewer.read().clone(), code_for) {
    (Some(Viewer::Unverified(address)), _) => address,
    (Some(Viewer::SignedOut), Some(address)) => {
      return rsx! {
        p { id: "verification-code-address", class: "mt-8 text-sm",
          "The code is for "
          strong { "{address}" }
          ". If that address is wrong, "
          Link {
            to: Route::RegisterFlow { flow: None },
            class: "link-primary link-hover",
            "sign up again"
          }
          " with the right one. If you already have devices on this account, write to support@pidgeiot.com and we will correct it."
        }
      };
    }
    _ => return rsx! {},
  };

  rsx! {
    div { id: "verification-wrong-address", class: "mt-8 text-sm",
      p {
        "This account's address is "
        strong { "{address}" }
        "."
      }
      details { class: "mt-2",
        summary { class: "cursor-pointer link", "Wrong address?" }
        form {
          class: "mt-3 flex flex-col gap-2",
          onsubmit: move |evt: FormEvent| async move {
              evt.prevent_default();
              busy.set(true);
              let answer = change_address(&email()).await;
              // A full load, so the verification page reads the flow from
              // the address bar as it does after signup.
              if let Outcome::Saved(flow) = &answer
                && let Some(window) = web_sys::window()
              {
                let mut href = String::from("/verification");
                if let Some(id) = flow {
                  href.push_str("?flow=");
                  href.push_str(id);
                }
                let _ = window.location().set_href(&href);
              }
              result.set(Some(answer));
              busy.set(false);
          },
          input {
            r#type: "email",
            name: "new-address",
            class: "input w-full",
            placeholder: "The right address",
            required: true,
            value: "{email}",
            oninput: move |evt| email.set(evt.value()),
          }
          button { r#type: "submit", class: "btn btn-primary", disabled: busy(), "Change address" }
        }
        match result() {
            Some(Outcome::Refused(reasons)) => rsx! {
              for reason in reasons {
                Alert { variant: AlertVariant::Error, persistent: true, "{reason}" }
              }
            },
            Some(Outcome::SignInTooOld) => rsx! {
              Alert { variant: AlertVariant::Error, persistent: true,
                "Changing the address needs a recent sign-in, and this account cannot sign in until its address is verified. Write to support@pidgeiot.com and we will correct it."
              }
            },
            Some(Outcome::Failed) => rsx! {
              Alert { variant: AlertVariant::Error, persistent: true,
                "The address could not be changed. Try again."
              }
            },
            Some(Outcome::Saved(_)) | None => rsx! {},
        }
      }
      // Every other page sends this session back here.
      div { class: "mt-4", OryLogOut {} }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::{Outcome, outcome, profile_body};
  use ory_kratos_client_wasm::models::SettingsFlow;
  use serde_json::json;

  const FLOW: &str = r#"{
    "id": "f1", "type": "browser", "state": "show_form",
    "expires_at": "2026-01-01T00:00:00Z", "issued_at": "2026-01-01T00:00:00Z",
    "request_url": "http://kratos/self-service/settings/browser",
    "identity": {
      "id": "i1", "schema_id": "user", "schema_url": "http://kratos/schemas/user",
      "traits": { "email": "old@example.com", "name": { "first": "A", "note": "x" },
                  "marketing_emails": true, "subscribed": true }
    },
    "ui": {
      "action": "http://kratos/self-service/settings?flow=f1", "method": "POST",
      "nodes": [
        { "type": "input", "group": "default", "messages": [], "meta": {},
          "attributes": { "node_type": "input", "name": "csrf_token", "type": "hidden",
                          "value": "token", "disabled": false } },
        { "type": "input", "group": "profile", "meta": {},
          "messages": [{ "id": 4000040, "type": "error", "text": "Enter a valid email address" }],
          "attributes": { "node_type": "input", "name": "traits.email", "type": "email",
                          "value": "nope", "disabled": false } }
      ]
    }
  }"#;

  #[test]
  fn the_submission_moves_the_address_and_leaves_retired_traits_behind() {
    let flow: SettingsFlow = serde_json::from_str(FLOW).unwrap();
    assert_eq!(
      profile_body(&flow, "new@example.com"),
      json!({
        "method": "profile",
        "csrf_token": "token",
        "traits": { "email": "new@example.com", "name": { "first": "A" }, "marketing_emails": true }
      })
    );
  }

  // Kratos drops a stored trait the submission leaves out, so one added to the
  // schema has to be added here too.
  #[test]
  fn the_submission_carries_every_trait_the_schema_names() {
    let schema: serde_json::Value = serde_json::from_str(include_str!(
      "../../../schemas/kratos/identity.user.schema.json"
    ))
    .unwrap();
    let mut flow: SettingsFlow = serde_json::from_str(FLOW).unwrap();
    let mut traits = json!({});
    for (key, rule) in schema["properties"]["traits"]["properties"]
      .as_object()
      .unwrap()
    {
      match rule["properties"].as_object() {
        Some(parts) => {
          for part in parts.keys() {
            traits[key][part] = json!("x");
          }
        }
        None => traits[key] = json!("x"),
      }
    }
    flow.identity.traits = Some(traits.clone());
    assert_eq!(profile_body(&flow, "x")["traits"], traits);
  }

  #[test]
  fn a_saved_change_hands_over_the_verification_flow_kratos_opened() {
    let mut saved: serde_json::Value = serde_json::from_str(FLOW).unwrap();
    saved["continue_with"] = json!([
      { "action": "redirect_browser_to", "redirect_browser_to": "http://app/settings?flow=f1",
        "flow": { "id": "f1" } },
      { "action": "show_verification_ui",
        "flow": { "id": "v1", "verifiable_address": "new@example.com" } }
    ]);
    assert_eq!(
      outcome(200, &saved.to_string()),
      Outcome::Saved(Some("v1".into()))
    );
    assert_eq!(outcome(200, FLOW), Outcome::Saved(None));
  }

  #[test]
  fn a_refusal_carries_the_reasons_kratos_gave() {
    assert_eq!(
      outcome(400, FLOW),
      Outcome::Refused(vec!["Enter a valid email address".into()])
    );
    // A taken address is refused on the form itself, our own domain as a bare "not failed".
    let mut refused: serde_json::Value = serde_json::from_str(FLOW).unwrap();
    refused["ui"]["messages"] = json!([{ "id": 4000007, "type": "error", "text": "Taken" }]);
    refused["ui"]["nodes"][1]["messages"][0]["text"] = json!("not failed");
    assert_eq!(
      outcome(400, &refused.to_string()),
      Outcome::Refused(vec![
        "Taken".into(),
        "This address cannot be used for an account.".into()
      ])
    );
  }

  #[test]
  fn a_sign_in_past_the_privileged_window_is_told_apart_from_other_failures() {
    let stale = r#"{"error":{"id":"session_refresh_required","code":403}}"#;
    assert_eq!(outcome(403, stale), Outcome::SignInTooOld);
    assert_eq!(
      outcome(403, r#"{"error":{"id":"security_csrf_violation"}}"#),
      Outcome::Failed
    );
    assert_eq!(outcome(500, ""), Outcome::Failed);
    assert_eq!(outcome(200, "not json"), Outcome::Failed);
  }
}
