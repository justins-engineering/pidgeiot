//! What a browser reports by itself when the dashboard breaks. No route shows these reports, so
//! they are read with the test's own SQL.

use rstest::rstest;
use serde_json::{Value, json};
use support::db::db;
use support::forms::{TEXT, new_words, post_form, report, stored_report, stored_reports};
use support::internal::new_identity;
use support::stack::address;
use support::timing::now;
use support::{Customer, Timed, shared_customer, timed};

const DAY: i64 = 24 * 60 * 60;

/// The browser sends its cookies along, and still the report names nobody.
#[rstest]
#[case::signed_out(false)]
#[case::signed_in(true)]
fn a_report_is_stored_as_sent_and_without_an_account(
  #[from(timed)] _timed: Timed,
  shared_customer: &Customer,
  #[case] signed_in: bool,
) {
  let (words, event) = (new_words(), new_identity());
  let steps = json!([
    { "age_ms": 1200, "kind": "nav", "detail": "/flocks" },
    { "age_ms": 300, "kind": "api", "detail": "GET /flocks -> 500" },
  ]);
  let mut sent = report(&words);
  sent["build"] = json!("dxh7a1e5a63c0523eb1");
  sent["user_agent"] = json!("Porch/1.0 (Linux)");
  sent["stack"] = json!("at porch (src/porch.rs:4:2)");
  sent["breadcrumbs"] = steps.clone();
  sent["client_event_id"] = json!(event);

  let from = signed_in.then_some(shared_customer);
  let reply = post_form(from, "/errors", TEXT, &sent.to_string());

  assert_eq!(reply.status, 202);
  assert_eq!(reply.json(), json!({}));
  let mut stored = stored_report(&words);
  let fields = stored.as_object_mut().expect("a record is an object");
  fields.remove("occurred_at");
  let group = fields["group"].as_object_mut().expect("a group");
  group.remove("signature");
  assert_eq!(
    stored,
    json!({
      "message": words, "route": "/flocks", "build": "dxh7a1e5a63c0523eb1",
      "user_agent": "Porch/1.0 (Linux)", "stack": "at porch (src/porch.rs:4:2)",
      "breadcrumbs": steps, "client_event_id": event, "user_id": null, "note": null,
      "group": {
        "kind": "rust_panic", "message": words, "location": "src/porch.rs:4:2", "occurrences": 1,
      },
    })
  );
}

/// The group is kept for good, so it holds none of what could point at someone. The report itself,
/// which is thrown away after 90 days, keeps the message as it was.
#[rstest]
#[case::an_id("1f0c9a52-7d3e-4b8a-9c41-5e2d7f60b3a8")]
#[case::a_long_hex_number("9f86d081884c7d659a2feaa0c55ad015")]
#[case::a_long_token("QWxhZGRpbjpvcGVuIHNlc2FtZTEyMzQ1Njc4OTA")]
#[case::an_address("ada.lovelace@example.com")]
#[case::a_number("4711")]
fn a_group_keeps_nothing_that_points_at_someone(#[from(timed)] _timed: Timed, #[case] what: &str) {
  let words = new_words();
  let message = format!("{words} no pigeon {what} here");

  let reply = post_form(None, "/errors", TEXT, &report(&message).to_string());

  assert_eq!(reply.status, 202);
  let stored = stored_report(&words);
  assert_eq!(stored["message"], message);
  let kept = stored["group"]["message"].as_str().expect("a message");
  assert!(!kept.contains(what), "the group keeps it: {kept}");
  let around = kept.starts_with(&format!("{words} no pigeon ")) && kept.ends_with(" here");
  assert!(around, "the group lost the words around it: {kept}");
}

#[rstest]
#[case::an_id("1f0c9a52-7d3e-4b8a-9c41-5e2d7f60b3a8")]
#[case::a_long_hex_number("9f86d081884c7d659a2feaa0c55ad015")]
#[case::a_number("4711")]
fn a_stored_route_keeps_nothing_that_points_at_someone(
  #[from(timed)] _timed: Timed,
  #[case] what: &str,
) {
  let words = new_words();
  let mut sent = report(&words);
  sent["route"] = json!(format!("/flocks/{what}/config?token=sesame"));

  let reply = post_form(None, "/errors", TEXT, &sent.to_string());

  assert_eq!(reply.status, 202);
  let stored = stored_report(&words);
  let route = stored["route"].as_str().expect("a route");
  assert!(!route.contains("sesame"), "the query is kept: {route}");
  assert!(
    route.starts_with("/flocks/") && route.ends_with("/config"),
    "the route lost what it is about: {route}"
  );
  assert!(!route.contains(what), "the route keeps it: {route}");
}

/// Two reports that differ only in whom they are about are one fault. Another place in the code or
/// another kind is another fault.
#[rstest]
fn reports_of_one_fault_are_counted_together(#[from(timed)] _timed: Timed) {
  let words = new_words();
  let first = report(&format!("{words} no pigeon {}", new_identity()));
  let second = report(&format!("{words} no pigeon {}", new_identity()));
  let mut elsewhere = second.clone();
  elsewhere["location"] = json!("src/shed.rs:9:1");
  let mut of_another_kind = second.clone();
  of_another_kind["kind"] = json!("unsupported_browser");

  for one in [&first, &second, &elsewhere, &of_another_kind] {
    let reply = post_form(None, "/errors", TEXT, &one.to_string());
    assert_eq!(reply.status, 202);
  }

  let stored = stored_reports(&words);
  let groups: Vec<_> = stored.iter().map(|one| &one["group"]).collect();
  assert_eq!(groups.len(), 4);
  assert_eq!(groups[0], groups[1]);
  let counts: Vec<_> = groups.iter().map(|group| &group["occurrences"]).collect();
  assert_eq!(counts, [2, 2, 1, 1]);
  let signature = |at: usize| &groups[at]["signature"];
  assert_ne!(signature(2), signature(0), "another place in the code");
  assert_ne!(signature(3), signature(0), "another kind");
  assert_ne!(signature(3), signature(2));
  assert_eq!(groups[3]["kind"], "unsupported_browser");
}

/// A script from elsewhere is counted under where it came from. `null` leaves a field out, and
/// `SITE` stands for the dashboard's own address.
#[rstest]
#[case::by_its_place(
  json!("https://beacon.example.com/b.min.js:1:4242"), json!(null),
  json!(["third_party", "https://beacon.example.com"])
)]
#[case::by_its_top_frame(
  json!(null), json!("at send (https://beacon.example.com/b.min.js:1:4242)\nat SITE/app.js:1:2"),
  json!(["third_party", "https://beacon.example.com"])
)]
#[case::an_extension(
  json!("chrome-extension://abcdefgh/content.js:3:7"), json!(null),
  json!(["third_party", "chrome-extension://abcdefgh"])
)]
#[case::our_own_script(
  json!("SITE/assets/app.js:1:2"), json!(null), json!(["js_exception", "SITE/assets/app.js:1:2"])
)]
#[case::our_own_under_a_foreign_frame(
  json!("SITE/assets/app.js:1:2"), json!("at send (https://beacon.example.com/b.min.js:1:4242)"),
  json!(["js_exception", "SITE/assets/app.js:1:2"])
)]
#[case::a_blob_of_ours(
  json!("blob:SITE/1f0c:1:2"), json!(null), json!(["js_exception", "blob:SITE/1f0c:1:2"])
)]
#[case::webassembly(
  json!("wasm://wasm/00a1:1:2"), json!(null), json!(["js_exception", "wasm://wasm/00a1:1:2"])
)]
#[case::from_nowhere(json!(null), json!(null), json!(["js_exception", null]))]
fn a_script_from_elsewhere_is_told_apart_from_our_own(
  #[from(timed)] _timed: Timed,
  #[case] location: Value,
  #[case] stack: Value,
  #[case] expected: Value,
) {
  let words = new_words();
  let mut sent = report(&words);
  sent["kind"] = json!("js_exception");
  sent["location"] = location;
  sent["stack"] = stack;
  let site = address("TEST_DASHBOARD_URL");

  let body = sent.to_string().replace("SITE", &site);
  let reply = post_form(None, "/errors", TEXT, &body);

  assert_eq!(reply.status, 202);
  let group = &stored_report(&words)["group"];
  let expected = expected.to_string().replace("SITE", &site);
  let found = json!([group["kind"], group["location"]]).to_string();
  assert_eq!(found, expected);
}

/// A packed script throws from another column in every release. Those of one other site are one
/// group; two places in our own script stay two.
#[rstest]
#[case::another_site("https://beacon.example.com", 1)]
#[case::our_own("SITE", 2)]
fn a_foreign_script_makes_one_group_whatever_the_column(
  #[from(timed)] _timed: Timed,
  #[case] site: &str,
  #[case] groups: usize,
) {
  let words = new_words();
  let site = site.replace("SITE", &address("TEST_DASHBOARD_URL"));

  for column in [17, 4242] {
    let mut sent = report(&words);
    sent["kind"] = json!("js_exception");
    sent["location"] = json!(format!("{site}/b.min.js:1:{column}"));
    let reply = post_form(None, "/errors", TEXT, &sent.to_string());
    assert_eq!(reply.status, 202);
  }

  let stored = stored_reports(&words);
  assert_eq!(stored.len(), 2);
  let mut seen: Vec<_> = stored
    .iter()
    .map(|one| one["group"]["signature"].as_str().expect("a signature"))
    .collect();
  seen.dedup();
  assert_eq!(seen.len(), groups);
}

/// What a mail program's link scanner leaves behind is not a fault of the site. All three parts
/// have to be there, in this order.
#[rstest]
#[case::the_scanner(
  "Object Not Found Matching Id:3, MethodName:update, ParamCount:4",
  "third_party"
)]
#[case::two_parts(
  "Object Not Found Matching Id:3, MethodName:update",
  "unhandled_rejection"
)]
#[case::another_order(
  "Object Not Found Matching Id:3, ParamCount:4, MethodName:update",
  "unhandled_rejection"
)]
fn a_link_scanner_is_told_apart_by_its_message(
  #[from(timed)] _timed: Timed,
  #[case] message: &str,
  #[case] kind: &str,
) {
  let words = new_words();
  let mut sent = report(&format!("{words}: {message}"));
  sent["kind"] = json!("unhandled_rejection");
  sent["location"] = json!(null);

  let reply = post_form(None, "/errors", TEXT, &sent.to_string());

  assert_eq!(reply.status, 202);
  assert_eq!(stored_report(&words)["group"]["kind"], kind);
}

#[rstest]
#[case::the_shortest("dxh7", true)]
#[case::the_longest("dxhffffffffffffffff", true)]
#[case::no_mark("7a1e5a63c0523eb1", false)]
#[case::no_number("dxh", false)]
#[case::too_long("dxh10000000000000000", false)]
#[case::not_a_number("dxhporch", false)]
fn a_build_that_is_not_a_releases_is_left_out(
  #[from(timed)] _timed: Timed,
  #[case] build: &str,
  #[case] kept: bool,
) {
  let words = new_words();
  let mut sent = report(&words);
  sent["build"] = json!(build);

  let reply = post_form(None, "/errors", TEXT, &sent.to_string());

  assert_eq!(reply.status, 202);
  let expected = if kept { json!(build) } else { json!(null) };
  assert_eq!(stored_report(&words)["build"], expected);
}

/// A clock that is off by more than a day is set to a day off. Offsets are in seconds from now.
#[rstest]
#[case::an_hour_ago(-3600, -3600)]
#[case::in_an_hour(3600, 3600)]
#[case::ten_days_ago(-10 * DAY, -DAY)]
#[case::in_ten_days(10 * DAY, DAY)]
fn a_reports_time_is_held_to_a_day_from_now(
  #[from(timed)] _timed: Timed,
  #[case] claimed: i64,
  #[case] kept: i64,
) {
  let words = new_words();
  let mut sent = report(&words);
  let before = now();
  sent["occurred_at_ms"] = json!((before + claimed) * 1000);

  let reply = post_form(None, "/errors", TEXT, &sent.to_string());

  let after = now();
  assert_eq!(reply.status, 202);
  let stored = stored_report(&words)["occurred_at"].as_f64();
  let stored = stored.expect("a time") as i64;
  let earliest = before + kept;
  // One more second for the part of a second the clock here does not show.
  let latest = after + kept + 1;
  assert!(
    (earliest..=latest).contains(&stored),
    "{stored} is not from {earliest} to {latest}"
  );
}

/// This is what keeps another site from making a report in a customer's name: such a request needs
/// no permission from the browser, and carries the customer's cookies.
#[rstest]
#[case::a_note("note")]
#[case::an_account("user_id")]
#[case::an_address("contact_email")]
#[case::a_signature("signature")]
fn a_report_with_a_field_it_may_not_have_is_not_stored(
  #[from(timed)] _timed: Timed,
  shared_customer: &Customer,
  #[case] field: &str,
) {
  let words = new_words();
  let mut sent = report(&words);
  sent[field] = json!(new_identity());

  let reply = post_form(Some(shared_customer), "/errors", TEXT, &sent.to_string());

  assert_eq!(reply.status, 400);
  assert_eq!(stored_reports(&words).len(), 0);
}

#[rstest]
#[case::as_a_form("application/x-www-form-urlencoded")]
#[case::as_a_page("text/html")]
fn a_report_of_another_type_is_not_stored(
  #[from(timed)] _timed: Timed,
  #[case] content_type: &str,
) {
  let words = new_words();

  let reply = post_form(None, "/errors", content_type, &report(&words).to_string());

  assert_eq!(reply.status, 400);
  assert_eq!(stored_reports(&words).len(), 0);
}

/// The cap on a message is not in the document, so it is only checked that a very long one is cut
/// off and not changed.
#[rstest]
#[case::at_the_cap(16384, 202, 1)]
#[case::one_byte_over(16385, 413, 0)]
fn the_whole_body_has_a_cap(
  #[from(timed)] _timed: Timed,
  #[case] length: usize,
  #[case] status: u16,
  #[case] stored: usize,
) {
  let words = new_words();
  let empty = report(&format!("{words} ")).to_string().len();
  let message = format!("{words} {}", "é".repeat(5000)) + &"e".repeat(length - empty - 10_000);

  let reply = post_form(None, "/errors", TEXT, &report(&message).to_string());

  assert_eq!(reply.status, status);
  let reports = stored_reports(&words);
  assert_eq!(reports.len(), stored);
  for one in reports {
    let kept = one["message"].as_str().expect("a message");
    assert!(message.starts_with(kept), "the message was changed");
  }
}

/// A group is counted by itself, because one without a report would not show among the reports.
#[rstest]
#[case::broken_off(|body: &str| body[..body.len() - 1].to_owned(), 400)]
#[case::with_a_name(|body: &str| body.replacen('{', r#"{"name":"Ada","#, 1), 400)]
#[case::too_long(|body: &str| format!("{body:16385}"), 413)]
fn a_refused_report_makes_no_group(
  #[from(timed)] _timed: Timed,
  #[case] spoil: fn(&str) -> String,
  #[case] status: u16,
) {
  let words = new_words();
  let body = report(&words).to_string();

  let reply = post_form(None, "/errors", TEXT, &spoil(&body));

  assert_eq!(reply.status, status);
  let groups = "SELECT count(*) FROM error_groups WHERE strpos(message, $1) > 0";
  let row = db().query_one(groups, &[&words]);
  let count: i64 = row.expect("the groups can be counted").get(0);
  assert_eq!(count, 0);
}
