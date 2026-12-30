//! Moving a personal flock into an organization, `POST /flocks/:flock_id/transfer`.

use rstest::rstest;
use serde_json::{Value, json};
use support::firmware::new_pigeon_for;
use support::flocks::{
  Caller, NO_FLOCK, Team, grant_plan, new_empty_organization, shared_team, stored_flock,
};
use support::{Customer, Pigeon, Timed, new_customer, timed};

#[rstest]
#[case(Caller::Owner)]
#[case(Caller::Admin)]
fn a_manager_moves_their_flock_and_its_pigeons_to_the_organization(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] caller: Caller,
) {
  let customer = team.customer(caller).expect("the caller is signed in");
  let flock = customer.new_flock("Porch lights");
  let pigeons = [(); 2].map(|()| new_pigeon_for(customer, &flock, "Porch light", None));
  let routes = pigeons.each_ref().map(|one| format!("/pigeons/{}", one.id));
  for route in &routes {
    assert_eq!(team.member.send("GET", route, None).status, 403);
  }

  let reply = customer.transfer(&flock, &team.org);

  assert_eq!(reply.status, 200);
  let moved = reply.json();
  assert_eq!(moved["id"], flock.as_str());
  assert_eq!(moved["name"], "Porch lights");
  assert_eq!(moved["org_id"], team.org);
  let listed = team.member.listed(&flock).expect("a member sees the flock");
  assert_eq!(listed["org_id"], team.org);

  let user = team.user_id(customer);
  for (pigeon, route) in pigeons.iter().zip(&routes) {
    let access = customer.send("GET", &format!("{route}/acl"), None);
    let access = access.expect_status(200).json();
    let access = access.as_array().expect("the access list is a list");
    for entity in [&team.org, &user] {
      let row = json!({ "entity_id": entity, "role": "owner" });
      assert!(access.contains(&row), "{row} is missing from {access:?}");
    }
    assert_eq!(access.len(), 2, "nobody else has access: {access:?}");
    // The device notices nothing.
    assert_eq!(pigeon.send("GET", "/shadow", None).status, 200);
    assert_eq!(team.member.send("GET", route, None).status, 200);
    assert_eq!(team.member.send("DELETE", route, None).status, 403);
    assert_eq!(team.stranger.send("GET", route, None).status, 403);
    assert_eq!(team.admin.send("DELETE", route, None).status, 200);
  }
}

#[rstest]
fn a_plain_member_does_not_move_a_flock_to_the_organization(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let (flock, pigeon) = flock_with_a_pigeon(&team.member);

  refuses(
    &team.member,
    &flock,
    &team.org,
    403,
    (&team.member, &pigeon),
  );
}

#[rstest]
fn a_flock_does_not_go_to_an_organization_its_owner_is_not_in(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let (flock, pigeon) = flock_with_a_pigeon(&team.owner);
  let pigeon = (&team.owner, &pigeon);

  refuses(&team.owner, &flock, &team.strangers_org, 403, pigeon);
  refuses(&team.owner, &flock, NO_FLOCK, 403, pigeon);
}

#[rstest]
#[case(Caller::Owner)]
#[case(Caller::Admin)]
fn a_manager_does_not_take_a_members_flock(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] caller: Caller,
) {
  let customer = team.customer(caller).expect("the caller is signed in");
  let (flock, pigeon) = flock_with_a_pigeon(&team.member);

  refuses(customer, &flock, &team.org, 403, (&team.member, &pigeon));
}

/// A customer of its own, because it needs two organizations with one owner, and the free plan
/// allows a second only once the first has a larger one.
#[rstest]
fn an_organizations_flock_does_not_move_again(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let first = new_empty_organization(&new_customer);
  grant_plan(&first, "builder");
  let second = new_empty_organization(&new_customer);
  let (flock, pigeon) = flock_with_a_pigeon(&new_customer);
  let pigeon = (&new_customer, &pigeon);
  new_customer.transfer(&flock, &first).expect_status(200);

  refuses(&new_customer, &flock, &first, 409, pigeon);
  refuses(&new_customer, &flock, &second, 409, pigeon);
}

#[rstest]
#[case::no_organization("{}")]
#[case::null(r#"{"org_id":null}"#)]
#[case::a_number(r#"{"org_id":7}"#)]
#[case::no_id(r#"{"org_id":"porch"}"#)]
#[case::cut_off(r#"{"org_id":"ORG""#)]
#[case::no_json("ORG")]
#[case::nothing("")]
fn a_transfer_without_an_organization_is_refused(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] body: &str,
) {
  let flock = team.owner.new_flock("Porch lights");
  let before = stored_flock(&flock);
  let body = body.replace("ORG", &team.org);

  let route = format!("/flocks/{flock}/transfer");
  let reply = team.owner.send_text("POST", &route, Some(&body));

  assert_eq!(reply.status, 400);
  assert_eq!(stored_flock(&flock), before);
}

fn flock_with_a_pigeon(customer: &Customer) -> (String, Pigeon) {
  let flock = customer.new_flock("Porch lights");
  let pigeon = new_pigeon_for(customer, &flock, "Porch light", None);
  (flock, pigeon)
}

/// The move is refused, and neither the flock nor who may use its pigeon has changed. The pigeon
/// comes with the customer who may read its access list.
#[track_caller]
fn refuses(
  customer: &Customer,
  flock: &str,
  org: &str,
  status: u16,
  (keeper, pigeon): (&Customer, &Pigeon),
) {
  let access = || {
    let list = keeper.send("GET", &format!("/pigeons/{}/acl", pigeon.id), None);
    let list = list.expect_status(200).json();
    let mut rows = list.as_array().expect("the access list is a list").clone();
    // The document promises no order.
    rows.sort_by_key(Value::to_string);
    rows
  };
  let before = (stored_flock(flock), access());
  assert!(before.0.is_some(), "the flock is stored");

  let reply = customer.transfer(flock, org);

  assert_eq!(reply.status, status);
  assert_eq!((stored_flock(flock), access()), before);
}
