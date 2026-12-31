use crate::api;
use crate::components::{BOARD_DATALIST_ID, BoardDatalist};
use capsules::{
  FirmwareImage, FirmwareTarget, JsonString, PigeonShadowUpdateRequest, PigeonShadowView,
};
use dioxus::prelude::*;
use dioxus_free_icons::Icon;
use dioxus_free_icons::icons::ld_icons::LdX;
use uuid::Uuid;

const KB: u64 = 1000;
const MB: u64 = 1000 * KB;

/// A size for display, in the decimal units `capsules::MAX_FIRMWARE_BYTES` is counted in.
fn format_bytes(len: i64) -> String {
  let len = len.max(0) as u64;
  if len < KB {
    format!("{len} B")
  } else if len < MB {
    format!("{:.1} KB", len as f64 / KB as f64)
  } else {
    format!("{:.1} MB", len as f64 / MB as f64)
  }
}

/// Why a file of `size` bytes cannot be uploaded, or `None` when it fits the cap. The size
/// rounds up, so a file just over the cap never reads as the cap itself.
fn over_limit_text(size: u64) -> Option<String> {
  const CAP: u64 = capsules::MAX_FIRMWARE_BYTES as u64;
  const HEAD: &str = "File is ";
  const OVER: &str = " MB, which is over the ";
  const TAIL: &str = " MB limit.";
  if size <= CAP {
    return None;
  }
  let size_mb = size.div_ceil(MB).to_string();
  let cap_mb = (CAP / MB).to_string();
  let mut text =
    String::with_capacity(HEAD.len() + size_mb.len() + OVER.len() + cap_mb.len() + TAIL.len());
  text.push_str(HEAD);
  text.push_str(&size_mb);
  text.push_str(OVER);
  text.push_str(&cap_mb);
  text.push_str(TAIL);
  Some(text)
}

/// Pulls `target_config.firmware`/`current_config.firmware`
/// (`capsules::FirmwareTarget`) out of a shadow's `JsonString`
/// field for display -- `None` covers both "not valid JSON" (shouldn't
/// happen for a config this dashboard itself wrote) and "no `firmware` key
/// set yet" (the common case for any pigeon that predates FOTA or has
/// never been assigned an image). Pure and synchronous so it's
/// unit-testable without a wasm target, same rationale as
/// `parse_config_upload` in helpers/config_layers.rs.
fn extract_firmware_target(config: &JsonString) -> Option<FirmwareTarget> {
  let value: serde_json::Value = serde_json::from_str(&config.to_string()).ok()?;
  let firmware = value.get("firmware")?.clone();
  serde_json::from_value(firmware).ok()
}

/// Fail-closed board/geometry compatibility check, mirrored client-side
/// from dovecote's own `check_firmware_board_compat`
/// (`objects/pigeons.rs`) -- both sides must be set AND equal; an unset
/// pigeon board, an unset/untagged image board, or an explicit mismatch
/// are all incompatible, not a free pass. This is a courtesy that avoids
/// the round trip for the common case and lets the Assign button explain
/// itself instead of failing with a bare 400 -- dovecote still enforces
/// the real check server-side regardless, so this being wrong in some edge
/// case (e.g. stale client state) can't itself cause an incorrect
/// assignment, only an avoidable failed request. A binding to one pigeon
/// is not mirrored here: the server sends this pigeon no row bound to
/// another, and refuses one if it is assigned anyway.
fn boards_compatible(pigeon_board: Option<&str>, image_board: Option<&str>) -> bool {
  match (pigeon_board, image_board) {
    (Some(p), Some(i)) => p == i,
    _ => false,
  }
}

/// Merges a `firmware` key into a pigeon's own config layer -- firmware
/// assignment reuses the shadow PUT route rather than a dedicated endpoint
/// (docs/api.md's "Shadow" section). dovecote's `PUT /pigeons/:id/shadow`
/// replaces `target_config` wholesale
/// (see `objects/pigeons.rs::update_shadow`) rather than merging
/// server-side, so the merge has to happen here before sending the full
/// object back -- naively sending just `{"firmware": {...}}` would silently
/// wipe out any other keys (e.g. `telemetry_interval`) already targeted.
/// Errors if the existing `target_config` isn't a JSON object, which
/// shouldn't happen given `EditShadowModal`'s own object-only validation
/// but is checked explicitly rather than assumed.
fn merge_firmware_target(
  config: &JsonString,
  target: &FirmwareTarget,
) -> Result<serde_json::Value, String> {
  let mut value: serde_json::Value = serde_json::from_str(&config.to_string()).map_err(|err| {
    format!("Existing shadow target_config isn't valid JSON, can't merge firmware: {err}")
  })?;
  let obj = value
    .as_object_mut()
    .ok_or_else(|| "Existing shadow target_config isn't a JSON object.".to_string())?;
  let firmware_value = serde_json::to_value(target)
    .map_err(|err| format!("Failed to serialize firmware target: {err}"))?;
  obj.insert("firmware".to_string(), firmware_value);
  Ok(value)
}

/// Whether `image` carries a binding to this pigeon, which the row shows as a
/// "This pigeon only" badge.
fn bound_here(image: &FirmwareImage, pigeon_id: &str) -> bool {
  image.bound_pigeon_id.as_deref() == Some(pigeon_id)
}

/// The inline confirm for binding an unbound image to this pigeon: names the
/// image by its version and sha256 prefix, and says the binding is for good.
fn bind_confirm_text(version: &str, short_sha: &str) -> String {
  const HEAD: &str = "Bind image ";
  const SHA: &str = " (sha256 ";
  const TAIL: &str = ") to this pigeon only? A binding cannot be undone: no other pigeon can \
                      then be assigned it or download it.";
  let mut text =
    String::with_capacity(HEAD.len() + version.len() + SHA.len() + short_sha.len() + TAIL.len());
  text.push_str(HEAD);
  text.push_str(version);
  text.push_str(SHA);
  text.push_str(short_sha);
  text.push_str(TAIL);
  text
}

/// The inline confirm for deleting an image from the flock's catalog.
fn delete_confirm_text(version: &str, short_sha: &str) -> String {
  const HEAD: &str = "Delete ";
  const TAIL: &str = ") from the flock's catalog?";
  let mut text =
    String::with_capacity(HEAD.len() + version.len() + 2 + short_sha.len() + TAIL.len());
  text.push_str(HEAD);
  text.push_str(version);
  text.push_str(" (");
  text.push_str(short_sha);
  text.push_str(TAIL);
  text
}

/// Whether a row offers "Bind to this pigeon": unbound, and assignable to this pigeon by board.
/// A bound image of another board could never be assigned to any pigeon.
fn offers_bind(image: &FirmwareImage, pigeon_board: Option<&str>) -> bool {
  image.bound_pigeon_id.is_none() && boards_compatible(pigeon_board, image.board.as_deref())
}

/// Why this pigeon's page offers no Delete for an image, if it does not: the
/// image is this pigeon's assigned target (the server refuses it too), or the
/// image its device reports running, whose bytes a rollback would need again.
fn delete_blocked(
  sha256: &str,
  target: Option<&FirmwareTarget>,
  current: Option<&FirmwareTarget>,
) -> Option<&'static str> {
  if target.is_some_and(|t| t.sha256 == sha256) {
    return Some("This pigeon's assigned target; assign another image before deleting it.");
  }
  if current.is_some_and(|c| c.sha256 == sha256) {
    return Some(
      "This pigeon runs this image; rolling back to it after a delete needs a re-upload.",
    );
  }
  None
}

/// Owner-gated firmware upload + per-pigeon assignment. Rendered
/// conditionally by the caller rather than a native `<dialog>`, per the
/// reset-sensitive modal pattern in CLAUDE.md: the selected file,
/// computed hash, and version label must never linger across an
/// open/cancel/reopen cycle.
///
/// Upload targets the flock (`api::firmware::upload`, `POST
/// /flocks/:flock_id/firmware`) since firmware images are catalogued
/// per-flock, not per-pigeon (`capsules::FirmwareImage`'s doc comment) --
/// this pigeon's own "Upload Firmware" button is just a convenient place to
/// reach the flock's catalog from. An upload is bound to this pigeon by
/// default, since an image built with its token belongs to it alone. The list
/// is this pigeon's own (`api::firmware::list_for_pigeon`): the flock's
/// unbound images and those bound to it, never another pigeon's. An unbound
/// row of this pigeon's board offers "Bind to this pigeon" (`api::firmware::bind`)
/// after a confirm and takes the bound row from the response. Delete removes a
/// row from the flock's catalog after a confirm and drops it from the local
/// list. Each confirm, and the error that may follow it, is a row under the
/// image's. The list is never read again to confirm a write (Hyperdrive's
/// cache could answer the old one). Assignment goes through the existing
/// shadow `PUT` (`api::pigeons::update_shadow`) with a merged
/// `target_config.firmware` -- there is no separate "assign firmware"
/// endpoint. `dovecote` never trusts a
/// client-supplied hash for the upload itself (`size`/`sha256` are always
/// server-computed), so the client-side `helpers::sha256_hex` result here
/// is a display/sanity-check value only, compared against the server's
/// response after upload. The picked `File` is both the hash's input and the
/// request body, so the browser reads the image and it never enters wasm memory.
#[component]
pub fn FirmwareModal(
  flock_id: Uuid,
  pigeon_id: String,
  pigeon_board: Option<String>,
  shadow: PigeonShadowView,
  on_close: EventHandler<()>,
  on_assigned: EventHandler<PigeonShadowView>,
) -> Element {
  let current_target = extract_firmware_target(&shadow.current_config);
  let target_target = extract_firmware_target(&shadow.target_config);
  // The assignment goes into this pigeon's own layer: merging into the
  // effective `target_config` would pin every key it inherits from its flock.
  let base_target_config = shadow.pigeon_config.clone();

  let mut images: Signal<Option<Vec<FirmwareImage>>> = use_signal(|| None);
  let mut images_error = use_signal(|| false);

  let list_pigeon_id = pigeon_id.clone();
  use_resource(move || {
    let pigeon_id = list_pigeon_id.clone();
    async move {
      match api::firmware::list_for_pigeon(&pigeon_id).await {
        Some(list) => images.set(Some(list)),
        None => images_error.set(true),
      }
    }
  });

  let mut selected_file: Signal<Option<web_sys::File>> = use_signal(|| None);
  // `None` beside a selected file means its hash is still being taken.
  let mut selected_hash = use_signal(|| Option::<String>::None);
  let mut file_error = use_signal(|| Option::<String>::None);
  let mut version_input = use_signal(String::new);
  let mut board_input = use_signal(String::new);
  let mut is_uploading = use_signal(|| false);
  let mut upload_error = use_signal(|| Option::<String>::None);
  let mut upload_result: Signal<Option<FirmwareImage>> = use_signal(|| None);
  // Checked by default: an image built with this pigeon's token is this pigeon's alone.
  let mut bind_to_pigeon = use_signal(|| true);

  let mut assigning_id: Signal<Option<Uuid>> = use_signal(|| None);
  let mut assign_error = use_signal(|| Option::<String>::None);

  let mut confirming_delete: Signal<Option<Uuid>> = use_signal(|| None);
  let mut deleting_id: Signal<Option<Uuid>> = use_signal(|| None);
  // Which row an error is about, so it shows there once the confirm closes.
  let mut delete_error: Signal<Option<(Uuid, String)>> = use_signal(|| None);

  let mut confirming_bind: Signal<Option<Uuid>> = use_signal(|| None);
  let mut binding_id: Signal<Option<Uuid>> = use_signal(|| None);
  let mut bind_error: Signal<Option<(Uuid, String)>> = use_signal(|| None);

  rsx! {
    div {
      class: "modal modal-open",
      role: "dialog",
      "aria-modal": "true",
      "aria-labelledby": "firmware_modal_title",
      onkeydown: move |e| {
          if e.key() == Key::Escape {
              on_close.call(());
          }
      },
      // Wide enough, from a laptop window down to 800 px, for a firmware row's widest
      // cells side by side: its longest set of buttons beside a board name, size and sha256.
      div { class: "modal-box relative w-full max-w-4xl",
        button {
          class: "btn btn-sm btn-circle btn-ghost absolute inset-e-2 top-2",
          r#type: "button",
          onclick: move |_| on_close.call(()),
          Icon { icon: LdX, title: "close" }
        }
        h3 { class: "text-lg font-bold", id: "firmware_modal_title", "Firmware" }

        div { class: "overflow-x-auto mt-3",
          table { class: "table table-sm",
            tbody {
              tr {
                th { "Current (device-reported)" }
                td { class: "font-mono text-sm wrap-anywhere sm:break-normal",
                  match &current_target {
                    Some(t) => rsx! {
                      "{t.version}"
                    },
                    None => rsx! {
                      span { class: "text-base-content/50 italic", "none reported" }
                    },
                  }
                }
              }
              tr {
                th { "Target (assigned)" }
                td { class: "font-mono text-sm wrap-anywhere sm:break-normal",
                  match &target_target {
                    Some(t) => rsx! {
                      "{t.version}"
                    },
                    None => rsx! {
                      span { class: "text-base-content/50 italic", "none assigned" }
                    },
                  }
                }
              }
              tr {
                th { "This pigeon's board" }
                td { class: "font-mono text-sm wrap-anywhere sm:break-normal",
                  match pigeon_board.as_deref() {
                    Some(board) => rsx! {
                      "{board}"
                    },
                    None => rsx! {
                      span { class: "text-warning italic",
                        "untagged, set via the pigeon's Edit button before assigning firmware"
                      }
                    },
                  }
                }
              }
            }
          }
        }

        div { class: "divider text-xs", "Upload a new image" }

        fieldset { class: "fieldset flex flex-col gap-3",
          div {
            label { class: "fieldset-legend text-xs font-semibold mb-1", "Firmware file" }
            input {
              r#type: "file",
              class: "file-input file-input-bordered file-input-sm w-full",
              disabled: is_uploading(),
              onchange: move |evt: Event<FormData>| {
                  async move {
                      file_error.set(None);
                      selected_file.set(None);
                      selected_hash.set(None);
                      upload_result.set(None);
                      upload_error.set(None);
                      let Some(picked) = evt.files().into_iter().next() else {
                          return;
                      };
                      if let Some(text) = over_limit_text(picked.size()) {
                          file_error.set(Some(text));
                          return;
                      }
                      let Some(file) = picked.inner().downcast_ref::<web_sys::File>().cloned()
                      else {
                          file_error.set(Some("Failed to read file.".to_string()));
                          return;
                      };
                      // Set before the hash, so the file shows as hashing meanwhile.
                      selected_file.set(Some(file.clone()));
                      let hash = crate::helpers::sha256_hex(&file).await;
                      // A file picked meanwhile owns the form by now.
                      if selected_file.read().as_ref() != Some(&file) {
                          return;
                      }
                      let Some(hash) = hash else {
                          selected_file.set(None);
                          file_error.set(Some("Failed to hash the file in-browser.".to_string()));
                          return;
                      };
                      selected_hash.set(Some(hash));
                  }
              },
            }
            if let Some(err) = file_error.read().as_ref() {
              p { class: "text-error text-xs mt-1", "⚠️ {err}" }
            }
          }

          if let Some(file) = selected_file.read().as_ref() {
            div { class: "text-xs font-mono bg-base-200 rounded p-2 flex flex-col gap-1",
              div { "{file.name()}, {file.size() as u64} bytes" }
              if let Some(hash) = selected_hash.read().as_ref() {
                div { class: "break-all", "sha256: {hash}" }
              } else {
                div { class: "flex items-center gap-2",
                  span { class: "loading loading-spinner loading-xs" }
                  "Hashing..."
                }
              }
            }
          }

          div {
            label { class: "fieldset-legend text-xs font-semibold mb-1", "Version label" }
            input {
              class: "input input-bordered input-sm w-full text-sm font-mono",
              r#type: "text",
              placeholder: "e.g., 0.1.0+0",
              value: "{version_input}",
              oninput: move |e| version_input.set(e.value()),
            }
          }

          div {
            label { class: "fieldset-legend text-xs font-semibold mb-1", "Board (required)" }
            input {
              class: "input input-bordered input-sm w-full text-sm font-mono",
              r#type: "text",
              list: BOARD_DATALIST_ID,
              autocomplete: "off",
              placeholder: "e.g., circuitdojo_feather/nrf9160/ns",
              value: "{board_input}",
              oninput: move |e| board_input.set(e.value()),
            }
            p { class: "text-xs text-base-content/60 mt-1",
              "The exact CONFIG_BOARD_TARGET this image was built for. Dovecote rejects the upload without it, and won't assign this image to a pigeon whose own board doesn't match exactly."
            }
          }

          div {
            // daisyUI's `label` does not wrap, and a fieldset is never narrower than its
            // widest line, so unwrapped this text widens the form past a phone-width modal.
            label { class: "label cursor-pointer justify-start gap-2 whitespace-normal",
              input {
                r#type: "checkbox",
                class: "checkbox checkbox-sm",
                checked: bind_to_pigeon(),
                onchange: move |evt: Event<FormData>| bind_to_pigeon.set(evt.checked()),
              }
              span { class: "text-sm", "Built for this pigeon only (its credentials are in the image)" }
            }
            p { class: "text-xs text-base-content/60 mt-1",
              "A binding cannot be undone: only this pigeon can be assigned the image or download it. To change it, delete the image and upload it again."
            }
          }

          if let Some(err) = upload_error.read().as_ref() {
            p { class: "text-error text-xs", "⚠️ {err}" }
          }

          if let Some(image) = upload_result.read().as_ref() {
            {
                let hash_matches = selected_hash.read().as_deref() == Some(image.sha256.as_str());
                rsx! {
                  p {
                    class: if hash_matches { "text-success text-xs" } else { "text-warning text-xs" },
                    if hash_matches {
                      "Uploaded. The server sha256 matches the client-computed hash."
                    } else {
                      "Uploaded, but the server's sha256 didn't match the client-computed hash. Re-check the file."
                    }
                  }
                }
            }
          }

          button {
            class: "btn btn-primary btn-sm self-start",
            disabled: selected_hash.read().is_none() || version_input.read().trim().is_empty()
                || board_input.read().trim().is_empty() || is_uploading(),
            onclick: {
                let pigeon_id = pigeon_id.clone();
                move |_| {
                    let file = selected_file.read().clone();
                    let version = version_input.read().trim().to_string();
                    let board = board_input.read().trim().to_string();
                    let bound = bind_to_pigeon().then(|| pigeon_id.clone());
                    async move {
                        let Some(file) = file else {
                            return;
                        };
                        is_uploading.set(true);
                        upload_error.set(None);
                        match api::firmware::upload(
                                flock_id,
                                &version,
                                &board,
                                bound.as_deref(),
                                &file,
                            )
                            .await
                        {
                            Ok(image) => {
                                is_uploading.set(false);
                                upload_result.set(Some(image.clone()));
                                if let Some(list) = images.write().as_mut() {
                                    list.retain(|existing| existing.sha256 != image.sha256);
                                    list.insert(0, image);
                                }
                            }
                            Err(message) => {
                                is_uploading.set(false);
                                upload_error.set(Some(message));
                            }
                        }
                    }
                }
            },
            if is_uploading() {
              span { class: "loading loading-spinner loading-xs" }
            } else {
              "Upload"
            }
          }
        }

        div { class: "divider text-xs", "Assign to this pigeon" }

        if let Some(err) = assign_error.read().as_ref() {
          p { class: "text-error text-xs mb-2", "⚠️ {err}" }
        }

        match images.read().clone() {
          None if !images_error() => rsx! {
            div { class: "loading loading-spinner text-primary loading-sm" }
          },
          None => rsx! {
            p { class: "text-error text-xs", "Failed to load this pigeon's firmware." }
          },
          Some(list) if list.is_empty() => rsx! {
            p { class: "text-base-content/50 italic text-sm", "No firmware for this pigeon yet." }
          },
          Some(list) => rsx! {
            div { class: "overflow-x-auto @container",
              // The narrower cell padding is part of that fit.
              table { class: "table table-xs",
                thead {
                  tr {
                    th { "Version" }
                    th { "Board" }
                    th { "Size" }
                    th { "sha256" }
                    th {}
                  }
                }
                tbody {
                  for image in list {
                    {
                        let image_id = image.id;
                        let is_current_target = target_target
                            .as_ref()
                            .map(|t| t.sha256 == image.sha256)
                            .unwrap_or(false);
                        let boards_match = boards_compatible(
                            pigeon_board.as_deref(),
                            image.board.as_deref(),
                        );
                        let pigeon_id = pigeon_id.clone();
                        let base_target_config = base_target_config.clone();
                        let target = FirmwareTarget {
                            version: image.version.clone(),
                            size: image.size,
                            sha256: image.sha256.clone(),
                        };
                        let short_sha = image.sha256.chars().take(12).collect::<String>();
                        let is_bound_here = bound_here(&image, &pigeon_id);
                        let can_bind = offers_bind(&image, pigeon_board.as_deref());
                        let blocked = delete_blocked(
                            &image.sha256,
                            target_target.as_ref(),
                            current_target.as_ref(),
                        );
                        let delete_title = blocked
                            .unwrap_or("Delete this image from the flock's catalog");
                        let bind_question = (confirming_bind() == Some(image_id))
                            .then(|| bind_confirm_text(&image.version, &short_sha));
                        let delete_question = (confirming_delete() == Some(image_id))
                            .then(|| delete_confirm_text(&image.version, &short_sha));
                        let row_error = [delete_error(), bind_error()]
                            .into_iter()
                            .flatten()
                            .find(|(id, _)| *id == image_id)
                            .map(|(_, err)| err);
                        let bind_pigeon_id = pigeon_id.clone();
                        rsx! {
                          tr {
                            td {
                              class: "font-mono text-xs wrap-anywhere sm:break-normal",
                              // The badge goes under the version, so it sits the same in every
                              // row whatever the column's width.
                              div { class: "flex flex-col items-start gap-1",
                                span { "{image.version}" }
                                if is_bound_here {
                                  // A badge keeps its height, so text wrapped to a narrow column
                                  // would spill out of it; the column keeps the badge's width.
                                  span {
                                    class: "badge badge-info badge-xs font-sans whitespace-nowrap",
                                    title: "Built for this pigeon only: no other pigeon can be assigned or download it.",
                                    "This pigeon only"
                                  }
                                }
                              }
                            }
                            td { class: "font-mono text-xs wrap-anywhere sm:break-normal",
                              match image.board.as_deref() {
                                // A board name may wrap after its slashes, so the badge's width
                                // in the first column does not push the actions out of the modal.
                                Some(board) => rsx! {
                                  for part in board.split_inclusive('/') {
                                    "{part}"
                                    wbr {}
                                  }
                                },
                                None => rsx! {
                                  span { class: "text-base-content/50 italic", "untagged" }
                                },
                              }
                            }
                            // Short and of known length: kept whole, as the list scrolls sideways
                            // at phone width rather than break them.
                            td { class: "font-mono text-xs whitespace-nowrap",
                              "{format_bytes(image.size)}"
                            }
                            td { class: "font-mono text-xs whitespace-nowrap", "{short_sha}…" }
                            td {
                              div { class: "flex flex-col items-end gap-1",
                                // The buttons share one line and the notes go under them, so a
                                // note's text never pushes a button aside.
                                div { class: "flex gap-1",
                                  button {
                                    class: "btn btn-outline btn-xs",
                                    disabled: is_current_target || !boards_match
                                        || assigning_id() == Some(image_id),
                                    title: if !boards_match && !is_current_target {
                                        "This pigeon's board and this image's board must both be set and match exactly before it can be assigned."
                                    },
                                    onclick: move |_| {
                                        let pigeon_id = pigeon_id.clone();
                                        let target = target.clone();
                                        let base_target_config = base_target_config.clone();
                                        async move {
                                            assigning_id.set(Some(image_id));
                                            assign_error.set(None);
                                            let merged =
                                                merge_firmware_target(&base_target_config, &target);
                                            match merged {
                                                Ok(merged) => {
                                                    let req = PigeonShadowUpdateRequest {
                                                        target_config: merged,
                                                    };
                                                    let updated =
                                                        api::pigeons::update_shadow(&pigeon_id, &req)
                                                            .await;
                                                    match updated {
                                                        Ok(new_shadow) => {
                                                            assigning_id.set(None);
                                                            on_assigned.call(new_shadow);
                                                            on_close.call(());
                                                        }
                                                        Err(message) => {
                                                            assigning_id.set(None);
                                                            assign_error.set(Some(message));
                                                        }
                                                    }
                                                }
                                                Err(err) => {
                                                    assigning_id.set(None);
                                                    assign_error.set(Some(err));
                                                }
                                            }
                                        }
                                    },
                                    if assigning_id() == Some(image_id) {
                                      span { class: "loading loading-spinner loading-xs" }
                                    } else if is_current_target {
                                      "Assigned"
                                    } else {
                                      "Assign"
                                    }
                                  }
                                  if can_bind {
                                    // A btn keeps its height, so a wrapped label would draw over
                                    // its neighbours; the list scrolls sideways instead.
                                    button {
                                      class: "btn btn-ghost btn-xs whitespace-nowrap",
                                      r#type: "button",
                                      title: "Only this pigeon can then be assigned or download this image.",
                                      onclick: move |_| {
                                          bind_error.set(None);
                                          delete_error.set(None);
                                          confirming_delete.set(None);
                                          confirming_bind.set(Some(image_id));
                                      },
                                      "Bind to this pigeon"
                                    }
                                  }
                                  button {
                                    class: "btn btn-ghost btn-xs text-error",
                                    r#type: "button",
                                    disabled: blocked.is_some(),
                                    title: delete_title,
                                    onclick: move |_| {
                                        delete_error.set(None);
                                        bind_error.set(None);
                                        confirming_bind.set(None);
                                        confirming_delete.set(Some(image_id));
                                    },
                                    "Delete"
                                  }
                                }
                                if !boards_match && !is_current_target {
                                  span { class: "text-warning text-xs whitespace-nowrap",
                                    "board mismatch"
                                  }
                                }
                                if let Some(reason) = blocked {
                                  span { class: "text-xs text-end text-base-content/50",
                                    "{reason}"
                                  }
                                }
                              }
                            }
                          }
                          if bind_question.is_some() || delete_question.is_some()
                              || row_error.is_some()
                          {
                            // A row of its own under the image's row. At phone width the list
                            // scrolls sideways, so the content is capped to the list's box less
                            // the cell's padding, which keeps it in view.
                            tr {
                              td { colspan: 5,
                                div { class: "flex flex-col gap-1 max-w-[calc(100cqw-1rem)]",
                                  if let Some(err) = row_error {
                                    p { class: "text-error text-xs", "⚠️ {err}" }
                                  }
                                  if let Some(text) = bind_question {
                                    span { class: "text-xs", "{text}" }
                                    div { class: "flex gap-1",
                                      button {
                                        class: "btn btn-ghost btn-xs",
                                        r#type: "button",
                                        onclick: move |_| confirming_bind.set(None),
                                        "Cancel"
                                      }
                                      button {
                                        class: "btn btn-primary btn-xs",
                                        r#type: "button",
                                        disabled: binding_id() == Some(image_id),
                                        onclick: move |_| {
                                            let pigeon_id = bind_pigeon_id.clone();
                                            async move {
                                                binding_id.set(Some(image_id));
                                                bind_error.set(None);
                                                let bound = api::firmware::bind(
                                                    flock_id,
                                                    image_id,
                                                    &pigeon_id,
                                                )
                                                .await;
                                                match bound {
                                                    Ok(bound) => {
                                                        if let Some(list) = images.write().as_mut() {
                                                            for row in list.iter_mut() {
                                                                if row.id == image_id {
                                                                    *row = bound.clone();
                                                                }
                                                            }
                                                        }
                                                    }
                                                    Err(message) => {
                                                        bind_error.set(Some((image_id, message)))
                                                    }
                                                }
                                                binding_id.set(None);
                                                confirming_bind.set(None);
                                            }
                                        },
                                        if binding_id() == Some(image_id) {
                                          span { class: "loading loading-spinner loading-xs" }
                                        } else {
                                          "Bind"
                                        }
                                      }
                                    }
                                  }
                                  if let Some(text) = delete_question {
                                    span { class: "text-xs", "{text}" }
                                    div { class: "flex gap-1",
                                      button {
                                        class: "btn btn-ghost btn-xs",
                                        r#type: "button",
                                        onclick: move |_| confirming_delete.set(None),
                                        "Cancel"
                                      }
                                      button {
                                        class: "btn btn-error btn-xs",
                                        r#type: "button",
                                        disabled: deleting_id() == Some(image_id),
                                        onclick: move |_| async move {
                                            deleting_id.set(Some(image_id));
                                            delete_error.set(None);
                                            match api::firmware::delete(flock_id, image_id).await {
                                                Ok(()) => {
                                                    if let Some(list) = images.write().as_mut() {
                                                        list.retain(|kept| kept.id != image_id);
                                                    }
                                                }
                                                Err(message) => {
                                                    delete_error.set(Some((image_id, message)))
                                                }
                                            }
                                            deleting_id.set(None);
                                            confirming_delete.set(None);
                                        },
                                        if deleting_id() == Some(image_id) {
                                          span { class: "loading loading-spinner loading-xs" }
                                        } else {
                                          "Delete"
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
                  }
                }
              }
            }
          },
        }
      }
      BoardDatalist {}
    }
  }
}

#[cfg(test)]
mod tests {
  use super::{
    bind_confirm_text, boards_compatible, bound_here, delete_blocked, delete_confirm_text,
    extract_firmware_target, format_bytes, merge_firmware_target, offers_bind, over_limit_text,
  };
  use capsules::{FirmwareImage, FirmwareTarget, JsonString, MAX_FIRMWARE_BYTES};

  #[test]
  fn sizes_read_in_decimal_units() {
    assert_eq!(format_bytes(999), "999 B");
    assert_eq!(format_bytes(1000), "1.0 KB");
    assert_eq!(format_bytes(999_999), "1000.0 KB");
    assert_eq!(format_bytes(1_000_000), "1.0 MB");
    assert_eq!(format_bytes(53_680_348), "53.7 MB");
    assert_eq!(format_bytes(MAX_FIRMWARE_BYTES as i64), "100.0 MB");
  }

  #[test]
  fn a_file_at_the_cap_is_taken_and_one_byte_over_is_refused() {
    let cap = MAX_FIRMWARE_BYTES as u64;
    assert_eq!(over_limit_text(cap), None);
    let text = over_limit_text(cap + 1).expect("one byte over the cap is refused");
    assert_eq!(text, "File is 101 MB, which is over the 100 MB limit.");
    assert_eq!(text.len(), text.capacity());
  }

  #[test]
  fn boards_match_when_both_set_and_equal() {
    assert!(boards_compatible(
      Some("esp32c6_devkitc/esp32c6/hpcore"),
      Some("esp32c6_devkitc/esp32c6/hpcore")
    ));
  }

  #[test]
  fn boards_mismatch_when_set_but_different() {
    assert!(!boards_compatible(
      Some("esp32c6_devkitc/esp32c6/hpcore"),
      Some("circuitdojo_feather/nrf9160/ns")
    ));
  }

  #[test]
  fn boards_incompatible_when_pigeon_board_unset() {
    assert!(!boards_compatible(
      None,
      Some("esp32c6_devkitc/esp32c6/hpcore")
    ));
  }

  #[test]
  fn boards_incompatible_when_image_board_unset() {
    assert!(!boards_compatible(
      Some("esp32c6_devkitc/esp32c6/hpcore"),
      None
    ));
  }

  #[test]
  fn boards_incompatible_when_both_unset() {
    assert!(!boards_compatible(None, None));
  }

  fn config(raw: &str) -> JsonString {
    JsonString::new(raw.to_string()).expect("test fixture must be valid JSON")
  }

  #[test]
  fn extracts_a_present_firmware_target() {
    let cfg = config(r#"{"firmware":{"version":"0.1.0+0","size":1234,"sha256":"abcd"}}"#);
    let target = extract_firmware_target(&cfg).expect("firmware key is present");
    assert_eq!(target.version, "0.1.0+0");
    assert_eq!(target.size, 1234);
    assert_eq!(target.sha256, "abcd");
  }

  #[test]
  fn returns_none_when_no_firmware_key() {
    let cfg = config(r#"{"telemetry_interval":60}"#);
    assert_eq!(extract_firmware_target(&cfg), None);
  }

  #[test]
  fn merge_preserves_other_keys() {
    let cfg = config(r#"{"telemetry_interval":60}"#);
    let target = FirmwareTarget {
      version: "0.2.0+0".to_string(),
      size: 500,
      sha256: "ffff".to_string(),
    };
    let merged = merge_firmware_target(&cfg, &target).expect("object config must merge");
    assert_eq!(merged["telemetry_interval"], 60);
    assert_eq!(merged["firmware"]["version"], "0.2.0+0");
    assert_eq!(merged["firmware"]["size"], 500);
    assert_eq!(merged["firmware"]["sha256"], "ffff");
  }

  #[test]
  fn merge_overwrites_an_existing_firmware_key() {
    let cfg = config(r#"{"firmware":{"version":"0.1.0+0","size":1,"sha256":"aaaa"}}"#);
    let target = FirmwareTarget {
      version: "0.2.0+0".to_string(),
      size: 2,
      sha256: "bbbb".to_string(),
    };
    let merged = merge_firmware_target(&cfg, &target).expect("object config must merge");
    assert_eq!(merged["firmware"]["version"], "0.2.0+0");
  }

  fn image(bound: Option<&str>) -> FirmwareImage {
    FirmwareImage {
      id: uuid::Uuid::nil(),
      flock_id: uuid::Uuid::nil(),
      version: "0.13.12".to_string(),
      size: 1,
      sha256: "aaaa".to_string(),
      board: None,
      bound_pigeon_id: bound.map(str::to_string),
      uploaded_at: time::OffsetDateTime::UNIX_EPOCH,
    }
  }

  #[test]
  fn the_badge_marks_an_image_bound_to_this_pigeon() {
    assert!(bound_here(&image(Some("p1")), "p1"));
    assert!(!bound_here(&image(None), "p1"));
    assert!(!bound_here(&image(Some("p2")), "p1"));
  }

  #[test]
  fn the_bind_confirm_names_the_image_and_says_it_is_for_good() {
    let text = bind_confirm_text("0.13.12", "56af496f0d2c");
    assert!(
      text.starts_with("Bind image 0.13.12 (sha256 56af496f0d2c) to this pigeon only?"),
      "{text}"
    );
    assert!(text.contains("A binding cannot be undone"), "{text}");
    assert_eq!(text.len(), text.capacity());
  }

  #[test]
  fn bind_is_offered_only_for_an_unbound_image_of_this_pigeons_board() {
    let board = "circuitdojo_feather/nrf9160/ns";
    let mut unbound = image(None);
    unbound.board = Some(board.to_string());
    assert!(offers_bind(&unbound, Some(board)));
    assert!(!offers_bind(
      &unbound,
      Some("esp32c6_devkitc/esp32c6/hpcore")
    ));
    assert!(!offers_bind(&unbound, None));
    let mut bound = image(Some("p1"));
    bound.board = Some(board.to_string());
    assert!(!offers_bind(&bound, Some(board)));
  }

  #[test]
  fn the_delete_confirm_names_the_image() {
    let text = delete_confirm_text("0.13.12", "56af496f0d2c");
    assert_eq!(
      text,
      "Delete 0.13.12 (56af496f0d2c) from the flock's catalog?"
    );
    assert_eq!(text.len(), text.capacity());
  }

  fn target(sha256: &str) -> FirmwareTarget {
    FirmwareTarget {
      version: "0.13.12".to_string(),
      size: 1,
      sha256: sha256.to_string(),
    }
  }

  #[test]
  fn delete_is_withheld_for_the_assigned_and_the_running_image() {
    let assigned = target("aaaa");
    let running = target("bbbb");
    assert!(delete_blocked("aaaa", Some(&assigned), Some(&running)).is_some());
    assert!(delete_blocked("bbbb", Some(&assigned), Some(&running)).is_some());
    assert_eq!(
      delete_blocked("cccc", Some(&assigned), Some(&running)),
      None
    );
    assert_eq!(delete_blocked("aaaa", None, None), None);
  }

  #[test]
  fn merge_rejects_a_non_object_config() {
    let cfg = config("[1,2,3]");
    let target = FirmwareTarget {
      version: "0.2.0+0".to_string(),
      size: 2,
      sha256: "bbbb".to_string(),
    };
    let result = merge_firmware_target(&cfg, &target);
    assert!(result.is_err());
    assert!(result.unwrap_err().contains("isn't a JSON object"));
  }
}
