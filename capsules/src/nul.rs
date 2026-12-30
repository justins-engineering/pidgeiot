//! The check that refuses a NUL character in request text: Postgres stores one in neither `text`
//! nor `jsonb`, so it has to be caught before anything is written.

use serde::Serialize;

/// The body of the 400 that refuses it.
pub const NUL_REFUSED: &str = "Bad Request: text cannot contain a NUL character";

/// Whether any string or key in `payload`, at any depth, holds U+0000.
pub fn holds_nul<T: Serialize + ?Sized>(payload: &T) -> bool {
  serde_json::to_string(payload).is_ok_and(|json| json_holds_nul(&json))
}

/// Whether any string or key in valid JSON text holds U+0000. JSON can only write one as the
/// escape `\u0000`, so escapes are read in pairs: in `\\u0000` the backslash is the escaped one.
pub fn json_holds_nul(json: &str) -> bool {
  let mut rest = json;
  while let Some(at) = rest.find('\\') {
    let escape = &rest[at + 1..];
    if escape.starts_with("u0000") {
      return true;
    }
    rest = escape.get(1..).unwrap_or_default();
  }
  false
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::FlockConfigUpdateRequest;
  use serde_json::json;

  #[test]
  fn json_text_with_a_nul_is_found() {
    for json in [
      r#""\u0000""#,
      r#"{"a":"b\u0000c"}"#,
      r#"{"a\u0000":1}"#,
      r#"{"a":[1,{"b":["\u0000"]}]}"#,
      r#""\\\u0000""#,
      r#""\\u0000\u0000""#,
      r#""\n\u0000""#,
      r#"{"a":"\u0000","a":1}"#,
    ] {
      assert!(json_holds_nul(json), "{json}");
    }
  }

  #[test]
  fn json_text_without_a_nul_is_not() {
    for json in [
      "",
      "{}",
      r#""u0000""#,
      r#""\\u0000""#,
      r#""\\\\u0000""#,
      r#""\u005cu0000""#,
      r#""\u0001""#,
      r#""\u4e00""#,
      r#"{"a":0,"b":"\\"}"#,
    ] {
      assert!(!json_holds_nul(json), "{json}");
    }
  }

  #[test]
  fn a_payload_is_searched_in_its_strings_and_keys() {
    assert!(holds_nul("a\0"));
    assert!(holds_nul(&json!({ "a": [{ "b": "c\0" }] })));
    assert!(holds_nul(&json!({ "a": [{ "b\0": 1 }] })));
    assert!(holds_nul(&(1, Some("\0"))));
    assert!(!holds_nul(
      &json!({ "a\\u0000": ["\\u0000", "\u{1}", 0, null] })
    ));
    assert!(!holds_nul(&None::<String>));
  }

  #[test]
  fn a_field_left_out_when_empty_is_searched_when_filled() {
    let request = |adopt: &[&str]| FlockConfigUpdateRequest {
      target_config: json!({ "a": 1 }),
      adopt: adopt.iter().map(ToString::to_string).collect(),
      config_version: 1,
    };
    assert!(holds_nul(&request(&["a", "b\0"])));
    assert!(!holds_nul(&request(&["a", "b"])));
    assert!(!holds_nul(&request(&[])));
  }
}
