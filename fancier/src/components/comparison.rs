// The table the self-hosting page draws from its data file: one row per
// option, a figure per column, and under each name where the figure came
// from and when it was last checked.
use crate::helpers::pricing_data::{self, Column, Figure, Provenance, Row};
use dioxus::prelude::*;
use time::Date;

/// One column's worth of a row, as either layout prints it. Below `md`
/// the row is a stack rather than a table row, with no header above it,
/// so every line has to name its own column; drawing both layouts from
/// this one list is what keeps the stack from dropping a column the table
/// shows. A cell with no figure still gets its line, saying so, rather
/// than the line quietly vanishing.
struct Cell<'a> {
  column: &'a Column,
  figure: Option<&'a Figure>,
}

fn cells<'a>(row: &'a Row, columns: &'a [Column]) -> Vec<Cell<'a>> {
  columns
    .iter()
    .map(|column| Cell {
      column,
      figure: row.figure(column),
    })
    .collect()
}

/// The one unit every column is measured in, if there is one. The stack
/// says it once above the rows instead of after every label, which on a
/// three-column page would print the same nine words nine times; where the
/// columns disagree, each line keeps its own.
fn shared_unit(columns: &[Column]) -> Option<&str> {
  let first = columns.first()?.unit.as_str();
  columns
    .iter()
    .all(|column| column.unit == first)
    .then_some(first)
}

/// Where one figure came from and when we last looked. Deliberately quiet:
/// a small line under the platform name, not a column of its own, because
/// a reader comparing prices should be able to ignore it right up until it
/// matters. It stops being quiet only when the figure has gone unchecked
/// past the data file's own threshold, which is the one case where the
/// number on screen might not be the number the vendor charges.
#[component]
fn FigureSource(row: Row, stale: bool) -> Element {
  rsx! {
    div { class: "mt-1 flex flex-wrap items-center gap-x-2 gap-y-1 text-xs font-normal text-base-content/60",
      if let (Some(href), Some(host)) = (row.source.clone(), row.source_host()) {
        a {
          class: "link link-hover",
          href,
          target: "_blank",
          rel: "nofollow noopener",
          "{host}"
        }
      } else {
        span { "our own published price" }
      }
      span { class: if stale { "text-warning font-medium" }, "checked {row.verified_label()}" }
      if let Some(qualifier) = row.provenance().qualifier() {
        span { "· {qualifier}" }
      }
      if stale {
        span {
          class: "badge badge-warning badge-xs",
          title: "This figure has gone long enough unchecked that the vendor may have repriced since.",
          "recheck"
        }
      }
    }
  }
}

/// One option: what it costs, and in one line, the thing that actually
/// decides it. The difference sits with the platform name rather than in a
/// list below the table, because a reader comparing prices will not scroll
/// to find out what a price buys.
///
/// Below `md` the row stacks: the platform on top, then one line per
/// column with the column's own label beside the figure. A four-column
/// table at phone width either scrolls sideways, which nothing on screen
/// announces, or squeezes the notes to a few words a line; the stack shows
/// every figure without either. The `max-md:` classes carry the whole
/// treatment so that from `md` up the cells are styled exactly as before.
#[component]
pub fn ComparisonRow(row: Row, columns: Vec<Column>, today: Date, stale_after: i64) -> Element {
  let stale = row.is_stale(today, stale_after);
  let unit_per_line = shared_unit(&columns).is_none();

  rsx! {
    tr {
      class: "max-md:block max-md:p-4",
      class: if row.provenance() == Provenance::Ours { "font-bold" },
      td { class: "max-md:block max-md:border-b-0 max-md:p-0",
        div {
          "{row.platform}"
          if let Some(plan) = row.plan.as_ref() {
            span { class: "font-normal text-base-content/70", " · {plan}" }
          }
        }
        if let Some(note) = row.note.as_ref() {
          div { class: "mt-0.5 text-sm font-normal text-base-content/70", "{note}" }
        }
        FigureSource { row: row.clone(), stale }
      }
      for cell in cells(&row, &columns) {
        td {
          key: "{cell.column.key}",
          class: "text-right align-top md:whitespace-nowrap max-md:mt-3 max-md:flex max-md:items-baseline max-md:justify-between max-md:gap-4 max-md:border-b-0 max-md:p-0",
          // The header is hidden at this width, so the line names its
          // own column the way the header would have.
          div { class: "md:hidden text-left font-semibold text-base-content/60",
            div { "{cell.column.label}" }
            if unit_per_line {
              div { class: "text-xs font-normal", "{cell.column.unit}" }
            }
          }
          div {
            if let Some(figure) = cell.figure {
              div { "{figure.value}" }
              if let Some(qualifier) = figure.qualifier.as_ref() {
                div { class: "text-xs font-normal text-base-content/60", "{qualifier}" }
              }
            } else {
              span { class: "font-normal italic text-base-content/50",
                "{pricing_data::NOT_PUBLISHED}"
              }
            }
          }
        }
      }
    }
  }
}

/// The table itself: one header naming the columns, one `ComparisonRow`
/// per row. The first header is the caller's, since it names what a row is
/// on that page.
#[component]
pub fn ComparisonTable(
  first_heading: &'static str,
  columns: Vec<Column>,
  rows: Vec<Row>,
  today: Date,
  stale_after: i64,
) -> Element {
  rsx! {
    div { class: "mt-6 overflow-x-auto rounded-2xl border border-base-300 bg-base-100",
      if let Some(unit) = shared_unit(&columns) {
        p { class: "md:hidden px-4 pt-3 text-xs text-base-content/60", "Figures are {unit}." }
      }
      table { class: "table max-md:block",
        thead { class: "max-md:hidden",
          tr {
            th { "{first_heading}" }
            for column in columns.iter() {
              th { key: "{column.key}", class: "text-right",
                div { "{column.label}" }
                div { class: "font-normal text-base-content/60", "{column.unit}" }
              }
            }
          }
        }
        tbody { class: "max-md:block max-md:divide-y max-md:divide-base-300",
          for row in rows.iter() {
            ComparisonRow {
              key: "{row.id}",
              row: row.clone(),
              columns: columns.clone(),
              today,
              stale_after,
            }
          }
        }
      }
    }
  }
}

#[cfg(test)]
mod a_stacked_row_keeps_every_column {
  use super::{cells, shared_unit};
  use crate::helpers::pricing_data::{Column, Row};

  fn column(key: &str) -> Column {
    column_in(key, "u")
  }

  fn column_in(key: &str, unit: &str) -> Column {
    serde_json::from_str(&format!(
      r#"{{"key":"{key}","label":"{key}","unit":"{unit}"}}"#
    ))
    .unwrap()
  }

  fn row_with(figures: &str) -> Row {
    serde_json::from_str(&format!(
      r#"{{"id":"x","platform":"X","figures":{figures},"status":"verified","last_verified":"2026-08-23"}}"#
    ))
    .unwrap()
  }

  /// With no header above it, a stacked row is only readable if every
  /// column is there in the header's order, and a cell nobody publishes
  /// is a line that says so rather than a line that is missing.
  #[test]
  fn one_line_per_column_in_column_order_even_where_nothing_is_published() {
    let columns = [column("one"), column("thousand"), column("ten_thousand")];
    let row = row_with(r#"{"thousand":{"value":"$1","unit":"u"},"one":{"value":"$2","unit":"u"}}"#);

    let cells = cells(&row, &columns);

    assert_eq!(
      cells
        .iter()
        .map(|c| c.column.key.as_str())
        .collect::<Vec<_>>(),
      ["one", "thousand", "ten_thousand"]
    );
    assert_eq!(
      cells
        .iter()
        .map(|c| c.figure.map(|f| f.value.as_str()))
        .collect::<Vec<_>>(),
      [Some("$2"), Some("$1"), None]
    );
  }

  /// A unit stated once above the stack is only honest if every line is
  /// measured in it; one column in a different unit puts the unit back on
  /// every line.
  #[test]
  fn the_unit_is_said_once_only_when_every_column_shares_it() {
    let same = [
      column_in("a", "per device / month"),
      column_in("b", "per device / month"),
    ];
    assert_eq!(shared_unit(&same), Some("per device / month"));

    let mixed = [
      column_in("a", "per device / month"),
      column_in("b", "USD/month"),
    ];
    assert_eq!(shared_unit(&mixed), None);

    assert_eq!(shared_unit(&[]), None);
  }
}
