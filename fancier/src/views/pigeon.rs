use crate::api::pigeons::{ShellError, ShellExecuteResponse};
use crate::components::{
  BOARD_DATALIST_ID, BoardDatalist, ConfirmModal, ConnectionBadge, ConnectorBadge, DangerAction,
  DangerZone, FirmwareModal, GraphDef, JsonViewer, LogViewer, PigeonAlerts, PigeonGraphs,
  TelemetryEndpointModal, TelemetryStatTiles, TrackWidget,
};
use crate::helpers::config_layers::{
  self, DEVICE_DEFAULT_CONFIG_MAX, MAX_CONFIG_UPLOAD_BYTES, parse_config_upload,
};
use crate::helpers::connection_state::{self, ConnectionState};
use crate::helpers::device_credentials;
use crate::helpers::firmware_repush;
use crate::helpers::gps_track;
use crate::helpers::move_flock;
use crate::models::AlertVariant;
use crate::{Route, api};
use capsules::{
  Connector, KeySource, MQTT_TLS_PORT, MQTT_TOPIC_TELEMETRY, NIDD_APN,
  NIDD_MAX_TARGET_CONFIG_BYTES, OrgRole, Pigeon, PigeonAcl, PigeonDetail,
  PigeonShadowUpdateRequest, PigeonShadowView, PigeonUpdateRequest, TelemetryEndpoint,
  TelemetryLatest,
};
use dioxus::prelude::*;
use dioxus_free_icons::Icon;
use dioxus_free_icons::icons::ld_icons::{LdArrowLeft, LdCopy, LdInfo, LdTerminal, LdX};
use uuid::Uuid;

#[component]
pub fn PigeonView(flock_id: Uuid, pigeon_id: String) -> Element {
  let id = pigeon_id.clone();
  let mut pigeon_detail: Signal<Option<PigeonDetail>> = use_signal(|| None);
  let mut show_delete_modal = use_signal(|| false);
  let mut show_telemetry_endpoint_modal = use_signal(|| false);
  let mut show_firmware_modal = use_signal(|| false);

  // "Last seen" is the pigeon's own `last_seen_at`, the same fact the flock
  // list shows, folded with the newer evidence this page already fetches
  // (or, for the log chunks, would fetch anyway via LogViewer): the latest
  // telemetry report, the shadow's own updated_at, and the newest received
  // device log chunk. The stamp is written at most once a minute, so these
  // keep the badge from reading older than a report the page can see.
  let mut telemetry_latest: Signal<Option<Vec<TelemetryLatest>>> = use_signal(|| None);
  let mut latest_log_received: Signal<Option<time::OffsetDateTime>> = use_signal(|| None);

  // Quick-add inbox for `TrackWidget`'s "+ Speed graph"/"+ Altitude graph"
  // buttons -- see `PigeonGraphs`' own doc comment on why this has to be
  // lifted up here rather than the two components talking directly.
  let mut quick_add_graph: Signal<Option<GraphDef>> = use_signal(|| None);

  use_resource(move || {
    let id = id.to_owned();
    async move {
      pigeon_detail.set(api::pigeons::get_detail(&id).await);
    }
  });

  {
    let id = pigeon_id.clone();
    use_resource(move || {
      let id = id.clone();
      async move {
        telemetry_latest.set(api::telemetry::get_latest(&id).await);
      }
    });
  }

  rsx! {
    match pigeon_detail() {
        Some(pd) => {
            // The caller's own level, as dovecote answers it. Hiding a control only spares them
            // a refusal: dovecote checks every write itself.
            let is_owner = pd.acl.role == "owner";
            let can_change = pd.acl.role != "viewer";
            // A shadow row's own updated_at bumps on creation and on every
            // dashboard-initiated write, not just a device report-back (see
            // this module's top-level doc comment on that general
            // ambiguity) -- so for a pigeon whose shadow has never actually
            // been confirmed by a device (has_never_reported), that
            // timestamp is dropped from the merge entirely rather than fed
            // to classify() as a "seen" signal. Genuine telemetry/log
            // activity still counts normally even when the shadow itself
            // was never confirmed -- this only distrusts the shadow signal
            // specifically, not the pigeon as a whole.
            let shadow_confirmed = !connection_state::has_never_reported(
                pd.shadow.current_version,
                &pd.shadow.current_config,
            );
            let shadow_seen = shadow_confirmed
                .then(|| time::OffsetDateTime::from_unix_timestamp(pd.shadow.updated_at).ok())
                .flatten();
            let telemetry_seen = telemetry_latest().and_then(|latest| {
                connection_state::latest_of(latest.iter().map(|t| Some(t.reported_at)))
            });
            let evidence = connection_state::latest_of([
                shadow_seen,
                telemetry_seen,
                latest_log_received(),
            ]);
            let last_seen = connection_state::latest_of([pd.pigeon.last_seen_at, evidence]);
            let interval_secs = connection_state::telemetry_interval_secs(
                &pd.shadow.current_config,
            );
            let conn_state: ConnectionState = connection_state::classify(
                pd.pigeon.suspended_at.is_some(),
                connection_state::contact_until(pd.pigeon.last_seen_at, evidence),
                interval_secs,
                time::OffsetDateTime::now_utc(),
            );
            // TrackWidget gate: only render it for a pigeon whose latest
            // telemetry snapshot has both gps_lat and gps_lon as numeric
            // values -- a pigeon that's never reported GPS at all just
            // doesn't get the card, rather than an always-empty one.
            let latest_vec = telemetry_latest().unwrap_or_default();
            let has_gps = gps_track::latest_has_gps_fix(&latest_vec);
            // A pigeon with a telemetry endpoint has its reports forwarded
            // there instead of written to our own history table, so every
            // history-backed widget below is empty for it permanently.
            // Handing them the URL lets each say that rather than "nothing
            // reported yet", which reads as a device problem.
            let forwarding_to = pd
                .pigeon
                .telemetry_endpoint
                .as_ref()
                .map(|e| e.url.clone());
            rsx! {
              // A title, badge and two buttons need more room than a card header:
              // one row only from md, and wrapping there rather than clipping.
              header {
                class: "w-full flex flex-col items-start gap-y-2 md:flex-row md:flex-wrap md:items-center md:justify-between",
                Link {
                  to: Route::Pigeons { flock_id },
                  class: "btn btn-ghost btn-sm text-base-content/80",
                  Icon {
                    width: 20,
                    height: 20,
                    icon: LdArrowLeft,
                    title: "Pigeons",
                  }
                }
                div { class: "flex flex-row items-center gap-4",
                  h1 { class: "text-4xl font-bold ", "{pd.pigeon.name.as_deref().unwrap_or(\"--\")}" }
                  ConnectionBadge { state: conn_state, last_seen }
                }
                if is_owner {
                  div { class: "flex flex-row items-center gap-2",
                    button {
                      class: "btn btn-outline btn-primary sm:px-6",
                      onclick: move |_| show_firmware_modal.set(true),
                      "Upload Firmware"
                    }
                  }
                }
              }
              div { class: "w-full flex flex-col items-center justify-between gap-4 my-2 md:my-4",
                // A pigeon that has never reported has one job left, and the
                // rest of the page is about devices that already run. Waits for
                // the telemetry read, so a pigeon that has reported never
                // flashes it.
                if telemetry_latest().is_some() && last_seen.is_none()
                    && pd.pigeon.suspended_at.is_none()
                {
                  section { id: "pigeon-first-report", class: "w-full",
                    div {
                      role: "status",
                      class: "alert alert-soft {AlertVariant::Info.theme_classes()}",
                      Icon { icon: LdInfo, title: "Next step" }
                      span {
                        "This pigeon hasn't reported yet. Put its endpoint and token into a device build (the samples read them from prj.local.conf) and run it; "
                        Link {
                          class: "link font-semibold",
                          to: Route::GettingStartedPage {},
                          "the getting-started guide"
                        }
                        " walks through it with a simulated device, no board needed."
                      }
                    }
                  }
                }
                section { id: "pigeonInfo",
                  PigeonInfo { pigeon: pd.pigeon.clone(), can_change }
                }
                if is_owner {
                  section { id: "pigeon-move-flock",
                    MoveFlockControl {
                      pigeon_id: pigeon_id.clone(),
                      current_flock: pd.pigeon.flock_id,
                    }
                  }
                }
                section { id: "pigeon-suspension",
                  SuspendControl {
                    pigeon_id: pigeon_id.clone(),
                    suspended_at: pd.pigeon.suspended_at,
                    can_change,
                    on_changed: move |pigeon: Pigeon| {
                        if let Some(detail) = pigeon_detail.write().as_mut() {
                            detail.pigeon = pigeon;
                        }
                    },
                  }
                }
                section { id: "connectorInfo",
                  ConnectorInfo {
                    pigeon_id: pigeon_id.clone(),
                    connector: pd.pigeon.connector.clone(),
                    token_expires_at: pd.pigeon.token_expires_at,
                    can_refresh: is_owner,
                  }
                }
                section { id: "telemetryEndpointInfo",
                  TelemetryEndpointInfo {
                    telemetry_endpoint: pd.pigeon.telemetry_endpoint.clone(),
                    show_modal: show_telemetry_endpoint_modal,
                    can_edit: is_owner,
                  }
                }
                section { id: "telemetryLatest",
                  TelemetryStatTiles { latest: latest_vec.clone() }
                }
                if has_gps {
                  section { id: "gpsTrack",
                    TrackWidget {
                      pigeon_id: pigeon_id.clone(),
                      latest: latest_vec.clone(),
                      on_quick_add: move |def: GraphDef| quick_add_graph.set(Some(def)),
                      forwarding_to: forwarding_to.clone(),
                    }
                  }
                }
                section { id: "telemetryGraphs",
                  PigeonGraphs {
                    pigeon_id: pigeon_id.clone(),
                    interval_secs,
                    quick_add: quick_add_graph,
                    forwarding_to: forwarding_to.clone(),
                  }
                }
                section { id: "pigeonAlerts",
                  PigeonAlerts { pigeon_id: pigeon_id.clone(), can_change }
                }
                section { id: "shadowInfo",
                  ShadowInfo {
                    pigeon_id: pigeon_id.clone(),
                    shadow: pd.shadow.clone(),
                    can_change,
                    can_send_firmware: is_owner,
                    on_saved: move |new_shadow: PigeonShadowView| {
                        if let Some(detail) = pigeon_detail.write().as_mut() {
                            detail.shadow = new_shadow;
                        }
                    },
                  }
                }
                section { id: "logViewer",
                  LogViewer {
                    pigeon_id: pigeon_id.clone(),
                    can_change,
                    interval_secs,
                    on_latest_received: move |t| latest_log_received.set(t),
                  }
                }
                if is_owner {
                  section { id: "diagnosticShell",
                    DiagnosticShell { pigeon_id: pigeon_id.clone() }
                  }
                }
                section { id: "aclInfo",
                  AclInfo { acl: pd.acl }
                }
                if is_owner {
                  DangerZone { id: "pigeon-danger-zone",
                    DangerAction {
                      title: "Delete this pigeon",
                      description: "Removes the pigeon and revokes its device credentials for good.",
                      label: "Delete Pigeon",
                      onclick: move |_| show_delete_modal.set(true),
                    }
                  }
                }
                UpdatePigeonModal { pigeon: pd.pigeon.clone(), can_tag_board: is_owner }
                EditShadowModal { pigeon_id: pigeon_id.clone(), pigeon_detail }
                if show_firmware_modal() {
                  FirmwareModal {
                    flock_id,
                    pigeon_id: pigeon_id.clone(),
                    pigeon_board: pd.pigeon.board.clone(),
                    shadow: pd.shadow.clone(),
                    on_close: move |_| show_firmware_modal.set(false),
                    on_assigned: move |new_shadow: PigeonShadowView| {
                        if let Some(detail) = pigeon_detail.write().as_mut() {
                            detail.shadow = new_shadow;
                        }
                    },
                  }
                }
                if show_telemetry_endpoint_modal() {
                  TelemetryEndpointModal {
                    pigeon_id: pigeon_id.clone(),
                    current: pd.pigeon.telemetry_endpoint.clone(),
                    on_close: move |_| show_telemetry_endpoint_modal.set(false),
                    on_saved: move |endpoint: Option<TelemetryEndpoint>| {
                        if let Some(detail) = pigeon_detail.write().as_mut() {
                            detail.pigeon.telemetry_endpoint = endpoint;
                        }
                        show_telemetry_endpoint_modal.set(false);
                    },
                  }
                }
                if show_delete_modal() {
                  DeletePigeonModal {
                    flock_id,
                    pigeon_id: pigeon_id.clone(),
                    confirm_value: pd.pigeon.name.clone().unwrap_or_else(|| pd.pigeon.id.clone()),
                    on_close: move |_| show_delete_modal.set(false),
                  }
                }
              }
            }
        }
        None => rsx! {
          div { class: "loading loading-spinner text-primary m-10",
            span { "Pigeon not found or loading data..." }
          }
        },
    }
  }
}

#[component]
fn PigeonInfo(pigeon: Pigeon, can_change: bool) -> Element {
  let time_format = time::macros::format_description!(
    "[month repr:short] [day padding:none], [year] at [hour]:[minute]:[second] UTC"
  );

  let updated_at = pigeon
    .updated_at
    .format(&time_format)
    .unwrap_or_else(|_| "Invalid Format".to_string());

  let created_at = pigeon
    .created_at
    .format(&time_format)
    .unwrap_or_else(|_| "Invalid Format".to_string());

  rsx! {
    div { class: "flex flex-col justify-between items-stretch gap-4 bg-base-100 p-6 rounded-box border border-base-content/10 shadow-sm",
      // "Info" and one button fit a 320px line, so this header keeps the row it had.
      div { class: "flex flex-row gap-4 items-center justify-between md:px-4",
        h2 { class: "text-3xl font-bold", "Info" }
        if can_change {
          button {
            class: "btn btn-secondary",
            onclick: move |_| {
                document::eval(r#"document.getElementById("update_pigeon_modal").showModal();"#);
            },
            "Edit"
          }
        }
      }

      div { class: "overflow-x-auto",
        table { class: "table",
          tbody {
            tr {
              th { "ID" }
              td {
                div { class: "font-mono bg-base-200 rounded px-2 w-fit wrap-anywhere sm:break-normal",
                  "{pigeon.id}"
                }
              }
              td {
                button {
                  class: "btn btn-square btn-ghost btn-sm",
                  onclick: move |_| {
                      #[cfg(feature = "web")]
                      if let Some(window) = web_sys::window() {
                          let _ = window.navigator().clipboard().write_text(&pigeon.id);
                      }
                  },
                  Icon { icon: LdCopy }
                }
              }
            }
            tr {
              th { "Flock ID" }
              td {
                div { class: "font-mono bg-base-200 rounded px-2 w-fit wrap-anywhere sm:break-normal",
                  "{pigeon.flock_id}"
                }
              }
              td {
                button {
                  class: "btn btn-square btn-ghost btn-sm",
                  onclick: move |_| {
                      #[cfg(feature = "web")]
                      if let Some(window) = web_sys::window() {
                          let _ = window
                              .navigator()
                              .clipboard()
                              .write_text(&pigeon.flock_id.to_string());
                      }
                  },
                  Icon { icon: LdCopy }
                }
              }
            }
            tr {
              th { "Serial" }
              td {
                div { class: "font-mono bg-base-200 rounded px-2 w-fit wrap-anywhere sm:break-normal",
                  "{pigeon.serial.as_deref().unwrap_or(\"--\")}"
                }
              }
              td {
                button {
                  class: "btn btn-square btn-ghost btn-sm",
                  onclick: move |_| {
                      #[cfg(feature = "web")]
                      if let Some(window) = web_sys::window() {
                          let _ = window
                              .navigator()
                              .clipboard()
                              .write_text(pigeon.serial.as_deref().unwrap_or("--"));
                      }
                  },
                  Icon { icon: LdCopy }
                }
              }
            }
            tr {
              th { "Board" }
              td {
                if let Some(board) = pigeon.board.as_deref() {
                  div {
                    class: "font-mono bg-base-200 rounded px-2 w-fit wrap-anywhere text-xs sm:break-normal",
                    "{board}"
                  }
                } else {
                  span { class: "text-base-content/50 italic text-sm", "untagged, set via Edit" }
                }
              }
              td {}
            }
            tr {
              th { "Name" }
              td {
                div { class: "font-mono bg-base-200 rounded px-2 w-fit wrap-anywhere sm:break-normal",
                  "{pigeon.name.as_deref().unwrap_or(\"--\")}"
                }
              }
              td {
                button {
                  class: "btn btn-square btn-ghost btn-sm",
                  onclick: move |_| {
                      #[cfg(feature = "web")]
                      if let Some(window) = web_sys::window() {
                          let _ = window
                              .navigator()
                              .clipboard()
                              .write_text(pigeon.name.as_deref().unwrap_or("--"));
                      }
                  },
                  Icon { icon: LdCopy }
                }
              }
            }
            tr {
              th { "Last Updated" }
              td {
                div { class: "font-mono bg-base-200 rounded px-2 w-fit wrap-anywhere sm:break-normal",
                  "{updated_at}"
                }
              }
              td {
                button {
                  class: "btn btn-square btn-ghost btn-sm",
                  onclick: move |_| {
                      #[cfg(feature = "web")]
                      if let Some(window) = web_sys::window() {
                          let _ = window.navigator().clipboard().write_text(&updated_at);
                      }
                  },
                  Icon { icon: LdCopy }
                }
              }
            }
            tr {
              th { "Created" }
              td {
                div { class: "font-mono bg-base-200 rounded px-2 w-fit wrap-anywhere sm:break-normal",
                  "{created_at}"
                }
              }
              td {
                button {
                  class: "btn btn-square btn-ghost",
                  onclick: move |_| {
                      #[cfg(feature = "web")]
                      if let Some(window) = web_sys::window() {
                          let _ = window.navigator().clipboard().write_text(&created_at);
                      }
                  },
                  Icon { icon: LdCopy }
                }
              }
            }
          }
        }
      }
    }
  }
}

/// How the pigeon was provisioned, and the one place its token (and any
/// second write-once secret) can be rotated and read again.
#[component]
fn ConnectorInfo(
  pigeon_id: String,
  connector: Connector,
  token_expires_at: time::OffsetDateTime,
  can_refresh: bool,
) -> Element {
  let time_format = time::macros::format_description!(
    "[month repr:short] [day padding:none], [year] at [hour]:[minute]:[second] UTC"
  );
  let now = time::OffsetDateTime::now_utc();

  let expires_at = token_expires_at
    .format(&time_format)
    .unwrap_or_else(|_| "Invalid Format".to_string());

  let mut refreshed_token = use_signal(|| None::<String>);
  // A refresh rotates a PSK-bearing connector's secret, or a NIDD
  // pigeon's claim key, alongside its token, and this is the only moment
  // either is readable.
  let mut refreshed_secret = use_signal(|| None::<String>);
  let nidd = matches!(connector, Connector::Nidd(_));
  let secret_heading = if nidd { "Claim Key" } else { "TLS PSK" };
  let mut is_refreshing = use_signal(|| false);
  let mut refresh_error = use_signal(|| Option::<String>::None);
  let mut confirm_refresh = use_signal(|| false);

  rsx! {
    div { class: "w-full flex flex-col justify-between gap-4 bg-base-100 p-6 rounded-box border border-base-content/10 shadow-sm",
      // A heading and a small badge fit a 320px line, so this header keeps the row it had.
      div { class: "flex flex-row gap-4 items-center justify-between md:px-4",
        h2 { class: "text-3xl font-bold", "Connector" }
        ConnectorBadge { connector: connector.clone() }
      }

      p { class: "text-xs text-base-content/60 md:px-4",
        if nidd {
          "Its NIDD frames are authenticated by the carrier and the claim key built into its firmware. The token serves only the HTTPS device routes, such as firmware downloads, on a board that also holds an IP PDN."
        } else {
          "How this pigeon was provisioned, not a restriction on it: its token authenticates it on every IP device transport."
        }
      }

      div { class: "overflow-x-auto",
        table { class: "table table-sm sm:table-md",
          tbody {
            match connector {
                Connector::Https(config) => {
                    let endpoint = config.endpoint.clone();
                    rsx! {
                      tr {
                        th { "Protocol" }
                        td { "HTTPS" }
                        td {}
                      }
                      tr {
                        th { "Endpoint" }
                        td {
                          div {
                            class: "font-mono bg-base-200 rounded px-2 w-fit wrap-anywhere sm:break-normal",
                            "{endpoint}"
                          }
                        }
                        td {
                          button {
                            class: "btn btn-square btn-ghost btn-sm",
                            onclick: move |_| {
                                #[cfg(feature = "web")]
                                if let Some(window) = web_sys::window() {
                                    let _ = window.navigator().clipboard().write_text(&endpoint);
                                }
                            },
                            Icon { icon: LdCopy }
                          }
                        }
                      }
                    }
                }
                Connector::Coap(config) => {
                    let endpoint = config.endpoint.clone();
                    let tls_psk_identity = config.tls_psk_identity.clone();
                    rsx! {
                      tr {
                        th { "Protocol" }
                        td { "CoAP" }
                        td {}
                      }
                      tr {
                        th { "Endpoint" }
                        td {
                          div {
                            class: "font-mono bg-base-200 rounded px-2 w-fit wrap-anywhere sm:break-normal",
                            "{endpoint}"
                          }
                        }
                        td {
                          button {
                            class: "btn btn-square btn-ghost btn-sm",
                            onclick: move |_| {
                                #[cfg(feature = "web")]
                                if let Some(window) = web_sys::window() {
                                    let _ = window.navigator().clipboard().write_text(&endpoint);
                                }
                            },
                            Icon { icon: LdCopy }
                          }
                        }
                      }
                      if let Some(identity) = tls_psk_identity {
                        tr {
                          th { "TLS Identity" }
                          td {
                            div {
                              class: "font-mono bg-base-200 rounded px-2 w-fit wrap-anywhere sm:break-normal",
                              "{identity}"
                            }
                          }
                          td {
                            button {
                              class: "btn btn-square btn-ghost btn-sm",
                              onclick: move |_| {
                                  #[cfg(feature = "web")]
                                  if let Some(window) = web_sys::window() {
                                      let _ = window.navigator().clipboard().write_text(&identity);
                                  }
                              },
                              Icon { icon: LdCopy }
                            }
                          }
                        }
                      }
                    }
                }
                Connector::Mqtt(config) => {
                    let endpoint = config.endpoint.clone();
                    let tls_psk_identity = config.tls_psk_identity.clone();
                    let username = pigeon_id.clone();
                    // The broker's own authority, for a client that takes
                    // host and port separately rather than a URL.
                    let authority = endpoint.trim_start_matches("mqtts://").to_string();
                    let host = authority
                        .rsplit_once(':')
                        .map(|(h, _)| h)
                        .unwrap_or(&authority)
                        .to_string();
                    let sample = format!(
                        "mosquitto_pub -h {host} -p {MQTT_TLS_PORT} -u {username} -P '<device_token>' -t {MQTT_TOPIC_TELEMETRY} -m '{{\"temp\":\"21.5\"}}'",
                    );
                    rsx! {
                      tr {
                        th { "Protocol" }
                        td { "MQTT" }
                        td {}
                      }
                      tr {
                        th { "Endpoint" }
                        td {
                          div {
                            class: "font-mono bg-base-200 rounded px-2 w-fit wrap-anywhere sm:break-normal",
                            "{endpoint}"
                          }
                        }
                        td {
                          button {
                            class: "btn btn-square btn-ghost btn-sm",
                            onclick: move |_| {
                                #[cfg(feature = "web")]
                                if let Some(window) = web_sys::window() {
                                    let _ = window.navigator().clipboard().write_text(&endpoint);
                                }
                            },
                            Icon { icon: LdCopy }
                          }
                        }
                      }
                      tr {
                        th { "Username" }
                        td {
                          div { class: "font-mono bg-base-200 rounded px-2 w-fit wrap-anywhere",
                            "{username}"
                          }
                          div { class: "text-xs text-base-content/60 mt-1",
                            "The CONNECT password is the device token below."
                          }
                        }
                        td {
                          button {
                            class: "btn btn-square btn-ghost btn-sm",
                            onclick: move |_| {
                                #[cfg(feature = "web")]
                                if let Some(window) = web_sys::window() {
                                    let _ = window.navigator().clipboard().write_text(&username);
                                }
                            },
                            Icon { icon: LdCopy }
                          }
                        }
                      }
                      if let Some(identity) = tls_psk_identity {
                        tr {
                          th { "TLS Identity" }
                          td {
                            div { class: "font-mono bg-base-200 rounded px-2 w-fit wrap-anywhere",
                              "{identity}"
                            }
                          }
                          td {
                            button {
                              class: "btn btn-square btn-ghost btn-sm",
                              onclick: move |_| {
                                  #[cfg(feature = "web")]
                                  if let Some(window) = web_sys::window() {
                                      let _ = window.navigator().clipboard().write_text(&identity);
                                  }
                              },
                              Icon { icon: LdCopy }
                            }
                          }
                        }
                      }
                      tr {
                        th { "Publish" }
                        td {
                          div { class: "font-mono bg-base-200 rounded px-2 py-1 w-fit wrap-anywhere text-xs",
                            "{sample}"
                          }
                        }
                        td {
                          button {
                            class: "btn btn-square btn-ghost btn-sm",
                            onclick: move |_| {
                                #[cfg(feature = "web")]
                                if let Some(window) = web_sys::window() {
                                    let _ = window.navigator().clipboard().write_text(&sample);
                                }
                            },
                            Icon { icon: LdCopy }
                          }
                        }
                      }
                    }
                }
                Connector::Nidd(config) => {
                    let endpoint = config.endpoint.clone();
                    let imei = config.imei.clone();
                    rsx! {
                      tr {
                        th { "Protocol" }
                        td { "NIDD (Verizon ThingSpace, NB-IoT)" }
                        td {}
                      }
                      tr {
                        th { "IMEI" }
                        td {
                          div {
                            class: "font-mono bg-base-200 rounded px-2 w-fit wrap-anywhere sm:break-normal",
                            "{imei}"
                          }
                        }
                        td {
                          button {
                            class: "btn btn-square btn-ghost btn-sm",
                            onclick: move |_| {
                                #[cfg(feature = "web")]
                                if let Some(window) = web_sys::window() {
                                    let _ = window.navigator().clipboard().write_text(&imei);
                                }
                            },
                            Icon { icon: LdCopy }
                          }
                        }
                      }
                      tr {
                        th { "APN" }
                        td {
                          div { class: "font-mono bg-base-200 rounded px-2 w-fit", "{NIDD_APN}" }
                        }
                        td {}
                      }
                      tr {
                        th { "Endpoint" }
                        td {
                          div {
                            class: "font-mono bg-base-200 rounded px-2 w-fit wrap-anywhere sm:break-normal",
                            "{endpoint}"
                          }
                        }
                        td {
                          button {
                            class: "btn btn-square btn-ghost btn-sm",
                            onclick: move |_| {
                                #[cfg(feature = "web")]
                                if let Some(window) = web_sys::window() {
                                    let _ = window.navigator().clipboard().write_text(&endpoint);
                                }
                            },
                            Icon { icon: LdCopy }
                          }
                        }
                      }
                    }
                }
            }
            tr {
              th { "Token" }
              td {
                if let Some(token) = refreshed_token() {
                  div { class: "flex flex-col gap-2",
                    div { class: "font-mono bg-warning/10 text-warning rounded px-2 py-1 w-fit text-xs",
                      "Copy this token now; it will not be shown again"
                    }
                    div { class: "font-mono bg-base-200 rounded px-2 w-fit wrap-anywhere",
                      "{token}"
                    }
                    p { class: "text-xs text-base-content/60",
                      "It goes in the device build as "
                      code { class: "font-mono", "CONFIG_PIGEON_TOKEN" }
                      " (the samples read it from prj.local.conf); rebuild and reflash the device with it."
                    }
                  }
                } else {
                  // The token is never returned after it is minted, so there
                  // is no reveal to hint at; a refresh is the way to a new one.
                  span { class: "text-base-content/50 italic text-sm",
                    "Shown only once, when minted."
                    if can_refresh {
                      " Refresh Token mints a new one."
                    }
                  }
                }
              }
              td {
                if let Some(_token) = refreshed_token() {
                  button {
                    class: "btn btn-success btn-sm",
                    onclick: move |_| {
                        #[cfg(feature = "web")]
                        if let Some(window) = web_sys::window() {
                            let _ = window.navigator().clipboard().write_text(&_token);
                        }
                    },
                    "Copy"
                  }
                } else if can_refresh {
                  button {
                    class: "btn btn-warning btn-sm whitespace-nowrap",
                    disabled: is_refreshing(),
                    onclick: move |_| confirm_refresh.set(true),
                    if is_refreshing() {
                      span { class: "loading loading-spinner loading-xs" }
                    } else {
                      "Refresh Token"
                    }
                  }
                }
              }
            }
            if let Some(secret) = refreshed_secret() {
              tr {
                th { "{secret_heading}" }
                td {
                  div { class: "flex flex-col gap-2",
                    div { class: "font-mono bg-warning/10 text-warning rounded px-2 py-1 w-fit text-xs",
                      "Copy this secret now; it will not be shown again"
                    }
                    div { class: "font-mono bg-base-200 rounded px-2 w-fit wrap-anywhere",
                      "{secret}"
                    }
                  }
                }
                td {
                  button {
                    class: "btn btn-success btn-sm",
                    onclick: move |_| {
                        #[cfg(feature = "web")]
                        if let Some(window) = web_sys::window() {
                            let _ = window.navigator().clipboard().write_text(&secret);
                        }
                    },
                    "Copy"
                  }
                }
              }
            }
            tr {
              th { "Token Expiry" }
              td {
                div {
                  class: "font-mono bg-base-200 rounded px-2 w-fit wrap-anywhere sm:break-normal",
                  class: if token_expires_at < now { "bg-error" } else { "bg-base-200" },
                  "{expires_at}"
                }
              }
              td {}
            }
          }
        }
      }

      if let Some(err) = refresh_error.read().as_ref() {
        p { class: "text-error text-xs", "⚠️ {err}" }
      }

      if let Some(_token) = refreshed_token() {
        div { class: "flex justify-end",
          button {
            class: "btn btn-ghost btn-sm text-base-content/60",
            onclick: move |_| {
                refreshed_token.set(None);
                refreshed_secret.set(None);
            },
            "I've Saved the Token"
          }
        }
      }

      if confirm_refresh() {
        ConfirmModal {
          id: "refresh_token_title",
          title: "Refresh Device Token",
          confirm_label: "Refresh Token",
          on_close: move |_| confirm_refresh.set(false),
          on_confirm: move |_| {
              confirm_refresh.set(false);
              let id = pigeon_id.clone();
              spawn(async move {
                  is_refreshing.set(true);
                  refresh_error.set(None);
                  match api::pigeons::refresh_token(&id).await {
                      Some(connector) => {
                          is_refreshing.set(false);
                          refreshed_token.set(Some(connector.token().to_string()));
                          refreshed_secret
                              .set(
                                  device_credentials::write_once_secret(&connector)
                                      .map(|(_, secret)| secret.to_string()),
                              );
                      }
                      None => {
                          is_refreshing.set(false);
                          refresh_error
                              .set(Some("Failed to refresh token. Please try again.".to_string()));
                      }
                  }
              });
          },
          "The current token stops working "
          strong { "immediately" }
          ", and any pre-shared key rotates with it. A device already in the field keeps "
          "failing every request until its firmware is rebuilt with the new token and "
          "reflashed on site."
          if nidd {
            " This pigeon's claim key rotates too, and the device is refused until it is "
            "rebuilt with the new one."
          }
        }
      }
    }
  }
}

/// Moves this pigeon into another flock. Only flocks under the same owner
/// are offered, which is the line dovecote refuses across -- for a personal
/// flock every cached flock without an `org_id` is the caller's own, and for
/// an org-owned one only that org's flocks qualify. With nothing to offer,
/// which rule applies (and whether the cache can even say yet) decides the
/// wording -- see `helpers::move_flock`.
///
/// The move is reversible and the device never notices it, so a plain
/// confirm rather than a typed name. The route this page was reached by
/// carries the old flock, hence the navigation on success.
#[component]
fn MoveFlockControl(pigeon_id: String, current_flock: Uuid) -> Element {
  let local_session = use_context::<crate::LocalSession>();
  let nav = use_navigator();
  let mut selected = use_signal(String::new);
  let mut confirming = use_signal(|| Option::<(Uuid, String)>::None);
  let mut error = use_signal(|| Option::<String>::None);

  // The outer `None` is the flocks cache having no answer yet, which the
  // empty state has to say differently from an owner rule.
  let cached_org = local_session
    .flocks
    .read()
    .get(&current_flock)
    .map(|flock| flock.org_id);
  let current_org = cached_org.flatten();
  let mut destinations: Vec<(Uuid, String)> = local_session
    .flocks
    .read()
    .values()
    .filter(|flock| flock.id != current_flock && flock.org_id == current_org)
    .map(|flock| (flock.id, flock.name.clone()))
    .collect();
  destinations.sort_by(|a, b| a.1.cmp(&b.1));

  let empty_message = destinations.is_empty().then(|| {
    let org_name = current_org.and_then(|org_id| {
      local_session
        .orgs
        .read()
        .get(&org_id)
        .map(|m| m.organization.name.clone())
    });
    move_flock::no_destination_message(cached_org, org_name.as_deref())
  });

  rsx! {
    div { class: "w-full flex flex-col gap-4 bg-base-100 p-6 rounded-box border border-base-content/10 shadow-sm",
      div { class: "flex flex-col items-start gap-4 sm:flex-row sm:items-center sm:justify-between md:px-4",
        h2 { class: "text-3xl font-bold", "Flock" }
      }
      if let Some(message) = empty_message {
        p { class: "text-base-content/50 italic text-sm", "{message}" }
      } else {
        div { class: "flex flex-col gap-3 md:flex-row md:items-center md:px-4",
          select {
            class: "select select-bordered grow",
            "aria-label": "Destination flock",
            onchange: move |evt| selected.set(evt.value()),
            option {
              value: "",
              selected: selected.read().is_empty(),
              "Move to another flock…"
            }
            for (id , name) in destinations.clone() {
              option { value: "{id}", "{name}" }
            }
          }
          button {
            class: "btn btn-secondary md:min-w-36",
            disabled: selected.read().is_empty(),
            onclick: move |_| {
                let chosen = selected.read().clone();
                if let Some((id, name)) = destinations
                    .iter()
                    .find(|(id, _)| id.to_string() == chosen)
                {
                    confirming.set(Some((*id, name.clone())));
                }
            },
            "Move"
          }
        }
      }
      if let Some(message) = error.read().as_ref() {
        p { class: "text-error text-sm", "⚠️ {message}" }
      }
    }
    if let Some((destination, name)) = confirming() {
      ConfirmModal {
        id: "move_pigeon_flock_title",
        title: "Move Pigeon",
        confirm_label: "Move Pigeon",
        on_close: move |_| confirming.set(None),
        on_confirm: move |_| {
            let pigeon_id = pigeon_id.clone();
            confirming.set(None);
            spawn(async move {
                error.set(None);
                match api::pigeons::move_to_flock(&pigeon_id, destination).await {
                    Ok(_) => {
                        nav.replace(Route::PigeonView {
                            flock_id: destination,
                            pigeon_id: pigeon_id.clone(),
                        });
                    }
                    Err(message) => error.set(Some(message)),
                }
            });
        },
        "Moves this pigeon into "
        strong { "{name}" }
        ". Its credentials and endpoint are unchanged, and the device carries on as it is."
      }
    }
  }
}

/// Holds this pigeon out of every alert evaluation, or releases it. Both
/// directions confirm: a suspend silences a firing alert with no resolved
/// mail, and a resume of a still-silent pigeon fires on the next sweep, which
/// reads as a fresh incident to whoever gets the mail.
#[component]
fn SuspendControl(
  pigeon_id: String,
  suspended_at: Option<time::OffsetDateTime>,
  can_change: bool,
  on_changed: EventHandler<Pigeon>,
) -> Element {
  let mut confirming = use_signal(|| false);
  let mut error = use_signal(|| Option::<String>::None);
  let suspended = suspended_at.is_some();
  let (title, confirm_label) = if suspended {
    ("Resume Pigeon", "Resume")
  } else {
    ("Suspend Pigeon", "Suspend")
  };

  let time_format = time::macros::format_description!(
    "[month repr:short] [day padding:none], [year] at [hour]:[minute]:[second] UTC"
  );
  let since = suspended_at.map(|t| {
    t.format(&time_format)
      .unwrap_or_else(|_| "Invalid Format".to_string())
  });

  rsx! {
    div { class: "w-full flex flex-col gap-4 bg-base-100 p-6 rounded-box border border-base-content/10 shadow-sm",
      div { class: "flex flex-col items-start gap-4 sm:flex-row sm:items-center sm:justify-between md:px-4",
        h2 { class: "text-3xl font-bold", "Suspension" }
        if can_change {
          button {
            class: "btn btn-secondary md:min-w-36",
            onclick: move |_| confirming.set(true),
            if suspended {
              "Resume"
            } else {
              "Suspend"
            }
          }
        }
      }
      p { class: "text-sm text-base-content/70 md:px-4",
        "A suspended pigeon is left out of every alert while its device keeps reporting. "
        "Resuming one that is still silent fires its missing-report alert on the next sweep."
      }
      if let Some(since) = since {
        p { class: "text-sm md:px-4",
          "Suspended since "
          span { class: "font-mono", "{since}" }
        }
      }
      if let Some(message) = error.read().as_ref() {
        p { class: "text-error text-sm", "⚠️ {message}" }
      }
    }
    if confirming() {
      ConfirmModal {
        id: "pigeon_suspension_title",
        title,
        confirm_label,
        on_close: move |_| confirming.set(false),
        on_confirm: move |_| {
            let pigeon_id = pigeon_id.clone();
            confirming.set(false);
            spawn(async move {
                error.set(None);
                match api::pigeons::set_suspension(&pigeon_id, !suspended).await {
                    Ok(pigeon) => on_changed.call(pigeon),
                    Err(message) => error.set(Some(message)),
                }
            });
        },
        if suspended {
          "Alerts evaluate this pigeon again from the next sweep. "
          "If it is still silent, its missing-report alert fires then."
        } else {
          "Every alert skips this pigeon until it is resumed, and one firing for it now "
          "stops without a resolved mail. The device keeps reporting."
        }
      }
    }
  }
}

#[component]
fn TelemetryEndpointInfo(
  telemetry_endpoint: Option<TelemetryEndpoint>,
  mut show_modal: Signal<bool>,
  can_edit: bool,
) -> Element {
  rsx! {
    div { class: "w-full flex flex-col justify-between gap-4 bg-base-100 p-6 rounded-box border border-base-content/10 shadow-sm",
      div { class: "flex flex-col items-start gap-4 sm:flex-row sm:items-center sm:justify-between md:px-4",
        h2 { class: "text-3xl font-bold", "Telemetry Endpoint" }
        if can_edit {
          button {
            class: "btn btn-secondary",
            onclick: move |_| show_modal.set(true),
            if telemetry_endpoint.is_some() {
              "Edit"
            } else {
              "Configure"
            }
          }
        }
      }

      match &telemetry_endpoint {
        Some(endpoint) => rsx! {
          div { class: "overflow-x-auto",
            table { class: "table",
              tbody {
                tr {
                  th { "URL" }
                  td {
                    div { class: "font-mono bg-base-200 rounded px-2 w-fit wrap-anywhere",
                      "{endpoint.url}"
                    }
                  }
                }
                tr {
                  th { "Database" }
                  td {
                    div { class: "font-mono bg-base-200 rounded px-2 w-fit wrap-anywhere sm:break-normal",
                      "{endpoint.db.as_deref().unwrap_or(\"--\")}"
                    }
                  }
                }
              }
            }
          }
        },
        None => rsx! {
          p { class: "text-base-content/50 italic text-sm",
            "Not configured. Telemetry uses the default history store."
          }
        },
      }
    }
  }
}

/// The shadow pair, plus the ways to move `target_config`: edit this pigeon's
/// own layer, hand one of its keys back to the flock, or re-push the
/// firmware target already in it. When the pigeon has a flock layer, or
/// removes a key, every key is listed with where its value comes from.
///
/// Re-push exists because a device bounds its FOTA retries on the shadow's
/// `target_version`, and that version only advances when `target_config`
/// changes (see `helpers::firmware_repush`). An operator who wants a device
/// to try the same image again would otherwise have to invent an unrelated
/// edit, or republish identical bytes under a new version string.
#[component]
fn ShadowInfo(
  pigeon_id: String,
  shadow: PigeonShadowView,
  can_change: bool,
  can_send_firmware: bool,
  on_saved: EventHandler<PigeonShadowView>,
) -> Element {
  let can_repush = can_send_firmware && firmware_repush::has_firmware_target(&shadow.target_config);
  let effective = shadow.target_config.clone();
  let pigeon_layer = shadow.pigeon_config.clone();
  let rows: Vec<(config_layers::LayerRow, &'static str)> =
    config_layers::layer_rows(&shadow.pigeon_config, &shadow.flock_config)
      .into_iter()
      .map(|row| {
        let badge = match row.source {
          KeySource::Flock | KeySource::Removed => "badge-ghost",
          KeySource::Pigeon => "badge-outline",
          KeySource::Override => "badge-outline badge-warning",
        };
        (row, badge)
      })
      .collect();
  let hand_back_pigeon_id = pigeon_id.clone();
  let show_layers = config_layers::has_layers(&shadow.pigeon_config, &shadow.flock_config);
  let mut handing_back: Signal<Option<String>> = use_signal(|| None);
  let mut hand_back_error: Signal<Option<String>> = use_signal(|| None);
  let mut is_repushing = use_signal(|| false);
  let mut repush_error: Signal<Option<String>> = use_signal(|| None);
  let mut repushed_version: Signal<Option<i32>> = use_signal(|| None);

  rsx! {
    div { class: "w-full flex flex-col justify-between gap-4 bg-base-100 p-6 rounded-box border border-base-content/10 shadow-sm",
      div { class: "flex flex-col md:flex-row gap-4 items-start md:justify-between md:px-4",
        h2 { class: "text-3xl font-bold ", "Shadow" }
        div { class: "flex flex-col items-stretch md:items-end gap-2",
          div { class: "flex flex-row gap-2",
            if can_repush {
              button {
                class: "btn btn-outline btn-secondary",
                disabled: is_repushing(),
                onclick: move |_| {
                    let pigeon_id = pigeon_id.clone();
                    let effective = effective.clone();
                    let pigeon_layer = pigeon_layer.clone();
                    async move {
                        is_repushing.set(true);
                        repush_error.set(None);
                        repushed_version.set(None);
                        match firmware_repush::repush_pigeon_layer(&effective, &pigeon_layer) {
                            Ok(target_config) => {
                                let req = PigeonShadowUpdateRequest {
                                    target_config,
                                };
                                match api::pigeons::update_shadow(&pigeon_id, &req).await {
                                    Ok(new_shadow) => {
                                        repushed_version.set(Some(new_shadow.target_version));
                                        on_saved.call(new_shadow);
                                    }
                                    Err(message) => repush_error.set(Some(message)),
                                }
                            }
                            Err(err) => repush_error.set(Some(err)),
                        }
                        is_repushing.set(false);
                    }
                },
                if is_repushing() {
                  span { class: "loading loading-spinner loading-xs" }
                } else {
                  "Re-push firmware"
                }
              }
            }
            if can_change {
              button {
                class: "btn btn-secondary",
                onclick: move |_| {
                    document::eval(r#"document.getElementById('edit_shadow_modal').showModal()"#);
                },
                "Edit"
              }
            }
          }
          if can_repush {
            p { class: "text-base-content/60 text-xs md:text-right md:max-w-xs",
              "Re-sends this same firmware target under a new target version, which reopens a device's FOTA attempt budget. Use it when a device has spent its attempts or has stopped retrying an update."
            }
          }
          if let Some(version) = repushed_version() {
            p { class: "text-success text-xs md:text-right",
              "Re-pushed. Target version is now {version}."
            }
          }
          if let Some(error) = repush_error() {
            p { class: "text-error text-xs md:text-right md:max-w-xs", "{error}" }
          }
        }
      }
      div { class: "flex flex-col md:flex-row justify-between items-stretch md:items-center gap-4",
        JsonViewer {
          json: shadow.target_config.clone(),
          title: "Target Config [Version: {shadow.target_version}]",
        }
        JsonViewer {
          json: shadow.current_config.clone(),
          title: "Current Config [Version: {shadow.current_version}]",
        }
      }
      if let Some(reason) = shadow.flock_apply_error.clone() {
        div { role: "alert", class: "alert alert-soft alert-warning",
          span {
            if reason == capsules::FLOCK_FIRMWARE_SKIPPED {
              "This pigeon skips its flock's firmware, which is built for another board. It takes the flock's other settings."
            } else {
              "This pigeon did not take its flock's newest config: {reason}. It keeps the config it had."
            }
          }
        }
      }
      if show_layers {
        div { class: "overflow-x-auto",
          table { class: "table table-sm",
            thead {
              tr {
                th { "Key" }
                th { "Value" }
                th { "Comes from" }
                th {}
              }
            }
            tbody {
              for (row, badge) in rows {
                tr { key: "{row.key}",
                  td { class: "font-mono", "{row.key}" }
                  td {
                    class: "font-mono break-all",
                    class: if row.source == KeySource::Removed { "line-through text-base-content/50" },
                    "{row.value}"
                  }
                  td {
                    span { class: "badge badge-sm whitespace-nowrap {badge}",
                      "{config_layers::source_label(row.source)}"
                    }
                  }
                  td { class: "text-right",
                    if can_change
                        && (can_send_firmware || !firmware_repush::is_firmware_key(&row.key))
                        && matches!(row.source, KeySource::Override | KeySource::Removed)
                    {
                      // Height not fixed: a narrow table squeezes this column and the label
                      // wraps, and it must stay inside the outline.
                      button {
                        class: "btn btn-outline btn-xs h-auto min-h-6 py-0.5",
                        disabled: handing_back().is_some(),
                        onclick: {
                            let key = row.key.clone();
                            let pigeon_id = hand_back_pigeon_id.clone();
                            let pigeon_layer = shadow.pigeon_config.clone();
                            move |_| {
                                let key = key.clone();
                                let pigeon_id = pigeon_id.clone();
                                let pigeon_layer = pigeon_layer.clone();
                                async move {
                                    handing_back.set(Some(key.clone()));
                                    hand_back_error.set(None);
                                    match config_layers::without_key(&pigeon_layer, &key) {
                                        Ok(target_config) => {
                                            let req = PigeonShadowUpdateRequest {
                                                target_config,
                                            };
                                            match api::pigeons::update_shadow(&pigeon_id, &req).await {
                                                Ok(new_shadow) => on_saved.call(new_shadow),
                                                Err(message) => hand_back_error.set(Some(message)),
                                            }
                                        }
                                        Err(err) => hand_back_error.set(Some(err)),
                                    }
                                    handing_back.set(None);
                                }
                            }
                        },
                        "Use the flock's value"
                      }
                    }
                  }
                }
              }
            }
          }
          if let Some(error) = hand_back_error() {
            p { class: "text-error text-xs", "{error}" }
          }
        }
      }
    }
  }
}

/// Remote diagnostic shell -- runs one command on the
/// device over its existing WebSocket channel and shows the result.
/// Rendered only for the pigeon's owner by `PigeonView` above; the caller
/// gate is a courtesy, dovecote's `is_owner` check on the route itself is
/// the actual security boundary (see the comment at that call site).
///
/// One request in flight at a time, matching the backend's own v1
/// constraint (a second concurrent `POST .../shell` for the same pigeon
/// 409s) -- `is_running` disables the form for the duration rather than
/// letting the user queue up a request that would just bounce.
#[component]
fn DiagnosticShell(pigeon_id: String) -> Element {
  let mut cmd = use_signal(String::new);
  let mut timeout_secs = use_signal(String::new);
  let mut is_running = use_signal(|| false);
  let mut outcome: Signal<Option<Result<ShellExecuteResponse, ShellError>>> = use_signal(|| None);

  rsx! {
    div { class: "flex flex-col justify-between items-stretch gap-4 bg-base-100 p-6 rounded-box border border-base-content/10 shadow-sm",
      div { class: "flex flex-row gap-2 items-center md:px-4",
        Icon { width: 22, height: 22, icon: LdTerminal }
        h2 { class: "text-3xl font-bold", "Diagnostic Shell" }
      }
      p { class: "text-xs text-base-content/60 md:px-4",
        "Runs a single command directly on the device over its existing connection. This is remote code execution on physical hardware by design, so use it for emergency debugging, not routine operation."
      }
      form {
        class: "flex flex-col md:flex-row gap-2 items-stretch md:items-end md:px-4",
        onsubmit: move |evt: FormEvent| {
            let pigeon_id = pigeon_id.clone();
            async move {
                evt.prevent_default();
                let command = cmd();
                if command.trim().is_empty() || is_running() {
                    return;
                }
                let timeout_ms = timeout_secs()
                    .trim()
                    .parse::<u32>()
                    .ok()
                    .map(|secs| secs.saturating_mul(1000));
                is_running.set(true);
                outcome.set(None);
                let result = api::pigeons::execute_shell(&pigeon_id, &command, timeout_ms).await;
                outcome.set(Some(result));
                is_running.set(false);
            }
        },
        div { class: "flex-1",
          label { class: "fieldset-legend text-xs font-semibold mb-1 block", "Command" }
          input {
            class: "input input-bordered w-full font-mono text-sm",
            r#type: "text",
            placeholder: "pigeon shadow",
            autocomplete: "off",
            disabled: is_running(),
            value: "{cmd}",
            oninput: move |e| cmd.set(e.value()),
          }
        }
        div { class: "w-full md:w-36",
          label { class: "fieldset-legend text-xs font-semibold mb-1 block",
            "Timeout (s, max 30)"
          }
          input {
            class: "input input-bordered w-full text-sm",
            r#type: "number",
            min: "1",
            max: "30",
            placeholder: "10",
            disabled: is_running(),
            value: "{timeout_secs}",
            oninput: move |e| timeout_secs.set(e.value()),
          }
        }
        button {
          class: "btn btn-primary",
          r#type: "submit",
          disabled: is_running() || cmd().trim().is_empty(),
          if is_running() {
            span { class: "loading loading-spinner loading-sm" }
          } else {
            "Run"
          }
        }
      }
      match outcome() {
        Some(Ok(res)) => rsx! {
          div { class: "flex flex-col gap-2 md:px-4",
            div { class: "flex flex-row items-center gap-2",
              span {
                class: "badge badge-sm",
                class: if res.exit_code == 0 { "badge-success" } else { "badge-error" },
                "exit code {res.exit_code}"
              }
              if res.truncated {
                span { class: "badge badge-sm badge-warning",
                  "output truncated, device buffer overflowed"
                }
              }
            }
            pre {
              class: "bg-base-200 rounded-box p-4 text-xs font-mono whitespace-pre-wrap break-all max-h-80 overflow-y-auto",
              "{res.output}"
            }
          }
        },
        Some(Err(err)) => rsx! {
          p { class: "text-error text-xs md:px-4", "⚠️ {err}" }
        },
        None => rsx! {},
      }
    }
  }
}

#[component]
fn AclInfo(acl: PigeonAcl) -> Element {
  let role = match acl.role.parse::<OrgRole>() {
    Ok(role) => role.label().to_string(),
    Err(_) => acl.role.clone(),
  };
  // An organization's pigeon answers with the organization's row, not the reader's own.
  let orgs = use_context::<crate::LocalSession>().orgs;
  let holder = if orgs.read().contains_key(&acl.entity_id) {
    "Your organization"
  } else {
    "You"
  };
  rsx! {
    div { class: "flex flex-col justify-between items-stretch gap-4 bg-base-100 p-6 rounded-box border border-base-content/10 shadow-sm",
      div { class: "flex flex-col items-start gap-4 sm:flex-row sm:items-center sm:justify-between md:px-4",
        h2 { class: "text-3xl font-bold ", "Access Control List" }
        button { class: "btn btn-disabled", "Edit" }
      }

      div { class: "overflow-x-auto",
        table { class: "table",
          thead {
            tr {
              th { "Entity ID" }
              th { "Role" }
            }
          }
          tbody {
            tr {
              // Gecko ignores the id's hyphens when it sizes this column, which
              // pushes the role badge out of the card; above sm there is room.
              td { class: "wrap-anywhere sm:break-normal",
                span { class: "mr-1 badge badge-outline badge-sm", "{holder}" }
                "{acl.entity_id}"
              }
              td {
                span {
                  class: "badge badge-outline whitespace-nowrap",
                  class: if acl.role == "owner" { "badge-primary" },
                  "{role}"
                }
              }
            }
          }
        }
      }
    }
  }
}

/// Edits this pigeon's own config layer, typed or loaded from a file, never
/// the merged `target_config`: saving that back would copy every flock key
/// into the pigeon's layer and pin it there. For a NIDD pigeon it counts the
/// bytes against the one downlink frame the whole config has to fit; the
/// server's 413 stays the authority.
#[component]
pub fn EditShadowModal(
  pigeon_id: String,
  mut pigeon_detail: Signal<Option<PigeonDetail>>,
) -> Element {
  let mut json_input = use_signal(|| {
    if let Some(detail) = pigeon_detail.read().as_ref() {
      detail.shadow.pigeon_config.to_pretty()
    } else {
      "{}".to_string()
    }
  });
  // The dialog stays mounted, so a layer changed elsewhere on the page (a key handed back to the
  // flock, a re-push) must reach the editor, or saving it would put the old layer back.
  let stored_layer = use_memo(move || {
    pigeon_detail
      .read()
      .as_ref()
      .map(|detail| detail.shadow.pigeon_config.clone())
  });
  use_effect(move || {
    if let Some(layer) = stored_layer() {
      json_input.set(layer.to_pretty());
    }
  });

  let mut error_msg = use_signal(|| Option::<String>::None);
  let mut submit_error = use_signal(|| Option::<String>::None);
  let mut is_saving = use_signal(|| false);
  let mut file_error = use_signal(|| Option::<String>::None);
  let mut loaded_file_name = use_signal(|| Option::<String>::None);

  let nidd = pigeon_detail
    .read()
    .as_ref()
    .is_some_and(|detail| matches!(detail.pigeon.connector, Connector::Nidd(_)));
  // What the device would be sent: the editor's layer merged with the flock's, which is what
  // both the NIDD frame and the device's own compiled cap are held to.
  let flock_config = pigeon_detail
    .read()
    .as_ref()
    .map(|detail| detail.shadow.flock_config.clone());
  let effective = flock_config
    .as_ref()
    .and_then(|flock| config_layers::preview(flock, &json_input.read()).ok());
  let inherits = flock_config
    .as_ref()
    .is_some_and(|flock| flock.to_string() != "{}");
  let effective_bytes = effective.as_ref().map(String::len);
  let config_bytes = nidd.then_some(effective_bytes).flatten();
  let oversize = config_bytes.is_some_and(|bytes| bytes > NIDD_MAX_TARGET_CONFIG_BYTES);
  let over_default =
    !nidd && effective_bytes.is_some_and(|bytes| bytes > DEVICE_DEFAULT_CONFIG_MAX);

  rsx! {
    dialog { class: "modal", id: "edit_shadow_modal",
      div { class: "modal-box relative max-w-2xl bg-base-100 shadow-xl p-6 border border-base-300 rounded-box",

        form { class: "absolute right-4 top-4", method: "dialog",
          button { class: "btn btn-sm btn-circle btn-ghost", "✕" }
        }

        div { class: "text-center text-xl font-medium mb-4 text-secondary",
          "Configure Pigeon Shadow"
        }

        form {
          onsubmit: move |evt: FormEvent| {
              let pigeon_id = pigeon_id.clone();
              let raw_str = json_input.read().clone();

              async move {
                  evt.prevent_default();

                  match serde_json::from_str::<serde_json::Value>(&raw_str) {
                      Ok(json_value) => {
                          error_msg.set(None);
                          submit_error.set(None);
                          is_saving.set(true);

                          let req = PigeonShadowUpdateRequest {
                              target_config: json_value,
                          };

                          match crate::api::pigeons::update_shadow(&pigeon_id, &req).await {
                              Ok(new_shadow) => {
                                  if let Some(detail) = pigeon_detail.write().as_mut() {
                                      detail.shadow = new_shadow;
                                  }
                                  is_saving.set(false);
                                  document::eval(
                                      r#"document.getElementById("edit_shadow_modal").close();"#,
                                  );
                              }
                              Err(message) => {
                                  is_saving.set(false);
                                  submit_error.set(Some(message));
                              }
                          }
                      }
                      Err(err) => {
                          error_msg.set(Some(format!("Invalid JSON payload: {}", err)));
                      }
                  }
              }
          },

          fieldset { class: "fieldset flex flex-col gap-4",
            div { class: "w-full",
              label { class: "fieldset-legend text-xs font-semibold mb-1 text-base-content/80",
                "Upload from a JSON file (optional)"
              }
              input {
                r#type: "file",
                accept: "application/json,.json",
                class: "file-input file-input-bordered file-input-sm w-full",
                onchange: move |evt: Event<FormData>| {
                    async move {
                        file_error.set(None);
                        loaded_file_name.set(None);
                        let Some(file) = evt.files().into_iter().next() else {
                            return;
                        };
                        if file.size() > MAX_CONFIG_UPLOAD_BYTES {
                            file_error
                                .set(
                                    Some(
                                        format!(
                                            "File is {} KB, which is over the {} KB limit.",
                                            file.size() / 1024,
                                            MAX_CONFIG_UPLOAD_BYTES / 1024,
                                        ),
                                    ),
                                );
                            return;
                        }
                        let text = match file.read_string().await {
                            Ok(text) => text,
                            Err(err) => {
                                file_error.set(Some(format!("Failed to read file: {err}")));
                                return;
                            }
                        };
                        match parse_config_upload(&text) {
                            Ok(pretty) => {
                                json_input.set(pretty);
                                error_msg.set(None);
                                loaded_file_name.set(Some(file.name()));
                            }
                            Err(err) => file_error.set(Some(err)),
                        }
                    }
                },
              }
              if let Some(name) = loaded_file_name.read().as_ref() {
                p { class: "text-xs text-success mt-1",
                  "Loaded \"{name}\" into the editor below. Review (or tweak) before saving."
                }
              }
              if let Some(err) = file_error.read().as_ref() {
                p { class: "text-error text-xs mt-1", "⚠️ {err}" }
              }
              p { class: "text-xs text-base-content/50 mt-1",
                "Keys your device firmware doesn't understand are ignored on-device."
              }
            }
            div { class: "w-full",
              label { class: "fieldset-legend text-xs font-semibold mb-1 text-base-content/80",
                "This pigeon's own config"
              }
              p { class: "text-xs text-base-content/60 mb-2",
                "Keys left out come from this pigeon's flock. Set a key to null to remove the flock's value for this pigeon."
              }

              textarea {
                class: format!(
                    "textarea textarea-bordered font-mono h-72 w-full text-sm p-4 bg-base-200 focus:outline-none transition-colors {}",
                    if error_msg.read().is_some() {
                        "textarea-error"
                    } else {
                        "focus:border-primary/50"
                    },
                ),
                name: "target_config",
                value: "{json_input}",
                placeholder: "{{\n  \"config\": true\n}}",
                oninput: move |e| {
                    json_input.set(e.value());

                    if serde_json::from_str::<serde_json::Value>(&e.value()).is_ok() {
                        error_msg.set(None);
                    } else if e.value().is_empty() {
                        error_msg.set(Some("Configuration cannot be empty.".to_string()));
                    }
                },
              }

              if inherits {
                if let Some(merged) = effective.as_ref() {
                  p { class: "text-xs text-base-content/60 mt-2", "Sent to the device, with the flock's keys:" }
                  pre { class: "text-xs font-mono bg-base-200 rounded p-2 whitespace-pre-wrap break-all",
                    "{merged}"
                  }
                }
              }
              if let Some(bytes) = config_bytes {
                p {
                  class: "text-xs mt-1",
                  class: if oversize { "text-error" } else { "text-base-content/60" },
                  "{bytes} of {NIDD_MAX_TARGET_CONFIG_BYTES} bytes"
                  if oversize {
                    ". One NIDD downlink frame carries the whole config, so trim it to save."
                  }
                }
              }
              if over_default {
                p { class: "text-xs mt-1 text-base-content/70",
                  "{effective_bytes.unwrap_or_default()} bytes. A device built with the default {DEVICE_DEFAULT_CONFIG_MAX}-byte config cap refuses a config this size."
                }
              }
              // Not a daisyUI .label: it is white-space: nowrap, so the sentence
              // sets the modal's minimum width and runs off a phone screen.
              if let Some(err) = error_msg.read().as_ref() {
                p { class: "text-error text-sm mt-1", "⚠️ {err}" }
              }
              if let Some(err) = submit_error.read().as_ref() {
                p { class: "text-error text-sm mt-1", "⚠️ {err}" }
              }
            }
          }

          div { class: "mt-6 flex items-center justify-end gap-3",
            form { method: "dialog",
              button { class: "btn btn-ghost btn-sm sm:btn-md", "Cancel" }
            }
            button {
              class: "btn btn-primary shadow-md min-w-[120px]",
              r#type: "submit",
              disabled: error_msg.read().is_some() || is_saving() || oversize,
              if is_saving() {
                span { class: "loading loading-spinner loading-sm" }
              } else {
                "Save Changes"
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

/// GitHub-style destructive confirmation: the delete button stays disabled
/// until the user types the pigeon's own name (or, if it has none, its id)
/// back exactly. Rendered conditionally by the caller rather than toggled
/// via a native `<dialog>`, so each open remounts this component and the
/// typed confirmation always starts blank — a stale, already-matching
/// value can't linger across an open/cancel/reopen cycle.
#[component]
fn DeletePigeonModal(
  flock_id: Uuid,
  pigeon_id: String,
  confirm_value: String,
  on_close: EventHandler<()>,
) -> Element {
  let nav = use_navigator();
  let mut local_session = use_context::<crate::LocalSession>();
  let mut input_value = use_signal(String::new);
  let mut is_deleting = use_signal(|| false);
  let mut error_msg = use_signal(|| Option::<String>::None);
  let is_confirmed = input_value() == confirm_value;

  rsx! {
    div {
      class: "modal modal-open",
      role: "dialog",
      "aria-modal": "true",
      "aria-labelledby": "delete_pigeon_title",
      onkeydown: move |e| {
          if e.key() == Key::Escape && !is_deleting() {
              on_close.call(());
          }
      },
      div { class: "modal-box relative max-w-sm",
        button {
          class: "btn btn-sm btn-circle btn-ghost absolute inset-e-2 top-2",
          r#type: "button",
          disabled: is_deleting(),
          onclick: move |_| on_close.call(()),
          Icon { icon: LdX, title: "close" }
        }
        h3 { class: "text-lg font-bold text-error", id: "delete_pigeon_title", "Delete Pigeon" }
        p { class: "py-4 text-sm text-base-content/80",
          "This permanently deletes the pigeon and revokes its device credentials. "
          strong { "This cannot be undone." }
        }
        label { class: "fieldset-legend text-xs font-semibold mb-1 block",
          "Type "
          span { class: "font-mono bg-base-200 rounded px-1", "{confirm_value}" }
          " to confirm"
        }
        input {
          class: "input input-bordered w-full text-sm font-mono",
          r#type: "text",
          autocomplete: "off",
          disabled: is_deleting(),
          value: "{input_value}",
          oninput: move |e| input_value.set(e.value()),
          onmounted: move |e| async move {
              let _ = e.set_focus(true).await;
          },
        }
        if let Some(err) = error_msg.read().as_ref() {
          p { class: "text-error text-xs mt-2", "⚠️ {err}" }
        }
        div { class: "modal-action",
          button {
            class: "btn btn-ghost",
            disabled: is_deleting(),
            onclick: move |_| on_close.call(()),
            "Cancel"
          }
          button {
            class: "btn btn-error",
            disabled: !is_confirmed || is_deleting(),
            onclick: move |_| {
                let pigeon_id = pigeon_id.clone();
                async move {
                    is_deleting.set(true);
                    error_msg.set(None);
                    if api::pigeons::delete(&pigeon_id).await.is_some() {
                        if let Some(flock) = local_session.flocks.write().get_mut(&flock_id) {
                            flock.pigeon_ids.retain(|id| id != &pigeon_id);
                        }
                        nav.replace(Route::Pigeons { flock_id });
                    } else {
                        is_deleting.set(false);
                        error_msg
                            .set(
                                Some(
                                    "Failed to delete pigeon. Please try again.".to_string(),
                                ),
                            );
                    }
                }
            },
            if is_deleting() {
              span { class: "loading loading-spinner loading-sm" }
            } else {
              "Delete Pigeon"
            }
          }
        }
      }
    }
  }
}

#[component]
fn UpdatePigeonModal(pigeon: Pigeon, can_tag_board: bool) -> Element {
  let mut is_saving = use_signal(|| false);
  let mut submit_error = use_signal(|| Option::<String>::None);

  rsx! {
    dialog { class: "modal", id: "update_pigeon_modal",
      div { class: "modal-box relative max-w-xs md:max-w-sm",
        form { class: "absolute inset-e-2 top-2", method: "dialog",
          button { class: "btn btn-sm btn-circle btn-ghost",
            Icon { icon: LdX, title: "close" }
          }
        }
        div { class: "text-center text-xl font-medium mb-4", "Update Pigeon" }

        form {
          onsubmit: move |evt: FormEvent| {
              let pigeon_id = pigeon.id.to_owned();
              async move {
                  evt.prevent_default();
                  let mut pur = PigeonUpdateRequest::default();

                  for (key, val) in evt.values() {
                      if let FormValue::Text(val) = val {
                          match key.as_str() {
                              "name" => {
                                  pur.name = if !val.is_empty() { Some(val) } else { None };
                              }
                              "serial" => {
                                  pur.serial = if !val.is_empty() { Some(val) } else { None };
                              }
                              "tags" => {
                                  pur.tags = if !val.is_empty() { Some(val) } else { None };
                              }
                              "board" => {
                                  pur.board = if !val.is_empty() { Some(val) } else { None };
                              }
                              _ => {}
                          }
                      }
                  }

                  is_saving.set(true);
                  submit_error.set(None);
                  if api::pigeons::update(&pigeon_id, &pur).await.is_some() {
                      is_saving.set(false);
                      document::eval(
                          r#"document.getElementById("update_pigeon_modal").close();"#,
                      );
                  } else {
                      is_saving.set(false);
                      submit_error.set(
                          Some("Failed to update pigeon. Please try again.".to_string()),
                      );
                  }
              }
          },

          fieldset { class: "fieldset flex flex-col gap-4",
            div {
              label { class: "fieldset-legend text-xs font-semibold mb-1",
                "Name"
              }
              input {
                class: "input input-bordered w-full text-sm",
                name: "name",
                placeholder: "e.g., Sensor Node Alpha",
                r#type: "text",
                value: pigeon.name.as_deref().unwrap_or(""),
              }
            }
            div {
              label { class: "fieldset-legend text-xs font-semibold mb-1",
                "Serial Number"
              }
              input {
                class: "input input-bordered w-full text-sm",
                name: "serial",
                placeholder: "e.g., SN-12345",
                r#type: "text",
                value: pigeon.serial.as_deref().unwrap_or(""),
              }
            }
            div {
              label { class: "fieldset-legend text-xs font-semibold mb-1",
                "Tags"
              }
              input {
                class: "input input-bordered w-full text-sm",
                name: "tags",
                placeholder: "e.g., Sensor",
                r#type: "text",
                value: pigeon.tags.as_deref().unwrap_or(""),
              }
            }
            div {
              label { class: "fieldset-legend text-xs font-semibold mb-1",
                "Board"
              }
              input {
                class: "input input-bordered w-full text-sm font-mono",
                name: "board",
                list: BOARD_DATALIST_ID,
                placeholder: "e.g., circuitdojo_feather/nrf9160/ns",
                r#type: "text",
                autocomplete: "off",
                disabled: !can_tag_board,
                value: pigeon.board.as_deref().unwrap_or(""),
              }
              p { class: "text-xs text-base-content/60 mt-1",
                if can_tag_board {
                  "Required to assign firmware; it must match the image's own board exactly. Clearing this field won't unset an already-tagged board."
                } else {
                  "Only an owner or admin changes the board."
                }
              }
            }
          }
          if let Some(err) = submit_error.read().as_ref() {
            p { class: "text-error text-xs mt-2", "⚠️ {err}" }
          }
          div { class: "mt-6 flex items-center justify-end",
            button {
              class: "btn btn-primary w-full",
              r#type: "submit",
              disabled: is_saving(),
              if is_saving() {
                span { class: "loading loading-spinner loading-sm" }
              } else {
                "Update Pigeon"
              }
            }
          }
        }
      }
      form { class: "modal-backdrop", method: "dialog",
        button { "close" }
      }
      BoardDatalist {}
    }
  }
}
