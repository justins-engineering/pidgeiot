//! NIDD over Verizon ThingSpace: dovecote's own model of the `NiddService` callback, the frame
//! codec shared with `~/pigeon`, and the pure rules the uplink and downlink paths apply.
//!
//! The frame layout is a contract with C code, so its constants live here rather than in
//! capsules, and docs/api.md is the authority both sides follow. Everything except `sign_frame`,
//! which runs on WebCrypto, is exercised by the host-target tests.

use super::constant_time_eq;
use capsules::{NIDD_MAX_FRAME_BYTES, PigeonShadow};
use futures::channel::oneshot;
use futures::future::{Either, select};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::HashMap;
use std::pin::pin;
use std::time::Duration;

/// Device to platform: a send-sequence header, then a telemetry body exactly as the HTTPS
/// telemetry route takes it.
pub const FRAME_TELEMETRY: u8 = 0x01;
/// Device to platform: a shadow report body, exactly as the HTTPS report route takes it.
pub const FRAME_SHADOW_REPORT: u8 = 0x02;
/// Device to platform: a send-sequence header, an encoding byte, then whole dictionary log
/// records in that encoding, stored as one chunk of the pigeon's log ring buffer.
pub const FRAME_LOG: u8 = 0x03;
/// Device to platform: the claim key as 32 lowercase hex characters, sent once per boot.
pub const FRAME_HELLO: u8 = 0x04;
/// Device to platform: `<sha16> <offset> <len>\n`, asking for `len` bytes of the image whose
/// sha256 opens with `sha16`, from `offset`.
pub const FRAME_FOTA_REQ: u8 = 0x05;
/// Platform to device: a header of `target_version` and `current_version`, the raw
/// `target_config`, then the tag.
pub const FRAME_SHADOW: u8 = 0x81;
/// Platform to device: a header of the status code and its argument, then the tag.
pub const FRAME_STATUS: u8 = 0x82;
/// Platform to device: `<sha16> <offset> <total>\n`, up to `NIDD_FOTA_CHUNK_BYTES` of the image
/// from `offset` in COBS, then the tag.
pub const FRAME_FOTA_CHUNK: u8 = 0x84;

/// `LOG` encoding byte: the records in COBS with no trailing delimiter, so the body holds no NUL.
pub const LOG_COBS: u8 = b'c';
/// `LOG` encoding byte: the records as they are, NULs included. Only for a carrier proven to pass
/// a NUL uplink unaltered, which Verizon's is not yet, so no device sends it.
pub const LOG_RAW: u8 = b'r';

/// `STATUS` code: the report was stored; the argument is the version stored.
pub const STATUS_STORED: u8 = 0x00;
/// `STATUS` code: the account is paused; the argument is how long to hold billable sends.
pub const STATUS_PAUSED: u8 = 0x01;
/// `STATUS` code: the pigeon is not claimed; the argument is 1 when answering a failed `HELLO`.
pub const STATUS_UNCLAIMED: u8 = 0x02;
/// `STATUS` code: no firmware target matches a `FOTA_REQ`, so the device stops that transfer; the
/// argument names the request's image (`fota_none_arg`), so a late copy cannot stop another one.
pub const STATUS_FOTA_NONE: u8 = 0x03;

/// The callback's request id, from the gateway to the pigeon's Durable Object.
pub const HEADER_REQUEST_ID: &str = "X-Nidd-Request-Id";
/// `paused` when the gateway's free-tier fuse refused an ingest frame, else `open`.
pub const HEADER_INGEST: &str = "X-Nidd-Ingest";
/// The line the uplink came from, when the callback named one.
pub const HEADER_LINE: &str = "X-Nidd-Line";
/// Internal header on the callback route's answer when a stored frame is billed, valued as
/// `SEEN_HEADER` is (`<count> <pigeon id>`); `main` strips it and bills after the response, so
/// ThingSpace's acknowledgement never waits on Postgres.
pub const HEADER_BILLED: &str = "X-Nidd-Billed";

/// Billable messages one stored `LOG` frame counts. None yet: Verizon does not bill NIDD frames
/// and PidgeIoT has not priced logs, so the callback route's billing hook stays idle until this
/// changes.
pub const NIDD_LOG_BILLED_MESSAGES: u32 = 0;

/// Billable messages one `FOTA_REQ` answered `chunk` counts. None: firmware is not priced. A
/// paused account still gets its firmware, so a nonzero value here would bill an account the fuse
/// holds. It would also bill every copy of a request, since none is de-duplicated, and a request
/// the tail then answers with `FOTA_NONE` or nothing, since `chunk` is decided before R2 is read.
pub const NIDD_FOTA_BILLED_MESSAGES: u32 = 0;

/// Image bytes in one `FOTA_CHUNK`: a flash write-block multiple whose COBS, header and tag fit
/// one downlink with 22 bytes to spare.
pub const NIDD_FOTA_CHUNK_BYTES: u32 = 1280;
/// Most `FOTA_CHUNK` frames one `FOTA_REQ` draws.
pub const NIDD_FOTA_MAX_CHUNKS: u32 = 4;
/// Longest the tail waits on R2 for a request's bytes: the device asks again after 2.5 s, and a
/// chunk sent after its connection is released goes to paging and is lost.
pub const NIDD_FOTA_READ_LIMIT: Duration = Duration::from_secs(2);
/// Hex characters of the image's sha256 that name it in a FOTA frame: the content, not the
/// `target_version`, which also moves on config-only writes.
pub const NIDD_FOTA_SHA_CHARS: usize = 16;
/// Largest image a NIDD device is served: its offsets and totals stay within seven digits, and an
/// image over NB-IoT is costly long before this.
pub const NIDD_FOTA_MAX_IMAGE_BYTES: u32 = 2 * 1024 * 1024;
/// Longest `FOTA_CHUNK` header: the sha prefix, two seven-digit integers
/// (`NIDD_FOTA_MAX_IMAGE_BYTES`), the two spaces and the newline.
const NIDD_FOTA_HEADER_MAX: usize = NIDD_FOTA_SHA_CHARS + 1 + 7 + 1 + 7 + 1;
/// Most decimal digits of a FOTA frame's offset, length or total.
const NIDD_FOTA_DIGITS_MAX: usize = 7;

/// Lowercase hex characters that end every platform frame: the first 8 bytes of HMAC-SHA256.
pub const NIDD_TAG_CHARS: usize = 16;
/// Bytes in a claim key, which a `HELLO` carries as twice as many hex characters.
pub const NIDD_CLAIM_KEY_BYTES: usize = 16;
/// Longest `TELEMETRY` or `LOG` header: a ten-digit send sequence and the newline.
const NIDD_SEQUENCE_HEADER_MAX: usize = 11;
/// Longest `SHADOW` header: two ten-digit versions, the space between them and the newline.
const NIDD_SHADOW_HEADER_MAX: usize = 22;
/// Longest `STATUS` header: a three-digit code, a ten-digit argument, the space and the newline.
const NIDD_STATUS_HEADER_MAX: usize = 15;
/// Largest callback body the route parses: over three times the largest legitimate one.
pub const NIDD_CALLBACK_MAX_BYTES: usize = 8192;
/// How long a `PAUSED` notice asks the device to hold its billable sends.
pub const NIDD_PAUSED_HOLD_SECS: u32 = 3600;
/// `maximumDeliveryTime` of every downlink, and how long a sent `SHADOW` is left to land before
/// the next uplink carries it again. A frame that misses the device's connection was never seen
/// to arrive later, so it is not held.
pub const NIDD_MT_DELIVERY_SECS: i64 = 30;
/// Shortest gap between two unsolicited shadow pushes to one pigeon.
const NIDD_PUSH_HOLD_SECS: i64 = 900;
/// Shortest gap between two `PAUSED` or `UNCLAIMED` notices to one pigeon.
const NIDD_NOTICE_HOLD_SECS: i64 = 3600;
/// De-duplication keys a pigeon remembers, oldest dropped first.
const NIDD_SEEN_KEYS: usize = 64;
/// Ends a remembered key whose answer settled nothing about the send, as `unclaimed` does: a
/// retry of that callback is still a duplicate, but another delivery of the frame is judged.
const NIDD_UNSETTLED_MARK: char = '?';

/// The fields read before a callback is trusted: the password to check, and the request id and
/// attempt that name the callback in a log line, a refused one or one whose body does not parse
/// included, so a refusal can be matched to the attempt that follows it.
#[derive(Deserialize)]
pub struct CallbackAuth {
  /// The listener password ThingSpace sends in clear inside every callback.
  #[serde(default)]
  pub password: Option<String>,
  /// ThingSpace's request id.
  #[serde(default, rename = "requestId")]
  pub request_id: Option<String>,
  /// ThingSpace's `callbackCount`: which delivery attempt this is, from 1.
  #[serde(default, rename = "callbackCount")]
  pub callback_count: Option<i64>,
}

/// Which configured listener password a callback presented.
#[derive(Debug, PartialEq)]
pub enum PasswordMatch {
  /// `THINGSPACE_CALLBACK_PASSWORD`.
  Current,
  /// `THINGSPACE_CALLBACK_PASSWORD_PREVIOUS`, set for a day after a rotation.
  Previous,
  /// Neither: the callback is refused.
  Neither,
}

/// Checks a callback's password against the current one and, while a rotation's grace window
/// holds it, the previous one. ThingSpace kept sending a replaced password for up to 13 min 55 s
/// after the new one was registered, so without the second an ordinary rotation loses uplinks.
/// Both comparisons run in constant time and always both run, so timing cannot say which matched.
pub fn match_callback_password(
  presented: &str,
  current: &str,
  previous: Option<&str>,
) -> PasswordMatch {
  let is_current = constant_time_eq(presented.as_bytes(), current.as_bytes());
  let is_previous =
    previous.is_some_and(|previous| constant_time_eq(presented.as_bytes(), previous.as_bytes()));
  match (is_current, is_previous) {
    (true, _) => PasswordMatch::Current,
    (false, true) => PasswordMatch::Previous,
    (false, false) => PasswordMatch::Neither,
  }
}

/// A ThingSpace `NiddService` callback, holding only what dovecote reads. `username` and
/// `password` are deliberately absent, so a parsed callback never carries the credential; the
/// request id and attempt are read once, by `CallbackAuth`, which also parses when this does not.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NiddCallback {
  /// The top-level identifiers, which name the device the way the request did.
  #[serde(default)]
  pub device_ids: Vec<CarrierId>,
  /// `Delivered`, `Queued`, `DeliveryFailed`, `ConfigCreated`, or a failure status.
  #[serde(default)]
  pub status: Option<String>,
  /// What the callback reports.
  pub nidd_response: NiddResponse,
}

/// The three documented callback variants. Any other is a shape dovecote does not know, and the
/// callback fails to parse.
#[derive(Deserialize)]
pub enum NiddResponse {
  /// A device's uplink.
  #[serde(rename = "niddMONotificationResponse")]
  Uplink(NiddUplink),
  /// The fate of a downlink.
  #[serde(rename = "niddMTDeliveryResponse")]
  Delivery(NiddReport),
  /// The result of configuring a line for NIDD.
  #[serde(rename = "niddConfigResponse")]
  Config(NiddReport),
}

/// An uplink's inner object.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NiddUplink {
  /// The billing account the line belongs to.
  #[serde(default)]
  pub account_name: Option<String>,
  /// The frame, base64.
  #[serde(default)]
  pub message: Option<String>,
  /// Every identifier the carrier holds for the line.
  #[serde(default)]
  pub device_ids: Vec<CarrierId>,
}

/// A delivery report's or configuration result's inner object.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NiddReport {
  /// The billing account the line belongs to.
  #[serde(default)]
  pub account_name: Option<String>,
  /// Why a delivery or configuration did not succeed, from a fixed vocabulary.
  #[serde(default)]
  pub reason: Option<String>,
  /// Every identifier the carrier holds for the line.
  #[serde(default)]
  pub device_ids: Vec<CarrierId>,
}

/// One carrier identifier. Verizon's inner lists carry entries without an id.
#[derive(Deserialize)]
pub struct CarrierId {
  /// The identifier's value.
  #[serde(default)]
  pub id: Option<String>,
  /// `IMEI`, `ICCID`, `IMSI`, `MDN` and so on, in no fixed case.
  #[serde(default)]
  pub kind: String,
}

impl NiddCallback {
  /// The variant's own identifier list.
  fn inner_ids(&self) -> &[CarrierId] {
    match &self.nidd_response {
      NiddResponse::Uplink(uplink) => &uplink.device_ids,
      NiddResponse::Delivery(report) | NiddResponse::Config(report) => &report.device_ids,
    }
  }

  /// The billing account the inner object names.
  pub fn account_name(&self) -> Option<&str> {
    match &self.nidd_response {
      NiddResponse::Uplink(uplink) => uplink.account_name.as_deref(),
      NiddResponse::Delivery(report) | NiddResponse::Config(report) => {
        report.account_name.as_deref()
      }
    }
  }

  /// The variant's name for log lines.
  pub fn kind(&self) -> &'static str {
    match &self.nidd_response {
      NiddResponse::Uplink(_) => "uplink",
      NiddResponse::Delivery(_) => "delivery",
      NiddResponse::Config(_) => "config",
    }
  }
}

/// The 15-digit IMEI a pigeon is keyed by, from a carrier's spelling of it: 15 digits whose Luhn
/// check passes, 14 digits given their check digit, or a 16-digit IMEISV cut to 14 and given it.
/// Anything else is `None`.
pub fn imei_key(raw: &str) -> Option<String> {
  let raw = raw.trim();
  if !raw.bytes().all(|b| b.is_ascii_digit()) {
    return None;
  }
  match raw.len() {
    15 => capsules::imei_is_valid(raw).then(|| raw.to_string()),
    14 | 16 => {
      let body = &raw[..14];
      let mut key = String::with_capacity(15);
      key.push_str(body);
      key.push(luhn_digit(body));
      Some(key)
    }
    _ => None,
  }
}

/// The Luhn check digit for a string of ASCII digits.
fn luhn_digit(body: &str) -> char {
  let sum: u32 = body
    .bytes()
    .rev()
    .enumerate()
    .map(|(i, b)| {
      let d = u32::from(b - b'0');
      match i % 2 {
        0 if d * 2 > 9 => d * 2 - 9,
        0 => d * 2,
        _ => d,
      }
    })
    .sum();
  // The digit is always 0..=9.
  char::from(b'0' + ((10 - sum % 10) % 10) as u8)
}

/// The IMEI a callback is about: the first `imei` entry that normalizes, from the variant's own
/// list first and the top-level list second, `kind` compared case-insensitively.
pub fn callback_imei(callback: &NiddCallback) -> Option<String> {
  callback
    .inner_ids()
    .iter()
    .chain(&callback.device_ids)
    .filter(|entry| entry.kind.eq_ignore_ascii_case("imei"))
    .find_map(|entry| entry.id.as_deref().and_then(imei_key))
}

/// The line an uplink came from, for the claim's line pin: the ICCID of the uplink's own list,
/// else its IMSI. Only an id of ASCII letters and digits counts, since it travels as a header;
/// anything else reads as no line at all, which a pinned pigeon refuses.
pub fn callback_line(callback: &NiddCallback) -> Option<String> {
  let NiddResponse::Uplink(uplink) = &callback.nidd_response else {
    return None;
  };
  ["iccid", "imsi"].iter().find_map(|kind| {
    uplink
      .device_ids
      .iter()
      .filter(|entry| entry.kind.eq_ignore_ascii_case(kind))
      .find_map(|entry| entry.id.as_deref())
      .filter(|id| {
        !id.is_empty() && id.len() <= 32 && id.bytes().all(|b| b.is_ascii_alphanumeric())
      })
      .map(str::to_string)
  })
}

/// The name a Nidd pigeon's Durable Object id derives from, so a callback reaches it by IMEI.
pub fn nidd_object_name(imei: &str) -> String {
  let mut name = String::with_capacity(10 + imei.len());
  name.push_str("nidd:imei:");
  name.push_str(imei);
  name
}

/// A parse failure as a log line: the context, the error's category and its column. Never the
/// error's `Display`, which quotes the offending value, an IMEI sent as a number included.
pub fn parse_error_line(context: &str, error: &serde_json::Error) -> String {
  let category = match error.classify() {
    serde_json::error::Category::Io => "io",
    serde_json::error::Category::Syntax => "syntax",
    serde_json::error::Category::Data => "data",
    serde_json::error::Category::Eof => "eof",
  };
  let column = error.column().to_string();
  let mut line = String::with_capacity(context.len() + 18 + category.len() + column.len());
  line.push_str(context);
  line.push_str(" category=");
  line.push_str(category);
  line.push_str(" column=");
  line.push_str(&column);
  line
}

/// An uplink frame, split by its type byte.
#[derive(Debug, PartialEq)]
pub enum Uplink<'a> {
  /// A telemetry body, its sequence header removed.
  Telemetry(&'a [u8]),
  /// A `TELEMETRY` or `LOG` frame whose sequence header does not parse.
  BadHeader,
  /// A shadow report body.
  ShadowReport(&'a [u8]),
  /// A `HELLO`'s body, meant to be the claim key's 32 hex characters.
  Hello(&'a [u8]),
  /// A `LOG` body, its sequence header removed: the encoding byte and the encoded records, which
  /// `decode_log` turns into the chunk.
  Log(&'a [u8]),
  /// A `FOTA_REQ` body, which `decode_fota_request` reads.
  FotaRequest(&'a [u8]),
  /// A type this build does not know.
  Unknown(u8),
  /// No bytes at all.
  Empty,
}

/// Splits an uplink frame into its type and body.
pub fn decode_uplink(frame: &[u8]) -> Uplink<'_> {
  match frame.split_first() {
    None => Uplink::Empty,
    Some((&FRAME_TELEMETRY, rest)) => {
      after_sequence(rest).map_or(Uplink::BadHeader, Uplink::Telemetry)
    }
    Some((&FRAME_SHADOW_REPORT, body)) => Uplink::ShadowReport(body),
    Some((&FRAME_LOG, rest)) => after_sequence(rest).map_or(Uplink::BadHeader, Uplink::Log),
    Some((&FRAME_HELLO, body)) => Uplink::Hello(body),
    Some((&FRAME_FOTA_REQ, body)) => Uplink::FotaRequest(body),
    Some((&other, _)) => Uplink::Unknown(other),
  }
}

/// What follows a `TELEMETRY` or `LOG` frame's sequence header: 1 to 10 decimal digits naming a
/// u32, then a newline, the rule the device applies to a platform frame's header. `None` when the
/// frame does not open with that.
fn after_sequence(rest: &[u8]) -> Option<&[u8]> {
  let end = rest
    .iter()
    .take(NIDD_SEQUENCE_HEADER_MAX)
    .position(|&byte| byte == b'\n')?;
  let digits = &rest[..end];
  if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
    return None;
  }
  std::str::from_utf8(digits).ok()?.parse::<u32>().ok()?;
  Some(&rest[end + 1..])
}

/// Whether a frame of this type stores device data, and so is paused with the account. Not the
/// same as billed: a `LOG` frame pauses but is not billed. A `FOTA_REQ` stores nothing, so a
/// paused account still gets its firmware, as it does over HTTPS.
pub fn is_ingest(frame_type: u8) -> bool {
  matches!(
    frame_type,
    FRAME_TELEMETRY | FRAME_SHADOW_REPORT | FRAME_LOG
  )
}

/// What a `FOTA_REQ` asks for.
#[derive(Debug, PartialEq)]
pub struct FotaRequest<'a> {
  /// The first `NIDD_FOTA_SHA_CHARS` lowercase hex characters of the image's sha256.
  pub sha16: &'a str,
  /// The first byte wanted.
  pub offset: u32,
  /// Bytes wanted, at least 1.
  pub len: u32,
}

/// A `FOTA_REQ` body: the sha prefix in lowercase hex, a space, the offset, a space, the length,
/// then the one newline that ends it, each integer 1 to 7 decimal digits and the length nonzero.
pub fn decode_fota_request(body: &[u8]) -> Option<FotaRequest<'_>> {
  let line = std::str::from_utf8(body.strip_suffix(b"\n")?).ok()?;
  let mut fields = line.split(' ');
  let (sha16, offset, len) = (fields.next()?, fields.next()?, fields.next()?);
  if fields.next().is_some()
    || sha16.len() != NIDD_FOTA_SHA_CHARS
    || !sha16
      .bytes()
      .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
  {
    return None;
  }
  let request = FotaRequest {
    sha16,
    offset: fota_decimal(offset)?,
    len: fota_decimal(len)?,
  };
  (request.len != 0).then_some(request)
}

/// A FOTA frame's integer: 1 to 7 decimal digits.
fn fota_decimal(field: &str) -> Option<u32> {
  if field.is_empty()
    || field.len() > NIDD_FOTA_DIGITS_MAX
    || !field.bytes().all(|b| b.is_ascii_digit())
  {
    return None;
  }
  field.parse().ok()
}

/// The `FOTA_NONE` argument for the image `sha` names: its first 8 hex characters as a number.
/// 0 when they are not hex, which neither a decoded request nor a stored target can be.
pub fn fota_none_arg(sha: &str) -> u32 {
  sha
    .get(..8)
    .and_then(|prefix| u32::from_str_radix(prefix, 16).ok())
    .unwrap_or(0)
}

/// A target image's size as the `<total>` a NIDD device is served, `None` for an empty image and
/// for one over [`NIDD_FOTA_MAX_IMAGE_BYTES`], which the upload cap allows and a frame cannot
/// carry.
pub fn fota_total(size: i64) -> Option<u32> {
  u32::try_from(size)
    .ok()
    .filter(|&total| total != 0 && total <= NIDD_FOTA_MAX_IMAGE_BYTES)
}

/// Bytes a `FOTA_REQ` is served from `offset` of an image of `total` bytes: what it asked for, at
/// most `NIDD_FOTA_MAX_CHUNKS` chunks, never past the end. `None` when `offset` is not inside the
/// image.
pub fn fota_span(offset: u32, len: u32, total: u32) -> Option<u32> {
  let left = total.checked_sub(offset).filter(|&left| left != 0)?;
  Some(
    len
      .min(NIDD_FOTA_MAX_CHUNKS * NIDD_FOTA_CHUNK_BYTES)
      .min(left),
  )
}

/// A `LOG` body's records, by its encoding byte. `None` for an unknown encoding, a malformed
/// encoding or no records at all.
pub fn decode_log(body: &[u8]) -> Option<Vec<u8>> {
  let records = match body.split_first()? {
    (&LOG_COBS, encoded) => cobs_decode(encoded)?,
    (&LOG_RAW, raw) => raw.to_vec(),
    _ => return None,
  };
  (!records.is_empty()).then_some(records)
}

/// Consistent Overhead Byte Stuffing, decoded, for a body with no trailing `00` delimiter: the
/// carrier delimits frames. Each code byte c is followed by c - 1 data bytes and stands for a `00`
/// after them, unless c is `ff` or the input ends there. `None` for a `00` anywhere in the input
/// or a code that runs past its end.
pub fn cobs_decode(input: &[u8]) -> Option<Vec<u8>> {
  let mut out = Vec::with_capacity(input.len());
  let mut rest = input;
  while let Some((&code, tail)) = rest.split_first() {
    let block = tail.get(..usize::from(code).checked_sub(1)?)?;
    if block.contains(&0) {
      return None;
    }
    out.extend_from_slice(block);
    rest = &tail[block.len()..];
    if code != 0xff && !rest.is_empty() {
      out.push(0);
    }
  }
  Some(out)
}

/// Consistent Overhead Byte Stuffing, encoded with no trailing `00` delimiter, the inverse of
/// `cobs_decode` and the rule of `~/pigeon`'s encoder byte for byte. The output holds no `00` and
/// is at most n + n / 254 + 1 bytes.
pub fn cobs_encode(input: &[u8]) -> Vec<u8> {
  let mut out = Vec::with_capacity(input.len() + input.len() / 254 + 1);
  let mut code_at = 0;
  let mut code: u8 = 1;
  out.push(0);
  for (i, &byte) in input.iter().enumerate() {
    if byte == 0 {
      out[code_at] = code;
      code_at = out.len();
      out.push(0);
      code = 1;
      continue;
    }
    out.push(byte);
    code += 1;
    // A full block implies no zero, so only more input after it opens a new one.
    if code == 0xff && i + 1 < input.len() {
      out[code_at] = code;
      code_at = out.len();
      out.push(0);
      code = 1;
    }
  }
  out[code_at] = code;
  out
}

// ThingSpace refuses a downlink holding two adjacent NUL bytes, so every platform frame is
// NUL-free by construction: a nonzero type byte, a header of ASCII digits, a space and a newline,
// JSON as serde_json writes it (every control character escaped), and a hex tag.

/// A version as a header carries it. Only a misbehaving device reports a negative one, sent as 0.
fn header_version(version: i32) -> u32 {
  u32::try_from(version).unwrap_or(0)
}

/// Appends a header: two decimal integers, one space between them and a newline after.
fn push_header(frame: &mut Vec<u8>, first: u32, second: u32) {
  frame.extend_from_slice(first.to_string().as_bytes());
  frame.push(b' ');
  frame.extend_from_slice(second.to_string().as_bytes());
  frame.push(b'\n');
}

/// Digits in `value` written in decimal.
fn decimal_len(value: u32) -> usize {
  value.checked_ilog10().map_or(1, |log| log as usize + 1)
}

/// The largest `target_config` one `SHADOW` frame carries at these versions: the frame less its
/// type byte, header and tag. Never below `capsules::NIDD_MAX_TARGET_CONFIG_BYTES`, the cap at
/// ten-digit versions.
pub fn shadow_config_cap(target_version: i32, current_version: i32) -> usize {
  let header =
    decimal_len(header_version(target_version)) + decimal_len(header_version(current_version)) + 2;
  NIDD_MAX_FRAME_BYTES - 1 - header - NIDD_TAG_CHARS
}

/// An unsigned `SHADOW` frame: the type byte, the versions header, then the raw `target_config`.
pub fn shadow_frame(shadow: &PigeonShadow) -> Vec<u8> {
  let config = shadow.target_config.clone().into_inner();
  let mut frame = Vec::with_capacity(1 + NIDD_SHADOW_HEADER_MAX + config.len() + NIDD_TAG_CHARS);
  frame.push(FRAME_SHADOW);
  push_header(
    &mut frame,
    header_version(shadow.target_version),
    header_version(shadow.current_version),
  );
  frame.extend_from_slice(config.as_bytes());
  frame
}

/// An unsigned `FOTA_CHUNK` frame: the type byte, the sha prefix, a header of the chunk's offset
/// and the image's size, then the chunk in COBS.
pub fn fota_chunk_frame(sha16: &str, offset: u32, total: u32, bytes: &[u8]) -> Vec<u8> {
  let encoded = cobs_encode(bytes);
  let mut frame = Vec::with_capacity(1 + NIDD_FOTA_HEADER_MAX + encoded.len() + NIDD_TAG_CHARS);
  frame.push(FRAME_FOTA_CHUNK);
  frame.extend_from_slice(sha16.as_bytes());
  frame.push(b' ');
  push_header(&mut frame, offset, total);
  frame.extend_from_slice(&encoded);
  frame
}

/// An unsigned `STATUS` frame: the type byte and a header of the code and its argument.
pub fn status_frame(code: u8, arg: u32) -> Vec<u8> {
  let mut frame = Vec::with_capacity(1 + NIDD_STATUS_HEADER_MAX + NIDD_TAG_CHARS);
  frame.push(FRAME_STATUS);
  push_header(&mut frame, u32::from(code), arg);
  frame
}

/// Appends the frame's tag: the first 8 bytes of HMAC-SHA256 over the frame, keyed by the claim
/// key, as 16 lowercase hex characters. The device drops a platform frame whose tag does not
/// verify.
pub async fn sign_frame(
  key: &[u8; NIDD_CLAIM_KEY_BYTES],
  mut frame: Vec<u8>,
) -> Result<Vec<u8>, String> {
  let mac = super::stripe_webhook::hmac_sha256(key, &frame).await?;
  push_tag(&mut frame, &mac)?;
  Ok(frame)
}

/// Appends the first 8 bytes of `mac` as hex, the half of `sign_frame` the host tests reach.
fn push_tag(frame: &mut Vec<u8>, mac: &[u8]) -> Result<(), String> {
  let Some(tag) = mac.get(..NIDD_TAG_CHARS / 2) else {
    return Err("HMAC shorter than a frame tag".into());
  };
  for &byte in tag {
    frame.extend_from_slice(&hex_pair(byte));
  }
  Ok(())
}

/// The claim key a `HELLO` presents: its body as 32 hex characters. Anything else is `None`.
pub fn hello_key(body: &[u8]) -> Option<[u8; NIDD_CLAIM_KEY_BYTES]> {
  std::str::from_utf8(body).ok().and_then(claim_key_bytes)
}

/// A claim key's bytes from its stored 32-character hex form.
pub fn claim_key_bytes(hex: &str) -> Option<[u8; NIDD_CLAIM_KEY_BYTES]> {
  let digits = hex.as_bytes();
  if digits.len() != NIDD_CLAIM_KEY_BYTES * 2 {
    return None;
  }
  let mut key = [0u8; NIDD_CLAIM_KEY_BYTES];
  for (byte, pair) in key.iter_mut().zip(digits.as_chunks::<2>().0) {
    *byte = (hex_value(pair[0])? << 4) | hex_value(pair[1])?;
  }
  Some(key)
}

fn hex_value(digit: u8) -> Option<u8> {
  match digit {
    b'0'..=b'9' => Some(digit - b'0'),
    b'a'..=b'f' => Some(digit - b'a' + 10),
    b'A'..=b'F' => Some(digit - b'A' + 10),
    _ => None,
  }
}

const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

/// A byte as two lowercase hex digits.
fn hex_pair(byte: u8) -> [u8; 2] {
  [
    HEX_DIGITS[usize::from(byte >> 4)],
    HEX_DIGITS[usize::from(byte & 0x0f)],
  ]
}

/// The de-duplication key of one uplink: the request id and the first 16 hex characters of the
/// frame's SHA-256. ThingSpace's retry of a callback, and a support resend of one, repeat both
/// halves; the carrier delivering one send twice repeats only the digest.
pub fn dedupe_key(request_id: &str, frame: &[u8]) -> String {
  let digest = Sha256::digest(frame);
  let mut key = String::with_capacity(request_id.len() + 17);
  key.push_str(request_id);
  key.push(':');
  for &byte in &digest[..8] {
    key.extend(hex_pair(byte).map(char::from));
  }
  key
}

/// The telemetry uplinks a pigeon's object is storing, by de-duplication key, each with the
/// copies waiting on it. Held in memory rather than in `pigeon_nidd`, so a claim ends with the
/// attempt that made it: an attempt lost to an object reset leaves nothing to turn its retry away.
#[derive(Default)]
pub struct NiddInFlight(RefCell<HashMap<String, Vec<oneshot::Sender<bool>>>>);

impl NiddInFlight {
  /// Marks `key` as being stored. The caller found no attempt storing its frame with no await
  /// since, so at most one attempt holds a frame.
  pub fn claim(&self, key: &str) {
    self.0.borrow_mut().insert(key.to_string(), Vec::new());
  }

  /// The attempt storing this key's frame under any request id, so the carrier's second delivery
  /// of a send waits as ThingSpace's retry does: whether it holds `key` itself, and its outcome,
  /// `true` once it stored or refused the frame, `false` (or a dropped sender) when it failed and
  /// the caller should try. Only a `TELEMETRY` frame is ever claimed, and its send sequence makes
  /// the digest name one send.
  pub fn wait(&self, key: &str) -> Option<(bool, oneshot::Receiver<bool>)> {
    let digest = key_digest(key);
    let mut attempts = self.0.borrow_mut();
    let (held, waiters) = attempts
      .iter_mut()
      .find(|(held, _)| key_digest(held) == digest)?;
    let (sender, receiver) = oneshot::channel();
    waiters.push(sender);
    Some((held == key, receiver))
  }

  /// Ends the attempt storing `key` and tells each copy waiting on it whether it was decided.
  pub fn settle(&self, key: &str, decided: bool) {
    let waiters = self.0.borrow_mut().remove(key).unwrap_or_default();
    for waiter in waiters {
      let _ = waiter.send(decided);
    }
  }
}

/// `pigeon_nidd` as SQL returns it, `seen` still JSON text.
#[derive(Deserialize)]
pub struct NiddSqlRow {
  claimed_at: Option<i64>,
  line_id: Option<String>,
  awaiting_version: i32,
  pushed_version: i32,
  pushed_at: i64,
  notice_at: i64,
  seen: String,
}

/// A pigeon's NIDD state: its claim, the push it owes the device, and the uplinks it has seen.
/// The default is an unclaimed pigeon with nothing outstanding.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NiddRow {
  /// When the device last claimed the pigeon; `None` while unclaimed.
  pub claimed_at: Option<i64>,
  /// The ICCID or IMSI the claim is pinned to; `None` when the claiming callback named neither.
  pub line_id: Option<String>,
  /// The newest `target_version` the device has not confirmed; 0 when converged.
  pub awaiting_version: i32,
  /// The `target_version` of the last `SHADOW` sent; 0 while a push is pending, because its send
  /// never reached ThingSpace or a delivery report said a downlink missed the device.
  pub pushed_version: i32,
  /// When the last `SHADOW` was sent; 0 after a send that never reached ThingSpace.
  pub pushed_at: i64,
  /// When the last `PAUSED` or `UNCLAIMED` notice went out.
  pub notice_at: i64,
  /// The last de-duplication keys, oldest first, each marked whose answer settled nothing.
  pub seen: Vec<String>,
}

impl From<NiddSqlRow> for NiddRow {
  /// An unreadable `seen` reads as empty: the worst it costs is one repeat stored twice.
  fn from(row: NiddSqlRow) -> Self {
    Self {
      claimed_at: row.claimed_at,
      line_id: row.line_id,
      awaiting_version: row.awaiting_version,
      pushed_version: row.pushed_version,
      pushed_at: row.pushed_at,
      notice_at: row.notice_at,
      seen: serde_json::from_str(&row.seen).unwrap_or_default(),
    }
  }
}

impl NiddRow {
  /// Whether this uplink has been answered already, under this request id.
  pub fn has_seen(&self, key: &str) -> bool {
    self
      .seen
      .iter()
      .any(|seen| seen.strip_suffix(NIDD_UNSETTLED_MARK).unwrap_or(seen) == key)
  }

  /// Whether a frame with this key's digest has settled its send under any request id. ThingSpace
  /// posts each carrier delivery of one device send under a request id of its own, so this is how
  /// a repeated `TELEMETRY` or `LOG` frame is known; its send sequence keeps two sends of the same
  /// readings or records apart, which no other frame type has.
  pub fn has_seen_frame(&self, key: &str) -> bool {
    let digest = key_digest(key);
    self
      .seen
      .iter()
      .any(|seen| !seen.ends_with(NIDD_UNSETTLED_MARK) && key_digest(seen) == digest)
  }

  /// Records an uplink's key, forgetting the oldest beyond the window. A key whose answer did not
  /// settle the send is marked, so only `has_seen` finds it.
  pub fn remember(&mut self, mut key: String, settled: bool) {
    if !settled {
      key.push(NIDD_UNSETTLED_MARK);
    }
    self.seen.push(key);
    if self.seen.len() > NIDD_SEEN_KEYS {
      let excess = self.seen.len() - NIDD_SEEN_KEYS;
      self.seen.drain(..excess);
    }
  }

  /// `seen` as the JSON text the table stores.
  pub fn seen_json(&self) -> String {
    serde_json::to_string(&self.seen).unwrap_or_else(|_| "[]".to_string())
  }

  /// Marks the owed push pending, so the next uplink carries it even inside its delivery window.
  /// `pushed_at` stays, so the missed push still holds back an unsolicited one. Answers whether
  /// anything is owed.
  pub fn mark_pending(&mut self) -> bool {
    if self.awaiting_version == 0 {
      return false;
    }
    self.pushed_version = 0;
    true
  }
}

/// The frame digest half of a de-duplication key.
fn key_digest(key: &str) -> &str {
  key.rsplit_once(':').map_or(key, |(_, digest)| digest)
}

/// Whether a delivery report says a downlink missed the device: it failed, or the network could
/// not reach the device and buffered it, which the bench never saw delivered later.
pub fn delivery_missed(status: Option<&str>) -> bool {
  matches!(status, Some("DeliveryFailed" | "Queued"))
}

/// Whether a `PAUSED` or `UNCLAIMED` notice may go out: at most one an hour per pigeon.
pub fn notice_due(row: &NiddRow, now: i64) -> bool {
  now - row.notice_at >= NIDD_NOTICE_HOLD_SECS
}

/// Whether a dashboard write pushes the shadow unsolicited: the device is claimed and behind, the
/// newest target has not been sent, and no `SHADOW` went out in the last hold window. A push to a
/// device holding no connection can be lost, so the next uplink carries anything this holds back
/// or loses.
pub fn shadow_push_due(row: &NiddRow, now: i64) -> bool {
  row.claimed_at.is_some()
    && row.awaiting_version != 0
    && row.pushed_version < row.awaiting_version
    && now - row.pushed_at >= NIDD_PUSH_HOLD_SECS
}

/// Whether an uplink from the claimed device draws the `SHADOW` it is owed as its reply, sent
/// while that uplink's connection is up: the device is behind, and the newest target is unsent,
/// held or pending, or went out longer ago than its delivery window without being confirmed.
pub fn shadow_reply_due(row: &NiddRow, now: i64) -> bool {
  row.claimed_at.is_some()
    && row.awaiting_version != 0
    && (row.pushed_version < row.awaiting_version || now - row.pushed_at > NIDD_MT_DELIVERY_SECS)
}

/// Whether this environment's `NIDD_ALLOWED_ORG_IDS` lists the organization, the create gate
/// that keeps NIDD to JES's own devices while every line rides JES's one ThingSpace account.
/// Empty or unset lists none, and a personal flock has no organization to list.
pub fn nidd_org_allowed(env: &worker::Env, org_id: &uuid::Uuid) -> bool {
  env
    .var("NIDD_ALLOWED_ORG_IDS")
    .is_ok_and(|raw| org_listed(&raw.to_string(), org_id))
}

/// Whether a comma-separated list of organization ids names this one, compared as UUIDs so case
/// and hyphenation cannot cause a false refusal. Unparseable entries name nothing.
pub(crate) fn org_listed(raw: &str, org_id: &uuid::Uuid) -> bool {
  raw
    .split(',')
    .filter_map(|entry| uuid::Uuid::parse_str(entry.trim()).ok())
    .any(|listed| listed == *org_id)
}

/// Runs `future` until `limit` passes: `None` when the timer won. The future is dropped rather
/// than aborted, so a request it already sent may still land.
pub async fn within<F: Future>(limit: Duration, future: F) -> Option<F::Output> {
  let future = pin!(future);
  let deadline = pin!(worker::Delay::from(limit));
  match select(future, deadline).await {
    Either::Left((output, _)) => Some(output),
    Either::Right(((), _)) => None,
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use capsules::JsonString;

  const IMEI: &str = "490154203237518";

  /// Verizon's documented MO callback, with a Luhn-valid IMEI and placeholder credentials.
  fn uplink_body() -> String {
    r#"{"username":"user","password":"pwd","requestId":"a0fff7d6-6b30-45eb-84d7-0bc103d319c0",
      "deviceIds":[{"id":"490154203237518","kind":"IMEI"}],
      "niddResponse":{"niddMONotificationResponse":{"accountName":"9999080353-00001",
        "message":"QUJD","deviceIds":[{"id":"490154203237518","kind":"IMEI"},
        {"id":"311480852590999","kind":"IMSI"},{"id":"9998501090","kind":"MDN"},
        {"id":"99948000004347398194","kind":"ICCID"}]}},
      "callbackCount":1,"maxCallbackThreshold":4}"#
      .to_string()
  }

  fn delivery_body(status: &str, reason: Option<&str>) -> String {
    let reason = reason.map_or(String::new(), |r| format!(r#""reason":"{r}","#));
    format!(
      r#"{{"username":"user","password":"pwd","requestId":"aeb0ed2f",
        "deviceIds":[{{"id":"490154203237518","kind":"IMEI"}}],
        "niddResponse":{{"niddMTDeliveryResponse":{{"accountName":"9999080353-00001",{reason}
          "deviceIds":[{{"id":"490154203237518","kind":"Imei"}},
          {{"id":"99948000005795977263","kind":"ICCID"}}]}}}},
        "status":"{status}","callbackCount":1,"maxCallbackThreshold":4}}"#
    )
  }

  fn config_body(status: &str, reason: Option<&str>) -> String {
    let reason = reason.map_or(String::new(), |r| format!(r#""reason":"{r}","#));
    format!(
      r#"{{"username":"user name","password":"password","requestId":"595f5c44",
        "niddResponse":{{"niddConfigResponse":{{"accountName":"9992330389-00001",{reason}
          "deviceIds":[{{"id":"99962019000000000000000000000002","kind":"EID"}},
          {{"id":"490154203237518","kind":"imei"}}]}}}},
        "status":"{status}","callbackCount":1,"maxCallbackThreshold":4}}"#
    )
  }

  fn parse(body: &str) -> NiddCallback {
    serde_json::from_str(body).expect("documented callback parses")
  }

  fn id(kind: &str, value: &str) -> CarrierId {
    CarrierId {
      id: Some(value.to_string()),
      kind: kind.to_string(),
    }
  }

  fn uplink_with(inner: Vec<CarrierId>, top: Vec<CarrierId>) -> NiddCallback {
    NiddCallback {
      device_ids: top,
      status: None,
      nidd_response: NiddResponse::Uplink(NiddUplink {
        account_name: None,
        message: None,
        device_ids: inner,
      }),
    }
  }

  #[test]
  fn the_documented_uplink_parses() {
    let callback = parse(&uplink_body());
    assert_eq!(callback.kind(), "uplink");
    assert_eq!(callback.account_name(), Some("9999080353-00001"));
    assert_eq!(callback_imei(&callback).as_deref(), Some(IMEI));
    let NiddResponse::Uplink(uplink) = &callback.nidd_response else {
      panic!("uplink parsed as another variant");
    };
    assert_eq!(uplink.message.as_deref(), Some("QUJD"));
  }

  #[test]
  fn the_documented_delivery_reports_parse() {
    for (status, reason) in [
      ("Delivered", None),
      ("Queued", Some("Buffered, device not reachable")),
      ("DeliveryFailed", Some("unknown")),
    ] {
      let callback = parse(&delivery_body(status, reason));
      assert_eq!(callback.kind(), "delivery");
      assert_eq!(callback.status.as_deref(), Some(status));
      let NiddResponse::Delivery(report) = &callback.nidd_response else {
        panic!("delivery report parsed as another variant");
      };
      assert_eq!(report.reason.as_deref(), reason);
      assert_eq!(callback_imei(&callback).as_deref(), Some(IMEI));
      assert_eq!(callback_line(&callback), None);
    }
  }

  #[test]
  fn the_documented_configuration_results_parse() {
    let created = parse(&config_body("ConfigCreated", None));
    assert_eq!(created.kind(), "config");
    assert_eq!(created.status.as_deref(), Some("ConfigCreated"));
    assert!(created.device_ids.is_empty());
    assert_eq!(callback_imei(&created).as_deref(), Some(IMEI));

    let failed = parse(&config_body(
      "ConfigFailed",
      Some("Not CatM or NBIoT Device"),
    ));
    let NiddResponse::Config(report) = &failed.nidd_response else {
      panic!("configuration result parsed as another variant");
    };
    assert_eq!(report.reason.as_deref(), Some("Not CatM or NBIoT Device"));
  }

  #[test]
  fn a_callback_without_top_level_ids_or_a_count_parses() {
    let body = r#"{"requestId":"r","niddResponse":{"niddMONotificationResponse":
      {"accountName":"a","message":"AQ==","deviceIds":[{"kind":"IMSI"}]}}}"#;
    let callback = parse(body);
    assert!(callback.device_ids.is_empty());
    let auth: CallbackAuth = serde_json::from_str(body).unwrap();
    assert_eq!(auth.callback_count, None);
    assert_eq!(callback_imei(&callback), None);
  }

  #[test]
  fn an_unknown_variant_does_not_parse() {
    let body = r#"{"requestId":"r","niddResponse":{"niddSomethingElse":{"accountName":"a"}}}"#;
    assert!(serde_json::from_str::<NiddCallback>(body).is_err());
  }

  #[test]
  fn callback_auth_reads_the_request_id_and_attempt() {
    let auth: CallbackAuth = serde_json::from_str(&uplink_body()).unwrap();
    assert_eq!(auth.password.as_deref(), Some("pwd"));
    assert_eq!(
      auth.request_id.as_deref(),
      Some("a0fff7d6-6b30-45eb-84d7-0bc103d319c0")
    );
    assert_eq!(auth.callback_count, Some(1));

    // A body that is not a callback still names its attempt.
    let refused: CallbackAuth =
      serde_json::from_str(r#"{"requestId":"r","callbackCount":2,"niddResponse":7}"#).unwrap();
    assert_eq!(refused.callback_count, Some(2));

    let bare: CallbackAuth = serde_json::from_str("{}").unwrap();
    assert!(bare.password.is_none() && bare.request_id.is_none() && bare.callback_count.is_none());
  }

  #[test]
  fn the_previous_password_is_accepted_only_while_set() {
    assert_eq!(
      match_callback_password("new", "new", Some("old")),
      PasswordMatch::Current
    );
    assert_eq!(
      match_callback_password("old", "new", Some("old")),
      PasswordMatch::Previous
    );
    assert_eq!(
      match_callback_password("old", "new", None),
      PasswordMatch::Neither
    );
    assert_eq!(
      match_callback_password("other", "new", Some("old")),
      PasswordMatch::Neither
    );
    assert_eq!(
      match_callback_password("", "new", Some("old")),
      PasswordMatch::Neither
    );
    // Current wins when an operator left both secrets holding the same value.
    assert_eq!(
      match_callback_password("same", "same", Some("same")),
      PasswordMatch::Current
    );
  }

  #[test]
  fn a_parse_error_line_never_quotes_the_value() {
    let body = r#"{"requestId":"r","deviceIds":[{"id":490154203237518,"kind":"IMEI"}],
      "niddResponse":{"niddConfigResponse":{}}}"#;
    let Err(error) = serde_json::from_str::<NiddCallback>(body) else {
      panic!("a numeric IMEI parsed");
    };
    // The Display is what must stay out of the logs.
    assert!(error.to_string().contains("490154203237518"));

    let line = parse_error_line("nidd_cb parse=callback", &error);
    assert!(line.starts_with("nidd_cb parse=callback category=data column="));
    assert!(!line.contains("4901542"));
    assert!(!line.contains("37518"));
  }

  #[test]
  fn imei_key_normalizes_the_three_lengths() {
    assert_eq!(imei_key(IMEI).as_deref(), Some(IMEI));
    assert_eq!(imei_key(" 490154203237518 ").as_deref(), Some(IMEI));
    assert_eq!(imei_key("49015420323751").as_deref(), Some(IMEI));
    assert_eq!(imei_key("4901542032375107").as_deref(), Some(IMEI));
  }

  #[test]
  fn imei_key_refuses_a_bad_check_digit_and_junk() {
    assert_eq!(imei_key("490154203237519"), None);
    assert_eq!(imei_key("4901542032375"), None);
    assert_eq!(imei_key("49015420323751800"), None);
    assert_eq!(imei_key("49015420323751a"), None);
    assert_eq!(imei_key("49-015420-323751-8"), None);
    assert_eq!(imei_key(""), None);
  }

  #[test]
  fn callback_imei_takes_any_case_inner_list_first() {
    for kind in ["IMEI", "imei", "Imei"] {
      let inner = uplink_with(vec![id(kind, IMEI)], vec![]);
      assert_eq!(callback_imei(&inner).as_deref(), Some(IMEI));
      let top = uplink_with(vec![], vec![id(kind, IMEI)]);
      assert_eq!(callback_imei(&top).as_deref(), Some(IMEI));
    }

    let other = "353456789012348";
    assert!(capsules::imei_is_valid(other));
    let both = uplink_with(vec![id("IMEI", IMEI)], vec![id("IMEI", other)]);
    assert_eq!(callback_imei(&both).as_deref(), Some(IMEI));

    let unusable_inner = uplink_with(vec![id("IMEI", "junk")], vec![id("IMEI", other)]);
    assert_eq!(callback_imei(&unusable_inner).as_deref(), Some(other));

    let none = uplink_with(vec![id("MDN", "9998501090")], vec![]);
    assert_eq!(callback_imei(&none), None);
  }

  #[test]
  fn callback_line_takes_the_iccid_before_the_imsi_from_the_inner_list() {
    let both = uplink_with(
      vec![
        id("imsi", "311480852590999"),
        id("Iccid", "89148000004347398194"),
      ],
      vec![],
    );
    assert_eq!(
      callback_line(&both).as_deref(),
      Some("89148000004347398194")
    );

    let imsi_only = uplink_with(vec![id("IMSI", "311480852590999")], vec![]);
    assert_eq!(
      callback_line(&imsi_only).as_deref(),
      Some("311480852590999")
    );

    let top_only = uplink_with(vec![], vec![id("ICCID", "89148000004347398194")]);
    assert_eq!(callback_line(&top_only), None);

    let unusable = uplink_with(vec![id("ICCID", "8914\r\nX")], vec![]);
    assert_eq!(callback_line(&unusable), None);
  }

  #[test]
  fn only_a_listed_organization_may_create() {
    let org = uuid::Uuid::parse_str("b30f82fd-a437-481b-9522-e52976022858").unwrap();
    assert!(org_listed("b30f82fd-a437-481b-9522-e52976022858", &org));
    assert!(org_listed(
      " 5bdd10e2-e079-48f0-8a81-49798d55e2f9 , B30F82FD-A437-481B-9522-E52976022858",
      &org
    ));
    assert!(!org_listed("", &org));
    assert!(!org_listed(
      "not-a-uuid, 5bdd10e2-e079-48f0-8a81-49798d55e2f9",
      &org
    ));
  }

  #[test]
  fn the_object_name_carries_the_imei() {
    assert_eq!(nidd_object_name(IMEI), "nidd:imei:490154203237518");
  }

  #[test]
  fn every_uplink_type_decodes() {
    assert_eq!(decode_uplink(&[]), Uplink::Empty);
    assert_eq!(decode_uplink(b"\x017\n{}"), Uplink::Telemetry(b"{}"));
    assert_eq!(decode_uplink(&[0x02, b'{']), Uplink::ShadowReport(b"{"));
    assert_eq!(decode_uplink(&[0x04, 1, 2]), Uplink::Hello(&[1, 2]));
    assert_eq!(decode_uplink(b"\x039\nc\x01"), Uplink::Log(b"c\x01"));
    assert_eq!(decode_uplink(&[0x05, b'0']), Uplink::FotaRequest(b"0"));
    assert_eq!(decode_uplink(&[0x06]), Uplink::Unknown(0x06));
    assert_eq!(decode_uplink(&[0x81]), Uplink::Unknown(0x81));
  }

  #[test]
  fn log_pauses_with_ingest_and_bills_nothing() {
    assert!(is_ingest(FRAME_TELEMETRY) && is_ingest(FRAME_SHADOW_REPORT) && is_ingest(FRAME_LOG));
    assert!(!is_ingest(FRAME_HELLO) && !is_ingest(0x06));
    // Unbilled by decision: changing this is a pricing change, not a code fix.
    assert_eq!(NIDD_LOG_BILLED_MESSAGES, 0);
  }

  #[test]
  fn a_fota_request_is_not_ingest_so_firmware_flows_while_paused() {
    assert!(!is_ingest(FRAME_FOTA_REQ));
    // Unbilled by decision, and a paused account still draws chunks: changing this bills it.
    assert_eq!(NIDD_FOTA_BILLED_MESSAGES, 0);
  }

  #[test]
  fn a_fota_request_decodes_as_the_device_writes_it() {
    let frame = b"\x050123456789abcdef 1280 1280\n";
    assert_eq!(frame.len(), 28);
    let Uplink::FotaRequest(body) = decode_uplink(frame) else {
      panic!("a FOTA_REQ decoded as another type");
    };
    let request = FotaRequest {
      sha16: "0123456789abcdef",
      offset: 1280,
      len: 1280,
    };
    assert_eq!(decode_fota_request(body), Some(request));
    // The widest the device sends, 31 bytes with the type byte.
    let widest = decode_fota_request(b"ffffffffffffffff 2097151 5120\n").unwrap();
    assert_eq!((widest.offset, widest.len), (2_097_151, 5120));
    assert_eq!(
      decode_fota_request(b"0000000000000000 0 1\n")
        .unwrap()
        .offset,
      0
    );
  }

  #[test]
  fn a_malformed_fota_request_decodes_to_nothing() {
    for body in [
      &b""[..],
      b"\n",
      b"0123456789abcdef 0 1280",
      b"0123456789abcdef 0 1280\n\n",
      b"0123456789abcde 0 1280\n",
      b"0123456789abcdef0 0 1280\n",
      b"0123456789ABCDEF 0 1280\n",
      b"0123456789abcdeg 0 1280\n",
      b"0123456789abcdef 12345678 1280\n",
      b"0123456789abcdef 0 12345678\n",
      b"0123456789abcdef 0 0\n",
      b"0123456789abcdef  0 1280\n",
      b"0123456789abcdef 0 1280 \n",
      b"0123456789abcdef 0\n",
      b"0123456789abcdef 0 1280 7\n",
      b"0123456789abcdef +0 1280\n",
      b"0123456789abcdef 0 1280\r\n",
      b"0123456789abcdef 0\n1280\n",
    ] {
      assert_eq!(decode_fota_request(body), None, "{body:?}");
    }
  }

  #[test]
  fn a_nidd_device_is_served_no_image_over_its_cap() {
    let cap = NIDD_FOTA_MAX_IMAGE_BYTES;
    assert_eq!(fota_total(1), Some(1));
    assert_eq!(fota_total(i64::from(cap)), Some(cap));
    assert_eq!(fota_total(i64::from(cap) + 1), None);
    assert_eq!(fota_total(capsules::MAX_FIRMWARE_BYTES as i64), None);
    assert_eq!(fota_total(0), None);
    assert_eq!(fota_total(-1), None);
  }

  #[test]
  fn a_fota_span_stops_at_four_chunks_and_the_end() {
    assert_eq!(fota_span(0, 1280, 1285), Some(1280));
    assert_eq!(fota_span(1280, 1280, 1285), Some(5));
    assert_eq!(fota_span(0, 5120, 300_000), Some(5120));
    assert_eq!(fota_span(0, 9_999_999, 300_000), Some(5120));
    assert_eq!(fota_span(1, 1, 2), Some(1));
    // An offset at or past the end is not inside the image.
    assert_eq!(fota_span(1285, 1280, 1285), None);
    assert_eq!(fota_span(9_999_999, 1, 1285), None);
  }

  #[test]
  fn fota_none_names_the_image_by_its_first_32_bits() {
    assert_eq!(fota_none_arg("0123456789abcdef"), 0x0123_4567);
    assert_eq!(fota_none_arg(&"f".repeat(64)), u32::MAX);
    assert_eq!(fota_none_arg("0000000"), 0);
    assert_eq!(fota_none_arg("0123456z89abcdef"), 0);
  }

  /// The table docs/api.md and `~/pigeon`'s tests share, so the C encoder and this decoder agree
  /// byte for byte.
  fn cobs_golden_vectors() -> Vec<(Vec<u8>, Vec<u8>)> {
    let run = |from: u8, to: u8| (from..=to).collect::<Vec<u8>>();
    let join = |parts: &[&[u8]]| parts.concat();
    vec![
      (vec![0x00], vec![0x01, 0x01]),
      (vec![0x00, 0x00], vec![0x01, 0x01, 0x01]),
      (vec![0x00, 0x11, 0x00], vec![0x01, 0x02, 0x11, 0x01]),
      (
        vec![0x11, 0x22, 0x00, 0x33],
        vec![0x03, 0x11, 0x22, 0x02, 0x33],
      ),
      (
        vec![0x11, 0x22, 0x33, 0x44],
        vec![0x05, 0x11, 0x22, 0x33, 0x44],
      ),
      (
        vec![0x11, 0x00, 0x00, 0x00],
        vec![0x02, 0x11, 0x01, 0x01, 0x01],
      ),
      (run(0x01, 0xfe), join(&[&[0xff], &run(0x01, 0xfe)])),
      (run(0x00, 0xfe), join(&[&[0x01, 0xff], &run(0x01, 0xfe)])),
      (
        run(0x01, 0xff),
        join(&[&[0xff], &run(0x01, 0xfe), &[0x02, 0xff]]),
      ),
      (
        join(&[&run(0x02, 0xff), &[0x00]]),
        join(&[&[0xff], &run(0x02, 0xff), &[0x01, 0x01]]),
      ),
      (
        join(&[&run(0x03, 0xff), &[0x00, 0x01]]),
        join(&[&[0xfe], &run(0x03, 0xff), &[0x02, 0x01]]),
      ),
    ]
  }

  #[test]
  fn cobs_decodes_the_golden_vectors() {
    for (plain, encoded) in cobs_golden_vectors() {
      assert!(!encoded.contains(&0));
      assert_eq!(cobs_decode(&encoded), Some(plain), "{encoded:02x?}");
    }
  }

  #[test]
  fn cobs_encodes_the_golden_vectors() {
    for (plain, encoded) in cobs_golden_vectors() {
      assert_eq!(cobs_encode(&plain), encoded, "{plain:02x?}");
    }
    assert_eq!(cobs_encode(&[]), vec![0x01]);
  }

  #[test]
  fn cobs_round_trips_within_its_bound() {
    // A fixed xorshift, so a failure names the same input on every run.
    let mut state: u32 = 0x9e37_79b9;
    let mut next = || {
      state ^= state << 13;
      state ^= state >> 17;
      state ^= state << 5;
      state
    };
    let mut inputs = vec![vec![0u8; 1280], vec![0xff; 1280], vec![0u8; 1], Vec::new()];
    for round in 0..500 {
      let len = (next() % 1280) as usize + 1;
      // Half mostly zeros, half mostly nonzero, so both long runs and dense zeros appear.
      let input = (0..len)
        .map(|_| match (round % 2, next() % 4) {
          (0, 0) | (1, 0..=2) => (next() % 255 + 1) as u8,
          _ => 0,
        })
        .collect();
      inputs.push(input);
    }
    for input in &inputs {
      let encoded = cobs_encode(input);
      assert!(!encoded.contains(&0), "{} bytes", input.len());
      assert!(encoded.len() <= input.len() + input.len() / 254 + 1);
      assert_eq!(cobs_decode(&encoded).as_ref(), Some(input));
    }
    assert!(cobs_encode(&vec![0xff; 1280]).len() <= 1286);
  }

  #[test]
  fn cobs_refuses_a_zero_and_an_overrun() {
    for encoded in [
      &[0x00][..],
      &[0x03, 0x11, 0x00],
      &[0x02, 0x11, 0x00, 0x01],
      &[0x03, 0x11],
      &[0x05, 0x11, 0x22, 0x33],
      &[0xff, 0x01],
    ] {
      assert_eq!(cobs_decode(encoded), None, "{encoded:02x?}");
    }
    assert_eq!(cobs_decode(&[]), Some(Vec::new()));
  }

  #[test]
  fn log_decodes_by_its_encoding_byte() {
    assert_eq!(
      decode_log(b"c\x03\x11\x22\x02\x33"),
      Some(vec![0x11, 0x22, 0x00, 0x33])
    );
    assert_eq!(decode_log(b"r\x11\x00\x33"), Some(vec![0x11, 0x00, 0x33]));
    // No records, an unknown or missing encoding, and COBS that does not decode.
    for body in [
      &b""[..],
      b"c",
      b"r",
      b"x\x01",
      b"C\x02\x11",
      b"c\x03\x11",
      b"c\x00",
    ] {
      assert_eq!(decode_log(body), None, "{body:02x?}");
    }
  }

  #[test]
  fn log_decodes_after_its_sequence() {
    let frame = b"\x0342\nc\x05\x11\x22\x33\x44";
    assert_eq!(decode_uplink(frame), Uplink::Log(b"c\x05\x11\x22\x33\x44"));
    assert_eq!(
      decode_log(b"c\x05\x11\x22\x33\x44"),
      Some(vec![0x11, 0x22, 0x33, 0x44])
    );
    assert_eq!(decode_uplink(b"\x034294967295\n"), Uplink::Log(b""));
  }

  #[test]
  fn log_with_a_bad_sequence_is_a_bad_header() {
    for frame in [
      &b"\x03c\x02\x11"[..],
      b"\x03",
      b"\x03\nc\x02\x11",
      b"\x034294967296\nc\x02\x11",
      b"\x0312345678901\nc\x02\x11",
      b"\x03+7\nc\x02\x11",
      b"\x03-1\nc\x02\x11",
      b"\x037 c\x02\x11",
      b"\x037\r\nc\x02\x11",
      b"\x037",
    ] {
      assert_eq!(decode_uplink(frame), Uplink::BadHeader, "{frame:?}");
    }
  }

  #[test]
  fn a_telemetry_sequence_header_is_parsed_as_the_device_writes_it() {
    for (frame, body) in [
      (&b"\x010\n{}"[..], &b"{}"[..]),
      (b"\x014294967295\n{}", b"{}"),
      (b"\x010000000001\n{}", b"{}"),
      (b"\x0142\n", b""),
    ] {
      assert_eq!(decode_uplink(frame), Uplink::Telemetry(body));
    }
    // No header, as a build before the sequence sends; no digits; past a u32; eleven digits; a
    // sign; the wrong separator; no newline at all.
    for frame in [
      &b"\x01{}"[..],
      b"\x01",
      b"\x01\n{}",
      b"\x014294967296\n{}",
      b"\x0112345678901\n{}",
      b"\x01+7\n{}",
      b"\x01-1\n{}",
      b"\x017 {}",
      b"\x017\r\n{}",
      b"\x017",
    ] {
      assert_eq!(decode_uplink(frame), Uplink::BadHeader, "{frame:?}");
    }
  }

  #[test]
  fn the_documented_telemetry_frame_decodes_to_its_body() {
    let body = concat!(
      r#"{"reports":[{"age_secs":600,"metrics":{"uptime_s":"85800","rsrp":"-97","#,
      r#""batt_mv":"3712","temp_c":"21.5"}},{"age_secs":300,"metrics":{"uptime_s":"86100","#,
      r#""rsrp":"-98","batt_mv":"3711","temp_c":"21.4"}},{"age_secs":0,"metrics":{"#,
      r#""uptime_s":"86400","rsrp":"-97","batt_mv":"3711","temp_c":"21.4"}}]}"#
    );
    let mut frame = b"\x013141592653\n".to_vec();
    frame.extend_from_slice(body.as_bytes());
    assert_eq!(frame.len(), 305);
    assert_eq!(decode_uplink(&frame), Uplink::Telemetry(body.as_bytes()));
    assert_eq!(dedupe_key("r", &frame), "r:4de851f1be23b5ba");
    assert!(serde_json::from_str::<capsules::TelemetryReportBody>(body).is_ok());
  }

  /// The fixture key docs/api.md's exact bytes use: 16 zero bytes, never a real key.
  const FIXTURE_KEY: [u8; NIDD_CLAIM_KEY_BYTES] = [0; NIDD_CLAIM_KEY_BYTES];

  /// HMAC-SHA256 on the host target, so the tests reach a whole signed frame; dovecote itself
  /// signs through WebCrypto.
  fn hmac_sha256(key: &[u8], message: &[u8]) -> Vec<u8> {
    let mut block = [0u8; 64];
    block[..key.len()].copy_from_slice(key);
    let pad = |byte: u8| block.map(|k| k ^ byte);
    let inner = Sha256::new()
      .chain_update(pad(0x36))
      .chain_update(message)
      .finalize();
    Sha256::new()
      .chain_update(pad(0x5c))
      .chain_update(inner)
      .finalize()
      .to_vec()
  }

  fn signed(key: &[u8; NIDD_CLAIM_KEY_BYTES], mut frame: Vec<u8>) -> Vec<u8> {
    let mac = hmac_sha256(key, &frame);
    push_tag(&mut frame, &mac).unwrap();
    frame
  }

  fn shadow(target_version: i32, current_version: i32, config: &str) -> PigeonShadow {
    PigeonShadow {
      target_version,
      current_version,
      target_config: JsonString::new(config.to_string()).unwrap(),
      ..Default::default()
    }
  }

  #[test]
  fn the_host_hmac_matches_rfc_4231() {
    // RFC 4231 test case 2.
    let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
    let hex: Vec<u8> = mac.iter().flat_map(|&b| hex_pair(b)).collect();
    assert_eq!(
      hex,
      b"5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
  }

  #[test]
  fn the_shadow_frame_matches_the_documented_bytes() {
    let frame = shadow_frame(&shadow(8, 7, r#"{"telemetry_interval":900,"log":true}"#));
    let mut expected = b"\x818 7\n".to_vec();
    expected.extend_from_slice(br#"{"telemetry_interval":900,"log":true}"#);
    assert_eq!(frame, expected);

    let whole = signed(&FIXTURE_KEY, frame);
    assert_eq!(whole.len(), 58);
    assert_eq!(&whole[42..], b"73ce8de7d438f541");
  }

  #[test]
  fn the_status_frames_match_the_documented_bytes() {
    for (code, arg, expected) in [
      (STATUS_STORED, 7, &b"\x820 7\ndb37ac5430ae1394"[..]),
      (
        STATUS_PAUSED,
        NIDD_PAUSED_HOLD_SECS,
        &b"\x821 3600\n1c273dd5d282365a"[..],
      ),
      (STATUS_UNCLAIMED, 0, &b"\x822 0\nedba557d1f9f3445"[..]),
      (STATUS_UNCLAIMED, 1, &b"\x822 1\n6e3162e1b9f30649"[..]),
      (
        STATUS_FOTA_NONE,
        fota_none_arg("0123456789abcdef"),
        &b"\x823 19088743\n9c9b89ac0a3b153f"[..],
      ),
    ] {
      assert_eq!(signed(&FIXTURE_KEY, status_frame(code, arg)), expected);
    }
  }

  #[test]
  fn the_fota_chunk_frame_matches_the_documented_bytes() {
    // The final chunk of a 1285-byte image, NULs leading, inside and trailing.
    let frame = fota_chunk_frame(
      "0123456789abcdef",
      1280,
      1285,
      &[0x00, 0x00, 0x11, 0xff, 0x00],
    );
    let mut expected = b"\x840123456789abcdef 1280 1285\n".to_vec();
    expected.extend_from_slice(&[0x01, 0x01, 0x03, 0x11, 0xff, 0x01]);
    assert_eq!(frame, expected);

    let whole = signed(&FIXTURE_KEY, frame);
    assert_eq!(whole.len(), 50);
    assert_eq!(&whole[34..], b"1f5dafe6d697f0c6");
  }

  #[test]
  fn the_widest_fota_chunk_fits_one_downlink() {
    let chunk = [0xffu8; NIDD_FOTA_CHUNK_BYTES as usize];
    let total = NIDD_FOTA_MAX_IMAGE_BYTES;
    let frame = fota_chunk_frame(
      "ffffffffffffffff",
      total - NIDD_FOTA_CHUNK_BYTES,
      total,
      &chunk,
    );
    assert_eq!(frame.len(), 1 + NIDD_FOTA_HEADER_MAX + 1286);
    let whole = signed(&[0xff; NIDD_CLAIM_KEY_BYTES], frame);
    assert_eq!(whole.len(), 1336);
    assert!(whole.len() <= NIDD_MAX_FRAME_BYTES);
    assert!(!whole.contains(&0));
  }

  #[test]
  fn a_hello_carries_the_claim_key_as_hex() {
    let mut frame = vec![FRAME_HELLO];
    frame.extend_from_slice(b"00000000000000000000000000000000");
    assert_eq!(frame.len(), 33);
    let Uplink::Hello(body) = decode_uplink(&frame) else {
      panic!("a HELLO decoded as another type");
    };
    assert_eq!(hello_key(body), Some(FIXTURE_KEY));
    assert_eq!(
      hello_key(b"00112233445566778899aabbccddeeff").map(|key| key[15]),
      Some(0xff)
    );

    // The retired raw form, a short key and junk claim nothing.
    assert_eq!(hello_key(&[0u8; 16]), None);
    assert_eq!(hello_key(b"00112233445566778899aabbccddeef"), None);
    assert_eq!(hello_key(b"00112233445566778899aabbccddeeg0"), None);
  }

  #[test]
  fn no_platform_frame_holds_two_adjacent_nul_bytes() {
    let keys = [
      FIXTURE_KEY,
      [0xff; NIDD_CLAIM_KEY_BYTES],
      *b"0123456789abcdef",
    ];
    let versions = [i32::MIN, -1, 0, 1, 7, 255, 256, 65_535, 65_536, i32::MAX];
    let configs = [r#"{}"#, r#"{"log":false}"#, r#"{"nul":"\u0000","n":0}"#];
    let args = [0, 1, 7, 256, 3600, 65_536, u32::MAX];
    let mut frames = Vec::new();
    for key in &keys {
      for &target in &versions {
        for &current in &versions {
          for config in configs {
            frames.push(signed(key, shadow_frame(&shadow(target, current, config))));
          }
        }
      }
      for chunk in [&[0u8; 1280][..], &[0, 0, 0x11, 0xff, 0], &[0], &[0xff; 254]] {
        frames.push(signed(
          key,
          fota_chunk_frame("0000000000000000", 0, 1285, chunk),
        ));
      }
      for code in [
        STATUS_STORED,
        STATUS_PAUSED,
        STATUS_UNCLAIMED,
        STATUS_FOTA_NONE,
        u8::MAX,
      ] {
        for arg in args {
          frames.push(signed(key, status_frame(code, arg)));
        }
      }
    }
    for frame in &frames {
      assert!(!frame.windows(2).any(|pair| pair == [0, 0]));
      assert!(!frame.contains(&0), "a NUL-free frame cannot hold two");
    }
  }

  #[test]
  fn the_shadow_header_fits_its_budget() {
    let widest = shadow_frame(&shadow(i32::MAX, i32::MAX, "{}"));
    assert_eq!(widest.len(), 1 + NIDD_SHADOW_HEADER_MAX + 2);
    let widest = status_frame(u8::MAX, u32::MAX);
    assert_eq!(widest.len(), 1 + NIDD_STATUS_HEADER_MAX);

    assert_eq!(
      shadow_config_cap(i32::MAX, i32::MAX),
      capsules::NIDD_MAX_TARGET_CONFIG_BYTES
    );
    assert_eq!(shadow_config_cap(8, 7), 1358 - 1 - 4 - 16);
    assert_eq!(shadow_config_cap(10, 10), 1358 - 1 - 6 - 16);
    assert_eq!(shadow_config_cap(1, -5), shadow_config_cap(1, 0));

    // A config at the cap makes a frame of exactly the frame limit.
    let config = format!(
      r#"{{"pad":"{}"}}"#,
      "x".repeat(shadow_config_cap(8, 8) - 10)
    );
    let whole = signed(&FIXTURE_KEY, shadow_frame(&shadow(8, 8, &config)));
    assert_eq!(whole.len(), NIDD_MAX_FRAME_BYTES);
  }

  #[test]
  fn a_claim_key_decodes_from_hex() {
    let key = claim_key_bytes("00112233445566778899aabbccddeeff").unwrap();
    assert_eq!(key[0], 0x00);
    assert_eq!(key[9], 0x99);
    assert_eq!(key[15], 0xff);
    assert_eq!(
      claim_key_bytes("00112233445566778899AABBCCDDEEFF"),
      Some(key)
    );
    assert_eq!(claim_key_bytes("00112233445566778899aabbccddeef"), None);
    assert_eq!(claim_key_bytes("00112233445566778899aabbccddeeg0"), None);
  }

  #[test]
  fn the_dedupe_key_is_the_request_id_and_a_digest_prefix() {
    // SHA-256("ABC") begins b5d4045c3f466fa9.
    assert_eq!(dedupe_key("req", b"ABC"), "req:b5d4045c3f466fa9");
    assert_ne!(dedupe_key("req", b"ABD"), dedupe_key("req", b"ABC"));
    assert_ne!(dedupe_key("other", b"ABC"), dedupe_key("req", b"ABC"));
  }

  #[test]
  fn a_frame_delivered_twice_is_known_by_its_digest_alone() {
    let first = b"\x0117\n{\"laps\":\"1\"}";
    let next_send = b"\x0118\n{\"laps\":\"1\"}";
    let mut row = NiddRow::default();
    row.remember(dedupe_key("request-a", first), true);

    let redelivered = dedupe_key("request-b", first);
    assert!(!row.has_seen(&redelivered));
    assert!(row.has_seen_frame(&redelivered));
    // The same readings sent again carry the next sequence, so they are a new frame.
    assert!(!row.has_seen_frame(&dedupe_key("request-c", next_send)));
    assert!(!row.has_seen_frame(&dedupe_key("request-a", b"\x0117\n{}")));
    // A request id holding a colon cannot shift the digest half.
    let mut odd = NiddRow::default();
    odd.remember(dedupe_key("a:b", first), true);
    assert!(odd.has_seen_frame(&redelivered));
  }

  #[test]
  fn has_seen_frame_matches_a_log_redelivery() {
    let first = b"\x0317\nc\x03\x11\x22";
    let next_send = b"\x0318\nc\x03\x11\x22";
    let mut row = NiddRow::default();
    row.remember(dedupe_key("request-a", first), true);

    assert!(row.has_seen_frame(&dedupe_key("request-b", first)));
    // The same records sent again carry the next sequence, so they are a new frame.
    assert!(!row.has_seen_frame(&dedupe_key("request-c", next_send)));
  }

  #[test]
  fn a_frame_dropped_as_unclaimed_is_judged_on_its_next_delivery() {
    let frame = b"\x0117\n{\"laps\":\"1\"}";
    let unclaimed = dedupe_key("request-a", frame);
    let mut written = NiddRow::default();
    written.remember(unclaimed.clone(), false);
    // Read back through the table's JSON text, as the next uplink reads it.
    let mut row: NiddRow = NiddSqlRow {
      claimed_at: None,
      line_id: None,
      awaiting_version: 0,
      pushed_version: 0,
      pushed_at: 0,
      notice_at: 0,
      seen: written.seen_json(),
    }
    .into();

    // ThingSpace's retry of that callback is still a duplicate.
    assert!(row.has_seen(&unclaimed));
    // Nothing judged the frame, so its delivery under another request id is not a repeat.
    let after_claim = dedupe_key("request-b", frame);
    assert!(!row.has_seen(&after_claim));
    assert!(!row.has_seen_frame(&after_claim));

    // Once a delivery settles the send, every later one is a repeat.
    row.remember(after_claim.clone(), true);
    assert!(row.has_seen_frame(&dedupe_key("request-c", frame)));
    assert!(row.has_seen(&unclaimed) && row.has_seen(&after_claim));
  }

  #[test]
  fn remember_keeps_the_newest_sixty_four() {
    let mut row = NiddRow::default();
    for i in 0..70 {
      row.remember(i.to_string(), true);
    }
    assert_eq!(row.seen.len(), 64);
    assert_eq!(row.seen.first().map(String::as_str), Some("6"));
    assert!(row.has_seen("69") && !row.has_seen("5"));

    let stored: NiddRow = NiddSqlRow {
      claimed_at: None,
      line_id: None,
      awaiting_version: 0,
      pushed_version: 0,
      pushed_at: 0,
      notice_at: 0,
      seen: row.seen_json(),
    }
    .into();
    assert_eq!(stored.seen, row.seen);
  }

  #[test]
  fn a_retry_waits_for_the_attempt_storing_its_key() {
    use futures::FutureExt;

    let in_flight = NiddInFlight::default();
    assert!(in_flight.wait("k").is_none());
    in_flight.claim("k");
    let (same, mut first) = in_flight.wait("k").expect("an attempt is storing k");
    assert!(same);
    let (_, second) = in_flight.wait("k").expect("an attempt is storing k");
    assert!(in_flight.wait("other").is_none());
    assert_eq!((&mut first).now_or_never(), None);

    in_flight.settle("k", false);
    assert_eq!(first.now_or_never(), Some(Ok(false)));
    assert_eq!(second.now_or_never(), Some(Ok(false)));
    assert!(in_flight.wait("k").is_none());

    in_flight.claim("k");
    let (_, third) = in_flight.wait("k").expect("an attempt is storing k");
    in_flight.settle("k", true);
    assert_eq!(third.now_or_never(), Some(Ok(true)));
    assert!(in_flight.wait("k").is_none());
  }

  #[test]
  fn a_second_delivery_waits_for_the_attempt_storing_its_frame() {
    use futures::FutureExt;

    let frame = b"\x0117\n{\"laps\":\"1\"}";
    let first = dedupe_key("request-a", frame);
    let second = dedupe_key("request-b", frame);
    let in_flight = NiddInFlight::default();
    let held = |key: &str| in_flight.wait(key).expect("the frame is in flight");
    in_flight.claim(&first);

    let (same, retry) = held(&first);
    assert!(same);
    let (same, mut redelivery) = held(&second);
    assert!(!same);
    // A request id holding a colon cannot shift the digest half.
    let (same, odd) = held(&dedupe_key("a:b", frame));
    assert!(!same);
    // The same readings sent again carry the next sequence, so they are a frame of their own.
    let next_send = dedupe_key("request-c", b"\x0118\n{\"laps\":\"1\"}");
    assert!(in_flight.wait(&next_send).is_none());
    assert_eq!((&mut redelivery).now_or_never(), None);

    in_flight.settle(&first, true);
    assert_eq!(retry.now_or_never(), Some(Ok(true)));
    assert_eq!(redelivery.now_or_never(), Some(Ok(true)));
    assert_eq!(odd.now_or_never(), Some(Ok(true)));
    assert!(in_flight.wait(&second).is_none());

    // After a failure, whichever copy claims next holds the frame for the rest.
    in_flight.claim(&second);
    let (same, _) = held(&first);
    assert!(!same);
  }

  #[test]
  fn an_unreadable_seen_list_reads_as_empty() {
    let row: NiddRow = NiddSqlRow {
      claimed_at: Some(1),
      line_id: None,
      awaiting_version: 0,
      pushed_version: 0,
      pushed_at: 0,
      notice_at: 0,
      seen: "not json".to_string(),
    }
    .into();
    assert!(row.seen.is_empty());
    assert_eq!(row.claimed_at, Some(1));
  }

  #[test]
  fn a_notice_goes_out_at_most_hourly() {
    let row = NiddRow {
      notice_at: 10_000,
      ..Default::default()
    };
    assert!(!notice_due(&row, 10_000));
    assert!(!notice_due(&row, 13_599));
    assert!(notice_due(&row, 13_600));
    assert!(notice_due(&NiddRow::default(), 10_000));
  }

  #[test]
  fn shadow_push_and_reply_truth_table() {
    let now = 1_000_000;
    let claimed = NiddRow {
      claimed_at: Some(1),
      awaiting_version: 8,
      ..Default::default()
    };

    // Never pushed: a dashboard write pushes it, and an uplink draws it.
    assert!(shadow_push_due(&claimed, now));
    assert!(shadow_reply_due(&claimed, now));

    // A dashboard write ten minutes after the last push is held, and the next uplink carries it.
    let held = NiddRow {
      pushed_version: 7,
      pushed_at: now - 600,
      ..claimed.clone()
    };
    assert!(!shadow_push_due(&held, now));
    assert!(shadow_push_due(&held, now - 600 + 900));
    assert!(shadow_reply_due(&held, now));

    // The newest version is out and inside its delivery window: nothing is sent twice.
    let in_flight = NiddRow {
      pushed_version: 8,
      pushed_at: now - NIDD_MT_DELIVERY_SECS,
      ..claimed.clone()
    };
    assert!(!shadow_push_due(&in_flight, now));
    assert!(!shadow_reply_due(&in_flight, now));

    // Past the window without the device confirming: the next uplink re-sends it, however soon,
    // and a dashboard write never does, however late.
    let lapsed = NiddRow {
      pushed_at: now - NIDD_MT_DELIVERY_SECS - 1,
      ..in_flight.clone()
    };
    assert!(shadow_reply_due(&lapsed, now));
    assert!(!shadow_push_due(&lapsed, now));
    assert!(!shadow_push_due(&lapsed, now + 86_400));

    // A delivery report said the in-flight push missed: the next uplink carries it at once, and
    // the missed push still holds a dashboard write back for its 15 minutes.
    let mut pending = in_flight.clone();
    assert!(pending.mark_pending());
    assert!(shadow_reply_due(&pending, now));
    assert!(!shadow_push_due(&pending, now));
    assert!(shadow_push_due(&pending, pending.pushed_at + 900));

    // A send that never reached ThingSpace: due again for both.
    let unsent = NiddRow {
      pushed_version: 0,
      pushed_at: 0,
      ..claimed.clone()
    };
    assert!(shadow_push_due(&unsent, now));
    assert!(shadow_reply_due(&unsent, now));

    // Unclaimed, or converged: never, and a converged device's telemetry draws nothing.
    for row in [
      NiddRow {
        claimed_at: None,
        ..lapsed.clone()
      },
      NiddRow {
        awaiting_version: 0,
        ..lapsed
      },
    ] {
      assert!(!shadow_push_due(&row, now));
      assert!(!shadow_reply_due(&row, now));
    }
    let mut converged = NiddRow::default();
    assert!(!converged.mark_pending());
    assert_eq!(converged, NiddRow::default());
  }

  #[test]
  fn only_a_failed_or_buffered_delivery_counts_as_missed() {
    assert!(delivery_missed(Some("DeliveryFailed")));
    assert!(delivery_missed(Some("Queued")));
    assert!(!delivery_missed(Some("Delivered")));
    assert!(!delivery_missed(Some("ConfigFailed")));
    assert!(!delivery_missed(None));
  }
}
