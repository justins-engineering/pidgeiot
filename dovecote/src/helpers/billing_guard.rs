//! One live subscription per organization. A checkout and an organization delete each take the
//! org's billing lock, expire every open Checkout session of the org's Stripe customer, and ask
//! Stripe what the customer holds before they act. So presses in two tabs, by two managers, or
//! while the webhook is late cannot leave two subscriptions, and an org is never deleted out
//! from under a live one. Stripe is asked rather than the org row because the row waits on the
//! webhook, which is exactly the gap a second press falls into.

use capsules::SubscriptionStatus;
use tokio_postgres::Transaction;
use tokio_postgres::error::SqlState;
use tokio_postgres::types::Type;
use uuid::Uuid;
use worker::{Env, Error, Result, console_error};

use crate::helpers::orgs::{ORG_OWNS_FLOCKS, delete_organization, organization_owns_flocks};
use crate::helpers::stripe_api::{
  StripeError, expire_checkout_session, list_open_checkout_sessions, list_subscription_statuses,
};

/// A refusal as `(status, message)`. Nothing was charged and no session was made.
pub type Refusal = (u16, &'static str);

/// Another checkout or delete of the org held its lock past the two-second lock timeout.
pub const BILLING_BUSY: Refusal = (
  503,
  "Service Unavailable: a checkout for this organization is starting. Try again in a moment.",
);

/// Stripe could not be asked, or a session stayed open after it was expired. Failing closed:
/// going on could make a second subscription, and an unreachable Stripe would fail the create
/// anyway.
pub const BILLING_UNAVAILABLE: Refusal = (
  502,
  "Bad Gateway: billing provider unavailable. Nothing was charged. Try again in a moment.",
);

/// Stripe holds a live subscription and the org row shows it.
pub const ALREADY_SUBSCRIBED: Refusal = (
  409,
  "Conflict: this organization already has a subscription. Change its plan on the \
   organization's page; cancel it or update its card with Manage billing there.",
);

/// Stripe holds a live subscription the org row does not show yet: the webhook is late or lost.
pub const PAID_NOT_SHOWN: Refusal = (
  409,
  "Conflict: your payment went through but your plan has not updated. Do not pay again. Write \
   to support@pidgeiot.com and we will fix it today.",
);

/// Stripe holds a subscription that is neither live nor ended: incomplete, unpaid or paused.
pub const NOT_SETTLED: Refusal = (
  409,
  "Conflict: this organization has a subscription that is not settled. A payment may still be \
   settling. Check Manage billing, or write to support@pidgeiot.com.",
);

/// Checkout could not save the customer it made a moment ago on the org, or could not take the
/// org's billing lock. A session now would bill a customer the next press cannot see, or skip
/// the guard, so none is made.
pub const CHECKOUT_NOT_STARTED: Refusal = (
  500,
  "Internal Server Error: billing could not start. Nothing was charged. Try again in a moment.",
);

/// The org row is gone, deleted while the request waited for its lock.
pub const ORG_GONE: Refusal = (404, "Not Found: no such organization");

/// A delete of an org whose Stripe customer holds a subscription that has not ended.
pub const DELETE_WHILE_SUBSCRIBED: Refusal = (
  409,
  "Conflict: this organization has a subscription. Cancel it with Manage billing, and delete \
   the organization once it has ended.",
);

/// A delete that could not ask Stripe whether the org holds a subscription.
pub const DELETE_UNAVAILABLE: Refusal = (
  502,
  "Bad Gateway: billing provider unavailable. Nothing was deleted. Try again in a moment.",
);

/// The class half of the org billing lock's two-int `pg_advisory_xact_lock` key. Postgres keeps
/// two-int keys apart from one-bigint keys, so these never meet the firmware catalog's locks.
const ORG_BILLING_LOCK_CLASS: i32 = 1;

/// The org half of the lock key: the uuid's first four bytes. Two orgs that share them only
/// take turns.
pub fn org_lock_key(org_id: &Uuid) -> i32 {
  let b = org_id.as_bytes();
  i32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

/// What the org row says once its billing lock is held.
#[derive(Debug, PartialEq)]
pub enum OrgCustomer {
  /// The lock wait ran past the transaction's lock timeout.
  Busy,
  /// The org row is gone.
  Gone,
  /// No Stripe customer: nothing in Stripe can belong to the org.
  NoCustomer,
  Customer(String),
}

/// How long the lock's transaction may sit idle while it waits on Stripe. The Stripe calls have
/// no timeout of their own, so a Worker stopped mid-guard could otherwise hold the org's lock,
/// and its pooled connection, until something else closes it. A normal press is idle for a few
/// seconds.
const IDLE_LIMIT_SQL: &str = "SET LOCAL idle_in_transaction_session_timeout = '30s'";

/// Takes the org's billing lock inside `tx`, held to its end, then reads its customer id. The
/// read is a statement of its own so its snapshot starts after the lock is granted, and it
/// carries `now()` to stay out of Hyperdrive's query cache. `tx` comes from
/// `rule_store::begin`, whose lock timeout bounds the wait; [`IDLE_LIMIT_SQL`] bounds the hold.
pub async fn lock_org_billing(tx: &Transaction<'_>, org_id: &Uuid) -> Result<OrgCustomer> {
  if let Err(e) = tx.batch_execute(IDLE_LIMIT_SQL).await {
    console_error!("Org billing idle limit error: {e}");
    return Err(Error::RustError("Internal Server Error".into()));
  }
  match tx
    .query_typed(
      "SELECT pg_advisory_xact_lock($1, $2);",
      &[
        (&ORG_BILLING_LOCK_CLASS, Type::INT4),
        (&org_lock_key(org_id), Type::INT4),
      ],
    )
    .await
  {
    Ok(_) => {}
    Err(e) if e.code() == Some(&SqlState::LOCK_NOT_AVAILABLE) => return Ok(OrgCustomer::Busy),
    Err(e) => {
      console_error!("Org billing lock error: {e}");
      return Err(Error::RustError("Internal Server Error".into()));
    }
  }
  let rows = tx
    .query_typed(
      "SELECT stripe_customer_id, now() AS read_at FROM organizations WHERE id = $1;",
      &[(org_id, Type::UUID)],
    )
    .await
    .map_err(|e| {
      console_error!("Org billing customer read error: {e}");
      Error::RustError("Internal Server Error".into())
    })?;
  Ok(match rows.first() {
    None => OrgCustomer::Gone,
    Some(row) => match row.get::<_, Option<String>>("stripe_customer_id") {
      Some(customer_id) => OrgCustomer::Customer(customer_id),
      None => OrgCustomer::NoCustomer,
    },
  })
}

/// Whether `tx` still holds the org's billing lock. The idle limit ends the whole session, lock
/// and all, so a statement that fails here means another press may have run meanwhile. `now()`
/// keeps it out of Hyperdrive's query cache.
pub async fn lock_still_held(tx: &Transaction<'_>) -> bool {
  tx.query_typed("SELECT now() AS held_at;", &[])
    .await
    .is_ok()
}

/// The Stripe calls the guard makes for one customer, apart from how they travel, so their
/// order is testable on the host.
pub(crate) trait CustomerStripe {
  /// Ids of the customer's open Checkout sessions; `None` when the read failed or ran past one
  /// page.
  async fn open_sessions(&self) -> Option<Vec<String>>;
  /// Expires one open session. A failure is judged by the read that follows.
  async fn expire(&self, session_id: &str);
  /// The status of every subscription the customer has, ended ones included; `None` as above.
  async fn subscriptions(&self) -> Option<Vec<SubscriptionStatus>>;
}

/// [`CustomerStripe`] against Stripe itself.
pub(crate) struct LiveCustomer<'a> {
  pub env: &'a Env,
  pub customer_id: &'a str,
  /// For an org delete, which reads the open sessions through [`open_for_delete`].
  pub deleting: bool,
}

/// Stripe refuses to list the Checkout sessions of a customer deleted in Stripe
/// (`resource_missing`), but still lists its subscriptions. A deleted customer has no open
/// session, so for an org delete that answer is an empty list and the subscriptions decide;
/// otherwise the org could never be deleted. A checkout keeps refusing: it cannot bill that
/// customer anyway.
pub(crate) fn open_for_delete(
  read: std::result::Result<Vec<String>, StripeError>,
) -> std::result::Result<Vec<String>, StripeError> {
  match read {
    Err(e) if e.code.as_deref() == Some("resource_missing") => Ok(Vec::new()),
    read => read,
  }
}

impl CustomerStripe for LiveCustomer<'_> {
  async fn open_sessions(&self) -> Option<Vec<String>> {
    let read = list_open_checkout_sessions(self.env, self.customer_id).await;
    let read = if self.deleting {
      open_for_delete(read)
    } else {
      read
    };
    read
      .map_err(|e| console_error!("Billing guard: open session list failed: {e}"))
      .ok()
  }

  async fn expire(&self, session_id: &str) {
    if let Err(e) = expire_checkout_session(self.env, session_id).await {
      console_error!("Billing guard: session expire failed: {e}");
    }
  }

  async fn subscriptions(&self) -> Option<Vec<SubscriptionStatus>> {
    list_subscription_statuses(self.env, self.customer_id)
      .await
      .map_err(|e| console_error!("Billing guard: subscription list failed: {e}"))
      .ok()
  }
}

/// What Stripe holds for a customer once its open sessions were expired. `None` is a read that
/// failed.
#[derive(Debug, PartialEq)]
pub struct StripeHolding {
  pub open_after_expire: Option<usize>,
  pub subscriptions: Option<Vec<SubscriptionStatus>>,
}

/// Expires every open session, then reads the open sessions again and the subscriptions.
/// Expiring first is what stops a session handed out earlier from completing after the read
/// says the customer holds nothing; one that completed before its expire shows up in the
/// subscriptions instead.
pub(crate) async fn expire_and_read(stripe: &impl CustomerStripe) -> StripeHolding {
  let Some(open) = stripe.open_sessions().await else {
    return StripeHolding {
      open_after_expire: None,
      subscriptions: None,
    };
  };
  for session_id in &open {
    stripe.expire(session_id).await;
  }
  let open_after_expire = stripe.open_sessions().await.map(|left| left.len());
  if open_after_expire != Some(0) {
    return StripeHolding {
      open_after_expire,
      subscriptions: None,
    };
  }
  StripeHolding {
    open_after_expire,
    subscriptions: stripe.subscriptions().await,
  }
}

#[derive(Debug, PartialEq)]
enum Standing {
  /// A read failed, or a session is still open.
  Unknown,
  /// A subscription that serves its tier: trialing, active or past due.
  Live,
  /// A subscription that is neither live nor ended.
  Unsettled,
  /// Nothing, or only ended subscriptions.
  Clear,
}

fn standing(held: &StripeHolding) -> Standing {
  let (Some(0), Some(subscriptions)) = (held.open_after_expire, held.subscriptions.as_deref())
  else {
    return Standing::Unknown;
  };
  let ended = |s: &&SubscriptionStatus| {
    matches!(
      s,
      SubscriptionStatus::Canceled | SubscriptionStatus::IncompleteExpired
    )
  };
  if subscriptions.iter().any(|s| s.is_entitled()) {
    Standing::Live
  } else if subscriptions.iter().any(|s| !ended(&s)) {
    Standing::Unsettled
  } else {
    Standing::Clear
  }
}

/// Whether a checkout may make a session. Stripe decides; the org row's `row` status only words
/// the refusal, since a row can be behind (a late webhook) or stale (a lost one).
pub fn checkout_decision(
  row: SubscriptionStatus,
  held: &StripeHolding,
) -> std::result::Result<(), Refusal> {
  match standing(held) {
    Standing::Unknown => Err(BILLING_UNAVAILABLE),
    Standing::Live if row.is_entitled() => Err(ALREADY_SUBSCRIBED),
    Standing::Live => Err(PAID_NOT_SHOWN),
    Standing::Unsettled => Err(NOT_SETTLED),
    Standing::Clear => Ok(()),
  }
}

/// Whether an org with a Stripe customer may be deleted: only once nothing in Stripe is live or
/// unsettled, since a subscription left behind would bill an org that no longer exists.
pub fn org_delete_decision(held: &StripeHolding) -> std::result::Result<(), Refusal> {
  match standing(held) {
    Standing::Unknown => Err(DELETE_UNAVAILABLE),
    Standing::Live | Standing::Unsettled => Err(DELETE_WHILE_SUBSCRIBED),
    Standing::Clear => Ok(()),
  }
}

/// The checkout's steps under the org's billing lock: expire and read, decide, and only then
/// `create` the session, which answers its URL or `None` when Stripe refused it. The URL is
/// handed out only if `lock_held` says the lock lasted through the create: a session made after
/// the lock was lost may sit beside another press's, and one nobody has the URL of cannot be
/// paid; the next press expires it.
pub(crate) async fn checkout_under_lock(
  row: SubscriptionStatus,
  stripe: &impl CustomerStripe,
  create: impl AsyncFnOnce() -> Option<String>,
  lock_held: impl AsyncFnOnce() -> bool,
) -> std::result::Result<String, Refusal> {
  let held = expire_and_read(stripe).await;
  checkout_decision(row, &held)?;
  let url = create().await.ok_or(BILLING_UNAVAILABLE)?;
  if !lock_held().await {
    return Err(CHECKOUT_NOT_STARTED);
  }
  Ok(url)
}

/// The customer id a checkout goes on with after creating one, from the keep-the-first attach
/// (`attach_stripe_customer`): the id that won, or [`CHECKOUT_NOT_STARTED`] when the write failed
/// or found no row.
pub fn attached_customer(attach: Result<Option<String>>) -> std::result::Result<String, Refusal> {
  match attach {
    Ok(Some(winner)) => Ok(winner),
    Ok(None) => Err(ORG_GONE),
    Err(_) => Err(CHECKOUT_NOT_STARTED),
  }
}

/// An org delete inside `tx` (from `rule_store::begin`): under the org's billing lock, refused
/// while it owns flocks, and for an org with a Stripe customer, refused unless Stripe holds
/// nothing live once its open sessions are expired. The lock is what keeps a checkout from
/// starting between that read and the delete. `Ok(Ok(()))` deleted the row; commit it.
pub async fn delete_org_guarded(
  tx: &Transaction<'_>,
  env: &Env,
  org_id: &Uuid,
) -> Result<std::result::Result<(), Refusal>> {
  let customer = match lock_org_billing(tx, org_id).await? {
    OrgCustomer::Busy => return Ok(Err(BILLING_BUSY)),
    OrgCustomer::Gone => return Ok(Err(ORG_GONE)),
    OrgCustomer::NoCustomer => None,
    OrgCustomer::Customer(customer_id) => Some(customer_id),
  };
  // Flocks first: a refusal for them must not expire a checkout another manager has open.
  if organization_owns_flocks(tx, org_id).await? {
    return Ok(Err(ORG_OWNS_FLOCKS));
  }
  if let Some(customer_id) = customer.as_deref() {
    let stripe = LiveCustomer {
      env,
      customer_id,
      deleting: true,
    };
    let held = expire_and_read(&stripe).await;
    if let Err(refused) = org_delete_decision(&held) {
      return Ok(Err(refused));
    }
  }
  delete_organization(tx, org_id).await?;
  Ok(Ok(()))
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
  use super::*;
  use crate::helpers::rule_store::pg::run;
  use SubscriptionStatus::{Active, Canceled, Incomplete, IncompleteExpired, PastDue, Paused};
  use SubscriptionStatus::{None as NoSubscription, Trialing, Unpaid};
  use std::cell::RefCell;

  fn held(open: Option<usize>, subscriptions: Option<&[SubscriptionStatus]>) -> StripeHolding {
    StripeHolding {
      open_after_expire: open,
      subscriptions: subscriptions.map(<[_]>::to_vec),
    }
  }

  /// A Stripe customer held in memory: sessions with whether each is still open, and
  /// subscriptions. `stuck` sessions refuse to expire; `fail_lists` fails every read.
  #[derive(Default)]
  struct FakeStripe {
    sessions: RefCell<Vec<(String, bool)>>,
    subscriptions: RefCell<Vec<SubscriptionStatus>>,
    stuck: Vec<String>,
    fail_lists: bool,
    calls: RefCell<Vec<String>>,
  }

  impl FakeStripe {
    fn open(&self) -> Vec<String> {
      let sessions = self.sessions.borrow();
      sessions
        .iter()
        .filter(|(_, open)| *open)
        .map(|(id, _)| id.clone())
        .collect()
    }

    /// What `create` does at Stripe: one more open session.
    fn create(&self) -> Option<String> {
      self.calls.borrow_mut().push("create".into());
      let id = format!("cs_{}", self.sessions.borrow().len() + 1);
      self.sessions.borrow_mut().push((id.clone(), true));
      Some(id)
    }

    /// A buyer paying an open session: it completes and its subscription goes live.
    fn pay(&self, id: &str) -> bool {
      let mut sessions = self.sessions.borrow_mut();
      let Some(session) = sessions.iter_mut().find(|(s, open)| s == id && *open) else {
        return false;
      };
      session.1 = false;
      self.subscriptions.borrow_mut().push(Active);
      true
    }
  }

  impl CustomerStripe for FakeStripe {
    async fn open_sessions(&self) -> Option<Vec<String>> {
      self.calls.borrow_mut().push("list_open".into());
      (!self.fail_lists).then(|| self.open())
    }

    async fn expire(&self, session_id: &str) {
      self.calls.borrow_mut().push("expire".into());
      if self.stuck.iter().any(|s| s == session_id) {
        return;
      }
      for (id, open) in self.sessions.borrow_mut().iter_mut() {
        if id == session_id {
          *open = false;
        }
      }
    }

    async fn subscriptions(&self) -> Option<Vec<SubscriptionStatus>> {
      self.calls.borrow_mut().push("list_subscriptions".into());
      (!self.fail_lists).then(|| self.subscriptions.borrow().clone())
    }
  }

  async fn press(
    stripe: &FakeStripe,
    row: SubscriptionStatus,
  ) -> std::result::Result<String, Refusal> {
    checkout_under_lock(row, stripe, async || stripe.create(), async || true).await
  }

  /// The idle limit ended the lock's database session while the Checkout session was being
  /// made: no URL is handed out, and the next press expires the one made.
  #[test]
  fn a_lock_lost_during_the_create_hands_out_no_url() {
    run(async {
      let stripe = FakeStripe::default();
      let lost = checkout_under_lock(
        NoSubscription,
        &stripe,
        async || stripe.create(),
        async || false,
      )
      .await;
      assert_eq!(lost, Err(CHECKOUT_NOT_STARTED));
      let url = press(&stripe, NoSubscription).await.expect("next press");
      assert_eq!(stripe.open(), vec![url], "the orphan was expired");
    });
  }

  // The org row shows the plan and Stripe holds it.
  #[test]
  fn refuses_entitled_row() {
    for row in [Active, Trialing, PastDue] {
      assert_eq!(
        checkout_decision(row, &held(Some(0), Some(&[Active]))),
        Err(ALREADY_SUBSCRIBED)
      );
    }
  }

  // A row left entitled by a lost deletion event does not lock the buyer out: Stripe holds
  // nothing live, so they may subscribe again.
  #[test]
  fn entitled_row_with_nothing_live_in_stripe_may_subscribe() {
    assert_eq!(
      checkout_decision(Active, &held(Some(0), Some(&[Canceled]))),
      Ok(())
    );
  }

  // Stripe holds it, the row is behind.
  #[test]
  fn refuses_live_stripe_subscription() {
    for live in [Active, Trialing, PastDue] {
      for row in [NoSubscription, Canceled, Incomplete, IncompleteExpired] {
        assert_eq!(
          checkout_decision(row, &held(Some(0), Some(&[Canceled, live]))),
          Err(PAID_NOT_SHOWN),
          "{live:?} with row {row:?}"
        );
      }
    }
  }

  // A subscription that is neither live nor ended.
  #[test]
  fn refuses_unpaid_incomplete_paused() {
    for unsettled in [Unpaid, Incomplete, Paused] {
      assert_eq!(
        checkout_decision(NoSubscription, &held(Some(0), Some(&[unsettled]))),
        Err(NOT_SETTLED),
        "{unsettled:?}"
      );
    }
  }

  // A session still open after its expire.
  #[test]
  fn fails_closed_when_session_stays_open() {
    assert_eq!(
      checkout_decision(NoSubscription, &held(Some(1), Some(&[]))),
      Err(BILLING_UNAVAILABLE)
    );
    run(async {
      let stripe = FakeStripe {
        sessions: RefCell::new(vec![("cs_1".into(), true)]),
        stuck: vec!["cs_1".into()],
        ..Default::default()
      };
      assert_eq!(
        press(&stripe, NoSubscription).await,
        Err(BILLING_UNAVAILABLE)
      );
      assert_eq!(stripe.open(), vec!["cs_1".to_string()], "no second session");
    });
  }

  // Any read failing.
  #[test]
  fn fails_closed_on_list_error() {
    assert_eq!(
      checkout_decision(NoSubscription, &held(None, None)),
      Err(BILLING_UNAVAILABLE)
    );
    assert_eq!(
      checkout_decision(NoSubscription, &held(Some(0), None)),
      Err(BILLING_UNAVAILABLE)
    );
    run(async {
      let stripe = FakeStripe {
        fail_lists: true,
        ..Default::default()
      };
      assert_eq!(
        press(&stripe, NoSubscription).await,
        Err(BILLING_UNAVAILABLE)
      );
      assert!(!stripe.calls.borrow().iter().any(|c| c == "create"));
    });
  }

  // An abandoned session, another tab's or another manager's, is expired first.
  #[test]
  fn creates_after_expiring() {
    run(async {
      let stripe = FakeStripe {
        sessions: RefCell::new(vec![("cs_1".into(), true), ("cs_2".into(), true)]),
        ..Default::default()
      };
      assert_eq!(press(&stripe, NoSubscription).await, Ok("cs_3".to_string()));
      assert_eq!(stripe.open(), vec!["cs_3".to_string()]);
      assert_eq!(
        *stripe.calls.borrow(),
        [
          "list_open",
          "expire",
          "expire",
          "list_open",
          "list_subscriptions",
          "create"
        ]
      );
    });
  }

  // A session completed before its expire landed; its subscription answers.
  #[test]
  fn completed_session_reads_as_paid() {
    run(async {
      let stripe = FakeStripe {
        sessions: RefCell::new(vec![("cs_1".into(), true)]),
        ..Default::default()
      };
      assert!(stripe.pay("cs_1"));
      assert_eq!(press(&stripe, NoSubscription).await, Err(PAID_NOT_SHOWN));
      assert_eq!(stripe.open(), Vec::<String>::new());
    });
  }

  // Only ended subscriptions: the org may subscribe again.
  #[test]
  fn allows_after_cancel() {
    for ended in [
      [Canceled].as_slice(),
      &[IncompleteExpired],
      &[Canceled, IncompleteExpired],
    ] {
      assert_eq!(
        checkout_decision(Canceled, &held(Some(0), Some(ended))),
        Ok(())
      );
    }
  }

  // Nothing in Stripe yet.
  #[test]
  fn allows_first_purchase() {
    assert_eq!(
      checkout_decision(NoSubscription, &held(Some(0), Some(&[]))),
      Ok(())
    );
  }

  /// Two presses one after the other leave one open session, and paying the first one's page
  /// fails because it was expired; whichever page is paid, one subscription results.
  #[test]
  fn two_presses_in_a_row_leave_one_open_session() {
    run(async {
      let stripe = FakeStripe::default();
      let first = press(&stripe, NoSubscription).await.expect("first session");
      let second = press(&stripe, NoSubscription)
        .await
        .expect("second session");
      assert_ne!(first, second);
      assert_eq!(stripe.open(), vec![second.clone()]);
      assert!(!stripe.pay(&first), "the first page was expired");
      assert!(stripe.pay(&second));
      // A third press after paying, the webhook not yet in: refused, nothing made.
      assert_eq!(press(&stripe, NoSubscription).await, Err(PAID_NOT_SHOWN));
      assert_eq!(*stripe.subscriptions.borrow(), vec![Active]);
      assert_eq!(stripe.sessions.borrow().len(), 2);
    });
  }

  // A customer made but not saved on the org.
  #[test]
  fn attach_failure_refuses() {
    assert_eq!(
      attached_customer(Ok(Some("cus_1".into()))),
      Ok("cus_1".to_string())
    );
    assert_eq!(
      attached_customer(Err(Error::RustError("down".into()))),
      Err(CHECKOUT_NOT_STARTED)
    );
    assert_eq!(attached_customer(Ok(None)), Err(ORG_GONE));
  }

  #[test]
  fn a_delete_waits_for_every_subscription_to_end() {
    assert_eq!(org_delete_decision(&held(Some(0), Some(&[]))), Ok(()));
    assert_eq!(
      org_delete_decision(&held(Some(0), Some(&[Canceled, IncompleteExpired]))),
      Ok(())
    );
    for live in [Active, Trialing, PastDue, Unpaid, Incomplete, Paused] {
      assert_eq!(
        org_delete_decision(&held(Some(0), Some(&[live]))),
        Err(DELETE_WHILE_SUBSCRIBED),
        "{live:?}"
      );
    }
    assert_eq!(
      org_delete_decision(&held(None, None)),
      Err(DELETE_UNAVAILABLE)
    );
    assert_eq!(
      org_delete_decision(&held(Some(2), None)),
      Err(DELETE_UNAVAILABLE)
    );
  }

  // Stripe's answer for a customer deleted there, read in test mode: the session list is a 400
  // `resource_missing`, the subscription list an empty 200.
  #[test]
  fn a_customer_deleted_in_stripe_does_not_block_the_delete() {
    let error = |code: Option<&str>| StripeError {
      status: Some(400),
      kind: "invalid_request_error".into(),
      code: code.map(Into::into),
      message: String::new(),
    };
    let gone = open_for_delete(Err(error(Some("resource_missing"))));
    assert_eq!(gone.ok(), Some(Vec::new()));
    assert!(
      open_for_delete(Err(error(None))).is_err(),
      "other errors still refuse"
    );
    let open = open_for_delete(Ok(vec!["cs_1".into()]));
    assert_eq!(open.ok(), Some(vec!["cs_1".to_string()]));
  }

  #[test]
  fn the_lock_key_is_the_uuid_head() {
    let org = Uuid::parse_str("0a0b0c0d-0000-4000-8000-000000000000").expect("uuid");
    assert_eq!(org_lock_key(&org), 0x0a0b0c0d);
    let high = Uuid::parse_str("ffffffff-0000-4000-8000-000000000000").expect("uuid");
    assert_eq!(org_lock_key(&high), -1);
  }

  #[test]
  fn every_refusal_says_nothing_was_charged_or_what_to_do() {
    for (status, message) in [
      BILLING_UNAVAILABLE,
      BILLING_BUSY,
      DELETE_UNAVAILABLE,
      CHECKOUT_NOT_STARTED,
    ] {
      assert!(status >= 500, "{message}");
      assert!(message.contains("Try again"), "{message}");
    }
    assert!(CHECKOUT_NOT_STARTED.1.contains("Nothing was charged"));
    assert!(
      ALREADY_SUBSCRIBED.1.contains("card"),
      "past due points at the card"
    );
    for (status, message) in [
      ALREADY_SUBSCRIBED,
      PAID_NOT_SHOWN,
      NOT_SETTLED,
      DELETE_WHILE_SUBSCRIBED,
    ] {
      assert_eq!(status, 409, "{message}");
    }
    assert!(PAID_NOT_SHOWN.1.contains("Do not pay again"));
  }
}

/// The lock against the dev Postgres, as `rule_store`'s `pg` tests run it.
#[cfg(all(test, not(target_arch = "wasm32")))]
mod pg {
  use super::*;
  use crate::helpers::firmware::lock_catalog_image;
  use crate::helpers::rule_store::begin;
  use crate::helpers::rule_store::pg::{Scratch, run};

  async fn new_org(client: &tokio_postgres::Client, customer: Option<&str>) -> Uuid {
    client
      .query_one(
        "INSERT INTO organizations (name, stripe_customer_id) VALUES ('Guard test', $1) RETURNING id",
        &[&customer],
      )
      .await
      .expect("org")
      .get(0)
  }

  // A second press waits two seconds on the first, then answers busy. A catalog lock
  // with the same number held meanwhile does not stand in its way.
  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn second_press_busy() {
    run(async {
      let db = Scratch::new("billing_guard_busy").await;
      let mut first = db.client().await;
      let org = new_org(&first, Some("cus_1")).await;
      let tx = begin(&mut first).await.expect("begin");
      assert_eq!(
        lock_org_billing(&tx, &org).await.expect("lock"),
        OrgCustomer::Customer("cus_1".into())
      );

      let mut catalog = db.client().await;
      let catalog_tx = begin(&mut catalog).await.expect("begin");
      let same_number =
        ((ORG_BILLING_LOCK_CLASS as i64) << 32) | (org_lock_key(&org) as u32 as i64);
      assert!(
        lock_catalog_image(&catalog_tx, same_number)
          .await
          .expect("catalog lock")
      );

      let mut second = db.client().await;
      let second_tx = begin(&mut second).await.expect("begin");
      let started = std::time::Instant::now();
      assert_eq!(
        lock_org_billing(&second_tx, &org).await.expect("lock"),
        OrgCustomer::Busy
      );
      assert!(started.elapsed() >= std::time::Duration::from_millis(1900));
      let _ = second_tx.rollback().await;

      tx.rollback().await.expect("release");
      let mut third = db.client().await;
      let third_tx = begin(&mut third).await.expect("begin");
      assert_eq!(
        lock_org_billing(&third_tx, &org).await.expect("lock"),
        OrgCustomer::Customer("cus_1".into()),
        "granted once the first press ends, the catalog lock still held"
      );
      let _ = third_tx.rollback().await;
      let _ = catalog_tx.rollback().await;
      drop((first, second, third, catalog));
      db.drop().await;
    });
  }

  // A lock left idle past its limit is ended by Postgres: the holder can tell, and the next
  // press gets the lock instead of waiting on a stopped Worker.
  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn an_idle_lock_is_ended_and_its_holder_knows() {
    run(async {
      let db = Scratch::new("billing_guard_idle").await;
      let mut stuck = db.client().await;
      let org = new_org(&stuck, Some("cus_1")).await;
      let tx = begin(&mut stuck).await.expect("begin");
      lock_org_billing(&tx, &org).await.expect("lock");
      let limit: String = tx
        .query_one("SHOW idle_in_transaction_session_timeout", &[])
        .await
        .expect("show")
        .get(0);
      assert_eq!(limit, "30s");
      assert!(lock_still_held(&tx).await);
      // Thirty seconds is too long for a test; the same setting, shorter.
      tx.batch_execute("SET LOCAL idle_in_transaction_session_timeout = '1s'")
        .await
        .expect("shorter limit");
      tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
      assert!(!lock_still_held(&tx).await, "the session was ended");

      let mut next = db.client().await;
      let next_tx = begin(&mut next).await.expect("begin");
      assert_eq!(
        lock_org_billing(&next_tx, &org).await.expect("lock"),
        OrgCustomer::Customer("cus_1".into())
      );
      let _ = next_tx.rollback().await;
      let _ = tx.rollback().await;
      drop((stuck, next));
      db.drop().await;
    });
  }

  // A delete holding the lock removes the row; the checkout waiting on it then finds it gone.
  #[test]
  #[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
  fn a_checkout_after_a_delete_finds_the_org_gone() {
    run(async {
      let db = Scratch::new("billing_guard_gone").await;
      let mut deleter = db.client().await;
      let org = new_org(&deleter, None).await;
      let tx = begin(&mut deleter).await.expect("begin");
      assert_eq!(
        lock_org_billing(&tx, &org).await.expect("lock"),
        OrgCustomer::NoCustomer
      );
      assert!(!organization_owns_flocks(&tx, &org).await.expect("flocks"));
      delete_organization(&tx, &org).await.expect("delete");
      tx.commit().await.expect("commit");

      let mut checkout = db.client().await;
      let tx = begin(&mut checkout).await.expect("begin");
      assert_eq!(
        lock_org_billing(&tx, &org).await.expect("lock"),
        OrgCustomer::Gone
      );
      let _ = tx.rollback().await;
      drop((deleter, checkout));
      db.drop().await;
    });
  }
}
