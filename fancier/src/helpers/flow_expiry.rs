//! When a Kratos self-service flow held by an open page has gone stale.
//!
//! A flow lives for its configured lifespan. A page left open past it still shows a working form,
//! but the post meets Kratos's "the login flow expired" message and the person has to type
//! everything again. The page can tell from the flow it already holds when that will happen, so
//! it can fetch a fresh one first, without asking the network whether it is time.

use crate::helpers::session_end::MAX_TICK_MS;
use crate::helpers::{is_page_hidden, sleep_ms};
use dioxus::prelude::*;
use std::future::Future;
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};

/// The shortest lifespan, and the shortest life left by this device's clock, a flow must have for
/// the page to replace it when it lapses. Together with the half-life rule below it keeps
/// replacements at least this far apart whatever Kratos's lifespan is set to.
pub const MIN_REMAINING: Duration = Duration::seconds(60);

/// When a flow that reached the page at `arrived` (this device's clock) should be replaced, or
/// `None` to leave it alone and let Kratos handle the expiry as it always has.
///
/// The deadline is the earlier of the flow's own `expires_at` and its lifespan counted from
/// arrival, which keeps a slow device clock from holding a dead form. A flow is left alone when a
/// time does not parse, when its lifespan is under [`MIN_REMAINING`], or when less than half its
/// lifespan, or less than [`MIN_REMAINING`], is ahead of it on arrival: either it is already old,
/// or this clock disagrees with Kratos's enough that a fresh flow would look stale too, and
/// replacing it would only repeat. A clock ahead by less than that renews early by its error,
/// while the held flow is still alive: one request each lifespan less the error, never more often
/// than each half lifespan.
pub fn refresh_deadline(
  issued_at: &str,
  expires_at: &str,
  arrived: OffsetDateTime,
) -> Option<OffsetDateTime> {
  let issued = OffsetDateTime::parse(issued_at, &Rfc3339).ok()?;
  let expires = OffsetDateTime::parse(expires_at, &Rfc3339).ok()?;
  let life = expires - issued;
  let remaining = expires - arrived;
  if life < MIN_REMAINING || remaining < life / 2_i32 || remaining < MIN_REMAINING {
    return None;
  }
  Some(expires.min(arrived + life))
}

/// Whether a flow armed with `deadline` is due for replacement at `now`.
pub fn is_due(deadline: Option<OffsetDateTime>, now: OffsetDateTime) -> bool {
  deadline.is_some_and(|deadline| now >= deadline)
}

/// How long the timer sleeps before its next check, in milliseconds.
///
/// It aims a second past the deadline, so the wake lands after it rather than just short, and
/// never sleeps longer than [`MAX_TICK_MS`]. A deadline passed less than a second ago is one the
/// last check missed by a hair, often a capped sleep that ended just short, so it is aimed at
/// too. An older one was found due while the page was hidden or after a failed refresh, and is
/// left to a return to the front.
fn next_wake_ms(deadline: Option<OffsetDateTime>, now: OffsetDateTime) -> i32 {
  match deadline.map(|due| (due - now).whole_milliseconds()) {
    Some(left) if left > -1_000 => (left + 1_000).min(i128::from(MAX_TICK_MS)) as i32,
    _ => MAX_TICK_MS as i32,
  }
}

/// The parts of a flow the rule reads: its id and Kratos's two timestamps.
#[derive(Clone, PartialEq)]
pub struct FlowTimes {
  pub id: String,
  pub issued_at: String,
  pub expires_at: String,
}

/// Replaces the flow a page shows once [`refresh_deadline`] says it has lapsed.
///
/// `shown` is the flow on screen, or `None` when there is nothing to keep fresh. `refresh` makes
/// the one request for a new flow, puts it on screen in place of the old and answers its id, or
/// `None` when that failed and the old form stays.
///
/// Checks run from a timer slept toward the deadline, whenever the page comes back to the front,
/// and on a press or a key in the page, because a background or suspended tab runs its timers
/// late or not at all, and a laptop that wakes with the page already in front may send no event
/// until the person touches it. A check reads the clock only; a hidden page never refreshes. A
/// failed refresh is retried only by the next return to the front, never by the timer or by
/// typing, so a Kratos outage cannot turn this into polling. The timer renews once with nobody at
/// the page; after that the next renewal waits for a return to the front or a touch, so a tab
/// left idle in front sends one request, not one each lifespan for as long as it stays open.
///
/// One mounted user at a time: the page's listeners are held in one global, so a second user
/// mounted beside the first would remove the first one's listeners.
pub fn use_flow_refresh<F, Fut>(shown: Option<FlowTimes>, refresh: F)
where
  F: Fn() -> Fut + Copy + 'static,
  Fut: Future<Output = Option<String>> + 'static,
{
  let mut deadline = use_signal(|| None::<OffsetDateTime>);
  let mut busy = use_signal(|| false);
  let mut failed = use_signal(|| false);
  let mut unattended = use_signal(|| false);

  use_effect(use_reactive!(|shown| {
    let now = OffsetDateTime::now_utc();
    deadline.set(shown.and_then(|f| refresh_deadline(&f.issued_at, &f.expires_at, now)));
    failed.set(false);
  }));

  let mut check = move |wake: Wake| {
    if wake != Wake::Timer {
      unattended.set(false);
    }
    let waits_for_someone = wake == Wake::Timer && *unattended.peek();
    let retry_barred = *failed.peek() && wake != Wake::Front;
    if *busy.peek() || retry_barred || waits_for_someone || is_page_hidden() {
      return;
    }
    if !is_due(*deadline.peek(), OffsetDateTime::now_utc()) {
      return;
    }
    busy.set(true);
    spawn(async move {
      match refresh().await {
        Some(id) => {
          // Disarmed until the new flow is on screen and arms itself.
          deadline.set(None);
          unattended.set(wake == Wake::Timer);
          show_flow_id(id);
        }
        None => failed.set(true),
      }
      busy.set(false);
    });
  };

  use_future(move || async move {
    loop {
      // Read before the await: a read held across the sleep would block every write.
      let wait = next_wake_ms(*deadline.peek(), OffsetDateTime::now_utc());
      sleep_ms(wait).await;
      check(Wake::Timer);
    }
  });

  use_future(move || async move {
    let mut front = document::eval(FRONT_WATCH_JS);
    while let Ok(kind) = front.recv::<String>().await {
      let wake = if kind == "front" {
        Wake::Front
      } else {
        Wake::Touch
      };
      check(wake);
    }
  });
  use_drop(|| {
    document::eval(FRONT_UNWATCH_JS);
  });
}

/// What prompted a check of the deadline.
#[derive(Clone, Copy, PartialEq)]
enum Wake {
  /// The timer's own sleep ended.
  Timer,
  /// The page came back to the front.
  Front,
  /// A press or a key in the page: someone is there, whatever events the browser sent.
  Touch,
}

/// Puts the new flow's id in the address bar without a reload, so a later reload fetches the
/// live flow rather than the dead one. The router is left alone: it re-reads the address only on
/// history navigation, and the flow pages read `?flow=` from the address bar anyway.
fn show_flow_id(id: String) {
  let swap = document::eval(
    r#"
const id = await dioxus.recv();
const url = new URL(location.href);
url.searchParams.set("flow", id);
history.replaceState(history.state, "", url);
"#,
  );
  let _ = swap.send(id);
}

/// Reports each return to the front ("front": a tab shown again, the window focused, or the page
/// restored from the back-forward cache) and each press or key in the page ("touch"). Both come
/// in bursts, so one report of each kind a second is enough.
const FRONT_WATCH_JS: &str = r#"
if (window.pidgeiotFlowUnwatch) { window.pidgeiotFlowUnwatch(); }
const last = { front: 0, touch: 0 };
const report = (kind) => {
  if (document.visibilityState !== "visible") { return; }
  const now = performance.now();
  if (now - last[kind] < 1000) { return; }
  last[kind] = now;
  dioxus.send(kind);
};
const front = () => report("front");
const touch = () => report("touch");
document.addEventListener("visibilitychange", front);
window.addEventListener("focus", front);
window.addEventListener("pageshow", front);
document.addEventListener("pointerdown", touch, true);
document.addEventListener("keydown", touch, true);
window.pidgeiotFlowUnwatch = () => {
  document.removeEventListener("visibilitychange", front);
  window.removeEventListener("focus", front);
  window.removeEventListener("pageshow", front);
  document.removeEventListener("pointerdown", touch, true);
  document.removeEventListener("keydown", touch, true);
  window.pidgeiotFlowUnwatch = undefined;
};
"#;

/// Removes the listeners [`FRONT_WATCH_JS`] added.
const FRONT_UNWATCH_JS: &str = "if (window.pidgeiotFlowUnwatch) { window.pidgeiotFlowUnwatch(); }";

#[cfg(test)]
mod tests {
  use super::*;
  use time::macros::datetime;

  const ISSUED: &str = "2026-12-08T12:00:00Z";
  const EXPIRES: &str = "2026-12-08T13:00:00Z";
  const T0: OffsetDateTime = datetime!(2026-12-08 12:00:00 UTC);

  #[test]
  fn a_fresh_flow_is_replaced_when_it_expires_and_not_before() {
    let deadline = refresh_deadline(ISSUED, EXPIRES, T0);
    assert_eq!(deadline, Some(datetime!(2026-12-08 13:00:00 UTC)));
    assert!(!is_due(deadline, datetime!(2026-12-08 12:59:59 UTC)));
    assert!(is_due(deadline, datetime!(2026-12-08 13:00:00 UTC)));
    // The person who comes back a day later.
    assert!(is_due(deadline, datetime!(2026-12-09 09:00:00 UTC)));
  }

  #[test]
  fn a_time_that_does_not_parse_arms_nothing() {
    assert_eq!(refresh_deadline("", EXPIRES, T0), None);
    assert_eq!(refresh_deadline(ISSUED, "tomorrow", T0), None);
    assert_eq!(refresh_deadline(ISSUED, "2026-12-08 13:00:00", T0), None);
    assert!(!is_due(None, datetime!(2030-01-01 00:00:00 UTC)));
  }

  #[test]
  fn a_flow_already_past_its_expiry_on_arrival_arms_nothing() {
    assert_eq!(
      refresh_deadline(ISSUED, EXPIRES, datetime!(2026-12-08 13:20:00 UTC)),
      None
    );
    // Nor one with no life left to speak of, or a negative lifespan.
    assert_eq!(
      refresh_deadline(ISSUED, EXPIRES, datetime!(2026-12-08 12:59:30 UTC)),
      None
    );
    assert_eq!(refresh_deadline(EXPIRES, ISSUED, T0), None);
  }

  #[test]
  fn an_old_flow_fetched_by_id_is_armed_only_while_most_of_its_life_is_ahead() {
    // Kratos's redirect back after a wrong password: a few minutes old.
    let back = datetime!(2026-12-08 12:05:00 UTC);
    assert_eq!(
      refresh_deadline(ISSUED, EXPIRES, back),
      Some(datetime!(2026-12-08 13:00:00 UTC))
    );
    // More than half spent: left to Kratos.
    assert_eq!(
      refresh_deadline(ISSUED, EXPIRES, datetime!(2026-12-08 12:31:00 UTC)),
      None
    );
  }

  #[test]
  fn a_clock_behind_kratos_still_replaces_the_flow_when_it_really_expires() {
    // Ten minutes slow: by this clock the flow arrives at 11:50 and expires_at reads 13:00, but
    // its hour of life runs out at 12:50 local, which is 13:00 for Kratos.
    let arrived = datetime!(2026-12-08 11:50:00 UTC);
    assert_eq!(
      refresh_deadline(ISSUED, EXPIRES, arrived),
      Some(datetime!(2026-12-08 12:50:00 UTC))
    );
  }

  #[test]
  fn a_lifespan_under_a_minute_or_not_positive_arms_nothing_on_a_slow_clock() {
    // A slow clock leaves plenty of time ahead; the lifespan alone is too short.
    let thirty = "2026-12-08T12:00:30Z";
    assert_eq!(
      refresh_deadline(ISSUED, thirty, datetime!(2026-12-08 11:59:00 UTC)),
      None
    );
    assert_eq!(
      refresh_deadline(ISSUED, ISSUED, datetime!(2026-12-08 11:58:00 UTC)),
      None
    );
    let hour_before = "2026-12-08T11:00:00Z";
    assert_eq!(
      refresh_deadline(ISSUED, hour_before, datetime!(2026-12-08 10:00:00 UTC)),
      None
    );
  }

  #[test]
  fn a_clock_ahead_of_kratos_by_more_than_half_a_lifespan_arms_nothing() {
    let arrived = datetime!(2026-12-08 12:31:00 UTC);
    assert_eq!(refresh_deadline(ISSUED, EXPIRES, arrived), None);
  }

  #[test]
  fn the_timer_wakes_a_second_past_the_deadline_and_never_sleeps_over_the_cap() {
    let due = Some(datetime!(2026-12-08 13:00:00 UTC));
    assert_eq!(next_wake_ms(None, T0), 60_000);
    assert_eq!(next_wake_ms(due, T0), 60_000);
    assert_eq!(
      next_wake_ms(due, datetime!(2026-12-08 12:59:30 UTC)),
      31_000
    );
    // Found due while hidden: a return to the front acts on it, not a fast timer.
    assert_eq!(
      next_wake_ms(due, datetime!(2026-12-08 13:00:05 UTC)),
      60_000
    );
  }

  #[test]
  fn a_capped_sleep_that_ends_just_short_of_the_deadline_wakes_again_within_a_second() {
    // The flow arrived 0.3 ms after the timer started, so its capped sleeps land 0.3 ms early.
    let due = datetime!(2026-12-08 12:02:00.0003 UTC);
    let first = next_wake_ms(Some(due), datetime!(2026-12-08 12:01:00 UTC));
    assert_eq!(first, 60_000);
    let woke = datetime!(2026-12-08 12:01:00 UTC) + Duration::milliseconds(first.into());
    assert!(!is_due(Some(due), woke));
    assert_eq!(next_wake_ms(Some(due), woke), 1_000);
    // Or the clock passed the deadline between that check and this sum.
    let later = due + Duration::microseconds(400);
    assert_eq!(next_wake_ms(Some(due), later), 1_000);
    assert_eq!(
      next_wake_ms(Some(due), due + Duration::milliseconds(500)),
      500
    );
  }

  /// Replays a page left open for two days on a clock `skew` ahead of or behind Kratos, with a
  /// fresh flow fetched at each deadline, and counts the replacements. However wrong the clock,
  /// they never come closer together than half a lifespan and `MIN_REMAINING`, and a clock far
  /// enough ahead, or a lifespan under `MIN_REMAINING`, stops them altogether.
  #[test]
  fn no_clock_makes_replacements_repeat_faster_than_half_a_lifespan() {
    for life_secs in [-3600, 0, 30, 60, 120, 600, 3600] {
      let life = Duration::seconds(life_secs);
      let floor = (life / 2_i32).max(MIN_REMAINING);
      for skew_secs in [
        -7200, -600, -30, 0, 1, 29, 59, 299, 300, 1799, 1800, 1801, 3599, 3600,
      ] {
        let skew = Duration::seconds(skew_secs);
        let end = T0 + Duration::days(2);
        let mut kratos_now = T0;
        let mut last: Option<OffsetDateTime> = None;
        let mut count = 0_i64;
        while kratos_now < end {
          let issued = kratos_now;
          let expires = issued + life;
          let arrived = kratos_now + skew;
          let Some(deadline) = refresh_deadline(
            &issued.format(&Rfc3339).unwrap(),
            &expires.format(&Rfc3339).unwrap(),
            arrived,
          ) else {
            break;
          };
          assert!(
            deadline - arrived >= floor,
            "life {life_secs} skew {skew_secs}"
          );
          if let Some(last) = last {
            assert!(
              deadline - last >= floor,
              "life {life_secs} skew {skew_secs}"
            );
          }
          last = Some(deadline);
          count += 1;
          // The refresh fires at the local deadline, which is this moment on Kratos's clock.
          kratos_now = deadline - skew;
        }
        let most = Duration::days(2).whole_seconds() / floor.whole_seconds() + 1;
        assert!(
          count <= most,
          "life {life_secs} skew {skew_secs}: {count} > {most}"
        );
        if life < MIN_REMAINING || skew > life / 2_i32 || life - skew < MIN_REMAINING {
          assert_eq!(count, 0, "life {life_secs} skew {skew_secs}");
        }
      }
    }
  }
}
