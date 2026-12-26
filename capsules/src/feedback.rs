//! User-feedback form types + email formatting -- shared by dovecote's
//! `POST /feedback` route and fancier's feedback modal.
//!
//! The email formatting lives here (not in dovecote's route/helper layer)
//! for the same reason `connection_state` does: it's pure string logic with
//! no Worker dependency, and `dovecote` is a wasm-only `cdylib` whose unit
//! tests can't run on a host target -- this crate's `cargo test -p capsules`
//! can, so the subject/body shape is directly testable.

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::email::inline;

/// Size cap enforced by dovecote's `POST /feedback` route on the `message`
/// field alone -- a few KB of prose is a long feedback note already, and the
/// whole payload lands verbatim in one ops email, so this is an abuse cap,
/// not a storage tuning knob. Exported so the dashboard's textarea can
/// pre-check (and `maxlength`) without duplicating the number, same
/// convention as `MAX_FIRMWARE_BYTES`/`MAX_LOG_DICTIONARY_BYTES`.
pub const MAX_FEEDBACK_MESSAGE_BYTES: usize = 4 * 1024;

/// Size cap on the entire raw `POST /feedback` request body, checked before
/// JSON parsing even starts -- the message cap above bounds the one
/// free-text field, this bounds everything else (so a payload can't smuggle
/// megabytes through `contact_email`/`page_context`/unknown keys).
pub const MAX_FEEDBACK_BODY_BYTES: usize = 8 * 1024;

/// Length cap on `contact_email` -- 254 octets is the RFC 5321 path limit;
/// anything longer is not a deliverable address.
pub const MAX_FEEDBACK_CONTACT_EMAIL_BYTES: usize = 254;

/// Length cap on `page_context` -- it's a dashboard route path (e.g.
/// `/flocks/<uuid>/pigeons/<id>`), not free text.
pub const MAX_FEEDBACK_PAGE_CONTEXT_BYTES: usize = 512;

/// Length cap on `diagnostics` -- machine-generated (the breadcrumb trail
/// plus the build hash, shape-only lines), so anything near this size is
/// being smuggled, not attached. Small enough that a maximal message plus
/// maximal diagnostics still fits the raw-body cap.
pub const MAX_FEEDBACK_DIAGNOSTICS_BYTES: usize = 2 * 1024;

/// The feedback form's category select. Wire values are snake_case
/// (`"bug"`, `"feature_request"`, `"general"`, `"problem"`); an unknown
/// value fails deserialization, which dovecote's route surfaces as a 400
/// rather than silently coercing.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FeedbackCategory {
  Bug,
  FeatureRequest,
  General,
  /// The persistent "Report a problem" affordance -- distinguished from
  /// `Bug` so the ops inbox can tell "something is broken for me right
  /// now" (arrives with diagnostics attached) from a considered bug
  /// write-up.
  Problem,
}

impl FeedbackCategory {
  /// Human-readable label used in the notification email's subject/body
  /// (and reusable by the dashboard's select options).
  pub fn label(&self) -> &'static str {
    match self {
      FeedbackCategory::Bug => "Bug report",
      FeedbackCategory::FeatureRequest => "Feature request",
      FeedbackCategory::General => "General feedback",
      FeedbackCategory::Problem => "Problem report",
    }
  }
}

/// Body for `POST /feedback`. Only `message` is required -- the route is
/// deliberately usable logged-out (public marketing pages link the same
/// form), so everything identifying is optional.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct FeedbackRequest {
  pub message: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub category: Option<FeedbackCategory>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub contact_email: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub page_context: Option<String>,
  /// Auto-attached context from the problem-report flow: the breadcrumb
  /// trail (method + route template + status, never bodies) and the build
  /// hash -- what makes "it broke when I clicked save" debuggable without
  /// asking the user to reproduce.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub diagnostics: Option<String>,
}

/// Who submitted the feedback, when a Kratos session was present on the
/// request -- resolved server-side by dovecote (never trusted from the
/// body), `None` for anonymous submissions.
#[derive(Debug, Clone, PartialEq)]
pub struct FeedbackSubmitter {
  pub user_id: String,
  pub email: Option<String>,
}

/// Where a submission that did not look like the site's form was sent from, as Cloudflare saw
/// it. Never the address.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FeedbackOrigin {
  pub country: Option<String>,
  /// The sending network's AS number and name.
  pub network: Option<String>,
}

/// Formats the ops notification email for one feedback submission.
/// Returns `(subject, plain_text_body)` for the platform's plain-text
/// senders. Pure function of its inputs so the exact output is
/// unit-testable below.
///
/// `origin` is `Some` only for a submission sent straight to the API. The subject and body then
/// say so. `None` proves nothing, because a script can send what the form sends. `ray_id` finds
/// the request and its address in the Worker's logs while they are kept.
pub fn format_feedback_email(
  req: &FeedbackRequest,
  submitter: Option<&FeedbackSubmitter>,
  origin: Option<&FeedbackOrigin>,
  ray_id: Option<&str>,
  submitted_at: OffsetDateTime,
) -> (String, String) {
  let category_label = req
    .category
    .map(|c| c.label())
    .unwrap_or(FeedbackCategory::General.label());

  // `[FEEDBACK]` prefix matches the `[OPS]`/`[SEVERITY]` subject convention
  // the other ops senders use, so inbox filters can key on one shape.
  let subject = match origin {
    Some(_) => ["[FEEDBACK] ", category_label, " sent straight to the API"].concat(),
    None => ["[FEEDBACK] ", category_label, " via the PidgeIoT dashboard"].concat(),
  };

  let submitted_at_str = submitted_at
    .format(&Rfc3339)
    .unwrap_or_else(|_| "unknown".to_string());

  let submitter_str = match submitter {
    Some(FeedbackSubmitter {
      user_id,
      email: Some(email),
    }) => format!("logged-in user {user_id} ({email})"),
    Some(FeedbackSubmitter {
      user_id,
      email: None,
    }) => format!("logged-in user {user_id} (no email trait)"),
    None => "anonymous (no session)".to_string(),
  };

  // One line each, or a line break in either would forge the fact rows below it.
  let fact = |value: &Option<String>| {
    value
      .as_deref()
      .map(inline)
      .filter(|s| !s.is_empty())
      .unwrap_or_else(|| "not provided".to_string())
  };
  let contact_str = fact(&req.contact_email);
  let page_str = fact(&req.page_context);

  let diagnostics_block = req
    .diagnostics
    .as_deref()
    .filter(|s| !s.trim().is_empty())
    .map(|d| {
      format!(
        "\nDiagnostics (attached automatically):\n\
         ----------------------------------------\n\
         {}\n\
         ----------------------------------------\n",
        d.trim()
      )
    })
    .unwrap_or_default();

  let (intro, origin_block) = match origin {
    Some(origin) => (
      "New feedback sent straight to the API, not through the site's feedback form.",
      [
        "Country:       ",
        origin.country.as_deref().unwrap_or("unknown"),
        "\nNetwork:       ",
        origin.network.as_deref().unwrap_or("unknown"),
        "\n",
      ]
      .concat(),
    ),
    None => (
      "New feedback submitted via the PidgeIoT dashboard feedback form.",
      String::new(),
    ),
  };

  let ray_str = ray_id.unwrap_or("unknown");

  let text = format!(
    "{intro}\n\
     \n\
     Category:      {category_label}\n\
     Submitted at:  {submitted_at_str}\n\
     Submitter:     {submitter_str}\n\
     Contact email: {contact_str}\n\
     Page:          {page_str}\n\
     {origin_block}\
     Ray ID:        {ray_str}\n\
     \n\
     Message:\n\
     ----------------------------------------\n\
     {}\n\
     ----------------------------------------\n\
     {diagnostics_block}",
    req.message.trim()
  );

  (subject, text)
}

#[cfg(test)]
mod tests {
  use super::*;
  use time::macros::datetime;

  fn base_request() -> FeedbackRequest {
    FeedbackRequest {
      message: "The shadow editor loses my edits when I switch tabs.".to_string(),
      category: Some(FeedbackCategory::Bug),
      contact_email: Some("reporter@example.com".to_string()),
      page_context: Some("/flocks/abc/pigeons/def".to_string()),
      diagnostics: None,
    }
  }

  #[test]
  fn subject_carries_category_label() {
    let (subject, _) = format_feedback_email(
      &base_request(),
      None,
      None,
      None,
      datetime!(2026-08-08 15:04:05 UTC),
    );
    assert_eq!(subject, "[FEEDBACK] Bug report via the PidgeIoT dashboard");
  }

  #[test]
  fn missing_category_defaults_to_general() {
    let mut req = base_request();
    req.category = None;
    let (subject, body) =
      format_feedback_email(&req, None, None, None, datetime!(2026-08-08 15:04:05 UTC));
    assert_eq!(
      subject,
      "[FEEDBACK] General feedback via the PidgeIoT dashboard"
    );
    assert!(body.contains("Category:      General feedback"));
  }

  #[test]
  fn body_carries_message_contact_page_and_timestamp() {
    let (_, body) = format_feedback_email(
      &base_request(),
      None,
      None,
      None,
      datetime!(2026-08-08 15:04:05 UTC),
    );
    assert!(body.contains("The shadow editor loses my edits when I switch tabs."));
    assert!(body.contains("Contact email: reporter@example.com"));
    assert!(body.contains("Page:          /flocks/abc/pigeons/def"));
    assert!(body.contains("Submitted at:  2026-08-08T15:04:05Z"));
  }

  #[test]
  fn anonymous_submission_is_labeled() {
    let (_, body) = format_feedback_email(
      &base_request(),
      None,
      None,
      None,
      datetime!(2026-08-08 15:04:05 UTC),
    );
    assert!(body.contains("Submitter:     anonymous (no session)"));
  }

  #[test]
  fn authenticated_submitter_includes_id_and_email() {
    let submitter = FeedbackSubmitter {
      user_id: "8dc58300-70e6-4484-99f3-18ff7487b6fd".to_string(),
      email: Some("owner@example.com".to_string()),
    };
    let (_, body) = format_feedback_email(
      &base_request(),
      Some(&submitter),
      None,
      None,
      datetime!(2026-08-08 15:04:05 UTC),
    );
    assert!(body.contains(
      "Submitter:     logged-in user 8dc58300-70e6-4484-99f3-18ff7487b6fd (owner@example.com)"
    ));
  }

  #[test]
  fn empty_optional_fields_render_not_provided() {
    let mut req = base_request();
    req.contact_email = Some("   ".to_string());
    req.page_context = None;
    let (_, body) =
      format_feedback_email(&req, None, None, None, datetime!(2026-08-08 15:04:05 UTC));
    assert!(body.contains("Contact email: not provided"));
    assert!(body.contains("Page:          not provided"));
  }

  #[test]
  fn diagnostics_block_renders_only_when_present() {
    let (_, without) = format_feedback_email(
      &base_request(),
      None,
      None,
      None,
      datetime!(2026-08-08 15:04:05 UTC),
    );
    assert!(!without.contains("Diagnostics"));

    let mut req = base_request();
    req.category = Some(FeedbackCategory::Problem);
    req.diagnostics =
      Some("build: dxh7a1e5a63c0523eb1\n-1200ms api GET /flocks -> 500".to_string());
    let (subject, with) =
      format_feedback_email(&req, None, None, None, datetime!(2026-08-08 15:04:05 UTC));
    assert_eq!(
      subject,
      "[FEEDBACK] Problem report via the PidgeIoT dashboard"
    );
    assert!(with.contains("Diagnostics (attached automatically):"));
    assert!(with.contains("-1200ms api GET /flocks -> 500"));
  }

  #[test]
  fn a_submission_sent_straight_to_the_api_says_so_and_names_its_origin() {
    let origin = FeedbackOrigin {
      country: Some("US".to_string()),
      network: Some("AS64500 Example Net".to_string()),
    };
    let (subject, body) = format_feedback_email(
      &base_request(),
      None,
      Some(&origin),
      None,
      datetime!(2026-08-08 15:04:05 UTC),
    );
    assert_eq!(subject, "[FEEDBACK] Bug report sent straight to the API");
    assert!(body.starts_with("New feedback sent straight to the API"));
    assert!(body.contains("Country:       US\nNetwork:       AS64500 Example Net\n"));
    assert!(body.contains("Ray ID:        unknown\n\nMessage:"));
  }

  #[test]
  fn a_form_submission_carries_its_ray_id_and_no_origin_lines() {
    let (_, body) = format_feedback_email(
      &base_request(),
      None,
      None,
      Some("8f2c1d0000000001"),
      datetime!(2026-08-08 15:04:05 UTC),
    );
    assert!(!body.contains("Country:"));
    assert!(body.contains(
      "Page:          /flocks/abc/pigeons/def\nRay ID:        8f2c1d0000000001\n\nMessage:"
    ));
  }

  #[test]
  fn a_line_break_in_a_field_cannot_forge_origin_lines() {
    let mut req = base_request();
    req.contact_email = Some("a@b.co\nCountry:       XX\nRay ID:        forged".to_string());
    req.page_context = Some("/x\r\nNetwork:       AS1 Forged".to_string());
    let origin = FeedbackOrigin {
      country: Some("US".to_string()),
      network: Some("AS64500 Example Net".to_string()),
    };
    let (_, body) = format_feedback_email(
      &req,
      None,
      Some(&origin),
      Some("8f2c1d0000000001"),
      datetime!(2026-08-08 15:04:05 UTC),
    );
    for label in ["Country:", "Network:", "Ray ID:"] {
      assert_eq!(body.lines().filter(|l| l.starts_with(label)).count(), 1);
    }
    assert!(body.contains("Contact email: a@b.co Country: XX Ray ID: forged\n"));
  }

  #[test]
  fn problem_category_wire_format() {
    assert_eq!(
      serde_json::to_string(&FeedbackCategory::Problem).unwrap(),
      "\"problem\""
    );
  }

  #[test]
  fn category_wire_format_is_snake_case() {
    assert_eq!(
      serde_json::to_string(&FeedbackCategory::FeatureRequest).unwrap(),
      "\"feature_request\""
    );
    let req: FeedbackRequest =
      serde_json::from_str(r#"{"message":"hi","category":"bug"}"#).unwrap();
    assert_eq!(req.category, Some(FeedbackCategory::Bug));
    assert!(
      serde_json::from_str::<FeedbackRequest>(r#"{"message":"hi","category":"spam"}"#).is_err()
    );
  }
}
