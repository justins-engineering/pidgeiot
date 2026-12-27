// Public, no-signup live demo. Reads telemetry from one allowlisted pigeon
// over dovecote's unauthenticated /demo/pigeons/:id/telemetry* routes
// (docs/api.md's "Public Demo API" section). The readings are simulated and
// posted by a program through the device API; the platform serving them is
// the real one, not a mock. Reuses the same TelemetryChart the authenticated
// dashboard uses (components/graph_widget.rs's GraphCard does the
// equivalent live-fetch-then-chart wiring for a signed-in user's own
// pigeon); this page is a leaner, read-only variant of that same idea with
// no add/remove/localStorage-backed graph config, since there's nothing
// for an anonymous visitor to configure.
use crate::Route;
use crate::api::demo;
use crate::components::{
  ChartKind, ChartReference, ChartSeries, GaugeReading, GaugeStrip, TelemetryChart,
};
use crate::config::DEMO_PIGEON_ID;
use crate::helpers::sleep_ms;
use capsules::{AlertStatus, Comparator, DemoAlert, TelemetryHistoryBucket, TelemetryLatest};
use dioxus::prelude::*;
use dioxus_free_icons::Icon;
use dioxus_free_icons::icons::ld_icons::{LdPlay, LdRadio};

/// Auto-refresh cadence -- the demo pigeon itself reports every 30s, so
/// this matches its own cadence rather than polling faster than new data
/// could possibly arrive.
const REFRESH_MS: i32 = 30_000;

/// How far back the graphs look. Just a sensible demo window, not a limit
/// dodge -- the history route buckets its response rather than capping it
/// at a row count (helpers/telemetry.rs, dovecote), so this could be
/// widened freely.
const HISTORY_HOURS: i64 = 6;

/// (key, label, unit, chart kind, why that kind suits this reading).
///
/// Every kind the chart component offers appears exactly once, matched to
/// the reading it is honest for rather than rotated for variety. The
/// pairings come from what each kind actually claims: area and bar measure
/// from zero, so they go to quantities whose zero means something; step
/// refuses to interpolate, so it goes to the slowest mover; scatter draws
/// the cadence itself, so it goes to the one series where a connecting line
/// would invent a value that never existed.
///
/// These are the five keys the demo pigeon really reports every 30s. Two
/// further keys exist on the account (`probe_manual`, `waf_verify`) but
/// were last written weeks ago during testing, so charting them would show
/// a flat line from stale data.
const DEMO_READINGS: [(&str, &str, &str, ChartKind, &str); 5] = [
  (
    "temp_c",
    "Temperature",
    "°C",
    ChartKind::Line,
    "A line suits a quantity that genuinely varies continuously: between two readings the temperature really did pass through the values the line draws. Zero is not meaningful here, so the axis is free to frame the range the readings actually occupy.",
  ),
  (
    "humidity_pct",
    "Humidity",
    "%",
    ChartKind::Area,
    "Area fills to zero, which only means something when zero does. Relative humidity is a proportion of a maximum, so the filled height reads as \"how much of the way up\", and forcing the axis to include zero is correct rather than wasteful.",
  ),
  (
    "soil_moisture_pct",
    "Soil Moisture",
    "%",
    ChartKind::Scatter,
    "One mark per minute and nothing between them, so gaps in reporting stay visible instead of being smoothed away by a line. Each dot is the mean of that minute's readings, usually two.",
  ),
  (
    "light_lux",
    "Light",
    "lux",
    ChartKind::Bar,
    "Bars average each time bucket and draw from zero, which fits a reading that swings hard between samples: the bucket mean is the useful summary, and darkness is a real zero rather than an arbitrary floor.",
  ),
  (
    "uptime_s",
    "Uptime",
    "s",
    ChartKind::Step,
    "A counter holds its value between reports rather than easing toward the next one, and step draws exactly that. It also refuses to invent the descent a line would draw across a reboot, through seconds the counter never counted.",
  ),
];

/// (key, label, unit, min, max) for the readings whose range is known from
/// the domain rather than from the data. Only these get a bar: a gauge for
/// `temp_c` would need bounds nobody declared, and `light_lux` has no upper
/// limit at all, so a full bar would mean whatever the author guessed.
const GAUGE_RANGES: [(&str, &str, &str, f64, f64); 2] = [
  ("humidity_pct", "Humidity", "%", 0.0, 100.0),
  ("soil_moisture_pct", "Soil Moisture", "%", 0.0, 100.0),
];

fn gauge_readings(latest: &[TelemetryLatest]) -> Vec<GaugeReading> {
  GAUGE_RANGES
    .iter()
    .filter_map(|(key, label, unit, min, max)| {
      let value = latest_value(latest, key)?.trim().parse::<f64>().ok()?;
      Some(GaugeReading {
        key: (*key).to_string(),
        label: (*label).to_string(),
        unit: (*unit).to_string(),
        value,
        min: *min,
        max: *max,
      })
    })
    .collect()
}

/// The alerts governing one key, as chart references. A threshold alert is
/// a line the chart can draw; every other condition kind (device state,
/// missing report, rate of change) is a real rule with no single value on
/// this axis, so it contributes nothing here rather than being forced into
/// a number it does not have.
///
/// The label carries the comparator rather than just the value, because a
/// bare line at 30 does not say which side of it is the problem.
fn references_for_key(alerts: &[DemoAlert], key: &str) -> Vec<ChartReference> {
  alerts
    .iter()
    .filter(|a| a.key.as_deref() == Some(key))
    .filter_map(|a| {
      let value = a.value?;
      let comparator = match a.comparator? {
        Comparator::Gt => ">",
        Comparator::Gte => "≥",
        Comparator::Lt => "<",
        Comparator::Lte => "≤",
        Comparator::Eq => "=",
      };
      Some(ChartReference {
        value,
        label: format!("{} ({comparator} {value})", a.name),
        firing: a.status == AlertStatus::Firing,
      })
    })
    .collect()
}

fn now() -> time::OffsetDateTime {
  time::OffsetDateTime::now_utc()
}

/// Plots each bucket's `mean` -- same v1 choice `graph_widget::series_from_history`
/// makes, for the same reason (see that function's doc comment).
fn series_for_key(key: &str, buckets: &[TelemetryHistoryBucket]) -> ChartSeries {
  let mut pts: Vec<(i64, f64)> = buckets
    .iter()
    .filter(|b| b.key == key)
    .filter_map(|b| b.mean.map(|v| (b.plotted_at().unix_timestamp(), v)))
    .collect();
  pts.sort_by_key(|p| p.0);
  ChartSeries {
    key: key.to_string(),
    points: pts,
  }
}

fn latest_value<'a>(latest: &'a [TelemetryLatest], key: &str) -> Option<&'a str> {
  latest
    .iter()
    .find(|l| l.key == key)
    .map(|l| l.value.as_str())
}

/// The tile's value: the raw reading with its unit, except uptime, which
/// is a second count nobody reads at a glance. The chart below keeps the
/// raw seconds -- an axis needs a real number, not a duration string.
fn strip_value(latest: &[TelemetryLatest], key: &str, unit: &str) -> String {
  match latest_value(latest, key) {
    Some(v) if key == "uptime_s" => format_uptime(v),
    Some(v) => format!("{v}{unit}"),
    None => "--".to_string(),
  }
}

/// `uptime_s` reads far more clearly as "12m 34s" than a raw second count.
fn format_uptime(raw: &str) -> String {
  let Ok(secs) = raw.parse::<i64>() else {
    return raw.to_string();
  };
  let h = secs / 3600;
  let m = (secs % 3600) / 60;
  let s = secs % 60;
  if h > 0 {
    format!("{h}h {m}m")
  } else if m > 0 {
    format!("{m}m {s}s")
  } else {
    format!("{s}s")
  }
}

#[component]
pub fn DemoPage() -> Element {
  rsx! {
    // The design for this page described a flock of twelve with a config
    // push, an alert to trip and a log to read. Only two demo routes exist,
    // both GET and both telemetry, against a single pigeon -- so the copy
    // promises exactly what the routes deliver and nothing more.
    section { id: "demo-hero", class: "px-4 md:px-10 pt-16 pb-12 bg-base-200 border-b border-base-300",
      div { class: "max-w-6xl mx-auto",
        p { class: "font-mono text-sm tracking-widest uppercase text-primary mb-4",
          "Live demo"
        }
        h1 { class: "text-4xl md:text-6xl font-extrabold tracking-tight max-w-4xl text-pretty",
          "One pigeon's last six hours of telemetry, refreshed every 30 seconds."
        }
        p { class: "mt-6 text-xl md:text-2xl leading-relaxed max-w-3xl text-base-content/80 text-pretty",
          "Read-only, no signup. A program posts simulated readings through the device API to a real account, and what's below is the same telemetry pipeline your own devices would use."
        }
        Link {
          class: "inline-flex items-center gap-1.5 mt-6 text-sm font-semibold text-primary hover:underline",
          to: Route::GettingStartedPage {},
          // shrink-0: this label wraps to two lines at 390px, and without it
          // the flex item compresses into the first word.
          Icon { icon: LdRadio, class: "size-4 shrink-0", title: "Start" }
          "Want to push config to a device of your own? Run a simulated one in ten minutes →"
        }
      }
    }

    if DEMO_PIGEON_ID.is_empty() {
      section { id: "demo-unconfigured", class: "px-4 md:px-10 pb-14",
        div { class: "max-w-6xl mx-auto",
          p { class: "text-base-content/60 italic",
            "The live demo isn't configured in this environment."
          }
        }
      }
    } else {
      DemoContent {}
    }

    section { id: "demo-cta", class: "px-4 md:px-10 pb-24",
      div { class: "max-w-4xl mx-auto text-center",
        h2 { class: "text-2xl md:text-3xl font-bold mb-3", "Run one of your own" }
        p { class: "text-lg text-base-content/80 leading-relaxed mb-8 text-pretty",
          "Sign up free, register a pigeon, and run a simulated device on your own machine until a board arrives. The getting-started guide walks through every step."
        }
        div { class: "flex flex-col sm:flex-row justify-center gap-4",
          Link {
            class: "btn btn-lg btn-glow font-bold",
            to: Route::RegisterFlow { flow: None },
            Icon { icon: LdPlay, class: "mr-2", title: "Start now" }
            "Start Your Own, Free"
          }
          Link {
            class: "btn btn-lg btn-outline font-bold",
            to: Route::GettingStartedPage {},
            "Read the guide first"
          }
        }
      }
    }
  }
}

#[component]
fn DemoContent() -> Element {
  let mut latest: Signal<Vec<TelemetryLatest>> = use_signal(Vec::new);
  let mut history: Signal<Vec<TelemetryHistoryBucket>> = use_signal(Vec::new);
  let mut alerts: Signal<Vec<DemoAlert>> = use_signal(Vec::new);
  let mut loaded_once = use_signal(|| false);

  // Fetches immediately on mount, then every REFRESH_MS thereafter, for as
  // long as this component stays mounted -- Dioxus cancels the future on
  // unmount, same as any other use_future. Never runs during SSG (the
  // synchronous prerender pass doesn't drive async futures to completion --
  // see CLAUDE.md's SSG note on AuthGuard for the same property), so the
  // prerendered page carries the header/empty-state shell, not stale data.
  use_future(move || async move {
    loop {
      let until = now();
      let since = until - time::Duration::hours(HISTORY_HOURS);

      if let Some(l) = demo::get_latest().await {
        latest.set(l);
      }
      if let Some(h) = demo::get_history(since, until).await {
        history.set(h);
      }
      // Refetched on the same cadence as the readings: an alert's firing
      // state changes with them, so a stale one would draw a line claiming
      // a status that no longer holds.
      if let Some(a) = demo::get_alerts().await {
        alerts.set(a);
      }
      loaded_once.set(true);

      sleep_ms(REFRESH_MS).await;
    }
  });

  let latest_vals = latest();

  rsx! {
    section { id: "demo-readings", class: "px-4 md:px-10 py-14",
      div { class: "max-w-6xl mx-auto",
        // grid-flow-row is load-bearing: DaisyUI's `stats` sets
        // grid-auto-flow: column, which overrides the explicit column count
        // and packs every reading into one row -- at 390px the labels land
        // on top of each other rather than wrapping.
        div { class: "stats shadow-sm bg-base-100 border border-base-content/10 w-full grid grid-flow-row grid-cols-2 sm:grid-cols-3 lg:grid-cols-5",
          for (key , label , unit , _kind , _why) in DEMO_READINGS {
            div { key: "{key}", class: "stat",
              div { class: "stat-title", "{label}" }
              div { class: "stat-value text-primary text-2xl",
                {strip_value(&latest_vals, key, unit)}
              }
            }
          }
        }

        // Beside the strip rather than instead of it: the strip answers
        // "what is it now", the gauge answers "where is that in its range".
        // Only the readings whose bounds are known from the domain appear.
        if !gauge_readings(&latest_vals).is_empty() {
          div { class: "mt-6",
            GaugeStrip {
              readings: gauge_readings(&latest_vals),
              caption: "Only readings with a range the domain defines get a bar. Temperature and light have no declared bounds, so drawing one would mean inventing the scale.",
            }
          }
        }

        if loaded_once() && latest_vals.is_empty() {
          p { class: "text-sm text-base-content/50 italic text-center py-8",
            "No telemetry reported yet -- check back shortly."
          }
        }
      }
    }

    // Always render the chart cards, with fixed-height skeletons until the
    // first fetch lands -- inserting this section only once data arrives
    // pushes everything below it down (a real layout shift, flagged by
    // Lighthouse mobile). Rendering unconditionally also means the SSG
    // prerender pass emits the full page layout in the static HTML. The
    // skeleton mirrors TelemetryChart's real footprint (a ~24px toolbar row
    // + the 220px CANVAS_H svg) so the swap-in is not itself a shift.
    section { id: "demo-charts", class: "px-4 md:px-10 pb-14",
      div { class: "max-w-6xl mx-auto flex flex-col gap-6",
        for (key , title , _unit , kind , why) in DEMO_READINGS {
          div {
            key: "{key}",
            class: "border border-base-content/10 rounded-box p-4 flex flex-col gap-3 bg-base-100",
            div { class: "flex items-baseline gap-2 flex-wrap",
              h3 { class: "font-semibold text-lg", "{title}" }
              span { class: "badge badge-sm badge-outline font-mono tracking-wide",
                "{kind.label()}"
              }
            }
            // The point of the demo is that the kind is a claim about the
            // data, not a style choice, so each card says which claim it is
            // making and why this reading supports it.
            p { class: "text-sm text-base-content/70 leading-relaxed max-w-3xl", "{why}" }
            if loaded_once() {
              TelemetryChart {
                series: vec![series_for_key(key, &history())],
                kind,
                references: references_for_key(&alerts(), key),
              }
            } else {
              div { class: "w-full flex flex-col gap-2",
                div { class: "h-6" }
                div { class: "skeleton w-full h-[220px]" }
              }
            }
          }
        }
      }
    }
  }
}
