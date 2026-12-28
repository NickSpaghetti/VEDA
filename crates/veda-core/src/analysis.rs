//! Deterministic telemetry analysis engine for OBD-II and ECU sessions.
//!
//! [`analyze_session`] computes repeatable, evidence-backed diagnostic tables
//! directly from columnar [`Session`] channels without regular expressions:
//!
//! - **Canonical channel mapping**: resolves vendor-specific channel labels
//!   to [`CanonicalChannel`] roles including `Rpm`, `Map`, `Baro`, `Stft`,
//!   `Ltft`, `Lambda`, `Frp`, `EvapPurge`, `FuelSystem`, `CoolantTemp`,
//!   `IntakeAirTemp`, and `AmbientAirTemp`.
//! - **Closed-Loop filtering**: excludes `OL`, `OL-Drive`, and `DFCO`
//!   frames from fuel-trim statistics so deceleration fuel cut-off never skews
//!   lean or rich calculations.
//! - **KOEO sensor parity**: compares `MAP` against `Baro` and `IAT` against
//!   `Ambient` on key-on engine-off frames where `RPM == 0`.
//! - **Fuel-trim binning**: computes combined `STFT + LTFT` means across
//!   `MAP`, `RPM`, and `RPM * MAP` airflow proxy bins.
//! - **Peak and EVAP checks**: records peak `MAP` boost, peak `FRP`, and
//!   fuel-trim behavior when EVAP purge is inactive versus active.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::channel::Channel;
use crate::frame::FrameIndex;
use crate::session::Session;

/// Closed-Loop fuel-trim binning axis supported by the analyzer and UIs.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BinAxis {
    /// Airflow proxy `RPM * MAP` bins.
    #[default]
    Airflow,
    /// Intake manifold absolute pressure `MAP` bins.
    Map,
    /// Engine speed `RPM` bins.
    Rpm,
}

impl BinAxis {
    /// Returns the canonical wire string: `"airflow"`, `"map"`, or `"rpm"`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Airflow => "airflow",
            Self::Map => "map",
            Self::Rpm => "rpm",
        }
    }

    /// Parses a wire string into a [`BinAxis`].
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "airflow" => Some(Self::Airflow),
            "map" => Some(Self::Map),
            "rpm" => Some(Self::Rpm),
            _ => None,
        }
    }
}

/// Canonical automotive telemetry signal roles recognized by the analyzer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CanonicalChannel {
    /// Engine speed in `rpm`.
    Rpm,
    /// Intake manifold absolute pressure in `kPa`.
    Map,
    /// Ambient barometric pressure in `kPa`.
    Baro,
    /// Bank 1 short-term fuel trim in `%`.
    Stft,
    /// Bank 1 long-term fuel trim in `%`.
    Ltft,
    /// Primary oxygen sensor equivalence ratio in `lambda`.
    Lambda,
    /// Actual fuel rail pressure in `kPa`.
    Frp,
    /// Desired or target fuel rail pressure in `kPa`.
    FrpDesired,
    /// Actual low-side fuel supply pressure in `kPa`.
    LpfpActual,
    /// Desired low-side fuel supply pressure in `kPa`.
    LpfpDesired,
    /// Commanded evaporative purge duty cycle in `%`.
    EvapPurge,
    /// Categorical fuel system closed or open loop status.
    FuelSystem,
    /// Engine coolant temperature in `degC`.
    CoolantTemp,
    /// Intake air temperature in `degC`.
    IntakeAirTemp,
    /// Ambient air temperature in `degC`.
    AmbientAirTemp,
    /// Control module or battery charging system voltage in `V`.
    BatteryVoltage,
    /// Measured turbocharger or throttle-inlet boost pressure in `kPa`.
    BoostActual,
    /// Desired or commanded turbocharger boost pressure in `kPa`.
    BoostDesired,
    /// Turbocharger wastegate control solenoid duty cycle in `%`.
    WastegateDuty,
    /// Turbocharger bypass or diverter valve command.
    BypassValve,
    /// Commanded electronic throttle actuator position in `%`.
    ThrottleCommanded,
}

/// Key-on engine-off parity check between two physical sensors at `RPM == 0`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SensorParity {
    /// Mean reading of the primary sensor across KOEO frames.
    pub primary_mean: f64,
    /// Mean reading of the reference sensor across KOEO frames.
    pub reference_mean: f64,
    /// Absolute difference `|primary_mean - reference_mean|`.
    pub abs_delta: f64,
    /// Number of valid KOEO frames included.
    pub sample_count: usize,
    /// First KOEO frame index included.
    pub start_frame: FrameIndex,
    /// Last KOEO frame index included.
    pub end_frame: FrameIndex,
}

/// Closed-loop combined fuel-trim statistics for a single operating bin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrimBin {
    /// Human-readable bin label, such as `"Idle (<30k)"`.
    pub label: Box<str>,
    /// Number of valid Closed-Loop frames in this bin.
    pub sample_count: usize,
    /// Mean short-term fuel trim in `%`.
    pub mean_stft: f64,
    /// Mean long-term fuel trim in `%`.
    pub mean_ltft: f64,
    /// Mean combined `STFT + LTFT` fuel trim in `%`.
    pub mean_total: f64,
}

/// Peak numeric reading and the frame index where it occurred.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PeakReading {
    /// Maximum finite value observed.
    pub value: f64,
    /// Frame index where the peak occurred.
    pub frame: FrameIndex,
    /// Optional Lambda reading at the peak frame.
    pub lambda_at_peak: Option<f64>,
    /// Optional FRP reading at the peak frame.
    pub frp_at_peak: Option<f64>,
}

/// Closed-loop total fuel-trim split between inactive and active EVAP purge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EvapTrimSplit {
    /// Number of Closed-Loop frames with EVAP purge `<= 1.0%`.
    pub purge_off_samples: usize,
    /// Mean total fuel trim in `%` while EVAP purge is inactive.
    pub purge_off_mean_total: Option<f64>,
    /// Number of Closed-Loop frames with EVAP purge `> 5.0%`.
    pub purge_active_samples: usize,
    /// Mean total fuel trim in `%` while EVAP purge is active.
    pub purge_active_mean_total: Option<f64>,
}

/// Deterministic desired-versus-actual turbocharger boost tracking summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoostTrackingSummary {
    /// Number of valid paired desired and actual boost frames analyzed.
    pub sample_count: usize,
    /// Peak measured boost pressure in `kPa`.
    pub peak_actual_kpa: f64,
    /// Desired boost pressure at the peak measured frame in `kPa`.
    pub desired_at_peak_kpa: f64,
    /// Largest positive overshoot (`actual - desired`) in `kPa`.
    pub max_overshoot_kpa: f64,
    /// Zero-based frame index of `max_overshoot_kpa`.
    pub max_overshoot_frame: usize,
    /// Largest negative undershoot (`actual - desired`) in `kPa`.
    pub max_undershoot_kpa: f64,
    /// Zero-based frame index of `max_undershoot_kpa`.
    pub max_undershoot_frame: usize,
    /// Idle or no-load `|actual_boost - baro|` parity delta in `kPa`, if measurable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_sensor_baro_delta_kpa: Option<f64>,
    /// Whether the ECU pulled commanded throttle back during or right after peak overshoot.
    pub throttle_cut_during_overshoot: bool,
}

/// Deterministic analysis output computed from a single [`Session`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionAnalysis {
    /// Total frames in the analyzed session.
    pub frame_count: usize,
    /// Number of frames identified as Closed-Loop `CL`.
    pub closed_loop_frames: usize,
    /// Whether a fuel-system status channel was present for `CL` filtering.
    pub has_fuel_system_channel: bool,
    /// KOEO `MAP` versus `Baro` parity check.
    pub koeo_map_baro: Option<SensorParity>,
    /// KOEO `IAT` versus `Ambient` parity check.
    pub koeo_iat_ambient: Option<SensorParity>,
    /// Closed-Loop fuel trims binned by `MAP` in `kPa`.
    pub trim_by_map: Vec<TrimBin>,
    /// Closed-Loop fuel trims binned by `RPM`.
    pub trim_by_rpm: Vec<TrimBin>,
    /// Closed-Loop fuel trims binned by `RPM * MAP` airflow proxy.
    pub trim_by_airflow: Vec<TrimBin>,
    /// Peak intake `MAP` boost reading with optional `Lambda` and `FRP`.
    pub boost_peak: Option<PeakReading>,
    /// Peak `FRP` fuel rail pressure reading.
    pub frp_peak: Option<PeakReading>,
    /// Closed-Loop total trim split by EVAP purge activity.
    pub evap_correlation: Option<EvapTrimSplit>,
    /// Desired-versus-actual boost tracking summary when enhanced PCM boost channels are present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boost_tracking: Option<BoostTrackingSummary>,
}

/// High-level diagnostic subsystem used to group large multi-module channel lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChannelSubsystem {
    /// Turbocharger boost, wastegate, bypass valve, and charge-air cooling.
    BoostAndTurbo,
    /// Fuel trims, rail pressure, injectors, oxygen sensors, and airflow.
    FuelAndAir,
    /// Spark timing, knock counters, camshafts, and misfire monitors.
    IgnitionAndMisfire,
    /// Coolant temperature, coolant level, radiator fan, and ambient thermal channels.
    CoolingAndThermal,
    /// Gear selection, shaft speeds, torque converter slip, and shift behavior.
    TransmissionAndDrivetrain,
    /// Anti-lock brakes, wheel speeds, brake pedal pressure, and steering.
    BrakesAndChassis,
    /// Battery voltage, climate control, doors, liftgate, lighting, and body modules.
    BodyAndElectrical,
    /// Evaporative purge, fuel tank pressure, and emissions readiness.
    EvapAndEmissions,
    /// General or uncategorized telemetry channels.
    General,
}

impl ChannelSubsystem {
    /// Returns a Plain English subsystem group label with zero abbreviations.
    #[must_use]
    pub const fn label_plain(self) -> &'static str {
        match self {
            Self::BoostAndTurbo => "Turbocharger and Boost",
            Self::FuelAndAir => "Fuel and Air Metering",
            Self::IgnitionAndMisfire => "Ignition, Timing, and Misfire",
            Self::CoolingAndThermal => "Cooling and Temperatures",
            Self::TransmissionAndDrivetrain => "Transmission and Drivetrain",
            Self::BrakesAndChassis => "Brakes, Steering, and Chassis",
            Self::BodyAndElectrical => "Body, Climate, and Electrical",
            Self::EvapAndEmissions => "Emissions and Fuel Vapor",
            Self::General => "General Telemetry",
        }
    }
}

/// Classifies any OBD-II or OEM enhanced channel label into a [`ChannelSubsystem`].
#[must_use]
pub fn classify_channel_subsystem(label: &str) -> ChannelSubsystem {
    let low = label.trim().to_ascii_lowercase();
    if low.contains("boost")
        || low.contains("wastegate")
        || low.contains("charge air")
        || low.contains("throttle inlet")
        || low.contains("bypass valve")
        || low.contains("turbo")
    {
        return ChannelSubsystem::BoostAndTurbo;
    }
    if low.contains("evap")
        || low.contains("fuel tank pressure")
        || low.contains("catalyst")
        || low.contains("obd drive cycle")
    {
        return ChannelSubsystem::EvapAndEmissions;
    }
    if low.contains("fuel")
        || low.contains("trim")
        || low.contains("lambda")
        || low.contains("equivalence")
        || low.contains("o2")
        || low.contains("oxygen")
        || low.contains("airflow")
        || low.contains("maf")
        || low.contains("manifold absolute")
        || low.contains("barometric")
    {
        return ChannelSubsystem::FuelAndAir;
    }
    if low.contains("misfire")
        || low.contains("knock")
        || low.contains("ignition")
        || low.contains("camshaft")
        || low.contains("cmp")
        || low.contains("ckp")
        || low.contains("acceleration value of cylinder")
    {
        return ChannelSubsystem::IgnitionAndMisfire;
    }
    if low.contains("coolant") || low.contains("ambient air") || low.contains("intake air temp") {
        return ChannelSubsystem::CoolingAndThermal;
    }
    if low.contains("gear")
        || low.contains("turbine shaft")
        || low.contains("output shaft")
        || low.contains("torque converter")
        || low.contains("shift")
        || low.contains("axle")
        || low.contains("transmission")
    {
        return ChannelSubsystem::TransmissionAndDrivetrain;
    }
    if low.contains("brake")
        || low.contains("wheel speed")
        || low.contains("steering")
        || low.contains("abs")
        || low.contains("yaw")
    {
        return ChannelSubsystem::BrakesAndChassis;
    }
    if low.contains("battery")
        || low.contains("voltage")
        || low.contains("air conditioning")
        || low.contains("hvac")
        || low.contains("door")
        || low.contains("liftgate")
        || low.contains("airbag")
    {
        return ChannelSubsystem::BodyAndElectrical;
    }
    ChannelSubsystem::General
}

/// Resolves a [`CanonicalChannel`] from `session` using normalized label matching.
#[must_use]
pub fn resolve_canonical_channel(session: &Session, role: CanonicalChannel) -> Option<&Channel> {
    session
        .channels()
        .iter()
        .find(|ch| matches_role(ch.label(), role) || matches_role(ch.id().as_str(), role))
}

/// Returns `true` when `frame` is in Closed-Loop `CL` fuel control.
///
/// Explicitly excludes `OL`, `OL-Drive`, `OL-Fault`, `DFCO`, and `Open Loop`
/// states. When no fuel-system channel is present, returns `true`.
#[must_use]
pub fn is_closed_loop_frame(session: &Session, frame: FrameIndex) -> bool {
    let Some(ch) = resolve_canonical_channel(session, CanonicalChannel::FuelSystem) else {
        return true;
    };
    is_closed_loop_channel_frame(ch, frame)
}

/// Runs deterministic diagnostic analyses over `session`.
#[must_use]
pub fn analyze_session(session: &Session) -> SessionAnalysis {
    let frame_count = session.frame_count();
    let rpm_ch = resolve_canonical_channel(session, CanonicalChannel::Rpm);
    let map_ch = resolve_canonical_channel(session, CanonicalChannel::Map);
    let baro_ch = resolve_canonical_channel(session, CanonicalChannel::Baro);
    let stft_ch = resolve_canonical_channel(session, CanonicalChannel::Stft);
    let ltft_ch = resolve_canonical_channel(session, CanonicalChannel::Ltft);
    let lam_ch = resolve_canonical_channel(session, CanonicalChannel::Lambda);
    let frp_ch = resolve_canonical_channel(session, CanonicalChannel::Frp);
    let evap_ch = resolve_canonical_channel(session, CanonicalChannel::EvapPurge);
    let fuel_sys_ch = resolve_canonical_channel(session, CanonicalChannel::FuelSystem);
    let iat_ch = resolve_canonical_channel(session, CanonicalChannel::IntakeAirTemp);
    let amb_ch = resolve_canonical_channel(session, CanonicalChannel::AmbientAirTemp);

    let has_fuel_system_channel = fuel_sys_ch.is_some();
    let mut cl_flags = Vec::with_capacity(frame_count);
    let mut closed_loop_frames = 0usize;
    for i in 0..frame_count {
        let frame = FrameIndex::new(i);
        let is_cl = match fuel_sys_ch {
            Some(ch) => is_closed_loop_channel_frame(ch, frame),
            None => true,
        };
        if is_cl {
            closed_loop_frames += 1;
        }
        cl_flags.push(is_cl);
    }

    let koeo_map_baro = compute_koeo_parity(frame_count, rpm_ch, map_ch, baro_ch);
    let koeo_iat_ambient = compute_koeo_parity(frame_count, rpm_ch, iat_ch, amb_ch);

    let trim_by_map = compute_trim_bins(
        frame_count,
        &cl_flags,
        stft_ch,
        ltft_ch,
        &[
            ("Vacuum (<35 kPa)", None, Some(35.0)),
            ("Part Load (35-65 kPa)", Some(35.0), Some(65.0)),
            ("Mid Load (65-100 kPa)", Some(65.0), Some(100.0)),
            ("Boost (>=100 kPa)", Some(100.0), None),
        ],
        |frame| map_ch.and_then(|c| c.numeric_at(frame)).map(f64::from),
    );

    let trim_by_rpm = compute_trim_bins(
        frame_count,
        &cl_flags,
        stft_ch,
        ltft_ch,
        &[
            ("Idle (<1000 rpm)", None, Some(1_000.0)),
            ("Low (1000-2000 rpm)", Some(1_000.0), Some(2_000.0)),
            ("Mid (2000-3500 rpm)", Some(2_000.0), Some(3_500.0)),
            ("High (>=3500 rpm)", Some(3_500.0), None),
        ],
        |frame| rpm_ch.and_then(|c| c.numeric_at(frame)).map(f64::from),
    );

    let trim_by_airflow = compute_trim_bins(
        frame_count,
        &cl_flags,
        stft_ch,
        ltft_ch,
        &[
            ("Idle (<30k)", None, Some(30_000.0)),
            ("Low Cruise (30k-60k)", Some(30_000.0), Some(60_000.0)),
            ("Mid Cruise (60k-100k)", Some(60_000.0), Some(100_000.0)),
            ("Accel (100k-200k)", Some(100_000.0), Some(200_000.0)),
            ("High Load (200k-400k)", Some(200_000.0), Some(400_000.0)),
            ("Boost (>=400k)", Some(400_000.0), None),
        ],
        |frame| {
            let rpm = rpm_ch?.numeric_at(frame)?;
            let map = map_ch?.numeric_at(frame)?;
            Some(f64::from(rpm) * f64::from(map))
        },
    );

    let boost_peak = compute_peak(frame_count, map_ch, lam_ch, frp_ch);
    let frp_peak = compute_peak(frame_count, frp_ch, lam_ch, None);
    let evap_correlation = compute_evap_split(frame_count, &cl_flags, evap_ch, stft_ch, ltft_ch);

    let boost_actual_ch = resolve_canonical_channel(session, CanonicalChannel::BoostActual);
    let boost_desired_ch = resolve_canonical_channel(session, CanonicalChannel::BoostDesired);
    let throttle_cmd_ch = resolve_canonical_channel(session, CanonicalChannel::ThrottleCommanded);
    let boost_tracking = compute_boost_tracking(
        frame_count,
        boost_actual_ch,
        boost_desired_ch,
        baro_ch,
        throttle_cmd_ch,
    );

    SessionAnalysis {
        frame_count,
        closed_loop_frames,
        has_fuel_system_channel,
        koeo_map_baro,
        koeo_iat_ambient,
        trim_by_map,
        trim_by_rpm,
        trim_by_airflow,
        boost_peak,
        frp_peak,
        evap_correlation,
        boost_tracking,
    }
}

fn is_closed_loop_channel_frame(ch: &Channel, frame: FrameIndex) -> bool {
    if let Some(status) = ch.category_at(frame) {
        return is_closed_loop_label(status);
    }
    if let Some(code) = ch.numeric_at(frame) {
        // SAE J1979 Mode 01 PID 0x03: 2 = Closed Loop (O2 sensor), 4 = Closed Loop (O2 fault).
        return (code - 2.0).abs() < 0.1 || (code - 4.0).abs() < 0.1;
    }
    false
}

fn is_closed_loop_label(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty()
        || lower.starts_with("ol")
        || lower.contains("open loop")
        || lower.contains("dfco")
    {
        return false;
    }
    lower == "cl"
        || lower.starts_with("cl-")
        || lower.starts_with("cl ")
        || lower.contains("closed loop")
}

fn is_status_or_electrical_aux(lower: &str) -> bool {
    lower.contains("status")
        || lower.contains("unreliable")
        || lower.contains("fault")
        || lower.contains("transducer")
        || lower.contains("(v)")
        || lower.contains("voltage")
        || lower.contains("(hz)")
}

#[expect(
    clippy::too_many_lines,
    reason = "exhaustive CanonicalChannel keyword classifier covering standard OBD-II and OEM PCM labels"
)]
fn matches_role(raw_label: &str, role: CanonicalChannel) -> bool {
    let lower = raw_label.trim().to_ascii_lowercase();
    match role {
        CanonicalChannel::Rpm => {
            !lower.contains("misfire")
                && !lower.contains("desired")
                && !lower.contains("shift")
                && (lower == "rpm"
                    || lower.contains("engine rpm")
                    || lower.contains("engine speed")
                    || lower.contains("revolutions per minute"))
        }
        CanonicalChannel::Map => {
            !is_status_or_electrical_aux(&lower)
                && (lower == "map"
                    || lower == "map_kpa"
                    || lower.contains("intake map")
                    || lower.contains("manifold absolute pressure"))
        }
        CanonicalChannel::Baro => {
            !is_status_or_electrical_aux(&lower)
                && (lower == "baro" || lower.contains("barometric"))
        }
        CanonicalChannel::Stft => {
            !lower.contains("b1s2")
                && (lower == "stft"
                    || lower.contains("short term fuel trim")
                    || lower.contains("stft bank 1")
                    || lower.contains("stft1"))
        }
        CanonicalChannel::Ltft => {
            lower == "ltft"
                || lower.contains("long term fuel trim")
                || lower.contains("ltft bank 1")
                || lower.contains("ltft1")
        }
        CanonicalChannel::Lambda => {
            lower == "lambda" || lower.contains("equivalence ratio") || lower.contains("lambda")
        }
        CanonicalChannel::Frp => {
            !is_status_or_electrical_aux(&lower)
                && !lower.contains("desired")
                && (lower == "frp" || lower.contains("fuel rail pressure"))
        }
        CanonicalChannel::FrpDesired => {
            !is_status_or_electrical_aux(&lower)
                && (lower == "frp_des"
                    || (lower.contains("fuel rail pressure") && lower.contains("desired")))
        }
        CanonicalChannel::LpfpActual => {
            !is_status_or_electrical_aux(&lower)
                && !lower.contains("desired")
                && (lower == "lpfp" || lower.contains("low side fuel pressure"))
        }
        CanonicalChannel::LpfpDesired => {
            !is_status_or_electrical_aux(&lower)
                && (lower == "lpfp_des"
                    || (lower.contains("low side fuel pressure") && lower.contains("desired")))
        }
        CanonicalChannel::EvapPurge => {
            lower.contains("evaporative purge") || lower.contains("evap purge")
        }
        CanonicalChannel::FuelSystem => {
            (lower.contains("fuel system") && !lower.contains("monitor"))
                || lower == "fuel_loop"
                || lower == "loop_status"
        }
        CanonicalChannel::CoolantTemp => {
            !is_status_or_electrical_aux(&lower)
                && (lower == "ect" || lower.contains("coolant temp"))
        }
        CanonicalChannel::IntakeAirTemp => {
            !is_status_or_electrical_aux(&lower)
                && (lower == "iat" || lower.contains("intake air temp"))
        }
        CanonicalChannel::AmbientAirTemp => {
            !is_status_or_electrical_aux(&lower)
                && (lower.contains("ambient air temp") || lower.contains("ambient temp"))
        }
        CanonicalChannel::BatteryVoltage => {
            lower == "voltage"
                || lower == "vpwr"
                || lower.contains("battery volt")
                || lower.contains("battery positive volt")
                || lower.contains("module volt")
                || lower.contains("system volt")
        }
        CanonicalChannel::BoostActual => {
            !is_status_or_electrical_aux(&lower)
                && !lower.contains("desired")
                && !lower.contains("target")
                && (lower == "tip"
                    || lower == "boost"
                    || lower == "boost_actual"
                    || lower.contains("measured boost")
                    || lower.contains("throttle inlet pressure")
                    || lower.contains("turbocharger boost"))
        }
        CanonicalChannel::BoostDesired => {
            !is_status_or_electrical_aux(&lower)
                && (lower == "tip_des"
                    || lower == "boost_desired"
                    || lower.contains("desired boost")
                    || lower.contains("target boost")
                    || (lower.contains("throttle inlet pressure") && lower.contains("desired")))
        }
        CanonicalChannel::WastegateDuty => {
            !is_status_or_electrical_aux(&lower)
                && (lower == "wgc"
                    || lower == "tc_wgc"
                    || lower.contains("wastegate control")
                    || lower.contains("wastegate duty")
                    || lower.contains("boost control solenoid"))
        }
        CanonicalChannel::BypassValve => {
            lower == "bpv"
                || lower == "tc_bpv"
                || lower.contains("bypass valve")
                || lower.contains("diverter valve")
        }
        CanonicalChannel::ThrottleCommanded => {
            !is_status_or_electrical_aux(&lower)
                && (lower.contains("commanded throttle")
                    || lower.contains("throttle actuator control"))
        }
    }
}

fn pressure_to_kpa(val: f64, unit: &str) -> f64 {
    let low = unit.trim().to_ascii_lowercase();
    if low == "psi" {
        val * 6.894_757
    } else if low == "bar" {
        val * 100.0
    } else {
        val
    }
}

fn compute_boost_tracking(
    frame_count: usize,
    actual_ch: Option<&Channel>,
    desired_ch: Option<&Channel>,
    baro_ch: Option<&Channel>,
    throttle_ch: Option<&Channel>,
) -> Option<BoostTrackingSummary> {
    let (Some(act_ch), Some(des_ch)) = (actual_ch, desired_ch) else {
        return None;
    };
    let mut sample_count = 0usize;
    let mut peak_actual_kpa = f64::NEG_INFINITY;
    let mut desired_at_peak_kpa = 0.0;
    let mut max_overshoot_kpa = f64::NEG_INFINITY;
    let mut max_overshoot_frame = 0usize;
    let mut max_undershoot_kpa = f64::INFINITY;
    let mut max_undershoot_frame = 0usize;
    let mut idle_deltas: Vec<f64> = Vec::new();

    for i in 0..frame_count {
        let frame = FrameIndex::new(i);
        let (Some(a_raw), Some(d_raw)) = (act_ch.numeric_at(frame), des_ch.numeric_at(frame))
        else {
            continue;
        };
        let a = pressure_to_kpa(f64::from(a_raw), act_ch.unit().as_str());
        let d = pressure_to_kpa(f64::from(d_raw), des_ch.unit().as_str());
        if !a.is_finite() || !d.is_finite() {
            continue;
        }
        sample_count += 1;
        if a > peak_actual_kpa {
            peak_actual_kpa = a;
            desired_at_peak_kpa = d;
        }
        let delta = a - d;
        if delta > max_overshoot_kpa {
            max_overshoot_kpa = delta;
            max_overshoot_frame = i;
        }
        if delta < max_undershoot_kpa {
            max_undershoot_kpa = delta;
            max_undershoot_frame = i;
        }
        if let Some(b_ch) = baro_ch
            && let Some(b_raw) = b_ch.numeric_at(frame)
        {
            let baro = pressure_to_kpa(f64::from(b_raw), b_ch.unit().as_str());
            if baro.is_finite() && (d - baro).abs() <= 2.5 {
                idle_deltas.push((a - baro).abs());
            }
        }
    }

    if sample_count == 0 {
        return None;
    }

    let idle_sensor_baro_delta_kpa = if idle_deltas.is_empty() {
        None
    } else {
        idle_deltas.sort_by(f64::total_cmp);
        Some(idle_deltas[idle_deltas.len() / 2])
    };

    let throttle_cut_during_overshoot = throttle_ch.is_some_and(|t_ch| {
        let curr = t_ch
            .numeric_at(FrameIndex::new(max_overshoot_frame))
            .map(f64::from);
        let next = if max_overshoot_frame + 1 < frame_count {
            t_ch.numeric_at(FrameIndex::new(max_overshoot_frame + 1))
                .map(f64::from)
        } else {
            None
        };
        matches!((curr, next), (Some(c), Some(n)) if c - n >= 15.0)
    });

    Some(BoostTrackingSummary {
        sample_count,
        peak_actual_kpa,
        desired_at_peak_kpa,
        max_overshoot_kpa,
        max_overshoot_frame,
        max_undershoot_kpa,
        max_undershoot_frame,
        idle_sensor_baro_delta_kpa,
        throttle_cut_during_overshoot,
    })
}

fn compute_koeo_parity(
    frame_count: usize,
    rpm_ch: Option<&Channel>,
    primary_ch: Option<&Channel>,
    reference_ch: Option<&Channel>,
) -> Option<SensorParity> {
    let (rpm, primary, reference) = (rpm_ch?, primary_ch?, reference_ch?);
    let mut sum_p = 0.0f64;
    let mut sum_r = 0.0f64;
    let mut count = 0usize;
    let mut first: Option<FrameIndex> = None;
    let mut last: Option<FrameIndex> = None;

    for i in 0..frame_count {
        let frame = FrameIndex::new(i);
        let Some(rpm_val) = rpm.numeric_at(frame) else {
            continue;
        };
        if rpm_val.abs() > 1.0 {
            continue;
        }
        if let (Some(p), Some(r)) = (primary.numeric_at(frame), reference.numeric_at(frame))
            && p.is_finite()
            && r.is_finite()
        {
            sum_p += f64::from(p);
            sum_r += f64::from(r);
            count += 1;
            if first.is_none() {
                first = Some(frame);
            }
            last = Some(frame);
        }
    }

    if count == 0 {
        return None;
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "frame count fits well within f64 mantissa"
    )]
    let denom = count as f64;
    let primary_mean = sum_p / denom;
    let reference_mean = sum_r / denom;
    Some(SensorParity {
        primary_mean,
        reference_mean,
        abs_delta: (primary_mean - reference_mean).abs(),
        sample_count: count,
        start_frame: first?,
        end_frame: last?,
    })
}

fn compute_trim_bins<F>(
    frame_count: usize,
    cl_flags: &[bool],
    stft_ch: Option<&Channel>,
    ltft_ch: Option<&Channel>,
    specs: &[(&str, Option<f64>, Option<f64>)],
    key_fn: F,
) -> Vec<TrimBin>
where
    F: Fn(FrameIndex) -> Option<f64>,
{
    let (Some(stft), Some(ltft)) = (stft_ch, ltft_ch) else {
        return Vec::new();
    };

    let mut accum: Vec<(usize, f64, f64)> = vec![(0, 0.0, 0.0); specs.len()];

    for (i, &is_cl) in cl_flags.iter().enumerate().take(frame_count) {
        if !is_cl {
            continue;
        }
        let frame = FrameIndex::new(i);
        let Some(key) = key_fn(frame).filter(|v| v.is_finite()) else {
            continue;
        };
        let (Some(s), Some(l)) = (stft.numeric_at(frame), ltft.numeric_at(frame)) else {
            continue;
        };
        if !s.is_finite() || !l.is_finite() {
            continue;
        }
        for (bin_idx, &(_, lo, hi)) in specs.iter().enumerate() {
            let above_lo = lo.is_none_or(|min_v| key >= min_v);
            let below_hi = hi.is_none_or(|max_v| key < max_v);
            if above_lo && below_hi {
                accum[bin_idx].0 += 1;
                accum[bin_idx].1 += f64::from(s);
                accum[bin_idx].2 += f64::from(l);
                break;
            }
        }
    }

    let mut out = Vec::new();
    for ((label, _, _), (count, sum_s, sum_l)) in specs.iter().zip(accum) {
        if count == 0 {
            continue;
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "sample count fits well within f64 mantissa"
        )]
        let denom = count as f64;
        let short_term = sum_s / denom;
        let long_term = sum_l / denom;
        out.push(TrimBin {
            label: (*label).into(),
            sample_count: count,
            mean_stft: short_term,
            mean_ltft: long_term,
            mean_total: short_term + long_term,
        });
    }
    out
}

fn compute_peak(
    frame_count: usize,
    target_ch: Option<&Channel>,
    lam_ch: Option<&Channel>,
    frp_ch: Option<&Channel>,
) -> Option<PeakReading> {
    let target = target_ch?;
    let mut best: Option<(f64, FrameIndex)> = None;

    for i in 0..frame_count {
        let frame = FrameIndex::new(i);
        if let Some(v) = target.numeric_at(frame)
            && v.is_finite()
        {
            let val = f64::from(v);
            if best.is_none_or(|(cur, _)| val > cur) {
                best = Some((val, frame));
            }
        }
    }

    let (value, frame) = best?;
    Some(PeakReading {
        value,
        frame,
        lambda_at_peak: lam_ch
            .and_then(|c| c.numeric_at(frame))
            .filter(|v| v.is_finite())
            .map(f64::from),
        frp_at_peak: frp_ch
            .and_then(|c| c.numeric_at(frame))
            .filter(|v| v.is_finite())
            .map(f64::from),
    })
}

fn compute_evap_split(
    frame_count: usize,
    cl_flags: &[bool],
    evap_ch: Option<&Channel>,
    stft_ch: Option<&Channel>,
    ltft_ch: Option<&Channel>,
) -> Option<EvapTrimSplit> {
    let (evap, stft, ltft) = (evap_ch?, stft_ch?, ltft_ch?);
    let mut off_n = 0usize;
    let mut off_sum = 0.0f64;
    let mut active_n = 0usize;
    let mut active_sum = 0.0f64;

    for (i, &is_cl) in cl_flags.iter().enumerate().take(frame_count) {
        if !is_cl {
            continue;
        }
        let frame = FrameIndex::new(i);
        let (Some(e), Some(s), Some(l)) = (
            evap.numeric_at(frame),
            stft.numeric_at(frame),
            ltft.numeric_at(frame),
        ) else {
            continue;
        };
        if !e.is_finite() || !s.is_finite() || !l.is_finite() {
            continue;
        }
        let total = f64::from(s) + f64::from(l);
        if e <= 1.0 {
            off_n += 1;
            off_sum += total;
        } else if e > 5.0 {
            active_n += 1;
            active_sum += total;
        }
    }

    if off_n == 0 && active_n == 0 {
        return None;
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "sample counts fit well within f64 mantissa"
    )]
    let off_mean = (off_n > 0).then(|| off_sum / off_n as f64);
    #[expect(
        clippy::cast_precision_loss,
        reason = "sample counts fit well within f64 mantissa"
    )]
    let active_mean = (active_n > 0).then(|| active_sum / active_n as f64);

    Some(EvapTrimSplit {
        purge_off_samples: off_n,
        purge_off_mean_total: off_mean,
        purge_active_samples: active_n,
        purge_active_mean_total: active_mean,
    })
}

/// Deterministic driving phase derived from `RPM`, `MAP`, `TPS`, and vehicle speed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DrivingPhase {
    /// Key-On Engine-Off at `RPM < 150`.
    KeyOn,
    /// Engine idling at `400..=1150 RPM` under low load or stationary.
    Idle,
    /// Steady cruising at `RPM > 1150` below acceleration and boost thresholds.
    Cruise,
    /// High-load naturally aspirated acceleration at `MAP >= 80% Baro` or high throttle with rising RPM.
    Acceleration,
    /// Positive forced-induction boost at `MAP >= Baro + 8 kPa`.
    Boost,
}

impl DrivingPhase {
    /// Compact uppercase tag for tight terminal `REGIONS` strips in the `TECH` register.
    #[must_use]
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::KeyOn => "KOEO",
            Self::Idle => "IDLE",
            Self::Cruise => "CRUISE",
            Self::Acceleration => "ACCEL",
            Self::Boost => "BOOST",
        }
    }

    /// Plain English label with zero abbreviations.
    #[must_use]
    pub const fn plain_label(self) -> &'static str {
        match self {
            Self::KeyOn => "Key-On",
            Self::Idle => "Idle",
            Self::Cruise => "Cruise",
            Self::Acceleration => "Accel",
            Self::Boost => "Boost",
        }
    }
}

/// One contiguous driving-phase region detected across a [`Session`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DrivingRegion {
    /// Classified driving phase for this span.
    pub phase: DrivingPhase,
    /// Inclusive zero-based start frame.
    pub start_frame: FrameIndex,
    /// Inclusive zero-based end frame.
    pub end_frame: FrameIndex,
    /// Start timestamp in milliseconds.
    pub start_ms: u32,
    /// End timestamp in milliseconds.
    pub end_ms: u32,
}

/// Classifies frames of `session` into contiguous [`DrivingRegion`] spans.
///
/// Assigns each frame to `KeyOn`, `Idle`, `Cruise`, `Acceleration`, or `Boost`
/// and merges adjacent frames with the same phase. Returns an empty `Vec` if
/// `session` has zero frames or lacks both `RPM` and `MAP`.
#[must_use]
pub fn classify_driving_phases(
    session: &Session,
    analysis: &SessionAnalysis,
) -> Vec<DrivingRegion> {
    let n = session.frame_count();
    if n == 0 {
        return Vec::new();
    }

    let rpm_ch = resolve_canonical_channel(session, CanonicalChannel::Rpm);
    let map_ch = resolve_canonical_channel(session, CanonicalChannel::Map);
    if rpm_ch.is_none() && map_ch.is_none() {
        return Vec::new();
    }
    let baro_ch = resolve_canonical_channel(session, CanonicalChannel::Baro);
    let tps_ch = find_channel_by_keywords(session, &["throttle", "tps"]);
    let vss_ch = find_channel_by_keywords(session, &["vehicle speed", "vss", "speed"]);

    let baro_kpa = analysis
        .koeo_map_baro
        .as_ref()
        .map(|k| k.reference_mean)
        .or_else(|| {
            baro_ch.and_then(|ch| {
                let vals: Vec<f64> = (0..n)
                    .filter_map(|i| ch.numeric_at(FrameIndex::new(i)).map(f64::from))
                    .filter(|v| v.is_finite() && *v > 50.0 && *v < 120.0)
                    .collect();
                if vals.is_empty() {
                    None
                } else {
                    Some(vals[vals.len() / 2])
                }
            })
        })
        .unwrap_or(101.3);

    let mut per_frame: Vec<DrivingPhase> = Vec::with_capacity(n);
    let mut prev_rpm: Option<f64> = None;

    for i in 0..n {
        let frame = FrameIndex::new(i);
        let rpm = rpm_ch
            .and_then(|c| c.numeric_at(frame))
            .map(f64::from)
            .filter(|v| v.is_finite());
        let map = map_ch
            .and_then(|c| c.numeric_at(frame))
            .map(f64::from)
            .filter(|v| v.is_finite());
        let tps = tps_ch
            .and_then(|c| c.numeric_at(frame))
            .map(f64::from)
            .filter(|v| v.is_finite());
        let vss = vss_ch
            .and_then(|c| c.numeric_at(frame))
            .map(f64::from)
            .filter(|v| v.is_finite());

        let phase = classify_single_frame(rpm, prev_rpm, map, tps, vss, baro_kpa);
        per_frame.push(phase);
        if rpm.is_some() {
            prev_rpm = rpm;
        }
    }

    // Absorb isolated 1-frame noise blips between identical neighbors.
    if n >= 3 {
        for i in 1..(n - 1) {
            if per_frame[i - 1] == per_frame[i + 1] && per_frame[i] != per_frame[i - 1] {
                per_frame[i] = per_frame[i - 1];
            }
        }
    }

    let mut regions = Vec::new();
    let mut start = 0usize;
    while start < n {
        let phase = per_frame[start];
        let mut end = start;
        while end + 1 < n && per_frame[end + 1] == phase {
            end += 1;
        }
        let start_frame = FrameIndex::new(start);
        let end_frame = FrameIndex::new(end);
        regions.push(DrivingRegion {
            phase,
            start_frame,
            end_frame,
            start_ms: session.timestamp_ms(start_frame).unwrap_or(0),
            end_ms: session.timestamp_ms(end_frame).unwrap_or(0),
        });
        start = end + 1;
    }

    regions
}

fn classify_single_frame(
    rpm: Option<f64>,
    prev_rpm: Option<f64>,
    map: Option<f64>,
    tps: Option<f64>,
    vss: Option<f64>,
    baro_kpa: f64,
) -> DrivingPhase {
    if rpm.is_some_and(|r| r < 150.0) {
        return DrivingPhase::KeyOn;
    }
    if map.is_some_and(|m| m >= baro_kpa + 8.0) {
        return DrivingPhase::Boost;
    }
    let rpm_rising = match (rpm, prev_rpm) {
        (Some(cur), Some(prev)) => (cur - prev) >= 250.0,
        _ => false,
    };
    let high_load = map.is_some_and(|m| m >= baro_kpa * 0.80)
        || tps.is_some_and(|t| t >= 35.0)
        || (rpm_rising && map.is_none_or(|m| m >= baro_kpa * 0.65));
    if high_load && rpm.is_none_or(|r| r >= 1_200.0) {
        return DrivingPhase::Acceleration;
    }
    let stationary_or_low_map =
        vss.is_some_and(|v| v <= 3.0) || map.is_some_and(|m| m <= 48.0) || map.is_none();
    if rpm.is_some_and(|r| (150.0..=1_150.0).contains(&r)) && stationary_or_low_map {
        return DrivingPhase::Idle;
    }
    DrivingPhase::Cruise
}

fn find_channel_by_keywords<'a>(session: &'a Session, keywords: &[&str]) -> Option<&'a Channel> {
    session.channels().iter().find(|ch| {
        ch.values().as_numeric().is_some() && {
            let id = ch.id().as_str().to_ascii_lowercase();
            let lbl = ch.label().to_ascii_lowercase();
            keywords.iter().any(|k| id.contains(k) || lbl.contains(k))
        }
    })
}
