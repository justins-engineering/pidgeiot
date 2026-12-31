//! Rules for the dashboard routes: what is accepted is kept, what is refused changes nothing, and
//! nobody does more than they may.
//!
//! No generator sends a NUL, which these routes refuse. A rule about one person's dashboards has a
//! customer of its own, whose list shows that nothing more was made.

use std::cell::{Cell, RefCell};

use proptest::prelude::*;
use rstest::rstest;
use serde_json::{Value, json};
use support::dashboards::{
  SOME_FLOCK, SOME_PIGEON, dashboard, dashboards_named, id_in, layout, note, stored_dashboard,
};
use support::firmware::encoded;
use support::flocks::{Caller, Team, shared_team};
use support::fuzz::same;
use support::pigeons::{account, text};
use support::roles::{Roles, shared_roles};
use support::{Customer, Timed, fuzz, new_customer, timed};

/// Each dashboard is deleted before anything is judged: an owner holds fifty at most.
#[rstest]
fn any_page_reads_back_as_sent(#[from(timed)] _timed: Timed, new_customer: Customer) {
  fuzz(&(name(), page()), |(name, page)| {
    let body = json!({ "name": name, "layout": page });
    let made = new_customer.send("POST", "/dashboards", Some(&body));
    prop_assert_eq!(made.status, 201);
    let route = dashboard(id_in(&made.json()));
    let read = new_customer.read(&route);
    let deleted = new_customer.send("DELETE", &route, None).status;

    prop_assert_eq!(deleted, 204);
    prop_assert_eq!(&read["name"], &json!(name));
    prop_assert!(same(&read["layout"], &page), "it reads back as {read}");
    Ok(())
  });
}

/// A save is kept if it names the revision that is stored, and any older one changes nothing.
#[rstest]
fn only_a_save_of_the_newest_revision_is_kept(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let made = new_customer.new_dashboard("Garage", None, &layout(&[]));
  let id = id_in(&made);
  let first = made["revision"].as_i64().expect("a revision");
  let stale = Cell::new(0);
  // What was read after one input stands before the next.
  let last = RefCell::new(new_customer.read(&dashboard(id)));

  fuzz(&(name(), page(), 0..3i64), |(name, page, behind)| {
    let before = last.borrow().clone();
    let newest = before["revision"].as_i64().unwrap_or_default();
    let revision = (newest - behind).max(first);

    let reply = new_customer.save_dashboard(id, &name, &page, revision);

    let after = new_customer.read(&dashboard(id));
    last.replace(after.clone());
    prop_assert_eq!(&reply.json(), &after);
    if revision < newest {
      prop_assert_eq!(reply.status, 409);
      prop_assert_eq!(after, before);
      stale.set(stale.get() + 1);
      return Ok(());
    }
    prop_assert_eq!(reply.status, 200);
    prop_assert_eq!(&after["name"], &json!(name));
    prop_assert!(same(&after["layout"], &page), "it reads back as {after}");
    prop_assert!(after["revision"].as_i64() > Some(newest));
    Ok(())
  });

  assert!(stale.get() > 0, "no save was behind");
}

/// One fault is enough to refuse a page, wherever it stands among good widgets.
#[rstest]
fn a_page_with_one_fault_is_refused(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let made = new_customer.new_dashboard("Garage", None, &layout(&[note("w1", "a")]));
  let id = id_in(&made);
  let before = stored_dashboard(id);

  let input = (name(), page(), fault(), any::<prop::sample::Index>());
  fuzz(&input, |(name, mut page, fault, place)| {
    let widgets = page["widgets"].as_array_mut().expect("a list");
    let place = place.index(widgets.len() + 1);
    widgets.insert(place, fault);
    let new = json!({ "name": name, "layout": page });
    let mut save = new.clone();
    save["revision"] = made["revision"].clone();

    let new = new_customer.send("POST", "/dashboards", Some(&new)).status;
    let save = new_customer.send("PUT", &dashboard(id), Some(&save)).status;

    prop_assert_eq!((new, save), (400, 400));
    Ok(())
  });

  assert_eq!(stored_dashboard(id), before);
  let list = new_customer.read("/dashboards");
  assert_eq!(list.as_array().map(Vec::len), Some(1), "none was made");
}

/// Never a 5xx, whatever stands in the place of any part of a body, for a new dashboard and for a
/// save alike.
#[rstest]
fn no_body_breaks_a_new_dashboard_or_a_save(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let made = new_customer.new_dashboard("Garage", None, &layout(&[]));
  let route = dashboard(id_in(&made));
  // What was read after one input stands before the next.
  let last = RefCell::new(new_customer.read(&route));

  let cut = prop::option::weighted(0.2, any::<prop::sample::Index>());
  let part = prop::sample::select(vec![
    "",
    "/name",
    "/org_id",
    "/revision",
    "/layout",
    "/layout/v",
    "/layout/widgets",
    "/layout/widgets/0",
    "/layout/widgets/0/id",
    "/layout/widgets/0/kind",
    "/layout/widgets/0/size",
    "/layout/widgets/0/title",
    "/layout/widgets/0/keys",
    "/layout/widgets/0/scope",
    "/layout/widgets/0/pigeon",
    "/layout/widgets/0/flock",
    "/layout/widgets/0/min",
    "/layout/widgets/0/text",
  ]);
  let input = (name(), page(), part, support::flocks::config(), cut);
  fuzz(&input, |(name, page, part, other, cut)| {
    let before = last.borrow().clone();
    // One value of the object, so that every type of JSON comes up.
    let value = other.as_object().and_then(|all| all.values().next());
    let value = value.unwrap_or(&other);
    let broken = |mut body: Value| {
      if let Some(place) = body.pointer_mut(part) {
        *place = value.clone();
      }
      let mut body = body.to_string();
      if let Some(cut) = cut {
        let ends: Vec<_> = body.char_indices().map(|(at, _)| at).collect();
        body.truncate(ends[cut.index(ends.len())]);
      }
      body
    };
    let new = broken(json!({ "name": name, "org_id": null, "layout": page }));
    let save = broken(json!({ "name": name, "layout": page, "revision": before["revision"] }));

    let made = new_customer.send_text("POST", "/dashboards", Some(&new));
    let status = new_customer.send_text("PUT", &route, Some(&save)).status;

    if made.status == 201 {
      let made = dashboard(id_in(&made.json()));
      prop_assert_eq!(new_customer.send("DELETE", &made, None).status, 204);
    } else {
      prop_assert_eq!(made.status, 400);
    }
    prop_assert!([200, 400, 409].contains(&status), "answered with {status}");
    let after = new_customer.read(&route);
    last.replace(after.clone());
    if status != 200 {
      prop_assert_eq!(after, before);
    }
    Ok(())
  });

  let list = new_customer.read("/dashboards");
  assert_eq!(
    list.as_array().map(Vec::len),
    Some(1),
    "a refused one was made"
  );
}

/// Whoever may not is refused, whatever they send, and changes nothing: a stranger, someone signed
/// out and a viewer of the organization.
#[rstest]
fn nobody_else_changes_a_dashboard_with_any_page(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[from(shared_roles)] roles: &Roles,
) {
  let org = &roles.org.id;
  let garage = layout(&[note("w1", "a")]);
  let made = team.owner.new_dashboard("Garage", Some(org), &garage);
  let id = id_in(&made);
  let before = stored_dashboard(id);
  // Nothing but this name tells what was made here from what other tests make.
  let marked = format!("Fuzzed {}", &id[..8]);

  // No `Caller` is a viewer, so `None` stands for them.
  let caller = prop::sample::select(vec![Some(Caller::Stranger), Some(Caller::SignedOut), None]);
  fuzz(&(caller, 0..3, page()), |(caller, route, page)| {
    let new = json!({ "name": marked, "org_id": org, "layout": page });
    let save = json!({ "name": marked, "layout": page, "revision": made["revision"] });
    let one = dashboard(id);
    let (method, route, body) = match route {
      0 => ("POST", "/dashboards", Some(&new)),
      1 => ("PUT", one.as_str(), Some(&save)),
      _ => ("DELETE", one.as_str(), None),
    };

    let reply = match caller {
      Some(caller) => team.send(caller, method, route, body),
      None => roles.viewer.send(method, route, body),
    };
    let status = reply.status;

    let refused = match (caller, method) {
      (Some(Caller::SignedOut), _) => 401,
      (Some(Caller::Stranger), "PUT" | "DELETE") => 404,
      _ => 403,
    };
    prop_assert_eq!(status, refused);
    prop_assert!(stored_dashboard(id) == before, "it was changed");
    Ok(())
  });

  assert_eq!(dashboards_named(&marked), 0);
}

/// Text that is no id, and an id nobody has, are not found by any route.
#[rstest]
fn no_text_in_place_of_an_id_finds_a_dashboard(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let made = new_customer.new_dashboard("Garage", None, &layout(&[]));
  let save = json!({ "name": "Depot", "layout": layout(&[]), "revision": 1 });
  let routes = prop::sample::select(vec![
    ("GET", ""),
    ("PUT", ""),
    ("DELETE", ""),
    ("POST", "/copy"),
  ]);

  let id = prop_oneof![text(1..40), account()];
  fuzz(&(routes, id), |((method, rest), id)| {
    // An address reads these two as no part of a path at all.
    prop_assume!(id != "." && id != "..");
    let route = format!("{}{rest}", dashboard(&encoded(&id)));
    let body = (method == "PUT").then_some(&save);
    prop_assert_eq!(new_customer.send(method, &route, body).status, 404);
    Ok(())
  });

  let list = new_customer.read("/dashboards");
  assert_eq!(list.as_array().map(Vec::len), Some(1));
  assert_eq!(new_customer.read(&dashboard(id_in(&made))), made);
}

/// A name of 1 to 80 letters without blanks at its ends.
fn name() -> impl Strategy<Value = String> {
  text(1..81).prop_map(|name| match name.trim() {
    "" => "a".to_owned(),
    name => name.to_owned(),
  })
}

/// A page of a few widgets of any kind, each with every field its kind has.
fn page() -> impl Strategy<Value = Value> {
  prop::collection::vec(widget(), 0..5).prop_map(|mut widgets| {
    for (place, widget) in widgets.iter_mut().enumerate() {
      let id = format!("{}{place}", widget["id"].as_str().unwrap_or_default());
      widget["id"] = json!(id);
    }
    layout(&widgets)
  })
}

/// A widget whose id leaves room for one more letter.
fn widget() -> impl Strategy<Value = Value> {
  let size = prop::sample::select(vec!["small", "half", "full"]);
  let place = ("[A-Za-z0-9_-]{1,31}", size, text(0..30));
  (place, shown()).prop_map(|((id, size, title), mut widget)| {
    widget["id"] = json!(id);
    widget["size"] = json!(size);
    widget["title"] = json!(title);
    widget
  })
}

/// What a widget shows: its kind and the fields of that kind.
fn shown() -> impl Strategy<Value = Value> {
  let key = || text(1..20);
  let ranges = vec!["Last1h", "Last6h", "Last24h", "Last7d", "Last30d"];
  let charts = vec!["Line", "Step", "Area", "Bar", "Scatter"];
  let series = (
    prop_oneof![
      prop::collection::vec(key(), 1..9)
        .prop_map(|keys| json!({ "scope": { "pigeon": SOME_PIGEON }, "keys": keys })),
      (key(), account())
        .prop_map(|(key, flock)| json!({ "scope": { "flock": flock }, "keys": [key] })),
    ],
    prop::sample::select(ranges),
    prop::sample::select(charts),
  );
  let limits = (-1_000_000_000..1_000_000_000i64, 1..1_000_000_000i64);
  prop_oneof![
    2 => series.prop_map(|(mut series, range, chart)| {
      series["kind"] = json!("time_series");
      series["range"] = json!(range);
      series["chart"] = json!(chart);
      series
    }),
    1 => (key(), text(0..8)).prop_map(|(key, unit)| {
      json!({ "kind": "latest", "pigeon": SOME_PIGEON, "key": key, "unit": unit })
    }),
    1 => (key(), text(0..8), limits).prop_map(|(key, unit, (low, more))| json!({
      "kind": "threshold", "pigeon": SOME_PIGEON, "key": key, "unit": unit,
      "min": low as f64 / 1000.0, "max": (low + more) as f64 / 1000.0,
    })),
    1 => (account(), prop::collection::vec(key(), 0..9)).prop_map(|(flock, keys)| {
      json!({ "kind": "status_table", "flock": flock, "keys": keys })
    }),
    1 => key().prop_map(|key| json!({ "kind": "shadow_key", "pigeon": SOME_PIGEON, "key": key })),
    1 => account().prop_map(|flock| json!({ "kind": "alerts", "flock": flock })),
    1 => text(0..200).prop_map(|text| json!({ "kind": "text", "text": text })),
  ]
}

/// A widget that breaks one rule of the document.
fn fault() -> impl Strategy<Value = Value> {
  let letters = |pattern: &'static str| pattern.prop_map(|id| note(&id, "a"));
  let word = || "[a-z]{1,8}";
  prop_oneof![
    letters("[A-Za-z0-9_-]{33,40}"),
    letters("[A-Za-z0-9_-]{0,15}[^A-Za-z0-9_\\-\u{0}][A-Za-z0-9_-]{0,15}"),
    Just(note("", "a")),
    // No size, kind, range or chart starts with these letters.
    word().prop_map(
      |size| json!({ "id": "x", "kind": "text", "size": format!("x{size}"), "text": "" })
    ),
    word().prop_map(|kind| json!({ "id": "x", "kind": format!("x{kind}"), "size": "half" })),
    text(2001..2010).prop_map(|text| note("x", &text)),
    prop::collection::vec(text(1..5), 9..12).prop_map(|keys| json!({
      "id": "x", "kind": "status_table", "size": "full", "flock": SOME_FLOCK, "keys": keys
    })),
    prop::collection::vec(text(1..5), 2..9).prop_map(|keys| json!({
      "id": "x", "kind": "time_series", "size": "full", "scope": { "flock": SOME_FLOCK },
      "keys": keys, "range": "Last1h", "chart": "Line"
    })),
    word().prop_map(|range| json!({
      "id": "x", "kind": "time_series", "size": "full", "scope": { "flock": SOME_FLOCK },
      "keys": ["temp"], "range": range, "chart": "Line"
    })),
    word().prop_map(|flock| json!({
      "id": "x", "kind": "alerts", "size": "half", "flock": flock
    })),
  ]
}
