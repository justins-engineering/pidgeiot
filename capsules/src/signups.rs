//! New-account alerts: the body Kratos's registration hook posts and the digest email dovecote
//! sends to ops.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::email::inline;

/// The longest address stored: 64 bytes of local part, the `@` and 255 of domain.
pub const MAX_SIGNUP_EMAIL_BYTES: usize = 320;

/// Accounts one digest names. The rest wait for the next one, so none goes unnamed.
pub const SIGNUP_DIGEST_LIST_CAP: usize = 40;

/// Accounts waiting at one digest from which its subject calls it a burst.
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
  /// Sort key, so a digest lists the worst first.
  fn rank(self) -> u8 {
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

const HEAD_ONE: &str = "One new account was registered on PidgeIoT.\n";
const HEAD_MANY: &str = " new accounts were registered on PidgeIoT.\n";
const FLAGGED_ONE: &str = "1 of them uses our own domain or a placeholder domain.\n";
const FLAGGED: &str = " of them use our own domain or a placeholder domain.\n";
const QUEUED: &str = " more are waiting for the next email.\n";
const FOOT: &str =
  "\nChecks run every 5 minutes. An account here may not have verified its address yet.\n";
/// The most a listed address adds to its line: the longest label, bracketed, and the newline.
const LINE_EXTRA: usize = "  (placeholder domain)\n".len();
/// Room for the three counts a digest can print, 20 digits each, and the blank lines.
const SMALL_PARTS: usize = 3 * 20 + 2;

/// Formats the ops email for one batch of new accounts, as `(subject, plain_text_body)`.
///
/// `emails` are the batch, at most [`SIGNUP_DIGEST_LIST_CAP`], and every one is named, flagged
/// addresses first. `queued` counts the accounts waiting for a later digest. The subject names
/// no address, because the mail sender logs it.
pub fn format_signup_digest(emails: &[String], queued: usize) -> (String, String) {
  let mut lines: Vec<(&str, Option<SignupFlag>)> = emails
    .iter()
    .map(|e| (e.as_str(), signup_flag(e)))
    .collect();
  // Stable, so each group stays oldest first.
  lines.sort_by_key(|(_, flag)| std::cmp::Reverse(flag.map_or(0, SignupFlag::rank)));
  let flagged = lines.iter().filter(|(_, flag)| flag.is_some()).count();

  let count = emails.len().to_string();
  let waiting = queued.to_string();
  let mut subject = match lines.as_slice() {
    [(_, flag)] if queued == 0 => match flag {
      Some(flag) => ["[OPS] New account at ", flag.label()].concat(),
      None => "[OPS] New account".to_string(),
    },
    _ if emails.len() + queued >= SIGNUP_BURST => {
      ["[OPS] Signup burst: ", &count, " new accounts"].concat()
    }
    _ => ["[OPS] ", &count, " new accounts"].concat(),
  };
  if queued > 0 {
    subject.push_str(", ");
    subject.push_str(&waiting);
    subject.push_str(" more waiting");
  }

  let listed: usize = emails.iter().map(|e| e.len() + LINE_EXTRA).sum();
  let mut text = String::with_capacity(
    HEAD_MANY.len() + FLAGGED.len() + QUEUED.len() + FOOT.len() + SMALL_PARTS + listed,
  );
  if emails.len() == 1 {
    text.push_str(HEAD_ONE);
  } else {
    text.push_str(&count);
    text.push_str(HEAD_MANY);
  }
  // A lone account's own line already says it.
  if flagged == 1 && emails.len() > 1 {
    text.push_str(FLAGGED_ONE);
  } else if flagged > 1 {
    text.push_str(&flagged.to_string());
    text.push_str(FLAGGED);
  }
  text.push('\n');
  for (email, flag) in lines {
    text.push_str(email);
    if let Some(flag) = flag {
      text.push_str("  (");
      text.push_str(flag.label());
      text.push(')');
    }
    text.push('\n');
  }
  if queued > 0 {
    text.push('\n');
    text.push_str(&waiting);
    text.push_str(QUEUED);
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
    let (subject, body) = format_signup_digest(&emails(&["jane@acme.io"]), 0);
    assert_eq!(subject, "[OPS] New account");
    assert!(body.starts_with("One new account was registered"));
    assert!(body.contains("\njane@acme.io\n"));
  }

  #[test]
  fn a_single_flagged_signup_says_why_in_the_subject() {
    let (subject, body) = format_signup_digest(&emails(&["admin@pidgeiot.com"]), 0);
    assert_eq!(subject, "[OPS] New account at our own domain");
    assert!(body.contains("admin@pidgeiot.com  (our own domain)"));
    assert!(!body.contains("of them"));
  }

  #[test]
  fn a_few_signups_are_counted_and_a_burst_is_named() {
    let (few, _) = format_signup_digest(&emails(&["a@b.io", "c@d.io"]), 0);
    assert_eq!(few, "[OPS] 2 new accounts");
    let five = emails(&["a@b.io", "c@d.io", "e@f.io", "g@h.io", "i@j.io"]);
    let (burst, _) = format_signup_digest(&five, 0);
    assert_eq!(burst, "[OPS] Signup burst: 5 new accounts");
  }

  #[test]
  fn one_flagged_address_among_several_is_counted_in_the_singular() {
    let (_, body) = format_signup_digest(&emails(&["jane@acme.io", "admin@pidgeiot.com"]), 0);
    assert!(body.contains("\n1 of them uses our own domain or a placeholder domain.\n"));
  }

  #[test]
  fn accounts_left_waiting_are_counted_and_make_a_burst() {
    let batch = vec!["a@b.io".to_string(); SIGNUP_DIGEST_LIST_CAP];
    let (subject, body) = format_signup_digest(&batch, 7);
    assert_eq!(
      subject,
      "[OPS] Signup burst: 40 new accounts, 7 more waiting"
    );
    assert!(body.contains("\n7 more are waiting for the next email.\n"));
  }

  #[test]
  fn every_address_is_named_with_flagged_ones_first() {
    let batch = emails(&[
      "jane@acme.io",
      "a@example.com",
      "sam@acme.io",
      "admin@pidgeiot.com",
    ]);
    let (_, body) = format_signup_digest(&batch, 0);
    assert!(body.contains("2 of them use our own domain or a placeholder domain."));
    let at = |needle: &str| {
      body
        .find(needle)
        .expect("Failed to find an address in the digest")
    };
    assert!(at("admin@pidgeiot.com") < at("a@example.com"));
    assert!(at("a@example.com") < at("jane@acme.io"));
    assert!(at("jane@acme.io") < at("sam@acme.io"));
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
