// Dovecote's firmware routes (docs/api.md's "Firmware" section). Firmware
// images are catalogued per-flock, not per-pigeon (see capsules::FirmwareImage's
// doc comment), and a pigeon's page reads only the images that pigeon may take
// (`list_for_pigeon`) and may bind one of them to itself (`bind`) -- assigning one
// is a separate concern handled through the existing `api::pigeons::update_shadow`,
// not here.
use crate::api::orgs::{error_text, parse, to_body};
use crate::api::{fetch_bytes_any_status, fetch_json, fetch_json_any_status};
use capsules::{FirmwareBindingRequest, FirmwareImage};
use uuid::Uuid;
use wasm_bindgen_futures::JsFuture;

/// The upload route's path from already-encoded query values, so the
/// assembly is testable on the host (`encodeURIComponent` is a browser call).
fn upload_path(
  flock_id: Uuid,
  version: &str,
  board: &str,
  bound_pigeon_id: Option<&str>,
) -> String {
  let flock_id = flock_id.to_string();
  let bound_len = bound_pigeon_id.map_or(0, |id| 17 + id.len());
  let mut path =
    String::with_capacity(33 + flock_id.len() + version.len() + board.len() + bound_len);
  path.push_str("/flocks/");
  path.push_str(&flock_id);
  path.push_str("/firmware?version=");
  path.push_str(version);
  path.push_str("&board=");
  path.push_str(board);
  if let Some(id) = bound_pigeon_id {
    path.push_str("&bound_pigeon_id=");
    path.push_str(id);
  }
  path
}

/// `POST /flocks/:flock_id/firmware?version=<version>&board=<board>[&bound_pigeon_id=<id>]`
/// -- the request body **is** the image, not JSON. `file` is the picked `File`
/// itself: the browser reads it from disk as it sends, so the image never
/// enters wasm memory, and its size goes out as the `Content-Length` the route
/// requires. `size`/`sha256` in the response are always computed server-side
/// from the uploaded bytes; the caller should compare its own client-side
/// `helpers::sha256_hex` result against the returned `sha256` rather than
/// trust its own computation blindly. Every query value is percent-encoded
/// via the browser's own `encodeURIComponent` (`js_sys::encode_uri_component`)
/// since `version`/`board` are free-text and may contain `+`/`&`/spaces/`/`
/// etc. that would otherwise corrupt the query string. `board` is required
/// by dovecote -- it's the Zephyr `CONFIG_BOARD_TARGET` this image was built
/// for, matched against a pigeon's own `board` before a shadow assignment is
/// allowed. `bound_pigeon_id` binds the image to that pigeon for good. `Err`
/// carries the server's refusal text.
pub async fn upload(
  flock_id: Uuid,
  version: &str,
  board: &str,
  bound_pigeon_id: Option<&str>,
  file: &web_sys::Blob,
) -> Result<FirmwareImage, String> {
  let encoded_version = String::from(js_sys::encode_uri_component(version));
  let encoded_board = String::from(js_sys::encode_uri_component(board));
  let encoded_bound = bound_pigeon_id.map(|id| String::from(js_sys::encode_uri_component(id)));
  let path = upload_path(
    flock_id,
    &encoded_version,
    &encoded_board,
    encoded_bound.as_deref(),
  );

  // The fetch rejects alike for a dropped connection and a file rewritten since the pick.
  let Some(response) = fetch_bytes_any_status("POST", &path, file.as_ref()).await else {
    return Err(
      "Upload failed: the connection dropped, or the file changed on disk since it was picked."
        .to_string(),
    );
  };
  if !response.ok() {
    return Err(error_text(&response).await);
  }
  let parsed = match response.json() {
    Ok(promise) => JsFuture::from(promise).await.ok(),
    Err(_) => None,
  };
  parsed
    .and_then(|json| serde_wasm_bindgen::from_value::<FirmwareImage>(json).ok())
    .ok_or_else(|| "Failed to parse response".to_string())
}

/// `GET /pigeons/:pigeon_id/firmware` -- the images of the pigeon's flock it
/// may take (unbound, or bound to it), newest first. The server never sends a
/// row bound to another pigeon.
pub async fn list_for_pigeon(pigeon_id: &str) -> Option<Vec<FirmwareImage>> {
  let mut path = String::with_capacity(18 + pigeon_id.len());
  path.push_str("/pigeons/");
  path.push_str(pigeon_id);
  path.push_str("/firmware");

  let response = fetch_json("GET", &path, None).await?;
  let json = JsFuture::from(response.json().ok()?).await.ok()?;
  serde_wasm_bindgen::from_value::<Vec<FirmwareImage>>(json).ok()
}

/// `/flocks/:flock_id/firmware/:firmware_id` followed by `suffix`.
fn row_path(flock_id: Uuid, firmware_id: Uuid, suffix: &str) -> String {
  let flock_id = flock_id.to_string();
  let firmware_id = firmware_id.to_string();
  let mut path = String::with_capacity(18 + flock_id.len() + firmware_id.len() + suffix.len());
  path.push_str("/flocks/");
  path.push_str(&flock_id);
  path.push_str("/firmware/");
  path.push_str(&firmware_id);
  path.push_str(suffix);
  path
}

/// `PUT /flocks/:flock_id/firmware/:firmware_id/binding` -- binds an unbound
/// image to `pigeon_id` for good and answers the bound row. `Err` carries the
/// server's refusal text, which names any other pigeon that still targets it.
pub async fn bind(
  flock_id: Uuid,
  firmware_id: Uuid,
  pigeon_id: &str,
) -> Result<FirmwareImage, String> {
  let path = row_path(flock_id, firmware_id, "/binding");
  let request = FirmwareBindingRequest {
    pigeon_id: pigeon_id.to_string(),
  };
  let Some(body) = to_body(&request) else {
    return Err("Failed to encode request".to_string());
  };
  let Some(response) = fetch_json_any_status("PUT", &path, Some(&body)).await else {
    return Err("Network error".to_string());
  };
  if !response.ok() {
    return Err(error_text(&response).await);
  }
  parse::<FirmwareImage>(response)
    .await
    .ok_or_else(|| "Failed to parse response".to_string())
}

/// `DELETE /flocks/:flock_id/firmware/:firmware_id` -- `Err` carries the
/// server's refusal text, which names who still targets the image.
pub async fn delete(flock_id: Uuid, firmware_id: Uuid) -> Result<(), String> {
  let path = row_path(flock_id, firmware_id, "");
  let Some(response) = fetch_json_any_status("DELETE", &path, None).await else {
    return Err("Network error".to_string());
  };
  if !response.ok() {
    return Err(error_text(&response).await);
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::{row_path, upload_path};
  use uuid::Uuid;

  #[test]
  fn a_binding_names_its_row_under_its_flock() {
    let path = row_path(Uuid::nil(), Uuid::max(), "/binding");
    assert_eq!(
      path,
      "/flocks/00000000-0000-0000-0000-000000000000/firmware/\
       ffffffff-ffff-ffff-ffff-ffffffffffff/binding"
    );
    assert_eq!(path.len(), path.capacity());
  }

  #[test]
  fn an_unbound_upload_names_no_binding() {
    let path = upload_path(Uuid::nil(), "0.1.0%2B0", "nrf9160%2Fns", None);
    assert_eq!(
      path,
      "/flocks/00000000-0000-0000-0000-000000000000/firmware?version=0.1.0%2B0&board=nrf9160%2Fns"
    );
    assert!(path.len() <= path.capacity());
  }

  #[test]
  fn a_bound_upload_names_its_pigeon_last() {
    let path = upload_path(Uuid::nil(), "1", "b", Some("abc123"));
    assert!(
      path.ends_with("?version=1&board=b&bound_pigeon_id=abc123"),
      "{path}"
    );
  }
}
