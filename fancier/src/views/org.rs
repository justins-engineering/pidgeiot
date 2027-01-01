//! Organization detail: members + roles, pending invites, rename, delete.
//! Follows the codebase's two modal conventions
//! deliberately (see CLAUDE.md): the rename modal is a native `<dialog>`
//! (no reset-sensitive state), while the one-time invite-link reveal is
//! conditional-render (`if let Some(..)`) so it always remounts fresh --
//! it carries a write-once secret, same reasoning as `TokenReveal`.
//!
//! The page fetches its detail once and then patches its own copy from
//! each mutation's response (`helpers::org_detail`) rather than
//! refetching: a refetch right after a save comes back from Hyperdrive's
//! query cache with the rows from before it.

use crate::components::{ConfirmModal, DangerAction, DangerZone, LABEL_PILL, PurchaseTermsNotice};
use crate::helpers::org_detail;
use crate::helpers::payment_note;
use crate::helpers::timezone::{suggested_zone, zone_options};
use crate::helpers::{sleep_ms, url_query_param};
use crate::models::AlertVariant;
use crate::{Create, Route, api};
use capsules::{
  ActivityEntry, BillingPlan, Flock, MAX_BUSINESS_NAME_CHARS, MAX_TAX_ID_CHARS, OrgNotice, OrgRole,
  OrganizationBillingOverview, OrganizationBusinessDetails, OrganizationBusinessDetailsRequest,
  OrganizationDetail, OrganizationInviteCreated, OrganizationUpdateRequest, TaxIdStatus, TaxIdType,
};
use dioxus::prelude::*;
use dioxus_free_icons::Icon;
use dioxus_free_icons::icons::ld_icons::{LdArrowLeft, LdCopy, LdInfo, LdX};
use ory_kratos_client_wasm::apis::configuration::Configuration;
use ory_kratos_client_wasm::apis::frontend_api::to_session;
use serde::Deserialize;
use uuid::Uuid;
use wasm_bindgen::JsValue;

/// The page's own copy of the org: `None` while loading, `Some(None)`
/// when the fetch failed or the caller is not a member.
type DetailState = Signal<Option<Option<OrganizationDetail>>>;

/// Applies a mutation's response to the loaded detail; a no-op while the
/// page has nothing loaded to patch.
fn patch_detail(mut detail: DetailState, patch: impl FnOnce(&mut OrganizationDetail)) {
  if let Some(Some(d)) = &mut *detail.write() {
    patch(d);
  }
}

#[component]
pub fn OrgView(org_id: Uuid) -> Element {
  let mut detail_state: DetailState = use_signal(|| None);
  let action_error = use_signal(|| Option::<String>::None);
  // One-time invite-link reveal -- conditional-render pattern (see module
  // comment).
  let mut invite_created = use_signal(|| Option::<OrganizationInviteCreated>::None);

  use_future(move || async move {
    detail_state.set(Some(api::orgs::detail(org_id).await));
  });

  // The caller's own Kratos identity id -- lets the member table mark
  // "(you)", offer Leave on the caller's own row, and follow a change to
  // the caller's own role.
  let me_resource = use_resource(move || async move {
    let config = Configuration::create();
    to_session(&config, None, None, None)
      .await
      .ok()
      .and_then(|s| s.identity.map(|i| i.id))
      .and_then(|id| Uuid::parse_str(&id).ok())
  });
  let me: Option<Uuid> = (*me_resource.read()).flatten();

  let detail = detail_state.read().clone();

  rsx! {
    section { id: "org", class: "max-w-5xl mx-auto w-full",
      header { class: "flex flex-wrap items-center gap-4 mb-8",
        Link {
          to: Route::Orgs {},
          class: "btn btn-ghost btn-sm text-base-content/80",
          Icon {
            width: 20,
            height: 20,
            icon: LdArrowLeft,
            title: "Organizations",
          }
        }
        match &detail {
          Some(Some(d)) => rsx! {
            h1 { class: "text-xl font-bold grow", "{d.organization.name}" }
            // As tall as Rename (btn-sm). Secondary, not accent: accent text is 1.25:1 on the
            // light theme's base.
            span { class: "{LABEL_PILL} badge-secondary h-8 text-xs", "{d.caller_role.label()}" }
            if d.caller_role.is_manager() {
              button {
                class: "btn btn-outline btn-sm",
                onclick: move |_| {
                    document::eval(r#"document.getElementById("rename_org_modal").showModal();"#);
                },
                "Rename"
              }
            }
          },
          Some(None) => rsx! {
            h1 { class: "text-xl font-bold grow", "Organization" }
          },
          None => rsx! {
            span { class: "loading loading-spinner loading-md" }
          },
        }
      }

      if let Some(err) = action_error.read().as_ref() {
        div { class: "alert alert-error mb-6 text-sm", "⚠️ {err}" }
      }

      match detail {
        Some(Some(d)) => rsx! {
          NoticeSection { org_id }
          FlocksSection { org_id }
          if d.caller_role != OrgRole::Viewer {
            MembersSection {
              detail: d.clone(),
              me,
              detail_state,
              action_error,
            }
          }
          if d.caller_role.is_manager() {
            InvitesSection {
              detail: d.clone(),
              detail_state,
              action_error,
              invite_created,
            }
          }
          if d.caller_role.is_manager() {
            BillingSection {
              org_id,
              caller_role: d.caller_role,
              action_error,
            }
          }
          TimeZoneSection {
            org_id,
            caller_role: d.caller_role,
            stored: d.organization.timezone.clone(),
            detail_state,
          }
          if d.caller_role == OrgRole::Owner {
            BusinessDetailsSection { org_id }
          }
          if d.caller_role.is_manager() {
            ActivitySection { org_id }
          }
          OrgDangerZone {
            org_id,
            org_name: d.organization.name.clone(),
            caller_role: d.caller_role,
            me,
          }
          RenameOrgModal { org_id, detail_state }
        },
        Some(None) => rsx! {
          div { class: "flex flex-col items-center text-center gap-2 bg-base-100 border border-base-200 rounded-box p-12 max-w-xl mx-auto",
            h2 { class: "text-lg font-semibold", "Organization unavailable" }
            p { class: "text-base-content/60 max-w-sm",
              "This organization doesn't exist, or you're not a member of it."
            }
          }
        },
        None => rsx! {
          div { class: "flex justify-center p-12",
            span { class: "loading loading-spinner loading-lg" }
          }
        },
      }

      if let Some(created) = invite_created() {
        InviteLinkReveal {
          created,
          on_close: move |_| invite_created.set(None),
        }
      }
    }
  }
}

/// Whether the organization has run into its plan's limits, which is all that a member learns
/// about the plan.
#[component]
fn NoticeSection(org_id: Uuid) -> Element {
  let notice = use_resource(move || async move { api::orgs::notice(org_id).await });
  let text = match (*notice.read()).flatten() {
    Some(OrgNotice::Paused) => {
      "This organization is paused: it has used this month's messages, and its devices' reports \
       are refused until next month. An owner can change the plan."
    }
    Some(OrgNotice::AtLimit) => {
      "This organization holds as many devices as its plan allows. An owner can change the plan."
    }
    None => return rsx! {},
  };
  rsx! {
    section { id: "org-notice", class: "mb-10",
      div {
        role: "status",
        class: "alert alert-soft {AlertVariant::Warning.theme_classes()}",
        Icon { icon: LdInfo, title: "Notice" }
        span { "{text}" }
      }
    }
  }
}

/// What the organization's people changed, newest first, a page at a time.
#[component]
fn ActivitySection(org_id: Uuid) -> Element {
  let mut entries = use_signal(Vec::<ActivityEntry>::new);
  let mut more = use_signal(|| false);
  let mut loading = use_signal(|| true);
  let mut failed = use_signal(|| false);

  let load = move || async move {
    loading.set(true);
    let before = entries.read().last().map(|entry| entry.id);
    let page = api::orgs::activity(org_id, before).await;
    failed.set(page.is_none());
    if let Some(page) = page {
      entries.write().extend(page.entries);
      more.set(page.more);
    }
    loading.set(false);
  };
  use_future(load);

  rsx! {
    section { id: "org-activity", class: "mb-10",
      h2 { class: "text-lg font-semibold", "Activity" }
      p { class: "text-sm text-base-content/70 mb-3",
        "Every change people make in this organization, kept for 12 months."
      }
      if !entries.read().is_empty() {
        ul { class: "rounded-box border border-base-content/10 shadow-sm bg-base-100 divide-y divide-base-content/10",
          for entry in entries() {
            ActivityRow { key: "{entry.id}", entry }
          }
        }
      } else if !loading() && !failed() {
        p { class: "text-base-content/60 text-sm", "Nothing has been recorded yet." }
      }
      if failed() {
        p { class: "text-error text-sm mt-3", "The activity record could not be loaded." }
      }
      if loading() {
        span { class: "loading loading-spinner loading-md mt-3" }
      } else if more() || failed() {
        button {
          class: "btn btn-outline btn-sm mt-3",
          onclick: move |_| load(),
          if failed() { "Try again" } else { "Show older" }
        }
      }
    }
  }
}

#[component]
fn ActivityRow(entry: ActivityEntry) -> Element {
  let what = capsules::activity_label(&entry.action).unwrap_or(&entry.action);
  let ms = entry.at.unix_timestamp() as f64 * 1000.0;
  let at = js_sys::Date::new(&ms.into());
  let when = String::from(at.to_locale_string("default", &JsValue::UNDEFINED));
  rsx! {
    li { class: "flex flex-wrap items-start justify-between gap-x-4 gap-y-1 px-4 py-3",
      div { class: "min-w-0 wrap-anywhere",
        p {
          "{what}"
          if let Some(subject) = &entry.subject {
            ": "
            span { class: "font-semibold", "{subject}" }
          }
          if let Some(detail) = &entry.detail {
            span { class: "text-base-content/70", " ({detail})" }
          }
        }
        p { class: "text-sm text-base-content/70",
          "{entry.email.as_deref().unwrap_or(\"(no email on record)\")}, {when}"
        }
      }
      // Solid, not soft: tinted warning text is too faint on the light theme's base.
      match entry.went_through {
        Some(true) => rsx! {},
        Some(false) => rsx! {
          span { class: "badge badge-error rounded-full", "Refused" }
        },
        None => rsx! {
          span { class: "badge badge-warning rounded-full", "Not confirmed" }
        },
      }
    }
  }
}

/// The way from an organization to the fleet it owns. Reads the app-wide
/// flock cache `App` fills at sign-in rather than fetching: this page is
/// reachable only from inside the dashboard, where that fetch already ran.
#[component]
fn FlocksSection(org_id: Uuid) -> Element {
  let local_session = use_context::<crate::LocalSession>();
  let load_failed = (local_session.flocks_load_failed)();
  let mut flocks: Vec<Flock> = local_session
    .flocks
    .read()
    .values()
    .filter(|f| f.org_id == Some(org_id))
    .cloned()
    .collect();
  flocks.sort_by(|a, b| a.name.cmp(&b.name));

  rsx! {
    section { id: "org-flocks", class: "mb-10",
      h2 { class: "text-lg font-semibold mb-3", "Flocks ({flocks.len()})" }
      if load_failed {
        p { class: "text-base-content/60 text-sm",
          "This organization's flocks could not be loaded."
        }
      } else if flocks.is_empty() {
        p { class: "text-base-content/60 text-sm",
          "No flocks belong to this organization yet."
        }
      } else {
        div { class: "rounded-box border border-base-content/10 shadow-sm bg-base-100 divide-y divide-base-content/10",
          for flock in flocks {
            Link {
              key: "{flock.id}",
              to: Route::Pigeons { flock_id: flock.id },
              class: "flex items-center justify-between gap-4 px-4 py-3 hover:bg-base-200/50",
              span { class: "font-semibold", "{flock.name}" }
              span { class: "text-sm text-base-content/60", "{flock.pigeon_ids.len()} pigeons" }
            }
          }
        }
      }
    }
  }
}

/// The roles someone may give another person: only an owner makes an owner.
fn offered_roles(caller_role: OrgRole) -> &'static [OrgRole] {
  const ROLES: [OrgRole; 4] = [
    OrgRole::Owner,
    OrgRole::Admin,
    OrgRole::Member,
    OrgRole::Viewer,
  ];
  if caller_role == OrgRole::Owner {
    &ROLES
  } else {
    &ROLES[1..]
  }
}

#[component]
fn MembersSection(
  detail: OrganizationDetail,
  me: Option<Uuid>,
  detail_state: DetailState,
  action_error: Signal<Option<String>>,
) -> Element {
  let org_id = detail.organization.id;
  let caller_role = detail.caller_role;
  // Part of each row's key. A refused role change leaves the row's data
  // exactly as it was, so nothing in the re-render would touch the
  // select, and it would keep showing the choice the server just
  // rejected; bumping this remounts the rows with the stored roles.
  let mut rows_generation = use_signal(|| 0u32);
  // The member awaiting its confirm, carried with the label the dialog
  // names so the row it came from stays identifiable.
  let mut pending_removal = use_signal(|| Option::<(Uuid, String)>::None);

  rsx! {
    section { id: "org-members", class: "mb-10",
      h2 { class: "text-lg font-semibold mb-3", "Members ({detail.members.len()})" }
      div { class: "overflow-x-auto rounded-box border border-base-content/10 shadow-sm bg-base-100",
        table { class: "table table-zebra w-full",
          thead {
            tr { class: "bg-base-200/50 text-base-content",
              th { "Member" }
              th { "Role" }
              th { "Joined" }
              th { "Invited by" }
              th { class: "text-right", "Action" }
            }
          }
          tbody {
            for member in detail.members.clone() {
              {
                  let is_me = me == Some(member.user_id);
                  let member_user_id = member.user_id;
                  let member_role = member.role;
                  // Only an owner changes, removes or makes an owner.
                  let within_reach = caller_role == OrgRole::Owner
                      || (caller_role.is_manager() && member_role != OrgRole::Owner);
                  rsx! {
                    tr { key: "{member_user_id}-{rows_generation}", class: "hover",
                      td {
                        span { class: "font-semibold",
                          "{member.email.as_deref().unwrap_or(\"(no email on record)\")}"
                        }
                        if is_me {
                          span { class: "badge badge-ghost badge-sm ms-2", "you" }
                        }
                        div { class: "font-mono text-xs text-base-content/50", "{member.user_id}" }
                      }
                      td {
                        if within_reach {
                          select {
                            class: "select select-bordered select-sm",
                            onchange: move |evt| async move {
                                let Ok(role) = evt.value().parse::<OrgRole>() else { return };
                                action_error.set(None);
                                match api::orgs::change_role(org_id, member_user_id, role).await {
                                    Ok(updated) => {
                                        patch_detail(
                                            detail_state,
                                            |d| org_detail::set_member_role(d, updated, me),
                                        );
                                    }
                                    Err(msg) => {
                                        action_error.set(Some(msg));
                                        rows_generation += 1;
                                    }
                                }
                            },
                            for role in offered_roles(caller_role) {
                              option {
                                value: "{role}",
                                selected: member_role == *role,
                                "{role.label()}"
                              }
                            }
                          }
                        } else {
                          span { class: "badge badge-outline whitespace-nowrap", "{member_role.label()}" }
                        }
                      }
                      td { class: "text-sm text-base-content/70",
                        {
                            member
                                .created_at
                                .format(time::macros::format_description!("[year]-[month]-[day]"))
                                .unwrap_or_default()
                        }
                      }
                      td { class: "font-mono text-xs text-base-content/50",
                        {
                            member
                                .invited_by
                                .map(|u| u.to_string().chars().take(8).collect::<String>() + "…")
                                .unwrap_or_else(|| "founder".to_string())
                        }
                      }
                      td { class: "text-right",
                        // The server refuses to remove the last owner. Leaving is
                        // the caller acting on themselves, so it lives in the
                        // danger zone.
                        if !is_me && within_reach {
                          button {
                            class: "btn btn-ghost btn-xs text-error",
                            onclick: {
                                let label = member
                                    .email
                                    .clone()
                                    .unwrap_or_else(|| member_user_id.to_string());
                                move |_| pending_removal.set(Some((member_user_id, label.clone())))
                            },
                            "Remove"
                          }
                        }
                      }
                    }
                  }
              }
            }
          }
        }
      }
      if let Some((user_id, label)) = pending_removal() {
        ConfirmModal {
          id: "remove_member_title",
          title: "Remove Member",
          confirm_label: "Remove Member",
          on_close: move |_| pending_removal.set(None),
          on_confirm: move |_| {
              pending_removal.set(None);
              spawn(async move {
                  action_error.set(None);
                  match api::orgs::remove_member(org_id, user_id).await {
                      Ok(()) => {
                          patch_detail(detail_state, |d| org_detail::remove_member(d, user_id));
                      }
                      Err(msg) => action_error.set(Some(msg)),
                  }
              });
          },
          "Removes "
          strong { "{label}" }
          " from this organization, along with every flock and pigeon it grants them."
        }
      }
    }
  }
}

#[component]
fn InvitesSection(
  detail: OrganizationDetail,
  detail_state: DetailState,
  action_error: Signal<Option<String>>,
  invite_created: Signal<Option<OrganizationInviteCreated>>,
) -> Element {
  let org_id = detail.organization.id;
  let caller_role = detail.caller_role;
  let mut is_sending = use_signal(|| false);
  // The invite awaiting its confirm, with the address the dialog names.
  let mut pending_revoke = use_signal(|| Option::<(Uuid, String)>::None);
  // `selected` is volatile, so Dioxus rewrites it on every rerender of
  // this section: pinned to one option it would drag the visible role
  // back there the moment the send button changed state.
  let mut role = use_signal(|| OrgRole::Member);

  rsx! {
    section { id: "org-invite", class: "mb-10",
      h2 { class: "text-lg font-semibold mb-3", "Invite a member" }
      form {
        class: "flex flex-col sm:flex-row gap-3 items-stretch sm:items-end bg-base-100 border border-base-content/10 rounded-box p-4 mb-6",
        onsubmit: move |evt: FormEvent| async move {
            evt.prevent_default();
            let mut email = String::new();
            for (key, val) in evt.values() {
                if let FormValue::Text(val) = val
                    && key == "email"
                {
                    email = val;
                }
            }
            is_sending.set(true);
            action_error.set(None);
            match api::orgs::create_invite(org_id, &email, role()).await {
                Ok(created) => {
                    patch_detail(
                        detail_state,
                        |d| org_detail::add_invite(d, created.invite.clone()),
                    );
                    invite_created.set(Some(created));
                }
                Err(msg) => action_error.set(Some(msg)),
            }
            is_sending.set(false);
        },
        fieldset { class: "fieldset grow",
          legend { class: "fieldset-legend", "Email" }
          input {
            class: "input w-full focus:outline-0",
            name: "email",
            r#type: "email",
            placeholder: "teammate@example.com",
            required: true,
          }
        }
        fieldset { class: "fieldset",
          legend { class: "fieldset-legend", "Role" }
          select {
            class: "select select-bordered",
            name: "role",
            onchange: move |evt| role.set(evt.value().parse().unwrap_or(OrgRole::Member)),
            for offered in offered_roles(caller_role) {
              option {
                value: "{offered}",
                selected: role() == *offered,
                "{offered.label()}"
              }
            }
          }
        }
        button {
          class: "btn btn-primary",
          r#type: "submit",
          disabled: is_sending(),
          if is_sending() {
            span { class: "loading loading-spinner loading-sm" }
          } else {
            "Send invite"
          }
        }
      }

      h2 { class: "text-lg font-semibold mb-3", "Pending invites ({detail.invites.len()})" }
      if detail.invites.is_empty() {
        p { class: "text-base-content/60 text-sm", "No pending invites." }
      } else {
        div { class: "overflow-x-auto rounded-box border border-base-content/10 shadow-sm bg-base-100",
          table { class: "table table-zebra w-full",
            thead {
              tr { class: "bg-base-200/50 text-base-content",
                th { "Email" }
                th { "Role" }
                th { "Expires" }
                th { class: "text-right", "Action" }
              }
            }
            tbody {
              for invite in detail.invites.clone() {
                {
                    let invite_id = invite.id;
                    rsx! {
                      tr { class: "hover",
                        td { class: "font-semibold", "{invite.email}" }
                        td {
                          span { class: "badge badge-outline whitespace-nowrap", "{invite.role.label()}" }
                        }
                        td { class: "text-sm text-base-content/70",
                          {
                              invite
                                  .expires_at
                                  .format(
                                      time::macros::format_description!("[year]-[month]-[day] [hour]:[minute]"),
                                  )
                                  .unwrap_or_default()
                          }
                        }
                        td { class: "text-right",
                          button {
                            class: "btn btn-ghost btn-xs text-error",
                            onclick: {
                                let email = invite.email.clone();
                                move |_| pending_revoke.set(Some((invite_id, email.clone())))
                            },
                            "Revoke"
                          }
                        }
                      }
                    }
                }
              }
            }
          }
        }
      }
      if let Some((invite_id, email)) = pending_revoke() {
        ConfirmModal {
          id: "revoke_invite_title",
          title: "Revoke Invite",
          confirm_label: "Revoke Invite",
          on_close: move |_| pending_revoke.set(None),
          on_confirm: move |_| {
              pending_revoke.set(None);
              spawn(async move {
                  action_error.set(None);
                  if api::orgs::revoke_invite(org_id, invite_id).await.is_some() {
                      patch_detail(detail_state, |d| org_detail::remove_invite(d, invite_id));
                  } else {
                      action_error.set(Some("Failed to revoke invite.".to_string()));
                  }
              });
          },
          "The invitation link sent to "
          strong { "{email}" }
          " stops working. Inviting them again sends a new one."
        }
      }
    }
  }
}

/// Navigates the whole tab to a Stripe-hosted page (Checkout or the
/// Billing Portal) -- a full-page handoff on purpose, matching how the
/// Kratos flows leave the SPA: the hosted page 303s back to us when done.
pub(crate) fn redirect_to(url: &str) {
  if let Some(window) = web_sys::window() {
    let _ = window.location().set_href(url);
  }
}

/// Plan, entitlement and usage-vs-allowance for this org, plus the
/// manager-only billing actions. Checkout buttons only render while the
/// org has no live subscription (a second Checkout would create a second
/// subscription alongside the first, not replace it), and not while a
/// payment from this browser waits on the webhook ([`payment_note`]) or a
/// subscription is owed money; an entitled org
/// changes tier in place through `PUT /orgs/:id/billing/plan` -- the
/// Stripe portal can't switch a multi-product subscription, so the portal
/// button covers cards, invoices and cancellation only.
#[component]
fn BillingSection(
  org_id: Uuid,
  caller_role: OrgRole,
  action_error: Signal<Option<String>>,
) -> Element {
  let mut billing_refresh = use_signal(|| 0u32);
  let overview_resource = use_resource(move || async move {
    let _ = billing_refresh();
    api::billing::overview(org_id).await
  });
  let overview = overview_resource.read().clone();

  // Stripe's success return, read from the address bar after hydration (see url_query.rs),
  // leaves a note so this browser does not offer Upgrade again before the webhook lands.
  let mut payment_noted = use_signal(|| false);
  let mut waited_out = use_signal(|| false);
  use_effect(move || {
    if url_query_param("billing").as_deref() == Some("success") {
      payment_note::record(org_id);
      // A reload or a history entry would record it again, perhaps after the plan has ended.
      document::eval(DROP_BILLING_PARAM_JS);
    }
    payment_noted.set(payment_note::pending_for(org_id));
  });
  use_effect(move || {
    if let Some(Some(o)) = &*overview_resource.read()
      && o.entitled
      && *payment_noted.peek()
    {
      payment_note::clear();
      payment_noted.set(false);
    }
  });
  // The plan normally shows within seconds of the payment: look again every five seconds for
  // two minutes, then say what to do.
  use_resource(move || async move {
    if !payment_noted() {
      return;
    }
    for _ in 0..PAYMENT_POLLS {
      sleep_ms(PAYMENT_POLL_MS).await;
      if !*payment_noted.peek() {
        return;
      }
      billing_refresh += 1;
    }
    waited_out.set(true);
  });

  rsx! {
    section { id: "org-billing", class: "mb-10",
      h2 { class: "text-lg font-semibold mb-3", "Billing" }
      match overview {
        None => rsx! {
          div { class: "flex justify-center p-6",
            span { class: "loading loading-spinner loading-md" }
          }
        },
        Some(None) => rsx! {
          p { class: "text-base-content/60 text-sm",
            "Billing information is unavailable right now."
          }
        },
        Some(Some(o)) => rsx! {
          BillingPanel {
            org_id,
            caller_role,
            action_error,
            billing_refresh,
            overview: o,
            payment_noted: payment_noted(),
            waited_out: waited_out(),
          }
        },
      }
    }
  }
}

/// The plain-words confirmation for an in-place tier change, naming the
/// proration direction: an upgrade charges the difference into the next
/// invoice, a downgrade credits it.
fn plan_change_confirm_text(current: BillingPlan, target: BillingPlan) -> String {
  if target > current {
    format!(
      "Switch from {current} to {target} now? The price difference for the rest of this period is charged on your next invoice."
    )
  } else {
    format!(
      "Switch from {current} to {target} now? The unused portion of {current} for the rest of this period is credited on your next invoice."
    )
  }
}

/// Removes `billing` from the address bar in place; the router's history state is kept.
const DROP_BILLING_PARAM_JS: &str = r#"
const url = new URL(location.href);
url.searchParams.delete("billing");
history.replaceState(history.state, "", url);
"#;

const PAYMENT_POLL_MS: i32 = 5_000;
const PAYMENT_POLLS: u32 = 24;

/// What the Billing section offers an owner while the org has no live subscription.
#[derive(Debug, PartialEq)]
enum UnpaidOffer {
  /// Checkout for each paid plan, as before.
  Upgrade,
  /// This browser paid in the last day and the plan has not shown yet.
  PaymentProcessing,
  /// The same, after two minutes of looking.
  PaymentNotShown,
  /// A subscription that exists and is owed money: Manage billing, never a second checkout.
  NeedsPayment,
}

fn org_page_upgrade_offer(
  o: &OrganizationBillingOverview,
  payment_noted: bool,
  waited_out: bool,
) -> UnpaidOffer {
  use capsules::SubscriptionStatus::{Incomplete, Paused, Unpaid};
  if payment_noted {
    if waited_out {
      UnpaidOffer::PaymentNotShown
    } else {
      UnpaidOffer::PaymentProcessing
    }
  } else if matches!(o.status, Unpaid | Incomplete | Paused) && o.has_billing_account {
    UnpaidOffer::NeedsPayment
  } else {
    UnpaidOffer::Upgrade
  }
}

/// "cancels on <date>" for a subscription that ends with this period. While it is entitled the
/// usage period is the Stripe period, so its end is the day a portal cancel drops the plan; a
/// `cancel_at` set earlier in the Stripe Dashboard drops it sooner.
fn cancel_badge(o: &OrganizationBillingOverview) -> Option<String> {
  if !o.cancel_at_period_end {
    return None;
  }
  if !o.entitled {
    return Some("cancels at period end".to_string());
  }
  let date = o.usage_period_end.date().to_string();
  let mut text = String::with_capacity(11 + date.len());
  text.push_str("cancels on ");
  text.push_str(&date);
  Some(text)
}

#[component]
fn BillingPanel(
  org_id: Uuid,
  caller_role: OrgRole,
  action_error: Signal<Option<String>>,
  mut billing_refresh: Signal<u32>,
  overview: OrganizationBillingOverview,
  payment_noted: bool,
  waited_out: bool,
) -> Element {
  let mut busy = use_signal(|| false);
  // The refetched overview can lag a plan change by up to a minute
  // (Hyperdrive's read cache), so success gets its own notice instead of
  // relying on the badge flipping immediately.
  let mut change_notice = use_signal(|| Option::<String>::None);
  let o = overview;
  let current_plan = o.plan;
  let offer = org_page_upgrade_offer(&o, payment_noted, waited_out);
  let usage_pct = if o.included_messages > 0 {
    (o.billable_messages as f64 / o.included_messages as f64 * 100.0).min(100.0)
  } else {
    0.0
  };

  rsx! {
    div { class: "bg-base-100 border border-base-content/10 rounded-box p-4 flex flex-col gap-4",
      div { class: "flex items-center gap-3 flex-wrap",
        span { class: "text-sm text-base-content/60", "Current plan" }
        // A complimentary org is neither paying nor on the free tier, and
        // saying either would be a lie the customer could act on. Name the
        // grant, and name the tier it grants.
        if let Some(comp) = o.comp_plan {
          span { class: "badge badge-secondary badge-outline font-mono",
            "Complimentary ({comp})"
          }
        } else {
          span { class: "badge badge-primary badge-outline font-mono", "{o.effective_plan}" }
        }
        if o.status != capsules::SubscriptionStatus::None {
          span {
            class: if o.entitled { "badge badge-success badge-sm" } else { "badge badge-ghost badge-sm" },
            "{o.status}"
          }
        }
        if o.plan != o.effective_plan && o.comp_plan.is_none() {
          span { class: "text-xs text-base-content/50", "({o.plan} subscription is {o.status})" }
        }
        if let Some(text) = cancel_badge(&o) {
          span { class: "badge badge-warning badge-sm", "{text}" }
        }
      }

      div {
        div { class: "flex justify-between text-sm mb-1",
          span { "Messages this period" }
          span { class: "font-mono", "{o.billable_messages} / {o.included_messages}" }
        }
        progress {
          class: "progress progress-primary w-full",
          value: usage_pct,
          max: 100.0,
        }
      }

      if o.comp_plan.is_some() {
        p { class: "text-xs text-base-content/60",
          "These entitlements are granted, not billed. Nothing on this organization is charged."
        }
      }

      div { class: "text-sm text-base-content/70",
        "Devices: "
        span { class: "font-mono", "{o.device_count}" }
        " of "
        span { class: "font-mono", "{o.included_devices}" }
        " included"
        // Provisioned is the number that hits the cap, connected is the
        // number that gets billed. Showing only the first would leave a
        // customer unable to tell what their invoice will say.
        span { class: "block text-xs text-base-content/50",
          "{o.connected_device_count} connected this period, and only these count toward billing"
        }
        // The plan covers org-owned flocks only; a personal flock keeps the
        // free tier's cap until it is moved in.
        span { class: "block text-xs text-base-content/50",
          "Personal flocks stay on the free tier until moved in here with \"Transfer to org\" on the flock's page."
        }
      }

      if let Some(notice) = change_notice.read().as_ref() {
        div { class: "alert alert-success text-sm", "{notice}" }
      }

      if caller_role == OrgRole::Owner {
        if !o.entitled && offer == UnpaidOffer::Upgrade {
          PurchaseTermsNotice {}
        }
        div { class: "flex flex-wrap gap-2 items-center",
          if o.entitled {
            for plan in [BillingPlan::Builder, BillingPlan::Growth, BillingPlan::Scale, BillingPlan::Fleet] {
              if plan == current_plan {
                // h-8 and text-xs match btn-sm, so the row stays one line.
                span { class: "{LABEL_PILL} badge-primary h-8 text-xs", "{plan}, current" }
              } else {
                button {
                  class: "btn btn-sm btn-outline",
                  disabled: busy(),
                  onclick: move |_| async move {
                      let confirmed = web_sys::window()
                          .and_then(|w| {
                              w.confirm_with_message(&plan_change_confirm_text(current_plan, plan)).ok()
                          })
                          .unwrap_or(false);
                      if !confirmed {
                          return;
                      }
                      busy.set(true);
                      action_error.set(None);
                      change_notice.set(None);
                      match api::billing::change_plan(org_id, plan).await {
                          Ok(_) => {
                              change_notice
                                  .set(
                                      Some(
                                          format!(
                                              "Plan changed to {plan}. Prorations land on the next invoice; this page can take a minute to catch up.",
                                          ),
                                      ),
                                  );
                              billing_refresh += 1;
                          }
                          Err(msg) => action_error.set(Some(msg)),
                      }
                      busy.set(false);
                  },
                  "Change to {plan}"
                }
              }
            }
            if o.has_billing_account {
              button {
                class: "btn btn-sm btn-primary",
                disabled: busy(),
                onclick: move |_| async move {
                    busy.set(true);
                    action_error.set(None);
                    match api::billing::portal(org_id).await {
                        Ok(url) => redirect_to(&url),
                        Err(msg) => action_error.set(Some(msg)),
                    }
                    busy.set(false);
                },
                "Manage billing"
              }
              span { class: "text-xs text-base-content/50",
                "Card updates, invoices and cancellation happen in the Stripe portal."
              }
            }
          } else if offer == UnpaidOffer::PaymentProcessing {
            div { class: "alert alert-info text-sm",
              "Payment received. Your plan shows here within a minute."
            }
          } else if offer == UnpaidOffer::PaymentNotShown {
            div { class: "alert alert-warning text-sm",
              "Your payment went through but your plan has not updated. Do not pay again. Write to support@pidgeiot.com and we will fix it today."
            }
          } else if offer == UnpaidOffer::NeedsPayment {
            span { class: "text-sm", "This subscription needs payment." }
            button {
              class: "btn btn-sm btn-primary",
              disabled: busy(),
              onclick: move |_| async move {
                  busy.set(true);
                  action_error.set(None);
                  match api::billing::portal(org_id).await {
                      Ok(url) => redirect_to(&url),
                      Err(msg) => action_error.set(Some(msg)),
                  }
                  busy.set(false);
              },
              "Manage billing"
            }
          } else {
            for plan in [BillingPlan::Builder, BillingPlan::Growth, BillingPlan::Scale, BillingPlan::Fleet] {
              button {
                class: "btn btn-sm btn-outline",
                disabled: busy(),
                onclick: move |_| async move {
                    busy.set(true);
                    action_error.set(None);
                    match api::billing::checkout(org_id, plan).await {
                        // Busy until the page unloads: a second press would expire the
                        // session this tab is on its way to.
                        Ok(url) => {
                            redirect_to(&url);
                            return;
                        }
                        Err(msg) => action_error.set(Some(msg)),
                    }
                    busy.set(false);
                },
                "Upgrade to {plan}"
              }
            }
            if o.has_billing_account {
              button {
                class: "btn btn-sm btn-ghost",
                disabled: busy(),
                onclick: move |_| async move {
                    busy.set(true);
                    action_error.set(None);
                    match api::billing::portal(org_id).await {
                        Ok(url) => redirect_to(&url),
                        Err(msg) => action_error.set(Some(msg)),
                    }
                    busy.set(false);
                },
                "Billing history"
              }
            }
          }
        }
      }
    }
  }
}

/// Who the invoice is made out to, and under which tax registration.
///
/// Sits beside billing rather than in account settings because it belongs
/// to the org: the org is what Stripe bills, and one person can belong to
/// two orgs with two different registrations. Owners alone see and change it.
/// Asks the browser what zones it knows and which one it is in. Kept to
/// one round trip because both answers come from the same `Intl` and are
/// wanted at the same moment.
const ZONES_JS: &str = r#"
(() => {
  try {
    const zones = typeof Intl.supportedValuesOf === "function"
      ? Intl.supportedValuesOf("timeZone")
      : [];
    const here = Intl.DateTimeFormat().resolvedOptions().timeZone || "";
    dioxus.send({ zones, here });
  } catch (e) {
    dioxus.send({ zones: [], here: "" });
  }
})();
"#;

/// What the browser answered: the zones it can name, and the one it is in.
#[derive(Deserialize)]
struct BrowserZones {
  zones: Vec<String>,
  here: String,
}

/// The zone the organization's emails are stamped in. The list is the
/// browser's own (see `helpers::timezone`), read from a future rather
/// than during a render: a prerendered page has no `Intl` to ask, and
/// hydration adopts whatever markup was served.
#[component]
fn TimeZoneSection(
  org_id: Uuid,
  caller_role: OrgRole,
  stored: String,
  detail_state: DetailState,
) -> Element {
  let mut zones = use_signal(Vec::<String>::new);
  let mut here = use_signal(|| Option::<String>::None);
  let mut chosen = use_signal(|| Option::<String>::None);
  let mut busy = use_signal(|| false);
  let mut error = use_signal(|| Option::<String>::None);
  let mut notice = use_signal(|| Option::<String>::None);

  use_future(move || async move {
    let mut query = document::eval(ZONES_JS);
    if let Ok(answer) = query.recv::<BrowserZones>().await {
      zones.set(answer.zones);
      here.set(Some(answer.here));
    }
  });

  let editable = caller_role.is_manager();
  let selected = chosen().unwrap_or_else(|| stored.clone());
  let options = zone_options(&zones(), &stored);
  let suggestion = suggested_zone(&stored, here().as_deref());
  let unsaved = selected != stored;

  rsx! {
    section { id: "org-timezone", class: "mb-10",
      h2 { class: "text-lg font-semibold mb-3", "Time zone" }
      div { class: "bg-base-100 border border-base-content/10 rounded-box p-4 flex flex-col gap-4",
        p { class: "text-xs text-base-content/60",
          "Alert and invitation emails about this organization show times in this zone, with \
           UTC beside them. Times on this page follow your own browser."
        }

        if editable {
          div { class: "flex flex-col sm:flex-row sm:items-end gap-3",
            label { class: "form-control grow",
              span { class: "label-text text-sm mb-1 block", "Zone" }
              // The selection is carried by the option, not a `value` on
              // the select: a select's attributes are applied before its
              // options exist, so a value set at mount matches nothing.
              select {
                class: "select select-bordered w-full",
                onchange: move |e| {
                    notice.set(None);
                    chosen.set(Some(e.value()));
                },
                for zone in options.iter() {
                  option { value: "{zone}", selected: *zone == selected, "{zone}" }
                }
              }
            }
            // Default size, so it is as tall as the select it sits beside.
            button {
              class: "btn btn-primary",
              disabled: busy() || !unsaved,
              onclick: move |_| {
                  let zone = selected.clone();
                  async move {
                      busy.set(true);
                      error.set(None);
                      notice.set(None);
                      let request = OrganizationUpdateRequest {
                          name: None,
                          timezone: Some(zone),
                      };
                      match api::orgs::update(org_id, &request).await {
                          Some(updated) => {
                              notice.set(Some(format!("Emails now show {} time.", updated.timezone)));
                              chosen.set(None);
                              patch_detail(
                                  detail_state,
                                  |d| org_detail::set_organization(d, updated),
                              );
                          }
                          None => error.set(Some("Failed to save the time zone.".to_string())),
                      }
                      busy.set(false);
                  }
              },
              if busy() {
                span { class: "loading loading-spinner loading-sm" }
              } else {
                "Save"
              }
            }
          }

          if let Some(zone) = suggestion {
            div { class: "text-xs text-base-content/60 flex items-center gap-2 flex-wrap",
              span { "This browser is in {zone}." }
              // Outlined, not ghost: a ghost button here reads as bold text in the sentence.
              button {
                class: "btn btn-outline btn-sm",
                onclick: move |_| {
                    notice.set(None);
                    chosen.set(Some(zone.clone()));
                },
                "Use it"
              }
            }
          }
        } else {
          div { class: "text-sm text-base-content/70",
            "Zone: "
            span { class: "font-semibold", "{stored}" }
          }
        }

        if let Some(err) = error.read().as_ref() {
          div { class: "alert alert-error text-sm", "{err}" }
        }
        if let Some(msg) = notice.read().as_ref() {
          div { class: "alert alert-success text-sm", "{msg}" }
        }
      }
    }
  }
}

#[component]
fn BusinessDetailsSection(org_id: Uuid) -> Element {
  // Fetched once; a save replaces it with the PUT response, which is the
  // one read guaranteed to show the saved registration (see the module
  // comment).
  let mut details = use_signal(|| Option::<Option<OrganizationBusinessDetails>>::None);
  use_future(move || async move {
    details.set(Some(api::orgs::business_details(org_id).await));
  });
  let details_now = details.read().clone();

  rsx! {
    section { id: "org-business-details", class: "mb-10",
      h2 { class: "text-lg font-semibold mb-3", "Business details" }
      match details_now {
        None => rsx! {
          div { class: "flex justify-center p-6",
            span { class: "loading loading-spinner loading-md" }
          }
        },
        Some(None) => rsx! {
          p { class: "text-base-content/60 text-sm",
            "Business details are unavailable right now."
          }
        },
        Some(Some(d)) => rsx! {
          BusinessDetailsPanel {
            org_id,
            details: d,
            on_saved: move |saved| details.set(Some(Some(saved))),
          }
        },
      }
    }
  }
}

/// The honest rendering of what we know about a stored registration. Each
/// arm says what we actually did, not what we would like the customer to
/// assume: `pending` in particular must read as "we have it, we could not
/// reach the authority", never as a soft yes.
fn tax_status_badge(status: TaxIdStatus) -> (&'static str, &'static str) {
  match status {
    TaxIdStatus::Validated => ("badge-success", "Validated with VIES"),
    TaxIdStatus::Pending => ("badge-warning", "Awaiting VIES"),
    TaxIdStatus::Invalid => ("badge-error", "Rejected by VIES"),
    TaxIdStatus::Unverified => ("badge-ghost", "Stored, not verified"),
    TaxIdStatus::None => ("badge-ghost", "None on file"),
  }
}

/// The longer sentence under the badge. Worth the words: "pending" is the
/// state a customer is most likely to misread, and the one where saying
/// nothing would let them assume they are covered for reverse charge when
/// they are not yet.
fn tax_status_detail(details: &OrganizationBusinessDetails) -> Option<String> {
  match details.tax_id_status {
    TaxIdStatus::Validated => details
      .tax_id_validated_at
      .map(|at| format!("Confirmed as a live registration on {}.", at.date())),
    TaxIdStatus::Pending => Some(
      "Saved. VIES could not be reached for a verdict, so we keep asking in the background -- \
       nothing is wrong with the ID as far as we know."
        .to_string(),
    ),
    TaxIdStatus::Invalid => Some(
      "VIES no longer recognizes this as a live registration. Check it against your \
       registration certificate and save it again."
        .to_string(),
    ),
    TaxIdStatus::Unverified => Some(
      "Held for your invoices. We only verify EU VAT IDs, so this one is stored exactly as \
       you entered it."
        .to_string(),
    ),
    TaxIdStatus::None => None,
  }
}

/// `on_saved` hands the parent the PUT response, the stored registration
/// as dovecote now holds it; the form fields follow it too, so a number
/// dovecote normalized (`ie 6388047v` to `IE6388047V`) reads back the way
/// it was stored.
#[component]
fn BusinessDetailsPanel(
  org_id: Uuid,
  details: OrganizationBusinessDetails,
  on_saved: EventHandler<OrganizationBusinessDetails>,
) -> Element {
  let mut business_name = use_signal(|| details.business_name.clone().unwrap_or_default());
  let mut tax_id = use_signal(|| details.tax_id.clone().unwrap_or_default());
  let mut tax_id_type = use_signal(|| details.tax_id_type);
  let mut busy = use_signal(|| false);
  let mut error = use_signal(|| Option::<String>::None);
  let mut notice = use_signal(|| Option::<String>::None);

  let (badge_class, badge_label) = tax_status_badge(details.tax_id_status);
  let status_detail = tax_status_detail(&details);

  rsx! {
    div { class: "bg-base-100 border border-base-content/10 rounded-box p-4 flex flex-col gap-4",
      div { class: "flex items-center gap-3 flex-wrap",
        span { class: "text-sm text-base-content/60", "Tax ID status" }
        span { class: "badge {badge_class} badge-sm", "{badge_label}" }
        if details.tax_id_type != TaxIdType::None {
          span { class: "text-xs text-base-content/50 font-mono", "{details.tax_id_type}" }
        }
      }

      if let Some(detail) = status_detail {
        p { class: "text-xs text-base-content/60", "{detail}" }
      }

      div { class: "flex flex-col gap-3",
        label { class: "form-control w-full",
          span { class: "label-text text-sm mb-1 block", "Registered business name" }
          input {
            class: "input input-bordered w-full",
            r#type: "text",
            maxlength: MAX_BUSINESS_NAME_CHARS as i64,
            placeholder: "The legal entity on your invoices",
            value: "{business_name}",
            oninput: move |e| business_name.set(e.value()),
          }
        }

        div { class: "flex flex-col sm:flex-row gap-3",
          label { class: "form-control",
            span { class: "label-text text-sm mb-1 block", "Tax ID type" }
            // The selection is carried by the option, not a `value` on
            // the select: a select's attributes are applied before its
            // options exist, so a value set at mount matches nothing and
            // the browser falls back to the first option.
            select {
              class: "select select-bordered",
              onchange: move |e| {
                  if let Ok(parsed) = e.value().parse::<TaxIdType>() {
                      tax_id_type.set(parsed);
                  }
              },
              for kind in TaxIdType::ALL {
                option {
                  value: "{kind.as_str()}",
                  selected: *kind == tax_id_type(),
                  "{kind.label()}"
                }
              }
            }
          }
          label { class: "form-control grow",
            span { class: "label-text text-sm mb-1 block", "Tax ID" }
            input {
              class: "input input-bordered w-full font-mono",
              r#type: "text",
              maxlength: MAX_TAX_ID_CHARS as i64,
              disabled: tax_id_type() == TaxIdType::None,
              placeholder: match tax_id_type() {
                  TaxIdType::EuVat => "IE6388047V",
                  TaxIdType::None => "Choose a type first",
                  _ => "Your registration number",
              },
              value: "{tax_id}",
              oninput: move |e| tax_id.set(e.value()),
            }
          }
        }

        p { class: "text-xs text-base-content/50",
          "EU VAT IDs are checked against the European Commission's VIES service. If VIES \
           can't be reached, we save the ID anyway and keep checking."
        }

        if let Some(err) = error.read().as_ref() {
          div { class: "alert alert-error text-sm", "{err}" }
        }
        if let Some(msg) = notice.read().as_ref() {
          div { class: "alert alert-success text-sm", "{msg}" }
        }

        div {
          button {
            class: "btn btn-primary btn-sm",
            disabled: busy(),
            onclick: move |_| async move {
                busy.set(true);
                error.set(None);
                notice.set(None);
                let kind = tax_id_type();
                let request = OrganizationBusinessDetailsRequest {
                    business_name: Some(business_name()),
                    tax_id: if kind == TaxIdType::None { None } else { Some(tax_id()) },
                    tax_id_type: kind,
                };
                match api::orgs::set_business_details(org_id, &request).await {
                    Ok(saved) => {
                        notice
                            .set(
                                Some(
                                    match saved.tax_id_status {
                                        TaxIdStatus::Pending => {
                                            "Saved. VIES didn't answer, so verification is still pending."
                                                .to_string()
                                        }
                                        _ => "Saved.".to_string(),
                                    },
                                ),
                            );
                        business_name.set(saved.business_name.clone().unwrap_or_default());
                        tax_id.set(saved.tax_id.clone().unwrap_or_default());
                        tax_id_type.set(saved.tax_id_type);
                        on_saved.call(saved);
                    }
                    Err(msg) => error.set(Some(msg)),
                }
                busy.set(false);
            },
            "Save details"
          }
        }
      }
    }
  }
}

/// One-time reveal of a freshly-minted invite link -- conditional-render
/// (never a persistent `<dialog>`) because the token inside is write-once:
/// it will never be shown again after dismissal, exactly like the device
/// `TokenReveal`.
#[component]
fn InviteLinkReveal(created: OrganizationInviteCreated, on_close: EventHandler<()>) -> Element {
  let invite_url = created.invite_url.clone();

  rsx! {
    div { class: "modal modal-open",
      div { class: "modal-box max-w-lg",
        h3 { class: "text-lg font-bold", "Invite created" }
        p { class: "py-2 text-sm text-base-content/70",
          "An email is on its way to "
          span { class: "font-semibold", "{created.invite.email}" }
          ". You can also share this link directly; it won't be shown again:"
        }
        div { class: "flex items-center gap-2 bg-base-200 rounded-box p-3 font-mono text-xs break-all",
          span { class: "grow", "{invite_url}" }
          button {
            class: "btn btn-square btn-ghost btn-xs",
            title: "Copy invite link",
            onclick: move |_| {
                if let Some(window) = web_sys::window() {
                    let _ = window.navigator().clipboard().write_text(&invite_url);
                }
            },
            Icon { icon: LdCopy, width: 14, height: 14 }
          }
        }
        p { class: "pt-2 text-xs text-base-content/50",
          "Single-use, expires in 7 days. Whoever opens it and signs in joins as {created.invite.role.label()}."
        }
        div { class: "modal-action",
          button { class: "btn btn-primary", onclick: move |_| on_close.call(()), "Done" }
        }
      }
    }
  }
}

/// Which danger-zone action is waiting on its confirm.
#[derive(Clone, Copy, PartialEq)]
enum OrgDanger {
  Leave,
  Delete,
}

/// Both actions end the caller's access to this page, so each navigates back
/// to the org list rather than patching a detail they may no longer read.
/// Failures render here rather than in the page-wide alert, which sits a
/// screen away from the button that caused them.
#[component]
fn OrgDangerZone(
  org_id: Uuid,
  org_name: String,
  caller_role: OrgRole,
  me: Option<Uuid>,
) -> Element {
  let nav = use_navigator();
  let mut error = use_signal(|| Option::<String>::None);
  let mut pending = use_signal(|| Option::<OrgDanger>::None);

  rsx! {
    DangerZone { id: "org-danger-zone",
      if me.is_some() {
        DangerAction {
          title: "Leave this organization",
          description: "Gives up every flock and pigeon it grants you. An organization must keep one owner.",
          label: "Leave Organization",
          onclick: move |_| pending.set(Some(OrgDanger::Leave)),
        }
      }
      if caller_role == OrgRole::Owner {
        DangerAction {
          title: "Delete this organization",
          description: "Removes it and every membership and invite. Its flocks must be gone first.",
          label: "Delete Organization",
          onclick: move |_| pending.set(Some(OrgDanger::Delete)),
        }
      }
      if let Some(err) = error.read().as_ref() {
        p { class: "text-error text-sm", "⚠️ {err}" }
      }
    }
    if let Some(kind) = pending() {
      match kind {
        OrgDanger::Leave => rsx! {
          ConfirmModal {
            id: "leave_org_title",
            title: "Leave Organization",
            confirm_label: "Leave Organization",
            on_close: move |_| pending.set(None),
            on_confirm: move |_| {
                pending.set(None);
                spawn(async move {
                    error.set(None);
                    let Some(me) = me else { return };
                    match api::orgs::leave(org_id, me).await {
                        Ok(()) => {
                            nav.replace(Route::Orgs {});
                        }
                        Err(msg) => error.set(Some(msg)),
                    }
                });
            },
            "You lose access to every flock and pigeon "
            strong { "{org_name}" }
            " grants you. Rejoining needs a new invitation."
          }
        },
        OrgDanger::Delete => rsx! {
          ConfirmModal {
            id: "delete_org_title",
            title: "Delete Organization",
            confirm_label: "Delete Organization",
            confirm_value: org_name.clone(),
            on_close: move |_| pending.set(None),
            on_confirm: move |_| {
                pending.set(None);
                spawn(async move {
                    error.set(None);
                    match api::orgs::delete(org_id).await {
                        Ok(()) => {
                            nav.replace(Route::Orgs {});
                        }
                        Err(msg) => error.set(Some(msg)),
                    }
                });
            },
            "Deletes "
            strong { "{org_name}" }
            " with every membership and pending invite. This cannot be undone."
          }
        },
      }
    }
  }
}

#[component]
fn RenameOrgModal(org_id: Uuid, detail_state: DetailState) -> Element {
  let mut is_saving = use_signal(|| false);
  let mut submit_error = use_signal(|| Option::<String>::None);

  rsx! {
    dialog { class: "modal", id: "rename_org_modal",
      div { class: "modal-box relative max-w-xs md:max-w-sm",
        form { class: "absolute inset-e-2 top-2", method: "dialog",
          button { class: "btn btn-sm btn-circle btn-ghost",
            Icon { icon: LdX, title: "close" }
          }
        }
        div { class: "text-center text-xl font-medium", "Rename Organization" }
        form {
          onsubmit: move |evt: FormEvent| async move {
              evt.prevent_default();
              let mut name = String::new();
              for (key, val) in evt.values() {
                  if let FormValue::Text(val) = val && key == "name" {
                      name = val;
                  }
              }
              is_saving.set(true);
              submit_error.set(None);
              match api::orgs::rename(org_id, &name).await {
                  Some(renamed) => {
                      is_saving.set(false);
                      patch_detail(detail_state, |d| org_detail::set_organization(d, renamed));
                      document::eval(r#"document.getElementById("rename_org_modal").close();"#);
                  }
                  None => {
                      is_saving.set(false);
                      submit_error.set(Some("Failed to rename organization.".to_string()));
                  }
              }
          },
          fieldset { class: "fieldset mt-5",
            legend { class: "fieldset-legend", "New name" }
            label { class: "input w-full focus:outline-0",
              input {
                class: "grow focus:outline-0",
                name: "name",
                placeholder: "Name",
                r#type: "text",
                required: true,
              }
            }
          }
          if let Some(err) = submit_error.read().as_ref() {
            p { class: "text-error text-xs mt-2", "⚠️ {err}" }
          }
          div { class: "mt-5 flex items-center justify-end gap-3",
            button {
              class: "btn btn-primary",
              r#type: "submit",
              disabled: is_saving(),
              if is_saving() {
                span { class: "loading loading-spinner loading-sm" }
              } else {
                "Rename"
              }
            }
          }
        }
      }
      form { class: "modal-backdrop", method: "dialog",
        button { "close" }
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::cancel_badge;
  use capsules::{BillingPlan, OrganizationBillingOverview, SubscriptionStatus};
  use time::macros::datetime;

  fn builder_active() -> OrganizationBillingOverview {
    OrganizationBillingOverview {
      plan: BillingPlan::Builder,
      status: SubscriptionStatus::Active,
      entitled: true,
      effective_plan: BillingPlan::Builder,
      comp_plan: None,
      cancel_at_period_end: false,
      has_billing_account: true,
      usage_period_start: datetime!(2026-12-02 21:24:13 UTC),
      usage_period_end: datetime!(2027-01-02 21:24:13 UTC),
      billable_messages: 0,
      included_messages: 1_500_000,
      device_count: 0,
      connected_device_count: 0,
      included_devices: 50,
    }
  }

  #[test]
  fn org_page_upgrade_offer() {
    use super::{UnpaidOffer, org_page_upgrade_offer as offer};
    let mut o = builder_active();
    o.entitled = false;
    o.status = SubscriptionStatus::None;
    o.has_billing_account = false;
    assert_eq!(offer(&o, false, false), UnpaidOffer::Upgrade);
    assert_eq!(offer(&o, true, false), UnpaidOffer::PaymentProcessing);
    assert_eq!(offer(&o, true, true), UnpaidOffer::PaymentNotShown);
    // With no Stripe customer there is no portal to send them to.
    o.status = SubscriptionStatus::Unpaid;
    assert_eq!(offer(&o, false, false), UnpaidOffer::Upgrade);
    o.has_billing_account = true;
    for status in [
      SubscriptionStatus::Unpaid,
      SubscriptionStatus::Incomplete,
      SubscriptionStatus::Paused,
    ] {
      o.status = status;
      assert_eq!(
        offer(&o, false, false),
        UnpaidOffer::NeedsPayment,
        "{status:?}"
      );
    }
    for status in [
      SubscriptionStatus::Canceled,
      SubscriptionStatus::IncompleteExpired,
    ] {
      o.status = status;
      assert_eq!(offer(&o, false, false), UnpaidOffer::Upgrade, "{status:?}");
    }
  }

  #[test]
  fn a_cancelling_subscription_names_the_day_it_ends() {
    let mut o = builder_active();
    assert_eq!(cancel_badge(&o), None);
    o.cancel_at_period_end = true;
    assert_eq!(cancel_badge(&o).as_deref(), Some("cancels on 2027-01-02"));
    // One allocation: a resize would mean the parts were mis-counted.
    let text = cancel_badge(&o).expect("badge");
    assert_eq!(text.len(), text.capacity());
    // Not entitled, the usage period is the calendar month, not the Stripe period.
    o.entitled = false;
    o.status = SubscriptionStatus::Unpaid;
    assert_eq!(cancel_badge(&o).as_deref(), Some("cancels at period end"));
  }
}
