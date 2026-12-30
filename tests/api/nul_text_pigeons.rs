//! An owner's change to a pigeon that holds a NUL character is a 400, and the pigeon stays as it
//! was.
//!
//! Each test has a customer of its own, because it creates a pigeon and the free plan stops at ten.

use std::iter::repeat_n;

use rstest::rstest;
use serde_json::{Value, json};
use support::db::stored_shadow;
use support::firmware::{BOARD, id_of, new_pigeon_for};
use support::http::Reply;
use support::internal::new_identity;
use support::nul::{IN_JSON, refuses, refuses_and_keeps, with};
use support::{Customer, Image, Pigeon, Timed, db, new_customer, new_pigeon, timed};

#[rstest]
#[case::in_a_value(r#"{"stop":"Elm Street␀"}"#)]
#[case::in_a_key(r#"{"st␀op":"Elm Street"}"#)]
#[case::in_a_list(r#"{"stops":["Elm Street",["Oak Street␀"]]}"#)]
#[case::in_an_inner_key(r#"{"stops":[{"first␀":"Elm Street"}]}"#)]
#[case::after_an_escaped_backslash(r#"{"stop":"\\␀"}"#)]
fn a_config_is_refused_and_never_sent(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] config: &str,
) {
  let pigeon = new_pigeon(&new_customer);
  configure(&new_customer, &pigeon, r#"{"stop":"Oak Street"}"#).expect_status(200);

  refuses_and_keeps(
    config,
    IN_JSON,
    200,
    |config| configure(&new_customer, &pigeon, config),
    || shadows(&new_customer, &pigeon),
  );
}

/// The route takes a config nested this deep, so the NUL is looked for this deep.
#[rstest]
fn a_deeply_nested_config_is_refused_and_never_sent(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let pigeon = new_pigeon(&new_customer);
  let open: String = repeat_n(r#"{"a":"#, 200).collect();
  let close = "}".repeat(200);

  refuses_and_keeps(
    &format!(r#"{open}"deep␀"{close}"#),
    IN_JSON,
    200,
    |config| configure(&new_customer, &pigeon, config),
    || pigeon.shadow(),
  );
}

/// `SIZE` and `SHA` stand for an image in the flock's catalog, built for the pigeon's board.
#[rstest]
#[case::in_the_version(r#"{"firmware":{"version":"1.0.0␀","size":SIZE,"sha256":"SHA"}}"#)]
#[case::in_the_checksum(r#"{"firmware":{"version":"1.0.0","size":SIZE,"sha256":"SHA␀"}}"#)]
#[case::in_another_key_of_the_image(
  r#"{"firmware":{"version":"1.0.0","size":SIZE,"sha256":"SHA","note":"porch␀"}}"#
)]
#[case::beside_the_image(
  r#"{"firmware":{"version":"1.0.0","size":SIZE,"sha256":"SHA"},"note":"porch␀"}"#
)]
fn an_assignment_is_refused_and_never_sent(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] config: &str,
) {
  let flock = new_customer.new_flock("Porch lights");
  let pigeon = new_pigeon_for(&new_customer, &flock, "Alder", Some(BOARD));
  let image = Image::new();
  new_customer.uploaded(&flock, &image);
  let config = config
    .replace("SIZE", &image.bytes.len().to_string())
    .replace("SHA", &image.sha256);

  refuses_and_keeps(
    &config,
    IN_JSON,
    200,
    |config| configure(&new_customer, &pigeon, config),
    || shadows(&new_customer, &pigeon),
  );
}

/// `docs/api.md`, firmware: a delete is a 409 while a pigeon of the flock targets the image.
#[rstest]
fn an_assigned_image_cannot_be_deleted(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let (flock, pigeon, image, row) = assigned(&new_customer);

  let status = new_customer.delete_image(&flock, &row).status;

  assert_eq!(status, 409);
  assert_kept(&new_customer, &flock, &pigeon, &image, &row);
}

/// The refused change names the same image, so it must not loosen the hold the first one took.
#[rstest]
fn a_refused_config_does_not_make_an_assigned_image_deletable(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let (flock, pigeon, image, row) = assigned(&new_customer);
  let config = json!({ "firmware": image.target("1.0.0"), "note": "porch␀" }).to_string();

  let refused = configure(&new_customer, &pigeon, &with(&config, IN_JSON)).status;
  let deleted = new_customer.delete_image(&flock, &row).status;

  assert_eq!(
    (refused, deleted),
    (400, 409),
    "the status of the change with a NUL, and of the delete after it"
  );
  assert_kept(&new_customer, &flock, &pigeon, &image, &row);
}

#[rstest]
#[case::name(r#""name":"Porch light␀""#)]
#[case::serial(r#""serial":"A-17␀""#)]
#[case::tags(r#""tags":"porch,north␀""#)]
#[case::board(r#""board":"porch_light/nrf9160/ns␀""#)]
fn a_new_pigeon_is_refused_and_not_listed(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] field: &str,
) {
  let flock = new_customer.new_flock("Porch lights");
  let body = format!(
    r#"{{"flock_id":"{flock}",{field},"connector":{{"Https":{{"endpoint":"","token":""}}}}}}"#
  );

  refuses_and_keeps(
    &body,
    IN_JSON,
    201,
    |body| new_customer.send_text("POST", "/flock/pigeons", Some(body)),
    || {
      let flocks = new_customer.send("GET", "/flocks", None);
      flocks.expect_status(200).json()
    },
  );
}

#[rstest]
#[case::name(r#"{"name":"Garden light␀"}"#)]
#[case::serial(r#"{"serial":"A-17␀"}"#)]
#[case::tags(r#"{"tags":"garden,north␀"}"#)]
#[case::board(r#"{"board":"garden_light/nrf9160/ns␀"}"#)]
#[case::beside_a_good_field(r#"{"name":"Garden light","serial":"A-17␀"}"#)]
fn an_edit_of_a_pigeon_is_refused_and_not_kept(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] body: &str,
) {
  let pigeon = new_pigeon(&new_customer);
  let route = format!("/pigeons/{}", pigeon.id);

  refuses_and_keeps(
    body,
    IN_JSON,
    200,
    |body| new_customer.send_text("PUT", &route, Some(body)),
    || (read(&new_customer, &route), stored_pigeon(&pigeon.id)),
  );
}

/// The pigeon sends no telemetry, so nothing is ever forwarded to the address.
#[rstest]
#[case::url(r#"{"url":"http://127.0.0.1:9/write␀","db":"porch","auth_token":"made-up"}"#)]
#[case::database(r#"{"url":"http://127.0.0.1:9/write","db":"porch␀","auth_token":"made-up"}"#)]
#[case::token(r#"{"url":"http://127.0.0.1:9/write","db":"porch","auth_token":"made-up␀"}"#)]
fn a_telemetry_endpoint_is_refused_and_not_kept(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] endpoint: &str,
) {
  let pigeon = new_pigeon(&new_customer);
  let route = format!("/pigeons/{}", pigeon.id);

  refuses_and_keeps(
    &format!(r#"{{"telemetry_endpoint":{endpoint}}}"#),
    IN_JSON,
    200,
    |body| new_customer.send_text("PUT", &format!("{route}/telemetry-endpoint"), Some(body)),
    || read(&new_customer, &route),
  );
}

#[rstest]
fn a_role_is_refused_and_not_granted(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let pigeon = new_pigeon(&new_customer);
  let route = format!("/pigeons/{}/acl", pigeon.id);
  let friend = new_identity();

  refuses_and_keeps(
    &format!(r#"{{"entity_id":"{friend}","role":"member␀"}}"#),
    IN_JSON,
    200,
    |body| new_customer.send_text("POST", &route, Some(body)),
    || read(&new_customer, &route),
  );
}

#[rstest]
fn a_key_to_read_from_many_pigeons_is_refused(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let pigeon = new_pigeon(&new_customer);

  refuses(
    &format!(r#"{{"ids":["{}"],"keys":["temp␀"]}}"#, pigeon.id),
    IN_JSON,
    200,
    |body| new_customer.send_text("POST", "/pigeons/batch/telemetry", Some(body)),
  );
}

/// No device is connected, so a command that is right is a 409.
#[rstest]
fn a_command_is_refused(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let pigeon = new_pigeon(&new_customer);
  let route = format!("/pigeons/{}/shell", pigeon.id);

  refuses(r#"{"cmd":"pigeon shadow␀"}"#, IN_JSON, 409, |body| {
    new_customer.send_text("POST", &route, Some(body))
  });
}

fn configure(customer: &Customer, pigeon: &Pigeon, config: &str) -> Reply {
  let body = format!(r#"{{"target_config":{config}}}"#);
  customer.send_text(
    "PUT",
    &format!("/pigeons/{}/shadow", pigeon.id),
    Some(&body),
  )
}

/// The shadow as the device reads it, as the owner reads it and as the owner's lists hold it.
fn shadows(customer: &Customer, pigeon: &Pigeon) -> (Value, Value, Value) {
  (
    pigeon.shadow(),
    read(customer, &format!("/pigeons/{}/shadow", pigeon.id)),
    stored_shadow(&pigeon.id),
  )
}

fn read(customer: &Customer, route: &str) -> Value {
  customer.send("GET", route, None).expect_status(200).json()
}

/// The copy of a pigeon's own fields that the owner's lists are made from.
fn stored_pigeon(pigeon: &str) -> [Option<String>; 4] {
  let row = db()
    .query_one(
      "SELECT name, serial, tags, board FROM pigeons WHERE id = $1",
      &[&pigeon],
    )
    .expect("the pigeon is stored");
  [0, 1, 2, 3].map(|column| row.get(column))
}

/// A flock, a pigeon in it, an image the pigeon is assigned and the image's catalog row.
fn assigned(customer: &Customer) -> (String, Pigeon, Image, Value) {
  let flock = customer.new_flock("Porch lights");
  let pigeon = new_pigeon_for(customer, &flock, "Alder", Some(BOARD));
  let image = Image::new();
  let row = customer.uploaded(&flock, &image);
  customer
    .configure(&pigeon, &json!({ "firmware": image.target("1.0.0") }))
    .expect_status(200);
  (flock, pigeon, image, row)
}

/// The image is still in the catalog and the device still gets its bytes.
fn assert_kept(customer: &Customer, flock: &str, pigeon: &Pigeon, image: &Image, row: &Value) {
  let catalog = customer.catalog(flock);
  let ids: Vec<_> = catalog
    .as_array()
    .into_iter()
    .flatten()
    .map(id_of)
    .collect();
  assert_eq!(ids, [id_of(row)], "the catalog");
  let (status, bytes) = pigeon.download();
  assert_eq!(status, 200, "the device's download");
  assert!(bytes == image.bytes, "the device gets other bytes");
}
