//! Uploading firmware images of up to 100 MB, `POST /flocks/:flock_id/firmware`, and the devices
//! that download them.

use rstest::rstest;
use serde_json::{Value, json};
use support::db::db;
use support::firmware::{BOARD, id_of, new_pigeon_for};
use support::flocks::{Team, shared_team};
use support::http::Reply;
use support::{Customer, Image, Pigeon, Timed, shared_customer, timed};

/// An embedded Linux update of a few MB, more than fits into 2 MiB.
const A_FEW_MB: usize = 5_000_000;
const LARGEST: usize = 100_000_000;

#[rstest]
#[case::a_few_mb(A_FEW_MB)]
#[case::the_largest(LARGEST)]
fn an_uploaded_image_reaches_the_device_byte_for_byte(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] size: usize,
) {
  let flock = team.owner.new_flock("Porch lights");
  let pigeon = porch_light(&team.owner, &flock);
  let image = Image::sized(size);

  let reply = upload(&team.owner, &flock, &image, "1.0.0");

  assert_eq!(reply.status, 200, "the upload of {size} bytes");
  let row = reply.json();
  assert_eq!(row["size"], size);
  assert_eq!(row["sha256"], image.sha256);
  assert_eq!(team.owner.catalog(&flock), json!([row]));
  assign(&team.owner, &pigeon, &image);
  assert_downloads(&pigeon, &image);
}

#[rstest]
fn an_image_one_byte_over_100_mb_is_refused(
  #[from(timed)] _timed: Timed,
  #[from(shared_customer)] customer: &Customer,
) {
  let (flock, before) = flock_with_an_image(customer);
  let image = Image::sized(LARGEST + 1);

  let reply = upload(customer, &flock, &image, "2.0.0");

  assert_eq!(reply.status, 413);
  assert_eq!(customer.catalog(&flock), before);
}

/// `curl -T -` sends an image this way. It is small, so that only the missing length is at fault.
#[rstest]
fn an_image_sent_without_its_length_is_refused(
  #[from(timed)] _timed: Timed,
  #[from(shared_customer)] customer: &Customer,
) {
  let (flock, before) = flock_with_an_image(customer);
  let image = Image::new();

  let chunked = [("Transfer-Encoding", "chunked")];
  let mut request = customer.start(&chunked, "POST", &upload_route(&flock));
  request.write(format!("{:x}\r\n", image.bytes.len()).as_bytes());
  request.write(&image.bytes);
  request.write(b"\r\n0\r\n\r\n");

  assert_eq!(request.status(), 411);
  assert_eq!(customer.catalog(&flock), before);
}

#[rstest]
fn an_empty_image_is_refused(
  #[from(timed)] _timed: Timed,
  #[from(shared_customer)] customer: &Customer,
) {
  let (flock, before) = flock_with_an_image(customer);

  let empty = [("Content-Length", "0")];
  let request = customer.start(&empty, "POST", &upload_route(&flock));

  assert_eq!(request.status(), 400);
  assert_eq!(customer.catalog(&flock), before);
}

#[rstest]
fn an_upload_that_breaks_off_leaves_nothing_and_can_be_sent_again(
  #[from(timed)] _timed: Timed,
  #[from(shared_customer)] customer: &Customer,
) {
  let (flock, before) = flock_with_an_image(customer);
  let image = Image::sized(A_FEW_MB);

  let length = image.bytes.len().to_string();
  let declared = [("Content-Length", length.as_str())];
  let mut request = customer.start(&declared, "POST", &upload_route(&flock));
  request.write(&image.bytes[..A_FEW_MB / 2]);
  drop(request);
  assert_eq!(customer.catalog(&flock), before);

  let reply = upload(customer, &flock, &image, "2.0.0");

  assert_eq!(reply.status, 200, "the same image, sent again");
  let row = reply.json();
  assert_eq!(row["size"], A_FEW_MB);
  assert_eq!(row["sha256"], image.sha256);
  // A row of the half that arrived would stand here too.
  assert_eq!(customer.catalog(&flock), json!([row, before[0]]));
}

#[rstest]
fn an_image_bound_after_its_upload_reaches_its_pigeon_and_no_other(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.owner.new_flock("Porch lights");
  let pigeon = porch_light(&team.owner, &flock);
  let neighbour = porch_light(&team.owner, &flock);
  let image = Image::sized(A_FEW_MB);
  let reply = upload(&team.owner, &flock, &image, "1.0.0");
  assert_eq!(reply.status, 200, "the upload");
  let row = reply.json();

  let route = format!("/flocks/{flock}/firmware/{}/binding", id_of(&row));
  let body = json!({ "pigeon_id": pigeon.id });
  let reply = team.owner.send("PUT", &route, Some(&body));

  assert_eq!(reply.status, 200, "the binding");
  assert_eq!(reply.json()["bound_pigeon_id"], pigeon.id.as_str());
  assign(&team.owner, &pigeon, &image);
  assert_downloads(&pigeon, &image);
  assert_cannot_have(&team.owner, &neighbour, &image);
}

#[rstest]
fn an_image_uploaded_for_one_pigeon_reaches_it_and_no_other(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.owner.new_flock("Porch lights");
  let pigeon = porch_light(&team.owner, &flock);
  let neighbour = porch_light(&team.owner, &flock);
  let image = Image::sized(A_FEW_MB);

  let query = [
    ("version", "1.0.0"),
    ("board", BOARD),
    ("bound_pigeon_id", &pigeon.id),
  ];
  let reply = team.owner.upload(&flock, &query, &image.bytes);

  assert_eq!(reply.status, 200);
  assert_eq!(reply.json()["bound_pigeon_id"], pigeon.id.as_str());
  assign(&team.owner, &pigeon, &image);
  assert_downloads(&pigeon, &image);
  assert_cannot_have(&team.owner, &neighbour, &image);
}

/// The neighbour took the image while it was anyone's, so only the binding stands in its way.
#[rstest]
fn an_image_bound_to_one_pigeon_is_not_served_to_another_that_has_it_assigned(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = porch_light(&team.owner, &flock);
  let neighbour = porch_light(&team.owner, &flock);
  let image = Image::sized(A_FEW_MB);
  let reply = upload(&team.owner, &flock, &image, "1.0.0");
  assert_eq!(reply.status, 200, "the upload");
  let row = reply.json();
  assign(&team.owner, &neighbour, &image);
  assert_downloads(&neighbour, &image);

  forget_assignment(&neighbour);
  let route = format!("/flocks/{flock}/firmware/{}/binding", id_of(&row));
  let body = json!({ "pigeon_id": pigeon.id });
  let reply = team.owner.send("PUT", &route, Some(&body));

  assert_eq!(reply.status, 200, "the binding");
  assert_eq!(neighbour.download().0, 404);
}

#[rstest]
fn an_image_uploaded_again_keeps_one_row_with_the_later_version(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.owner.new_flock("Porch lights");
  let pigeon = porch_light(&team.owner, &flock);
  let image = Image::sized(A_FEW_MB);
  let reply = upload(&team.owner, &flock, &image, "1.0.0");
  assert_eq!(reply.status, 200, "the first upload");
  let first = reply.json();
  assign(&team.owner, &pigeon, &image);

  let reply = upload(&team.owner, &flock, &image, "2.0.0");

  assert_eq!(reply.status, 200, "the second upload");
  let catalog = team.owner.catalog(&flock);
  assert_eq!(catalog.as_array().map(Vec::len), Some(1));
  assert_eq!(catalog[0]["id"], first["id"]);
  assert_eq!(catalog[0]["version"], "2.0.0");
  assert_eq!(catalog[0]["size"], A_FEW_MB);
  assert_eq!(catalog[0]["sha256"], image.sha256);
  assert_downloads(&pigeon, &image);
}

fn upload(customer: &Customer, flock: &str, image: &Image, version: &str) -> Reply {
  let query = [("version", version), ("board", BOARD)];
  customer.upload(flock, &query, &image.bytes)
}

/// The route of an upload written by hand. Nothing in its query needs encoding.
fn upload_route(flock: &str) -> String {
  format!("/flocks/{flock}/firmware?version=2.0.0&board=porch_light")
}

/// A flock and its catalog of one small image, which a refused upload has to leave alone.
fn flock_with_an_image(customer: &Customer) -> (String, Value) {
  let flock = customer.new_flock("Porch lights");
  let row = customer.uploaded(&flock, &Image::new());
  let catalog = customer.catalog(&flock);
  assert_eq!(catalog, json!([row]));
  (flock, catalog)
}

fn porch_light(owner: &Customer, flock: &str) -> Pigeon {
  new_pigeon_for(owner, flock, "Porch light", Some(BOARD))
}

fn assign(owner: &Customer, pigeon: &Pigeon, image: &Image) {
  let config = json!({ "firmware": image.target("1.0.0") });
  owner.configure(pigeon, &config).expect_status(200);
}

/// Empties the stored copy of a pigeon's config, as a write that never reached Postgres leaves it.
/// A binding is refused while that copy names the image for another pigeon.
fn forget_assignment(pigeon: &Pigeon) {
  let written = db().execute(
    "UPDATE pigeon_shadow SET target_config = '{}' WHERE id = $1",
    &[&pigeon.id],
  );
  assert_eq!(written.expect("the config can be written"), 1);
}

/// Compared without `assert_eq`, which would print both images.
#[track_caller]
fn assert_downloads(pigeon: &Pigeon, image: &Image) {
  let (status, bytes) = pigeon.download();
  assert_eq!(status, 200, "the download");
  assert_eq!(bytes.len(), image.bytes.len());
  assert!(bytes == image.bytes, "the device got other bytes");
}

#[track_caller]
fn assert_cannot_have(owner: &Customer, pigeon: &Pigeon, image: &Image) {
  let config = json!({ "firmware": image.target("1.0.0") });
  assert_eq!(owner.configure(pigeon, &config).status, 409);
  assert_eq!(pigeon.download().0, 404);
}
