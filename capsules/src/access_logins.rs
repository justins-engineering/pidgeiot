//! Cloudflare Access login alerts: one record of Access's authentication log and the ops email
//! dovecote sends for the logins it has not mailed before.

use serde::Deserialize;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::email::inline;

/// One record of Cloudflare's Access authentication log
/// (`GET /accounts/{account_id}/access/logs/access_requests`). Cloudflare marks every field
/// optional, and the timestamp stays the string it sent.
#[derive(Deserialize, Debug, Clone, Default, PartialEq)]
pub struct AccessLogin {
  /// The event, `login` or `logout`.
  pub action: Option<String>,
  pub allowed: Option<bool>,
  /// The Access application's hostname.
  pub app_domain: Option<String>,
  /// The identity provider used, `onetimepin` for an emailed code.
  pub connection: Option<String>,
  pub created_at: Option<String>,
  pub ip_address: Option<String>,
  pub ray_id: Option<String>,
  pub user_email: Option<String>,
}

impl AccessLogin {
  /// What tells this login from every other: its Ray ID and time. `None` when Cloudflare sent
  /// neither, so two such records are never taken for one login.
  pub fn key(&self) -> Option<String> {
    let ray_id = self.ray_id.as_deref().unwrap_or("");
    let created_at = self.created_at.as_deref().unwrap_or("");
    if ray_id.is_empty() && created_at.is_empty() {
      return None;
    }
    Some([ray_id, " ", created_at].concat())
  }

  /// When the event happened. `None` when Cloudflare sent no time, or one that is not
  /// RFC 3339.
  pub fn created(&self) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(self.created_at.as_deref()?, &Rfc3339).ok()
  }

  /// Whether a person logged in or tried to. A service token or another non-identity event
  /// carries no user email, and a logout is not a login.
  pub fn is_login(&self) -> bool {
    let logout = self
      .action
      .as_deref()
      .is_some_and(|action| action.eq_ignore_ascii_case("logout"));
    let identity = self
      .user_email
      .as_deref()
      .is_some_and(|email| !email.trim().is_empty());
    identity && !logout
  }

  fn outcome(&self) -> &'static str {
    match self.allowed {
      Some(true) => "Login",
      Some(false) => "Blocked login",
      None => "Login attempt",
    }
  }
}

/// An upstream field made safe for one line of an email, `unknown` when absent.
fn field(value: &Option<String>) -> String {
  value
    .as_deref()
    .map(inline)
    .filter(|s| !s.is_empty())
    .unwrap_or_else(|| "unknown".to_string())
}

/// What precedes each of a login's fields in the body, in the order [`fields`] gives them.
const LABELS: [&str; 6] = [
  " to ",
  "\n  Who:   ",
  "\n  When:  ",
  "\n  From:  ",
  "\n  How:   ",
  "\n  Ray:   ",
];
const LOGIN_END: &str = "\n\n";
const FOOT: &str = "If a login here was not you, revoke its session in Cloudflare Zero Trust \
                    under Access, then check the Kratos identities for changes.\n";

/// A login's fields as the body prints them, application first.
fn fields(login: &AccessLogin) -> [String; 6] {
  [
    field(&login.app_domain),
    field(&login.user_email),
    field(&login.created_at),
    field(&login.ip_address),
    field(&login.connection),
    field(&login.ray_id),
  ]
}

/// Formats the ops email for `logins`, as `(subject, plain_text_body)`. The subject names no
/// person, because the mail sender logs it.
pub fn format_access_login_email(logins: &[AccessLogin]) -> (String, String) {
  let printed: Vec<[String; 6]> = logins.iter().map(fields).collect();
  let subject = match (logins, printed.as_slice()) {
    ([login], [[app, ..]]) => ["[OPS] ", login.outcome(), " to ", app].concat(),
    _ => [
      "[OPS] ",
      &logins.len().to_string(),
      " Cloudflare Access logins",
    ]
    .concat(),
  };

  let labels: usize = LABELS.iter().map(|label| label.len()).sum::<usize>() + LOGIN_END.len();
  let room: usize = logins
    .iter()
    .zip(&printed)
    .map(|(login, values)| {
      login.outcome().len() + labels + values.iter().map(String::len).sum::<usize>()
    })
    .sum();
  let mut text = String::with_capacity(room + FOOT.len());
  for (login, values) in logins.iter().zip(&printed) {
    text.push_str(login.outcome());
    for (label, value) in LABELS.iter().zip(values) {
      text.push_str(label);
      text.push_str(value);
    }
    text.push_str(LOGIN_END);
  }
  text.push_str(FOOT);

  (subject, text)
}

#[cfg(test)]
mod tests {
  use super::*;

  fn login(allowed: bool) -> AccessLogin {
    AccessLogin {
      action: Some("login".to_string()),
      allowed: Some(allowed),
      app_domain: Some("kratos-admin.pidgeiot.com".to_string()),
      connection: Some("onetimepin".to_string()),
      created_at: Some("2026-12-25T03:46:10Z".to_string()),
      ip_address: Some("203.0.113.7".to_string()),
      ray_id: Some("8f2c1d".to_string()),
      user_email: Some("owner@example.com".to_string()),
    }
  }

  #[test]
  fn a_record_without_a_user_email_is_not_a_login() {
    assert!(login(true).is_login());
    for user_email in [None, Some("  ".to_string())] {
      let token = AccessLogin {
        user_email,
        ..login(true)
      };
      assert!(!token.is_login());
    }
  }

  #[test]
  fn a_logout_is_not_a_login_and_any_other_action_is_reported() {
    let with = |action: Option<&str>| AccessLogin {
      action: action.map(str::to_string),
      ..login(true)
    };
    assert!(!with(Some("logout")).is_login());
    assert!(!with(Some("Logout")).is_login());
    assert!(with(None).is_login());
    assert!(with(Some("something new")).is_login());
  }

  #[test]
  fn cloudflares_record_parses_and_unknown_fields_are_ignored() {
    let parsed: AccessLogin = serde_json::from_str(
      r#"{"action":"login","allowed":true,"app_domain":"kratos-admin.pidgeiot.com",
          "app_uid":"df7e2w5f","connection":"onetimepin","created_at":"2026-12-25T03:46:10Z",
          "ip_address":"203.0.113.7","ray_id":"8f2c1d","user_email":"owner@example.com"}"#,
    )
    .expect("Failed to parse an Access log record");
    assert_eq!(parsed, login(true));
    let empty: AccessLogin = serde_json::from_str("{}").expect("Failed to parse an empty record");
    assert_eq!(empty, AccessLogin::default());
  }

  #[test]
  fn the_key_tells_two_logins_on_one_ray_apart() {
    let mut later = login(true);
    later.created_at = Some("2026-12-25T03:46:11Z".to_string());
    assert_ne!(login(true).key(), later.key());
    assert_eq!(
      login(true).key().as_deref(),
      Some("8f2c1d 2026-12-25T03:46:10Z")
    );
  }

  #[test]
  fn the_time_reads_as_rfc_3339_or_not_at_all() {
    let at = |created_at: Option<&str>| {
      let record = AccessLogin {
        created_at: created_at.map(str::to_string),
        ..login(true)
      };
      record.created().map(OffsetDateTime::unix_timestamp)
    };
    assert_eq!(at(Some("2026-12-25T03:46:10Z")), Some(1_798_170_370));
    assert_eq!(at(Some("2026-12-25T03:46:10.25Z")), Some(1_798_170_370));
    assert_eq!(at(Some("2026-12-25T05:46:10+02:00")), Some(1_798_170_370));
    assert_eq!(at(Some("yesterday")), None);
    assert_eq!(at(None), None);
  }

  #[test]
  fn a_record_with_no_ray_id_and_no_time_has_no_key() {
    let bare = AccessLogin {
      ray_id: None,
      created_at: None,
      ..login(true)
    };
    assert_eq!(bare.key(), None);
  }

  #[test]
  fn one_login_names_its_outcome_and_application_in_the_subject() {
    let (allowed, body) = format_access_login_email(&[login(true)]);
    assert_eq!(allowed, "[OPS] Login to kratos-admin.pidgeiot.com");
    assert!(body.starts_with(
      "Login to kratos-admin.pidgeiot.com\n  Who:   owner@example.com\n  \
       When:  2026-12-25T03:46:10Z\n  From:  203.0.113.7\n  How:   onetimepin\n  Ray:   8f2c1d\n\n"
    ));
    let (blocked, _) = format_access_login_email(&[login(false)]);
    assert_eq!(blocked, "[OPS] Blocked login to kratos-admin.pidgeiot.com");
  }

  #[test]
  fn several_logins_are_counted_and_each_is_listed() {
    let (subject, body) = format_access_login_email(&[login(true), login(false)]);
    assert_eq!(subject, "[OPS] 2 Cloudflare Access logins");
    assert!(body.contains("Login to kratos-admin.pidgeiot.com\n"));
    assert!(body.contains("Blocked login to kratos-admin.pidgeiot.com\n"));
  }

  #[test]
  fn an_upstream_newline_cannot_add_a_line() {
    let mut forged = login(false);
    forged.user_email = Some("x@y.io\n  Who:   owner@example.com".to_string());
    let (_, body) = format_access_login_email(&[forged]);
    assert_eq!(body.matches("\n  Who:").count(), 1);
    let missing = AccessLogin::default();
    let (subject, body) = format_access_login_email(&[missing]);
    assert_eq!(subject, "[OPS] Login attempt to unknown");
    assert!(body.contains("  Ray:   unknown\n"));
  }
}
