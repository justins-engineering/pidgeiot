//! The mail an alert sends when it fires and when it resolves.

use rstest::rstest;
use serde_json::json;
use support::alerts::{add_address, alert, flock_alerts, mail_to, remove_address};
use support::customer::Customer;
use support::db::db;
use support::firmware::{id_of, new_pigeon_for};
use support::flocks::{Caller, Team, shared_team};
use support::orgs::{Mail, all_mail_to, mail_sent_to};
use support::stack::address;
use support::timing::now;
use support::{Pigeon, Timed, new_customer, timed};

/// Everything the document lists, in both parts. With no address of its own the alert goes to
/// whoever owns the flock.
#[rstest]
#[case::a_warning_of_a_pigeon("Warning", false, "Alert firing")]
#[case::a_critical_one_of_a_flock("Critical", true, "Critical alert firing")]
fn the_owner_is_mailed_what_happened(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] severity: &str,
  #[case] for_a_flock: bool,
  #[case] says: &str,
) {
  let flock = new_customer.new_flock("Harbour street");
  let pigeon = new_pigeon_for(&new_customer, &flock, "Cellar door", None);
  let route = if for_a_flock {
    flock_alerts(&flock)
  } else {
    pigeon.route("/alerts")
  };
  let body = json!({
    "name": "Boiler room", "severity": severity, "channel": mail_to(&[]),
    "condition": {
      "Threshold": { "key": "water_c", "comparator": "Gt", "value": 27.25, "hold_secs": 0 }
    },
    "notes": "Check the vent breaker first.\nThen call the plumber.",
  });
  new_customer.new_alert(&route, &body);
  let time = now() - 100;

  report(
    &pigeon,
    &json!([{ "at": time, "metrics": { "water_c": "61.5" } }]),
  );

  let mail = mail_sent_to(&new_customer.email);
  assert_eq!(
    mail.subject,
    format!("[PidgeIoT] {says}: water_c on Cellar door")
  );
  let page = format!("{}/flocks/{flock}/pigeons", address("TEST_DASHBOARD_URL"));
  let device = format!("{page}/{}", pigeon.id);
  let section = if for_a_flock {
    format!("{page}#")
  } else {
    format!("{device}#")
  };
  for (part, body) in parts(&mail) {
    for fact in [
      "Cellar door",
      "Harbour street",
      "Boiler room",
      "water_c",
      "27.25",
      "61.5",
      &device,
      &section,
    ] {
      assert!(body.contains(fact), "the {part} lacks {fact}");
    }
    assert_eq!(
      times_in(body, time, "UTC"),
      1,
      "how often the {part} says when"
    );
    let state = body.to_lowercase().contains("firing");
    assert!(state, "the {part} lacks the state");
    let notes = ["Check the vent breaker first.", "Then call the plumber."];
    let [first, second] = notes.map(|line| body.find(line).expect("the part has the notes"));
    assert!(first < second && second < body.find("27.25").expect("the threshold"));
    assert!(!body.contains(&notes.join("\n")), "the lines run together");
  }
  let href = format!("href=\"{device}\"");
  assert!(mail.html.contains(&href), "the link cannot be clicked");
}

/// The mail of a step says how large one may be, and which reading was too far from the last.
#[rstest]
fn a_step_is_mailed_with_its_limit_and_its_reading(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let watched = team.watched();
  watched.alert(&json!({ "RateOfChange": { "key": "temp", "max_delta": 7.25 } }));
  let time = now() - 100;

  watched.report(&[
    (time - 10, json!({ "temp": "20.5" })),
    (time, json!({ "temp": "61.5" })),
  ]);

  let mail = mail_sent_to(&watched.address);
  assert_eq!(mail.subject, "[PidgeIoT] Alert firing: temp on Porch light");
  for (part, body) in parts(&mail) {
    for fact in ["temp", "7.25", "61.5"] {
      assert!(body.contains(fact), "the {part} lacks {fact}");
    }
    assert_eq!(
      times_in(body, time, "UTC"),
      1,
      "how often the {part} says when"
    );
  }
}

/// It says so whatever the severity, with the reading that ended it.
#[rstest]
#[case::a_warning("Warning", "Alert firing")]
#[case::a_critical_one("Critical", "Critical alert firing")]
fn the_end_of_an_alert_is_mailed_too(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] severity: &str,
  #[case] says: &str,
) {
  let watched = team.watched();
  let alert = watched.alert(&hot());
  let change = json!({ "severity": severity });
  let changed = team.owner.change_alert(&alert, &change);
  changed.expect_status(200);
  let time = now() - 100;

  watched.report(&[
    (time - 90, json!({ "temp": "31" })),
    (time, json!({ "temp": "18.75" })),
  ]);

  let mails = all_mail_to(&watched.address);
  let subjects: Vec<_> = mails.iter().map(|mail| mail.subject.as_str()).collect();
  let fired = format!("[PidgeIoT] {says}: temp on Porch light");
  let resolved = "[PidgeIoT] Alert resolved: temp on Porch light";
  assert_eq!(subjects, [fired.as_str(), resolved]);
  for (part, body) in parts(&mails[1]) {
    assert!(body.contains("18.75"), "the {part} lacks the reading");
    let state = body.to_lowercase().contains("resolved");
    assert!(state, "the {part} lacks the state");
    assert_eq!(
      times_in(body, time, "UTC"),
      1,
      "how often the {part} says when"
    );
  }
}

/// The time in the organization's own zone with UTC beside it, worked out by Postgres.
#[rstest]
#[case::new_york("America/New_York")]
#[case::tokyo("Asia/Tokyo")]
#[case::where_it_is_another_day("")]
fn the_mail_gives_the_time_in_the_organizations_zone(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] zone: &str,
) {
  let watched = team.watched();
  let time = now() - 100;
  let zone = match zone {
    "" => zone_with_another_date(time),
    named => named.to_owned(),
  };
  let body = json!({ "timezone": zone });
  let set = watched.org.send(Caller::Owner, "PUT", "", Some(&body));
  set.expect_status(200);
  watched.alert(&hot());

  watched.report(&[(time, json!({ "temp": "31" }))]);

  let mail = mail_sent_to(&watched.address);
  for (part, body) in parts(&mail) {
    assert_eq!(
      times_in(body, time, &zone),
      1,
      "how often the {part} says when"
    );
  }
}

/// Everyone gets a mail of their own, which does not say who else did. Someone who has left the
/// organization since gets none.
#[rstest]
fn each_address_still_in_the_organization_is_mailed_by_itself(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let watched = team.watched();
  let [second, left] = [(); 2].map(|()| add_address(&watched.org.id));
  let mut body = alert(&hot());
  body["channel"] = mail_to(&[&watched.address, &second, &left]);
  let made = team
    .owner
    .new_alert(&watched.pigeon.route("/alerts"), &body);
  remove_address(&watched.org.id, &left);

  watched.report(&[(now(), json!({ "temp": "31" }))]);

  let route = watched.pigeon.route("/alerts");
  assert_eq!(watched.state(&route, id_of(&made)).0, "Firing");
  let everyone = [&watched.address, &second, &left];
  let mails = everyone.map(|address| all_mail_to(address));
  assert_eq!(mails.each_ref().map(Vec::len), [1, 1, 0]);
  for (mail, other) in [(&mails[0][0], &second), (&mails[1][0], &watched.address)] {
    for (part, body) in parts(mail) {
      assert!(!body.contains(other.as_str()), "the {part} names the other");
    }
  }
}

/// Names and notes are the customer's own text, and a key is the device's, so none of them may
/// become a part of the page the mail is.
#[rstest]
fn text_that_looks_like_html_is_shown_as_it_is(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let [flock_name, name, title, note, key] =
    ["flock", "pigeon", "title", "note", "key"].map(|what| format!("<b>{what}</b> & №7"));
  let flock = new_customer.new_flock(&flock_name);
  let pigeon = new_pigeon_for(&new_customer, &flock, &name, None);
  let body = json!({
    "name": title, "notes": note, "channel": mail_to(&[]),
    "condition": { "Threshold": { "key": key, "comparator": "Gt", "value": 30.0, "hold_secs": 0 } },
  });
  new_customer.new_alert(&pigeon.route("/alerts"), &body);

  report(&pigeon, &json!([{ "metrics": { key.as_str(): "31" } }]));

  let mail = mail_sent_to(&new_customer.email);
  assert_eq!(
    mail.subject,
    format!("[PidgeIoT] Alert firing: {key} on {name}")
  );
  let shown = mail.html.replace("&lt;", "<").replace("&gt;", ">");
  let shown = shown.replace("&amp;", "&");
  for text in [&flock_name, &name, &title, &note, &key] {
    assert!(mail.text.contains(text), "the text lacks {text}");
    assert!(!mail.html.contains(text), "{text} is read as HTML");
    assert!(shown.contains(text), "the HTML lacks {text}");
  }
}

fn report(pigeon: &Pigeon, readings: &serde_json::Value) {
  let body = json!({ "reports": readings });
  let sent = pigeon.send("POST", "/telemetry", Some(&body));
  sent.expect_status(202);
}

fn parts(mail: &Mail) -> [(&'static str, &str); 2] {
  // The HTML begins with a line only a list of mails shows, which may give the time once more.
  let shown = mail.html.find("<table").map(|start| &mail.html[start..]);
  [
    ("text", &mail.text),
    ("HTML", shown.expect("the HTML has a table")),
  ]
}

/// How often a mail gives a time, as `26 Aug 2026, 15:10:09 EDT (19:10:09 UTC)`. The part in
/// brackets has its own date where that is another, and is left out for UTC itself. Whether there
/// are seconds is not decided here.
fn times_in(body: &str, time: i64, zone: &str) -> usize {
  let forms = ["HH24:MI", "HH24:MI:SS"].map(|clock| {
    let mut db = db();
    db.execute("SELECT set_config('TimeZone', $1, false)", &[&zone])
      .expect("Postgres knows the zone");
    let row = db.query_one(
      "SELECT to_char(there, 'FMDD Mon YYYY, ' || $2 || ' TZ'),
         to_char(utc, CASE WHEN utc::date = there::date THEN '' ELSE 'FMDD Mon YYYY, ' END || $2)
       FROM (SELECT to_timestamp($1::bigint::float8) AS there) AS one,
         LATERAL (SELECT there AT TIME ZONE 'UTC' AS utc) AS two",
      &[&time, &clock],
    );
    let row = row.expect("Postgres writes the time");
    let (there, utc): (String, String) = (row.get(0), row.get(1));
    match zone {
      "UTC" => there,
      _ => format!("{there} ({utc} UTC)"),
    }
  });
  assert!(!body.contains("UTC ("), "one time is given twice");
  forms
    .iter()
    .map(|form| body.matches(form.as_str()).count())
    .sum()
}

/// A zone where it was another day than in UTC at this time. One of the two always is.
fn zone_with_another_date(time: i64) -> String {
  let row = db().query_one(
    "SELECT zone FROM unnest(ARRAY['Pacific/Kiritimati', 'Pacific/Pago_Pago']) AS zone
     WHERE (to_timestamp($1::bigint::float8) AT TIME ZONE zone)::date
       <> (to_timestamp($1::bigint::float8) AT TIME ZONE 'UTC')::date LIMIT 1",
    &[&time],
  );
  row.expect("there is such a zone").get(0)
}

/// Above 30, on the first reading that is.
fn hot() -> serde_json::Value {
  json!({ "Threshold": { "key": "temp", "comparator": "Gt", "value": 30.0, "hold_secs": 0 } })
}
