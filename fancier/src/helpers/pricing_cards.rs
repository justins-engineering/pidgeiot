//! What each pricing card shows the person reading it: which card is outlined as theirs, and
//! what its button does. The plan someone is on is outlined and its button locked, and nothing
//! on the page starts a second checkout for an organization that already pays: another plan is
//! a plan change on the organization's page.

use capsules::{BillingPlan, OrganizationBillingOverview, SubscriptionStatus};
use uuid::Uuid;

/// Who is reading the page, as far as billing goes.
#[derive(Clone, Debug, PartialEq)]
pub enum Viewer {
  /// Signed out, or not read yet (the prerender and the first render after hydration).
  SignedOut,
  /// Signed in, but the organization list could not be read.
  Unread,
  /// Signed in, manages no organization and belongs to none: on the free tier.
  NoOrg,
  /// Manages no organization but belongs to one, whose plan this page cannot know.
  MemberOnly,
  /// Manages exactly one organization; `overview` is `None` when it could not be read.
  OneOrg {
    org_id: Uuid,
    overview: Option<OrganizationBillingOverview>,
  },
  /// Manages several, each on its own plan: the Organizations page picks one.
  SeveralOrgs,
}

/// A card's button.
#[derive(Clone, Debug, PartialEq)]
pub enum CardButton {
  /// What the page offered before: "Start free" or "Open your dashboard" on Perch, "Sign up,
  /// then upgrade" or "Upgrade" on a paid card.
  AsToday,
  /// Disabled, saying why.
  Locked(String),
  /// A link to the organization's page, where plan changes and Manage billing live.
  OrgPage(Uuid, String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct CardState {
  pub outlined: bool,
  pub button: CardButton,
}

/// The card order on the page.
pub const CARD_PLANS: [BillingPlan; 4] = [
  BillingPlan::Perch,
  BillingPlan::Builder,
  BillingPlan::Growth,
  BillingPlan::Scale,
];

const CURRENT: &str = "Your current plan";

fn locked(label: &str) -> CardButton {
  CardButton::Locked(label.to_string())
}

fn cards(
  outlined: Option<BillingPlan>,
  perch: CardButton,
  paid: impl Fn(BillingPlan) -> CardButton,
) -> [CardState; 4] {
  CARD_PLANS.map(|plan| CardState {
    outlined: outlined == Some(plan),
    button: if plan == BillingPlan::Perch {
      perch.clone()
    } else {
      paid(plan)
    },
  })
}

/// One state per plan in [`CARD_PLANS`]. `payment_noted` is a payment this browser came back
/// from in the last day for the one org ([`super::payment_note`]), which the overview may not
/// show yet.
pub fn pricing_cards(viewer: &Viewer, payment_noted: bool) -> [CardState; 4] {
  use CardButton::AsToday;
  match viewer {
    // The free card is the page's highlight for a visitor, as before.
    Viewer::SignedOut | Viewer::Unread | Viewer::OneOrg { overview: None, .. } => {
      cards(Some(BillingPlan::Perch), AsToday, |_| AsToday)
    }
    Viewer::NoOrg => cards(Some(BillingPlan::Perch), locked(CURRENT), |_| AsToday),
    Viewer::MemberOnly | Viewer::SeveralOrgs => cards(None, AsToday, |_| AsToday),
    Viewer::OneOrg {
      org_id,
      overview: Some(o),
    } => one_org(*org_id, o, payment_noted),
  }
}

fn needs_payment(status: SubscriptionStatus) -> bool {
  matches!(
    status,
    SubscriptionStatus::PastDue
      | SubscriptionStatus::Unpaid
      | SubscriptionStatus::Incomplete
      | SubscriptionStatus::Paused
  )
}

fn one_org(org_id: Uuid, o: &OrganizationBillingOverview, payment_noted: bool) -> [CardState; 4] {
  use CardButton::AsToday;
  let org_page = |label: String| CardButton::OrgPage(org_id, label);
  if payment_noted && !o.entitled {
    // Paid from this browser, not shown yet: nothing to outline and nothing to press twice.
    return cards(None, AsToday, |_| locked("Payment processing"));
  }
  if needs_payment(o.status) {
    return cards(Some(o.plan), AsToday, |plan| {
      if plan == o.plan {
        locked("Payment due")
      } else {
        org_page("Manage billing".to_string())
      }
    });
  }
  if o.entitled {
    let current = if o.cancel_at_period_end {
      ends_on(o)
    } else {
      CURRENT.to_string()
    };
    return cards(Some(o.plan), AsToday, |plan| {
      if plan == o.plan {
        CardButton::Locked(current.clone())
      } else {
        org_page(change_to(plan))
      }
    });
  }
  if let Some(comp) = o.comp_plan {
    return cards(Some(comp), AsToday, |plan| {
      if plan == comp {
        locked("Complimentary")
      } else {
        AsToday
      }
    });
  }
  cards(Some(BillingPlan::Perch), locked(CURRENT), |_| AsToday)
}

/// "Ends <date>": while it is entitled, the usage period is the Stripe period.
fn ends_on(o: &OrganizationBillingOverview) -> String {
  let date = o.usage_period_end.date().to_string();
  let mut label = String::with_capacity(5 + date.len());
  label.push_str("Ends ");
  label.push_str(&date);
  label
}

fn change_to(plan: BillingPlan) -> String {
  let name = plan.as_str();
  let mut label = String::with_capacity(10 + name.len());
  label.push_str("Change to ");
  label.push_str(name);
  label
}

/// What the org-naming form on the pricing page does when it is submitted.
#[derive(Debug, PartialEq)]
pub enum NamingSubmit {
  /// Make the org, then check out for it.
  Create,
  /// Open this org's page instead.
  OpenOrg(Uuid),
  /// Open the Organizations page instead.
  PickOrg,
}

/// The naming form's step, from the orgs the person manages, read again at the submit. It makes
/// an org only while they still manage none: one made since the form opened, in another tab,
/// may already pay, and the free-org cap no longer stands in the way of a second org with a
/// second plan.
pub fn naming_submit(managed: &[Uuid]) -> NamingSubmit {
  match managed {
    [] => NamingSubmit::Create,
    [org_id] => NamingSubmit::OpenOrg(*org_id),
    _ => NamingSubmit::PickOrg,
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use CardButton::{AsToday, Locked, OrgPage};
  use time::macros::datetime;

  const ORG: Uuid = Uuid::from_u128(7);

  fn overview(plan: BillingPlan, status: SubscriptionStatus) -> OrganizationBillingOverview {
    OrganizationBillingOverview {
      plan,
      status,
      entitled: status.is_entitled(),
      effective_plan: if status.is_entitled() {
        plan
      } else {
        BillingPlan::Perch
      },
      comp_plan: None,
      cancel_at_period_end: false,
      has_billing_account: status != SubscriptionStatus::None,
      usage_period_start: datetime!(2026-12-02 21:24:13 UTC),
      usage_period_end: datetime!(2027-01-02 21:24:13 UTC),
      billable_messages: 0,
      included_messages: 300_000,
      device_count: 0,
      connected_device_count: 0,
      included_devices: 10,
    }
  }

  fn one(o: OrganizationBillingOverview) -> Viewer {
    Viewer::OneOrg {
      org_id: ORG,
      overview: Some(o),
    }
  }

  fn outlined(cards: &[CardState; 4]) -> Vec<BillingPlan> {
    CARD_PLANS
      .iter()
      .zip(cards)
      .filter(|(_, c)| c.outlined)
      .map(|(p, _)| *p)
      .collect()
  }

  fn buttons(cards: &[CardState; 4]) -> Vec<CardButton> {
    cards.iter().map(|c| c.button.clone()).collect()
  }

  fn org(label: &str) -> CardButton {
    OrgPage(ORG, label.to_string())
  }

  fn lock(label: &str) -> CardButton {
    Locked(label.to_string())
  }

  #[test]
  fn signed_out_sees_the_free_card_highlighted_and_todays_buttons() {
    let cards = pricing_cards(&Viewer::SignedOut, false);
    assert_eq!(outlined(&cards), [BillingPlan::Perch]);
    assert_eq!(buttons(&cards), [AsToday, AsToday, AsToday, AsToday]);
  }

  #[test]
  fn no_org_is_on_the_free_plan() {
    let cards = pricing_cards(&Viewer::NoOrg, false);
    assert_eq!(outlined(&cards), [BillingPlan::Perch]);
    assert_eq!(
      buttons(&cards),
      [lock("Your current plan"), AsToday, AsToday, AsToday]
    );
  }

  #[test]
  fn a_member_who_manages_nothing_has_no_card_outlined() {
    let cards = pricing_cards(&Viewer::MemberOnly, false);
    assert!(outlined(&cards).is_empty());
    assert_eq!(buttons(&cards), [AsToday, AsToday, AsToday, AsToday]);
  }

  #[test]
  fn one_free_org_upgrades_through_the_guarded_checkout() {
    for status in [
      SubscriptionStatus::None,
      SubscriptionStatus::Canceled,
      SubscriptionStatus::IncompleteExpired,
    ] {
      let cards = pricing_cards(&one(overview(BillingPlan::Perch, status)), false);
      assert_eq!(outlined(&cards), [BillingPlan::Perch], "{status:?}");
      assert_eq!(
        buttons(&cards),
        [lock("Your current plan"), AsToday, AsToday, AsToday],
        "{status:?}"
      );
    }
    // A cancelled org keeps its old plan in the row; the free card is still the one served.
    let cards = pricing_cards(
      &one(overview(BillingPlan::Builder, SubscriptionStatus::Canceled)),
      false,
    );
    assert_eq!(outlined(&cards), [BillingPlan::Perch]);
  }

  /// The owner's own case: one org on Builder sees Builder outlined and locked, and plan
  /// changes for the rest, never a second checkout.
  #[test]
  fn one_paying_org_has_its_plan_outlined_and_locked() {
    let cards = pricing_cards(
      &one(overview(BillingPlan::Builder, SubscriptionStatus::Active)),
      false,
    );
    assert_eq!(outlined(&cards), [BillingPlan::Builder]);
    assert_eq!(
      buttons(&cards),
      [
        AsToday,
        lock("Your current plan"),
        org("Change to growth"),
        org("Change to scale")
      ]
    );
    let trialing = pricing_cards(
      &one(overview(BillingPlan::Growth, SubscriptionStatus::Trialing)),
      false,
    );
    assert_eq!(outlined(&trialing), [BillingPlan::Growth]);
    assert_eq!(trialing[1].button, org("Change to builder"));
  }

  #[test]
  fn a_cancelling_subscription_says_when_it_ends() {
    let mut o = overview(BillingPlan::Builder, SubscriptionStatus::Active);
    o.cancel_at_period_end = true;
    let cards = pricing_cards(&one(o), false);
    assert_eq!(outlined(&cards), [BillingPlan::Builder]);
    assert_eq!(
      buttons(&cards),
      [
        AsToday,
        lock("Ends 2027-01-02"),
        org("Change to growth"),
        org("Change to scale")
      ]
    );
    let CardButton::Locked(label) = &cards[1].button else {
      panic!("locked");
    };
    assert_eq!(label.len(), label.capacity());
  }

  #[test]
  fn a_subscription_owing_money_points_at_manage_billing() {
    for status in [
      SubscriptionStatus::PastDue,
      SubscriptionStatus::Unpaid,
      SubscriptionStatus::Incomplete,
      SubscriptionStatus::Paused,
    ] {
      let cards = pricing_cards(&one(overview(BillingPlan::Growth, status)), false);
      assert_eq!(outlined(&cards), [BillingPlan::Growth], "{status:?}");
      assert_eq!(
        buttons(&cards),
        [
          AsToday,
          org("Manage billing"),
          lock("Payment due"),
          org("Manage billing")
        ],
        "{status:?}"
      );
    }
  }

  #[test]
  fn a_complimentary_org_has_its_grant_outlined() {
    let mut o = overview(BillingPlan::Perch, SubscriptionStatus::None);
    o.comp_plan = Some(BillingPlan::Growth);
    o.effective_plan = BillingPlan::Growth;
    let cards = pricing_cards(&one(o), false);
    assert_eq!(outlined(&cards), [BillingPlan::Growth]);
    assert_eq!(
      buttons(&cards),
      [AsToday, AsToday, lock("Complimentary"), AsToday]
    );
  }

  #[test]
  fn a_payment_not_shown_yet_locks_every_paid_card() {
    let o = overview(BillingPlan::Perch, SubscriptionStatus::None);
    let cards = pricing_cards(&one(o.clone()), true);
    assert!(outlined(&cards).is_empty());
    assert_eq!(
      buttons(&cards),
      [
        AsToday,
        lock("Payment processing"),
        lock("Payment processing"),
        lock("Payment processing")
      ]
    );
    // Once the plan shows, the note no longer matters.
    let paid = pricing_cards(
      &one(overview(BillingPlan::Builder, SubscriptionStatus::Active)),
      true,
    );
    assert_eq!(outlined(&paid), [BillingPlan::Builder]);
  }

  #[test]
  fn several_orgs_keep_the_organizations_page_choice() {
    let cards = pricing_cards(&Viewer::SeveralOrgs, false);
    assert!(outlined(&cards).is_empty());
    assert_eq!(buttons(&cards), [AsToday, AsToday, AsToday, AsToday]);
  }

  #[test]
  fn an_unreadable_overview_or_org_list_leaves_the_backend_to_decide() {
    let unreadable = Viewer::OneOrg {
      org_id: ORG,
      overview: None,
    };
    for viewer in [unreadable, Viewer::Unread] {
      let cards = pricing_cards(&viewer, false);
      assert_eq!(outlined(&cards), [BillingPlan::Perch]);
      assert_eq!(buttons(&cards), [AsToday, AsToday, AsToday, AsToday]);
    }
  }

  #[test]
  fn a_plan_with_no_card_outlines_none() {
    let cards = pricing_cards(
      &one(overview(BillingPlan::Fleet, SubscriptionStatus::Active)),
      false,
    );
    assert!(outlined(&cards).is_empty());
    assert_eq!(cards[3].button, org("Change to scale"));
  }

  /// Two tabs, no org yet. Tab B opens the naming form and leaves it. Tab A names an org,
  /// checks out and pays. B's form, submitted now, opens A's org rather than making a second
  /// org and a second checkout.
  #[test]
  fn a_naming_form_left_open_across_a_purchase_opens_that_org() {
    assert_eq!(naming_submit(&[]), NamingSubmit::Create);
    assert_eq!(naming_submit(&[ORG]), NamingSubmit::OpenOrg(ORG));
    assert_eq!(
      naming_submit(&[ORG, Uuid::from_u128(8)]),
      NamingSubmit::PickOrg
    );
  }
}
