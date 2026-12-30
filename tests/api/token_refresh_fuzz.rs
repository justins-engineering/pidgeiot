//! Rules for giving a device a new token, `POST /pigeons/:id/token/refresh`.
//!
//! Each rule has a customer of its own, because it creates pigeons and the free plan stops at ten.

use std::cell::RefCell;

use proptest::prelude::*;
use rstest::rstest;
use support::device::token_in;
use support::http::send_text;
use support::stack::api;
use support::{Customer, Pigeon, Timed, fuzz, new_customer, new_pigeon, shared_customer, timed};

/// Someone other than the owner. It holds no session, so a failing input can be printed.
#[derive(Clone, Debug)]
enum Stranger {
  NoSession,
  MadeUpSession(String),
  AnotherCustomer,
}

/// A refused refresh leaves the device its token.
#[rstest]
fn a_stranger_never_changes_a_token(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[from(shared_customer)] other: &Customer,
) {
  let pigeon = new_pigeon(&new_customer);
  let route = format!("/pigeons/{}/token/refresh", pigeon.id);
  let stranger = prop_oneof![
    1 => Just(Stranger::NoSession),
    2 => "[!-:<-~]{0,60}".prop_map(Stranger::MadeUpSession),
    2 => Just(Stranger::AnotherCustomer),
  ];

  fuzz(&(stranger, body()), |(stranger, body)| {
    let body = body.as_deref();
    let (reply, expected) = match stranger {
      Stranger::NoSession => (send_text("POST", &api(&route), &[], body), 401),
      Stranger::MadeUpSession(session) => {
        let cookie = format!("ory_kratos_session={session}");
        let headers = [("Cookie", cookie.as_str())];
        (send_text("POST", &api(&route), &headers, body), 401)
      }
      Stranger::AnotherCustomer => (other.send_text("POST", &route, body), 403),
    };
    prop_assert_eq!(reply.status, expected);
    prop_assert_eq!(status(&pigeon), 200, "the status of the device's own token");
    Ok(())
  });
}

/// After every refresh exactly one token works, whatever the owner's request carried.
#[rstest]
fn exactly_one_token_works_after_each_refresh(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let current = RefCell::new(new_pigeon(&new_customer));
  let route = format!("/pigeons/{}/token/refresh", current.borrow().id);

  fuzz(&body(), |body| {
    let reply = new_customer.send_text("POST", &route, body.as_deref());
    prop_assert_eq!(reply.status, 200);
    let new = Pigeon {
      id: current.borrow().id.clone(),
      token: token_in(&reply.json(), "Https"),
    };
    let old = current.replace(new);
    prop_assert_eq!(
      status(&current.borrow()),
      200,
      "the status of the new token"
    );
    prop_assert_eq!(status(&old), 401, "the status of the old token");
    Ok(())
  });
}

/// What the device is answered when it reads its shadow with this token.
fn status(pigeon: &Pigeon) -> u16 {
  pigeon.send("GET", "/shadow", None).status
}

/// The route takes no body, so any or none may come.
fn body() -> impl Strategy<Value = Option<String>> {
  let text = prop::collection::vec(any::<char>(), 0..40).prop_map(String::from_iter);
  prop::option::of(text)
}
