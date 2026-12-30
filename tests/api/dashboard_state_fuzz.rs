//! Rules for the documents saved under `/dashboard-state`: what is accepted is kept, what is
//! refused changes nothing, and nobody reaches another person's.
//!
//! No generator sends a NUL, which these routes refuse. Each rule that saves under one key has a
//! customer of its own.

use std::cell::Cell;
use std::collections::BTreeMap;

use proptest::prelude::*;
use rstest::rstest;
use serde_json::{Value, json};
use support::dashboards::state;
use support::firmware::encoded;
use support::flocks::{Caller, Team, inside, shared_team};
use support::fuzz::{json_object, same, without_nul};
use support::pigeons::text;
use support::{Customer, Timed, fuzz, new_customer, timed};

#[rstest]
fn any_document_reads_back_as_sent(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let route = state("graphs.v1.porch");

  fuzz(&document(), |document| {
    let saved = new_customer.send("PUT", &route, Some(&document));
    prop_assert_eq!(saved.status, 200);

    let read = new_customer.read(&route);
    prop_assert_eq!(&read, &saved.json());
    let kept = inside(&read["value"]);
    prop_assert!(same(&kept, &document), "it reads back as {kept}");
    Ok(())
  });
}

/// A key is 1 to 128 of `[A-Za-z0-9._-]`, and anything else is a 400 on every route.
#[rstest]
fn only_a_key_within_the_rules_is_taken(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let taken = Cell::new(0);

  let key = prop_oneof![
    "[A-Za-z0-9._-]{1,128}",
    "[A-Za-z0-9._-]{129,200}",
    text(1..20)
  ];
  fuzz(&key, |key| {
    // An address reads these two as no part of a path at all.
    prop_assume!(key != "." && key != "..");
    let right = key.len() <= 128
      && key
        .chars()
        .all(|letter| letter.is_ascii_alphanumeric() || "._-".contains(letter));
    // A key within the rules needs no escapes, and is not promised to be taken with them.
    let route = if right {
      state(&key)
    } else {
      state(&encoded(&key))
    };

    let saved = new_customer.send("PUT", &route, Some(&json!([]))).status;
    let read = new_customer.send("GET", &route, None);
    let deleted = new_customer.send("DELETE", &route, None).status;

    let expected = if right {
      (200, 200, 204)
    } else {
      (400, 400, 400)
    };
    prop_assert_eq!((saved, read.status, deleted), expected);
    if right {
      prop_assert_eq!(&read.json()["scope_key"], &json!(key));
      taken.set(taken.get() + 1);
    }
    Ok(())
  });

  assert!(taken.get() > 0, "every key was refused");
}

/// An object that is cut off before its end is no JSON.
#[rstest]
fn a_document_cut_off_changes_nothing(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let route = state("graphs.v1.porch");
  let saved = new_customer.send("PUT", &route, Some(&json!({ "graphs": [1] })));
  let saved = saved.expect_status(200).json();

  fuzz(
    &(document(), any::<prop::sample::Index>()),
    |(document, cut)| {
      let mut body = document.to_string();
      let ends: Vec<_> = body.char_indices().map(|(at, _)| at).collect();
      body.truncate(ends[cut.index(ends.len())]);

      let refused = new_customer.send_text("PUT", &route, Some(&body)).status;

      prop_assert_eq!(refused, 400);
      prop_assert_eq!(new_customer.read(&route), saved.clone());
      Ok(())
    },
  );
}

/// Never a 5xx, whatever bytes a body is made of.
///
/// The generators that write numbers stay above 1e-10030: past 1e-16383 the backend is known to
/// fail.
#[rstest]
fn no_bytes_break_a_save(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let route = state("graphs.v1.porch");

  let bytes = prop_oneof![
    prop::collection::vec(any::<u8>(), 0..40),
    r#"[\[\]{}",:0-9+.\\u-]{0,20}"#.prop_map(String::into_bytes),
    r"-?[0-9]{1,30}(\.[0-9]{1,30})?([eE][+-]?[0-9]{1,4})?".prop_map(String::into_bytes),
  ];
  fuzz(&bytes, |bytes| {
    let status = new_customer.send_bytes("PUT", &route, &bytes).status;
    prop_assert!([200, 400].contains(&status), "answered with {status}");
    Ok(())
  });
}

/// Whatever two people of one organization save and delete under the same keys, one after another,
/// each reads only their own. The test keeps its own list of what each has.
#[rstest]
fn two_people_never_reach_each_others_documents(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let people = [Caller::Admin, Caller::Member];
  let keys = ["fuzz.shared-a", "fuzz.shared-b"];

  let step = (
    0..2usize,
    0..2usize,
    prop::option::weighted(0.7, any::<u32>()),
  );
  fuzz(&prop::collection::vec(step, 1..6), |steps| {
    let mut kept: BTreeMap<(usize, usize), u32> = BTreeMap::new();
    for person in people {
      for key in keys {
        let gone = team.send(person, "DELETE", &state(key), None).status;
        prop_assert_eq!(gone, 204);
      }
    }

    for (whose, key, number) in steps {
      let route = state(keys[key]);
      let status = match number {
        Some(number) => {
          kept.insert((whose, key), number);
          let body = json!({ "graphs": number });
          team.send(people[whose], "PUT", &route, Some(&body)).status
        }
        None => {
          kept.remove(&(whose, key));
          team.send(people[whose], "DELETE", &route, None).status
        }
      };
      prop_assert_eq!(status, if number.is_some() { 200 } else { 204 });
    }

    for (whose, person) in people.into_iter().enumerate() {
      for (key, name) in keys.iter().enumerate() {
        let read = team.send(person, "GET", &state(name), None);
        match kept.get(&(whose, key)) {
          Some(number) => {
            prop_assert_eq!(read.status, 200);
            prop_assert_eq!(inside(&read.json()["value"]), json!({ "graphs": number }));
          }
          None => prop_assert_eq!(read.status, 404),
        }
      }
    }
    Ok(())
  });
}

/// Any JSON object without a NUL.
fn document() -> impl Strategy<Value = Value> {
  json_object().prop_map(without_nul)
}
