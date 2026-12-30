//! Rules for the alert routes: what is accepted is kept, what is refused changes nothing, and
//! nobody reaches an alert that is not theirs.
//!
//! No generator sends a NUL, which these routes refuse.

use std::cell::{Cell, RefCell};

use proptest::prelude::*;
use rstest::rstest;
use serde_json::{Map, Value, json};
use support::alerts::{alert, alert_route, flock_alerts, mail_to, too_hot, without_absent};
use support::firmware::{encoded, id_of};
use support::flocks::{Caller, Team, shared_team};
use support::fuzz::{LARGEST_WHOLE, same};
use support::pigeons::{account, text};
use support::{Pigeon, Timed, fuzz, timed};

/// Never a 5xx, and an alert of any kind reads back as it was sent. One with a hold, a length or an
/// address that is not allowed is refused and not listed. Each is deleted before anything is
/// judged, so that one kept wrongly leaves nothing behind for the next.
#[rstest]
fn any_new_alert_reads_back_as_sent(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let (flock, pigeon) = home(team);
  let routes = [flock_alerts(&flock), pigeon.route("/alerts")];
  let accepted = Cell::new(0);

  fuzz(&(0..2usize, new_alert(team)), |(place, fields)| {
    let route = &routes[place];
    let reply = team.owner.send("POST", route, Some(&body(&fields)));
    let listed = team.owner.read(route);
    if reply.status == 201 {
      let deleted = alert_route(id_of(&reply.json()));
      let deleted = team.owner.send("DELETE", &deleted, None).status;
      prop_assert_eq!(deleted, 200);
    }

    check_status(&fields, reply.status, 201)?;
    if reply.status == 400 {
      prop_assert_eq!(listed, json!([]));
      return Ok(());
    }
    prop_assert_eq!(&listed, &json!([reply.json()]));
    let mut expected = json!({ "severity": "Warning", "notes": null, "enabled": true });
    keep(&mut expected, &fields);
    let shown = parts(&listed[0]);
    prop_assert!(same(&shown, &expected), "it reads back as {shown}");
    accepted.set(accepted.get() + 1);
    Ok(())
  });

  assert!(accepted.get() > 0, "every alert was refused");
}

/// Never a 5xx. A change is kept with all its fields and leaves the others and the neighbour alone,
/// or is refused with all of them.
#[rstest]
fn any_change_is_kept_whole_or_not_at_all(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let (flock, _) = home(team);
  let route = flock_alerts(&flock);
  let [made, _] = [(); 2].map(|()| team.owner.new_alert(&route, &alert(&too_hot())));
  let accepted = Cell::new(0);
  let last = RefCell::new(team.owner.read(&route));

  fuzz(&change(team), |fields| {
    let reply = team.owner.change_alert(id_of(&made), &body(&fields));
    let after = team.owner.read(&route);
    let before = last.replace(after.clone());

    check_status(&fields, reply.status, 200)?;
    if reply.status == 400 {
      prop_assert_eq!(after, before);
      return Ok(());
    }
    prop_assert_eq!(&after[0], &before[0], "the neighbour");
    let mut expected = parts(&before[1]);
    keep(&mut expected, &fields);
    let shown = parts(&after[1]);
    prop_assert!(same(&shown, &expected), "it reads back as {shown}");
    for fixed in ["id", "user_id", "scope", "created_at"] {
      prop_assert_eq!(&after[1][fixed], &before[1][fixed]);
    }
    accepted.set(accepted.get() + 1);
    Ok(())
  });

  assert!(accepted.get() > 0, "every change was refused");
}

/// Whatever is written for an address, only that of someone in the organization is taken, and one
/// other refuses the whole list.
#[rstest]
fn no_text_gets_a_stranger_mailed(#[from(timed)] _timed: Timed, #[from(shared_team)] team: &Team) {
  let (flock, _) = home(team);
  let route = flock_alerts(&flock);
  let made = team.owner.new_alert(&route, &alert(&too_hot()));
  let last = RefCell::new(team.owner.read(&route));
  let answers = [Cell::new(0), Cell::new(0)];

  fuzz(&prop::collection::vec(address(team), 1..5), |list| {
    let to: Vec<_> = list.iter().map(|(sent, _)| sent.as_str()).collect();
    let good = list.iter().all(|(_, known)| known.is_some());

    let mut new = alert(&too_hot());
    new["channel"] = mail_to(&to);
    let new = team.owner.send("POST", &route, Some(&new));
    if new.status == 201 {
      let gone = alert_route(id_of(&new.json()));
      team.owner.send("DELETE", &gone, None).expect_status(200);
    }
    let change = json!({ "channel": mail_to(&to) });
    let changed = team.owner.change_alert(id_of(&made), &change).status;
    let after = team.owner.read(&route);
    let before = last.replace(after.clone());

    answers[usize::from(good)].set(answers[usize::from(good)].get() + 1);
    if !good {
      prop_assert_eq!((new.status, changed), (400, 400));
      prop_assert_eq!(after, before);
      return Ok(());
    }
    prop_assert_eq!((new.status, changed), (201, 200));
    let kept = plain_list(list.into_iter().filter_map(|(_, known)| known));
    prop_assert_eq!(&new.json()["channel"], &kept);
    prop_assert_eq!(&after[0]["channel"], &kept);
    Ok(())
  });

  let [refused, taken] = answers.map(Cell::into_inner);
  assert!(refused > 0 && taken > 0, "one of the two was never sent");
}

/// A body without what its route needs, or with something else in its place, is a 400 and changes
/// nothing.
#[rstest]
fn a_body_no_alert_route_can_use_changes_nothing(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let (flock, pigeon) = home(team);
  let lists = [flock_alerts(&flock), pigeon.route("/alerts")];
  let made = team.owner.new_alert(&lists[0], &alert(&too_hot()));
  let changes = alert_route(id_of(&made));
  let stored = || lists.each_ref().map(|route| team.owner.read(route));
  let before = stored();

  fuzz(&unusable_body(), |(place, body)| {
    let (method, route) = match place {
      Place::Change => ("PUT", &changes),
      Place::Flock => ("POST", &lists[0]),
      Place::Pigeon => ("POST", &lists[1]),
    };
    let reply = team.owner.send_text(method, route, Some(&body));
    prop_assert_eq!(reply.status, 400);
    Ok(())
  });

  assert_eq!(stored(), before);
}

/// Whoever may not is refused, whatever they send, is shown nothing and changes nothing.
#[rstest]
fn nobody_else_reaches_an_alert_with_any_body(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let (flock, pigeon) = home(team);
  let lists = [flock_alerts(&flock), pigeon.route("/alerts")];
  let mut secret = alert(&too_hot());
  secret["name"] = json!("Waffle iron too hot");
  let made = lists
    .each_ref()
    .map(|route| alert_route(id_of(&team.owner.new_alert(route, &secret))));
  let stored = || lists.each_ref().map(|route| team.owner.read(route));
  let before = stored();

  let mut requests = Vec::new();
  for caller in [Caller::Stranger, Caller::SignedOut] {
    for list in &lists {
      requests.push((caller, "POST", list.clone()));
      requests.push((caller, "GET", list.clone()));
      requests.push((caller, "GET", format!("{list}/state")));
    }
  }
  requests.push((Caller::Member, "POST", lists[0].clone()));
  for caller in [
    Caller::Stranger,
    Caller::SignedOut,
    Caller::Member,
    Caller::Admin,
  ] {
    for alert in &made {
      requests.push((caller, "PUT", alert.clone()));
      requests.push((caller, "DELETE", alert.clone()));
    }
  }

  // Nothing but the caller is wrong with any of it.
  let good = new_alert(team).prop_filter("a good alert", |fields| answer(fields) == Answer::Taken);
  let input = (prop::sample::select(requests), good);
  fuzz(&input, |((caller, method, route), fields)| {
    let body = matches!(method, "POST" | "PUT").then(|| body(&fields));

    let reply = team.send(caller, method, &route, body.as_ref());

    let refused = match caller {
      Caller::SignedOut => 401,
      _ => 403,
    };
    prop_assert_eq!(reply.status, refused);
    prop_assert!(!reply.text.contains("Waffle"), "the refusal shows an alert");
    Ok(())
  });

  assert_eq!(stored(), before);
}

/// An id nobody has is refused by every route, and never a 5xx. The document does not say whether
/// it is forbidden or not found.
#[rstest]
fn no_made_up_id_breaks_a_route(#[from(timed)] _timed: Timed, #[from(shared_team)] team: &Team) {
  let new = Some(alert(&too_hot()));
  let requests = vec![
    ("GET", "/flocks/ID/alerts", None),
    ("GET", "/flocks/ID/alerts/state", None),
    ("POST", "/flocks/ID/alerts", new.clone()),
    ("PUT", "/alerts/ID", Some(json!({ "enabled": false }))),
    ("DELETE", "/alerts/ID", None),
    ("GET", "/pigeons/ID/alerts", None),
    ("GET", "/pigeons/ID/alerts/state", None),
    ("POST", "/pigeons/ID/alerts", new),
  ];

  let input = (prop::sample::select(requests), account(), text(1..40));
  fuzz(&input, |((method, route, body), account, text)| {
    // A pigeon's id has no form a customer is told of, so any text may stand there.
    let id = if route.starts_with("/pigeons") {
      // An address reads these two as no part of a path at all.
      prop_assume!(text != "." && text != "..");
      encoded(&text)
    } else {
      account
    };
    let route = route.replace("ID", &id);

    let status = team.owner.send(method, &route, body.as_ref()).status;

    prop_assert!((400..500).contains(&status), "answered with {status}");
    Ok(())
  });
}

/// How a route has to answer a field.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Answer {
  Taken,
  /// The document names no limit that the value keeps to or breaks. It is kept as sent or refused.
  Either,
  Refused,
}

/// A field of a request: its name, what is sent, what is kept of it and how it is answered.
type Field = (&'static str, Value, Value, Answer);

fn body(fields: &[Field]) -> Value {
  let sent = |(name, sent, ..): &Field| ((*name).to_owned(), sent.clone());
  Value::Object(fields.iter().map(sent).collect())
}

/// Puts what is kept of the fields in place of what an alert had.
fn keep(alert: &mut Value, fields: &[Field]) {
  for (name, _, kept, _) in fields {
    alert[*name] = kept.clone();
  }
}

/// One field to refuse refuses them all.
fn answer(fields: &[Field]) -> Answer {
  let has = |wanted| fields.iter().any(|(.., answer)| *answer == wanted);
  if has(Answer::Refused) {
    Answer::Refused
  } else if has(Answer::Either) {
    Answer::Either
  } else {
    Answer::Taken
  }
}

fn check_status(fields: &[Field], status: u16, taken: u16) -> Result<(), TestCaseError> {
  let right = match answer(fields) {
    Answer::Taken => status == taken,
    Answer::Refused => status == 400,
    Answer::Either => status == taken || status == 400,
  };
  prop_assert!(right, "{:?} was answered with {status}", answer(fields));
  Ok(())
}

/// The parts of an alert a customer writes.
fn parts(alert: &Value) -> Value {
  let mut parts = Map::new();
  for name in [
    "name",
    "condition",
    "severity",
    "channel",
    "notes",
    "enabled",
  ] {
    parts.insert(name.to_owned(), alert[name].clone());
  }
  parts["condition"] = without_absent(parts["condition"].take());
  parts.into()
}

/// All that a new alert needs, and perhaps what it may have.
fn new_alert(team: &Team) -> impl Strategy<Value = Vec<Field>> {
  let needed = (name(), condition(), channel(team));
  let optional = (prop::option::of(severity()), prop::option::of(notes()));
  (needed, optional).prop_map(|((name, condition, channel), (severity, notes))| {
    let mut fields = vec![name, condition, channel];
    fields.extend(severity);
    fields.extend(notes);
    fields
  })
}

/// Any of the fields, or none.
fn change(team: &Team) -> impl Strategy<Value = Vec<Field>> {
  let enabled = any::<bool>().prop_map(|on| ("enabled", json!(on), json!(on), Answer::Taken));
  let fields = (
    prop::option::of(name()),
    prop::option::of(condition()),
    prop::option::of(channel(team)),
    prop::option::of(severity()),
    prop::option::of(notes()),
    prop::option::of(enabled),
  );
  fields.prop_map(|(name, condition, channel, severity, notes, enabled)| {
    let fields = [name, condition, channel, severity, notes, enabled];
    fields.into_iter().flatten().collect()
  })
}

/// The document says nothing of a name without a letter in it.
fn name() -> impl Strategy<Value = Field> {
  text(0..40).prop_map(|name| {
    let answer = if name.trim().is_empty() {
      Answer::Either
    } else {
      Answer::Taken
    };
    ("name", json!(name), json!(name), answer)
  })
}

fn severity() -> impl Strategy<Value = Field> {
  prop::sample::select(vec!["Warning", "Critical"])
    .prop_map(|one| ("severity", json!(one), json!(one), Answer::Taken))
}

/// Notes without blanks at their ends, of which the document says nothing. Some are about as long
/// as they may be.
fn notes() -> impl Strategy<Value = Field> {
  let short = text(0..40).prop_map(|notes| notes.trim().to_owned());
  let long = (1000..1050usize).prop_map(|length| "n".repeat(length));
  prop_oneof![4 => short, 1 => long].prop_map(|notes| {
    let kept = if notes.is_empty() {
      Value::Null
    } else {
      json!(notes)
    };
    let answer = if notes.len() > 1024 {
      Answer::Refused
    } else {
      Answer::Taken
    };
    ("notes", json!(notes), kept, answer)
  })
}

/// Up to a handful of people of the organization, in small letters or capitals, some twice.
fn channel(team: &Team) -> impl Strategy<Value = Field> {
  prop::collection::vec(someone(team), 0..5).prop_map(|list| {
    let to: Vec<_> = list.iter().map(|(sent, _)| sent.as_str()).collect();
    let sent = mail_to(&to);
    let kept = plain_list(list.into_iter().map(|(_, kept)| kept));
    ("channel", sent, kept, Answer::Taken)
  })
}

/// The channel with each address once.
fn plain_list(addresses: impl Iterator<Item = String>) -> Value {
  let mut once: Vec<String> = Vec::new();
  for address in addresses {
    if !once.contains(&address) {
      once.push(address);
    }
  }
  json!({ "Email": { "to": once } })
}

/// The address of someone in the organization, as it is sent and as it is kept.
fn someone(team: &Team) -> impl Strategy<Value = (String, String)> {
  let people = [&team.owner, &team.admin, &team.member];
  let people = people.map(|one| one.email.clone()).to_vec();
  (prop::sample::select(people), any::<bool>()).prop_map(|(address, capitals)| {
    let sent = if capitals {
      address.to_uppercase()
    } else {
      address.clone()
    };
    (sent, address)
  })
}

/// Text in the place of an address, with how it is kept if it is the address of someone in the
/// organization. The document says nothing of blanks, so none is sent that holds nothing else.
fn address(team: &Team) -> impl Strategy<Value = (String, Option<String>)> {
  let known = || someone(team);
  let more = || text(1..4).prop_filter("blanks", |text| !text.trim().is_empty());
  prop_oneof![
    6 => known().prop_map(|(sent, kept)| (sent, Some(kept))),
    1 => Just((team.stranger.email.clone(), None)),
    1 => (more(), known()).prop_map(|(more, (known, _))| (more + &known, None)),
    1 => (known(), more()).prop_map(|((known, _), more)| (known + &more, None)),
    1 => (more(), more()).prop_map(|(name, host)| (format!("{name}@{host}.example"), None)),
    1 => more().prop_map(|text| (text, None)),
  ]
}

fn condition() -> impl Strategy<Value = Field> {
  let hold = prop_oneof![
    4 => 0..=86400i64,
    1 => prop::sample::select(vec![-1, 86401]),
    1 => -LARGEST_WHOLE..=LARGEST_WHOLE,
  ];
  let comparator = prop::sample::select(vec!["Gt", "Gte", "Lt", "Lte", "Eq"]);
  let threshold = (text(0..20), comparator, number(), prop::option::of(hold));
  let threshold = threshold.prop_map(|(key, comparator, value, hold)| {
    let mut fields = json!({ "key": key, "comparator": comparator, "value": value });
    let allowed = hold.is_none_or(|seconds| (0..=86400).contains(&seconds));
    if let Some(seconds) = hold {
      fields["hold_secs"] = json!(seconds);
    }
    let answer = if allowed {
      Answer::Taken
    } else {
      Answer::Refused
    };
    (json!({ "Threshold": fields }), answer)
  });

  let state = prop::sample::select(vec!["Offline", "Stale"]);
  let state = (state, prop::option::of(seconds())).prop_map(|(state, least)| {
    let mut fields = json!({ "state": state });
    if let Some(seconds) = least {
      fields["min_duration_secs"] = json!(seconds);
    }
    (json!({ "DeviceState": fields }), usual(least))
  });

  let silence = seconds().prop_map(|silence| {
    let condition = json!({ "MissingReport": { "max_silence_secs": silence } });
    (condition, usual(Some(silence)))
  });

  let step = (text(0..20), number(), prop::option::of(seconds()));
  let step = step.prop_map(|(key, delta, window)| {
    let mut fields = json!({ "key": key, "max_delta": delta });
    if let Some(seconds) = window {
      fields["window_secs"] = json!(seconds);
    }
    let answer = if delta < 0.0 {
      Answer::Either
    } else {
      usual(window)
    };
    (json!({ "RateOfChange": fields }), answer)
  });

  prop_oneof![2 => threshold, 1 => state, 1 => silence, 1 => step]
    .prop_map(|(condition, answer)| ("condition", condition.clone(), condition, answer))
}

/// Numbers of ten digits at most, since some of sixteen do not read back as they were sent.
fn number() -> impl Strategy<Value = f64> {
  (-9_999_999_999..=9_999_999_999i64, 0..=9i32).prop_map(|(digits, places)| {
    let written = format!("{digits}e-{places}");
    written
      .parse()
      .expect("digits and an exponent are a number")
  })
}

/// A length of time, now and then one nobody would ask for.
fn seconds() -> impl Strategy<Value = i64> {
  prop_oneof![4 => 1..=86400i64, 1 => -LARGEST_WHOLE..=LARGEST_WHOLE]
}

/// The document gives these lengths no limits, so only one of a day at most has to be taken.
fn usual(seconds: Option<i64>) -> Answer {
  match seconds {
    None | Some(1..=86400) => Answer::Taken,
    Some(_) => Answer::Either,
  }
}

/// Where a body goes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
  Flock,
  Pigeon,
  Change,
}

/// A route that takes a body, and a body that lacks what the route needs, has something else there,
/// or is cut off.
fn unusable_body() -> impl Strategy<Value = (Place, String)> {
  let place = prop::sample::select(vec![Place::Flock, Place::Pigeon, Place::Change]);
  // Each with whether a new alert needs it, and whether a condition or a channel does.
  let field = prop::sample::select(vec![
    ("", "name", true, false),
    ("", "condition", true, false),
    ("", "channel", true, false),
    ("", "severity", false, false),
    ("", "notes", false, false),
    ("", "enabled", false, false),
    ("/condition/Threshold", "key", true, true),
    ("/condition/Threshold", "comparator", true, true),
    ("/condition/Threshold", "value", true, true),
    ("/condition/Threshold", "hold_secs", false, false),
    ("/channel/Email", "to", false, false),
  ]);
  // None of them is right for any field but the two that take it, a switch and a number.
  let wrong = prop_oneof![
    1 => any::<bool>().prop_map(|value| json!(value)),
    1 => any::<i32>().prop_map(|value| json!(value)),
    1 => any::<bool>().prop_map(|value| json!([value])),
    2 => text(0..5).prop_map(|value| json!({ "name": value })),
  ];
  let how = (0..4u8, wrong, any::<prop::sample::Index>());
  (place, field, how).prop_map(
    |(place, (within, field, needed, inside), (how, wrong, cut))| {
      let mut body = json!({
        "name": "Never made", "condition": too_hot(), "channel": mail_to(&[]),
        "severity": "Critical", "notes": "Check the vent breaker first.",
      });
      if how == 0 {
        let mut body = body.to_string();
        let mut end = cut.index(body.len());
        while !body.is_char_boundary(end) {
          end -= 1;
        }
        body.truncate(end);
        return (place, body);
      }
      // A new alert is always on, so only a change has this field to get wrong.
      let field = if field == "enabled" && place != Place::Change {
        "name"
      } else {
        field
      };
      let fits = match field {
        "enabled" => wrong.is_boolean(),
        "value" | "hold_secs" => wrong.is_number(),
        _ => false,
      };
      let wrong = if fits { json!({}) } else { wrong };
      let fields = body.pointer_mut(within).expect("the body has the part");
      let fields = fields.as_object_mut().expect("the part is an object");
      let missing = inside || (needed && place != Place::Change);
      match how {
        1 if missing => {
          fields.remove(field);
        }
        2 if missing => {
          fields.insert(field.to_owned(), Value::Null);
        }
        _ => {
          fields.insert(field.to_owned(), wrong);
        }
      }
      (place, body.to_string())
    },
  )
}

/// A flock of the organization and a pigeon in it.
fn home(team: &Team) -> (String, Pigeon) {
  let flock = team.new_flock("Porch lights");
  let pigeon = team.new_pigeon(&flock);
  (flock, pigeon)
}
