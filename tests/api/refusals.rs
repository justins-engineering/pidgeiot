//! Requests without a session or a token.

use rstest::rstest;
use support::http::send;
use support::stack::api;
use support::{Timed, timed};

/// `docs/api.md`, dashboard authentication: no valid session cookie is a 401.
#[rstest]
fn a_caller_without_a_session_cannot_list_flocks(#[from(timed)] _timed: Timed) {
  let reply = send("GET", &api("/flocks"), &[], None);

  assert_eq!(reply.status, 401);
}
