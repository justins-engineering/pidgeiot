//! The limiter in front of each public form still refuses.
//!
//! The limit is the test stack's own, from `[env.test]` in `dovecote/wrangler.toml`. A local window
//! starts and ends by the clock, so a run of requests may meet the limit only in the next one.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread::scope;
use std::time::{Duration, Instant};

use rstest::rstest;
use support::forms::unused_address;
use support::http::{Reply, send_bytes};
use support::stack::api;
use support::{Timed, timed};

const FORMS_A_MINUTE: u64 = 3000;

/// Forms are counted by address, so each case has its own. What fills the window is refused for
/// its type before anything is read or stored, which is quick. The cases take turns.
///
/// The refusal is never a 401, which would sign the dashboard out. Each form has a limit of its
/// own, so the other two still answer the same address.
#[rstest]
#[case::feedback("/feedback", ["/contact", "/errors"])]
#[case::contact("/contact", ["/feedback", "/errors"])]
#[case::errors("/errors", ["/feedback", "/contact"])]
fn an_address_that_sends_too_many_forms_is_refused(
  #[from(timed)] _timed: Timed,
  #[case] route: &str,
  #[case] others: [&str; 2],
) {
  static TURN: Mutex<()> = Mutex::new(());
  let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
  let send = |route: &str, address: &str| {
    let headers = [("CF-Connecting-IP", address), ("Content-Type", "text/html")];
    send_bytes("POST", &api(route), &headers, b"")
  };
  let (address, elsewhere) = (unused_address(), unused_address());

  let refused = send_until_refused(|| send(route, &address));

  assert_eq!(refused, 429);
  assert_eq!(send(route, &elsewhere).status, 400, "from another address");
  for other in others {
    assert_eq!(send(other, &address).status, 400, "{other}");
  }
}

/// Sends the same request until one is not answered with 400, and returns that answer's status.
/// Checks that at least the limit was answered before it.
///
/// A limiter that lets more through than all the windows since the start allow is found out at
/// once. The four minutes are only for a machine too busy to fill a window.
fn send_until_refused(request: impl Fn() -> Reply + Sync) -> u16 {
  let began = Instant::now();
  let (answered, other) = (AtomicU64::new(0), AtomicU64::new(0));
  let goes_on = || {
    let windows = began.elapsed().as_secs() / 60 + 2;
    other.load(Ordering::Relaxed) == 0
      && answered.load(Ordering::Relaxed) <= windows * FORMS_A_MINUTE
      && began.elapsed() < Duration::from_secs(240)
  };
  scope(|threads| {
    for _ in 0..4 {
      threads.spawn(|| {
        while goes_on() {
          match request().status {
            400 => answered.fetch_add(1, Ordering::Relaxed),
            status => other.swap(status.into(), Ordering::Relaxed),
          };
        }
      });
    }
  });

  let took = began.elapsed().as_secs();
  let answered = answered.into_inner();
  let status = other.into_inner();
  assert_ne!(
    status, 0,
    "{answered} forms were let through in {took} seconds"
  );
  assert!(
    answered >= FORMS_A_MINUTE,
    "{status} came after {answered} forms, below the limit"
  );
  status.try_into().expect("a status is a small number")
}
