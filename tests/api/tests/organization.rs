//! Who in an organization may see and change its billing, its tax details and its people.

use std::sync::LazyLock;

use rstest::rstest;
use serde_json::{Value, json};
use support::{Org, Person, store};

/// An organization with a person at each role.
struct Shared {
  org: Org,
  owner: Person,
  admin: Person,
  member: Person,
}

static SHARED: LazyLock<Shared> = LazyLock::new(|| {
  let owner = Person::new("owner");
  let admin = Person::new("admin");
  let member = Person::new("member");
  let org = Org::new(&owner);
  org.set_role(&admin, "admin");
  org.set_role(&member, "member");
  Shared {
    org,
    owner,
    admin,
    member,
  }
});

fn path(route: &str) -> String {
  format!("/orgs/{}{route}", SHARED.org.id)
}

#[rstest]
#[case::pay("POST", "/billing/checkout", Some(json!({ "plan": "builder" })))]
#[case::portal("POST", "/billing/portal", None)]
#[case::change_plan("PUT", "/billing/plan", Some(json!({ "plan": "builder" })))]
#[case::tax_details("GET", "/business-details", None)]
#[case::change_tax_details(
  "PUT",
  "/business-details",
  Some(json!({ "business_name": "Depot Co", "tax_id": null, "tax_id_type": "none" }))
)]
fn only_an_owner_gets_past_the_billing_check(
  #[case] method: &str,
  #[case] route: &str,
  #[case] body: Option<Value>,
) {
  for person in [&SHARED.admin, &SHARED.member] {
    let answer = person.call(method, &path(route), body.clone());
    assert_eq!(answer.status, 403, "{}", answer.body);
  }
  // Stripe is not set up locally, so a paid route may still fail for the owner, but not here.
  let answer = SHARED.owner.call(method, &path(route), body);
  assert_ne!(answer.status, 403, "{}", answer.body);
}

#[rstest]
#[case::owner(&SHARED.owner, 200)]
#[case::admin(&SHARED.admin, 200)]
#[case::member(&SHARED.member, 403)]
fn plan_and_usage_are_for_owners_and_admins(#[case] person: &Person, #[case] status: u16) {
  assert_eq!(person.call("GET", &path("/billing"), None).status, status);
}

#[test]
fn a_member_learns_only_that_the_organization_is_paused_or_at_a_limit() {
  let owner = Person::new("owner");
  let member = Person::new("member");
  let org = Org::new(&owner);
  org.set_role(&member, "member");
  let notice = format!("/orgs/{}/notice", org.id);
  let read = || member.call("GET", &notice, None).ok();
  assert_eq!(read(), json!({ "notice": null }));

  // The free tier holds 10 devices and 300,000 messages a month.
  store()
    .execute(
      "UPDATE organizations SET comp_plan = NULL WHERE id = $1::text::uuid",
      &[&org.id],
    )
    .expect("plan taken back");
  let flock = org.new_flock(&owner);
  for _ in 0..10 {
    owner.new_pigeon(&flock);
  }
  assert_eq!(read(), json!({ "notice": "at_limit" }));

  store()
    .execute(
      "INSERT INTO billing_usage_periods
         (owner_kind, owner_id, period_start, period_end, billable_messages)
       VALUES ('org', $1::text::uuid, date_trunc('month', now()),
         date_trunc('month', now()) + interval '1 month', 300000)",
      &[&org.id],
    )
    .expect("usage recorded");
  assert_eq!(read(), json!({ "notice": "paused" }));

  let stranger = Person::new("stranger");
  assert_eq!(stranger.call("GET", &notice, None).status, 403);
}

#[test]
fn an_admin_changes_roles_but_never_an_owners() {
  let owner = Person::new("owner");
  let admin = Person::new("admin");
  let other = Person::new("other");
  let org = Org::new(&owner);
  org.set_role(&admin, "admin");
  org.set_role(&other, "member");
  let set = |by: &Person, who: &Person, role: &str| {
    let path = format!("/orgs/{}/members/{}", org.id, who.id);
    by.call("PUT", &path, Some(json!({ "role": role })))
  };

  let raised = set(&admin, &other, "admin");
  assert_eq!(raised.status, 200, "{}", raised.body);
  assert_eq!(raised.body["role"], json!("admin"));
  assert_eq!(set(&admin, &other, "member").status, 200);

  assert_eq!(set(&admin, &other, "owner").status, 403);
  assert_eq!(set(&admin, &admin, "owner").status, 403);
  assert_eq!(set(&admin, &owner, "member").status, 403);
  assert_eq!(set(&other, &admin, "member").status, 403);
  assert_eq!(set(&owner, &other, "owner").status, 200);
}
