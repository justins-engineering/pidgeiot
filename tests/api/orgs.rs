//! A customer's organizations: making, listing, reading, renaming and deleting one.
//!
//! Who may do which of it is in `org_access.rs`.

use rstest::rstest;
use serde_json::{Value, json};
use support::db::{db, unix_seconds};
use support::flocks::{Caller, Team, grant_plan, new_empty_organization, shared_team};
use support::orgs::stored_org;
use support::timing::now;
use support::{Customer, Timed, new_customer, timed};

/// A customer of its own, because a free account may own one organization.
#[rstest]
fn a_new_organization_belongs_to_whoever_made_it(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let name = "Backyard \"Coop\" №7 🐦";
  assert_eq!(new_customer.read("/orgs"), json!([]));

  let reply = new_customer.send("POST", "/orgs", Some(&json!({ "name": name })));

  assert_eq!(reply.status, 201);
  let org = reply.json();
  let id = org["id"].as_str().expect("an organization has an id");
  let route = format!("/orgs/{id}");
  assert_eq!(reply.header("location"), Some(route.as_str()));
  assert_eq!(org["name"], name);
  assert_eq!(org["timezone"], "UTC");
  assert!((now() - time(&org["created_at"])).abs() < 60);
  assert_eq!(
    new_customer.read("/orgs"),
    json!([{ "organization": org, "role": "owner" }])
  );

  let detail = new_customer.read(&route);
  assert_eq!(detail["organization"], org);
  assert_eq!(detail["caller_role"], "owner");
  assert_eq!(detail["invites"], json!([]));
  let members = detail["members"].as_array().expect("the people are a list");
  assert_eq!(members.len(), 1);
  assert_eq!(members[0]["user_id"], new_customer.account_id());
  assert_eq!(members[0]["email"], new_customer.email);
  assert_eq!(members[0]["role"], "owner");
  assert_eq!(members[0]["invited_by"], Value::Null);
}

#[rstest]
#[case::nothing("")]
#[case::no_name("{}")]
#[case::null(r#"{"name":null}"#)]
#[case::a_number(r#"{"name":7}"#)]
#[case::a_list(r#"["Porch Lights Ltd"]"#)]
#[case::cut_off(r#"{"name":"Porch Lights Ltd""#)]
#[case::no_json("Porch Lights Ltd")]
fn an_organization_without_a_name_is_not_made(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] body: &str,
) {
  let reply = new_customer.send_text("POST", "/orgs", Some(body));

  assert_eq!(reply.status, 400);
  assert_eq!(new_customer.read("/orgs"), json!([]));
}

/// The list shows each person their own role, and only the organizations they are in.
#[rstest]
#[case(Caller::Owner, "owner")]
#[case(Caller::Admin, "admin")]
#[case(Caller::Member, "member")]
fn everyone_reads_the_organization_they_are_in(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] caller: Caller,
  #[case] role: &str,
) {
  let org = team.new_org();
  let invite = org.invite("someone.new@example.com", "member");
  let customer = team.customer(caller).expect("the caller is signed in");

  let entry = customer
    .membership(&org.id)
    .expect("the organization is listed");
  let reply = org.send(caller, "GET", "", None);

  assert_eq!(entry["role"], role);
  assert_eq!(team.stranger.membership(&org.id), None);
  assert_eq!(reply.status, 200);
  let detail = reply.json();
  assert_eq!(detail["organization"], entry["organization"]);
  assert_eq!(detail["caller_role"], role);
  let owner = team.user_id(&team.owner);
  let mut people: Vec<_> = detail["members"]
    .as_array()
    .expect("the people are a list")
    .iter()
    .map(|one| [&one["email"], &one["role"], &one["invited_by"]].map(Value::clone))
    .collect();
  people.sort_by_key(|one| one[1].to_string());
  let owner = json!(owner);
  assert_eq!(
    people,
    [
      [json!(team.admin.email), json!("admin"), owner.clone()],
      [json!(team.member.email), json!("member"), owner],
      [json!(team.owner.email), json!("owner"), Value::Null],
    ]
  );
  // Whom else it invites is no plain member's business.
  let invites = detail["invites"]
    .as_array()
    .expect("the invites are a list");
  let invites: Vec<_> = invites.iter().map(|one| &one["id"]).collect();
  match caller {
    Caller::Member => assert!(invites.is_empty()),
    _ => assert_eq!(invites, [&json!(invite.id)]),
  }
}

#[rstest]
#[case::name(json!({ "name": "Garden Lights Ltd" }), "Garden Lights Ltd", "Europe/Dublin")]
#[case::zone(json!({ "timezone": "Asia/Tokyo" }), "Porch Lights Ltd", "Asia/Tokyo")]
#[case::both(
  json!({ "name": "Garden Lights Ltd", "timezone": "Asia/Tokyo" }),
  "Garden Lights Ltd",
  "Asia/Tokyo"
)]
#[case::another_name_for_a_zone(
  json!({ "timezone": "US/Eastern" }),
  "Porch Lights Ltd",
  "US/Eastern"
)]
#[case::a_zone_in_small_letters(
  json!({ "timezone": "america/new_york" }),
  "Porch Lights Ltd",
  "America/New_York"
)]
fn a_change_keeps_what_it_does_not_name(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] change: Value,
  #[case] name: &str,
  #[case] zone: &str,
) {
  let org = team.new_org_of_the_owner();
  let first = json!({ "timezone": "Europe/Dublin" });
  org
    .send(Caller::Owner, "PUT", "", Some(&first))
    .expect_status(200);
  let before = org.detail();

  let reply = org.send(Caller::Owner, "PUT", "", Some(&change));

  assert_eq!(reply.status, 200);
  let changed = reply.json();
  let after = org.detail();
  assert_eq!(after["organization"], changed);
  assert_eq!(changed["id"], org.id);
  assert_eq!(changed["name"], name);
  assert_eq!(changed["timezone"], zone);
  assert_eq!(changed["created_at"], before["organization"]["created_at"]);
  assert_eq!(after["members"], before["members"]);
}

/// A good part beside a bad one is not kept either.
#[rstest]
#[case::nothing("")]
#[case::no_field("{}")]
#[case::another_field(r#"{"colour":"green"}"#)]
#[case::empty_name(r#"{"name":""}"#)]
#[case::blank_name(r#"{"name":"  ","timezone":"Asia/Tokyo"}"#)]
#[case::a_number_as_name(r#"{"name":7}"#)]
#[case::unknown_zone(r#"{"name":"Garden Lights Ltd","timezone":"America/Atlantis"}"#)]
#[case::an_abbreviation(r#"{"timezone":"EDT"}"#)]
#[case::an_offset(r#"{"timezone":"UTC+2"}"#)]
#[case::empty_zone(r#"{"timezone":""}"#)]
#[case::a_number_as_zone(r#"{"timezone":7}"#)]
#[case::cut_off(r#"{"name":"Garden Lights Ltd""#)]
fn a_change_that_cannot_be_used_changes_nothing(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] body: &str,
) {
  let org = team.new_org_of_the_owner();
  let before = org.stored();

  let reply = team.owner.send_text("PUT", &org.route(""), Some(body));

  assert_eq!(reply.status, 400);
  assert_eq!(org.stored(), before);
}

/// Nothing of it is left: neither anyone's part in it nor the invite that is still out.
#[rstest]
fn a_deleted_organization_is_gone_for_everyone(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org();
  let invite = org.invite("someone.new@example.com", "member");

  let reply = org.send(Caller::Owner, "DELETE", "", None);

  assert_eq!((reply.status, reply.text.as_str()), (200, ""));
  assert_eq!(stored_org(&org.id), None);
  assert_eq!(rows_left(&org.id), 0);
  for customer in [&team.owner, &team.admin, &team.member] {
    assert_eq!(customer.membership(&org.id), None);
  }
  let read = org.send(Caller::Owner, "GET", "", None).status;
  assert!(matches!(read, 403 | 404), "reading it is answered {read}");
  assert_eq!(team.stranger.accept(&invite.token).status, 404);
}

#[rstest]
fn an_organization_with_a_flock_is_not_deleted(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org();
  let flock = team.admin.new_flock("Porch lights");
  team.admin.transfer(&flock, &org.id).expect_status(200);
  let before = org.stored();

  let refused = org.send(Caller::Owner, "DELETE", "", None);

  assert_eq!(refused.status, 409);
  assert_eq!(org.stored(), before);
  let kept = team
    .member
    .listed(&flock)
    .expect("the flock is still there");
  assert_eq!(kept["org_id"], org.id);

  let gone = team.admin.send("DELETE", &format!("/flocks/{flock}"), None);
  gone.expect_status(200);
  assert_eq!(org.send(Caller::Owner, "DELETE", "", None).status, 200);
  assert_eq!(stored_org(&org.id), None);
}

/// A customer of its own, as in the tests below, because it fills the limit.
#[rstest]
fn a_free_account_owns_one_organization_at_a_time(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let first = new_empty_organization(&new_customer);
  let before = new_customer.read("/orgs");

  let body = json!({ "name": "Garden Lights Ltd" });
  let refused = new_customer.send("POST", "/orgs", Some(&body));

  assert_eq!(refused.status, 403);
  assert_eq!(
    refused.text,
    "Forbidden: an account may own one organization on the free tier and this account already \
     has one -- upgrade that organization to add more"
  );
  assert_eq!(new_customer.read("/orgs"), before);

  let gone = new_customer.send("DELETE", &format!("/orgs/{first}"), None);
  gone.expect_status(200);
  assert_eq!(one_more(&new_customer), 201);
  assert_eq!(one_more(&new_customer), 403);
}

/// The plan, the subscription and the granted plan of the first organization, and the answer to
/// making a second.
#[rstest]
#[case::granted("perch", "none", Some("builder"), 201)]
#[case::paying("builder", "active", None, 201)]
#[case::cancelled("builder", "canceled", None, 403)]
#[case::granted_the_free_plan("perch", "none", Some("perch"), 403)]
fn only_an_organization_on_the_free_plan_counts(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] plan: &str,
  #[case] status: &str,
  #[case] grant: Option<&str>,
  #[case] answer: u16,
) {
  let first = new_empty_organization(&new_customer);
  let written = db().execute(
    "UPDATE organizations SET plan = $2, subscription_status = $3, comp_plan = $4
     WHERE id = $1::text::uuid",
    &[&first, &plan, &status, &grant],
  );
  assert_eq!(written.expect("the plan can be written"), 1);

  assert_eq!(one_more(&new_customer), answer);
  // The second is on the free plan itself, whatever the first one has.
  assert_eq!(one_more(&new_customer), 403);
}

/// It is back on the free plan when the guest makes their own, so it would count if they owned it.
#[rstest]
#[case("admin", 201)]
#[case("member", 201)]
#[case("owner", 403)]
fn someone_elses_organization_counts_only_for_its_owners(
  #[from(timed)] _timed: Timed,
  #[from(new_customer)] owner: Customer,
  #[from(new_customer)] guest: Customer,
  #[case] role: &str,
  #[case] answer: u16,
) {
  let org = new_empty_organization(&owner);
  grant_plan(&org, "builder");
  let invite = owner.invite(&org, &guest.email, role);
  guest.accept(&invite.token).expect_status(201);
  grant_plan(&org, "perch");

  assert_eq!(one_more(&guest), answer);
}

fn one_more(customer: &Customer) -> u16 {
  let body = json!({ "name": "Garden Lights Ltd" });
  customer.send("POST", "/orgs", Some(&body)).status
}

fn rows_left(org: &str) -> i64 {
  let row = db().query_one(
    "SELECT (SELECT count(*) FROM organization_members WHERE org_id = $1::text::uuid)
       + (SELECT count(*) FROM organization_invites WHERE org_id = $1::text::uuid)",
    &[&org],
  );
  row.expect("the rows can be counted").get(0)
}

fn time(value: &Value) -> i64 {
  unix_seconds(value.as_str().expect("a time is text"))
}
