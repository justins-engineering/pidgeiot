//! A change to an organization, a dashboard or a saved dashboard state that holds a NUL character
//! is a 400 and changes nothing.
//!
//! Most tests have a customer of their own, because a free account may own one organization.

use rstest::rstest;
use serde_json::{Value, json};
use support::device::new_organization;
use support::nul::{IN_JSON, refuses, refuses_and_keeps};
use support::{Customer, Timed, db, new_customer, shared_customer, timed};

/// Without a tax id, so that no lookup of one is ever asked for.
#[rstest]
#[case::name(r#"{"name":"Porch Lights␀"}"#)]
#[case::business_name(r#"{"name":"Porch Lights","business_name":"Porch Lights Ltd␀"}"#)]
fn a_new_organization_is_refused_and_not_listed(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] body: &str,
) {
  refuses_and_keeps(
    body,
    IN_JSON,
    201,
    |body| new_customer.send_text("POST", "/orgs", Some(body)),
    || read(&new_customer, "/orgs"),
  );
}

#[rstest]
#[case::name("", r#"{"name":"Garden Lights␀"}"#)]
#[case::name_beside_a_good_zone("", r#"{"name":"Garden Lights␀","timezone":"America/New_York"}"#)]
#[case::business_name(
  "/business-details",
  r#"{"business_name":"Garden Lights Ltd␀","tax_id_type":"none"}"#
)]
fn an_edit_of_an_organization_is_refused_and_not_kept(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] part: &str,
  #[case] body: &str,
) {
  let (org, _) = new_organization(&new_customer);
  let route = format!("/orgs/{org}{part}");

  refuses_and_keeps(
    body,
    IN_JSON,
    200,
    |body| new_customer.send_text("PUT", &route, Some(body)),
    || read(&new_customer, &route),
  );
}

/// The free plan has no seat to invite anyone to, so the organization is granted a larger one the
/// way it is done by hand.
#[rstest]
fn an_invite_is_refused_and_not_listed(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let (org, _) = new_organization(&new_customer);
  let granted = db().execute(
    "UPDATE organizations SET comp_plan = 'builder' WHERE id = $1::text::uuid",
    &[&org],
  );
  assert_eq!(granted.expect("a plan can be granted"), 1);
  let route = format!("/orgs/{org}/invites");

  refuses_and_keeps(
    r#"{"email":"friend␀@example.com","role":"member"}"#,
    IN_JSON,
    201,
    |body| new_customer.send_text("POST", &route, Some(body)),
    || read(&new_customer, &route),
  );
}

/// No invite has this token, so without the NUL it is a 404.
#[rstest]
fn an_invite_token_is_refused(
  #[from(timed)] _timed: Timed,
  #[from(shared_customer)] customer: &Customer,
) {
  refuses(r#"{"token":"never-a-token␀"}"#, IN_JSON, 404, |body| {
    customer.send_text("POST", "/invites/accept", Some(body))
  });
}

/// The free text of a dashboard: its name, and the titles, keys, units and notes of its widgets.
#[rstest]
#[case::name(r#""name":"Depot␀","layout":{"v":1,"widgets":[]}"#)]
#[case::title(
  r#""name":"Depot","layout":{"v":1,"widgets":[
    {"id":"w1","kind":"text","size":"half","title":"Hours␀","text":"Open"}]}"#
)]
#[case::text(
  r#""name":"Depot","layout":{"v":1,"widgets":[
    {"id":"w1","kind":"text","size":"half","text":"Open␀"}]}"#
)]
#[case::key(
  r#""name":"Depot","layout":{"v":1,"widgets":[
    {"id":"w1","kind":"latest","size":"small","pigeon":"PIGEON","key":"temp␀","unit":"C"}]}"#
)]
#[case::unit(
  r#""name":"Depot","layout":{"v":1,"widgets":[
    {"id":"w1","kind":"latest","size":"small","pigeon":"PIGEON","key":"temp","unit":"C␀"}]}"#
)]
fn a_dashboard_is_refused_and_not_kept(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[values("POST", "PUT")] method: &str,
  #[case] fields: &str,
) {
  // A layout only refers to a pigeon, which need not exist.
  let fields = fields.replace("PIGEON", &"0a".repeat(32));
  let (route, revision, taken) = match method {
    "POST" => ("/dashboards".to_owned(), String::new(), 201),
    _ => {
      let made = new_customer.send("POST", "/dashboards", Some(&json!({ "name": "Garage" })));
      let made = made.expect_status(201).json();
      let id = made["id"].as_str().expect("a dashboard has an id");
      let revision = format!(r#","revision":{}"#, made["revision"]);
      (format!("/dashboards/{id}"), revision, 200)
    }
  };

  refuses_and_keeps(
    &format!("{{{fields}{revision}}}"),
    IN_JSON,
    taken,
    |body| new_customer.send_text(method, &route, Some(body)),
    || read(&new_customer, &route),
  );
}

#[rstest]
#[case::in_a_value(r#"{"graphs":["temp␀"]}"#)]
#[case::in_a_key(r#"{"graphs␀":[]}"#)]
#[case::as_the_whole_document(r#""temp␀""#)]
fn a_saved_dashboard_state_is_refused_and_not_kept(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] document: &str,
) {
  let route = "/dashboard-state/graphs.v1.porch";
  new_customer
    .send("PUT", route, Some(&json!({ "graphs": ["status"] })))
    .expect_status(200);

  refuses_and_keeps(
    document,
    IN_JSON,
    200,
    |body| new_customer.send_text("PUT", route, Some(body)),
    || read(&new_customer, route),
  );
}

fn read(customer: &Customer, route: &str) -> Value {
  customer.send("GET", route, None).expect_status(200).json()
}
