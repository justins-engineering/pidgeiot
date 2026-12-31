//! What stands beside a pigeon in a request for many never decides who finds it, also when it is an
//! id that holds a NUL character.
//!
//! What a bad id does to a customer's only pigeon is in `batch_bad_ids.rs`.

use proptest::prelude::*;
use rstest::{fixture, rstest};
use serde_json::{Value, json};
use support::firmware::new_pigeon_for;
use support::flocks::{Team, shared_team};
use support::nul::{IN_JSON, MARK};
use support::pigeons::account;
use support::{Customer, Timed, fuzz, new_pigeon, timed};

/// `PIGEON` stands for the id of a person's own pigeon with a guest.
#[rstest]
#[case::nothing_else(r#"["PIGEON"]"#)]
#[case::a_nul_last(r#"["PIGEON","␀"]"#)]
#[case::a_nul_first(r#"["␀","PIGEON"]"#)]
#[case::its_own_id_and_a_nul_last(r#"["PIGEON","PIGEON␀"]"#)]
#[case::its_own_id_and_a_nul_first(r#"["PIGEON␀","PIGEON"]"#)]
fn a_nul_in_a_list_hides_no_pigeon_that_has_a_guest(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  home: &Home,
  #[case] ids: &str,
) {
  let ids = written(ids, &home.with_a_guest);

  let once = || (200, vec![home.with_a_guest.clone()]);
  assert_eq!(found(&home.host, &ids), [once(), once()], "the owner");
  assert_eq!(found(&team.stranger, &ids), [once(), once()], "the guest");
}

/// `PIGEON` stands for the id of a pigeon the stranger's organization was let in to before the
/// pigeon moved into another one.
#[rstest]
#[case::nothing_else(r#"["PIGEON"]"#)]
#[case::a_nul_last(r#"["PIGEON","␀"]"#)]
#[case::a_nul_first(r#"["␀","PIGEON"]"#)]
#[case::its_own_id_and_a_nul_last(r#"["PIGEON","PIGEON␀"]"#)]
#[case::its_own_id_and_a_nul_first(r#"["PIGEON␀","PIGEON"]"#)]
fn a_nul_in_a_list_opens_no_pigeon_of_another_organization(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  home: &Home,
  #[case] ids: &str,
) {
  let ids = written(ids, &home.moved_away);

  assert_eq!(found(&team.stranger, &ids), [(200, vec![]), (200, vec![])]);
}

#[rstest]
fn whatever_ids_stand_beside_it_a_pigeon_is_found_as_when_asked_for_alone(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
  home: &Home,
) {
  let known = [&home.with_a_guest, &home.registered_there, &home.moved_away].map(String::clone);
  let [with_a_guest, registered_there, moved_away] = known.each_ref();
  let people = [
    ("the host", &home.host, vec![with_a_guest]),
    ("the guest", &team.stranger, vec![with_a_guest]),
    ("the owner", &team.owner, vec![registered_there, moved_away]),
    ("a member", &team.member, vec![registered_there, moved_away]),
  ];
  let expected = |finds: &[&String], ids: &[String]| {
    let mut there: Vec<_> = ids
      .iter()
      .filter(|id| finds.contains(id))
      .cloned()
      .collect();
    there.sort_unstable();
    [(200, there.clone()), (200, there)]
  };
  for (who, customer, finds) in &people {
    for id in &known {
      let alone = [id.clone()];
      let answers = found(customer, &json!(alone).to_string());
      assert_eq!(answers, expected(finds, &alone), "{who}, one id alone");
    }
  }

  let ids = prop::sample::subsequence(known.to_vec(), 0..=known.len());
  let ids = (ids, prop::collection::vec(odd_id(&known), 0..6));
  let ids = ids.prop_map(|(known, odd)| [known, odd].concat());
  let input = (0..people.len(), ids.prop_shuffle());
  fuzz(&input, |(person, ids)| {
    let (who, customer, finds) = &people[person];

    let answers = found(customer, &json!(ids).to_string());

    prop_assert_eq!(answers, expected(finds, &ids), "{}", who);
    Ok(())
  });
}

/// An id that names no pigeon. Half of them can hold a NUL.
fn odd_id(known: &[String]) -> impl Strategy<Value = String> + use<> {
  let known = || prop::sample::select(known.to_vec());
  let letter = prop_oneof![1 => Just('\0'), 4 => any::<char>()];
  prop_oneof![
    2 => prop::collection::vec(letter, 0..70).prop_map(String::from_iter),
    2 => (known(), 0..=64usize).prop_map(|(mut id, place)| {
      id.insert(place, '\0');
      id
    }),
    1 => (known(), 0..64usize).prop_map(|(id, length)| id[..length].to_owned()),
    1 => "[0-9a-f]{0,130}",
    1 => "[0-9a-f]{64}",
    1 => account(),
  ]
}

/// Three pigeons by their ids, and the one person who is not of the shared team. The tests here
/// only read.
struct Home {
  host: Customer,
  /// The host's own, with the team's stranger as a guest.
  with_a_guest: String,
  /// The team's, from the start.
  registered_there: String,
  /// The team's since it moved there. Before that the stranger's organization was let in.
  moved_away: String,
}

#[fixture]
#[once]
fn home(#[from(shared_team)] team: &Team) -> Home {
  let host = Customer::sign_up();
  let with_a_guest = new_pigeon(&host);
  let guest = team.stranger.account_id();
  host
    .grant(&with_a_guest, &guest, "member")
    .expect_status(200);

  let flock = team.admin.new_flock("Porch lights");
  let moved_away = new_pigeon_for(&team.admin, &flock, "Porch light", None);
  let let_in = team.admin.grant(&moved_away, &team.strangers_org, "owner");
  let_in.expect_status(200);
  let there = || (200, vec![moved_away.id.clone()]);
  assert_eq!(
    found(&team.stranger, &json!([moved_away.id]).to_string()),
    [there(), there()],
    "the stranger finds the pigeon before it moves"
  );
  team.admin.transfer(&flock, &team.org).expect_status(200);

  Home {
    host,
    with_a_guest: with_a_guest.id,
    registered_there: team.new_pigeon(&flock).id,
    moved_away: moved_away.id,
  }
}

fn written(ids: &str, pigeon: &str) -> String {
  ids.replace("PIGEON", pigeon).replace(MARK, IN_JSON)
}

/// What each of the two routes for many pigeons answers to this list of ids: the status, and the
/// ids of the pigeons in the answer. Sorted, because the document promises no order.
fn found(customer: &Customer, ids: &str) -> [(u16, Vec<String>); 2] {
  let readings = format!(r#"{{"ids":{ids}}}"#);
  let asked = [
    ("/pigeons/batch", ids, "id"),
    ("/pigeons/batch/telemetry", &readings, "pigeon_id"),
  ];
  asked.map(|(route, body, field)| {
    let reply = customer.send_text("POST", route, Some(body));
    // A refusal is plain text, so its body is left unread and the status tells.
    let list = match reply.status {
      200 => reply.json(),
      _ => json!([]),
    };
    let list = list.as_array().expect("the answer is a list");
    let id = |one: &Value| one[field].as_str().expect("an entry has an id").to_owned();
    let mut ids: Vec<_> = list.iter().map(id).collect();
    ids.sort_unstable();
    (reply.status, ids)
  })
}
