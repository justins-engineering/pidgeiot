//! Which pages a browser lets read the routes that need no account.

use rstest::rstest;
use support::http::{Reply, send, send_bytes};
use support::stack::{address, api};
use support::{Timed, timed};

const NO_PIGEON: &str = "00000000-0000-4000-8000-000000000000";

/// The site alone is named, to whoever asks and whatever the answer is. A browser then keeps the
/// answer from every other page.
#[rstest]
#[case::the_site("")]
#[case::another_site("https://example.com")]
#[case::the_site_over_tls("https://localhost:14455")]
#[case::a_name_that_starts_like_it("http://localhost:14455.example.com")]
#[case::a_file("null")]
fn only_the_site_may_read_an_answer(#[from(timed)] _timed: Timed, #[case] origin: &str) {
  let site = address("TEST_DASHBOARD_URL");
  let origin = if origin.is_empty() { &site } else { origin };
  let headers = [("Origin", origin)];

  for (method, route, status) in [
    ("GET", "/.well-known/api-catalog".to_owned(), 200),
    ("HEAD", "/.well-known/api-catalog".to_owned(), 200),
    ("GET", format!("/demo/pigeons/{NO_PIGEON}/telemetry"), 404),
    (
      "GET",
      format!("/demo/pigeons/{NO_PIGEON}/telemetry/history"),
      404,
    ),
    ("GET", format!("/demo/pigeons/{NO_PIGEON}/alerts"), 404),
    ("DELETE", "/errors".to_owned(), 401),
  ] {
    let reply = send(method, &api(&route), &headers, None);
    assert_eq!(reply.status, status, "{method} {route}");
    assert_names_only(&site, &reply);
  }
  for route in ["/feedback", "/contact", "/errors"] {
    let headers = [headers[0], ("Content-Type", "application/json")];
    let reply = send_bytes("POST", &api(route), &headers, b"{}");
    assert_eq!(reply.status, 400, "POST {route}");
    assert_names_only(&site, &reply);
  }
  let headers = [headers[0], ("Content-Type", "application/json")];
  let message = br#"{"message":"The shadow editor loses my edits."}"#;
  let reply = send_bytes("POST", &api("/feedback"), &headers, message);
  assert_eq!(reply.status, 202);
  assert_names_only(&site, &reply);
}

/// A page has to ask before it posts JSON or takes a note back. Only the site is told yes, and what
/// it may send.
#[rstest]
#[case::the_site("")]
#[case::another_site("https://example.com")]
fn only_the_site_may_send_a_form(
  #[from(timed)] _timed: Timed,
  #[case] origin: &str,
  #[values(
    ("POST", "/feedback"),
    ("POST", "/contact"),
    ("POST", "/errors"),
    ("DELETE", "/errors")
  )]
  call: (&str, &str),
) {
  let (method, route) = call;
  let site = address("TEST_DASHBOARD_URL");
  let origin = if origin.is_empty() { &site } else { origin };
  let headers = [
    ("Origin", origin),
    ("Access-Control-Request-Method", method),
    ("Access-Control-Request-Headers", "content-type"),
  ];

  let reply = send("OPTIONS", &api(route), &headers, None);

  assert!((200..300).contains(&reply.status), "{}", reply.status);
  assert_names_only(&site, &reply);
  let methods = reply.header("access-control-allow-methods");
  assert!(lists(methods, method), "{methods:?}");
  let allowed = reply.header("access-control-allow-headers");
  assert!(lists(allowed, "content-type"), "{allowed:?}");
}

#[track_caller]
fn assert_names_only(site: &str, reply: &Reply) {
  assert_eq!(reply.header("access-control-allow-origin"), Some(site));
  let credentials = reply.header("access-control-allow-credentials");
  assert_eq!(credentials, Some("true"));
}

/// Whether a header's list has this entry, in any case.
fn lists(header: Option<&str>, entry: &str) -> bool {
  let mut entries = header.unwrap_or_default().split(',');
  entries.any(|one| one.trim().eq_ignore_ascii_case(entry))
}
