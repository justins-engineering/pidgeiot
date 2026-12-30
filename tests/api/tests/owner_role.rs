//! Only an owner gives the owner role, also to someone the organization doesn't know.

use serde_json::json;
use support::{Org, Person};

#[test]
fn an_admin_who_asks_the_owner_role_for_a_stranger_is_refused() {
  let owner = Person::new("owner");
  let admin = Person::new("admin");
  let stranger = Person::new("stranger");
  let org = Org::new(&owner);
  org.set_role(&admin, "admin");
  let path = format!("/orgs/{}/members/{}", org.id, stranger.id);
  let ask = |role: &str| admin.call("PUT", &path, Some(json!({ "role": role })));
  assert_eq!(ask("owner").status, 403);
  assert_eq!(ask("member").status, 404);
}
