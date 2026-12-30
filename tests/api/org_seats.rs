//! How many people an organization may have, by its plan: those in it and the invites still out.
//!
//! Each test has a customer of its own, because it changes the plan and fills it.

use rstest::rstest;
use support::flocks::{grant_plan, new_empty_organization};
use support::orgs::{expire_in, stored_org};
use support::{Customer, Timed, db, new_customer, timed};

/// The plan, the subscription and the granted plan, and how many seats that gives.
#[rstest]
#[case::free("perch", "none", None, 1)]
#[case::granted("perch", "none", Some("builder"), 3)]
#[case::paying("builder", "active", None, 3)]
#[case::a_subscription_before_a_grant("builder", "active", Some("scale"), 3)]
#[case::cancelled("builder", "canceled", None, 1)]
#[case::cancelled_with_a_grant("scale", "canceled", Some("builder"), 3)]
#[case::granted_a_plan_that_does_not_exist("perch", "none", Some("eagle"), 1)]
fn an_organization_stops_at_its_plans_seats(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] plan: &str,
  #[case] status: &str,
  #[case] grant: Option<&str>,
  #[case] seats: usize,
) {
  let org = org_on(&new_customer, plan, status, grant);
  // The owner has the first seat.
  for _ in 1..seats {
    new_customer.invite(&org, "someone.new@example.com", "member");
  }
  let before = stored_org(&org);

  let refused = new_customer.ask_to_invite(&org, "one.more@example.com", "member");

  assert_eq!(refused.status, 403);
  if seats == 1 {
    assert_eq!(
      refused.text,
      "Forbidden: the free tier includes 1 seat and this account already has 1 (members plus \
       pending invites) -- upgrade to add more"
    );
  } else {
    assert!(
      refused.text.contains("includes 3 seats"),
      "{}",
      refused.text
    );
  }
  assert_eq!(stored_org(&org), before);
}

/// The test writes the sixty invites itself.
#[rstest]
#[case::growth("growth")]
#[case::scale("scale")]
#[case::fleet("fleet")]
fn a_larger_plan_has_no_last_seat(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] plan: &str,
) {
  let org = org_on(&new_customer, "perch", "none", Some(plan));
  let written = db().execute(
    "INSERT INTO organization_invites (org_id, email, role, token_hash, expires_at, created_by)
     SELECT $1::text::uuid, 'someone.new@example.com', 'member', gen_random_uuid()::text,
       now() + interval '1 day', gen_random_uuid()
     FROM generate_series(1, 60)",
    &[&org],
  );
  assert_eq!(written.expect("the invites are written"), 60);

  let reply = new_customer.ask_to_invite(&org, "one.more@example.com", "member");

  assert_eq!(reply.status, 201);
}

/// A seat is taken by an invite that is still out or by who came with it, and is free again when
/// either is gone.
#[rstest]
fn a_seat_is_free_again_once_nobody_has_it(
  #[from(timed)] _timed: Timed,
  #[from(new_customer)] owner: Customer,
  #[from(new_customer)] guest: Customer,
) {
  let org = org_on(&owner, "perch", "none", Some("builder"));
  let one_more = || owner.ask_to_invite(&org, "one.more@example.com", "member");
  let [taken, revoked] = [(); 2].map(|()| owner.invite(&org, &guest.email, "member"));
  assert_eq!(one_more().status, 403);

  guest.accept(&taken.token).expect_status(201);
  assert_eq!(one_more().status, 403, "whoever came keeps the seat");

  let revoke = format!("/orgs/{org}/invites/{}", revoked.id);
  owner.send("DELETE", &revoke, None).expect_status(200);
  let expired = owner.invite(&org, "someone.new@example.com", "member");
  assert_eq!(one_more().status, 403);

  expire_in(&expired, -1);
  owner.invite(&org, "someone.new@example.com", "member");
  assert_eq!(one_more().status, 403);

  let leave = format!("/orgs/{org}/members/{}", guest.account_id());
  guest.send("DELETE", &leave, None).expect_status(200);
  assert_eq!(one_more().status, 201);
  assert_eq!(one_more().status, 403);
}

/// Neither whoever is there nor an invite already sent suffers from a smaller plan.
#[rstest]
fn a_smaller_plan_only_stops_new_invites(
  #[from(timed)] _timed: Timed,
  #[from(new_customer)] owner: Customer,
  #[from(new_customer)] guest: Customer,
) {
  let org = org_on(&owner, "perch", "none", Some("builder"));
  let invite = owner.invite(&org, &guest.email, "admin");
  grant_plan(&org, "perch");

  assert_eq!(guest.accept(&invite.token).status, 201);
  let refused = owner.ask_to_invite(&org, "one.more@example.com", "member");

  assert_eq!(refused.status, 403);
  let entry = guest.membership(&org).expect("the guest is in");
  assert_eq!(entry["role"], "admin");
  let people = owner.read(&format!("/orgs/{org}"))["members"].clone();
  assert_eq!(people.as_array().map(Vec::len), Some(2));
}

/// Someone who may not invite learns that, and not how full the organization is.
#[rstest]
fn a_full_organization_tells_only_its_managers(
  #[from(timed)] _timed: Timed,
  #[from(new_customer)] owner: Customer,
  #[from(new_customer)] guest: Customer,
) {
  let org = org_on(&owner, "perch", "none", Some("builder"));
  let invite = owner.invite(&org, &guest.email, "member");
  guest.accept(&invite.token).expect_status(201);
  grant_plan(&org, "perch");

  let refused = guest.ask_to_invite(&org, "one.more@example.com", "member");

  assert_eq!(refused.status, 403);
  assert!(!refused.text.contains("seat"), "{}", refused.text);
}

/// An organization with what the payment service's messages and a grant by hand would leave behind.
fn org_on(customer: &Customer, plan: &str, status: &str, grant: Option<&str>) -> String {
  let org = new_empty_organization(customer);
  let written = db().execute(
    "UPDATE organizations SET plan = $2, subscription_status = $3, comp_plan = $4
     WHERE id = $1::text::uuid",
    &[&org, &plan, &status, &grant],
  );
  assert_eq!(written.expect("the plan can be written"), 1);
  org
}
