//! The catalog a crawler finds at the API's well-known address.

use rstest::rstest;
use serde_json::json;
use support::http::send;
use support::stack::{address, api};
use support::{Timed, timed};

const ROUTE: &str = "/.well-known/api-catalog";
const LINKSET: &str =
  r#"application/linkset+json; profile="https://www.rfc-editor.org/info/rfc9727""#;

/// It names the API by the address it was asked at, and the site for the documents. Wrangler hands
/// the backend that address without its port.
#[rstest]
fn a_crawler_reads_where_the_api_and_its_documents_are(#[from(timed)] _timed: Timed) {
  let own = address("TEST_API_URL");
  let (own, _port) = own.rsplit_once(':').expect("the address has a port");
  let site = address("TEST_DASHBOARD_URL");

  let reply = send("GET", &api(ROUTE), &[], None);

  assert_eq!(reply.status, 200);
  assert_eq!(reply.header("content-type"), Some(LINKSET));
  assert_eq!(
    reply.json(),
    json!({ "linkset": [
      {
        "anchor": format!("{own}/.well-known/api-catalog"),
        "item": [{ "href": format!("{own}/") }],
      },
      {
        "anchor": format!("{own}/"),
        "service-doc": [
          { "href": format!("{site}/api-reference/"), "type": "text/html" },
          { "href": format!("{site}/api-reference/index.md"), "type": "text/markdown" },
        ],
        "service-meta": [
          { "href": format!("{site}/auth.md"), "type": "text/markdown" },
          { "href": format!("{site}/llms.txt"), "type": "text/plain" },
        ],
      },
    ] })
  );
}

#[rstest]
fn a_crawler_can_ask_for_the_headers_alone(#[from(timed)] _timed: Timed) {
  let reply = send("HEAD", &api(ROUTE), &[], None);

  assert_eq!(reply.status, 200);
  assert_eq!(reply.header("content-type"), Some(LINKSET));
  assert_eq!(reply.text, "", "the body of an answer to HEAD");
}
