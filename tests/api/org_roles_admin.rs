//! What an admin does with the role `viewer`: they give it to a colleague, then raise them to
//! admin, and they invite someone at it.

use std::collections::BTreeMap;

use rstest::rstest;
use serde_json::{Value, json};
use support::flocks::{Caller, Team, shared_team};
use support::orgs::Org;
use support::{Timed, timed};

/// An organization of its own, because someone's role changes in it.
#[rstest]
fn an_admin_gives_a_member_another_role(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org();
  let email = &team.member.email;
  let route = format!("/members/{}", team.user_id(&team.member));
  let mut expected = people(&org);

  for role in ["viewer", "admin"] {
    let body = json!({ "role": role });
    let reply = org.send(Caller::Admin, "PUT", &route, Some(&body));

    assert_eq!(reply.status, 200, "to {role}");
    let answer = reply.json();
    assert_eq!(answer["email"], *email, "to {role}");
    assert_eq!(answer["role"], role);
    let person = expected.get_mut(email).expect("they are listed");
    person["role"] = json!(role);
    assert_eq!(people(&org), expected, "to {role}");
  }
}

/// An organization of its own, because someone joins it.
#[rstest]
fn an_admin_lets_someone_in_to_look(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  org.let_in(&team.admin, "admin");
  let guest = &team.member;

  let invited = team.admin.ask_to_invite(&org.id, &guest.email, "viewer");
  assert_eq!(invited.status, 201);
  let invite = invited.json();
  let token = invite["token"].as_str().expect("an invite has a token");
  let joined = guest.accept(token);

  assert_eq!(joined.status, 201);
  assert_eq!(joined.json()["role"], "viewer");
  let entry = guest.membership(&org.id).expect("it is in their list");
  assert_eq!(entry["role"], "viewer");
}

/// The organization's people by address, as its owner reads them. The document gives no order.
fn people(org: &Org) -> BTreeMap<String, Value> {
  let detail = org.detail();
  let people = detail["members"].as_array().expect("the people are a list");
  let by_address = people.iter().map(|one| {
    let email = one["email"].as_str().expect("a member has an address");
    (email.to_owned(), one.clone())
  });
  let by_address: BTreeMap<_, _> = by_address.collect();
  assert_eq!(by_address.len(), people.len(), "everyone is listed once");
  by_address
}
