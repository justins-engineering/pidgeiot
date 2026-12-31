//! Firmware images, the catalogs they are kept in and the pigeons that take them.

use std::fs::File;
use std::io::{Read, Write};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

use crate::customer::{Customer, Pigeon};
use crate::device::token_in;
use crate::http::{Reply, download};
use crate::stack;

/// The board the images and the pigeons of these tests are for, unless a test says otherwise.
pub const BOARD: &str = "porch_light/nrf9160/ns";

/// An image's bytes and their checksum, which openssl worked out.
#[derive(Clone, Debug)]
pub struct Image {
  /// The bytes to upload.
  pub bytes: Vec<u8>,
  /// Their SHA-256 in lower-case hex.
  pub sha256: String,
}

impl Image {
  /// An image of 3,000 random bytes. A binding goes with the bytes into every flock, so no two
  /// tests may share an image.
  pub fn new() -> Self {
    Self::sized(3000)
  }

  /// An image of this many random bytes.
  pub fn sized(size: usize) -> Self {
    let mut bytes = vec![0; size];
    File::open("/dev/urandom")
      .and_then(|mut source| source.read_exact(&mut bytes))
      .expect("the system gives random bytes");
    Self::of(bytes)
  }

  /// An image of these bytes.
  pub fn of(bytes: Vec<u8>) -> Self {
    let sha256 = sha256(&bytes);
    Self { bytes, sha256 }
  }

  /// The `firmware` object an owner puts into a pigeon's config to assign this image.
  pub fn target(&self, version: &str) -> Value {
    json!({ "version": version, "size": self.bytes.len(), "sha256": self.sha256 })
  }
}

impl Default for Image {
  fn default() -> Self {
    Self::new()
  }
}

/// The SHA-256 of some bytes in lower-case hex, worked out by openssl.
pub fn sha256(bytes: &[u8]) -> String {
  let mut openssl = Command::new("openssl")
    .args(["dgst", "-sha256", "-r"])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .spawn()
    .expect("openssl runs");
  // Taken, so that it is closed at the end of the statement and openssl stops reading.
  openssl
    .stdin
    .take()
    .expect("openssl has an input")
    .write_all(bytes)
    .expect("openssl reads its input");
  let output = openssl.wait_with_output().expect("openssl ends");
  let text = String::from_utf8(output.stdout).expect("openssl writes text");
  let hex = text.split_whitespace().next().unwrap_or_default();
  assert_eq!(hex.len(), 64, "openssl gave no SHA-256");
  hex.to_owned()
}

/// Writes any text so that it can stand in a query or as one part of a path.
pub fn encoded(text: &str) -> String {
  let mut written = String::with_capacity(text.len() * 3);
  for byte in text.bytes() {
    if byte.is_ascii_alphanumeric() {
      written.push(char::from(byte));
    } else {
      written.push_str(&format!("%{byte:02X}"));
    }
  }
  written
}

impl Customer {
  /// Uploads an image to a flock with these query parameters.
  pub fn upload(&self, flock: &str, query: &[(&str, &str)], bytes: &[u8]) -> Reply {
    let query: Vec<_> = query
      .iter()
      .map(|(name, value)| format!("{name}={}", encoded(value)))
      .collect();
    let route = format!("/flocks/{flock}/firmware?{}", query.join("&"));
    self.send_bytes("POST", &route, bytes)
  }

  /// Uploads an image any pigeon may take, for the usual board, and returns its catalog row.
  pub fn uploaded(&self, flock: &str, image: &Image) -> Value {
    self
      .upload(
        flock,
        &[("version", "1.0.0"), ("board", BOARD)],
        &image.bytes,
      )
      .expect_status(200)
      .json()
  }

  /// The firmware catalog of a flock, as its owner reads it.
  pub fn catalog(&self, flock: &str) -> Value {
    self
      .send("GET", &format!("/flocks/{flock}/firmware"), None)
      .expect_status(200)
      .json()
  }

  /// Asks to delete a catalog row.
  pub fn delete_image(&self, flock: &str, row: &Value) -> Reply {
    self.send(
      "DELETE",
      &format!("/flocks/{flock}/firmware/{}", id_of(row)),
      None,
    )
  }

  /// Asks to replace a pigeon's own config.
  pub fn configure(&self, pigeon: &Pigeon, config: &Value) -> Reply {
    let body = json!({ "target_config": config });
    self.send(
      "PUT",
      &format!("/pigeons/{}/shadow", pigeon.id),
      Some(&body),
    )
  }
}

/// The id of a catalog row.
pub fn id_of(row: &Value) -> &str {
  match row["id"].as_str() {
    Some(id) if !id.is_empty() => id,
    _ => panic!("the catalog row has no id"),
  }
}

/// Registers a device with this name in a flock that exists, tagged with this board or with none.
pub fn new_pigeon_for(customer: &Customer, flock: &str, name: &str, board: Option<&str>) -> Pigeon {
  let mut body = json!({
    "flock_id": flock,
    "name": name,
    "connector": { "Https": { "endpoint": "", "token": "" } },
  });
  if let Some(board) = board {
    body["board"] = json!(board);
  }
  let reply = customer.send("POST", "/flock/pigeons", Some(&body));
  let pigeon = &reply.expect_status(201).json()["pigeon"];
  Pigeon {
    id: id_of(pigeon).to_owned(),
    token: token_in(pigeon, "Https"),
  }
}

impl Pigeon {
  /// The whole image the device downloads, as the status and the raw bytes.
  pub fn download(&self) -> (u16, Vec<u8>) {
    let address = stack::api(&format!("/device/pigeons/{}/firmware", self.id));
    download(&address, &[("Authorization", &self.bearer())])
  }

  /// The device's shadow, as the device reads it.
  pub fn shadow(&self) -> Value {
    self.send("GET", "/shadow", None).expect_status(200).json()
  }

  /// The config the device is to apply, as the device reads it.
  pub fn target(&self) -> Value {
    let shadow = self.shadow();
    let text = shadow["target_config"].as_str().expect("a config is text");
    serde_json::from_str(text).expect("a config holds JSON")
  }
}
