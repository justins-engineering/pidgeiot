//! Requests that are right in every way but for a NUL character, and the check that this alone gets
//! them refused.
//!
//! A test writes its request as text with [`MARK`] where the NUL belongs, so that what goes over
//! the wire is what the test shows and no JSON writer has a say in it.

use std::fmt::Debug;

use serde_json::Value;

use crate::http::Reply;

/// Stands for the NUL in a request a test writes down.
pub const MARK: char = '␀';

/// How JSON writes a NUL inside a string or a key.
pub const IN_JSON: &str = "\\u0000";

/// How an address writes a NUL.
pub const IN_QUERY: &str = "%00";

/// Sends the request with the NUL, which has to be a 400 in plain text that changes nothing `read`
/// shows. Then sends it without the NUL, which has to be answered with `taken` and has to change
/// what `read` shows: so the NUL alone was at fault, and `read` looks at the right place.
#[track_caller]
pub fn refuses_and_keeps<T: PartialEq + Debug>(
  request: &str,
  nul: &str,
  taken: u16,
  send: impl Fn(&str) -> Reply,
  read: impl Fn() -> T,
) {
  let before = read();
  let reply = send(&with(request, nul));
  let after = read();
  assert_eq!(
    (reply.status, &after),
    (400, &before),
    "the status of the request with a NUL, and what is stored after it"
  );
  assert_plain_text(&reply);

  let status = send(&with(request, "")).status;
  assert_eq!(status, taken, "the status of the request without the NUL");
  assert_ne!(read(), before, "the request without the NUL is stored");
}

/// Checks the two answers as [`refuses_and_keeps`] does, where nothing stored can be read.
#[track_caller]
pub fn refuses(request: &str, nul: &str, taken: u16, send: impl Fn(&str) -> Reply) {
  let reply = send(&with(request, nul));
  assert_eq!(reply.status, 400, "the status of the request with a NUL");
  assert_plain_text(&reply);

  let status = send(&with(request, "")).status;
  assert_eq!(status, taken, "the status of the request without the NUL");
}

/// The request with this in place of the mark.
#[track_caller]
pub fn with(request: &str, nul: &str) -> String {
  assert!(
    request.contains(MARK),
    "the request has no place for the NUL"
  );
  request.replace(MARK, nul)
}

#[track_caller]
fn assert_plain_text(reply: &Reply) {
  assert!(
    !reply.text.is_empty() && serde_json::from_str::<Value>(&reply.text).is_err(),
    "an error is plain text, not JSON"
  );
}
