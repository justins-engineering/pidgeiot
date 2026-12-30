//! The data items a sign polls for, `GET /device/pigeons/:id/values`.
//!
//! Tests that only read share one sign. One that sets a config, deletes a sign or needs a sign never
//! seen before has a customer of its own, because the free plan stops at ten pigeons.

use rstest::{fixture, rstest};
use serde_json::{Value, json};
use support::db::unix_seconds;
use support::device::{basic, new_pigeon_in};
use support::http::send;
use support::stack::api;
use support::timing::{now, wait_until};
use support::{Customer, Pigeon, Timed, new_customer, new_pigeon, shared_customer, timed};

const JSON: &str = "application/json; charset=utf-8";
const XML: &str = "application/xml; charset=utf-8";

/// A sign with the documentation's example config, made once for the tests that only read it.
///
/// The config is written as text and out of order, because `json!` would sort it by name and an
/// answer in the order sent would then pass for a sorted one.
#[fixture]
#[once]
fn sign(shared_customer: &Customer) -> Pigeon {
  let sign = new_pigeon(shared_customer);
  let body = r#"{"target_config":{
    "item.notice": "Pay at kiosk & keep ticket",
    "item.lot.status": "FULL",
    "telemetry_interval": 300,
    "item.rate.hourly": "2.50",
    "item.lot.capacity": 500,
    "item.lot.name": "Lot B <North>"
  }}"#;
  shared_customer
    .send_text("PUT", &format!("/pigeons/{}/shadow", sign.id), Some(body))
    .expect_status(200);
  sign
}

#[rstest]
fn a_sign_reads_its_items_as_json(#[from(timed)] _timed: Timed, sign: &Pigeon) {
  let reply = sign.send("GET", "/values", None);

  assert_eq!(reply.status, 200);
  assert_eq!(reply.header("content-type"), Some(JSON));
  assert_eq!(reply.header("cache-control"), Some("no-store"));
  assert_eq!(reply.header("x-target-version"), Some("1"));
  assert_eq!(
    reply.json(),
    json!({
      "lot.capacity": "500",
      "lot.name": "Lot B <North>",
      "lot.status": "FULL",
      "notice": "Pay at kiosk & keep ticket",
      "rate.hourly": "2.50",
    })
  );
  // Read from the text, because parsed JSON has lost its order.
  let names = [
    "lot.capacity",
    "lot.name",
    "lot.status",
    "notice",
    "rate.hourly",
  ];
  let places = names.map(|name| reply.text.find(&format!("\"{name}\"")));
  assert!(places.is_sorted(), "the items are not sorted by name");
}

#[rstest]
fn a_sign_reads_its_items_as_xml(#[from(timed)] _timed: Timed, sign: &Pigeon) {
  let reply = sign.send("GET", "/values?format=xml", None);

  assert_eq!(reply.status, 200);
  assert_eq!(reply.header("content-type"), Some(XML));
  assert_eq!(reply.header("cache-control"), Some("no-store"));
  assert_eq!(reply.header("x-target-version"), Some("1"));
  let lines: Vec<_> = reply.text.lines().map(str::trim).collect();
  assert_eq!(
    lines,
    [
      r#"<?xml version="1.0" encoding="UTF-8"?>"#,
      "<DataItems>",
      r#"<DataItem name="lot.capacity">500</DataItem>"#,
      r#"<DataItem name="lot.name">Lot B &lt;North&gt;</DataItem>"#,
      r#"<DataItem name="lot.status">FULL</DataItem>"#,
      r#"<DataItem name="notice">Pay at kiosk &amp; keep ticket</DataItem>"#,
      r#"<DataItem name="rate.hourly">2.50</DataItem>"#,
      "</DataItems>",
    ]
  );
}

#[rstest]
fn only_text_numbers_and_yes_or_no_are_served(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let sign = new_pigeon(&new_customer);
  // Written as text, because the number 2.50 loses its last digit once it is parsed.
  let body = r#"{"target_config":{
    "item.text": " as it is ",
    "item.empty": "",
    "item.whole": 500,
    "item.price": 2.50,
    "item.below": -3,
    "item.open": true,
    "item.shut": false,
    "item.item.twice": "one prefix is taken off",
    "item.object": {"a": 1},
    "item.list": [1, 2],
    "item.removed": null,
    "item.": "no name",
    "item": "no dot",
    "items.lot": "another word",
    "telemetry_interval": 300
  }}"#;
  new_customer
    .send_text("PUT", &format!("/pigeons/{}/shadow", sign.id), Some(body))
    .expect_status(200);

  let reply = sign.send("GET", "/values", None);

  assert_eq!(reply.status, 200);
  assert_eq!(
    reply.json(),
    json!({
      "text": " as it is ",
      "empty": "",
      "whole": "500",
      "price": "2.5",
      "below": "-3",
      "open": "true",
      "shut": "false",
      "item.twice": "one prefix is taken off",
    })
  );
}

#[rstest]
fn what_xml_cannot_carry_is_escaped_or_dropped(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let sign = new_pigeon(&new_customer);
  let config = json!({ "item.<\"R&D's\">": "<a href=\"x\">'&amp;'\t\r\n\u{1}\u{1f}é</a>" });
  set_config(&new_customer, &sign, &config);

  let reply = sign.send("GET", "/values?format=xml", None);

  assert_eq!(reply.status, 200);
  let name = "&lt;&quot;R&amp;D&apos;s&quot;&gt;";
  let value = "&lt;a href=&quot;x&quot;&gt;&apos;&amp;amp;&apos;&#9;&#13;&#10;é&lt;/a&gt;";
  let item = format!("<DataItem name=\"{name}\">{value}</DataItem>");
  assert!(
    reply.text.contains(&item),
    "{item} is not in:\n{}",
    reply.text
  );
}

#[rstest]
fn a_sign_with_no_items_reads_an_empty_document(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let sign = new_pigeon(&new_customer);

  let json = sign.send("GET", "/values", None);
  let xml = sign.send("GET", "/values?format=xml", None);

  assert_eq!((json.status, xml.status), (200, 200));
  assert_eq!(json.json(), json!({}));
  assert!(xml.text.contains("<DataItems"), "it has the root element");
  assert!(!xml.text.contains("<DataItem "), "it has no item");
}

#[rstest]
#[case::json_unless_asked("", JSON)]
#[case::json("?format=json", JSON)]
#[case::xml("?format=xml", XML)]
#[case::the_signs_own_parameters("?serial=42&format=xml&mac=00%3A11", XML)]
#[case::only_the_signs_own_parameters("?serial=42", JSON)]
#[case::the_first_of_two("?format=xml&format=json", XML)]
#[case::a_bad_second("?format=json&format=yaml", JSON)]
fn a_sign_chooses_its_format(
  #[from(timed)] _timed: Timed,
  sign: &Pigeon,
  #[case] query: &str,
  #[case] content_type: &str,
) {
  let reply = sign.send("GET", &format!("/values{query}"), None);

  assert_eq!(reply.status, 200);
  assert_eq!(reply.header("content-type"), Some(content_type));
}

#[rstest]
#[case::another_format("?format=yaml")]
#[case::capitals("?format=XML")]
#[case::empty("?format=")]
#[case::a_bad_first("?format=yaml&format=json")]
fn an_unknown_format_is_refused(#[from(timed)] _timed: Timed, sign: &Pigeon, #[case] query: &str) {
  let reply = sign.send("GET", &format!("/values{query}"), None);

  assert_eq!(reply.status, 400);
}

#[rstest]
fn a_malformed_pigeon_id_is_a_bad_request(
  #[from(timed)] _timed: Timed,
  #[values("porch-light", "0123abcd")] id: &str,
) {
  let address = api(&format!("/device/pigeons/{id}/values"));

  let headers = [("Authorization", "Bearer never-a-token")];
  let reply = send("GET", &address, &headers, None);

  assert_eq!(reply.status, 400);
}

/// A sign's settings may offer a user and a password where they offer no header.
#[rstest]
fn a_sign_signs_in_with_its_token_as_a_password(
  #[from(timed)] _timed: Timed,
  sign: &Pigeon,
  #[values("", "sign", "any user, écrit")] user: &str,
) {
  let authorization = basic(user, &sign.token);

  let headers = [("Authorization", authorization.as_str())];
  let reply = sign.send_as(&headers, "GET", "/values", None);

  assert_eq!(reply.status, 200);
  assert_eq!(reply.json()["lot.status"], json!("FULL"));
}

#[rstest]
#[case::nothing(None)]
#[case::an_empty_token(Some("Bearer ".into()))]
#[case::a_made_up_token(Some("Bearer never-a-token".into()))]
#[case::another_scheme(Some("Digest never-a-token".into()))]
#[case::a_made_up_password(Some(basic("sign", "never-a-token")))]
#[case::an_empty_password(Some(basic("sign", "")))]
#[case::a_password_not_in_base64(Some("Basic !!!".into()))]
fn a_sign_without_its_token_is_refused(
  #[from(timed)] _timed: Timed,
  sign: &Pigeon,
  #[case] authorization: Option<String>,
) {
  let headers: Vec<_> = authorization
    .iter()
    .map(|value| ("Authorization", value.as_str()))
    .collect();
  let reply = sign.send_as(&headers, "GET", "/values", None);

  assert_eq!(reply.status, 401);
}

/// A token is good only as the password: a user name can end up in a log.
#[rstest]
fn a_token_in_the_wrong_place_is_refused(#[from(timed)] _timed: Timed, sign: &Pigeon) {
  let authorization = basic(&sign.token, "");

  let headers = [("Authorization", authorization.as_str())];
  let reply = sign.send_as(&headers, "GET", "/values", None);

  assert_eq!(reply.status, 401);
}

#[rstest]
fn another_signs_token_and_a_deleted_signs_are_refused(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let sign = new_pigeon(&new_customer);
  let neighbour = new_pigeon(&new_customer);
  let poll = |token: &str| {
    [format!("Bearer {token}"), basic("sign", token)].map(|authorization| {
      let headers = [("Authorization", authorization.as_str())];
      sign.send_as(&headers, "GET", "/values", None).status
    })
  };

  assert_eq!(poll(&neighbour.token), [401, 401], "another sign's token");
  assert_eq!(poll(&sign.token), [200, 200], "its own token");
  new_customer
    .send("DELETE", &format!("/pigeons/{}", sign.id), None)
    .expect_status(200);
  assert_eq!(poll(&sign.token), [401, 401], "its own, once it is deleted");
}

/// A poll shows the sign is there. It does not show that the sign applied anything.
#[rstest]
fn a_poll_is_contact_but_no_confirmation(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let sign = new_pigeon(&new_customer);
  set_config(&new_customer, &sign, &json!({ "item.status": "FULL" }));
  let last_seen = || {
    let sign = new_customer.send("GET", &format!("/pigeons/{}", sign.id), None);
    let sign = sign.expect_status(200).json();
    sign["last_seen_at"].as_str().map(unix_seconds)
  };
  let refused = sign.send_with_token(Some("never-a-token"), "GET", "/values", None);
  assert_eq!(refused.status, 401);
  assert_eq!(last_seen(), None, "after a poll with a wrong token");

  let before = now();
  sign.send("GET", "/values", None).expect_status(200);

  let seen = last_seen().expect("the sign was seen");
  assert!(
    (before..=now()).contains(&seen),
    "last seen at {seen}, not when it polled"
  );
  let shadow = new_customer.send("GET", &format!("/pigeons/{}/shadow", sign.id), None);
  let shadow = shadow.expect_status(200).json();
  assert_eq!(shadow["target_version"], json!(1));
  assert_eq!(shadow["current_version"], json!(0));
  assert_eq!(shadow["current_config"], json!("{}"));
}

#[rstest]
fn a_sign_overrides_one_item_and_keeps_its_flocks_others(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let flock = new_customer.new_flock("Car park");
  let sign = new_pigeon_in(&new_customer, &flock, "Https");
  set_config(&new_customer, &sign, &json!({ "item.status": "FULL" }));

  let layer = json!({ "item.status": "OPEN", "item.notice": "Pay at kiosk" });
  let body = json!({ "target_config": layer, "config_version": 0 });
  new_customer
    .send("PUT", &format!("/flocks/{flock}/config"), Some(&body))
    .expect_status(200);

  // A flock's config reaches its pigeons through a queue, after the answer.
  let values = || sign.send("GET", "/values", None).expect_status(200).json();
  wait_until("the sign has its flock's notice", || {
    values()["notice"] != Value::Null
  });
  assert_eq!(
    values(),
    json!({ "status": "FULL", "notice": "Pay at kiosk" })
  );
}

fn set_config(owner: &Customer, sign: &Pigeon, config: &Value) {
  owner
    .send(
      "PUT",
      &format!("/pigeons/{}/shadow", sign.id),
      Some(&json!({ "target_config": config })),
    )
    .expect_status(200);
}
