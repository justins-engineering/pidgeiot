//! Rules for the firmware catalog an organization's flocks share: a wrong request changes nothing,
//! nobody reaches an image of another catalog, and what was uploaded is what is listed.
//!
//! No generator sends a NUL, which these routes refuse, or a JSON list as a whole body.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;

use proptest::prelude::*;
use rstest::rstest;
use serde_json::{Value, json};
use support::firmware::{BOARD, encoded, id_of, new_pigeon_for};
use support::flocks::{Team, grant_plan, new_empty_organization, shared_team};
use support::fuzz::{json_object, without_nul};
use support::http::{Reply, send};
use support::org_firmware::{bind, release, row_of};
use support::pigeons::{account, text};
use support::roles::{Roles, shared_roles};
use support::stack::api;
use support::{Customer, Image, Pigeon, Timed, fuzz, new_customer, timed};

/// At least one of the two ids or the body is wrong. The document does not give a status for each
/// such request, nor say which of two reasons comes first, so any 4xx is right.
#[rstest]
fn no_text_and_no_body_breaks_the_release_and_the_binding(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let owner = &team.owner;
  let flock = team.new_flock("Porch lights");
  let pigeon = new_pigeon_for(owner, &flock, "Porch light", Some(BOARD));
  let image = Image::new();
  let row = owner.uploaded(&flock, &image);
  let listed = || row_of(&owner.catalog(&flock), &image);
  let before = listed();
  assert!(before.is_some(), "the image is listed");

  let (yes, id) = (json!(true), json!(pigeon.id));
  let input = prop_oneof![
    wrong_request([&flock, id_of(&row), "release"], "released", &yes, &id),
    wrong_request([&flock, id_of(&row), "binding"], "pigeon_id", &id, &yes),
  ];
  fuzz(&input, |(route, body)| {
    let status = owner.send("PUT", &route, Some(&body)).status;

    prop_assert!((400..500).contains(&status), "answered {status}");
    Ok(())
  });

  assert_eq!(listed(), before);
  // With nothing wrong both are taken, so the image and the pigeon were not what was refused.
  assert_eq!(release(owner, &flock, &row, true).status, 200);
  assert_eq!(release(owner, &flock, &row, false).status, 200);
  assert_eq!(bind(owner, &flock, &row, &pigeon).status, 200);
}

/// The route and the body of a request to an image, of which something is wrong. `right` is what
/// the body's one field should hold, and `other` is something of another type.
fn wrong_request(
  [flock, image, action]: [&str; 3],
  field: &'static str,
  right: &Value,
  other: &Value,
) -> impl Strategy<Value = (String, Value)> + use<> {
  let id = |real: &str| {
    prop_oneof![
      3 => Just((real.to_owned(), true)),
      1 => account().prop_map(|unknown| (unknown, false)),
      1 => text(1..20).prop_map(|text| (encoded(&text), false)),
    ]
  };
  let wrong_type = prop_oneof![
    Just(Value::Null),
    any::<i32>().prop_map(Value::from),
    json_object(),
    Just(json!([right])),
    Just(other.clone()),
  ];
  let body = prop_oneof![
    2 => Just((json!({ field: right }), true)),
    1 => json_object().prop_map(|body| (without_nul(body), false)),
    3 => wrong_type.prop_map(move |value| (without_nul(json!({ field: value })), false)),
  ];
  let action = action.to_owned();
  (id(flock), id(image), body)
    .prop_filter("something is wrong", |(flock, image, body)| {
      !(flock.1 && image.1 && body.1)
    })
    .prop_map(move |((flock, _), (image, _), (body, _))| {
      (format!("/flocks/{flock}/firmware/{image}/{action}"), body)
    })
}

/// Who asks for an image.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Who {
  Owner,
  Admin,
  Member,
  Viewer,
  Stranger,
  SignedOut,
}

/// What they ask to do with it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Action {
  Release,
  Bind,
  Delete,
  Assign,
}

/// The first organization, in which each role has someone.
const FIRST: usize = 0;

/// The catalog each of the four flocks uses: two flocks of the first organization, one of another
/// organization of the same owner, and one of the owner's own.
const CATALOG_OF: [usize; 4] = [FIRST, FIRST, 1, 2];

/// A request the document refuses.
#[derive(Clone, Copy, Debug)]
struct Attempt {
  who: Who,
  action: Action,
  /// The flock in the route, or whose pigeon is to take the image.
  flock: usize,
  /// The catalog that holds the image.
  image: usize,
}

impl Attempt {
  fn manages_the_flock(&self) -> bool {
    match self.who {
      Who::Owner => true,
      Who::Admin => CATALOG_OF[self.flock] == FIRST,
      _ => false,
    }
  }

  fn is_in_the_catalog(&self) -> bool {
    CATALOG_OF[self.flock] == self.image
  }

  /// The statuses the document gives. With two reasons to refuse, it does not say which is first.
  fn refusals(&self) -> Vec<u16> {
    if self.who == Who::SignedOut {
      return vec![401];
    }
    let mut refusals = Vec::new();
    if !self.manages_the_flock() {
      refusals.push(403);
    }
    if !self.is_in_the_catalog() {
      let assigns = self.action == Action::Assign;
      refusals.push(if assigns { 400 } else { 404 });
    }
    refusals
  }
}

/// Neither the other flocks of the same owner nor another role opens a catalog.
#[rstest]
fn nobody_reaches_an_image_of_a_catalog_that_is_not_theirs(
  #[from(timed)] _timed: Timed,
  #[from(shared_roles)] roles: &Roles,
) {
  let team = roles.org.team;
  let owner = &team.owner;
  let garden = roles.org.new_flock("Garden lights");
  let flocks = [
    roles.org.new_flock("Porch lights"),
    garden.clone(),
    team.new_org_of_the_owner().new_flock("Depot lights"),
    owner.new_flock("Shed lights"),
  ];
  let pigeons = flocks
    .each_ref()
    .map(|flock| new_pigeon_for(owner, flock, "Porch light", Some(BOARD)));
  let images = [Image::new(), Image::new(), Image::new()];
  let rows = [
    owner.uploaded(&flocks[0], &images[0]),
    owner.uploaded(&flocks[2], &images[1]),
    owner.uploaded(&flocks[3], &images[2]),
  ];
  let look = || {
    let listed = flocks.each_ref().map(|flock| {
      let catalog = owner.catalog(flock);
      images.each_ref().map(|image| row_of(&catalog, image))
    });
    (listed, pigeons.each_ref().map(Pigeon::target))
  };
  let before = look();
  for (listed, catalog) in before.0.iter().zip(CATALOG_OF) {
    for (image, row) in listed.iter().enumerate() {
      assert_eq!(
        row.is_some(),
        image == catalog,
        "image {image} in catalog {catalog}"
      );
    }
  }

  fuzz(&attempt(), |attempt| {
    let Attempt { flock, image, .. } = attempt;
    let (pigeon, target) = (&pigeons[flock], images[image].target("1.0.0"));
    let route = format!("/flocks/{}/firmware/{}", flocks[flock], id_of(&rows[image]));
    let (method, route, body) = match attempt.action {
      Action::Release => (
        "PUT",
        format!("{route}/release"),
        Some(json!({ "released": true })),
      ),
      Action::Bind => (
        "PUT",
        format!("{route}/binding"),
        Some(json!({ "pigeon_id": pigeon.id })),
      ),
      Action::Delete => ("DELETE", route, None),
      Action::Assign => (
        "PUT",
        pigeon.route("/shadow"),
        Some(json!({ "target_config": { "firmware": target } })),
      ),
    };

    let status = send_as(roles, attempt.who, method, &route, body.as_ref()).status;

    let expected = attempt.refusals();
    prop_assert!(expected.contains(&status), "{status}, not {expected:?}");
    Ok(())
  });

  let after = look();
  // The owner's own account holds few devices, and other tests need the room.
  let deleted = owner.send("DELETE", &pigeons[3].route(""), None);
  deleted.expect_status(200);
  assert_eq!(after, before);
  assert_eq!(release(owner, &garden, &rows[0], true).status, 200);
}

/// Any request the document refuses. Those with one reason to refuse them come more often.
fn attempt() -> impl Strategy<Value = Attempt> {
  let everyone = [
    Who::Owner,
    Who::Admin,
    Who::Member,
    Who::Viewer,
    Who::Stranger,
    Who::SignedOut,
  ];
  let actions = [
    Action::Release,
    Action::Bind,
    Action::Delete,
    Action::Assign,
  ];
  let [mut other_catalog, mut no_manager, mut both] = [const { Vec::new() }; 3];
  for who in everyone {
    for action in actions {
      for flock in 0..CATALOG_OF.len() {
        for image in 0..3 {
          let attempt = Attempt {
            who,
            action,
            flock,
            image,
          };
          match (attempt.manages_the_flock(), attempt.is_in_the_catalog()) {
            (true, true) => {}
            (true, false) => other_catalog.push(attempt),
            (false, true) => no_manager.push(attempt),
            (false, false) => both.push(attempt),
          }
        }
      }
    }
  }
  prop_oneof![
    2 => prop::sample::select(other_catalog),
    2 => prop::sample::select(no_manager),
    1 => prop::sample::select(both),
  ]
}

fn send_as(roles: &Roles, who: Who, method: &str, route: &str, body: Option<&Value>) -> Reply {
  let team = roles.org.team;
  let customer = match who {
    Who::Owner => &team.owner,
    Who::Admin => &team.admin,
    Who::Member => &team.member,
    Who::Viewer => &roles.viewer,
    Who::Stranger => &team.stranger,
    Who::SignedOut => return send(method, &api(route), &[], body),
  };
  customer.send(method, route, body)
}

/// Two flocks of the organization, and one that is its owner's own until it joins.
const JOINING: usize = 2;
const VERSIONS: [&str; 2] = ["1.0.0", "2.0.0"];
const BOARDS: [&str; 2] = [BOARD, "garden_light/esp32c6/hpcore"];

/// One request about three flocks and three images, each named by its place.
#[derive(Clone, Copy, Debug)]
enum Step {
  Upload {
    flock: usize,
    image: usize,
    version: usize,
    board: usize,
  },
  Delete {
    flock: usize,
    image: usize,
  },
  /// The third flock joins the organization.
  Transfer,
}

/// How a catalog should list an image.
#[derive(Clone, Copy, Debug)]
struct Label {
  version: &'static str,
  /// Nothing where the document does not decide it: it says an image the organization already holds
  /// stays "as the organization labelled it", and not whether that takes in the board.
  board: Option<&'static str>,
}

/// The test keeps its own list by the document's words. It is compared once, after the last step.
///
/// Nothing is cleaned up. The organization is this rule's own, and only the rows of one input's
/// images are looked at.
#[rstest]
fn any_order_of_uploads_deletes_and_transfers_matches_the_tests_own_list(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let customer = &new_customer;
  let org = new_empty_organization(customer);
  grant_plan(&org, "scale");
  let [porch, garden] = ["Porch lights", "Garden lights"].map(|name| {
    let flock = customer.new_flock(name);
    customer.transfer(&flock, &org).expect_status(200);
    flock
  });
  let met = Cell::new(0);

  fuzz(&(steps(), 0..3usize), |(steps, reader)| {
    let images = new_images();
    let flocks = [&porch, &garden, &customer.new_flock("Shed lights")];
    // The organization's catalog and the third flock's own, each by the place of the image.
    let mut lists = [BTreeMap::<usize, Label>::new(), BTreeMap::new()];
    // The id each catalog last showed for an image. It stays when the image is deleted.
    let mut ids = [BTreeMap::<usize, Value>::new(), BTreeMap::new()];
    let mut joined = false;

    for step in steps {
      let list_of = |flock| usize::from(flock == JOINING && !joined);
      match step {
        Step::Upload {
          flock,
          image,
          version,
          board,
        } => {
          let (version, board) = (VERSIONS[version], BOARDS[board]);
          let query = [("version", version), ("board", board)];
          let reply = customer.upload(flocks[flock], &query, &images[image].bytes);
          prop_assert_eq!(reply.status, 200, "{:?}", step);
          let board = Some(board);
          lists[list_of(flock)].insert(image, Label { version, board });
          ids[list_of(flock)].insert(image, reply.json());
        }
        Step::Delete { flock, image } => {
          let Some(row) = ids[list_of(flock)].get(&image) else {
            continue;
          };
          let held = lists[list_of(flock)].remove(&image).is_some();
          let status = customer.delete_image(flocks[flock], row).status;
          prop_assert_eq!(status, if held { 200 } else { 404 }, "{:?}", step);
        }
        Step::Transfer => {
          let status = customer.transfer(flocks[JOINING], &org).status;
          prop_assert_eq!(status, 200, "{:?}", step);
          joined = true;
          for (image, brought) in std::mem::take(&mut lists[1]) {
            let kept = lists[0].entry(image).or_insert(brought);
            if kept.board != brought.board {
              kept.board = None;
            }
            met.set(met.get() + usize::from(kept.version != brought.version));
          }
          // The document does not say whether an image keeps its id.
          let catalog = customer.catalog(&porch);
          for (place, image) in images.iter().enumerate() {
            ids[0].extend(row_of(&catalog, image).map(|row| (place, row)));
          }
        }
      }
    }

    let reader = if joined { reader } else { reader % JOINING };
    let mut catalogs = vec![(customer.catalog(flocks[reader]), &lists[0])];
    if !joined {
      catalogs.push((customer.catalog(flocks[JOINING]), &lists[1]));
    }
    for (catalog, list) in catalogs {
      for (place, image) in images.iter().enumerate() {
        let row = row_of(&catalog, image);
        let label = list.get(&place);
        let is_right = match (&row, label) {
          (Some(row), Some(label)) => {
            row["version"] == label.version
              && label.board.is_none_or(|board| row["board"] == board)
              && row["size"] == image.bytes.len()
          }
          (None, None) => true,
          _ => false,
        };
        prop_assert!(is_right, "image {place} is {row:?}, not {label:?}");
      }
    }
    Ok(())
  });

  let met = met.get();
  assert!(met > 0, "no flock brought an image under another version");
}

/// Four to eight steps. The third flock joins at any place among them, or never.
fn steps() -> impl Strategy<Value = Vec<Step>> {
  let step = prop_oneof![
    3 => (0..3usize, 0..3usize, 0..2usize, 0..2usize).prop_map(
      |(flock, image, version, board)| Step::Upload { flock, image, version, board }
    ),
    2 => (0..3usize, 0..3usize).prop_map(|(flock, image)| Step::Delete { flock, image }),
  ];
  let joins = prop::option::weighted(0.75, any::<prop::sample::Index>());
  (prop::collection::vec(step, 4..8), joins).prop_map(|(mut steps, joins)| {
    if let Some(place) = joins {
      steps.insert(place.index(steps.len() + 1), Step::Transfer);
    }
    steps
  })
}

/// Three images nobody has, each of another size.
fn new_images() -> [Image; 3] {
  let mut source = File::open("/dev/urandom").expect("the system gives random bytes");
  [300, 400, 500].map(|size| {
    let mut bytes = vec![0; size];
    let read = source.read_exact(&mut bytes);
    read.expect("the system gives random bytes");
    Image::of(bytes)
  })
}
