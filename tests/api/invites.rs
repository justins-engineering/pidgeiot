//! Inviting someone to an organization, and taking an invite back: `POST` and
//! `GET /orgs/:org_id/invites` and `DELETE /orgs/:org_id/invites/:invite_id`.
//!
//! What the mail says is in `invite_mail.rs`, and what the invited person does in
//! `invite_accept.rs`.

use rstest::rstest;
use serde_json::{Value, json};
use support::db::{db, unix_seconds};
use support::flocks::{Caller, NO_FLOCK, Team, shared_team};
use support::orgs::expire_in;
use support::timing::now;
use support::{Timed, timed};

#[rstest]
#[case("owner")]
#[case("admin")]
#[case("member")]
fn an_invite_is_out_for_seven_days(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] role: &str,
) {
  let org = team.new_org();

  let invite = org.invite("someone.new@example.com", role);

  let sent = &invite.answer["invite"];
  assert_eq!(sent["org_id"], org.id);
  assert_eq!(sent["email"], "someone.new@example.com");
  assert_eq!(sent["role"], role);
  assert_eq!(sent["created_by"], team.user_id(&team.owner));
  let created = time(&sent["created_at"]);
  assert!((now() - created).abs() < 60, "it was made just now");
  let days = time(&sent["expires_at"]) - created - 7 * 24 * 60 * 60;
  assert!(days.abs() < 60, "it is off by {days} seconds");

  let list = team.owner.read(&org.route("/invites"));
  assert_eq!(list, json!([sent]));
  assert_eq!(org.detail()["invites"], list);
  assert_eq!(team.admin.read(&org.route("/invites")), list);
}

/// The token is in the answer to the sender and nowhere else: what is stored is its hash.
#[rstest]
fn a_token_is_shown_once(#[from(timed)] _timed: Timed, #[from(shared_team)] team: &Team) {
  let org = team.new_org_of_the_owner();
  let [invite, other] = [(); 2].map(|()| org.invite("someone.new@example.com", "member"));

  let link = invite.answer["invite_url"].as_str().unwrap_or_default();
  let dashboard = support::stack::address("TEST_DASHBOARD_URL");
  assert!(
    link == format!("{dashboard}/invite?token={}", invite.token),
    "the link does not open the invite page with the token"
  );
  // 128 bits take 22 characters even where each of them holds six.
  assert!(invite.token.len() >= 22, "the token is too short");
  assert!(invite.token != other.token, "two invites have one token");

  let row = db().query_one(
    "SELECT token_hash = encode(sha256(convert_to($2, 'UTF8')), 'hex'),
       position($2 IN organization_invites::text) = 0
     FROM organization_invites WHERE id = $1::text::uuid",
    &[&invite.id, &invite.token],
  );
  let row = row.expect("the invite is stored");
  assert!(row.get::<_, bool>(0), "the stored hash is not the token's");
  assert!(row.get::<_, bool>(1), "the token itself is stored");
  for route in [org.route(""), org.route("/invites")] {
    let reply = team.owner.send("GET", &route, None).expect_status(200);
    assert!(reply.text.contains(&invite.id), "the invite is not shown");
    assert!(!reply.text.contains(&invite.token), "the token is shown");
  }
}

#[rstest]
#[case::nothing("")]
#[case::empty("{}")]
#[case::no_address(r#"{"role":"member"}"#)]
#[case::null_as_address(r#"{"email":null,"role":"member"}"#)]
#[case::empty_address(r#"{"email":"","role":"member"}"#)]
#[case::no_mail_address(r#"{"email":"someone.new","role":"member"}"#)]
#[case::no_role(r#"{"email":"someone.new@example.com"}"#)]
#[case::unknown_role(r#"{"email":"someone.new@example.com","role":"boss"}"#)]
#[case::a_number_as_role(r#"{"email":"someone.new@example.com","role":1}"#)]
#[case::cut_off(r#"{"email":"someone.new@example.com","role":"member""#)]
fn an_invite_without_an_address_and_a_role_is_not_sent(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] body: &str,
) {
  let org = team.new_org_of_the_owner();
  let before = org.stored();

  let reply = team
    .owner
    .send_text("POST", &org.route("/invites"), Some(body));

  assert_eq!(reply.status, 400);
  assert_eq!(org.stored(), before);
}

#[rstest]
fn a_revoked_invite_lets_nobody_in(#[from(timed)] _timed: Timed, #[from(shared_team)] team: &Team) {
  let org = team.new_org_of_the_owner();
  let [revoked, kept] = [(); 2].map(|()| org.invite("someone.new@example.com", "member"));
  let route = format!("/invites/{}", revoked.id);

  let reply = org.send(Caller::Owner, "DELETE", &route, None);

  assert_eq!(reply.status, 200);
  let left = json!([kept.answer["invite"]]);
  assert_eq!(team.owner.read(&org.route("/invites")), left);
  assert_eq!(team.stranger.accept(&revoked.token).status, 404);
  assert_eq!(team.stranger.membership(&org.id), None);

  // Again, and one that never was: neither is an error.
  for route in [route, format!("/invites/{NO_FLOCK}")] {
    assert_eq!(org.send(Caller::Owner, "DELETE", &route, None).status, 200);
  }
  assert_eq!(team.owner.read(&org.route("/invites")), left);
}

/// Revoking an invite that has done its work does not put the person out.
#[rstest]
fn only_an_invite_still_out_is_listed(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let [spent, expired, out] = [(); 3].map(|()| org.invite("someone.new@example.com", "member"));
  team.member.accept(&spent.token).expect_status(201);
  expire_in(&expired, -1);

  let left = json!([out.answer["invite"]]);
  assert_eq!(team.owner.read(&org.route("/invites")), left);
  assert_eq!(org.detail()["invites"], left);

  let revoke = format!("/invites/{}", spent.id);
  let reply = org.send(Caller::Owner, "DELETE", &revoke, None);
  assert_eq!(reply.status, 200);
  assert!(team.member.membership(&org.id).is_some());
}

fn time(value: &Value) -> i64 {
  unix_seconds(value.as_str().expect("a time is text"))
}
