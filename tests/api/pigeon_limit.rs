//! How many pigeons an account may have, by its plan.
//!
//! Each test has a customer of its own, because it fills the limit.

use rstest::rstest;
use serde_json::{Value, json};
use support::firmware::new_pigeon_for;
use support::flocks::new_empty_organization;
use support::http::Reply;
use support::{Customer, Timed, db, new_customer, timed};

#[rstest]
fn a_free_account_has_ten_pigeons_over_all_its_flocks(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let flocks = ["Porch lights", "Garden lights"].map(|name| new_customer.new_flock(name));
  let pigeons: Vec<_> = (0..10)
    .map(|n| new_pigeon_for(&new_customer, &flocks[n % 2], "Porch light", None))
    .collect();
  // One held back from alerts still counts.
  let suspended = json!({ "suspended": true });
  new_customer
    .send("PUT", &pigeons[0].route("/suspension"), Some(&suspended))
    .expect_status(200);
  let before = new_customer.flocks();

  let refused = flocks.each_ref().map(|flock| add(&new_customer, flock));

  for reply in refused {
    assert_eq!(reply.status, 403);
    assert!(
      reply.text.contains("10") && serde_json::from_str::<Value>(&reply.text).is_err(),
      "the refusal does not say the limit in plain text: {}",
      reply.text
    );
  }
  assert_eq!(new_customer.flocks(), before);
  for pigeon in &pigeons {
    assert_eq!(pigeon.send("GET", "/shadow", None).status, 200);
  }

  let gone = new_customer.send("DELETE", &pigeons[0].route(""), None);
  gone.expect_status(200);
  assert_eq!(add(&new_customer, &flocks[1]).status, 201);
  assert_eq!(add(&new_customer, &flocks[1]).status, 403);
}

/// The plan, the subscription and the granted plan of an organization, and how many it may have
/// before the next one is refused. The test writes all but the last pigeon itself.
#[rstest]
#[case::free("perch", "none", None, 10)]
#[case::granted_builder("perch", "none", Some("builder"), 50)]
#[case::granted_growth("perch", "none", Some("growth"), 250)]
#[case::granted_scale("perch", "none", Some("scale"), 1_500)]
#[case::granted_the_free_plan("perch", "none", Some("perch"), 10)]
#[case::granted_a_plan_that_does_not_exist("perch", "none", Some("eagle"), 10)]
#[case::cancelled_builder("builder", "canceled", None, 10)]
#[case::cancelled_builder_with_a_grant("scale", "canceled", Some("builder"), 50)]
fn an_account_that_pays_nothing_stops_at_its_plans_number(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] plan: &str,
  #[case] status: &str,
  #[case] grant: Option<&str>,
  #[case] most: i32,
) {
  let flocks = flocks_on(&new_customer, plan, status, grant);
  fill(&flocks[0], most - 1);

  let last = add(&new_customer, &flocks[1]);
  let refused = add(&new_customer, &flocks[1]);
  let count = stored(&flocks[1]);
  empty(&flocks[0]);

  assert_eq!((last.status, refused.status), (201, 403));
  assert!(
    refused.text.contains(&most.to_string()),
    "the refusal does not say the limit: {}",
    refused.text
  );
  assert_eq!(count, 1);
}

/// Each one more is billed instead. A subscription also outranks a larger plan that was granted.
#[rstest]
#[case::builder("builder", None, 50)]
#[case::growth("growth", None, 250)]
#[case::builder_with_a_grant("builder", Some("scale"), 50)]
fn an_account_that_pays_is_never_refused_a_pigeon(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] plan: &str,
  #[case] grant: Option<&str>,
  #[case] included: i32,
) {
  let flocks = flocks_on(&new_customer, plan, "active", grant);
  fill(&flocks[0], included);

  let over = [(); 2].map(|()| add(&new_customer, &flocks[1]).status);
  empty(&flocks[0]);

  assert_eq!(over, [201, 201]);
}

/// An account that lands above its limit keeps what it has.
#[rstest]
fn a_cancelled_account_keeps_its_pigeons_and_gets_no_more(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let flocks = flocks_on(&new_customer, "builder", "active", None);
  let pigeon = new_pigeon_for(&new_customer, &flocks[1], "Porch light", None);
  fill(&flocks[0], 20);

  subscribe(&new_customer, &flocks[0], "builder", "canceled", None);
  let refused = add(&new_customer, &flocks[1]);
  let kept = (stored(&flocks[0]), stored(&flocks[1]));
  empty(&flocks[0]);

  assert_eq!(refused.status, 403);
  assert_eq!(kept, (20, 1));
  assert_eq!(pigeon.send("GET", "/shadow", None).status, 200);
  let config = json!({ "brightness": 40 });
  assert_eq!(new_customer.configure(&pigeon, &config).status, 200);
}

/// Asks for one more pigeon.
fn add(customer: &Customer, flock: &str) -> Reply {
  let body = json!({
    "flock_id": flock, "connector": { "Https": { "endpoint": "", "token": "" } }
  });
  customer.send("POST", "/flock/pigeons", Some(&body))
}

/// Two flocks of a new organization on this plan.
fn flocks_on(customer: &Customer, plan: &str, status: &str, grant: Option<&str>) -> [String; 2] {
  let org = new_empty_organization(customer);
  let flocks = ["Porch lights", "Garden lights"].map(|name| {
    let flock = customer.new_flock(name);
    customer.transfer(&flock, &org).expect_status(200);
    flock
  });
  subscribe(customer, &flocks[0], plan, status, grant);
  flocks
}

/// Writes what the payment service's messages and a grant by hand would leave behind for the
/// organization this flock belongs to.
fn subscribe(customer: &Customer, flock: &str, plan: &str, status: &str, grant: Option<&str>) {
  let flock = customer.listed(flock).expect("the flock is listed");
  let org = flock["org_id"].as_str().expect("it has an organization");
  let written = db().execute(
    "UPDATE organizations SET plan = $2, subscription_status = $3, comp_plan = $4
     WHERE id = $1::text::uuid",
    &[&org, &plan, &status, &grant],
  );
  assert_eq!(written.expect("the plan can be written"), 1);
}

/// Writes this many pigeons into a flock. They have no device and no object behind them.
fn fill(flock: &str, count: i32) {
  let added = db().execute(
    "INSERT INTO pigeons (id, flock_id, connector, created_at, updated_at)
     SELECT encode(sha256(convert_to($1 || n, 'UTF8')), 'hex'), $1::text::uuid,
       '{\"Https\":{\"endpoint\":\"\",\"token\":\"\"}}', now(), now()
     FROM generate_series(1, $2::int) AS n",
    &[&flock, &count],
  );
  let added = added.expect("the rows are written");
  assert_eq!(i32::try_from(added), Ok(count));
}

/// Takes the written pigeons out again.
fn empty(flock: &str) {
  let deleted = db().execute(
    "DELETE FROM pigeons WHERE flock_id = $1::text::uuid",
    &[&flock],
  );
  deleted.expect("the rows are taken out");
}

fn stored(flock: &str) -> i64 {
  let row = db().query_one(
    "SELECT count(*) FROM pigeons WHERE flock_id = $1::text::uuid",
    &[&flock],
  );
  row.expect("the pigeons can be counted").get(0)
}
