//! Rules for the organization routes: what is accepted is kept, what is refused changes nothing,
//! and nobody does more than their role allows.
//!
//! No generator sends a NUL, which these routes refuse.

use std::cell::Cell;
use std::collections::BTreeMap;

use proptest::prelude::*;
use rstest::rstest;
use serde_json::{Map, Value, json};
use support::firmware::encoded;
use support::flocks::{Caller, Team, shared_team};
use support::orgs::Org;
use support::pigeons::{account, text};
use support::{Customer, Timed, db, fuzz, new_customer, timed};

/// Zones of the public list of them, written as the list writes them.
const ZONES: [&str; 8] = [
  "UTC",
  "America/New_York",
  "America/Argentina/Buenos_Aires",
  "Asia/Kolkata",
  "Europe/Dublin",
  "Australia/Lord_Howe",
  "Pacific/Chatham",
  "US/Eastern",
];

/// Never a 5xx, and a name of any text reads back as it was sent. Each organization is deleted
/// before anything is judged: a free account may own one.
///
/// The document says nothing of blanks around a name, so none is sent with any. Nor does it say
/// here that a blank name is refused, so either answer to one is right.
#[rstest]
fn any_new_name_reads_back_as_sent(#[from(timed)] _timed: Timed, new_customer: Customer) {
  let accepted = Cell::new(0);

  fuzz(&name(), |name| {
    let reply = new_customer.send("POST", "/orgs", Some(&json!({ "name": name })));
    if reply.status == 400 && name.is_empty() {
      prop_assert_eq!(new_customer.read("/orgs"), json!([]));
      return Ok(());
    }
    prop_assert_eq!(reply.status, 201);
    let made = reply.json();
    let listed = new_customer.read("/orgs");
    let route = format!("/orgs/{}", made["id"].as_str().unwrap_or_default());
    let deleted = new_customer.send("DELETE", &route, None).status;

    prop_assert_eq!(&made["name"], &json!(name));
    prop_assert_eq!(listed, json!([{ "organization": made, "role": "owner" }]));
    prop_assert_eq!(deleted, 200);
    accepted.set(accepted.get() + 1);
    Ok(())
  });

  assert!(accepted.get() > 0, "every name was refused");
}

/// Never a 5xx. A change with a name, a known zone or both is kept, and leaves out nothing and adds
/// nothing. One with a blank name, an unknown zone or neither field is refused as a whole.
#[rstest]
fn any_change_is_kept_whole_or_not_at_all(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let accepted = Cell::new(0);

  let input = (prop::option::of(name()), prop::option::of(zone()));
  fuzz(&input, |(name, zone)| {
    let before = org.stored();
    let mut body = Map::new();
    let mut expected = before.clone();
    if let Some(name) = &name {
      body.insert("name".to_owned(), json!(name));
      expected["name"] = json!(name);
    }
    if let Some((sent, kept)) = &zone {
      body.insert("timezone".to_owned(), json!(sent));
      expected["timezone"] = json!(kept);
    }
    let blank = name.as_deref() == Some("");
    let unknown = matches!(zone, Some((_, None)));

    let reply = org.send(Caller::Owner, "PUT", "", Some(&body.clone().into()));

    let after = org.stored();
    if blank || unknown || body.is_empty() {
      prop_assert_eq!(reply.status, 400);
      prop_assert_eq!(after, before);
      return Ok(());
    }
    prop_assert_eq!(reply.status, 200);
    let answer = reply.json();
    prop_assert_eq!(&answer["name"], &expected["name"]);
    prop_assert_eq!(&answer["timezone"], &expected["timezone"]);
    // The document does not say when a change counts as one, so its time is left open.
    expected["updated_at"] = after["updated_at"].clone();
    prop_assert_eq!(after, expected);
    accepted.set(accepted.get() + 1);
    Ok(())
  });

  assert!(accepted.get() > 0, "every change was refused");
}

/// Whatever the people of an organization ask of each other, one after another, each is answered as
/// the document's table of roles says, and it always has an owner.
///
/// The test keeps its own list of who has which role. A change counts at once here, because the
/// test stack has no cache before its database.
#[rstest]
fn any_changes_of_roles_follow_the_table(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org();
  let people = [
    Caller::Owner,
    Caller::Admin,
    Caller::Member,
    Caller::Stranger,
  ];
  let users = people.map(|one| {
    let customer = team.customer(one).expect("everyone here is signed in");
    match one {
      Caller::Stranger => customer.account_id(),
      _ => team.user_id(customer),
    }
  });
  let start = BTreeMap::from([(0, "owner"), (1, "admin"), (2, "member")]);
  let done = Cell::new(0);

  let action = prop::option::of(prop::sample::select(vec!["owner", "admin", "member"]));
  // Mostly the owner, since the others may do little.
  let caller = prop_oneof![2 => Just(0..1usize), 3 => Just(0..4)].prop_flat_map(|range| range);
  fuzz(
    &prop::collection::vec((caller, 0..4usize, action), 1..6),
    |steps| {
      put_roles(&org, &users, &start);
      let mut roles = start.clone();
      for (caller, whose, role) in steps {
        let mut next = roles.clone();
        match role {
          Some(role) => next.insert(whose, role),
          None => next.remove(&whose),
        };
        let allowed = match (roles.get(&caller), role, roles.get(&whose)) {
          (Some(&"owner"), _, _) => true,
          (Some(_), None, _) if caller == whose => true,
          (Some(&"admin"), None, target) => target != Some(&"owner"),
          (Some(&"admin"), Some(role), target) => role != "owner" && target != Some(&"owner"),
          _ => false,
        };
        let expected = if !allowed {
          403..404
        } else if !roles.contains_key(&whose) {
          // The document does not say how someone who is not there is refused.
          400..500
        } else if !next.values().any(|role| *role == "owner") {
          409..410
        } else {
          200..201
        };

        let route = format!("/members/{}", users[whose]);
        let reply = match role {
          Some(role) => {
            let body = json!({ "role": role });
            org.send(people[caller], "PUT", &route, Some(&body))
          }
          None => org.send(people[caller], "DELETE", &route, None),
        };

        prop_assert!(
          expected.contains(&reply.status),
          "{:?} asked {role:?} for {:?} and got {}, not {expected:?}",
          people[caller],
          people[whose],
          reply.status
        );
        if reply.status == 200 {
          roles = next;
          done.set(done.get() + 1);
        }
      }
      prop_assert_eq!(stored_roles(&org, &users), roles);
      Ok(())
    },
  );

  assert!(done.get() > 0, "every change was refused");
}

/// A body without what its route needs is a 400 and changes nothing.
#[rstest]
fn a_body_no_organization_route_can_use_changes_nothing(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org();
  let member = team.user_id(&team.member);

  fuzz(&unusable_body(), |(method, route, body)| {
    let route = route.replace("ORG", &org.id).replace("MEMBER", &member);
    let before = org.stored();

    let reply = team.owner.send_text(method, &route, Some(&body));

    prop_assert_eq!(reply.status, 400);
    prop_assert!(org.stored() == before, "the refused body changed something");
    Ok(())
  });

  // Other tests make organizations for the same owner meanwhile, so only this name is looked for.
  let list = team.owner.read("/orgs");
  let list = list.as_array().expect("the organizations are a list");
  let made = list
    .iter()
    .any(|one| one["organization"]["name"] == NEVER_MADE);
  assert!(!made, "a refused organization was made");
}

/// Whoever may not is refused, whatever they send, and changes nothing.
#[rstest]
fn nobody_else_changes_an_organization_with_any_body(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org();
  let admin = team.user_id(&team.admin);
  let revoke = format!(
    "/invites/{}",
    org.invite("someone.new@example.com", "member").id
  );

  let caller = prop::sample::select(vec![Caller::Stranger, Caller::SignedOut, Caller::Member]);
  let role = prop::sample::select(vec!["owner", "admin", "member"]);
  let user = prop_oneof![Just(admin), account()];
  // Nothing but the caller is wrong with any of it.
  let name = name().prop_map(|name| if name.is_empty() { "a".into() } else { name });
  let input = (caller, 0..6, name, known_zone(), role, user);
  fuzz(&input, |(caller, route, name, (zone, _), role, user)| {
    let person = format!("/members/{user}");
    let role = json!({ "role": role });
    let address = json!({ "email": "a@example.com", "role": role["role"] });
    let change = json!({ "name": name, "timezone": zone });
    let (method, rest, body) = match route {
      0 => ("PUT", "", Some(&change)),
      1 => ("DELETE", "", None),
      2 => ("PUT", person.as_str(), Some(&role)),
      3 => ("DELETE", person.as_str(), None),
      4 => ("POST", "/invites", Some(&address)),
      _ => ("DELETE", revoke.as_str(), None),
    };
    let before = org.stored();

    let reply = org.send(caller, method, rest, body);

    let refused = match caller {
      Caller::SignedOut => 401,
      _ => 403,
    };
    prop_assert_eq!(reply.status, refused);
    prop_assert!(
      org.stored() == before,
      "the refused request changed something"
    );
    Ok(())
  });
}

/// Text that is no id in the place of one is refused by every route, and never a 5xx.
#[rstest]
fn no_text_in_place_of_an_id_breaks_a_route(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let role = json!({ "role": "member" });
  let invite = json!({ "email": "a@example.com", "role": "member" });
  let user = team.user_id(&team.owner);
  let within = org.route("");
  let requests = vec![
    ("GET", "/orgs/ID".to_owned(), None),
    (
      "PUT",
      "/orgs/ID".to_owned(),
      Some(json!({ "name": "Lamps" })),
    ),
    ("DELETE", "/orgs/ID".to_owned(), None),
    (
      "PUT",
      format!("/orgs/ID/members/{user}"),
      Some(role.clone()),
    ),
    ("DELETE", format!("/orgs/ID/members/{user}"), None),
    ("PUT", format!("{within}/members/ID"), Some(role)),
    ("DELETE", format!("{within}/members/ID"), None),
    ("GET", "/orgs/ID/invites".to_owned(), None),
    ("POST", "/orgs/ID/invites".to_owned(), Some(invite)),
    ("DELETE", format!("/orgs/ID/invites/{user}"), None),
    ("DELETE", format!("{within}/invites/ID"), None),
  ];
  let before = org.stored();

  let input = (prop::sample::select(requests), text(1..40));
  fuzz(&input, |((method, route, body), id)| {
    // An address reads these two as no part of a path at all.
    prop_assume!(id != "." && id != "..");
    let route = route.replace("ID", &encoded(&id));
    let status = team.owner.send(method, &route, body.as_ref()).status;
    prop_assert!((400..500).contains(&status), "answered with {status}");
    Ok(())
  });

  assert_eq!(org.stored(), before);
}

/// The name in a body that lacks nothing else, so that an organization made of it would show.
const NEVER_MADE: &str = "Never Made Ltd";

/// Text without blanks at its ends, or none at all.
fn name() -> impl Strategy<Value = String> {
  text(0..40).prop_map(|name| name.trim().to_owned())
}

/// A zone to send, maybe in the wrong case, and how it is kept.
fn known_zone() -> impl Strategy<Value = (String, &'static str)> {
  (prop::sample::select(ZONES.to_vec()), 0..3).prop_map(|(zone, case)| {
    let sent = match case {
      0 => zone.to_owned(),
      1 => zone.to_lowercase(),
      _ => zone.to_uppercase(),
    };
    (sent, zone)
  })
}

/// A zone to send and how it is kept, or no second one where nobody knows the first.
fn zone() -> impl Strategy<Value = (String, Option<&'static str>)> {
  let known = known_zone().prop_map(|(sent, kept)| (sent, Some(kept)));
  // No zone's name has a character outside ASCII.
  let unknown = text(0..12).prop_map(|zone| (format!("{zone}é"), None));
  prop_oneof![3 => known, 1 => unknown]
}

/// Gives everyone the role they start with, and takes out whoever has none.
fn put_roles(org: &Org, users: &[String; 4], roles: &BTreeMap<usize, &str>) {
  let mut db = db();
  let mut change = db.transaction().expect("a change can begin");
  change
    .execute(
      "DELETE FROM organization_members WHERE org_id = $1::text::uuid",
      &[&org.id],
    )
    .expect("the people can be taken out");
  for (whose, role) in roles {
    change
      .execute(
        "INSERT INTO organization_members (org_id, user_id, role)
         VALUES ($1::text::uuid, $2::text::uuid, $3)",
        &[&org.id, &users[*whose], role],
      )
      .expect("someone can be put in");
  }
  change.commit().expect("the change can be kept");
}

/// Who has which role, by their place among the users.
fn stored_roles(org: &Org, users: &[String; 4]) -> BTreeMap<usize, &'static str> {
  let stored = org.stored();
  let people = stored["members"].as_object().expect("the people");
  let role = |person: &Value| match person["role"].as_str() {
    Some("owner") => "owner",
    Some("admin") => "admin",
    Some("member") => "member",
    other => panic!("{other:?} is no role"),
  };
  people
    .iter()
    .map(|(user, person)| {
      let whose = users.iter().position(|one| one == user);
      (whose.expect("nobody else is in it"), role(person))
    })
    .collect()
}

/// A route that takes a body, and a body that lacks what the route needs or is no JSON at all.
fn unusable_body() -> impl Strategy<Value = (&'static str, &'static str, String)> {
  let whole = prop::sample::select(vec![
    ("POST", "/orgs", json!({ "name": NEVER_MADE }), "name"),
    ("PUT", "/orgs/ORG", json!({ "name": NEVER_MADE }), "name"),
    (
      "PUT",
      "/orgs/ORG",
      json!({ "timezone": "Asia/Tokyo" }),
      "timezone",
    ),
    (
      "PUT",
      "/orgs/ORG/members/MEMBER",
      json!({ "role": "admin" }),
      "role",
    ),
    (
      "POST",
      "/orgs/ORG/invites",
      json!({ "email": "a@example.com", "role": "member" }),
      "email",
    ),
    (
      "POST",
      "/orgs/ORG/invites",
      json!({ "email": "a@example.com", "role": "member" }),
      "role",
    ),
  ]);
  let wrong = prop_oneof![
    1 => Just(None),
    1 => Just(Some(Value::Null)),
    1 => any::<bool>().prop_map(|value| Some(json!(value))),
    1 => any::<i32>().prop_map(|value| Some(json!(value))),
    1 => text(0..5).prop_map(|value| Some(json!([value]))),
    1 => text(0..5).prop_map(|value| Some(json!({ "name": value }))),
  ];
  // Where the whole body stops, for one that is cut off instead.
  let cut = prop::option::weighted(0.3, any::<prop::sample::Index>());
  (whole, wrong, cut).prop_map(|((method, route, mut body, field), wrong, cut)| {
    if let Some(cut) = cut {
      let mut body = body.to_string();
      body.truncate(cut.index(body.len()));
      return (method, route, body);
    }
    let fields = body.as_object_mut().expect("the body is an object");
    fields.remove(field);
    if let Some(wrong) = wrong {
      fields.insert(field.to_owned(), wrong);
    }
    (method, route, body.to_string())
  })
}
