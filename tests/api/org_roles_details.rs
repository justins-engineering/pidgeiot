//! An organization's business details by role: an owner alone reads and changes them. And the role
//! a viewer finds in the list of their organizations.
//!
//! A viewer who changes the details is in `org_roles_org.rs`. The role of an owner, an admin and a
//! member in the list is in `orgs.rs`.

use rstest::{fixture, rstest};
use serde_json::json;
use support::flocks::{Caller, Team, shared_team};
use support::orgs::Org;
use support::roles::{Roles, shared_roles};
use support::{Customer, Timed, timed};

const DETAILS: &str = "/business-details";
const BUSINESS_NAME: &str = "Lamplighter Holdings";
/// Of the kind `other`, which no outside service is asked about.
const TAX_NUMBER: &str = "LAMP4711";

/// An organization with business details that no test changes. It is not the shared one, whose
/// details another test expects to stay as they are.
#[fixture]
#[once]
fn registered(#[from(shared_team)] team: &'static Team) -> Org<'static> {
  new_registered(team)
}

/// Everyone in the shared data is in an organization, so the person in none signs up.
#[rstest]
#[case::the_owner("owner", 200)]
#[case::an_admin("admin", 403)]
#[case::a_member("member", 403)]
#[case::someone_in_no_organization("nobody", 403)]
fn only_an_owner_reads_the_business_details(
  #[from(timed)] _timed: Timed,
  registered: &Org<'static>,
  #[case] role: &str,
  #[case] status: u16,
) {
  let team = registered.team;
  let newcomer;
  let customer = match role {
    "owner" => &team.owner,
    "admin" => &team.admin,
    "member" => &team.member,
    _ => {
      newcomer = Customer::sign_up();
      &newcomer
    }
  };
  if role != "nobody" {
    assert_is_in(registered, customer, role);
  }

  assert_reads_details(registered, customer, status);
}

#[rstest]
fn a_viewer_does_not_read_the_business_details(
  #[from(timed)] _timed: Timed,
  registered: &Org<'static>,
  #[from(shared_roles)] roles: &Roles,
) {
  registered.join(&roles.viewer, "viewer");
  assert_is_in(registered, &roles.viewer, "viewer");

  assert_reads_details(registered, &roles.viewer, 403);
}

/// The owner is then allowed the same body, which shows that the role was refused and not the body.
/// Each case changes the details, so it has an organization of its own.
#[rstest]
#[case::an_admin(Caller::Admin, "admin")]
#[case::a_member(Caller::Member, "member")]
fn only_an_owner_changes_the_business_details(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &'static Team,
  #[case] caller: Caller,
  #[case] role: &str,
) {
  let org = new_registered(team);
  let read_by_the_owner = || team.owner.read(&org.route(DETAILS));
  let before = read_by_the_owner();
  let own = org.send(caller, "GET", "", None).expect_status(200);
  assert_eq!(own.json()["caller_role"], role);
  let body = json!({ "business_name": "Taken Over Ltd", "tax_id_type": "none" });

  let refused = org.send(caller, "PUT", DETAILS, Some(&body));

  assert_eq!(refused.status, 403);
  assert_eq!(read_by_the_owner(), before);
  let taken = org.send(Caller::Owner, "PUT", DETAILS, Some(&body));
  assert_eq!(taken.status, 200, "from the owner");
  assert_eq!(read_by_the_owner()["business_name"], "Taken Over Ltd");
}

#[rstest]
fn a_viewer_is_told_their_role_in_the_list(
  #[from(timed)] _timed: Timed,
  #[from(shared_roles)] roles: &Roles,
) {
  let entry = roles.viewer.membership(&roles.org.id);

  let entry = entry.expect("the organization is listed");
  assert_eq!(entry["role"], "viewer");
}

/// Proves that the customer is in the organization, so that a refusal can only come from the role.
fn assert_is_in(org: &Org, customer: &Customer, role: &str) {
  assert_eq!(customer.read(&org.route(""))["caller_role"], role);
}

/// Asks for the details, which are in the answer only when the status is 200.
fn assert_reads_details(org: &Org, customer: &Customer, status: u16) {
  let reply = customer.send("GET", &org.route(DETAILS), None);

  assert_eq!(reply.status, status);
  let shown = [BUSINESS_NAME, TAX_NUMBER].map(|text| reply.text.contains(text));
  assert_eq!(shown, [status == 200; 2], "the name and the tax number");
  if status == 200 {
    assert_eq!(reply.json()["org_id"], org.id);
  }
}

/// Makes an organization of the shared team whose owner has filled in its business details.
fn new_registered(team: &'static Team) -> Org<'static> {
  let org = team.new_org();
  let body = json!({
    "business_name": BUSINESS_NAME, "tax_id": TAX_NUMBER, "tax_id_type": "other",
  });
  let filled_in = org.send(Caller::Owner, "PUT", DETAILS, Some(&body));
  filled_in.expect_status(200);
  org
}
