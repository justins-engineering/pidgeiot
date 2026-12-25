//! New-account alerts: the body Kratos's registration hook posts and the digest email dovecote
//! sends to ops.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::email::inline;

/// The longest address stored: 64 bytes of local part, the `@` and 255 of domain.
pub const MAX_SIGNUP_EMAIL_BYTES: usize = 320;

/// Addresses a digest lists before it only counts the rest.
pub const SIGNUP_DIGEST_LIST_CAP: usize = 40;

/// Accounts in one digest from which its subject calls it a burst.
pub const SIGNUP_BURST: usize = 5;

/// Domains only we receive mail at, so nobody outside can verify an account there.
const OWN_DOMAINS: [&str; 3] = ["pidgeiot.com", "justinsengineering.com", "jes.contact"];

/// Domains and top-level names RFC 2606 reserves for examples and tests. None receives mail.
const PLACEHOLDER_DOMAINS: [&str; 7] = [
  "example.com",
  "example.net",
  "example.org",
  "example",
  "test",
  "invalid",
  "localhost",
];

/// Body of `POST /internal/signup`, posted by Kratos's after-registration web hook.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct SignupHookPayload {
  pub identity_id: Uuid,
  /// The identity's `email` trait.
  pub email: String,
}

impl SignupHookPayload {
  /// `email` as one line of at most [`MAX_SIGNUP_EMAIL_BYTES`], safe in an ops email.
  ///
  /// Cleaned, never refused: an account Kratos accepted is reported whatever its address looks
  /// like, or an odd address would be a way to register unseen.
  pub fn email_line(&self) -> String {
    let mut line = inline(&self.email);
    let mut end = line.len().min(MAX_SIGNUP_EMAIL_BYTES);
    while !line.is_char_boundary(end) {
      end -= 1;
    }
    line.truncate(end);
    line
  }
}

/// Why a new account's address stands out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignupFlag {
  PlaceholderDomain,
  OwnDomain,
}

impl SignupFlag {
  /// Sort key stored beside the address, so a digest lists the worst first. 0 is unflagged.
  pub fn rank(self) -> i16 {
    match self {
      SignupFlag::PlaceholderDomain => 1,
      SignupFlag::OwnDomain => 2,
    }
  }

  fn label(self) -> &'static str {
    match self {
      SignupFlag::PlaceholderDomain => "placeholder domain",
      SignupFlag::OwnDomain => "our own domain",
    }
  }
}

/// Whether `domain` is one of `list` or a subdomain of one.
fn in_domains(domain: &str, list: &[&str]) -> bool {
  list.iter().any(|d| {
    domain == *d
      || domain
        .strip_suffix(d)
        .is_some_and(|rest| rest.ends_with('.'))
  })
}

/// Flags an address at one of our own domains or at a placeholder domain.
///
/// ```
/// use capsules::signups::{SignupFlag, signup_flag};
///
/// assert_eq!(signup_flag("admin@pidgeiot.com"), Some(SignupFlag::OwnDomain));
/// assert_eq!(signup_flag("a@example.com"), Some(SignupFlag::PlaceholderDomain));
/// assert_eq!(signup_flag("jane@acme.io"), None);
/// ```
pub fn signup_flag(email: &str) -> Option<SignupFlag> {
  let (_, domain) = email.rsplit_once('@')?;
  let domain = domain.trim().trim_end_matches('.').to_ascii_lowercase();
  if in_domains(&domain, &OWN_DOMAINS) {
    return Some(SignupFlag::OwnDomain);
  }
  in_domains(&domain, &PLACEHOLDER_DOMAINS).then_some(SignupFlag::PlaceholderDomain)
}

const HEAD_ONE: &str = "One account was registered on PidgeIoT since the last check.\n";
const HEAD_MANY: &str = " accounts were registered on PidgeIoT since the last check.\n";
const FLAGGED: &str = " of them use our own domain or a placeholder domain.\n";
const MORE: &str = " more not listed\n";
const FOOT: &str =
  "\nChecks run every 5 minutes. An account here may not have verified its address yet.\n";
/// The most a listed address adds to its line: the longest label, bracketed, and the newline.
const LINE_EXTRA: usize = "  (placeholder domain)\n".len();
/// Room for the three counts a digest can print, 20 digits each, and its short fixed pieces.
const SMALL_PARTS: usize = 3 * 20 + "and \n".len();

/// Formats the ops email for the accounts registered since the last digest, as
/// `(subject, plain_text_body)`.
///
/// `emails` are the addresses to list, worst flag first, at most [`SIGNUP_DIGEST_LIST_CAP`].
/// `total` and `flagged` count every account waiting, listed or not. The subject names no
/// address, because the mail sender logs it.
pub fn format_signup_digest(emails: &[String], total: usize, flagged: usize) -> (String, String) {
  let count = total.to_string();
  let subject = match emails {
    [email] if total == 1 => match signup_flag(email) {
      Some(flag) => ["[OPS] New account at ", flag.label()].concat(),
      None => "[OPS] New account".to_string(),
    },
    _ if total >= SIGNUP_BURST => ["[OPS] Signup burst: ", &count, " new accounts"].concat(),
    _ => ["[OPS] ", &count, " new accounts"].concat(),
  };

  let listed: usize = emails.iter().map(|e| e.len() + LINE_EXTRA).sum();
  let mut text = String::with_capacity(
    HEAD_MANY.len() + FLAGGED.len() + MORE.len() + FOOT.len() + SMALL_PARTS + listed,
  );
  if total == 1 {
    text.push_str(HEAD_ONE);
  } else {
    text.push_str(&count);
    text.push_str(HEAD_MANY);
  }
  if flagged > 0 {
    text.push_str(&flagged.to_string());
    text.push_str(FLAGGED);
  }
  text.push('\n');
  for email in emails {
    text.push_str(email);
    if let Some(flag) = signup_flag(email) {
      text.push_str("  (");
      text.push_str(flag.label());
      text.push(')');
    }
    text.push('\n');
  }
  if total > emails.len() {
    text.push_str("and ");
    text.push_str(&(total - emails.len()).to_string());
    text.push_str(MORE);
  }
  text.push_str(FOOT);

  (subject, text)
}

#[cfg(test)]
mod tests {
  use super::*;

  fn emails(list: &[&str]) -> Vec<String> {
    list.iter().map(|e| e.to_string()).collect()
  }

  #[test]
  fn own_domains_and_their_subdomains_are_flagged() {
    assert_eq!(
      signup_flag("support@pidgeiot.com"),
      Some(SignupFlag::OwnDomain)
    );
    assert_eq!(
      signup_flag("Admin@Mail.PidgeIoT.com"),
      Some(SignupFlag::OwnDomain)
    );
    assert_eq!(signup_flag("x@jes.contact"), Some(SignupFlag::OwnDomain));
    assert_eq!(signup_flag("x@pidgeiot.com."), Some(SignupFlag::OwnDomain));
  }

  #[test]
  fn a_domain_that_only_ends_like_ours_is_not_flagged() {
    assert_eq!(signup_flag("x@notpidgeiot.com"), None);
    assert_eq!(signup_flag("x@pidgeiot.com.evil.io"), None);
  }

  #[test]
  fn reserved_example_and_test_names_are_flagged() {
    for email in [
      "a@example.com",
      "a@b.example.org",
      "a@host.test",
      "a@x.invalid",
    ] {
      assert_eq!(signup_flag(email), Some(SignupFlag::PlaceholderDomain));
    }
    assert_eq!(signup_flag("a@contest.com"), None);
  }

  #[test]
  fn own_domain_outranks_placeholder() {
    assert!(SignupFlag::OwnDomain.rank() > SignupFlag::PlaceholderDomain.rank());
  }

  #[test]
  fn a_single_signup_names_the_address_in_the_body_only() {
    let (subject, body) = format_signup_digest(&emails(&["jane@acme.io"]), 1, 0);
    assert_eq!(subject, "[OPS] New account");
    assert!(body.starts_with("One account was registered"));
    assert!(body.contains("\njane@acme.io\n"));
  }

  #[test]
  fn a_single_flagged_signup_says_why_in_the_subject() {
    let (subject, body) = format_signup_digest(&emails(&["admin@pidgeiot.com"]), 1, 1);
    assert_eq!(subject, "[OPS] New account at our own domain");
    assert!(body.contains("admin@pidgeiot.com  (our own domain)"));
  }

  #[test]
  fn a_few_signups_are_counted_and_a_burst_is_named() {
    let (few, _) = format_signup_digest(&emails(&["a@b.io", "c@d.io"]), 2, 0);
    assert_eq!(few, "[OPS] 2 new accounts");
    let (burst, body) = format_signup_digest(&emails(&["a@example.com"]), 37, 30);
    assert_eq!(burst, "[OPS] Signup burst: 37 new accounts");
    assert!(body.contains("30 of them use our own domain or a placeholder domain."));
    assert!(body.contains("and 36 more not listed"));
  }

  #[test]
  fn an_odd_address_is_cleaned_to_one_bounded_line() {
    let line = |email: &str| {
      SignupHookPayload {
        identity_id: Uuid::nil(),
        email: email.to_string(),
      }
      .email_line()
    };
    assert_eq!(line("jane@acme.io"), "jane@acme.io");
    assert_eq!(
      line("jane@acme.io\nadmin@pidgeiot.com"),
      "jane@acme.io admin@pidgeiot.com"
    );
    let long = line(&["é".repeat(400).as_str(), "@acme.io"].concat());
    assert_eq!(long.len(), MAX_SIGNUP_EMAIL_BYTES);
  }
}
