//! Rules for invites: an address is kept as it was sent, and only an invite's own token lets
//! someone in.
//!
//! No generator sends a NUL, which these routes refuse, and no address is outside `example.com`.

use std::cell::Cell;

use proptest::prelude::*;
use rstest::rstest;
use serde_json::json;
use support::flocks::{Caller, Team, shared_team};
use support::pigeons::text;
use support::{Timed, fuzz, timed};

/// Never a 5xx. An address of any text is refused and nothing is stored, or it is listed as it was
/// sent with the role it was sent with.
///
/// The document does not say which addresses are good, so only an ordinary one has to be taken. Nor
/// does it speak of capitals or of blanks around one, so those are not compared.
#[rstest]
fn any_address_is_listed_as_sent_or_refused(
  #[from(timed)] _timed: Timed,
  #[from(shared_team)] team: &Team,
) {
  let org = team.new_org_of_the_owner();
  let empty = org.stored();
  let accepted = Cell::new(0);

  let ordinary = "[a-z0-9]{1,20}([.+_-][a-z0-9]{1,10})?".prop_map(|name| (name, true));
  let name = prop_oneof![ordinary, text(0..30).prop_map(|name| (name, false))];
  let role = prop::sample::select(vec!["owner", "admin", "member"]);
  fuzz(&(name, role), |((name, ordinary), role)| {
    let address = format!("{name}@example.com");

    let reply = team.owner.ask_to_invite(&org.id, &address, role);

    if reply.status == 400 && !ordinary {
      prop_assert_eq!(org.stored(), empty.clone());
      return Ok(());
    }
    prop_assert_eq!(reply.status, 201);
    let invite = reply.json()["invite"].clone();
    let listed = team.owner.read(&org.route("/invites"));
    let id = invite["id"].as_str().unwrap_or_default();
    let revoked = org.send(Caller::Owner, "DELETE", &format!("/invites/{id}"), None);

    prop_assert_eq!(listed, json!([invite]));
    let kept = invite["email"].as_str().unwrap_or_default();
    prop_assert_eq!(kept.to_lowercase(), address.trim().to_lowercase());
    prop_assert_eq!(&invite["role"], role);
    prop_assert_eq!(revoked.status, 200);
    prop_assert_eq!(org.stored(), empty.clone());
    accepted.set(accepted.get() + 1);
    Ok(())
  });

  assert!(accepted.get() > 0, "every address was refused");
}

/// Never a 5xx, and no text lets anyone in but the token itself: not one with a character changed,
/// left out or added. It is printed by how it is wrong, never as it was sent.
#[rstest]
fn no_other_token_lets_anyone_in(#[from(timed)] _timed: Timed, #[from(shared_team)] team: &Team) {
  let org = team.new_org_of_the_owner();
  let invite = org.invite(&team.member.email, "admin");
  let before = org.stored();

  let place = any::<prop::sample::Index>;
  let wrong = prop_oneof![
    3 => place().prop_map(Wrong::OneCharacterOff),
    2 => place().prop_map(Wrong::CutOff),
    2 => "[!-~]{1,20}".prop_map(Wrong::WithMore),
    1 => Just(Wrong::Id),
    3 => text(0..60).prop_map(Wrong::MadeUp),
  ];
  let caller = prop::sample::select(vec![Caller::Member, Caller::Stranger, Caller::SignedOut]);
  fuzz(&(wrong, caller), |(wrong, caller)| {
    let mut token = invite.token.clone();
    match &wrong {
      Wrong::OneCharacterOff(place) => {
        let place = place.index(token.len());
        let other = if token[place..].starts_with('A') {
          "B"
        } else {
          "A"
        };
        token.replace_range(place..=place, other);
      }
      Wrong::CutOff(place) => token.truncate(place.index(token.len())),
      Wrong::WithMore(more) => token.push_str(more),
      Wrong::Id => token.clone_from(&invite.id),
      Wrong::MadeUp(text) => token.clone_from(text),
    }

    let body = json!({ "token": token });
    let reply = team.send(caller, "POST", "/invites/accept", Some(&body));

    match caller {
      Caller::SignedOut => prop_assert_eq!(reply.status, 401),
      // The document does not say whether an empty token is a bad request or no invite's.
      _ if token.trim().is_empty() => prop_assert!(matches!(reply.status, 400 | 404)),
      _ => prop_assert_eq!(reply.status, 404),
    }
    prop_assert!(org.stored() == before, "the wrong token did something");
    Ok(())
  });

  assert_eq!(team.member.accept(&invite.token).status, 201);
}

/// How a token is wrong. It holds no part of the right one, so a failing input can be printed.
#[derive(Clone, Debug)]
enum Wrong {
  /// The right one with the character at this place exchanged for another.
  OneCharacterOff(prop::sample::Index),
  /// The right one, ending before this place.
  CutOff(prop::sample::Index),
  /// The right one with this after it.
  WithMore(String),
  /// The invite's id, which every manager sees.
  Id,
  /// Text that never was a token.
  MadeUp(String),
}
