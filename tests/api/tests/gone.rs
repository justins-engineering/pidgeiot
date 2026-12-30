//! A deleted pigeon opens to nobody, and an id that names no pigeon spoils no batch.

use serde_json::json;
use support::{Org, Person, store};

#[test]
fn a_deleted_pigeon_is_refused_while_the_database_still_lists_it() {
  let owner = Person::new("owner");
  let org = Org::new(&owner);
  let flock = org.new_flock(&owner);
  let pigeon = owner.new_pigeon(&flock);
  let path = format!("/pigeons/{}", pigeon.id);
  assert_eq!(owner.call("DELETE", &path, None).status, 200);
  // What a lookup served from the query cache, or a failed clean-up, still sees.
  store()
    .execute(
      "INSERT INTO pigeons (id, serial, connector, flock_id, created_at, updated_at)
       VALUES ($1, 'gone', '{}'::jsonb, $2::text::uuid, now(), now())",
      &[&pigeon.id, &flock],
    )
    .expect("the pigeon's row");
  assert_eq!(owner.call("GET", &path, None).status, 403);
}

#[test]
fn a_bad_id_in_a_batch_leaves_out_no_shared_pigeon() {
  let owner = Person::new("owner");
  let guest = Person::new("guest");
  let pigeon = owner.new_pigeon(&owner.new_flock());
  let grant = json!({ "entity_id": guest.id, "role": "member" });
  owner
    .call("POST", &format!("/pigeons/{}/acl", pigeon.id), Some(grant))
    .ok();
  let ids = json!([pigeon.id, "a\u{0}b"]);
  let read = guest.call("POST", "/pigeons/batch", Some(ids)).ok();
  assert_eq!(read.as_array().map(Vec::len), Some(1));
}
