//! What a viewer of an organization is refused and shown about its alerts, whoever made them and
//! whoever they mail.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;

use proptest::prelude::*;
use rstest::rstest;
use serde_json::{Value, json};
use support::alerts::{alert, alert_route, flock_alerts, mail_to, stored_alert, too_hot};
use support::firmware::id_of;
use support::flocks::{Team, shared_team};
use support::pigeons::text;
use support::roles::{Roles, shared_roles};
use support::{Timed, fuzz, timed};

/// The member then sends the same and is answered, so only the role decided.
#[rstest]
fn a_viewer_makes_changes_and_deletes_no_alert(
  #[from(timed)] _timed: Timed,
  #[from(shared_roles)] roles: &Roles,
  #[values(true, false)] for_a_flock: bool,
) {
  let team = roles.org.team;
  let flock = roles.org.new_flock("Porch lights");
  let list = if for_a_flock {
    flock_alerts(&flock)
  } else {
    team.new_pigeon(&flock).route("/alerts")
  };
  let made = team.owner.new_alert(&list, &alert(&too_hot()));
  let id = id_of(&made);
  let edit = json!({
    "name": "Too cold",
    "condition": { "Threshold": { "key": "temp", "comparator": "Lt", "value": -5.0 } },
    "severity": "Critical",
    "channel": mail_to(&[&team.owner.email]),
    "notes": "Check the vent breaker first.",
  });
  let mut requests = vec![
    (
      "PUT",
      alert_route(id),
      Some(json!({ "enabled": false })),
      200,
    ),
    ("PUT", alert_route(id), Some(edit), 200),
    ("DELETE", alert_route(id), None, 200),
  ];
  if for_a_flock {
    requests.insert(0, ("POST", list.clone(), Some(alert(&too_hot())), 201));
  }
  let before = (team.owner.read(&list), stored_alert(id));
  assert_eq!(before.0, json!([made]));

  for (method, route, body, _) in &requests {
    let refused = roles.viewer.send(method, route, body.as_ref());

    assert_eq!(refused.status, 403, "{method} with {body:?}");
    let after = (team.owner.read(&list), stored_alert(id));
    assert_eq!(after, before, "after {method} with {body:?}");
  }

  for (method, route, body, answer) in &requests {
    let by_the_member = team.member.send(method, route, body.as_ref());
    let status = by_the_member.status;
    assert_eq!(status, *answer, "for the member, {method} with {body:?}");
  }
}

/// An organization of its own, because the member's role changes.
#[rstest]
fn whoever_made_an_alert_and_may_now_only_look_no_longer_changes_it(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let (owner, maker) = (&team.owner, &team.member);
  let org = team.new_org_of_the_owner();
  org.join(maker, "member");
  let flock = org.new_flock("Porch lights");
  let pigeon = team.new_pigeon(&flock);
  let alerts = [flock_alerts(&flock), pigeon.route("/alerts")].map(|list| {
    let made = maker.new_alert(&list, &alert(&too_hot()));
    (list, made)
  });
  let switch_off = json!({ "enabled": false });

  org.change_role(maker, "viewer");

  for (list, made) in &alerts {
    let changed = maker.change_alert(id_of(made), &switch_off);
    assert_eq!(changed.status, 403, "PUT, {list}");
    assert_eq!(owner.read(list), json!([made]), "after PUT, {list}");
    let deleted = maker.send("DELETE", &alert_route(id_of(made)), None);
    assert_eq!(deleted.status, 403, "DELETE, {list}");
    assert_eq!(owner.read(list), json!([made]), "after DELETE, {list}");
  }

  org.change_role(maker, "member");

  for (list, made) in &alerts {
    let changed = maker.change_alert(id_of(made), &switch_off);
    assert_eq!(changed.status, 200, "PUT as a member again, {list}");
    assert_eq!(owner.read(list)[0]["enabled"], false, "{list}");
  }
}

/// All else of each alert is shown as it is.
#[rstest]
fn a_viewer_reads_an_empty_list_of_who_is_mailed(
  #[from(timed)] _timed: Timed,
  #[from(shared_roles)] roles: &Roles,
) {
  let team = roles.org.team;
  let flock = roles.org.new_flock("Porch lights");
  let colleagues = [&team.owner, &team.admin, &team.member].map(|one| one.email.as_str());
  let mailed = [
    ("Mails the others", mail_to(&colleagues)),
    ("Mails the viewer", mail_to(&[&roles.viewer.email])),
    ("Names nobody", mail_to(&[])),
  ];

  for list in [
    flock_alerts(&flock),
    team.new_pigeon(&flock).route("/alerts"),
  ] {
    let made = mailed.each_ref().map(|(name, channel)| {
      let mut body = alert(&too_hot());
      body["name"] = json!(name);
      body["channel"] = channel.clone();
      team.owner.new_alert(&list, &body)
    });

    let to_the_owner = team.owner.read(&list);
    let to_the_viewer = roles.viewer.read(&list);

    for shown in [&to_the_owner, &to_the_viewer] {
      assert_eq!(shown.as_array().map(Vec::len), Some(3), "{list}");
    }
    for ((name, channel), made) in mailed.iter().zip(&made) {
      let kept = &with_id(&to_the_owner, id_of(made))["channel"];
      assert_eq!(kept, channel, "{name}, for the owner, {list}");
      let mut expected = made.clone();
      expected["channel"] = json!({ "Email": { "to": [] } });
      let shown = with_id(&to_the_viewer, id_of(made));
      assert_eq!(shown, &expected, "{name}, for the viewer, {list}");
    }
  }
}

/// Each input is one request at an alert of a flock or of a pigeon in it. No body holds a NUL or
/// anything else its route refuses, so only the role is in the way.
#[rstest]
fn whatever_a_viewer_sends_to_an_alert_changes_nothing(
  #[from(timed)] _timed: Timed,
  #[from(shared_roles)] roles: &Roles,
) {
  let team = roles.org.team;
  let flock = roles.org.new_flock("Porch lights");
  let lists = [
    flock_alerts(&flock),
    team.new_pigeon(&flock).route("/alerts"),
  ];
  let alerts = lists
    .each_ref()
    .map(|list| alert_route(id_of(&team.owner.new_alert(list, &alert(&too_hot())))));
  let before = lists.each_ref().map(|list| team.owner.read(list));
  let sent = RefCell::new(BTreeSet::new());
  let broken = Cell::new(false);

  fuzz(&request(), |(method, place, body)| {
    // What one input changed stays changed, so a smaller one could only blame the wrong request.
    if broken.replace(true) {
      return Ok(());
    }
    sent.borrow_mut().insert(method);
    let route = if method == "POST" {
      &lists[place]
    } else {
      &alerts[place]
    };
    let status = roles.viewer.send(method, route, body.as_ref()).status;
    prop_assert_eq!(status, 403);
    prop_assert_eq!(&team.owner.read(&lists[place]), &before[place]);
    broken.set(false);
    Ok(())
  });

  assert_eq!(sent.into_inner(), BTreeSet::from(["DELETE", "POST", "PUT"]));
  let change = json!({ "enabled": false });
  let by_the_member = team.member.send("PUT", &alerts[0], Some(&change));
  assert_eq!(by_the_member.status, 200, "for the member");
}

/// The alert of a list that has this id.
fn with_id<'a>(alerts: &'a Value, id: &str) -> &'a Value {
  let mut alerts = alerts.as_array().into_iter().flatten();
  let found = alerts.find(|one| one["id"] == id);
  found.expect("the alert is in the list")
}

/// A method, whose alert it is for, the flock's (0) or the pigeon's (1), and a body. A new alert is
/// only ever the flock's.
fn request() -> impl Strategy<Value = (&'static str, usize, Option<Value>)> {
  let new = fields().prop_map(|fields| {
    let mut body = alert(&too_hot());
    let sent = fields.as_object().cloned().unwrap_or_default();
    // A new alert is always on.
    let sent = sent.into_iter().filter(|(name, _)| name != "enabled");
    body.as_object_mut().expect("an object").extend(sent);
    ("POST", 0, Some(body))
  });
  prop_oneof![
    2 => new,
    3 => (0..2usize, fields()).prop_map(|(place, fields)| ("PUT", place, Some(fields))),
    1 => (0..2usize).prop_map(|place| ("DELETE", place, None)),
  ]
}

/// Any of the fields of an alert, or none. The document says nothing of a name without a letter.
fn fields() -> impl Strategy<Value = Value> {
  // Ten digits at most, some of them after the point.
  let bound = (-9_999_999_999..=9_999_999_999i64, 0..5).prop_map(|(digits, places)| {
    let bound: f64 = format!("{digits}e-{places}").parse().expect("a number");
    json!({ "Threshold": { "key": "temp", "comparator": "Gt", "value": bound } })
  });
  let severity = prop::sample::select(vec!["Warning", "Critical"]);
  let fields = [
    (
      "name",
      text(0..20)
        .prop_map(|more| json!(format!("N{more}")))
        .boxed(),
    ),
    ("severity", severity.prop_map(|one| json!(one)).boxed()),
    ("notes", text(0..40).prop_map(|notes| json!(notes)).boxed()),
    ("enabled", any::<bool>().prop_map(|on| json!(on)).boxed()),
    ("condition", bound.boxed()),
  ];
  let fields = fields.map(|(name, value)| {
    let field = value.prop_map(move |value| (name.to_owned(), value));
    prop::option::of(field)
  });
  fields.prop_map(|fields| Value::Object(fields.into_iter().flatten().collect()))
}
