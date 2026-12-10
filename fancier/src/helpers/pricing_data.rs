// The shapes a published data file's table is read into (`Row`, `Column`,
// `Figure`), where a figure came from and how old it is, and the fetch that
// re-reads the file. `tco_data` holds the one file that uses them, the
// self-hosting costs. A price someone else sets perishes -- a vendor
// reprices and our table is quietly wrong, with nothing on the page
// admitting how old the number is -- so each row carries a source URL and a
// checked-on date, and the page renders whatever the file says.
//
// A file is read twice, deliberately:
//
//   * `include_str!` bakes a copy into the wasm, so the prerendered HTML
//     carries the full table before any JavaScript runs (a crawler, a
//     markdown-preferring agent, or a reader on a failed wasm load all see
//     real numbers, not an empty shell).
//   * `fetch_asset` re-reads the deployed file on mount, so correcting a
//     figure is an asset deploy, not a Rust rebuild. Between the two, a
//     stale baked copy is only ever visible for the moment before the
//     fetch lands, and only to a visitor whose JavaScript runs.
//
// It is the same path in both directions -- `public/` is Dioxus's verbatim
// passthrough directory (Dioxus.toml `asset_dir`), so the file ships at the
// stable, unhashed URL the page fetches. Anything routed through `asset!()`
// would be content-hashed instead, which changes the URL on every edit and
// would defeat the whole point.
//
// Deliberately NOT routed through `api::helpers`: that dispatcher prefixes
// dovecote's host, sends credentials, and treats a 401 as "this tab's
// session is gone" (see `session_lost`). This is a same-origin static file
// on a signed-out marketing page and has no business touching any of that.
use dioxus::logger::tracing::error;
use serde::Deserialize;
use std::collections::HashMap;
use time::{Date, OffsetDateTime};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;

#[derive(Clone, PartialEq, Deserialize)]
pub struct Column {
  pub key: String,
  pub label: String,
  pub unit: String,
}

#[derive(Clone, PartialEq, Deserialize)]
pub struct Row {
  pub id: String,
  pub platform: String,
  /// The edition or tier the figures are for, printed after the name.
  #[serde(default)]
  pub plan: Option<String>,
  pub figures: HashMap<String, Figure>,
  status: String,
  last_verified: String,
  #[serde(default)]
  pub source: Option<String>,
  #[serde(default)]
  pub note: Option<String>,
}

#[derive(Clone, PartialEq, Deserialize)]
pub struct Figure {
  pub value: String,
  /// Machine-readable, and checked against the column's own unit by
  /// `tco_data`'s tests -- a figure that says what it measures cannot be
  /// moved to another column, or have its column relabelled underneath it,
  /// without something failing.
  pub unit: String,
  /// What a bare number would misrepresent. "$0" is the case this exists
  /// for: a zero in a price column does not say why it is zero.
  #[serde(default)]
  pub qualifier: Option<String>,
}

impl Figure {
  /// The number a display string like "$1,499" or "$8.50" stands for.
  /// `None` for anything this cannot read, which `tco_data`'s tests refuse
  /// to let into the file, so callers may treat it as a formatting fault
  /// rather than a value they have to render around.
  pub fn amount(&self) -> Option<f64> {
    self
      .value
      .trim_start_matches(|c: char| !c.is_ascii_digit() && c != '-')
      .replace(',', "")
      .parse()
      .ok()
  }
}

/// How much weight a figure carries. Kept as a string in the file and
/// resolved here rather than deserialized into an enum: an unrecognized
/// token degrades to `Unknown` and shows no claim, where a strict enum
/// would reject the whole file and take every other figure down with it.
/// The tests below are what keep a typo from reaching that fallback.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Provenance {
  /// Our own published price. Not perishable in the way the others are --
  /// it is ours to set.
  Ours,
  /// Re-fetched from the vendor's own page on `last_verified`.
  Verified,
  /// Read once and not re-confirmed since.
  SingleFetch,
  Unknown,
}

impl Provenance {
  fn from_token(token: &str) -> Self {
    match token {
      "ours" => Self::Ours,
      "verified" => Self::Verified,
      "single-fetch" => Self::SingleFetch,
      _ => Self::Unknown,
    }
  }

  /// The qualifier shown beside the date. `Verified` gets none: a
  /// re-confirmed figure with its date already says everything, and a badge
  /// on the majority case would make the page look busier than the
  /// information warrants.
  pub fn qualifier(&self) -> Option<&'static str> {
    match self {
      Self::Ours | Self::Verified => None,
      Self::SingleFetch => Some("one check"),
      Self::Unknown => Some("unconfirmed"),
    }
  }
}

/// Rendered in a cell with no figure. A vendor whose pricing cannot be
/// determined says so; it never gets an estimate standing in for a number
/// they do not publish.
pub const NOT_PUBLISHED: &str = "not published";

impl Row {
  pub fn provenance(&self) -> Provenance {
    Provenance::from_token(&self.status)
  }

  pub fn figure(&self, column: &Column) -> Option<&Figure> {
    self.figures.get(&column.key)
  }

  /// The source's host, so a citation reads as a place a reader already
  /// recognizes rather than a full url wrapping across a table cell.
  pub fn source_host(&self) -> Option<&str> {
    self.source.as_deref().map(|url| {
      url
        .trim_start_matches("https://")
        .split('/')
        .next()
        .unwrap_or(url)
    })
  }

  /// `None` for a date the file states in some shape this cannot read. The
  /// callers below fall back to showing the raw text, so a mistyped date
  /// costs its own row's staleness cue and nothing else.
  fn verified_on(&self) -> Option<Date> {
    Date::parse(
      &self.last_verified,
      time::macros::format_description!("[year]-[month]-[day]"),
    )
    .ok()
  }

  /// The date as the page prints it: "19 Nov 2026".
  pub fn verified_label(&self) -> String {
    self
      .verified_on()
      .and_then(|d| {
        d.format(time::macros::format_description!(
          "[day padding:none] [month repr:short] [year]"
        ))
        .ok()
      })
      .unwrap_or_else(|| self.last_verified.clone())
  }

  /// Whether this figure has gone long enough unchecked to say so out
  /// loud. Our own price never qualifies -- it is ours to set, so it
  /// cannot silently diverge from a source we do not control.
  pub fn is_stale(&self, today: Date, stale_after_days: i64) -> bool {
    if self.provenance() == Provenance::Ours {
      return false;
    }
    self
      .verified_on()
      .is_some_and(|d| (today - d).whole_days() > stale_after_days)
  }
}

/// Today, for staleness. During the prerender this is the build date, which
/// is the honest answer for a page that has not been hydrated yet; the
/// client recomputes it on mount.
pub fn today() -> Date {
  OffsetDateTime::now_utc().date()
}

/// Read one of our own published data files, or `None` on any failure --
/// an offline visitor, a deploy mid-flight, a hand-edit that broke the
/// JSON. Every one of those leaves the baked copy on screen, which is a
/// real table with real dates, so there is no error state worth showing a
/// reader over it.
pub async fn fetch_asset<T: serde::de::DeserializeOwned>(path: &str) -> Option<T> {
  let window = web_sys::window()?;
  let response = JsFuture::from(window.fetch_with_str(path))
    .await
    .ok()?
    .dyn_into::<web_sys::Response>()
    .ok()?;

  if !response.ok() {
    error!("{path} fetch failed with status: {}", response.status());
    return None;
  }

  let body = JsFuture::from(response.text().ok()?)
    .await
    .ok()?
    .as_string()?;

  match serde_json::from_str(&body) {
    Ok(data) => Some(data),
    Err(e) => {
      error!("{path} did not parse: {e}");
      None
    }
  }
}

// The self-hosting file is hand-edited by whoever last checked a vendor's
// page, on a path that deliberately skips a Rust rebuild, so a status or a
// date this code cannot read has to fail here rather than on the page.
// These run against its baked copy, which is the same bytes the asset
// deploy ships.
#[cfg(test)]
mod the_data_file_says_what_it_claims {
  use super::{Provenance, Row};
  use crate::helpers::tco_data;

  fn every_row() -> Vec<Row> {
    tco_data::baked().rows
  }

  #[test]
  fn every_status_is_one_this_code_recognizes() {
    for row in every_row() {
      assert_ne!(
        row.provenance(),
        Provenance::Unknown,
        "{} has a status this code does not know, so it would render unconfirmed",
        row.id
      );
    }
  }

  #[test]
  fn every_date_parses() {
    for row in every_row() {
      assert!(
        row.verified_on().is_some(),
        "{}'s last_verified is not a date, so its row can never go stale",
        row.id
      );
    }
  }

  #[test]
  fn a_source_is_cited_by_its_host() {
    let rows = every_row();
    let row = rows.iter().find(|r| r.id == "thingsboard-ce").unwrap();
    assert_eq!(row.source_host(), Some("thingsboard.io"));
    let ours = rows
      .iter()
      .find(|r| r.provenance() == Provenance::Ours)
      .unwrap();
    assert_eq!(ours.source_host(), None);
  }

  #[test]
  fn a_threshold_that_would_flag_everything_or_nothing_is_not_a_threshold() {
    assert!((30..=365).contains(&tco_data::baked().stale_after_days));
  }

  #[test]
  fn a_date_past_the_threshold_reads_as_stale_and_one_inside_it_does_not() {
    let rows = every_row();
    let row = rows
      .iter()
      .find(|r| r.provenance() != Provenance::Ours)
      .expect("the table has a vendor's row to age");
    let checked = row.verified_on().unwrap();
    let window = tco_data::baked().stale_after_days;

    assert!(!row.is_stale(checked + time::Duration::days(window), window));
    assert!(row.is_stale(checked + time::Duration::days(window + 1), window));
  }

  #[test]
  fn our_own_price_never_goes_stale() {
    let rows = every_row();
    let ours = rows
      .iter()
      .find(|r| r.provenance() == Provenance::Ours)
      .unwrap();
    let long_after = ours.verified_on().unwrap() + time::Duration::days(3650);
    assert!(!ours.is_stale(long_after, tco_data::baked().stale_after_days));
  }
}
