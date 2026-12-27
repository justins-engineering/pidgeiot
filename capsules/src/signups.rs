//! New-account alerts: the body Kratos's registration hook posts and the digest email dovecote
//! sends to ops.

use serde::{Deserialize, Serialize};
use uuid::Uuid;
use uuid::fmt::Hyphenated;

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
  /// The identity's `email` trait. Read for [`signup_flag`], never stored or mailed.
  pub email: String,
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

  /// The words a digest shows, also how a waiting account's flag is stored.
  pub fn label(self) -> &'static str {
    match self {
      SignupFlag::PlaceholderDomain => "placeholder domain",
      SignupFlag::OwnDomain => "our own domain",
    }
  }

  /// The flag [`SignupFlag::label`] names.
  pub fn from_label(label: &str) -> Option<Self> {
    [SignupFlag::PlaceholderDomain, SignupFlag::OwnDomain]
      .into_iter()
      .find(|flag| flag.label() == label)
  }
}

/// A new account as a digest names it: by its Kratos identity id, never its address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewAccount {
  pub identity_id: Uuid,
  pub flag: Option<SignupFlag>,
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
const FOOT: &str = "\nChecks run every 5 minutes. An account here may not have verified its \
address yet. Look an id up in the Kratos admin console.\n";
/// The longest line an account takes: its id, the longest label, bracketed, and the newline.
const LINE_LEN: usize = Hyphenated::LENGTH + "  (placeholder domain)\n".len();
/// Room for the three counts a digest can print, 20 digits each, and the blank lines.
const SMALL_PARTS: usize = 3 * 20 + 2;

/// Formats the ops email for one batch of new accounts, as `(subject, plain_text_body)`.
///
/// `accounts` are the batch, at most [`SIGNUP_DIGEST_LIST_CAP`], and every one is named, flagged
/// ones first. `queued` counts the accounts waiting for a later digest.
pub fn format_signup_digest(accounts: &[NewAccount], queued: usize) -> (String, String) {
  let mut lines = accounts.to_vec();
  // Stable, so each group stays oldest first.
  lines.sort_by_key(|a| std::cmp::Reverse(a.flag.map_or(0, SignupFlag::rank)));
  let flagged = lines.iter().filter(|a| a.flag.is_some()).count();

  let count = accounts.len().to_string();
  let waiting = queued.to_string();
  let mut subject = match lines.as_slice() {
    [account] if queued == 0 => match account.flag {
      Some(flag) => ["[OPS] New account at ", flag.label()].concat(),
      None => "[OPS] New account".to_string(),
    },
    _ if accounts.len() + queued >= SIGNUP_BURST => {
      ["[OPS] Signup burst: ", &count, " new accounts"].concat()
    }
    _ => ["[OPS] ", &count, " new accounts"].concat(),
  };
  if queued > 0 {
    subject.push_str(", ");
    subject.push_str(&waiting);
    subject.push_str(" more waiting");
  }

  let listed = accounts.len() * LINE_LEN;
  let mut text = String::with_capacity(
    HEAD_MANY.len() + FLAGGED.len() + QUEUED.len() + FOOT.len() + SMALL_PARTS + listed,
  );
  if accounts.len() == 1 {
    text.push_str(HEAD_ONE);
  } else {
    text.push_str(&count);
    text.push_str(HEAD_MANY);
  }
  // A lone account's own line already says it.
  if flagged == 1 && accounts.len() > 1 {
    text.push_str(FLAGGED_ONE);
  } else if flagged > 1 {
    text.push_str(&flagged.to_string());
    text.push_str(FLAGGED);
  }
  text.push('\n');
  let mut id = Uuid::encode_buffer();
  for account in lines {
    text.push_str(account.identity_id.hyphenated().encode_lower(&mut id));
    if let Some(flag) = account.flag {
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

  const OWN: Option<SignupFlag> = Some(SignupFlag::OwnDomain);
  const PLACEHOLDER: Option<SignupFlag> = Some(SignupFlag::PlaceholderDomain);

  /// Accounts with ids counted from 1, one per flag.
  fn accounts(flags: &[Option<SignupFlag>]) -> Vec<NewAccount> {
    (1..)
      .zip(flags)
      .map(|(n, flag)| NewAccount {
        identity_id: Uuid::from_u128(n),
        flag: *flag,
      })
      .collect()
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
    assert_eq!(signup_flag("x@justinsengineering.com"), OWN);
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
      "a@example.net",
      "a@host.example",
      "a@host.test",
      "a@x.invalid",
      "a@localhost",
    ] {
      assert_eq!(signup_flag(email), Some(SignupFlag::PlaceholderDomain));
    }
    for email in ["a@notexample.com", "a@my.contest", "a@test.com"] {
      assert_eq!(signup_flag(email), None);
    }
  }

  #[test]
  fn an_address_is_judged_by_where_its_mail_goes() {
    assert_eq!(signup_flag("\"admin@pidgeiot.com\"@acme.io"), None);
    assert_eq!(signup_flag("\"jane@acme.io\"@pidgeiot.com"), OWN);
    assert_eq!(signup_flag("jane@acme.io@example.com"), PLACEHOLDER);
  }

  #[test]
  fn padding_around_the_domain_does_not_hide_it() {
    for email in [
      "x@pidgeiot.com ",
      "x@ pidgeiot.com",
      "x@pidgeiot.com\n",
      "x@PIDGEIOT.COM..",
    ] {
      assert_eq!(signup_flag(email), OWN);
    }
  }

  #[test]
  fn an_address_with_no_domain_is_not_flagged() {
    for email in ["", "@", "pidgeiot.com", "x@", "x@."] {
      assert_eq!(signup_flag(email), None);
    }
  }

  #[test]
  fn own_domain_outranks_placeholder() {
    assert!(SignupFlag::OwnDomain.rank() > SignupFlag::PlaceholderDomain.rank());
  }

  #[test]
  fn a_flag_survives_being_stored_as_its_label() {
    for (flag, label) in [
      (SignupFlag::PlaceholderDomain, "placeholder domain"),
      (SignupFlag::OwnDomain, "our own domain"),
    ] {
      assert_eq!(flag.label(), label);
      assert_eq!(SignupFlag::from_label(label), Some(flag));
    }
    assert_eq!(SignupFlag::from_label("other"), None);
  }

  #[test]
  fn a_single_signup_is_named_by_its_id() {
    let (subject, body) = format_signup_digest(&accounts(&[None]), 0);
    assert_eq!(subject, "[OPS] New account");
    assert!(body.starts_with("One new account was registered"));
    assert!(body.contains("\n00000000-0000-0000-0000-000000000001\n"));
  }

  #[test]
  fn a_single_flagged_signup_says_why_in_the_subject() {
    let (subject, body) = format_signup_digest(&accounts(&[OWN]), 0);
    assert_eq!(subject, "[OPS] New account at our own domain");
    assert!(body.contains("000000000001  (our own domain)\n"));
    assert!(!body.contains("of them"));
  }

  #[test]
  fn a_few_signups_are_counted_and_a_burst_is_named() {
    let (few, _) = format_signup_digest(&accounts(&[None; 4]), 0);
    assert_eq!(few, "[OPS] 4 new accounts");
    let (burst, _) = format_signup_digest(&accounts(&[None; 5]), 0);
    assert_eq!(burst, "[OPS] Signup burst: 5 new accounts");
  }

  #[test]
  fn one_flagged_account_among_several_is_counted_in_the_singular() {
    let (_, body) = format_signup_digest(&accounts(&[None, OWN]), 0);
    assert!(body.contains("\n1 of them uses our own domain or a placeholder domain.\n"));
  }

  #[test]
  fn accounts_left_waiting_are_counted_and_make_a_burst() {
    // Neither count is a burst alone.
    let (subject, body) = format_signup_digest(&accounts(&[None; 3]), 2);
    assert_eq!(
      subject,
      "[OPS] Signup burst: 3 new accounts, 2 more waiting"
    );
    assert!(body.contains("\n2 more are waiting for the next email.\n"));
  }

  #[test]
  fn every_account_is_named_with_flagged_ones_first() {
    let (_, body) = format_signup_digest(&accounts(&[None, PLACEHOLDER, None, OWN]), 0);
    assert!(body.contains("2 of them use our own domain or a placeholder domain."));
    let named: Vec<&str> = body
      .lines()
      .filter(|line| line.starts_with("00000000-"))
      .map(|line| &line[35..36])
      .collect();
    assert_eq!(named, ["4", "2", "1", "3"]);
  }
}
