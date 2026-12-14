//! Deterministic formatting for multi-row X/Y charts, diagnostic bins, and findings.
//!
//! Pure functions that convert [`veda_core`] telemetry, analysis, and validated
//! report structures into width-aware terminal text blocks in both Plain English
//! (zero abbreviations) and Shop Tech registers.

use std::fmt::Write as _;

use veda_core::{
    Channel, ChannelValues, DiagnosticReport, DrivingRegion, EvidenceAnchor, FindingCategory,
    FrameIndex, Session, SessionAnalysis, TrimBin,
};

use crate::app::Register;

/// Default number of vertical data rows in the primary channel chart on tall terminals.
/// Odd row counts guarantee an exact mathematical midpoint row (`(rows - 1) / 2`).
pub const CHART_ROWS: usize = 7;

/// Maximum Braille chart plot width in terminal columns (bounds the stack buffer).
pub const MAX_PLOT_WIDTH: usize = 80;

/// Pre-sampled `(min, max)` Braille sub-column buckets for a cached chart window.
#[derive(Debug, Clone)]
pub struct SampledWindow {
    /// Per sub-column `(min, max)` finite sample range, or `None` for missing-data gaps.
    pub buckets: Vec<Option<(f64, f64)>>,
    /// Minimum finite value across `buckets`.
    pub min: f64,
    /// Maximum finite value across `buckets`.
    pub max: f64,
}

/// Which deterministic fuel-trim bin table is displayed in pane `[3]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinView {
    /// Combined fuel trim binned by `RPM * MAP` airflow proxy.
    Airflow,
    /// Combined fuel trim binned by intake `MAP` (`kPa`).
    Map,
    /// Combined fuel trim binned by engine `RPM`.
    Rpm,
}

impl BinView {
    /// Cycles to the next deterministic bin view.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Airflow => Self::Map,
            Self::Map => Self::Rpm,
            Self::Rpm => Self::Airflow,
        }
    }

    /// Returns the pane title for the active register.
    #[must_use]
    pub const fn title(self, register: Register) -> &'static str {
        match (self, register) {
            (Self::Airflow, Register::Plain) => "FUEL BALANCE BY ENGINE LOAD",
            (Self::Map, Register::Plain) => "FUEL BALANCE BY INTAKE PRESSURE",
            (Self::Rpm, Register::Plain) => "FUEL BALANCE BY ENGINE SPEED",
            (Self::Airflow, Register::Tech) => "AIRFLOW BINS (RPM * MAP)",
            (Self::Map, Register::Tech) => "MAP BINS (kPa)",
            (Self::Rpm, Register::Tech) => "RPM BINS",
        }
    }
}

/// Formatted multi-row chart with Y-axis, X-axis, cursor, and annotation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelChart {
    /// Title line for pane `[2]`, fitted to `max_width`.
    pub title: String,
    /// Multi-row plot with left Y-axis labels, X-axis ruler, and X-axis ticks.
    pub body: String,
    /// Single-line explanation or numeric summary under the chart, fitted to `max_width`.
    pub annotation: String,
    /// Color slot (`0..4`) into [`crate::Palette::trace_color`].
    pub color_slot: usize,
}

/// Renders a width- and height-aware Braille (`2x4` sub-pixel) X/Y chart for
/// `selected_ch_idx` with nice Y-axis bounds, evenly spaced rounded time ticks,
/// a vertical cursor crosshair, zoom windowing, and register-aware annotation.
///
/// Pass `cached_window` from [`sample_window_buckets`] to avoid rescanning
/// large sessions on cursor scrubs within the same `(channel, window, width)`.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "pure chart formatter takes explicit session/window/cache/register/layout inputs"
)]
pub fn build_channel_chart(
    session: &Session,
    selected_ch_idx: Option<usize>,
    cursor_frame: usize,
    view_window: Option<(usize, usize)>,
    evidence_window: Option<(usize, usize)>,
    cached_window: Option<Option<&SampledWindow>>,
    register: Register,
    chart_rows: usize,
    max_width: usize,
) -> ChannelChart {
    build_channel_chart_lane(
        session,
        selected_ch_idx,
        cursor_frame,
        view_window,
        evidence_window,
        cached_window,
        register,
        chart_rows,
        max_width,
        true,
    )
}

/// Renders a single Braille chart lane, optionally omitting the bottom X-axis
/// ruler/ticks so stacked pinned lanes share one aligned time axis at the bottom.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "pure lane formatter resolves cache, empty states, and optional X-axis in one pass"
)]
pub fn build_channel_chart_lane(
    session: &Session,
    selected_ch_idx: Option<usize>,
    cursor_frame: usize,
    view_window: Option<(usize, usize)>,
    evidence_window: Option<(usize, usize)>,
    cached_window: Option<Option<&SampledWindow>>,
    register: Register,
    chart_rows: usize,
    max_width: usize,
    show_x_axis: bool,
) -> ChannelChart {
    let rows = match chart_rows {
        0..=4 => 3,
        5..=6 => 5,
        _ => CHART_ROWS,
    };
    let plot_width = max_width.saturating_sub(12).min(MAX_PLOT_WIDTH);
    let ch_opt = selected_ch_idx
        .and_then(|idx| session.channels().get(idx))
        .or_else(|| session.channels().first());

    let Some(ch) = ch_opt else {
        return ChannelChart {
            title: truncate_ascii(" [2] SIGNAL GRAPH", max_width),
            body: " No channels in session.".to_owned(),
            annotation: String::new(),
            color_slot: 0,
        };
    };

    let color_slot = channel_color_slot(ch.label());
    let frame = FrameIndex::new(cursor_frame);
    let elapsed_ms = session.timestamp_ms(frame).unwrap_or(0);
    let ts_s = f64::from(elapsed_ms) / 1_000.0;
    let time_str = format_elapsed_ms(elapsed_ms);

    if ch.values().as_numeric().is_none() {
        return format_status_chart(
            ch,
            frame,
            cursor_frame,
            ts_s,
            &time_str,
            register,
            color_slot,
            max_width,
        );
    }

    if plot_width < 4 {
        return format_empty_numeric_chart(
            ch,
            cursor_frame,
            ts_s,
            &time_str,
            " Terminal too narrow for chart.",
            register,
            color_slot,
            max_width,
        );
    }

    let (win_start, win_end, is_zoomed) = resolve_view_window(session.frame_count(), view_window);
    let owned_sample;
    let sampled = match cached_window {
        Some(Some(cached)) => cached,
        Some(None) => {
            return format_empty_numeric_chart(
                ch,
                cursor_frame,
                ts_s,
                &time_str,
                " No finite numeric samples in window.",
                register,
                color_slot,
                max_width,
            );
        }
        None => {
            if let Some(fresh) =
                sample_window_buckets(session, ch, win_start, win_end, plot_width * 2)
            {
                owned_sample = fresh;
                &owned_sample
            } else {
                return format_empty_numeric_chart(
                    ch,
                    cursor_frame,
                    ts_s,
                    &time_str,
                    " No finite numeric samples in window.",
                    register,
                    color_slot,
                    max_width,
                );
            }
        }
    };

    let mut chart = build_numeric_chart_from_window(
        session,
        ch,
        sampled,
        win_start,
        win_end,
        is_zoomed,
        cursor_frame,
        evidence_window,
        register,
        rows,
        plot_width,
        max_width,
        color_slot,
        ts_s,
        &time_str,
    );
    if !show_x_axis {
        // Keep only the `rows` Braille plot lines (drop the bottom 2 X-axis lines).
        chart.body = chart.body.lines().take(rows).collect::<Vec<_>>().join("\n");
    }
    chart
}

/// Renders a compact 1-line driving-phase `REGIONS` strip aligned 1-to-1 with
/// the Braille chart's horizontal plot columns for the active `view_window`.
#[must_use]
pub fn render_regions_track(
    session: &Session,
    regions: &[DrivingRegion],
    view_window: Option<(usize, usize)>,
    cursor_frame: usize,
    register: Register,
    max_width: usize,
) -> String {
    let plot_width = max_width.saturating_sub(12).min(MAX_PLOT_WIDTH);
    if plot_width < 4 || regions.is_empty() || session.frame_count() == 0 {
        return truncate_ascii(" REGIONS  (no driving phases detected)", max_width);
    }

    let (win_start, win_end, _) = resolve_view_window(session.frame_count(), view_window);
    let mut strip: Vec<char> = vec!['─'; plot_width];

    for region in regions {
        let rs = region.start_frame.as_usize();
        let re = region.end_frame.as_usize();
        if re < win_start || rs > win_end {
            continue;
        }
        let clipped_s = rs.max(win_start);
        let clipped_e = re.min(win_end);
        let col_s = frame_to_col(clipped_s, win_start, win_end, plot_width);
        let col_e = frame_to_col(clipped_e, win_start, win_end, plot_width);
        if col_s < plot_width {
            strip[col_s] = '│';
        }
        let span = col_e.saturating_sub(col_s).saturating_add(1);
        let label = match register {
            Register::Plain => region.phase.plain_label(),
            Register::Tech => region.phase.short_label(),
        };
        let chars: Vec<char> = label.chars().collect();
        if span >= chars.len() + 2 {
            let offset = col_s + (span - chars.len()) / 2;
            for (k, ch) in chars.into_iter().enumerate() {
                if offset + k < plot_width {
                    strip[offset + k] = ch;
                }
            }
        } else if span >= 2
            && let Some(&first) = chars.first()
            && col_s + 1 < plot_width
        {
            strip[col_s + 1] = first;
        }
    }

    if cursor_frame >= win_start && cursor_frame <= win_end {
        let cur_col = frame_to_col(cursor_frame, win_start, win_end, plot_width);
        if cur_col < plot_width {
            strip[cur_col] = '▼';
        }
    }

    let track: String = strip.into_iter().collect();
    truncate_ascii(&format!(" REGIONS  {track}"), max_width)
}

#[expect(
    clippy::too_many_arguments,
    reason = "pure helper renders a resolved SampledWindow into a ChannelChart"
)]
fn build_numeric_chart_from_window(
    session: &Session,
    ch: &Channel,
    sampled: &SampledWindow,
    win_start: usize,
    win_end: usize,
    is_zoomed: bool,
    cursor_frame: usize,
    evidence_window: Option<(usize, usize)>,
    register: Register,
    rows: usize,
    plot_width: usize,
    max_width: usize,
    color_slot: usize,
    ts_s: f64,
    time_str: &str,
) -> ChannelChart {
    let (axis_min, axis_max) = nice_axis_bounds(sampled.min, sampled.max);
    let cursor_col = (cursor_frame >= win_start && cursor_frame <= win_end)
        .then(|| frame_to_col(cursor_frame, win_start, win_end, plot_width));
    let (ruler, x_ticks) = build_time_x_axis(
        session,
        win_start,
        win_end,
        cursor_frame,
        evidence_window,
        plot_width,
    );
    let corner_unit = match register {
        Register::Plain => String::new(),
        Register::Tech => truncate_ascii(ch.unit().as_str(), 7),
    };
    let body = render_braille_chart_body(
        &sampled.buckets,
        axis_min,
        axis_max,
        rows,
        plot_width,
        cursor_col,
        &corner_unit,
        &ruler,
        &x_ticks,
    );

    let cur_val = ch.numeric_at(FrameIndex::new(cursor_frame)).map(f64::from);
    let zoom_tag = is_zoomed.then(|| {
        let ws = format_elapsed_ms(
            session
                .timestamp_ms(FrameIndex::new(win_start))
                .unwrap_or(0),
        );
        let we = format_elapsed_ms(session.timestamp_ms(FrameIndex::new(win_end)).unwrap_or(0));
        format!("{ws}-{we}")
    });
    let raw_title = format_chart_title(
        ch,
        cur_val,
        cursor_frame,
        time_str,
        zoom_tag.as_deref(),
        register,
    );
    let raw_note = channel_annotation(
        ch,
        cursor_frame,
        ts_s,
        cur_val,
        Some(sampled.min),
        Some(sampled.max),
        register,
    );

    ChannelChart {
        title: truncate_ascii(&raw_title, max_width),
        body,
        annotation: truncate_ascii(&raw_note, max_width),
        color_slot,
    }
}

/// Resolves an optional `(start, end)` zoom window against `total_frames`.
#[must_use]
pub fn resolve_view_window(
    total_frames: usize,
    view_window: Option<(usize, usize)>,
) -> (usize, usize, bool) {
    let last_frame = total_frames.saturating_sub(1);
    let (win_start, win_end) = match view_window {
        Some((a, b)) if total_frames > 1 => {
            let s = a.min(last_frame);
            (s, b.min(last_frame).max(s))
        }
        _ => (0, last_frame),
    };
    let is_zoomed = total_frames > 1 && (win_start > 0 || win_end < last_frame);
    (win_start, win_end, is_zoomed)
}

#[expect(
    clippy::too_many_arguments,
    reason = "helper formats empty/narrow numeric chart fallback"
)]
fn format_empty_numeric_chart(
    ch: &Channel,
    cursor_frame: usize,
    ts_s: f64,
    time_str: &str,
    message: &str,
    register: Register,
    color_slot: usize,
    max_width: usize,
) -> ChannelChart {
    let title = format_chart_title(ch, None, cursor_frame, time_str, None, register);
    ChannelChart {
        title: truncate_ascii(&title, max_width),
        body: truncate_ascii(message, max_width),
        annotation: truncate_ascii(
            &channel_annotation(ch, cursor_frame, ts_s, None, None, None, register),
            max_width,
        ),
        color_slot,
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "helper formats categorical/empty channel fallback chart"
)]
fn format_status_chart(
    ch: &Channel,
    frame: FrameIndex,
    cursor_frame: usize,
    ts_s: f64,
    time_str: &str,
    register: Register,
    color_slot: usize,
    max_width: usize,
) -> ChannelChart {
    let cur = ch.category_at(frame).unwrap_or("-");
    let display_name = match register {
        Register::Plain => plain_channel_name(ch.label()),
        Register::Tech => ch.label().to_owned(),
    };
    let body = match register {
        Register::Plain => format!(" Current state at {time_str}: {cur}"),
        Register::Tech => format!(" Current state at F{cursor_frame} ({time_str}): {cur}"),
    };
    ChannelChart {
        title: truncate_ascii(&format!(" [2] {display_name} (status)"), max_width),
        body: truncate_ascii(&body, max_width),
        annotation: truncate_ascii(
            &channel_annotation(ch, cursor_frame, ts_s, None, None, None, register),
            max_width,
        ),
        color_slot,
    }
}

/// Finds the frame index of the maximum finite numeric sample in `ch_idx`.
#[must_use]
pub fn channel_peak_frame(session: &Session, ch_idx: usize) -> Option<usize> {
    let slice = session.channels().get(ch_idx)?.values().as_numeric()?;
    let mut best: Option<(usize, f32)> = None;
    for (f, sample) in slice.iter().enumerate() {
        if let Some(v) = sample.filter(|v| v.is_finite())
            && best.is_none_or(|(_, cur)| v > cur)
        {
            best = Some((f, v));
        }
    }
    best.map(|(f, _)| f)
}

fn format_chart_title(
    ch: &Channel,
    cur_val: Option<f64>,
    cursor_frame: usize,
    time_str: &str,
    zoom_tag: Option<&str>,
    register: Register,
) -> String {
    let zoom_suffix = zoom_tag.map_or_else(String::new, |z| format!(" [zoom {z}]"));
    match register {
        Register::Plain => {
            let name = plain_channel_name(ch.label());
            let unit_word = plain_unit_name(ch.unit().as_str());
            let cur_part = match cur_val {
                Some(v) if !unit_word.is_empty() => format!("now {v:.1} {unit_word}"),
                Some(v) => format!("now {v:.1}"),
                None if !unit_word.is_empty() => format!("no reading ({unit_word})"),
                None => "no reading".to_owned(),
            };
            format!(" [2] {name} | {cur_part} | at {time_str}{zoom_suffix}")
        }
        Register::Tech => {
            let cur_str = cur_val.map_or_else(|| "-".to_owned(), |v| format!("{v:.1}"));
            let unit_part = if ch.unit().as_str().is_empty() {
                String::new()
            } else {
                format!(" {}", ch.unit())
            };
            format!(
                " [2] {} | {cur_str}{unit_part} | F{cursor_frame} {time_str}{zoom_suffix}",
                ch.label()
            )
        }
    }
}

/// Renders the deterministic diagnostic bin table in `[PLAIN]` or `[TECH]` register,
/// fitted to `max_width` so table rows never wrap onto extra lines.
#[must_use]
pub fn render_diagnostic_bins(
    analysis: &SessionAnalysis,
    view: BinView,
    register: Register,
    max_width: usize,
) -> String {
    let bins: &[TrimBin] = match view {
        BinView::Airflow => &analysis.trim_by_airflow,
        BinView::Map => &analysis.trim_by_map,
        BinView::Rpm => &analysis.trim_by_rpm,
    };

    match register {
        Register::Plain => render_bins_plain(analysis, bins, max_width),
        Register::Tech => render_bins_tech(analysis, bins, max_width),
    }
}

/// Renders side-by-side fuel-trim bin deltas between a primary recording (`A`)
/// and a comparison recording (`B`) in `[PLAIN]` or `[TECH]` register.
#[must_use]
pub fn render_comparison_bins(
    primary: &SessionAnalysis,
    compare: &SessionAnalysis,
    primary_name: &str,
    compare_name: &str,
    view: BinView,
    register: Register,
    max_width: usize,
) -> String {
    let bins_a: &[TrimBin] = match view {
        BinView::Airflow => &primary.trim_by_airflow,
        BinView::Map => &primary.trim_by_map,
        BinView::Rpm => &primary.trim_by_rpm,
    };
    let bins_b: &[TrimBin] = match view {
        BinView::Airflow => &compare.trim_by_airflow,
        BinView::Map => &compare.trim_by_map,
        BinView::Rpm => &compare.trim_by_rpm,
    };

    if bins_a.is_empty() && bins_b.is_empty() {
        return truncate_ascii(
            match register {
                Register::Plain => " No fuel balance data available in either drive.",
                Register::Tech => " No Closed-Loop fuel-trim bins in either session.",
            },
            max_width,
        );
    }

    let mut labels: Vec<&str> = Vec::new();
    for b in bins_a.iter().chain(bins_b.iter()) {
        let lbl: &str = &b.label;
        if !labels.contains(&lbl) {
            labels.push(lbl);
        }
    }

    let a_short = truncate_ascii(primary_name, 14);
    let b_short = truncate_ascii(compare_name, 14);
    let mut lines = Vec::with_capacity(labels.len() + 2);
    match register {
        Register::Plain => {
            lines.push(truncate_ascii(
                &format!(" DRIVE A: {a_short}  vs  DRIVE B: {b_short}"),
                max_width,
            ));
            lines.push(truncate_ascii(
                " ENGINE LOAD       DRIVE A   DRIVE B    CHANGE",
                max_width,
            ));
        }
        Register::Tech => {
            lines.push(truncate_ascii(
                &format!(" A: {a_short}  vs  B: {b_short}"),
                max_width,
            ));
            lines.push(truncate_ascii(
                " BIN               A TOTAL   B TOTAL    DELTA (B-A)",
                max_width,
            ));
        }
    }

    for label in labels {
        let val_a = bins_a
            .iter()
            .find(|b| &*b.label == label)
            .map(|b| b.mean_total);
        let val_b = bins_b
            .iter()
            .find(|b| &*b.label == label)
            .map(|b| b.mean_total);
        let col_a = val_a.map_or_else(|| "     -".to_owned(), |v| format!("{v:+6.1}%"));
        let col_b = val_b.map_or_else(|| "     -".to_owned(), |v| format!("{v:+6.1}%"));
        let delta = match (val_a, val_b) {
            (Some(a), Some(b)) => {
                let d = b - a;
                let improved = b.abs() + 1.0 < a.abs();
                let worsened = b.abs() > a.abs() + 1.0;
                match register {
                    Register::Plain if d.abs() < 1.0 => " steady".to_owned(),
                    Register::Plain if improved => format!(" {d:+.1}% (closer to normal)"),
                    Register::Plain if worsened => format!(" {d:+.1}% (further off)"),
                    Register::Plain => format!(" {d:+.1}%"),
                    Register::Tech if d.abs() < 1.0 => format!("{d:+6.1}% (steady)"),
                    Register::Tech if improved => format!("{d:+6.1}% (better)"),
                    Register::Tech if worsened => format!("{d:+6.1}% (worse)"),
                    Register::Tech => format!("{d:+6.1}%"),
                }
            }
            _ => "      -".to_owned(),
        };
        let row_label = truncate_ascii(label, 16);
        lines.push(truncate_ascii(
            &format!(" {row_label:<16}  {col_a}   {col_b}   {delta}"),
            max_width,
        ));
    }
    lines.join("\n")
}

/// Renders side-by-side deterministic summary deltas (fuel-trim endpoints,
/// key-on sensor parity, peak pressures, and EVAP split) in `[PLAIN]` or `[TECH]`.
#[must_use]
pub fn render_comparison_summary(
    primary: &SessionAnalysis,
    compare: &SessionAnalysis,
    primary_name: &str,
    compare_name: &str,
    register: Register,
    max_width: usize,
) -> String {
    let a_short = truncate_ascii(primary_name, 16);
    let b_short = truncate_ascii(compare_name, 16);
    match register {
        Register::Plain => {
            render_comparison_summary_plain(primary, compare, &a_short, &b_short, max_width)
        }
        Register::Tech => {
            render_comparison_summary_tech(primary, compare, &a_short, &b_short, max_width)
        }
    }
}

fn push_metric_pair(
    lines: &mut Vec<String>,
    label: &str,
    pair: (Option<f64>, Option<f64>),
    unit: &str,
    decimals: usize,
    missing: &str,
    max_width: usize,
) {
    let row = match pair {
        (Some(va), Some(vb)) => {
            let d = vb - va;
            format!(" - {label}: A {va:.decimals$} vs B {vb:.decimals$} {unit} ({d:+.decimals$})")
        }
        (Some(va), None) => format!(" - {label}: A {va:.decimals$} {unit} | B {missing}"),
        (None, Some(vb)) => format!(" - {label}: A {missing} | B {vb:.decimals$} {unit}"),
        (None, None) => return,
    };
    lines.push(truncate_ascii(&row, max_width));
}

fn render_comparison_summary_plain(
    primary: &SessionAnalysis,
    compare: &SessionAnalysis,
    a_short: &str,
    b_short: &str,
    max_width: usize,
) -> String {
    let mut lines = vec![truncate_ascii(
        &format!(" Drive A ({a_short}) vs Drive B ({b_short})  [:uncompare to exit]"),
        max_width,
    )];
    match (
        primary.trim_by_airflow.first(),
        compare.trim_by_airflow.first(),
    ) {
        (Some(a_idle), Some(b_idle)) => {
            let d = b_idle.mean_total - a_idle.mean_total;
            let verdict = if d.abs() < 1.0 {
                "about the same"
            } else if b_idle.mean_total.abs() < a_idle.mean_total.abs() {
                "closer to normal"
            } else {
                "further from normal"
            };
            lines.push(truncate_ascii(
                &format!(
                    " - Idle fuel adjustment: A {:+.1}% vs B {:+.1}% ({d:+.1}%, {verdict}).",
                    a_idle.mean_total, b_idle.mean_total
                ),
                max_width,
            ));
        }
        (Some(a_idle), None) => lines.push(truncate_ascii(
            &format!(
                " - Idle fuel adjustment: A {:+.1}% | B not recorded.",
                a_idle.mean_total
            ),
            max_width,
        )),
        (None, Some(b_idle)) => lines.push(truncate_ascii(
            &format!(
                " - Idle fuel adjustment: A not recorded | B {:+.1}%.",
                b_idle.mean_total
            ),
            max_width,
        )),
        (None, None) => {}
    }
    push_metric_pair(
        &mut lines,
        "Key-on pressure match error",
        (
            primary.koeo_map_baro.as_ref().map(|k| k.abs_delta),
            compare.koeo_map_baro.as_ref().map(|k| k.abs_delta),
        ),
        "kilopascals",
        1,
        "not recorded",
        max_width,
    );
    push_metric_pair(
        &mut lines,
        "Peak intake pressure",
        (
            primary.boost_peak.as_ref().map(|p| p.value),
            compare.boost_peak.as_ref().map(|p| p.value),
        ),
        "kilopascals",
        1,
        "not recorded",
        max_width,
    );
    push_metric_pair(
        &mut lines,
        "Peak fuel pump pressure",
        (
            primary.frp_peak.as_ref().map(|p| p.value),
            compare.frp_peak.as_ref().map(|p| p.value),
        ),
        "kilopascals",
        0,
        "not recorded",
        max_width,
    );
    lines.join("\n")
}

fn render_comparison_summary_tech(
    primary: &SessionAnalysis,
    compare: &SessionAnalysis,
    a_short: &str,
    b_short: &str,
    max_width: usize,
) -> String {
    let mut lines = vec![
        truncate_ascii(
            &format!(" Compare A ({a_short}) vs B ({b_short})  [:uncompare to exit]"),
            max_width,
        ),
        truncate_ascii(
            &format!(
                " - Frames: A {} ({} CL) | B {} ({} CL)",
                primary.frame_count,
                primary.closed_loop_frames,
                compare.frame_count,
                compare.closed_loop_frames
            ),
            max_width,
        ),
    ];
    match (
        primary.trim_by_airflow.first(),
        compare.trim_by_airflow.first(),
    ) {
        (Some(a_idle), Some(b_idle)) => {
            let d = b_idle.mean_total - a_idle.mean_total;
            let tag = if d.abs() < 1.0 {
                "steady"
            } else if b_idle.mean_total.abs() < a_idle.mean_total.abs() {
                "better"
            } else {
                "worse"
            };
            lines.push(truncate_ascii(
                &format!(
                    " - Idle trim: A {:+.1}% | B {:+.1}% | delta {d:+.1}% ({tag})",
                    a_idle.mean_total, b_idle.mean_total
                ),
                max_width,
            ));
        }
        (Some(a_idle), None) => lines.push(truncate_ascii(
            &format!(" - Idle trim: A {:+.1}% | B n/a", a_idle.mean_total),
            max_width,
        )),
        (None, Some(b_idle)) => lines.push(truncate_ascii(
            &format!(" - Idle trim: A n/a | B {:+.1}%", b_idle.mean_total),
            max_width,
        )),
        (None, None) => {}
    }
    push_metric_pair(
        &mut lines,
        "KOEO |MAP-Baro|",
        (
            primary.koeo_map_baro.as_ref().map(|k| k.abs_delta),
            compare.koeo_map_baro.as_ref().map(|k| k.abs_delta),
        ),
        "kPa",
        1,
        "n/a",
        max_width,
    );
    push_metric_pair(
        &mut lines,
        "Boost peak",
        (
            primary.boost_peak.as_ref().map(|p| p.value),
            compare.boost_peak.as_ref().map(|p| p.value),
        ),
        "kPa",
        1,
        "n/a",
        max_width,
    );
    push_metric_pair(
        &mut lines,
        "FRP peak",
        (
            primary.frp_peak.as_ref().map(|p| p.value),
            compare.frp_peak.as_ref().map(|p| p.value),
        ),
        "kPa",
        0,
        "n/a",
        max_width,
    );
    lines.join("\n")
}

/// Renders validated report findings, or deterministic auto-annotations when no
/// `report.json` is loaded, fitted to `max_width` and windowed to `max_rows`
/// in `[PLAIN]` or `[TECH]` register.
#[must_use]
pub fn render_findings(
    report: Option<&DiagnosticReport>,
    analysis: Option<&SessionAnalysis>,
    register: Register,
    selected_finding: usize,
    max_width: usize,
    max_rows: usize,
) -> String {
    if let Some(rep) = report {
        return render_verified_report(rep, register, selected_finding, max_width, max_rows);
    }
    let Some(an) = analysis else {
        return " No session loaded.".to_owned();
    };
    render_auto_summary(an, register, max_width)
}

/// Extracts the first `FrameRange` evidence window from a finding, if present.
#[must_use]
pub fn finding_frame_range(finding: &veda_core::Finding) -> Option<(usize, usize)> {
    finding.evidence.iter().find_map(|anchor| match anchor {
        EvidenceAnchor::FrameRange {
            start_frame,
            end_frame,
            ..
        } => Some((*start_frame, *end_frame)),
        _ => None,
    })
}

/// Finds the earliest frame where the scanner's initial PID sweep has populated
/// active channels, so opening a recording shows real values instead of `-`
/// warmup placeholders while preserving honest nulls when scrubbing back to `0:00`.
#[must_use]
pub fn initial_cursor_frame(session: &Session) -> usize {
    let total = session.frame_count();
    if total <= 1 {
        return 0;
    }
    let warmup_limit = (total / 5).clamp(1, total);
    let mut ready_frame = 0;
    for ch in session.channels() {
        let first_valid = match ch.values() {
            ChannelValues::Numeric(slice) => slice
                .iter()
                .take(warmup_limit)
                .position(|v| v.is_some_and(f32::is_finite)),
            ChannelValues::Categorical(col) => {
                (0..warmup_limit).find(|&f| col.get(FrameIndex::new(f)).is_some())
            }
        };
        if let Some(f) = first_valid {
            ready_frame = ready_frame.max(f);
        }
    }
    ready_frame
}

/// Picks a useful default numeric channel index on session load instead of
/// starting on a flat status counter like `# Of DTCs Stored`.
#[must_use]
pub fn default_channel_index(session: &Session) -> usize {
    let preferred = [
        "long term fuel trim",
        "intake manifold absolute pressure",
        "intake map",
        "engine rpm",
        "fuel rail pressure",
    ];
    for needle in preferred {
        if let Some(idx) = session.channels().iter().position(|ch| {
            ch.values().as_numeric().is_some() && ch.label().to_ascii_lowercase().contains(needle)
        }) {
            return idx;
        }
    }
    session
        .channels()
        .iter()
        .position(|ch| ch.values().as_numeric().is_some())
        .unwrap_or(0)
}

/// Strips terminal control characters (including `\n`, `\r`, `\t`, `ESC`) and
/// Unicode bidirectional override controls from untrusted text before display
/// or stderr output.
#[must_use]
pub fn sanitize_for_terminal(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if matches!(
            ch,
            '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{061C}'
        ) {
            continue;
        }
        if ch.is_control() {
            if matches!(ch, '\n' | '\r' | '\t') {
                out.push(' ');
            }
            continue;
        }
        out.push(ch);
    }
    out
}

/// Sanitizes and truncates `text` to at most `max_chars` characters, appending `~` if trimmed.
#[must_use]
pub fn truncate_ascii(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let clean = sanitize_for_terminal(text);
    if clean.chars().count() <= max_chars {
        return clean;
    }
    if max_chars == 1 {
        return "~".to_owned();
    }
    let mut out: String = clean.chars().take(max_chars - 1).collect();
    out.push('~');
    out
}

/// Returns a sanitized horizontal marquee slice of `text` of length `<= width` for `tick`.
///
/// If `text` fits in `width`, returns it unchanged. Otherwise pauses briefly
/// at the start, scrolls 1 character per tick across the full string, pauses
/// at the end, and loops back to the beginning.
#[must_use]
pub fn scroll_window(text: &str, width: usize, tick: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let clean = sanitize_for_terminal(text);
    let char_len = clean.chars().count();
    if char_len <= width {
        return clean;
    }
    let max_offset = char_len - width;
    let pause_ticks = 3;
    let cycle = pause_ticks + max_offset + pause_ticks + 1;
    let step = tick % cycle;
    let offset = if step < pause_ticks {
        0
    } else if step <= pause_ticks + max_offset {
        step - pause_ticks
    } else {
        max_offset
    };
    let start_byte = clean
        .char_indices()
        .nth(offset)
        .map_or(clean.len(), |(idx, _)| idx);
    let end_byte = clean
        .char_indices()
        .nth(offset + width)
        .map_or(clean.len(), |(idx, _)| idx);
    clean[start_byte..end_byte].to_owned()
}

fn render_bins_tech(analysis: &SessionAnalysis, bins: &[TrimBin], max_width: usize) -> String {
    let mut lines = Vec::new();
    if bins.is_empty() {
        lines.push(truncate_ascii(
            " No Closed-Loop STFT/LTFT fuel-trim channels in this session.",
            max_width,
        ));
    } else {
        // Fixed numeric columns: " " + label + " {N:>4} {STFT:>+6.1}% {LTFT:>+6.1}% {TOT:>+6.1}%"
        // Numeric tail width = 1 + 4 + 1 + 7 + 1 + 7 + 1 + 7 = 29 chars.
        let numeric_tail = 29;
        let show_bar = max_width >= 58;
        let bar_budget = if show_bar {
            max_width.saturating_sub(numeric_tail + 24).clamp(4, 14)
        } else {
            0
        };
        let label_w = if show_bar {
            max_width
                .saturating_sub(1 + numeric_tail + 2 + bar_budget)
                .clamp(12, 22)
        } else {
            max_width.saturating_sub(1 + numeric_tail).clamp(10, 22)
        };

        if show_bar {
            lines.push(truncate_ascii(
                &format!(
                    " {:<label_w$} {:>4} {:>7} {:>7} {:>7}  BAR",
                    "BIN", "N", "STFT", "LTFT", "TOTAL"
                ),
                max_width,
            ));
        } else {
            lines.push(truncate_ascii(
                &format!(
                    " {:<label_w$} {:>4} {:>7} {:>7} {:>7}",
                    "BIN", "N", "STFT", "LTFT", "TOTAL"
                ),
                max_width,
            ));
        }

        for bin in bins {
            let lbl = truncate_ascii(&bin.label, label_w);
            let row = if show_bar {
                let bar: String = "#".repeat(bin_bar_width(bin.mean_total, bar_budget));
                format!(
                    " {lbl:<label_w$} {:>4} {:>+6.1}% {:>+6.1}% {:>+6.1}%  {bar}",
                    bin.sample_count, bin.mean_stft, bin.mean_ltft, bin.mean_total
                )
            } else {
                format!(
                    " {lbl:<label_w$} {:>4} {:>+6.1}% {:>+6.1}% {:>+6.1}%",
                    bin.sample_count, bin.mean_stft, bin.mean_ltft, bin.mean_total
                )
            };
            lines.push(truncate_ascii(&row, max_width));
        }
    }

    let mut summary_parts = Vec::new();
    if let Some(ref p) = analysis.koeo_map_baro {
        summary_parts.push(format!(
            "KOEO MAP={:.1} Baro={:.1} (d={:.1} kPa)",
            p.primary_mean, p.reference_mean, p.abs_delta
        ));
    }
    if let Some(ref p) = analysis.koeo_iat_ambient {
        summary_parts.push(format!("KOEO IAT-Amb={:.1} degC", p.abs_delta));
    }
    if let Some(ref pk) = analysis.boost_peak {
        summary_parts.push(format!("Peak MAP={:.1} kPa @{}", pk.value, pk.frame));
    }
    if let Some(ref pk) = analysis.frp_peak {
        summary_parts.push(format!("Peak FRP={:.0} kPa @{}", pk.value, pk.frame));
    }
    if let Some(ref ev) = analysis.evap_correlation
        && let Some(off) = ev.purge_off_mean_total
    {
        summary_parts.push(format!(
            "EVAP off trim={off:+.1}% (n={})",
            ev.purge_off_samples
        ));
    }

    if !summary_parts.is_empty() {
        lines.push(truncate_ascii(
            &format!(" {}", summary_parts.join(" | ")),
            max_width,
        ));
    }
    lines.join("\n")
}

fn render_bins_plain(analysis: &SessionAnalysis, bins: &[TrimBin], max_width: usize) -> String {
    let mut lines = Vec::new();
    if bins.is_empty() {
        lines.push(truncate_ascii(
            " This recording does not include fuel adjustment sensors.",
            max_width,
        ));
    } else {
        let cond_w = 18.min(max_width.saturating_sub(24).max(12));
        let meaning_w = max_width.saturating_sub(1 + cond_w + 1 + 4 + 1 + 8 + 2);
        if meaning_w >= 12 {
            lines.push(truncate_ascii(
                &format!(
                    " {:<cond_w$} {:>4} {:>8}  MEANING",
                    "CONDITION", "CNT", "FUEL ADD"
                ),
                max_width,
            ));
        } else {
            lines.push(truncate_ascii(
                &format!(" {:<cond_w$} {:>4} {:>8}", "CONDITION", "CNT", "FUEL ADD"),
                max_width,
            ));
        }
        for bin in bins {
            let condition = truncate_ascii(plain_bin_label(&bin.label), cond_w);
            let row = if meaning_w >= 12 {
                let meaning = truncate_ascii(plain_trim_verdict(bin.mean_total), meaning_w);
                format!(
                    " {condition:<cond_w$} {:>4} {:>+7.1}%  {meaning}",
                    bin.sample_count, bin.mean_total
                )
            } else {
                format!(
                    " {condition:<cond_w$} {:>4} {:>+7.1}%",
                    bin.sample_count, bin.mean_total
                )
            };
            lines.push(truncate_ascii(&row, max_width));
        }
    }

    if let Some(ref p) = analysis.koeo_map_baro {
        let verdict = if p.abs_delta <= 3.0 {
            "matches outside air pressure (sensor looks accurate)"
        } else {
            "differs from outside air pressure (check sensor)"
        };
        lines.push(truncate_ascii(
            &format!(" Key-on before start: intake air pressure {verdict}."),
            max_width,
        ));
    }
    if let Some(ref pk) = analysis.boost_peak {
        lines.push(truncate_ascii(
            &format!(
                " Highest intake air pressure: {:.1} kilopascals at frame {}.",
                pk.value,
                pk.frame.as_usize()
            ),
            max_width,
        ));
    }
    if let Some(ref ev) = analysis.evap_correlation
        && let Some(off) = ev.purge_off_mean_total
    {
        let verdict = if off >= 10.0 {
            "still adding extra fuel (rules out vapor purge valve as sole cause)"
        } else {
            "fuel balance looks normal when closed"
        };
        lines.push(truncate_ascii(
            &format!(
                " Vapor purge valve closed ({} samples): {off:+.1}%, {verdict}.",
                ev.purge_off_samples
            ),
            max_width,
        ));
    }
    lines.join("\n")
}

fn render_verified_report(
    rep: &DiagnosticReport,
    register: Register,
    selected_finding: usize,
    max_width: usize,
    max_rows: usize,
) -> String {
    let overview = match register {
        Register::Plain => rep.overview.plain_english.as_ref(),
        Register::Tech => rep.overview.technical.as_ref(),
    };
    let mut lines = vec![truncate_ascii(
        &format!(
            " Urgency: {} | {}",
            plain_or_tech_urgency(rep.urgency, register),
            overview
        ),
        max_width,
    )];

    let visible_findings = max_rows.saturating_sub(1).max(1);
    let total = rep.findings.len();
    let start = if total <= visible_findings {
        0
    } else {
        selected_finding
            .saturating_sub(visible_findings / 2)
            .min(total - visible_findings)
    };
    let end = (start + visible_findings).min(total);

    for (idx, finding) in rep.findings.iter().enumerate().take(end).skip(start) {
        let marker = if idx == selected_finding { ">" } else { " " };
        let tag = match (finding.category, register) {
            (FindingCategory::Observed, Register::Plain) => "FOUND",
            (FindingCategory::RuledOut, Register::Plain) => "OK   ",
            (FindingCategory::NextCheck, Register::Plain) => "CHECK",
            (FindingCategory::Limitation, Register::Plain) => "NOTE ",
            (FindingCategory::Observed, Register::Tech) => "OBS",
            (FindingCategory::RuledOut, Register::Tech) => "OUT",
            (FindingCategory::NextCheck, Register::Tech) => "CHK",
            (FindingCategory::Limitation, Register::Tech) => "LIM",
        };
        let title = match register {
            Register::Plain => finding.title.plain_english.as_ref(),
            Register::Tech => finding.title.technical.as_ref(),
        };
        let detail = match register {
            Register::Plain => finding.detail.plain_english.as_ref(),
            Register::Tech => finding.detail.technical.as_ref(),
        };
        let ev_tag =
            finding_frame_range(finding).map_or_else(String::new, |(a, b)| format!(" [F{a}-F{b}]"));
        lines.push(truncate_ascii(
            &format!(" {marker} [{tag}] {title}{ev_tag} - {detail}"),
            max_width,
        ));
    }
    lines.join("\n")
}

fn render_auto_summary(analysis: &SessionAnalysis, register: Register, max_width: usize) -> String {
    match register {
        Register::Plain => render_auto_summary_plain(analysis, max_width),
        Register::Tech => render_auto_summary_tech(analysis, max_width),
    }
}

fn render_auto_summary_plain(analysis: &SessionAnalysis, max_width: usize) -> String {
    let mut lines = vec![truncate_ascii(
        " Automatic summary (press o to load a verified report):",
        max_width,
    )];
    if let (Some(idle), Some(high)) = (
        analysis.trim_by_airflow.first(),
        analysis.trim_by_airflow.last(),
    ) && analysis.trim_by_airflow.len() >= 2
    {
        let msg = if idle.mean_total > 15.0 && high.mean_total.abs() < 10.0 {
            format!(
                " - Adding {:+.1}% fuel at idle, drops to {:+.1}% under load (air leak pattern).",
                idle.mean_total, high.mean_total
            )
        } else {
            format!(
                " - Fuel adjustment ranges from {:+.1}% (idle) to {:+.1}% (heavy load).",
                idle.mean_total, high.mean_total
            )
        };
        lines.push(truncate_ascii(&msg, max_width));
    }
    if let Some(ref p) = analysis.koeo_map_baro {
        lines.push(truncate_ascii(
            &format!(
                " - Key-on intake pressure ({:.1}) matched outside air ({:.1}): sensor healthy.",
                p.primary_mean, p.reference_mean
            ),
            max_width,
        ));
    }
    if let Some(ref pk) = analysis.frp_peak {
        lines.push(truncate_ascii(
            &format!(
                " - Fuel pump reached {:.0} kilopascals under load.",
                pk.value
            ),
            max_width,
        ));
    }
    if let Some(ref ev) = analysis.evap_correlation
        && let Some(off) = ev.purge_off_mean_total
    {
        let msg = if off >= 10.0 {
            format!(
                " - With fuel vapor purge valve closed, engine still added {off:+.1}% fuel (rules out purge valve as sole cause)."
            )
        } else {
            format!(
                " - With fuel vapor purge valve closed, fuel adjustment was {off:+.1}% (normal)."
            )
        };
        lines.push(truncate_ascii(&msg, max_width));
    }
    lines.join("\n")
}

fn render_auto_summary_tech(analysis: &SessionAnalysis, max_width: usize) -> String {
    let mut lines = vec![
        truncate_ascii(
            " Auto-analysis (--report <file.json> or o to open verified report):",
            max_width,
        ),
        truncate_ascii(
            &format!(
                " - Frames: {} total | {} Closed-Loop (CL)",
                analysis.frame_count, analysis.closed_loop_frames
            ),
            max_width,
        ),
    ];
    if let (Some(idle), Some(high)) = (
        analysis.trim_by_airflow.first(),
        analysis.trim_by_airflow.last(),
    ) {
        lines.push(truncate_ascii(
            &format!(
                " - Airflow trim: {} {:+.1}% (n={}) -> {} {:+.1}% (n={})",
                idle.label,
                idle.mean_total,
                idle.sample_count,
                high.label,
                high.mean_total,
                high.sample_count
            ),
            max_width,
        ));
    }
    if let Some(ref pk) = analysis.boost_peak {
        let frp = analysis.frp_peak.as_ref().map_or_else(
            || "-".to_owned(),
            |f| format!("{:.0} kPa @{}", f.value, f.frame),
        );
        lines.push(truncate_ascii(
            &format!(
                " - Boost peak: {:.1} kPa @{} | FRP peak: {frp}",
                pk.value, pk.frame
            ),
            max_width,
        ));
    }
    lines.join("\n")
}

/// Samples `(min, max)` finite values for `sub_cols` Braille sub-columns
/// across `[win_start..=win_end]` by directly borrowing the numeric slice.
#[must_use]
pub fn sample_window_buckets(
    session: &Session,
    ch: &Channel,
    win_start: usize,
    win_end: usize,
    sub_cols: usize,
) -> Option<SampledWindow> {
    let total_frames = session.frame_count();
    let slice = ch.values().as_numeric()?;
    if total_frames == 0 || slice.is_empty() || sub_cols == 0 {
        return None;
    }
    let last_idx = slice.len() - 1;
    let clamped_start = win_start.min(last_idx);
    let clamped_end = win_end.min(last_idx).max(clamped_start);
    let win_len = clamped_end - clamped_start + 1;
    let mut buckets: Vec<Option<(f64, f64)>> = vec![None; sub_cols];
    let mut min_v = f64::INFINITY;
    let mut max_v = f64::NEG_INFINITY;

    if win_len <= sub_cols {
        for (sc, slot) in buckets.iter_mut().enumerate() {
            let f = clamped_start + (sc * win_len) / sub_cols;
            if let Some(v) = slice[f].filter(|v| v.is_finite()) {
                let vf = f64::from(v);
                min_v = min_v.min(vf);
                max_v = max_v.max(vf);
                *slot = Some((vf, vf));
            }
        }
    } else {
        for (sc, slot) in buckets.iter_mut().enumerate() {
            let f_lo = clamped_start + (sc * win_len) / sub_cols;
            let f_hi = (clamped_start + ((sc + 1) * win_len) / sub_cols)
                .saturating_sub(1)
                .max(f_lo)
                .min(clamped_end);
            let mut b_min = f64::INFINITY;
            let mut b_max = f64::NEG_INFINITY;
            for sample in &slice[f_lo..=f_hi] {
                if let Some(v) = sample.filter(|v| v.is_finite()) {
                    let vf = f64::from(v);
                    b_min = b_min.min(vf);
                    b_max = b_max.max(vf);
                }
            }
            if b_min.is_finite() && b_max.is_finite() {
                min_v = min_v.min(b_min);
                max_v = max_v.max(b_max);
                *slot = Some((b_min, b_max));
            }
        }
    }

    if !min_v.is_finite() || !max_v.is_finite() {
        return None;
    }
    Some(SampledWindow {
        buckets,
        min: min_v,
        max: max_v,
    })
}

fn frame_to_col(frame: usize, win_start: usize, win_end: usize, plot_width: usize) -> usize {
    if plot_width <= 1 || win_end <= win_start {
        return 0;
    }
    let clamped = frame.clamp(win_start, win_end);
    let win_span = win_end - win_start;
    ((clamped - win_start) * (plot_width - 1)) / win_span
}

fn build_time_x_axis(
    session: &Session,
    win_start: usize,
    win_end: usize,
    cursor_frame: usize,
    evidence_window: Option<(usize, usize)>,
    plot_width: usize,
) -> (String, String) {
    let mut ruler = vec!['-'; plot_width];
    if let Some((a, b)) = evidence_window
        && b >= win_start
        && a <= win_end
    {
        let start_col = frame_to_col(a, win_start, win_end, plot_width);
        let end_col = frame_to_col(b, win_start, win_end, plot_width).max(start_col);
        for cell in ruler
            .iter_mut()
            .take(end_col.min(plot_width - 1) + 1)
            .skip(start_col.min(plot_width - 1))
        {
            *cell = '=';
        }
    }

    let t_start_ms = session
        .timestamp_ms(FrameIndex::new(win_start))
        .unwrap_or(0);
    let t_end_ms = session.timestamp_ms(FrameIndex::new(win_end)).unwrap_or(0);
    let span_ms = t_end_ms.saturating_sub(t_start_ms);

    let mut label_buf = vec![' '; plot_width];
    let mut last_end: usize = 0;

    let mut place_tick = |t_ms: u32, col: usize, mark_ruler: bool| {
        if mark_ruler && col < ruler.len() && ruler[col] == '-' {
            ruler[col] = '┬';
        }
        let lbl = format_elapsed_ms(t_ms);
        let lbl_len = lbl.len();
        if lbl_len > plot_width {
            return;
        }
        let start = if col == 0 {
            0
        } else if col + lbl_len >= plot_width {
            plot_width - lbl_len
        } else {
            col.saturating_sub(lbl_len / 2)
        };
        if start == 0 && last_end > 0 {
            return;
        }
        if start >= last_end + usize::from(last_end > 0) && start + lbl_len <= plot_width {
            for (i, ch) in lbl.chars().enumerate() {
                label_buf[start + i] = ch;
            }
            last_end = start + lbl_len;
        }
    };

    if span_ms == 0 {
        place_tick(t_start_ms, 0, true);
    } else {
        let step_ms = choose_time_tick_step_ms(span_ms, plot_width);
        // Always label the left edge if it's close to a clean tick or start of window.
        place_tick(t_start_ms, 0, true);

        let first_round = t_start_ms.div_ceil(step_ms).saturating_mul(step_ms);
        let mut t = if first_round == t_start_ms {
            first_round.saturating_add(step_ms)
        } else {
            first_round
        };
        while t <= t_end_ms {
            let col = usize::try_from(
                (u64::from(t - t_start_ms) * u64::try_from(plot_width - 1).unwrap_or(0))
                    / u64::from(span_ms),
            )
            .unwrap_or(0)
            .min(plot_width - 1);
            place_tick(t, col, true);
            match t.checked_add(step_ms) {
                Some(next) if next > t => t = next,
                _ => break,
            }
        }
        place_tick(t_end_ms, plot_width - 1, false);
    }

    if cursor_frame >= win_start && cursor_frame <= win_end {
        let cursor_col = frame_to_col(cursor_frame, win_start, win_end, plot_width);
        if cursor_col < ruler.len() {
            ruler[cursor_col] = '^';
        }
    }

    (ruler.into_iter().collect(), label_buf.into_iter().collect())
}

fn choose_time_tick_step_ms(span_ms: u32, plot_width: usize) -> u32 {
    const CANDIDATES: &[u32] = &[
        1_000, 2_000, 5_000, 10_000, 15_000, 30_000, 60_000, 120_000, 300_000, 600_000, 900_000,
        1_800_000, 3_600_000,
    ];
    let max_ticks = (plot_width / 9).max(2);
    for &step in CANDIDATES {
        let count = usize::try_from(span_ms / step).unwrap_or(usize::MAX);
        if count <= max_ticks {
            return step;
        }
    }
    3_600_000
}

/// Formats an elapsed timestamp in milliseconds as `m:ss` (or `h:mm:ss` for >= 1 hour).
#[must_use]
pub fn format_elapsed_ms(ms: u32) -> String {
    let total_secs = ms / 1_000;
    let hours = total_secs / 3_600;
    let mins = (total_secs % 3_600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

/// Computes clean, evenly divisible `(axis_min, axis_max)` bounds for a Y-axis
/// so the top, middle (50%), and bottom labels are readable rounded numbers.
#[must_use]
pub fn nice_axis_bounds(min_v: f64, max_v: f64) -> (f64, f64) {
    let span = (max_v - min_v).abs();
    if span < 1e-6 {
        let pad = nice_step(max_v.abs().max(1.0) * 0.25);
        return (min_v - pad, max_v + pad);
    }

    let step = nice_step(span / 4.0);
    let nice_min = (min_v / step).floor() * step;
    let mut nice_max = (max_v / step).ceil() * step;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "tick count is a small positive integer (<= 20)"
    )]
    let intervals = ((nice_max - nice_min) / step).round().max(2.0) as usize;
    if !intervals.is_multiple_of(2) {
        nice_max += step;
    }
    (nice_min, nice_max)
}

fn nice_step(raw: f64) -> f64 {
    let clamped = raw.abs().max(1e-6);
    let exp = clamped.log10().floor();
    let base = 10.0_f64.powf(exp);
    let frac = clamped / base;
    let mult = if frac <= 1.0 {
        1.0
    } else if frac <= 2.0 {
        2.0
    } else if frac <= 2.5 {
        2.5
    } else if frac <= 5.0 {
        5.0
    } else {
        10.0
    };
    mult * base
}

fn plain_unit_name(unit: &str) -> &'static str {
    match unit.trim().to_ascii_lowercase().as_str() {
        "kpa" => "kilopascals",
        "%" => "percent",
        "rpm" => "revolutions per minute",
        "degc" | "°c" | "c" => "degrees Celsius",
        "v" | "volts" => "volts",
        "km/h" => "kilometers per hour",
        "km" => "kilometers",
        "s" | "sec" => "seconds",
        "deg" => "degrees",
        "ma" => "milliamps",
        "pa" => "pascals",
        _ => "",
    }
}

fn channel_annotation(
    ch: &Channel,
    cursor_frame: usize,
    ts_s: f64,
    cur: Option<f64>,
    min_v: Option<f64>,
    max_v: Option<f64>,
    register: Register,
) -> String {
    match register {
        Register::Plain => format!(" {}", plain_channel_explanation(ch.label())),
        Register::Tech => {
            let cur_s = cur.map_or_else(|| "-".to_owned(), |v| format!("{v:.2}"));
            let min_s = min_v.map_or_else(|| "-".to_owned(), |v| format!("{v:.2}"));
            let max_s = max_v.map_or_else(|| "-".to_owned(), |v| format!("{v:.2}"));
            format!(
                " {} ({}) | cur {cur_s} | min {min_s} | max {max_s} | F{cursor_frame} ({ts_s:.1}s)",
                ch.id(),
                ch.unit()
            )
        }
    }
}

fn plain_channel_name(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("long term fuel trim") {
        "Long-Term Fuel Adjustment".to_owned()
    } else if lower.contains("short term fuel trim") {
        "Short-Term Fuel Adjustment".to_owned()
    } else if lower.contains("manifold absolute pressure") || lower.contains("intake map") {
        "Intake Air Pressure".to_owned()
    } else if lower.contains("barometric") {
        "Outside Air Pressure".to_owned()
    } else if lower.contains("engine rpm") {
        "Engine Speed".to_owned()
    } else if lower.contains("fuel rail pressure") {
        "Fuel Pump Pressure".to_owned()
    } else if lower.contains("equivalence ratio") || lower.contains("lambda") {
        "Exhaust Oxygen Balance".to_owned()
    } else if lower.contains("evaporative purge") {
        "Fuel Vapor Purge Valve".to_owned()
    } else if lower.contains("coolant temp") {
        "Engine Coolant Temperature".to_owned()
    } else if lower.contains("intake air temp") {
        "Intake Air Temperature".to_owned()
    } else if lower.contains("ambient") {
        "Outside Air Temperature".to_owned()
    } else {
        raw.to_owned()
    }
}

fn plain_channel_explanation(raw: &str) -> &'static str {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("fuel trim") {
        "Extra fuel the engine computer adds (+%) or removes (-%) to stay balanced. Near 0% is normal."
    } else if lower.contains("manifold absolute pressure") || lower.contains("intake map") {
        "Air pressure inside the intake. Low at idle (vacuum), matches outside air at key-on, rises under load."
    } else if lower.contains("barometric") {
        "Outside atmospheric air pressure measured by the vehicle. Used to verify the intake pressure sensor."
    } else if lower.contains("engine rpm") {
        "How fast the engine is spinning in revolutions per minute. Zero means the engine is off."
    } else if lower.contains("fuel rail pressure") {
        "High-pressure fuel supplied to the injectors. Should climb smoothly as engine load increases."
    } else if lower.contains("equivalence ratio") || lower.contains("lambda") {
        "Exhaust air-to-fuel balance. Around 1.00 is balanced, below 1.00 is rich, above 1.00 is lean."
    } else if lower.contains("evaporative purge") {
        "How far open the fuel tank vapor purge valve is. 0% means completely closed."
    } else if lower.contains("coolant temp") {
        "Engine coolant temperature in degrees Celsius. Normal warmed-up range is roughly 80 to 95."
    } else if lower.contains("throttle") || lower.contains("pedal") {
        "How far the accelerator pedal or throttle blade is open, from 0% closed to 100% wide open."
    } else if lower.contains("dtc") {
        "Number of stored diagnostic fault codes currently saved in the engine computer."
    } else if lower.contains("load") {
        "Estimated percentage of available engine airflow and power being used at each moment."
    } else {
        "Use h/l to move along the drive timeline and j/k to inspect other vehicle sensors."
    }
}

fn plain_bin_label(tech_label: &str) -> &'static str {
    if tech_label.starts_with("Idle") || tech_label.starts_with("Vacuum") {
        "Engine idling"
    } else if tech_label.starts_with("Low") || tech_label.starts_with("Part Load") {
        "Light cruising"
    } else if tech_label.starts_with("Mid") {
        "Steady cruising"
    } else if tech_label.starts_with("Accel") {
        "Accelerating"
    } else if tech_label.starts_with("High") {
        "Heavy load"
    } else if tech_label.starts_with("Boost") {
        "Full power / boost"
    } else {
        "Driving"
    }
}

fn plain_trim_verdict(total: f64) -> &'static str {
    if total >= 20.0 {
        "adding heavy extra fuel (very lean)"
    } else if total >= 10.0 {
        "adding noticeable extra fuel (lean)"
    } else if total <= -10.0 {
        "removing noticeable fuel (rich)"
    } else {
        "normal range"
    }
}

fn plain_or_tech_urgency(urgency: veda_core::Urgency, register: Register) -> &'static str {
    match (urgency, register) {
        (veda_core::Urgency::Info, Register::Plain) => "Informational",
        (veda_core::Urgency::Monitor, Register::Plain) => "Keep an eye on it",
        (veda_core::Urgency::ServiceSoon, Register::Plain) => "Schedule a shop check soon",
        (veda_core::Urgency::StopDriving, Register::Plain) => "Stop driving and inspect",
        (veda_core::Urgency::Info, Register::Tech) => "info",
        (veda_core::Urgency::Monitor, Register::Tech) => "monitor",
        (veda_core::Urgency::ServiceSoon, Register::Tech) => "service_soon",
        (veda_core::Urgency::StopDriving, Register::Tech) => "stop_driving",
    }
}

fn channel_color_slot(label: &str) -> usize {
    let lower = label.to_ascii_lowercase();
    if lower.contains("fuel trim") {
        0
    } else if lower.contains("map") || lower.contains("manifold") || lower.contains("baro") {
        1
    } else if lower.contains("lambda") || lower.contains("equivalence") || lower.contains("oxygen")
    {
        2
    } else if lower.contains("rail") || lower.contains("rpm") {
        3
    } else {
        0
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "single-allocation Braille chart renderer avoids intermediate grid/line allocations"
)]
fn render_braille_chart_body(
    buckets: &[Option<(f64, f64)>],
    min_v: f64,
    max_v: f64,
    chart_rows: usize,
    plot_width: usize,
    cursor_col: Option<usize>,
    corner_unit: &str,
    ruler: &str,
    x_ticks: &str,
) -> String {
    const BRAILLE_BITS: [[u8; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];
    let rows = chart_rows.min(CHART_ROWS);
    let width = plot_width.min(MAX_PLOT_WIDTH);
    let sub_h = rows * 4;
    let span = (max_v - min_v).abs();
    let max_py_f = f64::from(u8::try_from(sub_h.saturating_sub(1)).unwrap_or(27));
    let mut cells = [0_u8; CHART_ROWS * MAX_PLOT_WIDTH];

    let py_of = |y: f64| -> usize {
        if span < 1e-9 {
            sub_h / 2
        } else {
            let norm = ((y - min_v) / span).clamp(0.0, 1.0);
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "pixel y is clamped in 0..sub_h"
            )]
            let from_bottom = (norm * max_py_f).round() as usize;
            (sub_h - 1).saturating_sub(from_bottom)
        }
    };

    let mut set_px = |sx: usize, py: usize| {
        let cx = sx / 2;
        let cy = py / 4;
        if cx < width && cy < rows {
            cells[cy * width + cx] |= BRAILLE_BITS[sx % 2][py % 4];
        }
    };

    let mut prev_py: Option<usize> = None;
    for (sx, bucket) in buckets.iter().enumerate() {
        if let Some((lo_v, hi_v)) = *bucket {
            let py_hi = py_of(hi_v);
            let py_lo = py_of(lo_v);
            let y_top = py_hi.min(py_lo);
            let y_bot = py_hi.max(py_lo);
            for py in y_top..=y_bot {
                set_px(sx, py);
            }
            if let Some(ppy) = prev_py {
                let conn_top = ppy.min(y_top);
                let conn_bot = ppy.max(y_bot);
                for py in conn_top..=conn_bot {
                    set_px(sx, py);
                }
            }
            prev_py = Some(usize::midpoint(y_top, y_bot));
        } else {
            prev_py = None;
        }
    }

    let mid_row = rows.saturating_sub(1) / 2;
    let axis_center = f64::midpoint(min_v, max_v);
    let mut out = String::with_capacity((rows + 2) * (width * 3 + 16));
    for r in 0..rows {
        let y_label = if r == 0 {
            format_axis_num(max_v)
        } else if r == mid_row {
            format_axis_num(axis_center)
        } else if r + 1 == rows {
            format_axis_num(min_v)
        } else {
            String::new()
        };
        let _ = write!(out, " {y_label:>7} |");
        let row_start = r * width;
        for c in 0..width {
            let bits = cells[row_start + c];
            if bits != 0 {
                out.push(char::from_u32(0x2800 + u32::from(bits)).unwrap_or(' '));
            } else if cursor_col == Some(c) {
                out.push('┆');
            } else {
                out.push(' ');
            }
        }
        out.push_str("|\n");
    }
    let _ = writeln!(out, " {corner_unit:>7} +{ruler}+");
    let _ = write!(out, " {:>7}  {x_ticks}", "");
    out
}

fn format_axis_num(v: f64) -> String {
    let clean = if v.abs() < 1e-9 { 0.0 } else { v };
    if (clean - clean.round()).abs() < 1e-6 || clean.abs() >= 100.0 {
        format!("{clean:.0}")
    } else {
        format!("{clean:.1}")
    }
}

fn bin_bar_width(mean_total: f64, max_bar: usize) -> usize {
    let max_f = f64::from(u8::try_from(max_bar).unwrap_or(14));
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "bar width is clamped in 0..=max_bar"
    )]
    let w = (mean_total.abs() / 2.5).round().clamp(0.0, max_f) as usize;
    w
}
