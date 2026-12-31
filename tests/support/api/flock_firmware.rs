//! Flocks that hand out firmware, and the pigeons that take it or skip it.

use serde_json::{Value, json};

use crate::customer::{Customer, Pigeon};
use crate::firmware::Image;
use crate::flocks::inside;
use crate::http::Reply;
use crate::timing::wait_until;

/// A board the usual board's images are not for.
pub const OTHER_BOARD: &str = "garden_light/esp32c6";

/// Uploads version 1.0.0 of an image any pigeon on this board may take, and returns its catalog
/// row.
pub fn uploaded_on(customer: &Customer, flock: &str, image: &Image, board: &str) -> Value {
  let query = [("version", "1.0.0"), ("board", board)];
  let reply = customer.upload(flock, &query, &image.bytes);
  reply.expect_status(200).json()
}

/// Asks to tag a pigeon with a board, and to change nothing else of it.
pub fn tag(customer: &Customer, pigeon: &Pigeon, board: &str) -> Reply {
  customer.send("PUT", &pigeon.route(""), Some(&json!({ "board": board })))
}

/// Asks to move a pigeon into another flock.
pub fn move_to(customer: &Customer, pigeon: &Pigeon, flock: &str) -> Reply {
  let body = json!({ "flock_id": flock });
  customer.send("PUT", &pigeon.route("/flock"), Some(&body))
}

/// Waits until a pigeon has taken this version of its flock's config, with its image or without.
pub fn takes(owner: &Customer, pigeon: &Pigeon, version: i64) {
  wait_until("the pigeon took its flock's config", || {
    owner.shadow_of(pigeon)["flock_version"] == version
  });
}

/// The version of the config the device is to apply, as the device reads it.
pub fn target_version(pigeon: &Pigeon) -> i64 {
  let version = &pigeon.shadow()["target_version"];
  version.as_i64().expect("a version is a number")
}

/// Stops the test unless a pigeon without a config of its own has this version of its flock's
/// config less the image, which leaves these settings, and its owner is told so.
#[track_caller]
pub fn assert_skipped(owner: &Customer, pigeon: &Pigeon, version: i64, settings: &Value) {
  assert_eq!(&pigeon.target(), settings, "what the device reads");
  assert_eq!(pigeon.download().0, 404, "the status of the download");
  let shadow = owner.shadow_of(pigeon);
  assert_eq!(&inside(&shadow["flock_config"]), settings);
  assert_eq!(shadow["flock_version"], version);
  // The document gives no wording for it.
  let told = shadow["flock_apply_error"].as_str().unwrap_or_default();
  assert!(!told.is_empty(), "the owner is not told");
}
