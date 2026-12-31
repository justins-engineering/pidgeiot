//! Who manages an organization's billing: its owners alone start a checkout, open the payment
//! provider's portal and change the plan.
//!
//! Who reads the plan is in `org_roles_org.rs`.

use rstest::rstest;
use serde_json::json;
use support::flocks::{Team, shared_team};
use support::http::Reply;
use support::{Timed, timed};

const BILLING: &str = "/billing";
const CHECKOUT: &str = "/billing/checkout";
const PORTAL: &str = "/billing/portal";
const PLAN: &str = "/billing/plan";

/// The body is one an owner may send, so that only the role is refused.
#[rstest]
#[case::an_admin("admin")]
#[case::a_member("member")]
#[case::a_viewer("viewer")]
fn nobody_but_an_owner_manages_the_billing(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] role: &str,
) {
  let org = team.new_org_of_the_owner();
  let person = &team.member;
  org.join(person, role);
  let kept = || (team.owner.read(&org.route(BILLING)), org.stored());
  let before = kept();
  assert_eq!(before.0["has_billing_account"], false);
  let plan = json!({ "plan": "builder" });

  let requests = [
    ("POST", CHECKOUT, Some(&plan)),
    ("POST", PORTAL, None),
    ("PUT", PLAN, Some(&plan)),
  ];
  let statuses =
    requests.map(|(method, rest, body)| person.send(method, &org.route(rest), body).status);

  assert_eq!(statuses, [403; 3], "checkout, portal and plan");
  assert_eq!(kept(), before);
}

/// The organization was granted its plan, so it starts without a subscription and without an
/// account at the payment provider. The checkout makes the account, which opens the portal.
#[rstest]
fn an_owner_manages_the_billing(#[from(timed)] _timed: Timed, #[from(shared_team)] team: &Team) {
  let org = team.new_org_of_the_owner();
  let owner = &team.owner;
  let has_account = || owner.read(&org.route(BILLING))["has_billing_account"].clone();
  let plan = json!({ "plan": "builder" });
  assert_eq!(has_account(), false, "before the checkout");

  let too_early = owner.send("POST", &org.route(PORTAL), None);
  assert_eq!(too_early.status, 409, "the portal without an account");
  let nothing_to_change = owner.send("PUT", &org.route(PLAN), Some(&plan));
  assert_eq!(
    nothing_to_change.status, 409,
    "the plan without a subscription"
  );
  assert_eq!(has_account(), false, "after the refusals");

  let checkout = owner.send("POST", &org.route(CHECKOUT), Some(&plan));
  assert_gives_a_url(&checkout, "the checkout");
  assert_eq!(has_account(), true, "after the checkout");

  let portal = owner.send("POST", &org.route(PORTAL), None);
  assert_gives_a_url(&portal, "the portal");
}

/// The document gives no number for this success, so any 2xx will do. The address is the payment
/// provider's and is never opened.
fn assert_gives_a_url(reply: &Reply, what: &str) {
  assert!(
    (200..300).contains(&reply.status),
    "{what} answered {}",
    reply.status
  );
  let answer = reply.json();
  let url = answer["url"].as_str().unwrap_or_default();
  assert!(!url.is_empty(), "{what} gives no url");
}
