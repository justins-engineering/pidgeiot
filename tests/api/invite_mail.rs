//! The mail that carries an invite.
//!
//! No failure here prints a mail, because it holds the invite's token.

use std::collections::BTreeSet;

use rstest::rstest;
use serde_json::json;
use support::db::db;
use support::flocks::{Caller, Team, shared_team};
use support::internal::new_identity;
use support::orgs::{Invite, mail_sent_to, mails_to};
use support::{Timed, timed};

const ROLES: [&str; 3] = ["owner", "admin", "member"];

/// Its two parts say the same: who invites, to what and as what, with the link of the answer.
#[rstest]
#[case(Caller::Owner, "owner")]
#[case(Caller::Owner, "member")]
#[case(Caller::Admin, "admin")]
fn an_invite_is_mailed_to_whom_it_is_for(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] sender: Caller,
  #[case] role: &str,
) {
  let org = team.new_org();
  let name = json!({ "name": "Garden Lights Ltd" });
  org
    .send(Caller::Owner, "PUT", "", Some(&name))
    .expect_status(200);
  let sender = team.customer(sender).expect("the sender is signed in");
  let address = new_address();

  let invite = sender.invite(&org.id, &address, role);

  let mail = mail_sent_to(&address);
  assert_eq!(
    mail.subject,
    "[PidgeIoT] Invitation to join Garden Lights Ltd"
  );
  let link = invite.answer["invite_url"].as_str().expect("a link");
  for (part, body) in [("text", &mail.text), ("HTML", &mail.html)] {
    assert!(body.contains(link), "the {part} lacks the link");
    assert!(
      body.contains(&sender.email),
      "the {part} does not name the sender"
    );
  }
  let href = format!("href=\"{link}\"");
  assert!(mail.html.contains(&href), "the link cannot be clicked");

  for (part, body) in [("text", &mail.text), ("HTML", &mail.html)] {
    let about = body
      .lines()
      .filter(|line| line.contains("Garden Lights Ltd"));
    let words = about.flat_map(|line| line.split(|c: char| !c.is_alphanumeric()));
    let named: BTreeSet<_> = words.filter(|word| ROLES.contains(word)).collect();
    assert_eq!(named, BTreeSet::from([role]), "the roles the {part} names");
  }
}

/// The name is the sender's own text, so it must not become a part of the page the mail is.
#[rstest]
fn a_name_that_looks_like_html_is_shown_as_it_is(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let name = "Lamps <b>& Sons</b> №7";
  org
    .send(Caller::Owner, "PUT", "", Some(&json!({ "name": name })))
    .expect_status(200);
  let address = new_address();

  org.invite(&address, "member");

  let mail = mail_sent_to(&address);
  assert_eq!(
    mail.subject,
    format!("[PidgeIoT] Invitation to join {name}")
  );
  assert!(mail.text.contains(name), "the text lacks the name");
  assert!(!mail.html.contains("<b>& Sons"), "the name is read as HTML");
  let read = mail.html.replace("&lt;", "<").replace("&gt;", ">");
  let read = read.replace("&amp;", "&");
  assert!(read.contains(name), "the HTML lacks the name");
}

/// The end of the invite, twice in the organization's own time with UTC beside it. Postgres works
/// out what the clocks there show.
#[rstest]
#[case::utc("UTC")]
#[case::new_york("America/New_York")]
#[case::tokyo("Asia/Tokyo")]
#[case::where_it_is_another_day("")]
fn the_mail_gives_the_end_in_the_organizations_time(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] zone: &str,
) {
  let zone = match zone {
    "" => zone_with_another_date(),
    named => named.to_owned(),
  };
  let org = team.new_org_of_the_owner();
  org
    .send(Caller::Owner, "PUT", "", Some(&json!({ "timezone": zone })))
    .expect_status(200);
  let address = new_address();

  let invite = org.invite(&address, "member");

  let mail = mail_sent_to(&address);
  // Whether the time has seconds is not decided here: the document shows them, the mail does not.
  let ends = ["HH24:MI", "HH24:MI:SS"].map(|time| end_of(&invite, &zone, time));
  for (part, body) in [("text", &mail.text), ("HTML", &mail.html)] {
    let shown: usize = ends
      .iter()
      .map(|end| body.matches(end.as_str()).count())
      .sum();
    assert_eq!(shown, 2, "how often the {part} says {ends:?}");
    // UTC is not said a second time beside itself.
    let twice = body.contains("UTC (");
    assert!(!twice, "the {part} gives one time twice");
  }
}

#[rstest]
fn a_refused_invite_is_not_mailed(#[from(timed)] _timed: Timed, #[from(shared_team)] team: &Team) {
  let org = team.new_org();
  let [refused, taken] = [(); 2].map(|()| new_address());

  let reply = team.member.ask_to_invite(&org.id, &refused, "member");
  assert_eq!(reply.status, 403);
  org.invite(&taken, "member");

  mail_sent_to(&taken);
  assert_eq!(mails_to(&refused).len(), 0);
}

/// An address no other test or run invites.
fn new_address() -> String {
  format!("guest-{}@example.com", new_identity())
}

/// A zone where it is now yesterday or tomorrow. One of the two always is.
fn zone_with_another_date() -> String {
  let row = db().query_one(
    "SELECT zone FROM unnest(ARRAY['Pacific/Kiritimati', 'Pacific/Pago_Pago']) AS zone
     WHERE (now() AT TIME ZONE zone)::date <> (now() AT TIME ZONE 'UTC')::date LIMIT 1",
    &[],
  );
  row.expect("there is such a zone").get(0)
}

/// When an invite ends, as `26 Aug 2026, 15:10 EDT (19:10 UTC)`. The part in brackets has its own
/// date where that is another, and is left out for UTC itself.
fn end_of(invite: &Invite, zone: &str, time: &str) -> String {
  let mut db = db();
  db.execute("SELECT set_config('TimeZone', $1, false)", &[&zone])
    .expect("Postgres knows the zone");
  let row = db.query_one(
    "SELECT to_char(expires_at, 'FMDD Mon YYYY, ' || $2 || ' TZ'),
       to_char(utc, CASE WHEN utc::date = expires_at::date THEN '' ELSE 'FMDD Mon YYYY, ' END || $2)
     FROM organization_invites, LATERAL (SELECT expires_at AT TIME ZONE 'UTC' AS utc) AS one
     WHERE id = $1::text::uuid",
    &[&invite.id, &time],
  );
  let row = row.expect("the invite is stored");
  let (there, utc): (String, String) = (row.get(0), row.get(1));
  match zone {
    "UTC" => there,
    _ => format!("{there} ({utc} UTC)"),
  }
}
