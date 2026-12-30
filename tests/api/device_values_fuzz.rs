//! Rules for the data items a sign polls for, `GET /device/pigeons/:id/values`.
//!
//! Each rule has a customer of its own, because it creates pigeons and the free plan stops at ten.

use std::collections::BTreeMap;

use proptest::prelude::*;
use rstest::rstest;
use serde_json::{Map, Value, json};
use support::device::{basic, wrong_token};
use support::fuzz::{json_object, same, without_nul};
use support::{Customer, Timed, fuzz, new_customer, new_pigeon, timed};

/// Whatever the owner puts in a config, the sign is served its items, in both formats alike.
#[rstest]
fn the_items_the_owner_sets_are_the_items_served(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let sign = new_pigeon(&new_customer);

  let object = || json_object().prop_map(without_nul);
  fuzz(&(object(), object()), |(items, others)| {
    let named = |(name, value): (&String, &Value)| (format!("item.{name}"), value.clone());
    let items = items.as_object().expect("an object");
    let mut config = others.as_object().expect("an object").clone();
    config.extend(items.iter().map(named));
    let sent = new_customer.send(
      "PUT",
      &format!("/pigeons/{}/shadow", sign.id),
      Some(&json!({ "target_config": config })),
    );
    prop_assert_eq!(sent.status, 200, "the status of the owner's change");
    let expected = served(items);

    let reply = sign.send("GET", "/values", None);
    prop_assert_eq!(reply.status, 200, "the status of the JSON");
    let version = sent.json()["target_version"].to_string();
    prop_assert_eq!(reply.header("x-target-version"), Some(version.as_str()));
    let json = reply.json();
    let json = json.as_object().expect("the answer is an object");
    prop_assert!(
      json.len() == expected.len()
        && expected.iter().all(|(name, value)| {
          let text = json.get(*name).and_then(Value::as_str);
          text.is_some_and(|text| is_written_as(value, text))
        }),
      "the JSON is {json:?}"
    );

    let reply = sign.send("GET", "/values?format=xml", None);
    prop_assert_eq!(reply.status, 200, "the status of the XML");
    let xml = read_items(&reply.text)
      .ok_or_else(|| TestCaseError::fail(format!("the XML cannot be read: {}", reply.text)))?;
    // Two names can become one where XML drops a character, so the lists are compared, not maps.
    let mut left: Vec<_> = expected.iter().collect();
    for (name, text) in &xml {
      let Some(place) = left.iter().position(|(expected, value)| {
        without_forbidden(expected) == *name
          && match value {
            Value::String(value) => without_forbidden(value) == *text,
            value => is_written_as(value, text),
          }
      }) else {
        return Err(TestCaseError::fail(format!(
          "the XML has {name:?}: {text:?}"
        )));
      };
      left.remove(place);
    }
    prop_assert!(left.is_empty(), "the XML lacks {left:?}");
    Ok(())
  });
}

/// A wrong token is refused in either form. The sign never made contact, so its owner would see it
/// if one had been let in.
#[rstest]
fn a_wrong_token_never_reads_the_values(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let sign = new_pigeon(&new_customer);
  let neighbour = new_pigeon(&new_customer);
  let as_owner = |route: &str| {
    let reply = new_customer.send("GET", &format!("/pigeons/{}{route}", sign.id), None);
    reply.expect_status(200).json()
  };
  let before = (as_owner(""), as_owner("/shadow"));
  assert_eq!(before.0["last_seen_at"], Value::Null);

  let user = prop::option::of("[ -9;-~]{0,12}");
  let format = prop::sample::select(vec!["json", "xml"]);
  fuzz(&(wrong_token(), user, format), |(wrong, user, format)| {
    let authorization = wrong.token(&sign, &neighbour).map(|token| match &user {
      Some(user) => basic(user, &token),
      None => format!("Bearer {token}"),
    });
    let headers: Vec<_> = authorization
      .iter()
      .map(|value| ("Authorization", value.as_str()))
      .collect();
    let reply = sign.send_as(&headers, "GET", &format!("/values?format={format}"), None);
    prop_assert_eq!(reply.status, 401);
    let after = (as_owner(""), as_owner("/shadow"));
    prop_assert!(after == before, "the refused poll changed the pigeon");
    Ok(())
  });
}

/// Whatever a sign appends to the address, the first `format` alone decides.
#[rstest]
fn any_query_is_answered_by_its_first_format(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let sign = new_pigeon(&new_customer);
  let word = || prop::collection::vec(any::<char>(), 0..6).prop_map(String::from_iter);
  let name = prop_oneof![
    2 => Just(String::from("format")),
    1 => Just(String::from("FORMAT")),
    2 => word(),
  ];
  let value = prop_oneof![
    2 => Just(String::from("json")),
    2 => Just(String::from("xml")),
    1 => word(),
  ];

  let query = prop::collection::vec((name, value), 0..4);
  // Escapes that stand for no character, as a careless sign might send.
  let broken = prop::option::of(prop::sample::select(vec!["%", "%zz", "x=%ff", "&&", "="]));
  fuzz(&(query, broken), |(query, broken)| {
    let mut parts: Vec<_> = query
      .iter()
      .map(|(name, value)| format!("{}={}", escaped(name), escaped(value)))
      .collect();
    parts.extend(broken.map(str::to_owned));
    let first = query.iter().find(|(name, _)| name == "format");
    let expected = match first.map(|(_, value)| value.as_str()) {
      None | Some("json") => (200, Some("application/json; charset=utf-8")),
      Some("xml") => (200, Some("application/xml; charset=utf-8")),
      Some(_) => (400, None),
    };

    let reply = sign.send("GET", &format!("/values?{}", parts.join("&")), None);

    prop_assert_eq!(reply.status, expected.0);
    if expected.1.is_some() {
      prop_assert_eq!(reply.header("content-type"), expected.1);
    }
    Ok(())
  });
}

/// The items to be served, by name: text, numbers and booleans that have a name.
fn served(items: &Map<String, Value>) -> BTreeMap<&str, &Value> {
  items
    .iter()
    .filter(|(name, value)| {
      !name.is_empty() && (value.is_string() || value.is_number() || value.is_boolean())
    })
    .map(|(name, value)| (name.as_str(), value))
    .collect()
}

/// Whether `text` is this item: a string as it is, anything else as JSON of the same value.
fn is_written_as(value: &Value, text: &str) -> bool {
  match value {
    Value::String(value) => value == text,
    value => serde_json::from_str(text).is_ok_and(|written| same(&written, value)),
  }
}

/// Text without the characters XML 1.0 forbids (its section 2.2, `Char`).
fn without_forbidden(text: &str) -> String {
  let allowed = |letter: &char| {
    matches!(letter, '\t' | '\n' | '\r' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}'
      | '\u{10000}'..='\u{10ffff}')
  };
  text.chars().filter(allowed).collect()
}

/// Reads the names and the texts out of a `<DataItems>` document, or `None` if it is not one.
fn read_items(xml: &str) -> Option<Vec<(String, String)>> {
  let mut rest = xml.strip_prefix(r#"<?xml version="1.0" encoding="UTF-8"?>"#)?;
  rest = rest.trim_start().strip_prefix("<DataItems>")?;
  let mut items = Vec::new();
  while let Some(item) = rest.trim_start().strip_prefix("<DataItem name=\"") {
    let (name, after) = item.split_once("\">")?;
    let (text, after) = after.split_once("</DataItem>")?;
    items.push((unescaped(name)?, unescaped(text)?));
    rest = after;
  }
  (rest.trim() == "</DataItems>").then_some(items)
}

/// Text with its references resolved, or `None` if it holds what an XML reader would refuse or
/// change: a bare `<`, `&` or quote, a tab or a line end not written as a reference, or a character
/// XML forbids.
fn unescaped(mut xml: &str) -> Option<String> {
  let mut text = String::new();
  while let Some(letter) = xml.chars().next() {
    if letter == '&' {
      let (reference, after) = xml[1..].split_once(';')?;
      text.push(match reference {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "#9" => '\t',
        "#10" => '\n',
        "#13" => '\r',
        _ => return None,
      });
      xml = after;
    } else {
      let bare = matches!(letter, '<' | '>' | '"' | '\'' | '\t' | '\n' | '\r');
      if bare || without_forbidden(letter.encode_utf8(&mut [0; 4])).is_empty() {
        return None;
      }
      text.push(letter);
      xml = &xml[letter.len_utf8()..];
    }
  }
  Some(text)
}

/// Text as a query carries it, with every byte but letters and digits written as `%XX`.
fn escaped(text: &str) -> String {
  let mut query = String::with_capacity(text.len() * 3);
  for byte in text.bytes() {
    if byte.is_ascii_alphanumeric() {
      query.push(char::from(byte));
    } else {
      query.push_str(&format!("%{byte:02X}"));
    }
  }
  query
}
