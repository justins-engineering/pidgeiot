//! An owner's change to a flock, its images or its alerts that holds a NUL character is a 400 and
//! changes nothing, and so is a read that asks for a name with one.

use rstest::rstest;
use serde_json::Value;
use support::http::Reply;
use support::nul::{IN_JSON, IN_QUERY, refuses, refuses_and_keeps};
use support::{Customer, Image, Timed, new_customer, new_pigeon, shared_customer, timed};

#[rstest]
fn a_new_flock_is_refused_and_not_listed(#[from(timed)] _timed: Timed, new_customer: Customer) {
  refuses_and_keeps(
    r#"{"name":"Porch lights␀"}"#,
    IN_JSON,
    201,
    |body| new_customer.send_text("POST", "/flocks", Some(body)),
    || read(&new_customer, "/flocks"),
  );
}

#[rstest]
#[case::in_a_value(r#"{"target_config":{"stop":"Elm Street␀"},"config_version":0}"#)]
#[case::in_a_key(r#"{"target_config":{"st␀op":"Elm Street"},"config_version":0}"#)]
#[case::in_an_inner_key(r#"{"target_config":{"stops":[{"first␀":1}]},"config_version":0}"#)]
#[case::in_a_key_to_adopt(
  r#"{"target_config":{"st␀op":"Elm Street"},"adopt":["st␀op"],"config_version":0}"#
)]
fn a_flocks_config_is_refused_and_not_kept(
  #[from(timed)] _timed: Timed,
  #[from(shared_customer)] customer: &Customer,
  #[case] body: &str,
) {
  let route = format!("/flocks/{}/config", customer.new_flock("Porch lights"));

  refuses_and_keeps(
    body,
    IN_JSON,
    200,
    |body| customer.send_text("PUT", &route, Some(body)),
    || read(customer, &route),
  );
}

#[rstest]
#[case::version("version=1.0.0␀&board=porch_light")]
#[case::board("version=1.0.0&board=porch␀_light")]
#[case::pigeon_it_is_for("version=1.0.0&board=porch_light&bound_pigeon_id=PIGEON␀")]
fn an_upload_is_refused_and_not_in_the_catalog(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] query: &str,
) {
  let pigeon = new_pigeon(&new_customer);
  let route = firmware_route(&new_customer, &pigeon.id);
  let image = Image::new();

  refuses_and_keeps(
    &query.replace("PIGEON", &pigeon.id),
    IN_QUERY,
    200,
    |query| new_customer.send_bytes("POST", &format!("{route}?{query}"), &image.bytes),
    || read(&new_customer, &route),
  );
}

#[rstest]
fn a_binding_is_refused_and_the_image_stays_unbound(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let pigeon = new_pigeon(&new_customer);
  let route = firmware_route(&new_customer, &pigeon.id);
  let upload = format!("{route}?version=1.0.0&board=porch_light");
  let row = new_customer.send_bytes("POST", &upload, &Image::new().bytes);
  let row = row.expect_status(200).json();
  let id = row["id"].as_str().expect("a catalog row has an id");

  refuses_and_keeps(
    &format!(r#"{{"pigeon_id":"{}␀"}}"#, pigeon.id),
    IN_JSON,
    200,
    |body| new_customer.send_text("PUT", &format!("{route}/{id}/binding"), Some(body)),
    || read(&new_customer, &route),
  );
}

/// The free plan has one alert, so each test has a customer of its own.
#[rstest]
#[case::name(
  r#""name":"Too hot␀","condition":{"Threshold":{"key":"temp","comparator":"Gt","value":30.0}}"#
)]
#[case::notes(
  r#""name":"Too hot","notes":"Check the vent.␀",
    "condition":{"Threshold":{"key":"temp","comparator":"Gt","value":30.0}}"#
)]
#[case::key_of_a_threshold(
  r#""name":"Too hot","condition":{"Threshold":{"key":"temp␀","comparator":"Gt","value":30.0}}"#
)]
#[case::key_of_a_rate(
  r#""name":"Too hot","condition":{"RateOfChange":{"key":"temp␀","max_delta":5.0}}"#
)]
fn a_new_alert_is_refused_and_not_listed(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[values("pigeons", "flocks")] owner: &str,
  #[case] fields: &str,
) {
  let id = match owner {
    "pigeons" => new_pigeon(&new_customer).id,
    _ => new_customer.new_flock("Porch lights"),
  };
  let route = format!("/{owner}/{id}/alerts");

  refuses_and_keeps(
    &format!(r#"{{{fields},"channel":{{"Email":{{"to":[]}}}}}}"#),
    IN_JSON,
    201,
    |body| new_customer.send_text("POST", &route, Some(body)),
    || read(&new_customer, &route),
  );
}

#[rstest]
#[case::name(r#"{"name":"Too cold␀"}"#)]
#[case::notes(r#"{"notes":"Check the heater.␀"}"#)]
#[case::key(r#"{"condition":{"Threshold":{"key":"heat␀","comparator":"Lt","value":5.0}}}"#)]
fn an_edit_of_an_alert_is_refused_and_not_kept(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] body: &str,
) {
  let route = format!("/flocks/{}/alerts", new_customer.new_flock("Porch lights"));
  let alert = r#"{"name":"Too hot","channel":{"Email":{"to":[]}},
    "condition":{"Threshold":{"key":"temp","comparator":"Gt","value":30.0}}}"#;
  let alert = new_customer.send_text("POST", &route, Some(alert));
  let alert = alert.expect_status(201).json();
  let id = alert["id"].as_str().expect("an alert has an id");

  refuses_and_keeps(
    body,
    IN_JSON,
    200,
    |body| new_customer.send_text("PUT", &format!("/alerts/{id}"), Some(body)),
    || read(&new_customer, &route),
  );
}

#[rstest]
#[case::alone("keys=layout␀")]
#[case::among_others("keys=layout,stop␀")]
fn a_config_key_to_list_is_refused(
  #[from(timed)] _timed: Timed,
  #[from(shared_customer)] customer: &Customer,
  #[case] query: &str,
) {
  let flock = customer.new_flock("Porch lights");

  refuses(query, IN_QUERY, 200, |query| {
    let route = format!("/flocks/{flock}/shadow/versions?{query}");
    customer.send("GET", &route, None)
  });
}

/// Only what a request with a NUL is answered is looked at, never the history itself.
#[rstest]
#[case::one_key("key=temp␀")]
#[case::a_list_of_one("keys=temp␀")]
#[case::among_others("keys=status,temp␀")]
#[case::for_raw_readings("key=temp␀&raw=true")]
fn a_telemetry_key_to_look_up_is_refused(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[values("pigeons", "flocks")] owner: &str,
  #[case] query: &str,
) {
  let id = match owner {
    "pigeons" => new_pigeon(&new_customer).id,
    _ => new_customer.new_flock("Porch lights"),
  };

  refuses(query, IN_QUERY, 200, |query| -> Reply {
    let route = format!("/{owner}/{id}/telemetry/history?{query}");
    new_customer.send("GET", &route, None)
  });
}

/// The firmware routes of the flock this pigeon is in.
fn firmware_route(customer: &Customer, pigeon: &str) -> String {
  let pigeon = read(customer, &format!("/pigeons/{pigeon}"));
  let flock = pigeon["flock_id"].as_str().expect("a pigeon has a flock");
  format!("/flocks/{flock}/firmware")
}

fn read(customer: &Customer, route: &str) -> Value {
  customer.send("GET", route, None).expect_status(200).json()
}
