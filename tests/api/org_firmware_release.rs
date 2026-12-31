//! Marking an image released and withdrawing it, `PUT /flocks/:flock_id/firmware/:id/release`.

use rstest::rstest;
use serde_json::{Value, json};
use support::firmware::{BOARD, id_of, new_pigeon_for};
use support::flocks::{Team, shared_team};
use support::http::send;
use support::org_firmware::{assert_downloads, assign, bind, release, row_of, uploaded_for};
use support::roles::{Roles, shared_roles};
use support::stack::api;
use support::{Customer, Image, Timed, timed};

#[rstest]
#[case::the_owner(the_owner, 200)]
#[case::an_admin(an_admin, 200)]
#[case::a_member(a_member, 403)]
#[case::a_viewer(a_viewer, 403)]
#[case::a_stranger(a_stranger, 403)]
#[case::someone_signed_out(nobody, 401)]
fn who_may_release_an_image(
  #[from(timed)] _timed: Timed,
  #[from(shared_roles)] roles: &Roles,
  #[case] caller: fn(&Roles) -> Option<&Customer>,
  #[case] status: u16,
) {
  let owner = &roles.org.team.owner;
  let flock = roles.org.new_flock("Porch lights");
  let image = Image::new();
  let row = owner.uploaded(&flock, &image);
  assert_eq!(row["released"], false);

  let reply = match caller(roles) {
    Some(customer) => release(customer, &flock, &row, true),
    None => {
      let route = format!("/flocks/{flock}/firmware/{}/release", id_of(&row));
      send("PUT", &api(&route), &[], Some(&json!({ "released": true })))
    }
  };

  assert_eq!(reply.status, status);
  let released = status == 200;
  if released {
    assert_eq!(reply.json(), read_through(&row, &flock, true));
  }
  let after = row_of(&owner.catalog(&flock), &image);
  assert_eq!(after, Some(read_through(&row, &flock, released)));
}

#[rstest]
fn a_release_and_a_withdrawal_read_back_through_every_flock_and_change_no_device(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let [porch, garden] = ["Porch lights", "Garden lights"].map(|name| team.new_flock(name));
  let pigeon = new_pigeon_for(owner, &porch, "Porch light", Some(BOARD));
  let image = Image::new();
  let row = owner.uploaded(&porch, &image);
  assert_eq!(row["released"], false);
  assign(owner, &pigeon, &image).expect_status(200);
  let target = || {
    let shadow = pigeon.shadow();
    json!([shadow["target_config"], shadow["target_version"]])
  };
  let before = target();
  assert_eq!(
    pigeon.target(),
    json!({ "firmware": image.target("1.0.0") })
  );

  for (through, released) in [(&porch, true), (&garden, false)] {
    let reply = release(owner, through, &row, released);

    assert_eq!(reply.status, 200);
    assert_eq!(reply.json(), read_through(&row, through, released));
    for flock in [&porch, &garden] {
      let listed = row_of(&owner.catalog(flock), &image);
      assert_eq!(listed, Some(read_through(&row, flock, released)));
    }
    assert_eq!(target(), before);
    assert_downloads(&pigeon, &image);
  }
}

#[rstest]
fn an_image_built_for_one_pigeon_is_not_released(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &flock, "Porch light", Some(BOARD));
  let image = Image::new();
  let row = uploaded_for(owner, &flock, &image, &pigeon);

  let reply = release(owner, &flock, &row, true);

  assert_eq!(reply.status, 409);
  let after = row_of(&owner.catalog(&flock), &image).expect("the image is still listed");
  assert_eq!(after["released"], false);
  assert_eq!(after["bound_pigeon_id"], pigeon.id.as_str());
  assert_eq!(after, row);
}

#[rstest]
fn a_released_image_is_bound_only_once_withdrawn(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &flock, "Porch light", Some(BOARD));
  let image = Image::new();
  let row = owner.uploaded(&flock, &image);
  let listed = || row_of(&owner.catalog(&flock), &image).expect("the image is listed");
  release(owner, &flock, &row, true).expect_status(200);

  let refused = bind(owner, &flock, &row, &pigeon);

  assert_eq!(refused.status, 409);
  let after = listed();
  assert_eq!(after["bound_pigeon_id"], Value::Null);
  assert_eq!(after, read_through(&row, &flock, true));

  release(owner, &flock, &row, false).expect_status(200);
  let bound = bind(owner, &flock, &row, &pigeon);

  assert_eq!(bound.status, 200);
  assert_eq!(bound.json()["bound_pigeon_id"], pigeon.id.as_str());
  assert_eq!(listed()["bound_pigeon_id"], pigeon.id.as_str());
}

/// The row of an upload as a flock that shares the catalog reads it, with this mark. Nothing else
/// about the image differs.
fn read_through(uploaded: &Value, flock: &str, released: bool) -> Value {
  let mut row = uploaded.clone();
  row["flock_id"] = json!(flock);
  row["released"] = json!(released);
  row
}

fn the_owner(roles: &Roles) -> Option<&Customer> {
  Some(&roles.org.team.owner)
}

fn an_admin(roles: &Roles) -> Option<&Customer> {
  Some(&roles.org.team.admin)
}

fn a_member(roles: &Roles) -> Option<&Customer> {
  Some(&roles.org.team.member)
}

fn a_viewer(roles: &Roles) -> Option<&Customer> {
  Some(&roles.viewer)
}

fn a_stranger(roles: &Roles) -> Option<&Customer> {
  Some(&roles.org.team.stranger)
}

fn nobody(_: &Roles) -> Option<&Customer> {
  None
}
