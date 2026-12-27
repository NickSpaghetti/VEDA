//! Deterministic First-Look Health Checklist for OBD-II and ECU recordings.
//!
//! Evaluates six universal-physics and relative-stability checks automatically
//! on any [`Session`] without requiring a DTC code or AI report. Never defaults
//! missing or short data to [`HealthStatus::Normal`]; instead returns
//! [`HealthStatus::NotRecorded`] or [`HealthStatus::InsufficientData`].

use serde::{Deserialize, Serialize};

use crate::analysis::{
    CanonicalChannel, DrivingPhase, DrivingRegion, SessionAnalysis, classify_driving_phases,
    is_closed_loop_frame, resolve_canonical_channel,
};
use crate::build_profile::{FuelType, VehicleBuildProfile};
use crate::channel::Channel;
use crate::frame::FrameIndex;
use crate::session::Session;
use crate::unit::Unit;

/// Five honest deterministic health states that never silently default to `Normal`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthStatus {
    /// Required channels recorded, minimum window met, metrics within physical tolerances.
    Normal,
    /// Measurable drift or borderline behavior worth inspecting.
    Watch,
    /// Sustained out-of-spec behavior strongly indicating a fault or sensor error.
    Attention,
    /// Channels exist, but the recording lacked the required phase or minimum duration.
    InsufficientData,
    /// One or more required channels were not recorded in this session.
    NotRecorded,
}

impl HealthStatus {
    /// Short CSS or wire status code: `ok`, `warn`, `danger`, or `muted`.
    #[must_use]
    pub const fn ui_code(self) -> &'static str {
        match self {
            Self::Normal => "ok",
            Self::Watch => "warn",
            Self::Attention => "danger",
            Self::InsufficientData | Self::NotRecorded => "muted",
        }
    }

    /// Human-readable status badge label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Watch => "Watch",
            Self::Attention => "Attention",
            Self::InsufficientData => "Insufficient data",
            Self::NotRecorded => "Not recorded",
        }
    }
}

/// Stable identifier for each built-in First-Look health check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthCheckId {
    /// Closed-loop combined `STFT + LTFT` fuel trim balance.
    FuelBalance,
    /// Key-on engine-off sensor parity for `MAP` vs `Baro` and `IAT` vs `Ambient`.
    KoeoParity,
    /// Engine coolant warm-up and thermostat regulation from `ECT`.
    Cooling,
    /// Running electrical system and smart-alternator charging voltage.
    ChargingVoltage,
    /// Upstream oxygen or wideband `Lambda` equivalence ratio control and load safety.
    LambdaControl,
    /// Fuel rail pressure `FRP` load stability with automatic PFI vs GDI detection.
    FuelRailPressure,
    /// Desired-versus-actual turbocharger boost pressure tracking and overboost/underboost detection.
    BoostTracking,
}

/// One evaluated First-Look health check ready for Workbench sidebar rendering.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HealthCheckResult {
    /// Stable check identifier.
    pub id: HealthCheckId,
    /// Deterministic health status.
    pub status: HealthStatus,
    /// UI semantic token: `ok`, `warn`, `danger`, or `muted`.
    pub ui_code: &'static str,
    /// Human-readable status badge such as `Normal`, `Watch`, or `Attention`.
    pub status_label: &'static str,
    /// Plain English headline with zero abbreviations.
    pub title_plain: String,
    /// Shop-technician headline.
    pub title_technical: String,
    /// Plain English 1 to 2 sentence explanation with zero abbreviations.
    pub detail_plain: String,
    /// Shop-technician explanation with numbers.
    pub detail_technical: String,
    /// Compact Plain English metric summary.
    pub metric_plain: String,
    /// Compact Shop-technician metric summary.
    pub metric_technical: String,
    /// Channel IDs to activate in the Workbench when clicked.
    pub jump_channel_ids: Vec<String>,
    /// Optional inclusive zero-based start frame of the evidence window.
    pub start_frame: Option<usize>,
    /// Optional inclusive zero-based end frame of the evidence window.
    pub end_frame: Option<usize>,
}

/// Evaluates all six First-Look health checks using universal physics thresholds.
#[must_use]
pub fn evaluate_first_look_health(
    session: &Session,
    analysis: &SessionAnalysis,
) -> Vec<HealthCheckResult> {
    evaluate_first_look_health_with_profile(session, analysis, None)
}

/// Evaluates all six First-Look health checks, optionally applying a [`VehicleBuildProfile`].
///
/// When `profile` is provided, thresholds honor custom thermostat targets, WOT
/// lambda targets, diesel lean operation, and 1:1 rising-rate PFI fuel pressure.
#[must_use]
pub fn evaluate_first_look_health_with_profile(
    session: &Session,
    analysis: &SessionAnalysis,
    profile: Option<&VehicleBuildProfile>,
) -> Vec<HealthCheckResult> {
    let regions = classify_driving_phases(session, analysis);
    let mut checks = vec![
        check_fuel_balance(session, analysis),
        check_koeo_parity(session, analysis),
        check_cooling(session, &regions, profile),
        check_charging_voltage(session),
        check_lambda_control(session, analysis, &regions, profile),
        check_fuel_rail_pressure(session, analysis, &regions, profile),
    ];
    if let Some(boost_check) = check_boost_tracking(session, analysis) {
        checks.push(boost_check);
    }
    checks
}

fn make_check(
    id: HealthCheckId,
    status: HealthStatus,
    titles: (String, String),
    details: (String, String),
    metrics: (String, String),
    jump_channel_ids: Vec<String>,
    window: Option<(usize, usize)>,
) -> HealthCheckResult {
    HealthCheckResult {
        id,
        status,
        ui_code: status.ui_code(),
        status_label: status.label(),
        title_plain: titles.0,
        title_technical: titles.1,
        detail_plain: details.0,
        detail_technical: details.1,
        metric_plain: metrics.0,
        metric_technical: metrics.1,
        jump_channel_ids,
        start_frame: window.map(|w| w.0),
        end_frame: window.map(|w| w.1),
    }
}

fn pad_window(session: &Session, start: usize, end: usize) -> (usize, usize) {
    let n = session.frame_count();
    if n == 0 {
        return (0, 0);
    }
    let last = n - 1;
    let s_ms = session
        .timestamp_ms(FrameIndex::new(start.min(last)))
        .unwrap_or(0);
    let e_ms = session
        .timestamp_ms(FrameIndex::new(end.min(last)))
        .unwrap_or(s_ms);
    let target_s = s_ms.saturating_sub(2_000);
    let target_e = e_ms.saturating_add(2_000);
    let mut sf = start.min(last);
    while sf > 0
        && session
            .timestamp_ms(FrameIndex::new(sf - 1))
            .is_some_and(|t| t >= target_s)
    {
        sf -= 1;
    }
    let mut ef = end.min(last);
    while ef < last
        && session
            .timestamp_ms(FrameIndex::new(ef + 1))
            .is_some_and(|t| t <= target_e)
    {
        ef += 1;
    }
    (sf, ef)
}

fn longest_run(session: &Session, flags: &[bool], min_ms: u32) -> Option<(usize, usize)> {
    let mut best: Option<(u32, usize, usize)> = None;
    let mut i = 0usize;
    let n = flags.len();
    while i < n {
        if !flags[i] {
            i += 1;
            continue;
        }
        let s = i;
        while i + 1 < n && flags[i + 1] {
            i += 1;
        }
        let e = i;
        let t0 = session.timestamp_ms(FrameIndex::new(s)).unwrap_or(0);
        let t1 = session.timestamp_ms(FrameIndex::new(e)).unwrap_or(t0);
        let dur = t1.saturating_sub(t0);
        if dur >= min_ms && best.is_none_or(|(bd, _, _)| dur > bd) {
            best = Some((dur, s, e));
        }
        i += 1;
    }
    best.map(|(_, s, e)| (s, e))
}

fn to_celsius(val: f64, unit: &Unit) -> f64 {
    let u = unit.as_str().trim().to_ascii_lowercase();
    if matches!(u.as_str(), "degf" | "f" | "°f" | "deg f" | "degree f") {
        (val - 32.0) * (5.0 / 9.0)
    } else {
        val
    }
}

fn to_kpa(val: f64, unit: &Unit) -> f64 {
    let u = unit.as_str().trim().to_ascii_lowercase();
    if u == "psi" {
        val * 6.894_757
    } else if u == "bar" {
        val * 100.0
    } else if u == "mpa" {
        val * 1_000.0
    } else if u == "pa" {
        val / 1_000.0
    } else {
        val
    }
}

fn baro_baseline_kpa(session: &Session, analysis: &SessionAnalysis) -> f64 {
    let baro_ch = resolve_canonical_channel(session, CanonicalChannel::Baro);
    if let Some(ref k) = analysis.koeo_map_baro {
        let converted = baro_ch.map_or(k.reference_mean, |ch| to_kpa(k.reference_mean, ch.unit()));
        if (50.0..120.0).contains(&converted) {
            return converted;
        }
    }
    if let Some(ch) = baro_ch {
        let mut vals: Vec<f64> = (0..session.frame_count())
            .filter_map(|i| {
                ch.numeric_at(FrameIndex::new(i))
                    .map(|v| to_kpa(f64::from(v), ch.unit()))
            })
            .filter(|v| v.is_finite() && *v > 50.0 && *v < 120.0)
            .collect();
        if !vals.is_empty() {
            vals.sort_by(f64::total_cmp);
            return vals[vals.len() / 2];
        }
    }
    101.3
}

fn has_trim_pair(session: &Session) -> bool {
    resolve_canonical_channel(session, CanonicalChannel::Stft).is_some()
        && resolve_canonical_channel(session, CanonicalChannel::Ltft).is_some()
}

fn collect_channel_ids(channels: &[Option<&Channel>], include_total_trim: bool) -> Vec<String> {
    let mut ids = Vec::new();
    if include_total_trim {
        ids.push("total_trim".to_owned());
    }
    for ch in channels.iter().flatten() {
        let id = ch.id().as_str().to_owned();
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    ids
}

fn find_vss(session: &Session) -> Option<&Channel> {
    session.channels().iter().find(|ch| {
        ch.values().as_numeric().is_some() && {
            let l = ch.label().to_ascii_lowercase();
            let id = ch.id().as_str().to_ascii_lowercase();
            l.contains("vehicle speed") || id == "vss" || l == "speed"
        }
    })
}

fn find_tps(session: &Session) -> Option<&Channel> {
    session.channels().iter().find(|ch| {
        ch.values().as_numeric().is_some() && {
            let l = ch.label().to_ascii_lowercase();
            let id = ch.id().as_str().to_ascii_lowercase();
            l.contains("throttle") || id == "tps"
        }
    })
}

#[expect(
    clippy::too_many_lines,
    reason = "evaluates closed-loop gating, sustained runs, cold-start cap, and 3 fuel-trim curve signatures"
)]
fn check_fuel_balance(session: &Session, analysis: &SessionAnalysis) -> HealthCheckResult {
    let stft_ch = resolve_canonical_channel(session, CanonicalChannel::Stft);
    let ltft_ch = resolve_canonical_channel(session, CanonicalChannel::Ltft);
    let rpm_ch = resolve_canonical_channel(session, CanonicalChannel::Rpm);
    let map_ch = resolve_canonical_channel(session, CanonicalChannel::Map);
    let ect_ch = resolve_canonical_channel(session, CanonicalChannel::CoolantTemp);
    let lam_ch = resolve_canonical_channel(session, CanonicalChannel::Lambda);

    let (Some(stft), Some(ltft)) = (stft_ch, ltft_ch) else {
        return make_check(
            HealthCheckId::FuelBalance,
            HealthStatus::NotRecorded,
            (
                "Fuel balance not recorded".to_owned(),
                "Fuel trims not recorded".to_owned(),
            ),
            (
                "This recording does not include both short-term and long-term fuel adjustment sensors.".to_owned(),
                "Missing STFT or LTFT channel in session.".to_owned(),
            ),
            ("No trim channels".to_owned(), "No STFT/LTFT".to_owned()),
            Vec::new(),
            None,
        );
    };

    let n = session.frame_count();
    let jump_ids = collect_channel_ids(&[Some(stft), Some(ltft), map_ch, rpm_ch], true);
    let mut cl_frames = 0usize;
    let mut first_cl_ms: Option<u32> = None;
    let mut last_cl_ms = 0u32;
    let mut cold_only = ect_ch.is_some();
    let mut attn_flags = vec![false; n];
    let mut watch_flags = vec![false; n];
    let mut max_abs = 0.0f64;
    let mut worst_signed = 0.0f64;

    for i in 0..n {
        let frame = FrameIndex::new(i);
        if !is_closed_loop_frame(session, frame) {
            continue;
        }
        if rpm_ch
            .and_then(|c| c.numeric_at(frame))
            .is_some_and(|r| f64::from(r) <= 400.0)
        {
            continue;
        }
        if !analysis.has_fuel_system_channel
            && let Some(l) = lam_ch.and_then(|c| c.numeric_at(frame)).map(f64::from)
            && (l > 1.35 || l < 0.88)
        {
            continue;
        }
        let (Some(s), Some(l)) = (stft.numeric_at(frame), ltft.numeric_at(frame)) else {
            continue;
        };
        let total = f64::from(s) + f64::from(l);
        if !total.is_finite() {
            continue;
        }
        cl_frames += 1;
        let ts = session.timestamp_ms(frame).unwrap_or(0);
        first_cl_ms.get_or_insert(ts);
        last_cl_ms = ts;
        if let Some(ec) = ect_ch
            && let Some(ev) = ec.numeric_at(frame)
            && to_celsius(f64::from(ev), ec.unit()) >= 65.0
        {
            cold_only = false;
        }
        if total.abs() > max_abs {
            max_abs = total.abs();
            worst_signed = total;
        }
        if total.abs() >= 15.0 {
            attn_flags[i] = true;
        }
        if total.abs() > 10.0 {
            watch_flags[i] = true;
        }
    }

    let cl_span_ms = first_cl_ms.map_or(0, |f| last_cl_ms.saturating_sub(f));
    if cl_frames < 20 || cl_span_ms < 10_000 {
        return make_check(
            HealthCheckId::FuelBalance,
            HealthStatus::InsufficientData,
            (
                "Not enough closed-loop driving data".to_owned(),
                "Insufficient CL fuel-trim window".to_owned(),
            ),
            (
                "Need at least 10 seconds and 20 closed-loop samples while running to evaluate fuel balance.".to_owned(),
                format!("Only {cl_frames} CL frames across {:.1}s (need >= 20 frames and >= 10s).", f64::from(cl_span_ms) / 1000.0),
            ),
            (format!("{cl_frames} samples"), format!("n={cl_frames} CL")),
            jump_ids,
            None,
        );
    }

    let pop_bins: Vec<_> = analysis
        .trim_by_airflow
        .iter()
        .filter(|b| b.sample_count >= 10)
        .collect();
    let max_bin_abs = pop_bins
        .iter()
        .map(|b| b.mean_total.abs())
        .fold(0.0f64, f64::max);
    let attn_run = longest_run(session, &attn_flags, 2_000);
    let watch_run = longest_run(session, &watch_flags, 2_000);

    let mut status = if max_bin_abs > 12.0 || attn_run.is_some() {
        HealthStatus::Attention
    } else if max_bin_abs > 7.0 || watch_run.is_some() {
        HealthStatus::Watch
    } else {
        HealthStatus::Normal
    };

    if cold_only && status == HealthStatus::Attention {
        status = HealthStatus::Watch;
    }

    let window = attn_run
        .or(watch_run)
        .map(|(s, e)| pad_window(session, s, e));

    if status == HealthStatus::Normal {
        return make_check(
            HealthCheckId::FuelBalance,
            HealthStatus::Normal,
            (
                "Fuel balance looks healthy".to_owned(),
                "CL fuel trims nominal".to_owned(),
            ),
            (
                "The engine computer made only small fuel adjustments while idling and driving (within plus or minus 7 percent).".to_owned(),
                format!("Total trim within +/-7.0% across populated airflow bins (n={cl_frames} CL frames)."),
            ),
            (
                format!("Peak {worst_signed:+.1} percent"),
                format!("Peak {worst_signed:+.1}% (n={cl_frames})"),
            ),
            jump_ids,
            window,
        );
    }

    // Match the Idle bin explicitly rather than assuming `.first()` is idle on highway-only logs.
    let idle_mean = analysis
        .trim_by_airflow
        .iter()
        .find(|b| b.label.starts_with("Idle") && b.sample_count >= 5)
        .map(|b| b.mean_total);
    let high_mean = analysis
        .trim_by_airflow
        .iter()
        .rev()
        .find(|b| !b.label.starts_with("Idle") && b.sample_count >= 5)
        .map(|b| b.mean_total);

    let (title_p, title_t, detail_p, detail_t) = match (idle_mean, high_mean) {
        (Some(idle), Some(high)) if idle >= 10.0 && (idle - high) >= 5.0 => (
            "Extra fuel added at idle".to_owned(),
            format!("Idle vacuum lean ({idle:+.1}%)"),
            format!(
                "The computer is adding {idle:+.1} percent fuel at idle, then drops to {high:+.1} percent under load. This pattern commonly points to an intake air or vacuum leak."
            ),
            format!(
                "CL total trim {idle:+.1}% at idle vs {high:+.1}% under load; inspect post-MAF intake / vacuum hoses."
            ),
        ),
        (Some(idle), Some(high)) if idle < 8.0 && high >= 7.0 && (high - idle) >= 5.0 => (
            "Extra fuel needed under power".to_owned(),
            format!("Load-rising lean ({high:+.1}%)"),
            format!(
                "Fuel adjustment climbs from {idle:+.1} percent at idle to {high:+.1} percent under load. Check fuel delivery, fuel filter, or intake airflow sensor accuracy."
            ),
            format!(
                "CL total trim rises from {idle:+.1}% idle to {high:+.1}% under load; check fuel supply / MAF scaling."
            ),
        ),
        (Some(idle), Some(high)) if idle <= -10.0 && (high - idle) >= 5.0 => (
            "Fuel pulled back at idle".to_owned(),
            format!("Idle rich bias ({idle:+.1}%)"),
            format!(
                "The computer is removing {idle:+.1} percent fuel at idle (improving to {high:+.1} percent under load). Check for a leaking injector or stuck fuel vapor purge valve."
            ),
            format!(
                "CL total trim {idle:+.1}% at idle vs {high:+.1}% under load; check leaking injector / stuck EVAP purge."
            ),
        ),
        (Some(idle), Some(high)) if (idle - high).abs() <= 3.0 => (
            "Even fuel offset across all driving loads".to_owned(),
            format!("Flat trim offset ({idle:+.1}%)"),
            format!(
                "Fuel adjustment stays near {idle:+.1} percent across both idle and cruising. This flat shift can point to an ethanol fuel blend, fuel pressure offset, or injector calibration rather than a vacuum leak."
            ),
            format!(
                "Flat CL trim across bins (idle {idle:+.1}%, load {high:+.1}%); check fuel blend / pressure / injector scaling."
            ),
        ),
        _ => (
            "Fuel adjustment drifted outside normal".to_owned(),
            format!("Fuel trim drift ({worst_signed:+.1}%)"),
            format!(
                "Combined fuel adjustment reached {worst_signed:+.1} percent during closed-loop driving. Inspect air intake seals and fuel delivery."
            ),
            format!("CL total trim peaked at {worst_signed:+.1}% (n={cl_frames} CL frames)."),
        ),
    };

    let cold_suffix_p = if cold_only {
        " Recorded before the engine reached warm operating temperature."
    } else {
        ""
    };
    let cold_suffix_t = if cold_only {
        " (ECT < 65 C; cold-start skew possible)"
    } else {
        ""
    };

    make_check(
        HealthCheckId::FuelBalance,
        status,
        (title_p, title_t),
        (
            format!("{detail_p}{cold_suffix_p}"),
            format!("{detail_t}{cold_suffix_t}"),
        ),
        (
            format!("Peak {worst_signed:+.1} percent"),
            format!("Peak {worst_signed:+.1}%"),
        ),
        jump_ids,
        window,
    )
}

#[expect(
    clippy::too_many_lines,
    reason = "evaluates KOEO MAP/Baro parity and IAT/Ambient heatsoak guard in one pass"
)]
fn check_koeo_parity(session: &Session, analysis: &SessionAnalysis) -> HealthCheckResult {
    let rpm_ch = resolve_canonical_channel(session, CanonicalChannel::Rpm);
    let map_ch = resolve_canonical_channel(session, CanonicalChannel::Map);
    let baro_ch = resolve_canonical_channel(session, CanonicalChannel::Baro);
    let iat_ch = resolve_canonical_channel(session, CanonicalChannel::IntakeAirTemp);
    let amb_ch = resolve_canonical_channel(session, CanonicalChannel::AmbientAirTemp);

    let has_pressure_pair = rpm_ch.is_some() && map_ch.is_some() && baro_ch.is_some();
    let has_temp_pair = rpm_ch.is_some() && iat_ch.is_some() && amb_ch.is_some();
    let jump_ids = collect_channel_ids(&[map_ch, baro_ch, iat_ch, amb_ch, rpm_ch], false);

    if !has_pressure_pair && !has_temp_pair {
        return make_check(
            HealthCheckId::KoeoParity,
            HealthStatus::NotRecorded,
            (
                "Key-on parity sensors not recorded".to_owned(),
                "KOEO parity channels missing".to_owned(),
            ),
            (
                "Need engine speed alongside intake and outside air pressure sensors to check key-on accuracy.".to_owned(),
                "Missing RPM with MAP/Baro or IAT/Ambient pair.".to_owned(),
            ),
            ("Missing pair".to_owned(), "Missing pair".to_owned()),
            Vec::new(),
            None,
        );
    }

    let map_parity = analysis
        .koeo_map_baro
        .as_ref()
        .filter(|p| p.sample_count >= 3);
    let iat_parity = analysis
        .koeo_iat_ambient
        .as_ref()
        .filter(|p| p.sample_count >= 3);

    if map_parity.is_none() && iat_parity.is_none() {
        return make_check(
            HealthCheckId::KoeoParity,
            HealthStatus::InsufficientData,
            (
                "Key-on check skipped".to_owned(),
                "No KOEO frames recorded".to_owned(),
            ),
            (
                "The recording started with the engine already running, so pre-start sensor accuracy could not be checked.".to_owned(),
                "Need >= 3 frames with RPM == 0 to verify KOEO MAP/Baro parity.".to_owned(),
            ),
            ("No engine-off samples".to_owned(), "0 KOEO frames".to_owned()),
            jump_ids,
            None,
        );
    }

    let mut map_status = HealthStatus::Normal;
    let mut iat_status = HealthStatus::Normal;
    let mut map_vals: Option<(f64, f64, f64, usize)> = None;
    let mut iat_vals: Option<(f64, f64, f64)> = None;
    let mut win: Option<(usize, usize)> = None;

    if let Some(p) = map_parity {
        win = Some(pad_window(
            session,
            p.start_frame.as_usize(),
            p.end_frame.as_usize(),
        ));
        let p_kpa = map_ch.map_or(p.primary_mean, |ch| to_kpa(p.primary_mean, ch.unit()));
        let r_kpa = baro_ch.map_or(p.reference_mean, |ch| to_kpa(p.reference_mean, ch.unit()));
        let delta_kpa = (p_kpa - r_kpa).abs();
        map_vals = Some((p_kpa, r_kpa, delta_kpa, p.sample_count));
        if delta_kpa > 6.0 {
            map_status = HealthStatus::Attention;
        } else if delta_kpa > 3.5 {
            map_status = HealthStatus::Watch;
        }
    }

    // Warm-restart heatsoak makes IAT > Ambient normal; flag Attention only when
    // IAT reads much colder than Ambient or skewed past 35 C.
    if let Some(t) = iat_parity {
        win.get_or_insert_with(|| {
            pad_window(session, t.start_frame.as_usize(), t.end_frame.as_usize())
        });
        let p_c = iat_ch.map_or(t.primary_mean, |ch| to_celsius(t.primary_mean, ch.unit()));
        let r_c = amb_ch.map_or(t.reference_mean, |ch| {
            to_celsius(t.reference_mean, ch.unit())
        });
        let signed_c = p_c - r_c;
        let abs_c = signed_c.abs();
        iat_vals = Some((p_c, r_c, abs_c));
        if signed_c < -8.0 || abs_c > 35.0 {
            iat_status = HealthStatus::Attention;
        } else if abs_c > 12.0 {
            iat_status = HealthStatus::Watch;
        }
    }

    let status = match (map_status, iat_status) {
        (HealthStatus::Attention, _) | (_, HealthStatus::Attention) => HealthStatus::Attention,
        (HealthStatus::Watch, _) | (_, HealthStatus::Watch) => HealthStatus::Watch,
        _ => HealthStatus::Normal,
    };

    // Report the sensor pair that drove the worst status so healthy MAP is not
    // blamed when IAT heatsoak or skew triggered Watch or Attention.
    if map_status == status
        && let Some((p_kpa, r_kpa, delta_kpa, count)) = map_vals
    {
        return match status {
            HealthStatus::Normal => make_check(
                HealthCheckId::KoeoParity,
                HealthStatus::Normal,
                (
                    "Key-on pressure sensors agree".to_owned(),
                    "KOEO MAP/Baro parity OK".to_owned(),
                ),
                (
                    format!(
                        "Before starting, intake air pressure ({p_kpa:.1} kilopascals) matched outside air pressure ({r_kpa:.1} kilopascals) within {delta_kpa:.1} kilopascals."
                    ),
                    format!(
                        "MAP {p_kpa:.1} kPa vs Baro {r_kpa:.1} kPa (delta {delta_kpa:.1} kPa, n={count})."
                    ),
                ),
                (
                    format!("{delta_kpa:.1} kilopascals apart"),
                    format!("delta {delta_kpa:.1} kPa"),
                ),
                jump_ids,
                win,
            ),
            HealthStatus::Watch => make_check(
                HealthCheckId::KoeoParity,
                HealthStatus::Watch,
                (
                    "Small key-on pressure offset".to_owned(),
                    format!("KOEO MAP offset (delta {delta_kpa:.1} kPa)"),
                ),
                (
                    format!(
                        "With key on and engine off, intake pressure ({p_kpa:.1} kilopascals) differed from outside air ({r_kpa:.1} kilopascals) by {delta_kpa:.1} kilopascals."
                    ),
                    format!(
                        "KOEO MAP {p_kpa:.1} vs Baro {r_kpa:.1} kPa (delta {delta_kpa:.1} kPa, n={count})."
                    ),
                ),
                (
                    format!("{delta_kpa:.1} kilopascals apart"),
                    format!("delta {delta_kpa:.1} kPa"),
                ),
                jump_ids,
                win,
            ),
            HealthStatus::Attention => make_check(
                HealthCheckId::KoeoParity,
                HealthStatus::Attention,
                (
                    "Key-on pressure sensor mismatch".to_owned(),
                    format!("KOEO MAP offset (delta {delta_kpa:.1} kPa)"),
                ),
                (
                    format!(
                        "With the key on and engine off, intake pressure ({p_kpa:.1} kilopascals) disagreed with outside air pressure ({r_kpa:.1} kilopascals) by {delta_kpa:.1} kilopascals. Inspect the pressure sensor or wiring."
                    ),
                    format!(
                        "KOEO MAP {p_kpa:.1} kPa vs Baro {r_kpa:.1} kPa at RPM=0 (delta {delta_kpa:.1} kPa > 6.0 kPa); verify MAP sensor/calibration."
                    ),
                ),
                (
                    format!("{delta_kpa:.1} kilopascals apart"),
                    format!("delta {delta_kpa:.1} kPa"),
                ),
                jump_ids,
                win,
            ),
            HealthStatus::InsufficientData | HealthStatus::NotRecorded => unreachable!(),
        };
    }

    let (p_c, r_c, abs_c) = iat_vals.unwrap_or((0.0, 0.0, 0.0));
    let (title_p, title_t, detail_p, detail_t) = match status {
        HealthStatus::Attention => (
            "Key-on intake temperature sensor mismatch".to_owned(),
            format!("KOEO IAT skew (delta {abs_c:.1} C)"),
            format!(
                "With the key on and engine off, intake air temperature ({p_c:.1} degrees Celsius) disagreed with outside air ({r_c:.1} degrees Celsius) by {abs_c:.1} degrees. Inspect the intake air temperature sensor."
            ),
            format!(
                "KOEO IAT {p_c:.1} C vs Ambient {r_c:.1} C (delta {abs_c:.1} C); verify IAT thermistor."
            ),
        ),
        HealthStatus::Watch => (
            "Warm intake air temperature at key-on".to_owned(),
            format!("KOEO IAT heatsoak (delta {abs_c:.1} C)"),
            format!(
                "Key-on intake air temperature ({p_c:.1} degrees Celsius) was {abs_c:.1} degrees above outside air ({r_c:.1} degrees Celsius), which is common after a warm restart."
            ),
            format!(
                "KOEO IAT {p_c:.1} C vs Ambient {r_c:.1} C (delta {abs_c:.1} C); likely warm-restart heatsoak."
            ),
        ),
        _ => (
            "Key-on temperature sensors agree".to_owned(),
            "KOEO IAT/Ambient parity OK".to_owned(),
            format!(
                "Key-on intake air ({p_c:.1} degrees Celsius) matched outside air ({r_c:.1} degrees Celsius) within {abs_c:.1} degrees."
            ),
            format!("KOEO |IAT - Ambient| = {abs_c:.1} C."),
        ),
    };
    make_check(
        HealthCheckId::KoeoParity,
        status,
        (title_p, title_t),
        (detail_p, detail_t),
        (
            format!("{abs_c:.1} degrees apart"),
            format!("delta {abs_c:.1} C"),
        ),
        jump_ids,
        win,
    )
}

#[expect(
    clippy::too_many_lines,
    reason = "evaluates overheat, mapped-thermostat margin, cruise drop, and short cold-start guard"
)]
fn check_cooling(
    session: &Session,
    _regions: &[DrivingRegion],
    profile: Option<&VehicleBuildProfile>,
) -> HealthCheckResult {
    let ect_ch = resolve_canonical_channel(session, CanonicalChannel::CoolantTemp);
    let rpm_ch = resolve_canonical_channel(session, CanonicalChannel::Rpm);
    let vss_ch = find_vss(session);
    let iat_ch = resolve_canonical_channel(session, CanonicalChannel::IntakeAirTemp);

    let Some(ect) = ect_ch else {
        return make_check(
            HealthCheckId::Cooling,
            HealthStatus::NotRecorded,
            (
                "Engine coolant temperature not recorded".to_owned(),
                "ECT not recorded".to_owned(),
            ),
            (
                "This recording does not include an engine coolant temperature sensor.".to_owned(),
                "No ECT channel in session.".to_owned(),
            ),
            ("No coolant sensor".to_owned(), "No ECT".to_owned()),
            Vec::new(),
            None,
        );
    };

    let n = session.frame_count();
    let jump_ids = collect_channel_ids(&[Some(ect), vss_ch, rpm_ch, iat_ch], false);
    let mut running_count = 0usize;
    let mut first_run_ms: Option<u32> = None;
    let mut last_run_ms = 0u32;
    let mut start_ect: Option<f64> = None;
    let mut min_ect = f64::INFINITY;
    let mut max_ect = f64::NEG_INFINITY;
    let mut peak_frame = 0usize;
    let mut overheat_attn = vec![false; n];
    let mut overheat_watch = vec![false; n];
    let mut cruise_drop = vec![false; n];
    let mut any_115 = None;

    for i in 0..n {
        let frame = FrameIndex::new(i);
        if rpm_ch
            .and_then(|c| c.numeric_at(frame))
            .is_some_and(|r| f64::from(r) <= 400.0)
        {
            continue;
        }
        let Some(raw) = ect.numeric_at(frame) else {
            continue;
        };
        let c = to_celsius(f64::from(raw), ect.unit());
        if !c.is_finite() {
            continue;
        }
        running_count += 1;
        let ts = session.timestamp_ms(frame).unwrap_or(0);
        first_run_ms.get_or_insert(ts);
        last_run_ms = ts;
        start_ect.get_or_insert(c);
        min_ect = min_ect.min(c);
        if c > max_ect {
            max_ect = c;
            peak_frame = i;
        }
        if c >= 115.0 && any_115.is_none() {
            any_115 = Some(i);
        }
        if c >= 112.0 {
            overheat_attn[i] = true;
        }
        if c >= 107.0 {
            overheat_watch[i] = true;
        }
        let cruising = vss_ch
            .and_then(|v| v.numeric_at(frame))
            .is_some_and(|s| f64::from(s) >= 55.0)
            || rpm_ch
                .and_then(|r| r.numeric_at(frame))
                .is_some_and(|r| f64::from(r) >= 1_800.0);
        if cruising && max_ect >= 82.0 && (max_ect - c) >= 8.0 && c < 78.0 {
            cruise_drop[i] = true;
        }
    }

    if running_count < 10 {
        return make_check(
            HealthCheckId::Cooling,
            HealthStatus::InsufficientData,
            (
                "Not enough running coolant samples".to_owned(),
                "Insufficient running ECT data".to_owned(),
            ),
            (
                "Need at least 10 coolant temperature samples while the engine is running."
                    .to_owned(),
                format!("Only {running_count} running ECT frames recorded."),
            ),
            (
                format!("{running_count} samples"),
                format!("n={running_count}"),
            ),
            jump_ids,
            None,
        );
    }

    // Overheating takes priority regardless of log length.
    if let Some((s, e)) =
        longest_run(session, &overheat_attn, 3_000).or_else(|| any_115.map(|f| (f, f)))
    {
        return make_check(
            HealthCheckId::Cooling,
            HealthStatus::Attention,
            (
                "Engine coolant ran too hot".to_owned(),
                format!("ECT overheat ({max_ect:.1} C)"),
            ),
            (
                format!(
                    "Coolant temperature reached {max_ect:.1} degrees Celsius. Check coolant level, radiator fan operation, and thermostat."
                ),
                format!("Sustained ECT >= 112 C (peak {max_ect:.1} C); inspect cooling system."),
            ),
            (
                format!("Peak {max_ect:.1} degrees"),
                format!("Peak {max_ect:.1} C"),
            ),
            jump_ids,
            Some(pad_window(session, s, e)),
        );
    }

    if let Some((s, e)) = longest_run(session, &overheat_watch, 10_000) {
        return make_check(
            HealthCheckId::Cooling,
            HealthStatus::Watch,
            (
                "Engine coolant ran slightly warm".to_owned(),
                format!("ECT elevated ({max_ect:.1} C)"),
            ),
            (
                format!(
                    "Coolant reached {max_ect:.1} degrees Celsius. Some modern engines target up to 105 degrees at light cruise, so watch for further rise."
                ),
                format!(
                    "ECT 107-112 C sustained >= 10s (peak {max_ect:.1} C); monitor fan/cooling."
                ),
            ),
            (
                format!("Peak {max_ect:.1} degrees"),
                format!("Peak {max_ect:.1} C"),
            ),
            jump_ids,
            Some(pad_window(session, s, e)),
        );
    }

    if let Some((s, e)) = longest_run(session, &cruise_drop, 5_000) {
        let drop_min = (s..=e)
            .filter_map(|i| {
                ect.numeric_at(FrameIndex::new(i))
                    .map(|v| to_celsius(f64::from(v), ect.unit()))
            })
            .fold(f64::INFINITY, f64::min);
        let drop_delta = (max_ect - drop_min).max(0.0);
        return make_check(
            HealthCheckId::Cooling,
            HealthStatus::Attention,
            (
                "Coolant cooled down while driving".to_owned(),
                format!("ECT cruise drop (-{drop_delta:.0} C to {drop_min:.0} C)"),
            ),
            (
                format!(
                    "Engine temperature dropped by {drop_delta:.0} degrees Celsius to {drop_min:.0} degrees at cruising speed, which commonly points to a thermostat stuck open."
                ),
                format!(
                    "ECT fell below 78 C (-{drop_delta:.0} C from {max_ect:.0} C peak) under cruise airflow; suspect stuck-open thermostat."
                ),
            ),
            (
                format!("Dropped to {drop_min:.0} degrees"),
                format!("{max_ect:.0} -> {drop_min:.0} C"),
            ),
            jump_ids,
            Some(pad_window(session, s, e)),
        );
    }

    let run_dur_s = first_run_ms.map_or(0, |f| last_run_ms.saturating_sub(f)) / 1_000;
    let _ = start_ect;
    let warm_floor_c = profile
        .and_then(|p| p.thermostat_open_c)
        .map_or(78.0, |t| (t - 6.0).clamp(55.0, 82.0));
    if max_ect < warm_floor_c {
        if run_dur_s >= 420 {
            let status = if max_ect < warm_floor_c - 6.0 {
                HealthStatus::Attention
            } else {
                HealthStatus::Watch
            };
            return make_check(
                HealthCheckId::Cooling,
                status,
                (
                    "Engine stayed cooler than normal".to_owned(),
                    format!("Slow warm-up (peak {max_ect:.0} C)"),
                ),
                (
                    format!(
                        "After more than 7 minutes of running, coolant only reached {max_ect:.0} degrees Celsius. Inspect the thermostat."
                    ),
                    format!(
                        "Peak ECT {max_ect:.1} C after {run_dur_s}s running; suspect stuck-open thermostat."
                    ),
                ),
                (
                    format!("Peak {max_ect:.0} degrees"),
                    format!("Peak {max_ect:.0} C ({run_dur_s}s)"),
                ),
                jump_ids,
                Some(pad_window(session, peak_frame, peak_frame)),
            );
        }
        return make_check(
            HealthCheckId::Cooling,
            HealthStatus::InsufficientData,
            (
                "Engine still warming up".to_owned(),
                format!("Warm-up incomplete ({max_ect:.0} C)"),
            ),
            (
                format!(
                    "This short recording ended at {max_ect:.0} degrees Celsius before the engine had time to reach normal operating temperature."
                ),
                format!(
                    "Runtime {run_dur_s}s (< 7 min) with peak ECT {max_ect:.0} C; thermostat check deferred."
                ),
            ),
            (
                format!("Reached {max_ect:.0} degrees"),
                format!("Peak {max_ect:.0} C ({run_dur_s}s)"),
            ),
            jump_ids,
            Some(pad_window(session, peak_frame, peak_frame)),
        );
    }

    make_check(
        HealthCheckId::Cooling,
        HealthStatus::Normal,
        (
            "Engine temperature stayed in range".to_owned(),
            "ECT regulation nominal".to_owned(),
        ),
        (
            format!(
                "Coolant warmed up normally and peaked at {max_ect:.0} degrees Celsius without overheating or dropping at cruising speed."
            ),
            format!("Running ECT range {min_ect:.0}-{max_ect:.0} C; no overheat or cruise drop."),
        ),
        (
            format!("Peak {max_ect:.0} degrees"),
            format!("{min_ect:.0}-{max_ect:.0} C"),
        ),
        jump_ids,
        Some(pad_window(session, peak_frame, peak_frame)),
    )
}

#[expect(
    clippy::too_many_lines,
    reason = "evaluates cranking exclusion, smart-alternator float tolerance, and over/under-voltage bounds"
)]
fn check_charging_voltage(session: &Session) -> HealthCheckResult {
    let volt_ch = resolve_canonical_channel(session, CanonicalChannel::BatteryVoltage);
    let rpm_ch = resolve_canonical_channel(session, CanonicalChannel::Rpm);
    let vss_ch = find_vss(session);

    let Some(volt) = volt_ch else {
        return make_check(
            HealthCheckId::ChargingVoltage,
            HealthStatus::NotRecorded,
            (
                "Charging voltage not recorded".to_owned(),
                "System voltage not recorded".to_owned(),
            ),
            (
                "This recording does not include a battery or control module voltage sensor."
                    .to_owned(),
                "No VPWR / battery voltage channel in session.".to_owned(),
            ),
            ("No voltage sensor".to_owned(), "No VPWR".to_owned()),
            Vec::new(),
            None,
        );
    };

    let n = session.frame_count();
    let jump_ids = collect_channel_ids(&[Some(volt), rpm_ch, vss_ch], false);

    // Skip cranking and 3s post-start recovery by starting after RPM > 400.
    let first_start_ms = rpm_ch.and_then(|r| {
        (0..n).find_map(|i| {
            let f = FrameIndex::new(i);
            (r.numeric_at(f).is_some_and(|v| f64::from(v) > 400.0))
                .then(|| session.timestamp_ms(f).unwrap_or(0))
        })
    });

    let mut running_count = 0usize;
    let mut first_ms: Option<u32> = None;
    let mut last_ms = 0u32;
    let mut min_v = f64::INFINITY;
    let mut max_v = f64::NEG_INFINITY;
    let mut low_attn = vec![false; n];
    let mut low_watch = vec![false; n];
    let mut high_attn = vec![false; n];
    let mut high_watch = vec![false; n];
    let mut below_12_5 = 0usize;

    for i in 0..n {
        let frame = FrameIndex::new(i);
        let ts = session.timestamp_ms(frame).unwrap_or(0);
        if let Some(r) = rpm_ch {
            if !r.numeric_at(frame).is_some_and(|v| f64::from(v) > 500.0) {
                continue;
            }
            if let Some(start_ms) = first_start_ms
                && ts < start_ms.saturating_add(3_000)
            {
                continue;
            }
        }
        let Some(raw) = volt.numeric_at(frame) else {
            continue;
        };
        let v = f64::from(raw);
        if !v.is_finite() || v <= 0.0 {
            continue;
        }
        running_count += 1;
        first_ms.get_or_insert(ts);
        last_ms = ts;
        min_v = min_v.min(v);
        max_v = max_v.max(v);
        if v < 12.5 {
            below_12_5 += 1;
        }
        if v < 12.2 {
            low_attn[i] = true;
        }
        if v < 12.6 {
            low_watch[i] = true;
        }
        if v >= 15.2 {
            high_attn[i] = true;
        }
        if v >= 14.9 {
            high_watch[i] = true;
        }
    }

    let span_ms = first_ms.map_or(0, |f| last_ms.saturating_sub(f));
    if running_count < 10 || span_ms < 5_000 {
        return make_check(
            HealthCheckId::ChargingVoltage,
            HealthStatus::InsufficientData,
            (
                "Not enough running voltage samples".to_owned(),
                "Insufficient running VPWR data".to_owned(),
            ),
            (
                "Need at least 5 seconds of voltage data after startup to check the charging system.".to_owned(),
                format!("Only {running_count} post-start voltage frames ({:.1}s).", f64::from(span_ms) / 1000.0),
            ),
            (format!("{running_count} samples"), format!("n={running_count}")),
            jump_ids,
            None,
        );
    }

    if let Some((s, e)) = longest_run(session, &high_attn, 2_000) {
        return make_check(
            HealthCheckId::ChargingVoltage,
            HealthStatus::Attention,
            (
                "Charging voltage ran too high".to_owned(),
                format!("Over-voltage ({max_v:.1} V)"),
            ),
            (
                format!(
                    "Electrical voltage climbed to {max_v:.1} volts while running. Inspect the alternator voltage regulator."
                ),
                format!("Sustained VPWR >= 15.2 V (peak {max_v:.1} V); regulator overcharge."),
            ),
            (
                format!("Peak {max_v:.1} volts"),
                format!("Peak {max_v:.1} V"),
            ),
            jump_ids,
            Some(pad_window(session, s, e)),
        );
    }

    let chronic_low = span_ms >= 60_000 && (below_12_5 * 5 > running_count * 4) && max_v < 13.2;
    if let Some((s, e)) = longest_run(session, &low_attn, 2_000) {
        return make_check(
            HealthCheckId::ChargingVoltage,
            HealthStatus::Attention,
            (
                "Electrical voltage dropped too low".to_owned(),
                format!("Low charging voltage ({min_v:.1} V)"),
            ),
            (
                format!(
                    "System voltage fell to {min_v:.1} volts while the engine was running. Check the alternator, drive belt, battery, and main ground connections."
                ),
                format!(
                    "Sustained VPWR < 12.2 V at RPM > 500 (min {min_v:.1} V); inspect alternator/belt/grounds."
                ),
            ),
            (format!("Low {min_v:.1} volts"), format!("Min {min_v:.1} V")),
            jump_ids,
            Some(pad_window(session, s, e)),
        );
    }
    if chronic_low {
        return make_check(
            HealthCheckId::ChargingVoltage,
            HealthStatus::Attention,
            (
                "Charging system never rose above battery voltage".to_owned(),
                format!("No alternator charge (max {max_v:.1} V)"),
            ),
            (
                format!(
                    "Voltage stayed below 12.5 volts for most of the drive and never exceeded {max_v:.1} volts. Inspect the alternator."
                ),
                format!(">80% of running log < 12.5 V with max {max_v:.1} V (< 13.2 V)."),
            ),
            (format!("Max {max_v:.1} volts"), format!("Max {max_v:.1} V")),
            jump_ids,
            None,
        );
    }

    if let Some((s, e)) = longest_run(session, &high_watch, 5_000) {
        return make_check(
            HealthCheckId::ChargingVoltage,
            HealthStatus::Watch,
            (
                "Charging voltage ran slightly high".to_owned(),
                format!("Elevated VPWR ({max_v:.1} V)"),
            ),
            (
                format!(
                    "Voltage stayed near {max_v:.1} volts. Cold-weather battery charging can briefly approach 14.9 volts, so monitor once warm."
                ),
                format!("VPWR 14.9-15.2 V sustained >= 5s (peak {max_v:.1} V)."),
            ),
            (
                format!("Peak {max_v:.1} volts"),
                format!("Peak {max_v:.1} V"),
            ),
            jump_ids,
            Some(pad_window(session, s, e)),
        );
    }

    if max_v < 13.0
        && let Some((s, e)) = longest_run(session, &low_watch, 3_000)
    {
        return make_check(
            HealthCheckId::ChargingVoltage,
            HealthStatus::Watch,
            (
                "Charging voltage stayed borderline low".to_owned(),
                format!("Borderline VPWR ({min_v:.1}-{max_v:.1} V)"),
            ),
            (
                format!(
                    "Voltage stayed between {min_v:.1} and {max_v:.1} volts without climbing during deceleration. Test battery and alternator health."
                ),
                format!(
                    "VPWR 12.2-12.6 V sustained >= 3s without >= 13.0 V recovery (max {max_v:.1} V)."
                ),
            ),
            (
                format!("{min_v:.1} to {max_v:.1} volts"),
                format!("{min_v:.1}-{max_v:.1} V"),
            ),
            jump_ids,
            Some(pad_window(session, s, e)),
        );
    }

    make_check(
        HealthCheckId::ChargingVoltage,
        HealthStatus::Normal,
        (
            "Battery and charging voltage look healthy".to_owned(),
            "Charging voltage nominal".to_owned(),
        ),
        (
            format!(
                "System voltage stayed between {min_v:.1} and {max_v:.1} volts while the engine was running."
            ),
            format!(
                "Running range {min_v:.1}-{max_v:.1} V (smart-alternator cruise float tolerated)."
            ),
        ),
        (
            format!("{min_v:.1} to {max_v:.1} volts"),
            format!("{min_v:.1}-{max_v:.1} V"),
        ),
        jump_ids,
        None,
    )
}

#[expect(
    clippy::too_many_lines,
    reason = "evaluates closed-loop stoich tracking with DFCO guard and high-load lean protection"
)]
fn check_lambda_control(
    session: &Session,
    analysis: &SessionAnalysis,
    regions: &[DrivingRegion],
    profile: Option<&VehicleBuildProfile>,
) -> HealthCheckResult {
    let lam_ch = resolve_canonical_channel(session, CanonicalChannel::Lambda);
    let rpm_ch = resolve_canonical_channel(session, CanonicalChannel::Rpm);
    let map_ch = resolve_canonical_channel(session, CanonicalChannel::Map);
    let tps_ch = find_tps(session);

    let Some(lam) = lam_ch else {
        return make_check(
            HealthCheckId::LambdaControl,
            HealthStatus::NotRecorded,
            (
                "Air-fuel ratio sensor not recorded".to_owned(),
                "Upstream Lambda not recorded".to_owned(),
            ),
            (
                "This recording does not include an upstream wideband exhaust oxygen sensor."
                    .to_owned(),
                "No Lambda / Equivalence Ratio channel in session.".to_owned(),
            ),
            ("No oxygen sensor".to_owned(), "No Lambda".to_owned()),
            Vec::new(),
            None,
        );
    };

    let n = session.frame_count();
    let jump_ids = collect_channel_ids(&[Some(lam), map_ch, rpm_ch], has_trim_pair(session));
    let baro = baro_baseline_kpa(session, analysis);
    let min_tps = tps_ch
        .and_then(|c| {
            (0..n)
                .filter_map(|i| c.numeric_at(FrameIndex::new(i)).map(f64::from))
                .filter(|v| v.is_finite())
                .reduce(f64::min)
        })
        .unwrap_or(0.0);

    let mut is_boost_frame = vec![false; n];
    for r in regions {
        if r.phase == DrivingPhase::Boost {
            for flag in is_boost_frame
                .iter_mut()
                .take(r.end_frame.as_usize().min(n - 1) + 1)
                .skip(r.start_frame.as_usize())
            {
                *flag = true;
            }
        }
    }

    let mut cl_vals = Vec::new();
    let mut first_cl_ms: Option<u32> = None;
    let mut last_cl_ms = 0u32;
    let mut cl_attn = vec![false; n];
    let mut cl_watch = vec![false; n];
    let mut load_lean = vec![false; n];
    let mut prev_rpm: Option<f64> = None;

    for i in 0..n {
        let frame = FrameIndex::new(i);
        let rpm = rpm_ch.and_then(|c| c.numeric_at(frame)).map(f64::from);
        if rpm.is_some_and(|r| r <= 500.0) {
            prev_rpm = rpm;
            continue;
        }
        let Some(raw) = lam.numeric_at(frame) else {
            prev_rpm = rpm;
            continue;
        };
        let v = f64::from(raw);
        if !v.is_finite() || v <= 0.1 || v > 3.0 {
            prev_rpm = rpm;
            continue;
        }
        let map = map_ch.and_then(|c| c.numeric_at(frame).map(|m| to_kpa(f64::from(m), c.unit())));
        let tps = tps_ch.and_then(|c| c.numeric_at(frame)).map(f64::from);
        let is_cl = is_closed_loop_frame(session, frame);

        // Euro 6 and Tier 3 turbo GDI engines run 1.00 lambda at light boost, so
        // gate lean alerts to high boost or open-loop heavy load and skip gasoline
        // stoich alerts on Diesel profiles.
        let is_diesel = profile.is_some_and(|p| p.fuel_type == FuelType::Diesel);
        let wot_lean_limit = profile
            .and_then(|p| p.target_wot_lambda)
            .map_or(0.98, |t| (t + 0.06).min(1.05));
        let high_boost = map.is_some_and(|m| m >= baro + 35.0);
        let heavy_load = is_boost_frame[i]
            || (rpm.is_some_and(|r| r >= 3_000.0) && map.is_some_and(|m| m >= baro * 0.90));
        if !is_diesel
            && ((high_boost && v >= wot_lean_limit)
                || (!is_cl && heavy_load && v >= wot_lean_limit)
                || (is_cl && heavy_load && v >= 1.03))
        {
            load_lean[i] = true;
        }

        if !is_cl {
            prev_rpm = rpm;
            continue;
        }
        let rpm_falling = match (rpm, prev_rpm) {
            (Some(cur), Some(prev)) => cur + 50.0 < prev,
            _ => false,
        };
        let likely_dfco = !analysis.has_fuel_system_channel
            && rpm.is_some_and(|r| r > 1_200.0)
            && (tps.is_some_and(|t| t <= min_tps + 2.0)
                || map.is_some_and(|m| m < 25.0)
                || (v > 1.35 && rpm_falling));
        prev_rpm = rpm;
        if likely_dfco || heavy_load {
            continue;
        }

        cl_vals.push(v);
        let ts = session.timestamp_ms(frame).unwrap_or(0);
        first_cl_ms.get_or_insert(ts);
        last_cl_ms = ts;
        if !(0.90..=1.10).contains(&v) {
            cl_attn[i] = true;
        }
        if !(0.93..=1.07).contains(&v) {
            cl_watch[i] = true;
        }
    }

    if let Some((s, e)) = longest_run(session, &load_lean, 1_000) {
        let win_peak_lam = (s..=e)
            .filter_map(|i| lam.numeric_at(FrameIndex::new(i)).map(f64::from))
            .filter(|v| v.is_finite())
            .fold(0.0f64, f64::max);
        return make_check(
            HealthCheckId::LambdaControl,
            HealthStatus::Attention,
            (
                "Engine ran lean under heavy acceleration".to_owned(),
                format!("Lean under load ({win_peak_lam:.2} lambda)"),
            ),
            (
                format!(
                    "Exhaust readings stayed lean ({win_peak_lam:.2}) during strong acceleration, which can cause engine knocking. Check fuel supply before hard driving."
                ),
                format!(
                    "Sustained lean mixture (peak {win_peak_lam:.2} lambda) during high-load pull; inspect fuel delivery/calibration."
                ),
            ),
            (
                format!("Peak {win_peak_lam:.2} under load"),
                format!("Load {win_peak_lam:.2} lambda"),
            ),
            jump_ids,
            Some(pad_window(session, s, e)),
        );
    }

    let cl_span_ms = first_cl_ms.map_or(0, |f| last_cl_ms.saturating_sub(f));
    if cl_vals.len() < 15 || cl_span_ms < 5_000 {
        return make_check(
            HealthCheckId::LambdaControl,
            HealthStatus::InsufficientData,
            (
                "Not enough steady driving mixture samples".to_owned(),
                "Insufficient CL Lambda window".to_owned(),
            ),
            (
                "Need at least 5 seconds and 15 closed-loop samples to evaluate air-fuel mixture tracking.".to_owned(),
                format!("Only {} CL Lambda frames recorded.", cl_vals.len()),
            ),
            (format!("{} samples", cl_vals.len()), format!("n={}", cl_vals.len())),
            jump_ids,
            None,
        );
    }

    cl_vals.sort_by(f64::total_cmp);
    let median = cl_vals[cl_vals.len() / 2];

    if let Some((s, e)) = longest_run(session, &cl_attn, 2_000) {
        return make_check(
            HealthCheckId::LambdaControl,
            HealthStatus::Attention,
            (
                "Air-fuel mixture drifted off target".to_owned(),
                format!("CL Lambda excursion (median {median:.3})"),
            ),
            (
                "The front exhaust oxygen sensor stayed well away from balanced combustion during closed-loop driving.".to_owned(),
                format!("Sustained CL Lambda outside 0.90-1.10 for >= 2.0s (median {median:.3})."),
            ),
            (format!("Median {median:.3}"), format!("Med {median:.3} lambda")),
            jump_ids,
            Some(pad_window(session, s, e)),
        );
    }

    let watch_run = longest_run(session, &cl_watch, 2_000);
    if !(0.97..=1.03).contains(&median) || watch_run.is_some() {
        return make_check(
            HealthCheckId::LambdaControl,
            HealthStatus::Watch,
            (
                "Air-fuel mixture showed mild drift".to_owned(),
                format!("CL Lambda drift (median {median:.3})"),
            ),
            (
                format!(
                    "Median exhaust mixture reading was {median:.3} during normal driving (target is close to 1.00)."
                ),
                format!("CL median {median:.3} lambda or >= 2.0s outside 0.93-1.07."),
            ),
            (
                format!("Median {median:.3}"),
                format!("Med {median:.3} lambda"),
            ),
            jump_ids,
            watch_run.map(|(s, e)| pad_window(session, s, e)),
        );
    }

    make_check(
        HealthCheckId::LambdaControl,
        HealthStatus::Normal,
        (
            "Air-fuel mixture stayed on target".to_owned(),
            "Upstream Lambda nominal".to_owned(),
        ),
        (
            format!(
                "The front exhaust oxygen sensor held close to ideal balance (median {median:.3}) during normal driving."
            ),
            format!("CL median {median:.3} lambda; no lean excursion under load."),
        ),
        (
            format!("Median {median:.3}"),
            format!("Med {median:.3} lambda"),
        ),
        jump_ids,
        None,
    )
}

#[expect(
    clippy::too_many_lines,
    reason = "dual-register overboost, underboost, and normal boost-tracking health verdict"
)]
fn check_boost_tracking(
    session: &Session,
    analysis: &SessionAnalysis,
) -> Option<HealthCheckResult> {
    let bt = analysis.boost_tracking.as_ref()?;
    let act_ch = resolve_canonical_channel(session, CanonicalChannel::BoostActual);
    let des_ch = resolve_canonical_channel(session, CanonicalChannel::BoostDesired);
    let thr_ch = resolve_canonical_channel(session, CanonicalChannel::ThrottleCommanded);
    let jump_ids = collect_channel_ids(&[act_ch, des_ch, thr_ch], false);

    let sensor_verified = bt
        .idle_sensor_baro_delta_kpa
        .is_some_and(|delta| delta <= 5.0);
    let overshoot_psi = bt.max_overshoot_kpa * 0.145_038;
    let undershoot_psi = bt.max_undershoot_kpa.abs() * 0.145_038;

    if bt.max_overshoot_kpa >= 25.0 {
        let parity_plain = if sensor_verified {
            "The boost pressure sensor matches outside air pressure at idle, confirming real physical overboost rather than a skewed sensor."
        } else {
            "Verify boost pressure sensor parity against barometric pressure with key on and engine off."
        };
        let throttle_plain = if bt.throttle_cut_during_overshoot {
            " The engine computer closed the throttle to contain the spike."
        } else {
            ""
        };
        let window_start = bt.max_overshoot_frame.saturating_sub(3);
        let window_end = (bt.max_overshoot_frame + 3).min(session.frame_count().saturating_sub(1));
        return Some(make_check(
            HealthCheckId::BoostTracking,
            HealthStatus::Attention,
            (
                "Turbocharger pressure rose above target".to_owned(),
                "Turbocharger Overboost Detected".to_owned(),
            ),
            (
                format!(
                    "Measured boost exceeded target by {overshoot_psi:.1} pounds per square inch at peak load. {parity_plain}{throttle_plain} Inspect the wastegate control solenoid, vacuum reference hoses, and wastegate actuator."
                ),
                format!(
                    "TIP actual peaked at {:.1} kPa vs {:.1} kPa desired (max overshoot {:+.1} kPa / {:+.1} psi at frame {}). Idle TIP/BARO parity: {}. Inspect wastegate solenoid, reference hoses, and actuator.",
                    bt.peak_actual_kpa,
                    bt.desired_at_peak_kpa,
                    bt.max_overshoot_kpa,
                    overshoot_psi,
                    bt.max_overshoot_frame,
                    bt.idle_sensor_baro_delta_kpa
                        .map_or_else(|| "N/A".to_owned(), |d| format!("{d:.1} kPa"))
                ),
            ),
            (
                format!("+{overshoot_psi:.1} pounds per square inch over target"),
                format!(
                    "{:+.1} kPa ({:+.1} psi)",
                    bt.max_overshoot_kpa, overshoot_psi
                ),
            ),
            jump_ids,
            Some((window_start, window_end)),
        ));
    }

    if bt.max_undershoot_kpa <= -25.0 {
        let window_start = bt.max_undershoot_frame.saturating_sub(3);
        let window_end = (bt.max_undershoot_frame + 3).min(session.frame_count().saturating_sub(1));
        return Some(make_check(
            HealthCheckId::BoostTracking,
            HealthStatus::Watch,
            (
                "Turbocharger pressure lagged below target".to_owned(),
                "Turbocharger Underboost Observed".to_owned(),
            ),
            (
                format!(
                    "Measured boost fell {undershoot_psi:.1} pounds per square inch below target. Inspect intercooler couplers, bypass valve diaphragm, and wastegate linkage."
                ),
                format!(
                    "TIP actual trailed desired by {:.1} kPa (-{undershoot_psi:.1} psi) at frame {}. Check charge pipes, BPV diaphragm, and wastegate preload.",
                    bt.max_undershoot_kpa, bt.max_undershoot_frame
                ),
            ),
            (
                format!("-{undershoot_psi:.1} pounds per square inch below target"),
                format!(
                    "{:.1} kPa (-{undershoot_psi:.1} psi)",
                    bt.max_undershoot_kpa
                ),
            ),
            jump_ids,
            Some((window_start, window_end)),
        ));
    }

    Some(make_check(
        HealthCheckId::BoostTracking,
        HealthStatus::Normal,
        (
            "Turbocharger pressure tracks target".to_owned(),
            "Boost Tracking Normal".to_owned(),
        ),
        (
            "Measured turbocharger pressure stayed closely aligned with the engine computer target across the drive.".to_owned(),
            format!(
                "TIP actual tracked desired across {} frames (peak {:.1} kPa vs {:.1} kPa desired, max delta {:+.1} kPa).",
                bt.sample_count, bt.peak_actual_kpa, bt.desired_at_peak_kpa, bt.max_overshoot_kpa
            ),
        ),
        (
            "Tracks target cleanly".to_owned(),
            format!("Max {:+.1} kPa", bt.max_overshoot_kpa),
        ),
        jump_ids,
        None,
    ))
}

#[expect(
    clippy::too_many_lines,
    reason = "evaluates fuel rail pressure stability across PFI and GDI architectures"
)]
fn check_fuel_rail_pressure(
    session: &Session,
    analysis: &SessionAnalysis,
    regions: &[DrivingRegion],
    profile: Option<&VehicleBuildProfile>,
) -> HealthCheckResult {
    let frp_ch = resolve_canonical_channel(session, CanonicalChannel::Frp);
    let rpm_ch = resolve_canonical_channel(session, CanonicalChannel::Rpm);
    let map_ch = resolve_canonical_channel(session, CanonicalChannel::Map);
    let lam_ch = resolve_canonical_channel(session, CanonicalChannel::Lambda);

    let Some(frp) = frp_ch else {
        return make_check(
            HealthCheckId::FuelRailPressure,
            HealthStatus::NotRecorded,
            (
                "Fuel pressure not recorded".to_owned(),
                "FRP not recorded".to_owned(),
            ),
            (
                "This recording does not include a fuel rail pressure sensor.".to_owned(),
                "No FRP channel in session.".to_owned(),
            ),
            ("No pressure sensor".to_owned(), "No FRP".to_owned()),
            Vec::new(),
            None,
        );
    };

    let n = session.frame_count();
    let jump_ids =
        collect_channel_ids(&[Some(frp), lam_ch, map_ch, rpm_ch], has_trim_pair(session));
    let baro = baro_baseline_kpa(session, analysis);

    let mut running_vals = Vec::new();
    let mut first_ms: Option<u32> = None;
    let mut last_ms = 0u32;
    let mut peak_frp = 0.0f64;
    let mut peak_frame = 0usize;

    for i in 0..n {
        let frame = FrameIndex::new(i);
        if rpm_ch
            .and_then(|c| c.numeric_at(frame))
            .is_some_and(|r| f64::from(r) <= 500.0)
        {
            continue;
        }
        let Some(raw) = frp.numeric_at(frame) else {
            continue;
        };
        let p = to_kpa(f64::from(raw), frp.unit());
        if !p.is_finite() || p <= 0.0 {
            continue;
        }
        running_vals.push(p);
        let ts = session.timestamp_ms(frame).unwrap_or(0);
        first_ms.get_or_insert(ts);
        last_ms = ts;
        if p > peak_frp {
            peak_frp = p;
            peak_frame = i;
        }
    }

    let span_ms = first_ms.map_or(0, |f| last_ms.saturating_sub(f));
    if running_vals.len() < 15 || span_ms < 5_000 {
        return make_check(
            HealthCheckId::FuelRailPressure,
            HealthStatus::InsufficientData,
            (
                "Not enough running fuel pressure samples".to_owned(),
                "Insufficient running FRP data".to_owned(),
            ),
            (
                "Need at least 5 seconds and 15 running samples to evaluate fuel pressure stability.".to_owned(),
                format!("Only {} running FRP frames recorded.", running_vals.len()),
            ),
            (format!("{} samples", running_vals.len()), format!("n={}", running_vals.len())),
            jump_ids,
            None,
        );
    }

    running_vals.sort_by(f64::total_cmp);
    let median_frp = running_vals[running_vals.len() / 2];
    let is_gdi = profile.map_or(median_frp >= 1_000.0, |p| {
        p.fueling_architecture.is_high_pressure_di()
    });
    let pfi_base_frp = profile
        .filter(|p| !p.fueling_architecture.is_high_pressure_di())
        .and_then(|p| p.target_frp_idle_kpa);
    let pfi_rising_rate =
        pfi_base_frp.is_some() && profile.is_some_and(|p| p.induction_type.is_forced_induction());

    if is_gdi && map_ch.is_none() {
        return make_check(
            HealthCheckId::FuelRailPressure,
            HealthStatus::InsufficientData,
            (
                "Need intake pressure to verify direct-injection fuel pressure".to_owned(),
                "GDI FRP load check requires MAP".to_owned(),
            ),
            (
                "Direct-injection fuel pressure changes with engine load, so intake pressure is needed to tell normal deceleration from a pressure drop.".to_owned(),
                format!("GDI FRP detected (median {median_frp:.0} kPa), but no MAP channel to gate active pulls."),
            ),
            (
                format!("Peak {peak_frp:.0} kilopascals"),
                format!("Peak {peak_frp:.0} kPa"),
            ),
            jump_ids,
            Some(pad_window(session, peak_frame, peak_frame)),
        );
    }

    let mut sag_attn = vec![false; n];
    let mut sag_watch = vec![false; n];
    let mut frame_drop_pct = vec![0.0f64; n];

    if is_gdi {
        // Require climbing RPM and MAP within 10% of peak pull MAP so
        // partial-throttle lift does not false-alarm.
        let mut pull_peak = 0.0f64;
        let mut pull_peak_map = 0.0f64;
        let mut prev_rpm = 0.0f64;
        for i in 0..n {
            let frame = FrameIndex::new(i);
            let rpm = rpm_ch
                .and_then(|c| c.numeric_at(frame))
                .map_or(0.0, f64::from);
            let map = map_ch
                .and_then(|c| c.numeric_at(frame).map(|m| to_kpa(f64::from(m), c.unit())))
                .unwrap_or(0.0);
            let Some(raw) = frp.numeric_at(frame) else {
                pull_peak = 0.0;
                pull_peak_map = 0.0;
                continue;
            };
            let p = to_kpa(f64::from(raw), frp.unit());
            if !p.is_finite() || p <= 0.0 {
                continue;
            }
            let lifted = pull_peak_map > 0.0 && map < pull_peak_map * 0.90;
            let in_pull =
                rpm >= 2_500.0 && map >= baro * 0.85 && rpm + 100.0 >= prev_rpm && !lifted;
            if in_pull {
                pull_peak_map = pull_peak_map.max(map);
                if p > pull_peak {
                    pull_peak = p;
                } else if pull_peak > 0.0 {
                    let drop_pct = ((pull_peak - p) / pull_peak) * 100.0;
                    frame_drop_pct[i] = drop_pct;
                    if drop_pct >= 20.0 {
                        sag_attn[i] = true;
                    }
                    if drop_pct >= 12.0 {
                        sag_watch[i] = true;
                    }
                }
            } else {
                pull_peak = 0.0;
                pull_peak_map = 0.0;
            }
            prev_rpm = rpm;
        }
    } else {
        // Require MAP >= 75% Baro when recorded so light-load cruise and decel do not false-alarm.
        for i in 0..n {
            let frame = FrameIndex::new(i);
            let rpm = rpm_ch
                .and_then(|c| c.numeric_at(frame))
                .map_or(0.0, f64::from);
            let loaded = if let Some(mc) = map_ch {
                mc.numeric_at(frame)
                    .is_some_and(|m| to_kpa(f64::from(m), mc.unit()) >= baro * 0.75)
            } else {
                rpm >= 2_500.0
            };
            if !loaded {
                continue;
            }
            let Some(raw) = frp.numeric_at(frame) else {
                continue;
            };
            let p = to_kpa(f64::from(raw), frp.unit());
            if !p.is_finite() || p <= 0.0 {
                continue;
            }
            // Forced-induction PFI with `target_frp_idle_kpa` expects 1:1 boost-referenced rising-rate pressure.
            let expected_frp = if pfi_rising_rate
                && let (Some(base), Some(mc)) = (pfi_base_frp, map_ch)
                && let Some(raw_map) = mc.numeric_at(frame)
            {
                let boost_gauge = (to_kpa(f64::from(raw_map), mc.unit()) - baro).max(0.0);
                base + boost_gauge
            } else {
                pfi_base_frp.unwrap_or(median_frp)
            };
            if expected_frp > 0.0 && p < expected_frp {
                let drop_pct = ((expected_frp - p) / expected_frp) * 100.0;
                frame_drop_pct[i] = drop_pct;
                if drop_pct >= 20.0 {
                    sag_attn[i] = true;
                }
                if drop_pct >= 12.0 {
                    sag_watch[i] = true;
                }
            }
        }
    }

    let min_ms = if is_gdi { 800 } else { 1_000 };
    if let Some((s, e)) = longest_run(session, &sag_attn, min_ms) {
        let win_drop = frame_drop_pct[s..=e].iter().copied().fold(0.0f64, f64::max);
        return make_check(
            HealthCheckId::FuelRailPressure,
            HealthStatus::Attention,
            (
                "Fuel pressure dropped under acceleration".to_owned(),
                format!("FRP sag under load (-{win_drop:.0}%)"),
            ),
            (
                format!(
                    "Fuel rail pressure fell {win_drop:.0} percent during a hard pull while engine speed stayed high, pointing to a weak fuel pump or restricted fuel supply."
                ),
                format!(
                    "{} rail pressure collapsed -{win_drop:.0}% under load; check pump/filter/regulator.",
                    if is_gdi { "GDI" } else { "PFI" }
                ),
            ),
            (
                format!("Dropped {win_drop:.0} percent"),
                format!("-{win_drop:.0}% sag"),
            ),
            jump_ids,
            Some(pad_window(session, s, e)),
        );
    }

    if let Some((s, e)) = longest_run(session, &sag_watch, min_ms) {
        let win_drop = frame_drop_pct[s..=e].iter().copied().fold(0.0f64, f64::max);
        return make_check(
            HealthCheckId::FuelRailPressure,
            HealthStatus::Watch,
            (
                "Mild fuel pressure dip under load".to_owned(),
                format!("FRP dip (-{win_drop:.0}%)"),
            ),
            (
                format!(
                    "Fuel pressure dipped {win_drop:.0} percent under acceleration. Monitor on longer pulls."
                ),
                format!(
                    "{} rail pressure dipped -{win_drop:.0}% under load (peak {peak_frp:.0} kPa).",
                    if is_gdi { "GDI" } else { "PFI" }
                ),
            ),
            (
                format!("Dipped {win_drop:.0} percent"),
                format!("-{win_drop:.0}% dip"),
            ),
            jump_ids,
            Some(pad_window(session, s, e)),
        );
    }

    let had_load = regions
        .iter()
        .any(|r| matches!(r.phase, DrivingPhase::Acceleration | DrivingPhase::Boost));
    let arch_t = if is_gdi { "GDI" } else { "PFI" };
    let load_note_p = if had_load {
        "through acceleration with no pressure drop"
    } else {
        "at light load and idle"
    };
    make_check(
        HealthCheckId::FuelRailPressure,
        HealthStatus::Normal,
        (
            "Fuel pressure held steady".to_owned(),
            format!("FRP stable ({arch_t})"),
        ),
        (
            format!(
                "Fuel rail pressure stayed stable {load_note_p} (peak {peak_frp:.0} kilopascals)."
            ),
            format!(
                "{arch_t} rail pressure stable; peak {peak_frp:.0} kPa, median {median_frp:.0} kPa."
            ),
        ),
        (
            format!("Peak {peak_frp:.0} kilopascals"),
            format!("Peak {peak_frp:.0} kPa"),
        ),
        jump_ids,
        Some(pad_window(session, peak_frame, peak_frame)),
    )
}
