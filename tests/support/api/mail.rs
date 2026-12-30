//! The mail a customer receives, read from MailSlurper.

use std::thread::sleep;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::http::send;
use crate::stack;

/// Waits for the verification mail to `address` and returns the six digits in its subject.
pub fn verification_code(address: &str) -> String {
  let deadline = Instant::now() + Duration::from_secs(30);
  while Instant::now() < deadline {
    if let Some(subject) = subject_of_mail_to(address) {
      return subject
        .split(|c: char| !c.is_ascii_digit())
        .find(|digits| digits.len() == 6)
        .expect("the subject of the verification mail holds six digits")
        .to_owned();
    }
    sleep(Duration::from_millis(250));
  }
  panic!("no verification mail arrived within 30 seconds");
}

/// Looks through every page: MailSlurper lists 50 mails at a time, and sign-ups run side by side.
fn subject_of_mail_to(address: &str) -> Option<String> {
  let mut page = 1;
  loop {
    let url = format!("{}/mail?pageNumber={page}", stack::address("TEST_MAIL_URL"));
    let list = send("GET", &url, &[], None).expect_status(200).json();
    let found = list["mailItems"].as_array().and_then(|mails| {
      mails.iter().find(|mail| {
        mail["toAddresses"]
          .as_array()
          .is_some_and(|to| to.iter().any(|one| one == address))
      })
    });
    if let Some(mail) = found {
      return mail["subject"].as_str().map(str::to_owned);
    }
    if page >= list["totalPages"].as_u64().unwrap_or(0) {
      return None;
    }
    page += 1;
  }
}

/// The text of every message Kratos shows with a form, for a set-up that was refused.
pub(crate) fn form_messages(flow: &Value) -> String {
  let nodes = flow["ui"]["nodes"].as_array().into_iter().flatten();
  std::iter::once(&flow["ui"])
    .chain(nodes)
    .filter_map(|part| part["messages"].as_array())
    .flatten()
    .filter_map(|message| message["text"].as_str())
    .collect::<Vec<_>>()
    .join(" ")
}
