//! A bad id in a request for many pigeons is only missing from the answer, also when it holds a
//! NUL character.
//!
//! A NUL in the keys of the telemetry route is still a 400: `nul_text_pigeons` has that test.

use rstest::{fixture, rstest};
use serde_json::{Value, json};
use support::nul::{IN_JSON, MARK};
use support::timing::wait_until;
use support::{Customer, Pigeon, Timed, new_pigeon, timed};

/// `PIGEON` stands for the id of the customer's own pigeon.
#[rstest]
#[case::text_that_is_no_id(r#"["PIGEON","not-a-pigeon"]"#)]
#[case::text_that_is_no_id_first(r#"["not-a-pigeon","PIGEON"]"#)]
#[case::a_nul(r#"["PIGEON","␀"]"#)]
#[case::a_nul_first(r#"["␀","PIGEON"]"#)]
#[case::their_own_id_and_a_nul(r#"["PIGEON","PIGEON␀"]"#)]
#[case::their_own_id_and_a_nul_first(r#"["PIGEON␀","PIGEON"]"#)]
fn a_customer_gets_their_pigeon_and_nothing_for_a_bad_id(
  #[from(timed)] _timed: Timed,
  home: &Home,
  #[case] ids: &str,
) {
  let (status, pigeons) = home.pigeons(ids);
  assert_eq!(
    (status, pigeons),
    (200, json!([[home.pigeon.id, "Porch light"]])),
    "the status, and the id and name of each pigeon in the answer"
  );
}

#[rstest]
#[case::text_that_is_no_id(r#"["PIGEON","not-a-pigeon"]"#)]
#[case::text_that_is_no_id_first(r#"["not-a-pigeon","PIGEON"]"#)]
#[case::a_nul(r#"["PIGEON","␀"]"#)]
#[case::a_nul_first(r#"["␀","PIGEON"]"#)]
#[case::their_own_id_and_a_nul(r#"["PIGEON","PIGEON␀"]"#)]
#[case::their_own_id_and_a_nul_first(r#"["PIGEON␀","PIGEON"]"#)]
fn a_customer_gets_their_pigeons_readings_and_nothing_for_a_bad_id(
  #[from(timed)] _timed: Timed,
  home: &Home,
  #[case] ids: &str,
) {
  let (status, readings) = home.readings(ids);
  assert_eq!(
    (status, readings),
    (200, json!([[home.pigeon.id, [["temp_c", "21.5"]]]])),
    "the status, and each pigeon in the answer with its keys and values"
  );
}

#[rstest]
#[case::text_that_is_no_id(r#"["not-a-pigeon"]"#)]
#[case::a_nul(r#"["␀"]"#)]
#[case::their_own_id_and_a_nul(r#"["PIGEON␀"]"#)]
fn a_customer_who_asks_only_for_a_bad_id_gets_an_empty_list(
  #[from(timed)] _timed: Timed,
  home: &Home,
  #[case] ids: &str,
) {
  assert_eq!(
    (home.pigeons(ids), home.readings(ids)),
    ((200, json!([])), (200, json!([]))),
    "the status and the answer, for the pigeons and for their readings"
  );
}

/// A customer and their one pigeon, which has reported. The tests here only read.
struct Home {
  customer: Customer,
  pigeon: Pigeon,
}

#[fixture]
#[once]
fn home() -> Home {
  let customer = Customer::sign_up();
  let pigeon = new_pigeon(&customer);
  pigeon
    .send("POST", "/telemetry", Some(&json!({ "temp_c": "21.5" })))
    .expect_status(202);
  let route = format!("/pigeons/{}/telemetry", pigeon.id);
  wait_until("the pigeon's reading is stored", || {
    let latest = customer.send("GET", &route, None).expect_status(200);
    latest.json()[0]["key"] == "temp_c"
  });
  Home { customer, pigeon }
}

impl Home {
  /// The status, and the id and name of each pigeon in the answer.
  fn pigeons(&self, ids: &str) -> (u16, Value) {
    self.ask("/pigeons/batch", &self.written(ids), |pigeon| {
      json!([pigeon["id"], pigeon["name"]])
    })
  }

  /// The status, and the id of each pigeon in the answer with its keys and values.
  fn readings(&self, ids: &str) -> (u16, Value) {
    let body = format!(r#"{{"ids":{},"keys":["temp_c"]}}"#, self.written(ids));
    self.ask("/pigeons/batch/telemetry", &body, |pigeon| {
      let latest = each(&pigeon["telemetry"], |one| {
        json!([one["key"], one["value"]])
      });
      json!([pigeon["pigeon_id"], latest])
    })
  }

  fn written(&self, ids: &str) -> String {
    ids
      .replace("PIGEON", &self.pigeon.id)
      .replace(MARK, IN_JSON)
  }

  /// A refusal is plain text, so its body is left unread and the status tells.
  fn ask(&self, route: &str, body: &str, part: impl Fn(&Value) -> Value) -> (u16, Value) {
    let reply = self.customer.send_text("POST", route, Some(body));
    let answer = match reply.status {
      200 => each(&reply.json(), part),
      _ => Value::Null,
    };
    (reply.status, answer)
  }
}

/// The list with this part of each entry.
fn each(list: &Value, part: impl Fn(&Value) -> Value) -> Value {
  let list = list.as_array().expect("the answer holds a list");
  list.iter().map(part).collect()
}
