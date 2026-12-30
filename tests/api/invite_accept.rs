//! Joining an organization with an invite's token, `POST /invites/accept`.

use rstest::rstest;
use serde_json::json;
use support::flocks::{Caller, Team, shared_team};
use support::orgs::expire_in;
use support::timing::wait_until;
use support::{Customer, Timed, new_customer, timed};

/// The invite went to another address than the one they signed up with, which the document allows.
#[rstest]
#[case("owner")]
#[case("admin")]
#[case("member")]
fn whoever_has_the_token_joins_in_the_role_it_gives(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] role: &str,
) {
  let org = team.new_org_of_the_owner();
  let invite = org.invite("another.address@example.com", role);

  let reply = team.member.accept(&invite.token);

  assert_eq!(reply.status, 201);
  let joined = reply.json();
  assert_eq!(joined["organization"], org.detail()["organization"]);
  assert_eq!(joined["role"], role);
  assert_eq!(team.member.membership(&org.id), Some(joined));

  let detail = org.detail();
  assert_eq!(detail["invites"], json!([]));
  let people = detail["members"].as_array().expect("the people are a list");
  let person = people.iter().find(|one| one["email"] == team.member.email);
  let person = person.expect("they are listed with the address they signed up with");
  assert_eq!(person["user_id"], team.user_id(&team.member));
  assert_eq!(person["role"], role);
  assert_eq!(person["invited_by"], team.user_id(&team.owner));
  assert_eq!(people.len(), 2);

  // What the role lets them do.
  wait_until("the role counts", || {
    let invites = org.send(Caller::Member, "GET", "/invites", None).status;
    let read = org.send(Caller::Member, "GET", "", None).status;
    read == 200 && invites == if role == "member" { 403 } else { 200 }
  });
}

#[rstest]
fn a_token_works_once(#[from(timed)] _timed: Timed, #[from(shared_team)] team: &Team) {
  let org = team.new_org_of_the_owner();
  let invite = org.invite(&team.member.email, "member");
  team.member.accept(&invite.token).expect_status(201);
  let before = org.stored();

  let reply = team.stranger.accept(&invite.token);

  assert_eq!(reply.status, 404);
  assert_eq!(team.stranger.membership(&org.id), None);
  assert_eq!(org.stored(), before);
}

/// The test moves the invite's end itself, because no test can wait seven days.
#[rstest]
fn a_token_works_until_its_invite_expires(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let [expired, almost] = [(); 2].map(|()| org.invite(&team.member.email, "member"));
  expire_in(&expired, -1);
  expire_in(&almost, 60);
  let before = org.stored();

  let refused = team.member.accept(&expired.token);

  assert_eq!(refused.status, 404);
  assert_eq!(org.stored(), before);
  assert_eq!(team.member.accept(&almost.token).status, 201);
}

/// Not even for a better role. The invite stays good for whom it was meant for.
#[rstest]
fn someone_already_there_does_not_use_up_an_invite(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org();
  let invite = org.invite("someone.new@example.com", "admin");
  let before = org.stored();

  let reply = team.member.accept(&invite.token);

  assert_eq!(reply.status, 409);
  assert_eq!(org.stored(), before);
  assert_eq!(team.stranger.accept(&invite.token).status, 201);
}

#[rstest]
fn someone_signed_out_does_not_use_up_an_invite(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let invite = org.invite(&team.member.email, "member");
  let before = org.stored();

  let body = json!({ "token": invite.token });
  let reply = team.send(Caller::SignedOut, "POST", "/invites/accept", Some(&body));

  assert_eq!(reply.status, 401);
  assert!(org.stored() == before, "the invite was used up");
}

/// Someone who was removed is not let back in by the token they once used, but is by a new one.
#[rstest]
fn someone_removed_comes_back_only_with_a_new_invite(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let first = org.invite(&team.member.email, "admin");
  team.member.accept(&first.token).expect_status(201);
  let remove = format!("/members/{}", team.user_id(&team.member));
  org
    .send(Caller::Owner, "DELETE", &remove, None)
    .expect_status(200);

  assert_eq!(team.member.accept(&first.token).status, 404);
  assert_eq!(team.member.membership(&org.id), None);

  let second = org.invite(&team.member.email, "member");
  assert_eq!(team.member.accept(&second.token).status, 201);
  let entry = team.member.membership(&org.id).expect("they are back");
  assert_eq!(entry["role"], "member");
}

/// A customer of its own, whose list no other test adds to.
#[rstest]
#[case::made_up(r#"{"token":"never-a-token"}"#, 404)]
#[case::nothing("", 400)]
#[case::no_token("{}", 400)]
#[case::null(r#"{"token":null}"#, 400)]
#[case::a_number(r#"{"token":7}"#, 400)]
#[case::cut_off(r#"{"token":"never-a-token""#, 400)]
fn a_token_that_never_was_lets_nobody_in(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] body: &str,
  #[case] status: u16,
) {
  let reply = new_customer.send_text("POST", "/invites/accept", Some(body));

  assert_eq!(reply.status, status);
  assert_eq!(new_customer.read("/orgs"), json!([]));
}
