//! Viewport-aware LTTB series builder, drive-region detector, and scatter payload
//! for `uPlot` multi-channel rendering in `veda-web`.

use serde::{Deserialize, Serialize};
use veda_core::{
    ChannelValues, DownsampledPoint, FrameIndex, Session, SessionAnalysis, TrimBin, downsample_lttb,
};

/// Minimum viewport point budget for LTTB downsampling.
pub const MIN_VIEWPORT_POINTS: usize = 64;
/// Default viewport point budget for `uPlot` lanes.
pub const DEFAULT_VIEWPORT_POINTS: usize = 900;
/// Maximum viewport point budget for LTTB downsampling.
pub const MAX_VIEWPORT_POINTS: usize = 2_000;

/// Query parameters for `GET /sessions/{id}/series`.
#[derive(Debug, Default, Deserialize)]
pub struct SeriesQuery {
    /// Inclusive starting frame index for zoomed viewports.
    pub start: Option<usize>,
    /// Inclusive ending frame index for zoomed viewports.
    pub end: Option<usize>,
    /// Maximum points per lane (clamped to [`MIN_VIEWPORT_POINTS`]..=[`MAX_VIEWPORT_POINTS`]).
    pub max_points: Option<usize>,
    /// Optional comma-separated list of channel IDs to include.
    pub channels: Option<String>,
}

/// Physical reference baseline drawn as a dashed line inside a single-unit `uPlot` lane.
#[derive(Debug, Clone, Serialize)]
pub struct LaneBaseline {
    /// Physical value on the lane's Y axis.
    pub value: f64,
    /// Human-readable label shown inside the plot (for example `0% ideal`).
    pub label: String,
}

/// A single-unit `uPlot` lane payload with honest null gaps.
#[derive(Debug, Clone, Serialize)]
pub struct ChartLane {
    /// Stable channel identifier (`total_trim` for synthetic STFT+LTFT, or session channel ID).
    pub id: String,
    /// Display name for the dedicated lane header row.
    pub label: String,
    /// Physical unit string (for example `%`, `kPa`, `lambda`).
    pub unit: String,
    /// CSS custom property name for the trace color (for example `--c-trim`).
    pub color_var: String,
    /// Minimum finite value across the full recording.
    pub min: Option<f64>,
    /// Maximum finite value across the full recording.
    pub max: Option<f64>,
    /// Optional physical reference baseline.
    pub baseline: Option<LaneBaseline>,
    /// Downsampled Y values aligned 1-to-1 with `timestamps_s` (`None` renders as an honest gap).
    pub values: Vec<Option<f64>>,
}

/// Named driving phase rendered in the dedicated `REGIONS` marker track.
#[derive(Debug, Clone, Serialize)]
pub struct DriveRegion {
    /// Short region label (`KOEO`, `Boost`, `Idle`, or `Idle lean`).
    pub label: String,
    /// Inclusive starting frame index.
    pub start_frame: usize,
    /// Inclusive ending frame index.
    pub end_frame: usize,
    /// Start timestamp in seconds.
    pub start_s: f64,
    /// End timestamp in seconds.
    pub end_s: f64,
    /// Whether this region represents a flagged anomaly (subtle `--c-trim` tint).
    pub anomaly: bool,
}

/// One point in the diagnostic scatter plot.
#[derive(Debug, Clone, Serialize)]
pub struct ScatterPoint {
    /// Horizontal value (typically airflow `RPM * MAP` or `MAP` kPa).
    pub x: f64,
    /// Vertical value (typically Total Fuel Trim `%`).
    pub y: f64,
    /// Source frame index for cursor synchronization.
    pub frame: usize,
}

/// Diagnostic scatter plot payload for the Sidebar `Scatter` tab.
#[derive(Debug, Clone, Serialize)]
pub struct ScatterPayload {
    /// X-axis label.
    pub x_label: String,
    /// Y-axis label.
    pub y_label: String,
    /// Optional Y-axis dashed reference baseline.
    pub y_baseline: Option<f64>,
    /// Sampled scatter points.
    pub points: Vec<ScatterPoint>,
}

/// Summary metadata for one numeric channel in the Sidebar `Channels` tab.
#[derive(Debug, Clone, Serialize)]
pub struct ChannelSummaryView {
    /// Channel identifier.
    pub id: String,
    /// Display label.
    pub label: String,
    /// Unit symbol.
    pub unit: String,
    /// Formatted min value.
    pub min_label: String,
    /// Formatted max value.
    pub max_label: String,
    /// Whether this channel is enabled in the default lane stack.
    pub active: bool,
}

/// Clickable deterministic finding / highlight item in the Sidebar `Report` tab.
#[derive(Debug, Clone, Serialize)]
pub struct HighlightView {
    /// Short title.
    pub title: String,
    /// Concise body description.
    pub detail: String,
    /// Right-aligned metric callout (for example `+28.9%` or `OK`).
    pub metric: String,
    /// Frame range caption (for example `F285-329`).
    pub frame_caption: String,
    /// Inclusive start frame for chart window wash.
    pub start_frame: usize,
    /// Inclusive end frame for chart window wash.
    pub end_frame: usize,
    /// Whether this highlight is an active anomaly.
    pub anomaly: bool,
}

/// Read-only JSON payload served to `uPlot` by `GET /sessions/{id}/series`.
#[derive(Debug, Clone, Serialize)]
pub struct ChartSeriesPayload {
    /// Total frame count in the full recording.
    pub total_frames: usize,
    /// Full recording duration in seconds.
    pub total_duration_s: f64,
    /// Inclusive start frame represented in this viewport payload.
    pub view_start_frame: usize,
    /// Inclusive end frame represented in this viewport payload.
    pub view_end_frame: usize,
    /// Shared downsampled X-axis timestamps in seconds.
    pub timestamps_s: Vec<f64>,
    /// Original frame index corresponding to each entry in `timestamps_s`.
    pub frames: Vec<usize>,
    /// RPM values aligned to `frames` (for the bottom cursor footer).
    pub rpm: Vec<Option<f64>>,
    /// Closed-loop status aligned to `frames` (`true` when closed-loop).
    pub closed_loop: Vec<bool>,
    /// Single-unit `uPlot` lanes.
    pub lanes: Vec<ChartLane>,
    /// Full-drive overview series (first lane downsampled to ~240 pts) for the bottom minimap.
    pub minimap_x: Vec<f64>,
    /// Full-drive overview Y values for the bottom minimap.
    pub minimap_y: Vec<Option<f64>>,
    /// Named regions for the `REGIONS` track.
    pub regions: Vec<DriveRegion>,
    /// Diagnostic scatter payload.
    pub scatter: ScatterPayload,
}

/// Builds the viewport-aware LTTB [`ChartSeriesPayload`] for `uPlot`.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "sequential viewport assembly keeps LTTB, lanes, minimap, regions, and scatter in one cohesive pass"
)]
pub fn build_chart_series(
    session: &Session,
    analysis: &SessionAnalysis,
    query: &SeriesQuery,
) -> ChartSeriesPayload {
    let total_frames = session.frame_count();
    let total_duration_s = if total_frames == 0 {
        0.0
    } else {
        f64::from(
            session
                .timestamp_ms(FrameIndex::new(total_frames - 1))
                .unwrap_or(0),
        ) / 1_000.0
    };

    if total_frames == 0 {
        return ChartSeriesPayload {
            total_frames: 0,
            total_duration_s: 0.0,
            view_start_frame: 0,
            view_end_frame: 0,
            timestamps_s: Vec::new(),
            frames: Vec::new(),
            rpm: Vec::new(),
            closed_loop: Vec::new(),
            lanes: Vec::new(),
            minimap_x: Vec::new(),
            minimap_y: Vec::new(),
            regions: Vec::new(),
            scatter: ScatterPayload {
                x_label: "Airflow (RPM x MAP)".to_owned(),
                y_label: "Total Fuel Trim (%)".to_owned(),
                y_baseline: Some(0.0),
                points: Vec::new(),
            },
        };
    }

    let max_points = query
        .max_points
        .unwrap_or(DEFAULT_VIEWPORT_POINTS)
        .clamp(MIN_VIEWPORT_POINTS, MAX_VIEWPORT_POINTS);
    let view_start = query.start.unwrap_or(0).min(total_frames - 1);
    let view_end = query
        .end
        .unwrap_or(total_frames - 1)
        .clamp(view_start, total_frames - 1);

    let selected_ids = resolve_lane_ids(session, query.channels.as_deref());
    let primary_series = selected_ids
        .first()
        .map(|id| extract_full_series(session, id))
        .unwrap_or_default();

    let sampled_frames =
        sample_viewport_frames(session, &primary_series, view_start, view_end, max_points);

    let timestamps_s: Vec<f64> = sampled_frames
        .iter()
        .map(|&idx| f64::from(session.timestamp_ms(FrameIndex::new(idx)).unwrap_or(0)) / 1_000.0)
        .collect();

    let rpm_full = find_channel_series(
        session,
        &["rpm", "engine rpm", "engine_rpm", "engine speed"],
    );
    let rpm: Vec<Option<f64>> = sampled_frames
        .iter()
        .map(|&idx| rpm_full.get(idx).copied().flatten())
        .collect();

    let cl_flags = detect_closed_loop_flags(session);
    let closed_loop: Vec<bool> = sampled_frames
        .iter()
        .map(|&idx| cl_flags.get(idx).copied().unwrap_or(false))
        .collect();

    let baro_kpa = analysis
        .koeo_map_baro
        .as_ref()
        .map(|p| p.reference_mean)
        .or_else(|| mean_of_series(&find_channel_series(session, &["baro", "barometric"])))
        .unwrap_or(101.0);

    let palette = ["--c-trim", "--c-map", "--c-lam", "--c-frp", "--accent"];
    let mut lanes = Vec::with_capacity(selected_ids.len());
    for (lane_idx, id) in selected_ids.iter().enumerate() {
        let full = extract_full_series(session, id);
        let (min, max) = min_max_series(&full);
        let (label, unit, color_var, baseline) =
            describe_lane(session, id, baro_kpa, palette[lane_idx % palette.len()]);
        let values: Vec<Option<f64>> = sampled_frames
            .iter()
            .map(|&idx| full.get(idx).copied().flatten())
            .collect();
        lanes.push(ChartLane {
            id: id.clone(),
            label,
            unit,
            color_var: color_var.to_owned(),
            min,
            max,
            baseline,
            values,
        });
    }

    // Full-drive minimap overview (~240 points) using the primary lane.
    let minimap_frames = sample_viewport_frames(session, &primary_series, 0, total_frames - 1, 240);
    let minimap_x: Vec<f64> = minimap_frames
        .iter()
        .map(|&idx| f64::from(session.timestamp_ms(FrameIndex::new(idx)).unwrap_or(0)) / 1_000.0)
        .collect();
    let minimap_y: Vec<Option<f64>> = minimap_frames
        .iter()
        .map(|&idx| primary_series.get(idx).copied().flatten())
        .collect();

    let regions = detect_drive_regions(session, analysis, baro_kpa);
    let scatter = build_scatter_payload(session, &cl_flags);

    ChartSeriesPayload {
        total_frames,
        total_duration_s,
        view_start_frame: view_start,
        view_end_frame: view_end,
        timestamps_s,
        frames: sampled_frames,
        rpm,
        closed_loop,
        lanes,
        minimap_x,
        minimap_y,
        regions,
        scatter,
    }
}

/// Lists all numeric channels in the session for the Sidebar `Channels` tab.
#[must_use]
pub fn list_channel_summaries(session: &Session) -> Vec<ChannelSummaryView> {
    let defaults = resolve_lane_ids(session, None);
    let mut out = Vec::new();

    if has_synthetic_total_trim(session) {
        let full = extract_full_series(session, "total_trim");
        let (min, max) = min_max_series(&full);
        out.push(ChannelSummaryView {
            id: "total_trim".to_owned(),
            label: "Total Fuel Trim (STFT + LTFT)".to_owned(),
            unit: "%".to_owned(),
            min_label: format_opt_num(min, 1),
            max_label: format_opt_num(max, 1),
            active: defaults.iter().any(|d| d == "total_trim"),
        });
    }

    for ch in session.channels() {
        let ChannelValues::Numeric(vals) = ch.values() else {
            continue;
        };
        let series: Vec<Option<f64>> = vals
            .iter()
            .map(|opt| opt.filter(|v| v.is_finite()).map(f64::from))
            .collect();
        let (min, max) = min_max_series(&series);
        let id = ch.id().as_str().to_owned();
        let active = defaults.iter().any(|d| d == &id);
        out.push(ChannelSummaryView {
            id,
            label: ch.label().to_owned(),
            unit: ch.unit().to_string(),
            min_label: format_opt_num(min, 1),
            max_label: format_opt_num(max, 1),
            active,
        });
    }

    out
}

/// Builds clickable deterministic findings / highlights for the Sidebar `Report` tab.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "linear assembly of deterministic highlights from SessionAnalysis fields"
)]
pub fn build_highlights(
    session: &Session,
    analysis: &SessionAnalysis,
    register: &str,
) -> Vec<HighlightView> {
    let is_plain = register == "plain";
    let mut items = Vec::new();
    let last_frame = session.frame_count().saturating_sub(1);
    let baro_kpa = analysis
        .koeo_map_baro
        .as_ref()
        .map_or(101.0, |p| p.reference_mean);
    let regions = detect_drive_regions(session, analysis, baro_kpa);

    if let Some(idle_bin) = analysis.trim_by_airflow.first() {
        let anomaly = idle_bin.mean_total.abs() >= 10.0;
        let idle_region = regions
            .iter()
            .find(|r| r.label.starts_with("Idle"))
            .map_or((0, last_frame), |r| (r.start_frame, r.end_frame));
        let title = if is_plain {
            if idle_bin.mean_total >= 10.0 {
                "Extra fuel added at idle"
            } else if idle_bin.mean_total <= -10.0 {
                "Fuel reduced at idle"
            } else {
                "Idle fuel balance is normal"
            }
        } else if idle_bin.mean_total >= 10.0 {
            "Idle vacuum lean"
        } else if idle_bin.mean_total <= -10.0 {
            "Idle vacuum rich"
        } else {
            "Idle fuel trim baseline"
        };
        let detail = if is_plain {
            format!(
                "Long-term fuel correction is {:+.1}% and short-term fuel correction is {:+.1}% across {} closed-loop samples (normal is within plus or minus 5%).",
                idle_bin.mean_ltft, idle_bin.mean_stft, idle_bin.sample_count
            )
        } else {
            format!(
                "LTFT {:+.1}%, STFT {:+.1}% across {} closed-loop frames in {}.",
                idle_bin.mean_ltft, idle_bin.mean_stft, idle_bin.sample_count, idle_bin.label
            )
        };
        items.push(HighlightView {
            title: title.to_owned(),
            detail,
            metric: format!("{:+.1}%", idle_bin.mean_total),
            frame_caption: if is_plain {
                format!(
                    "Frames {}-{}  {} samples",
                    idle_region.0, idle_region.1, idle_bin.sample_count
                )
            } else {
                format!(
                    "F{}-{}  {} CL frames",
                    idle_region.0, idle_region.1, idle_bin.sample_count
                )
            },
            start_frame: idle_region.0,
            end_frame: idle_region.1,
            anomaly,
        });
    }

    if let Some(boost) = &analysis.boost_peak {
        let peak_f = boost.frame.as_usize();
        let boost_region = regions.iter().find(|r| r.label == "Boost").map_or(
            (peak_f.saturating_sub(10), (peak_f + 10).min(last_frame)),
            |r| (r.start_frame, r.end_frame),
        );
        let detail = if is_plain {
            match (boost.lambda_at_peak, boost.frp_at_peak) {
                (Some(lam), Some(frp)) => format!(
                    "Highest intake pressure reached {:.1} kilopascals with air-fuel balance at {:.3} and fuel rail pressure at {:.0} kilopascals.",
                    boost.value, lam, frp
                ),
                (Some(lam), None) => format!(
                    "Highest intake pressure reached {:.1} kilopascals with air-fuel balance at {:.3}.",
                    boost.value, lam
                ),
                _ => format!(
                    "Highest intake manifold pressure reached {:.1} kilopascals.",
                    boost.value
                ),
            }
        } else {
            match (boost.lambda_at_peak, boost.frp_at_peak) {
                (Some(lam), Some(frp)) => {
                    format!(
                        "Peak {:.1} kPa MAP with Lambda {:.3} and FRP {:.0} kPa.",
                        boost.value, lam, frp
                    )
                }
                (Some(lam), None) => {
                    format!("Peak {:.1} kPa MAP with Lambda {:.3}.", boost.value, lam)
                }
                _ => format!(
                    "Peak intake manifold pressure reached {:.1} kPa.",
                    boost.value
                ),
            }
        };
        items.push(HighlightView {
            title: if is_plain {
                "Highest acceleration pressure"
            } else {
                "Peak load / boost"
            }
            .to_owned(),
            detail,
            metric: format!("{:.0} kPa", boost.value),
            frame_caption: if is_plain {
                format!(
                    "Frames {}-{}  peak at frame {peak_f}",
                    boost_region.0, boost_region.1
                )
            } else {
                format!("F{}-{}  peak F{peak_f}", boost_region.0, boost_region.1)
            },
            start_frame: boost_region.0,
            end_frame: boost_region.1,
            anomaly: false,
        });
    }

    if let Some(koeo) = &analysis.koeo_map_baro {
        let anomaly = koeo.abs_delta > 4.0;
        items.push(HighlightView {
            title: if is_plain {
                if anomaly {
                    "Key-on pressure sensor mismatch"
                } else {
                    "Key-on pressure sensor check passed"
                }
            } else if anomaly {
                "KOEO MAP sensor offset"
            } else {
                "MAP sensor parity verified"
            }
            .to_owned(),
            detail: if is_plain {
                format!(
                    "With the key on and engine off, intake pressure ({:.1} kilopascals) compared to outside air pressure ({:.1} kilopascals) differed by {:.1} kilopascals across {} samples.",
                    koeo.primary_mean, koeo.reference_mean, koeo.abs_delta, koeo.sample_count
                )
            } else {
                format!(
                    "Key-on MAP {:.1} kPa vs Baro {:.1} kPa (delta {:.1} kPa, n={}).",
                    koeo.primary_mean, koeo.reference_mean, koeo.abs_delta, koeo.sample_count
                )
            },
            metric: if anomaly {
                format!("{:.1} kPa", koeo.abs_delta)
            } else {
                "OK".to_owned()
            },
            frame_caption: if is_plain {
                format!(
                    "Frames {}-{}  before cranking",
                    koeo.start_frame.as_usize(),
                    koeo.end_frame.as_usize()
                )
            } else {
                format!(
                    "F{}-{}  KOEO",
                    koeo.start_frame.as_usize(),
                    koeo.end_frame.as_usize()
                )
            },
            start_frame: koeo.start_frame.as_usize(),
            end_frame: koeo.end_frame.as_usize(),
            anomaly,
        });
    }

    if let Some(frp) = &analysis.frp_peak {
        let peak_f = frp.frame.as_usize();
        items.push(HighlightView {
            title: if is_plain {
                "Highest fuel pressure"
            } else {
                "Fuel rail pressure peak"
            }
            .to_owned(),
            detail: if is_plain {
                format!(
                    "Fuel rail pressure reached {:.0} kilopascals at frame {peak_f}.",
                    frp.value
                )
            } else {
                format!(
                    "Maximum fuel rail pressure {:.0} kPa observed at frame F{peak_f}.",
                    frp.value
                )
            },
            metric: format!("{:.0} kPa", frp.value),
            frame_caption: if is_plain {
                format!(
                    "Frames {}-{}  peak at frame {peak_f}",
                    peak_f.saturating_sub(8),
                    (peak_f + 8).min(last_frame)
                )
            } else {
                format!(
                    "F{}-{}  peak F{peak_f}",
                    peak_f.saturating_sub(8),
                    (peak_f + 8).min(last_frame)
                )
            },
            start_frame: peak_f.saturating_sub(8),
            end_frame: (peak_f + 8).min(last_frame),
            anomaly: false,
        });
    }

    if let Some(evap) = &analysis.evap_correlation
        && evap.purge_off_samples > 0
        && evap.purge_active_samples > 0
        && let (Some(off_mean), Some(active_mean)) =
            (evap.purge_off_mean_total, evap.purge_active_mean_total)
    {
        let delta = active_mean - off_mean;
        let anomaly = delta.abs() >= 4.0;
        items.push(HighlightView {
            title: if is_plain {
                if anomaly {
                    "Fuel vapor purge shifts fuel balance"
                } else {
                    "Fuel vapor purge check"
                }
            } else {
                "EVAP purge trim split"
            }
            .to_owned(),
            detail: if is_plain {
                format!(
                    "With the evaporative purge valve closed, fuel correction averages {off_mean:+.1}% ({} samples). When the purge valve opens, it moves to {active_mean:+.1}% ({} samples, a {delta:+.1}% change).",
                    evap.purge_off_samples, evap.purge_active_samples
                )
            } else {
                format!(
                    "Purge off {off_mean:+.1}% (n={}) vs purge active {active_mean:+.1}% (n={}, delta {delta:+.1}%).",
                    evap.purge_off_samples, evap.purge_active_samples
                )
            },
            metric: format!("{delta:+.1}%"),
            frame_caption: if is_plain {
                format!(
                    "{} closed / {} open samples",
                    evap.purge_off_samples, evap.purge_active_samples
                )
            } else {
                format!(
                    "off n={} / on n={}",
                    evap.purge_off_samples, evap.purge_active_samples
                )
            },
            start_frame: 0,
            end_frame: last_frame,
            anomaly,
        });
    }

    items
}

/// Selects the bin slice for `GET /sessions/{id}/bins?by=airflow|map|rpm`.
#[must_use]
pub fn select_trim_bins<'a>(
    analysis: &'a SessionAnalysis,
    mode: &str,
) -> (&'static str, &'static str, &'a [TrimBin]) {
    match mode {
        "map" => ("MAP bins", "kPa", &analysis.trim_by_map),
        "rpm" => ("RPM bins", "rev/min", &analysis.trim_by_rpm),
        _ => ("Airflow bins", "RPM x MAP", &analysis.trim_by_airflow),
    }
}

fn has_synthetic_total_trim(session: &Session) -> bool {
    find_channel_id(
        session,
        &[
            "stft_b1",
            "stft",
            "short term fuel trim",
            "short_term_fuel_trim",
            "stft1",
        ],
    )
    .is_some()
        && find_channel_id(
            session,
            &[
                "ltft_b1",
                "ltft",
                "long term fuel trim",
                "long_term_fuel_trim",
                "ltft1",
            ],
        )
        .is_some()
}

fn resolve_lane_ids(session: &Session, requested: Option<&str>) -> Vec<String> {
    if let Some(raw) = requested {
        let sep = if raw.contains('|') { '|' } else { ',' };
        let mut chosen = Vec::new();
        for s in raw.split(sep).map(str::trim).filter(|s| !s.is_empty()) {
            if (s == "total_trim" || session.channel_by_str(s).is_some())
                && !chosen.iter().any(|existing| existing == s)
            {
                chosen.push(s.to_owned());
            }
        }
        if !chosen.is_empty() {
            return chosen;
        }
    }

    let mut defaults = Vec::with_capacity(4);
    if has_synthetic_total_trim(session) {
        defaults.push("total_trim".to_owned());
    } else if let Some(id) = find_channel_id(session, &["stft_b1", "ltft_b1", "stft", "ltft"]) {
        defaults.push(id);
    }

    for candidates in [
        &[
            "map",
            "intake_map",
            "intake map",
            "manifold absolute pressure",
            "manifold_pressure",
        ][..],
        &[
            "lambda_b1s1",
            "lambda",
            "equivalence ratio",
            "eq_ratio",
            "o2_lambda",
        ][..],
        &[
            "frp",
            "fuel rail pressure",
            "fuel_rail_pressure",
            "fuel_pressure",
        ][..],
    ] {
        if defaults.len() >= 4 {
            break;
        }
        if let Some(id) = find_channel_id(session, candidates)
            && !defaults.contains(&id)
        {
            defaults.push(id);
        }
    }

    // Fallback to first available numeric channels for generic CSV recordings.
    for ch in session.channels() {
        if defaults.len() >= 4 {
            break;
        }
        if matches!(ch.values(), ChannelValues::Numeric(_)) {
            let id = ch.id().as_str().to_owned();
            if !defaults.contains(&id) {
                defaults.push(id);
            }
        }
    }

    defaults
}

fn find_channel_id(session: &Session, candidates: &[&str]) -> Option<String> {
    for &cand in candidates {
        if let Some(ch) = session.channel_by_str(cand)
            && matches!(ch.values(), ChannelValues::Numeric(_))
        {
            return Some(ch.id().as_str().to_owned());
        }
    }
    for ch in session.channels() {
        if !matches!(ch.values(), ChannelValues::Numeric(_)) {
            continue;
        }
        let id_low = ch.id().as_str().to_ascii_lowercase();
        let label_low = ch.label().to_ascii_lowercase();
        for &cand in candidates {
            if id_low.contains(cand) || label_low.contains(cand) {
                return Some(ch.id().as_str().to_owned());
            }
        }
    }
    None
}

fn find_channel_series(session: &Session, candidates: &[&str]) -> Vec<Option<f64>> {
    find_channel_id(session, candidates)
        .map(|id| extract_full_series(session, &id))
        .unwrap_or_default()
}

fn extract_full_series(session: &Session, id: &str) -> Vec<Option<f64>> {
    if id == "total_trim" {
        let stft = find_channel_series(
            session,
            &[
                "stft_b1",
                "stft",
                "short term fuel trim",
                "short_term_fuel_trim",
                "stft1",
            ],
        );
        let ltft = find_channel_series(
            session,
            &[
                "ltft_b1",
                "ltft",
                "long term fuel trim",
                "long_term_fuel_trim",
                "ltft1",
            ],
        );
        let n = session.frame_count();
        return (0..n)
            .map(|i| {
                match (
                    stft.get(i).copied().flatten(),
                    ltft.get(i).copied().flatten(),
                ) {
                    (Some(s), Some(l)) => Some(s + l),
                    _ => None,
                }
            })
            .collect();
    }

    let Some(ch) = session.channel_by_str(id) else {
        return vec![None; session.frame_count()];
    };
    let ChannelValues::Numeric(vals) = ch.values() else {
        return vec![None; session.frame_count()];
    };
    vals.iter()
        .map(|opt| opt.filter(|v| v.is_finite()).map(f64::from))
        .collect()
}

/// Selects frame indices inside `[start..=end]` using LTTB on `primary_series`
/// while preserving null gap boundaries so `uPlot` renders honest gaps.
fn sample_viewport_frames(
    session: &Session,
    primary_series: &[Option<f64>],
    start: usize,
    end: usize,
    max_points: usize,
) -> Vec<usize> {
    let span = end.saturating_sub(start) + 1;
    if span <= max_points {
        return (start..=end).collect();
    }

    // Build LTTB input from finite points in the viewport.
    let mut finite_pts = Vec::with_capacity(span);
    for idx in start..=end {
        if let Some(y) = primary_series.get(idx).copied().flatten() {
            let x = f64::from(session.timestamp_ms(FrameIndex::new(idx)).unwrap_or(0));
            finite_pts.push(DownsampledPoint {
                frame: FrameIndex::new(idx),
                x,
                y,
            });
        }
    }

    if finite_pts.len() <= 2 {
        // Uniform index step when primary lane has no/few finite points.
        let mut out = Vec::with_capacity(max_points);
        for i in 0..max_points {
            let pos = start + (i * (span - 1)) / (max_points - 1).max(1);
            out.push(pos);
        }
        out.dedup();
        return out;
    }

    let reduced = downsample_lttb(&finite_pts, max_points);
    let mut frames: Vec<usize> = Vec::with_capacity(reduced.len() + 16);
    frames.push(start);
    for pt in reduced {
        let f = pt.frame.as_usize();
        // If there is a null gap immediately before `f`, insert one null frame
        // so uPlot breaks the line honestly instead of bridging across the gap.
        if let Some(&prev) = frames.last()
            && f > prev + 1
            && let Some(gap_idx) =
                (prev + 1..f).find(|&i| primary_series.get(i).copied().flatten().is_none())
        {
            frames.push(gap_idx);
        }
        frames.push(f);
    }
    frames.push(end);
    frames.sort_unstable();
    frames.dedup();
    frames
}

fn describe_lane(
    session: &Session,
    id: &str,
    baro_kpa: f64,
    fallback_color: &'static str,
) -> (String, String, &'static str, Option<LaneBaseline>) {
    if id == "total_trim" {
        return (
            "Total Fuel Trim".to_owned(),
            "%".to_owned(),
            "--c-trim",
            Some(LaneBaseline {
                value: 0.0,
                label: "0% ideal".to_owned(),
            }),
        );
    }

    let (label, unit) = session.channel_by_str(id).map_or_else(
        || (id.to_owned(), String::new()),
        |ch| (ch.label().to_owned(), ch.unit().to_string()),
    );

    let low = id.to_ascii_lowercase();
    if low.contains("stft") || low.contains("ltft") || low.contains("trim") {
        (
            label,
            unit,
            "--c-trim",
            Some(LaneBaseline {
                value: 0.0,
                label: "0% ideal".to_owned(),
            }),
        )
    } else if low.contains("map") || low.contains("manifold") {
        (
            label,
            unit,
            "--c-map",
            Some(LaneBaseline {
                value: baro_kpa,
                label: format!("{baro_kpa:.0} kPa baro"),
            }),
        )
    } else if low.contains("lambda") || low.contains("eq_ratio") {
        (
            label,
            unit,
            "--c-lam",
            Some(LaneBaseline {
                value: 1.0,
                label: "1.00 stoich".to_owned(),
            }),
        )
    } else if low.contains("frp") || low.contains("rail") {
        (label, unit, "--c-frp", None)
    } else {
        (label, unit, fallback_color, None)
    }
}

fn detect_drive_regions(
    session: &Session,
    analysis: &SessionAnalysis,
    baro_kpa: f64,
) -> Vec<DriveRegion> {
    let n = session.frame_count();
    if n == 0 {
        return Vec::new();
    }
    let mut regions = Vec::new();

    if let Some(koeo) = &analysis.koeo_map_baro {
        let s = koeo.start_frame.as_usize();
        let e = koeo.end_frame.as_usize().min(n - 1);
        regions.push(make_region(session, "KOEO", s, e, false));
    }

    if let Some(boost) = &analysis.boost_peak {
        let map = find_channel_series(
            session,
            &[
                "map",
                "intake_map",
                "intake map",
                "manifold absolute pressure",
            ],
        );
        let peak = boost.frame.as_usize().min(n - 1);
        let threshold = baro_kpa + 12.0;
        let mut s = peak;
        while s > 0
            && map
                .get(s - 1)
                .copied()
                .flatten()
                .is_some_and(|v| v >= threshold)
        {
            s -= 1;
        }
        let mut e = peak;
        while e + 1 < n
            && map
                .get(e + 1)
                .copied()
                .flatten()
                .is_some_and(|v| v >= threshold)
        {
            e += 1;
        }
        regions.push(make_region(session, "Boost", s, e, false));
    }

    // Longest contiguous idle window (RPM 400..1100 and MAP < 45 kPa).
    let rpm = find_channel_series(
        session,
        &["rpm", "engine rpm", "engine_rpm", "engine speed"],
    );
    let map = find_channel_series(
        session,
        &[
            "map",
            "intake_map",
            "intake map",
            "manifold absolute pressure",
        ],
    );
    let trim = extract_full_series(session, "total_trim");
    let mut best: Option<(usize, usize)> = None;
    let mut cur_start: Option<usize> = None;
    for i in 0..n {
        let is_idle = rpm
            .get(i)
            .copied()
            .flatten()
            .is_some_and(|r| (400.0..=1_100.0).contains(&r))
            && map.get(i).copied().flatten().is_some_and(|m| m <= 48.0);
        if is_idle {
            cur_start.get_or_insert(i);
        } else if let Some(s) = cur_start.take() {
            let e = i - 1;
            if best.is_none_or(|(bs, be)| (e - s) > (be - bs)) {
                best = Some((s, e));
            }
        }
    }
    if let Some(s) = cur_start {
        let e = n - 1;
        if best.is_none_or(|(bs, be)| (e - s) > (be - bs)) {
            best = Some((s, e));
        }
    }
    if let Some((s, e)) = best
        && e >= s
    {
        let mean_trim = mean_of_series(&trim[s..=e]);
        let is_lean = mean_trim.is_some_and(|m| m >= 10.0);
        let label = if is_lean { "Idle lean" } else { "Idle" };
        regions.push(make_region(session, label, s, e, is_lean));
    }

    regions.sort_by_key(|r| r.start_frame);
    regions
}

fn make_region(
    session: &Session,
    label: &str,
    start_frame: usize,
    end_frame: usize,
    anomaly: bool,
) -> DriveRegion {
    let start_s = f64::from(
        session
            .timestamp_ms(FrameIndex::new(start_frame))
            .unwrap_or(0),
    ) / 1_000.0;
    let end_s = f64::from(
        session
            .timestamp_ms(FrameIndex::new(end_frame))
            .unwrap_or(0),
    ) / 1_000.0;
    DriveRegion {
        label: label.to_owned(),
        start_frame,
        end_frame,
        start_s,
        end_s,
        anomaly,
    }
}

fn build_scatter_payload(session: &Session, cl_flags: &[bool]) -> ScatterPayload {
    let n = session.frame_count();
    let rpm = find_channel_series(
        session,
        &["rpm", "engine rpm", "engine_rpm", "engine speed"],
    );
    let map = find_channel_series(
        session,
        &[
            "map",
            "intake_map",
            "intake map",
            "manifold absolute pressure",
        ],
    );
    let trim = extract_full_series(session, "total_trim");

    let mut raw = Vec::new();
    let has_cl = cl_flags.iter().any(|&v| v);
    for i in 0..n {
        if has_cl && !cl_flags.get(i).copied().unwrap_or(false) {
            continue;
        }
        if let (Some(r), Some(m), Some(t)) = (
            rpm.get(i).copied().flatten(),
            map.get(i).copied().flatten(),
            trim.get(i).copied().flatten(),
        ) && r > 0.0
        {
            raw.push(ScatterPoint {
                x: (r * m) / 1_000.0,
                y: t,
                frame: i,
            });
        }
    }

    // Thin evenly to at most 400 points for crisp canvas rendering.
    let points = if raw.len() > 400 {
        (0..400)
            .map(|i| {
                let idx = (i * raw.len()) / 400;
                raw[idx.min(raw.len() - 1)].clone()
            })
            .collect()
    } else {
        raw
    };

    ScatterPayload {
        x_label: "Airflow (RPM x MAP / 1k)".to_owned(),
        y_label: "Total Fuel Trim (%)".to_owned(),
        y_baseline: Some(0.0),
        points,
    }
}

fn detect_closed_loop_flags(session: &Session) -> Vec<bool> {
    let n = session.frame_count();
    for ch in session.channels() {
        let id = ch.id().as_str().to_ascii_lowercase();
        let label = ch.label().to_ascii_lowercase();
        if id.contains("fuel_sys") || label.contains("fuel system") {
            return match ch.values() {
                ChannelValues::Categorical(cat) => (0..n)
                    .map(|i| {
                        cat.get(FrameIndex::new(i)).is_some_and(|s| {
                            let low = s.to_ascii_lowercase();
                            low.contains("closed") || low == "cl"
                        })
                    })
                    .collect(),
                ChannelValues::Numeric(vals) => vals
                    .iter()
                    .map(|opt| opt.is_some_and(|v| (v - 2.0).abs() < 0.1))
                    .collect(),
            };
        }
    }
    vec![false; n]
}

fn min_max_series(series: &[Option<f64>]) -> (Option<f64>, Option<f64>) {
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    let mut any = false;
    for &opt in series {
        if let Some(v) = opt
            && v.is_finite()
        {
            any = true;
            if v < min {
                min = v;
            }
            if v > max {
                max = v;
            }
        }
    }
    if any {
        (Some(min), Some(max))
    } else {
        (None, None)
    }
}

fn mean_of_series(series: &[Option<f64>]) -> Option<f64> {
    let mut sum = 0.0;
    let mut count = 0usize;
    for &opt in series {
        if let Some(v) = opt
            && v.is_finite()
        {
            sum += v;
            count += 1;
        }
    }
    if count == 0 {
        None
    } else {
        #[expect(
            clippy::cast_precision_loss,
            reason = "sample count fits cleanly in f64 mantissa"
        )]
        Some(sum / count as f64)
    }
}

fn format_opt_num(val: Option<f64>, decimals: usize) -> String {
    val.map_or_else(|| "n/a".to_owned(), |v| format!("{v:.decimals$}"))
}
