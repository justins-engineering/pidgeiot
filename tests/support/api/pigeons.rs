//! What a customer keeps with a pigeon, for the tests that change it or are refused to.

use proptest::prelude::*;
use serde_json::{Value, json};

use crate::customer::{Customer, Pigeon};
use crate::db::db;
use crate::firmware::BOARD;
use crate::http::Reply;

/// An address on this machine nobody answers at. Nothing is ever sent there, because no pigeon
/// that forwards to it reports a reading.
pub const NOWHERE: &str = "http://127.0.0.1:9/write";

impl Pigeon {
  /// One of this pigeon's dashboard routes. An empty `rest` is the pigeon itself.
  pub fn route(&self, rest: &str) -> String {
    format!("/pigeons/{}{rest}", self.id)
  }
}

impl Customer {
  /// Reads a route that has to answer with JSON.
  pub fn read(&self, route: &str) -> Value {
    self.send("GET", route, None).expect_status(200).json()
  }

  /// The id of this customer's account, which a flock of their own carries.
  pub fn account_id(&self) -> String {
    let body = json!({ "name": "Porch lights" });
    let flock = self.send("POST", "/flocks", Some(&body)).expect_status(201);
    let flock = flock.json();
    let id = flock["user_id"].as_str().expect("a flock has a user id");
    id.to_owned()
  }

  /// Everyone with access to a pigeon. Sorted, because the document promises no order.
  pub fn access_list(&self, pigeon: &Pigeon) -> Vec<Value> {
    let list = self.read(&pigeon.route("/acl"));
    let mut rows = list.as_array().expect("the access list is a list").clone();
    rows.sort_by_key(Value::to_string);
    rows
  }

  /// Gives an account a role on a pigeon.
  pub fn grant(&self, pigeon: &Pigeon, account: &str, role: &str) -> Reply {
    let body = json!({ "entity_id": account, "role": role });
    self.send("POST", &pigeon.route("/acl"), Some(&body))
  }

  /// Registers a device with every field filled in, tagged with the usual board.
  pub fn labelled_pigeon(&self, flock: &str) -> Pigeon {
    let body = json!({
      "flock_id": flock, "name": "Porch light", "serial": "A-17", "tags": "porch,north",
      "board": BOARD, "connector": { "Https": { "endpoint": "", "token": "" } },
    });
    let reply = self.send("POST", "/flock/pigeons", Some(&body));
    let pigeon = &reply.expect_status(201).json()["pigeon"];
    Pigeon {
      id: crate::firmware::id_of(pigeon).to_owned(),
      token: crate::device::token_in(pigeon, "Https"),
    }
  }
}

/// All that is kept of a pigeon and can be read. It has no `Debug`, because a fault could put a
/// secret into it; [`Kept::changed`] names the part that differs.
#[derive(PartialEq)]
pub struct Kept {
  detail: Value,
  access: Vec<Value>,
  dictionary: (u16, String),
  stored: Option<Value>,
  device: u16,
}

impl Kept {
  /// Reads everything as one of the pigeon's owners, and asks for the shadow as the device.
  pub fn of(owner: &Customer, pigeon: &Pigeon) -> Self {
    let device = pigeon.send("GET", "/shadow", None).status;
    let mut detail = owner.read(&pigeon.route("/detail"));
    // The line above can move it.
    let seen = detail["pigeon"]
      .as_object_mut()
      .expect("a pigeon is an object");
    seen.remove("last_seen_at");
    let dictionary = owner.send("GET", &pigeon.route("/log-dictionary"), None);
    Self {
      detail,
      access: owner.access_list(pigeon),
      dictionary: (dictionary.status, dictionary.text),
      stored: stored_pigeon(&pigeon.id),
      device,
    }
  }

  /// The first part in which the two differ, or nothing if they are the same.
  pub fn changed(&self, after: &Self) -> Option<&'static str> {
    if self.detail["pigeon"] != after.detail["pigeon"] {
      Some("the pigeon")
    } else if self.detail != after.detail {
      Some("the shadow")
    } else if self.access != after.access {
      Some("the access list")
    } else if self.dictionary != after.dictionary {
      Some("the log dictionary")
    } else if self.stored != after.stored {
      Some("the copy the lists are made from")
    } else if self.device != after.device {
      Some("what the device's token is answered")
    } else {
      None
    }
  }
}

/// The copy of a pigeon the owner's lists, the limits and the alerts are made from, or nothing if
/// it is gone.
pub fn stored_pigeon(pigeon: &str) -> Option<Value> {
  let row = db()
    .query_opt(
      "SELECT jsonb_build_object(
         'flock_id', flock_id, 'name', name, 'serial', serial, 'tags', tags, 'board', board,
         'suspended', suspended_at IS NOT NULL,
         'shadows', (SELECT count(*) FROM pigeon_shadow s WHERE s.id = p.id),
         'access', (SELECT coalesce(jsonb_object_agg(entity_id, role), '{}')
                    FROM pigeon_acl a WHERE a.id = p.id)
       )::text
       FROM pigeons p WHERE id = $1",
      &[&pigeon],
    )
    .expect("the pigeons can be read");
  row.map(|row| serde_json::from_str(row.get(0)).expect("Postgres writes JSON"))
}

/// Text of any characters but the NUL, which no route takes.
pub fn text(length: std::ops::Range<usize>) -> impl Strategy<Value = String> {
  let letter = any::<char>().prop_filter("a NUL", |letter| *letter != '\0');
  prop::collection::vec(letter, length).prop_map(String::from_iter)
}

/// Any account id.
pub fn account() -> impl Strategy<Value = String> {
  any::<u128>().prop_map(|number| {
    let hex = format!("{number:032x}");
    let parts = [
      &hex[..8],
      &hex[8..12],
      &hex[12..16],
      &hex[16..20],
      &hex[20..],
    ];
    parts.join("-")
  })
}
