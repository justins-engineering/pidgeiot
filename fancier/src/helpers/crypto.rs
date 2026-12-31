use dioxus::logger::tracing::error;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;

const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

/// `bytes` as lowercase hex.
fn hex_lower(bytes: &[u8]) -> String {
  let mut hex = String::with_capacity(bytes.len() * 2);
  for byte in bytes {
    hex.push(char::from(HEX_DIGITS[usize::from(byte >> 4)]));
    hex.push(char::from(HEX_DIGITS[usize::from(byte & 0x0f)]));
  }
  hex
}

/// SHA-256 of a `Blob` (a picked `File` is one) by the browser's `SubtleCrypto`, as lowercase
/// hex like `capsules::FirmwareTarget::sha256`, so the caller can compare it with the server's
/// own hash. The browser reads the blob into one buffer of its own and hashes that, so an image
/// up to `capsules::MAX_FIRMWARE_BYTES` is never copied into wasm memory.
pub async fn sha256_hex(blob: &web_sys::Blob) -> Option<String> {
  let crypto = web_sys::window()?
    .crypto()
    .inspect_err(|err| error!("No SubtleCrypto available: {err:?}"))
    .ok()?;
  let buffer = JsFuture::from(blob.array_buffer())
    .await
    .inspect_err(|err| error!("Blob.arrayBuffer() rejected: {err:?}"))
    .ok()?;
  let promise = crypto
    .subtle()
    .digest_with_str_and_buffer_source("SHA-256", buffer.unchecked_ref())
    .inspect_err(|err| error!("SubtleCrypto.digest() failed to start: {err:?}"))
    .ok()?;
  let digest = JsFuture::from(promise)
    .await
    .inspect_err(|err| error!("SubtleCrypto.digest() rejected: {err:?}"))
    .ok()?;
  Some(hex_lower(&js_sys::Uint8Array::new(&digest).to_vec()))
}

#[cfg(test)]
mod tests {
  use super::hex_lower;

  #[test]
  fn hex_is_lowercase_with_two_digits_a_byte() {
    let hex = hex_lower(&[0x00, 0x0f, 0xa0, 0xff, 0x5c]);
    assert_eq!(hex, "000fa0ff5c");
    assert_eq!(hex.len(), hex.capacity());
  }
}
