//! Which pigeons of a flock are behind, `GET /flocks/:flock_id/shadow/versions`.
//!
//! The list is made from the Postgres copy of the shadows, which is written after the answer to
//! what changed them, so each test waits for it.

use rstest::rstest;
use serde_json::{Value, json};
use support::db::db;
use support::firmware::encoded;
use support::flocks::{Team, shared_team};
use support::timing::wait_until;
use support::{Customer, Timed, new_customer, shared_customer, timed};

#[rstest]
fn a_pigeon_is_behind_until_its_device_reports(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let ready = team.new_pigeon(&flock);
  let behind = team.new_pigeon(&flock);
  let config = json!({ "brightness": 40, "menu": "waffles" });
  let version = [&ready, &behind].map(|pigeon| {
    let shadow = team.owner.configure(pigeon, &config);
    let shadow = shadow.expect_status(200).json();
    shadow["target_version"].as_i64().expect("a version")
  });
  let report = json!({ "current_config": { "brightness": 39 }, "current_version": version[0] });
  let reply = ready.send("POST", "/shadow", Some(&report));
  reply.expect_status(200);

  let mut wanted = [
    (
      ready.id,
      version[0],
      version[0],
      json!({ "brightness": 39 }),
    ),
    (behind.id, version[1], 0, json!({})),
  ];
  wanted.sort_by(|left, right| left.0.cmp(&right.0));
  wait_until("the copies have both targets and the report", || {
    let list = versions(&team.owner, &flock, "");
    let list = list["pigeons"].as_array().expect("a list").clone();
    let seen = list.iter().map(|one| {
      (
        one["pigeon_id"].clone(),
        one["target_version"].clone(),
        one["current_version"].clone(),
      )
    });
    let wanted = wanted.iter();
    seen.eq(wanted.map(|(id, target, current, _)| (json!(id), json!(target), json!(current))))
  });

  // No key was asked for, so no config is shown.
  let list = versions(&team.owner, &flock, "");
  assert_eq!(list["truncated"], false);
  assert!(!list.to_string().contains("waffles"));

  let list = versions(&team.owner, &flock, "?keys=brightness,size");
  assert!(!list.to_string().contains("waffles"));
  let pigeons = list["pigeons"].as_array().expect("a list");
  assert_eq!(pigeons.len(), 2);
  for (pigeon, (_, _, _, current)) in pigeons.iter().zip(&wanted) {
    assert_eq!(pigeon["target"], json!({ "brightness": 40 }));
    assert_eq!(&pigeon["current"], current);
    assert_ne!(pigeon["updated_at"], Value::Null);
  }
}

/// What the flock gives a pigeon counts too.
#[rstest]
fn the_flocks_part_of_a_config_is_listed(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let pigeon = team.new_pigeon(&flock);
  let own = json!({ "stop": "Elm Street" });
  team.owner.configure(&pigeon, &own).expect_status(200);

  let config = json!({ "layout": { "rows": [1, 2] } });
  team.owner.configure_flock(&flock, 0, &config);

  wait_until("the pigeon's row has both parts", || {
    let list = versions(&team.owner, &flock, "?keys=layout,stop");
    list["pigeons"][0]["target"] == json!({ "layout": { "rows": [1, 2] }, "stop": "Elm Street" })
  });
}

#[rstest]
fn a_flock_without_pigeons_lists_none(
  #[from(timed)] _timed: Timed,
  #[from(shared_customer)] customer: &Customer,
) {
  let flock = customer.new_flock("Porch lights");

  assert_eq!(
    versions(customer, &flock, "?keys=brightness"),
    json!({ "pigeons": [], "truncated": false })
  );
}

/// A key is counted in bytes, and an `é` is two.
#[rstest]
#[case::eight(String::from("a,b,c,d,e,f,g,h"), 200)]
#[case::nine(String::from("a,b,c,d,e,f,g,h,i"), 400)]
#[case::of_128_bytes("k".repeat(128), 200)]
#[case::of_129_bytes("k".repeat(129), 400)]
#[case::of_128_bytes_in_64_letters("é".repeat(64), 200)]
#[case::of_130_bytes_in_65_letters("é".repeat(65), 400)]
#[case::one_of_129_bytes_among_others(format!("a,{}", "k".repeat(129)), 400)]
#[case::an_empty_one_between(String::from("a,,b"), 400)]
#[case::an_empty_one_at_the_end(String::from("a,"), 400)]
fn at_most_eight_keys_of_128_bytes_are_looked_up(
  #[from(timed)] _timed: Timed,
  #[from(shared_customer)] customer: &Customer,
  #[case] keys: String,
  #[case] status: u16,
) {
  let flock = customer.new_flock("Porch lights");
  let route = format!("/flocks/{flock}/shadow/versions?keys={}", encoded(&keys));

  assert_eq!(customer.send("GET", &route, None).status, status);
}

/// The test writes the rows itself: nobody registers a thousand devices for one test, and only a
/// failed copy leaves a pigeon without a shadow row.
#[rstest]
fn a_large_flock_lists_its_first_thousand_by_id(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let flock = new_customer.new_flock("Porch lights");
  let mut db = db();
  let mut add = |from: i32, to: i32| {
    let added = db.execute(
      "INSERT INTO pigeons (id, flock_id, connector, created_at, updated_at)
       SELECT encode(sha256(convert_to($1 || n, 'UTF8')), 'hex'), $1::text::uuid,
         '{\"Https\":{\"endpoint\":\"\",\"token\":\"\"}}', now(), now()
       FROM generate_series($2::int, $3::int) AS n",
      &[&flock, &from, &to],
    );
    added.expect("the rows are written")
  };

  assert_eq!(add(1, 1000), 1000);
  let full = versions(&new_customer, &flock, "");
  assert_eq!(add(1001, 1001), 1);
  let over = versions(&new_customer, &flock, "");

  let rows = db.query(
    "SELECT id FROM pigeons WHERE flock_id = $1::text::uuid",
    &[&flock],
  );
  let rows = rows.expect("the rows are read");
  let mut ids: Vec<String> = rows.iter().map(|row| row.get(0)).collect();
  ids.sort();
  let deleted = db.execute(
    "DELETE FROM pigeons WHERE flock_id = $1::text::uuid",
    &[&flock],
  );
  assert_eq!(deleted.expect("the rows are taken out"), 1001);

  assert_eq!(full["truncated"], false);
  assert_eq!(full["pigeons"].as_array().map(Vec::len), Some(1000));
  assert_eq!(over["truncated"], true);
  let listed = over["pigeons"].as_array().expect("a list");
  let listed_ids: Vec<_> = listed.iter().map(|one| &one["pigeon_id"]).collect();
  assert!(
    listed_ids == ids[..1000].iter().collect::<Vec<_>>(),
    "the first 1,000 by id"
  );
  for one in listed {
    assert_eq!(one["target_version"], 0);
    assert_eq!(one["current_version"], 0);
    assert_eq!(one["updated_at"], Value::Null);
  }
}

fn versions(customer: &Customer, flock: &str, query: &str) -> Value {
  let route = format!("/flocks/{flock}/shadow/versions{query}");
  customer.send("GET", &route, None).expect_status(200).json()
}
