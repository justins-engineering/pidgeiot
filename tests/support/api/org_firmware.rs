//! The firmware catalog an organization's flocks share, and what is stored of it.

use serde_json::{Value, json};

use crate::customer::{Customer, Pigeon};
use crate::db::db;
use crate::firmware::{BOARD, Image, id_of};
use crate::http::Reply;

/// Asks to mark an image of a flock's catalog released, or to withdraw it.
pub fn release(customer: &Customer, flock: &str, row: &Value, released: bool) -> Reply {
  let route = format!("/flocks/{flock}/firmware/{}/release", id_of(row));
  customer.send("PUT", &route, Some(&json!({ "released": released })))
}

/// Asks to bind an image of a flock's catalog to one pigeon.
pub fn bind(customer: &Customer, flock: &str, row: &Value, pigeon: &Pigeon) -> Reply {
  let route = format!("/flocks/{flock}/firmware/{}/binding", id_of(row));
  customer.send("PUT", &route, Some(&json!({ "pigeon_id": pigeon.id })))
}

/// Uploads an image built for one pigeon of the flock, for the usual board, and returns its row.
pub fn uploaded_for(customer: &Customer, flock: &str, image: &Image, pigeon: &Pigeon) -> Value {
  let query = [
    ("version", "1.0.0"),
    ("board", BOARD),
    ("bound_pigeon_id", &pigeon.id),
  ];
  let reply = customer.upload(flock, &query, &image.bytes);
  reply.expect_status(200).json()
}

/// The images a pigeon may take, as its page lists them.
pub fn images_of(customer: &Customer, pigeon: &Pigeon) -> Value {
  customer.read(&pigeon.route("/firmware"))
}

/// The row of an image in a list of images, found by its checksum, if the list holds it. Never
/// two: a catalog holds the same bytes once.
pub fn row_of(images: &Value, image: &Image) -> Option<Value> {
  let images = images.as_array().expect("the images are a list");
  let mut rows = images.iter().filter(|row| row["sha256"] == image.sha256);
  let row = rows.next().cloned();
  assert!(rows.next().is_none(), "a catalog holds the same bytes once");
  row
}

/// Asks for a pigeon's own config to be this image and nothing else.
pub fn assign(customer: &Customer, pigeon: &Pigeon, image: &Image) -> Reply {
  customer.configure(pigeon, &json!({ "firmware": image.target("1.0.0") }))
}

/// Stops the test unless the device downloads exactly the bytes of this image.
#[track_caller]
pub fn assert_downloads(pigeon: &Pigeon, image: &Image) {
  let (status, bytes) = pigeon.download();
  assert_eq!(status, 200, "the status of the download");
  assert!(bytes == image.bytes, "the device got other bytes");
}

/// The organization stored as the maker of a pigeon, if there is one. No route shows it.
pub fn maker_of(pigeon: &Pigeon) -> Option<String> {
  let row = db().query_one(
    "SELECT maker_org_id::text FROM pigeons WHERE id = $1",
    &[&pigeon.id],
  );
  row.expect("the pigeon is stored").get(0)
}

/// The images stored in the catalog of an organization or of a personal flock, by checksum. It is
/// there to be read when no flock is left that a route could name.
pub fn stored_images(holder: &str) -> Vec<Value> {
  let rows = db()
    .query(
      "SELECT jsonb_build_object(
         'id', id, 'flock_id', flock_id, 'org_id', org_id, 'version', version, 'size', size,
         'sha256', sha256, 'board', board, 'bound_pigeon_id', bound_pigeon_id,
         'released', released
       )::text
       FROM flock_firmware WHERE $1::text::uuid IN (flock_id, org_id) ORDER BY sha256",
      &[&holder],
    )
    .expect("the images can be read");
  let rows = rows.iter().map(|row| serde_json::from_str(row.get(0)));
  rows.map(|row| row.expect("Postgres writes JSON")).collect()
}
