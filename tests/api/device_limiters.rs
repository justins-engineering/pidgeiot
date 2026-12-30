//! Each limiter in front of the device's shadow and values still refuses.
//!
//! The limits are the test stack's own, from `[env.test]` in `dovecote/wrangler.toml`. A local
//! window starts and ends by the clock, so a run of requests may begin in the middle of one and
//! meet the limit only in the next.
//!
//! These tests take turns, and each sends over a few connections at once. The whole run shares one
//! backend, and a single slow row of requests might never fill a window while other tests run.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::{scope, sleep};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rstest::rstest;
use serde_json::json;
use support::http::Reply;
use support::{Customer, Timed, new_customer, new_pigeon, timed};

const SHADOW_POLLS_A_MINUTE: u32 = 6000;
const VALUES_POLLS_A_MINUTE: u32 = 3000;
const FAILED_SIGN_INS_A_MINUTE: u32 = 3000;

/// The shadow limiter counts by pigeon, so a pigeon of its own keeps it from starving other tests.
///
/// The device has an address of its own too. It polls more often than an address may fail to sign
/// in, so this also shows that good requests are not counted as failed ones.
#[rstest]
fn a_device_that_polls_its_shadow_too_often_is_told_to_wait(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let _turn = take_turn();
  let pigeon = new_pigeon(&new_customer);
  let neighbour = new_pigeon(&new_customer);
  let (address, bearer) = (unused_address(), pigeon.bearer());
  let device = [
    ("CF-Connecting-IP", address.as_str()),
    ("Authorization", bearer.as_str()),
  ];

  let refusal = send_until_refused(200, SHADOW_POLLS_A_MINUTE, || {
    pigeon.send_as(&device, "GET", "/shadow", None)
  });

  assert_waits(&refusal);
  let other = neighbour.send("GET", "/shadow", None);
  assert_eq!(other.status, 200, "another pigeon's poll");
}

/// The values limiter counts by pigeon and address, so the pigeon and both addresses are its own.
#[rstest]
fn a_sign_that_polls_its_values_too_often_is_told_to_wait(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let _turn = take_turn();
  let pigeon = new_pigeon(&new_customer);
  let neighbour = new_pigeon(&new_customer);
  let (address, elsewhere) = (unused_address(), unused_address());
  let (bearer, neighbours) = (pigeon.bearer(), neighbour.bearer());
  let sign = [
    ("CF-Connecting-IP", address.as_str()),
    ("Authorization", bearer.as_str()),
  ];

  let refusal = send_until_refused(200, VALUES_POLLS_A_MINUTE, || {
    pigeon.send_as(&sign, "GET", "/values", None)
  });

  assert_waits(&refusal);
  let from_elsewhere = [("CF-Connecting-IP", elsewhere.as_str()), sign[1]];
  let reply = pigeon.send_as(&from_elsewhere, "GET", "/values", None);
  assert_eq!(reply.status, 200, "the same pigeon from another address");
  let next_to_it = [sign[0], ("Authorization", neighbours.as_str())];
  let reply = neighbour.send_as(&next_to_it, "GET", "/values", None);
  assert_eq!(reply.status, 200, "another pigeon from the same address");
}

/// Failed sign-ins are counted by address, over every pigeon, so the address is its own: any other
/// test that shared it would be refused too. The tests' usual address is not counted at all, because
/// the test stack names it as the CoAP terminator's.
#[rstest]
fn an_address_that_keeps_failing_to_sign_in_is_told_to_wait(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let turn = take_turn();
  let pigeon = new_pigeon(&new_customer);
  let (address, elsewhere, bearer) = (unused_address(), unused_address(), pigeon.bearer());
  let intruder = [
    ("CF-Connecting-IP", address.as_str()),
    ("Authorization", "Bearer never-a-token"),
  ];
  let report = json!({ "current_config": {}, "current_version": 0 }).to_string();

  // Reports, because no other limiter counts those.
  let refusal = send_until_refused(401, FAILED_SIGN_INS_A_MINUTE, || {
    pigeon.send_as(&intruder, "POST", "/shadow", Some(&report))
  });
  let refused_at = Instant::now();

  let wait = assert_waits(&refusal);
  let device = [intruder[0], ("Authorization", bearer.as_str())];
  let from_elsewhere = [("CF-Connecting-IP", elsewhere.as_str()), device[1]];
  let calls = [
    ("GET", "/shadow", None),
    ("POST", "/shadow", Some(report.as_str())),
    ("GET", "/values", None),
  ];
  for (method, route, body) in calls {
    let reply = pigeon.send_as(&device, method, route, body);
    assert_waits(&reply);
    let reply = pigeon.send_as(&from_elsewhere, method, route, body);
    assert_eq!(reply.status, 200, "{method} {route} from another address");
  }

  drop(turn);
  // A second more than it was told, for the time the refusal itself took.
  sleep((refused_at + Duration::from_secs(wait + 1)).saturating_duration_since(Instant::now()));
  let reply = pigeon.send_as(&device, "GET", "/shadow", None);
  assert_eq!(reply.status, 200, "the right token, once the wait is over");
}

/// Waits for the other limiter tests. One that failed does not stop the next.
fn take_turn() -> MutexGuard<'static, ()> {
  static TURN: Mutex<()> = Mutex::new(());
  TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Sends the same request until one is answered with something other than `usual`, and returns that
/// answer. Checks that at least `limit` requests were answered as usual before it.
fn send_until_refused(usual: u16, limit: u32, request: impl Fn() -> Reply + Sync) -> Reply {
  let deadline = Instant::now() + Duration::from_secs(240);
  let answered = AtomicU32::new(0);
  let other = Mutex::new(None);
  let is_over = || other.lock().expect("no sender panics with it").is_some();
  scope(|threads| {
    for _ in 0..4 {
      threads.spawn(|| {
        while !is_over() && Instant::now() < deadline {
          let reply = request();
          if reply.status == usual {
            answered.fetch_add(1, Ordering::Relaxed);
          } else {
            other
              .lock()
              .expect("no sender panics with it")
              .get_or_insert(reply);
          }
        }
      });
    }
  });

  let answered = answered.into_inner();
  let Some(reply) = other.into_inner().expect("no sender panics with it") else {
    panic!("the limiter let {answered} requests through in four minutes");
  };
  assert!(
    answered >= limit,
    "{} came after {answered} requests, below the limit of {limit}",
    reply.status
  );
  reply
}

/// Checks a limiter's answer and returns the seconds it says to wait, which the documentation puts
/// at one window of a minute at most.
fn assert_waits(reply: &Reply) -> u64 {
  assert_eq!(reply.status, 429, "the status over the limit");
  let wait = reply.header("retry-after").expect("a 429 has Retry-After");
  let wait = wait.parse().expect("Retry-After is a number of seconds");
  assert!((1..=60).contains(&wait), "Retry-After is {wait}");
  wait
}

/// An address no other test or run has used, from the range kept for documentation (RFC 3849).
fn unused_address() -> String {
  static COUNT: AtomicU32 = AtomicU32::new(1);
  let now = SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .expect("the clock is past 1970");
  let seconds = now.as_secs();
  format!(
    "2001:db8:{:x}:{:x}::{:x}",
    seconds >> 16 & 0xffff,
    seconds & 0xffff,
    COUNT.fetch_add(1, Ordering::Relaxed)
  )
}
