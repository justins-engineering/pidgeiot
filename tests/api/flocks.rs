//! A customer's flocks: `GET /flocks`, `POST /flocks` and `DELETE /flocks/:flock_id`.
//!
//! Who may do which of it is in `flock_access.rs`.

use rstest::rstest;
use serde_json::{Value, json};
use support::db::unix_seconds;
use support::flocks::{NO_FLOCK, Team, inside, shared_team, stored_flock};
use support::timing::now;
use support::{Customer, Timed, new_customer, shared_customer, timed};

/// The list of the organization's members says independently which account the caller is.
#[rstest]
fn a_new_flock_is_the_callers_own_and_empty(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let name = " Backyard \"Coop\" №7 🐦 ";

  let reply = team
    .member
    .send("POST", "/flocks", Some(&json!({ "name": name })));

  assert_eq!(reply.status, 201);
  let flock = reply.json();
  let id = flock["id"].as_str().expect("a flock has an id");
  assert_eq!(
    reply.header("location"),
    Some(format!("/flocks/{id}").as_str())
  );
  assert_eq!(flock["name"], name);
  assert_eq!(flock["user_id"], team.user_id(&team.member));
  assert_eq!(flock["org_id"], Value::Null);
  assert_eq!(flock["pigeon_ids"], json!([]));
  let created = unix_seconds(flock["created_at"].as_str().expect("a time is text"));
  assert!((now() - created).abs() < 60, "the flock was made just now");
  assert_eq!(team.member.listed(id), Some(flock));
}

#[rstest]
#[case::empty(r#"{"name":""}"#)]
#[case::missing("{}")]
#[case::null(r#"{"name":null}"#)]
#[case::a_number(r#"{"name":7}"#)]
#[case::a_list(r#"{"name":["Backyard Coop"]}"#)]
#[case::cut_off(r#"{"name":"Backyard Coop""#)]
#[case::no_json("Backyard Coop")]
#[case::nothing("")]
fn a_flock_without_a_name_is_refused_and_not_listed(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] body: &str,
) {
  let reply = new_customer.send_text("POST", "/flocks", Some(body));

  assert_eq!(reply.status, 400);
  assert!(!reply.text.is_empty(), "the refusal says why");
  assert_eq!(new_customer.flocks(), Vec::<Value>::new());
}

#[rstest]
fn a_flock_lists_the_pigeons_in_it(#[from(timed)] _timed: Timed, #[from(shared_team)] team: &Team) {
  let flock = team.new_flock("Porch lights");
  let other = team.new_flock("Garden lights");
  let mut pigeons = vec![team.new_pigeon(&flock).id, team.new_pigeon(&flock).id];
  let elsewhere = team.new_pigeon(&other).id;
  pigeons.sort();

  assert_eq!(pigeons_of(&team.owner, &flock), pigeons);
  assert_eq!(pigeons_of(&team.owner, &other), [elsewhere]);
}

#[rstest]
fn a_deleted_flock_is_gone(
  #[from(timed)] _timed: Timed,
  #[from(shared_customer)] customer: &Customer,
) {
  let flock = customer.new_flock("Porch lights");
  let kept = customer.new_flock("Garden lights");

  let reply = customer.send("DELETE", &format!("/flocks/{flock}"), None);

  assert_eq!((reply.status, reply.text.as_str()), (200, ""));
  assert_eq!(customer.listed(&flock), None);
  assert_eq!(stored_flock(&flock), None);
  assert!(customer.listed(&kept).is_some(), "the other flock stays");
  let config = customer.send("GET", &format!("/flocks/{flock}/config"), None);
  assert_eq!(config.status, 403);
}

#[rstest]
fn a_flock_with_pigeons_is_deleted_only_once_they_are(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let flock = team.new_flock("Porch lights");
  let route = format!("/flocks/{flock}");
  let config = json!({ "brightness": 40 });
  team.owner.configure_flock(&flock, 0, &config);
  let pigeons: Vec<_> = (0..3).map(|_| team.new_pigeon(&flock)).collect();
  let before = team.owner.listed(&flock);

  let reply = team.owner.send("DELETE", &route, None);

  assert_eq!(reply.status, 409);
  let digits: String = reply.text.chars().filter(char::is_ascii_digit).collect();
  assert_eq!(digits, "3", "the refusal says how many are in the way");
  assert_eq!(team.owner.listed(&flock), before);
  assert_eq!(
    inside(&team.owner.flock_config(&flock)["target_config"]),
    config
  );
  for pigeon in &pigeons {
    assert_eq!(pigeon.send("GET", "/shadow", None).status, 200);
    let gone = team
      .owner
      .send("DELETE", &format!("/pigeons/{}", pigeon.id), None);
    gone.expect_status(200);
  }
  assert_eq!(team.owner.send("DELETE", &route, None).status, 200);
  assert_eq!(team.owner.listed(&flock), None);
}

#[rstest]
#[case::delete("DELETE", "")]
#[case::transfer("POST", "/transfer")]
#[case::read_config("GET", "/config")]
#[case::write_config("PUT", "/config")]
#[case::versions("GET", "/shadow/versions")]
fn an_id_that_is_no_flock_is_refused(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  #[case] method: &str,
  #[case] route: &str,
) {
  let body = match route {
    "/transfer" => Some(json!({ "org_id": team.org })),
    "/config" if method == "PUT" => Some(json!({ "target_config": {}, "config_version": 0 })),
    _ => None,
  };
  let ask = |id: &str| {
    let route = format!("/flocks/{id}{route}");
    team.owner.send(method, &route, body.as_ref()).status
  };

  // An unknown flock and a forbidden one look alike.
  assert_eq!(ask(NO_FLOCK), 403);
  assert_eq!(ask("porch"), 400);
  assert_eq!(ask("0"), 400);
  assert_eq!(ask(&NO_FLOCK.replace('8', "z")), 400);
}

fn pigeons_of(customer: &Customer, flock: &str) -> Vec<String> {
  let flock = customer.listed(flock).expect("the flock is listed");
  let ids = flock["pigeon_ids"].as_array().expect("the ids are a list");
  let mut ids: Vec<_> = ids
    .iter()
    .map(|id| id.as_str().expect("an id is text").to_owned())
    .collect();
  ids.sort();
  ids
}
