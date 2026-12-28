//! CI-enforced contract test coupling all 7 `LivePreset`s in `veda-obd` to
//! `veda_core::analyze_session` and `evaluate_first_look_health_with_profile`.
//!
//! If a new diagnostic check is added to `veda-core` or a PID is removed from a
//! preset, this test fails `make test` immediately instead of surprising a user
//! after a drive.

use std::fmt::Write as _;

use veda_core::health::{HealthCheckId, HealthStatus, evaluate_first_look_health_with_profile};
use veda_core::{analyze_session, parse_csv};
use veda_obd::{
    CanBus, LivePreset, Mode01Pid, SupportedPidSet, TransportProfile, build_capture_plan,
};

fn synthetic_value(pid: Mode01Pid, frame_idx: usize) -> f64 {
    // 10 frames:
    // 0..=2: KOEO (engine off)
    // 3..=5: Warm Closed-Loop idle (EVAP purge 0%)
    // 6..=7: Warm Closed-Loop cruise (EVAP purge 28%)
    // 8..=9: Brisk WOT boost pull
    match pid {
        Mode01Pid::EngineRpm => match frame_idx {
            0..=2 => 0.0,
            3..=5 => 780.0,
            6..=7 => 2_200.0,
            _ => 4_800.0,
        },
        Mode01Pid::FuelSystemStatus => match frame_idx {
            0..=2 => 1.0, // OL-NotReady at KOEO
            3..=7 => 2.0, // Closed Loop (SAE J1979)
            _ => 8.0,     // OL-Drive at WOT
        },
        Mode01Pid::IntakeMapKpa => match frame_idx {
            0..=2 => 101.0,
            3..=5 => 34.0,
            6..=7 => 58.0,
            _ => 185.0,
        },
        Mode01Pid::BarometricPressureKpa => 101.0,
        Mode01Pid::StftBank1Pct | Mode01Pid::StftBank2Pct => match frame_idx {
            3..=5 => 1.5,
            6..=7 => -1.0,
            _ => 0.0,
        },
        Mode01Pid::LtftBank1Pct | Mode01Pid::LtftBank2Pct => 2.0,
        Mode01Pid::CoolantTempC => match frame_idx {
            0..=2 => 82.0,
            _ => 90.0,
        },
        Mode01Pid::IntakeAirTempC => 24.0,
        Mode01Pid::AmbientAirTempC => 22.0,
        Mode01Pid::EngineOilTempC => 94.0,
        Mode01Pid::ControlModuleVoltageV => match frame_idx {
            0..=2 => 12.5,
            _ => 14.2,
        },
        Mode01Pid::WidebandO2B1S1LambdaCurrent
        | Mode01Pid::WidebandO2B1S1LambdaVoltage
        | Mode01Pid::WidebandO2B2S1LambdaCurrent
        | Mode01Pid::WidebandO2B2S1LambdaVoltage
        | Mode01Pid::CommandedLambda => match frame_idx {
            0..=7 => 1.0,
            _ => 0.84,
        },
        Mode01Pid::O2SensorB1S1VoltageV
        | Mode01Pid::O2SensorB1S2VoltageV
        | Mode01Pid::O2SensorB2S1VoltageV
        | Mode01Pid::O2SensorB2S2VoltageV => 0.45,
        Mode01Pid::FuelRailGaugePressureKpa
        | Mode01Pid::FuelRailAbsPressureKpa
        | Mode01Pid::FuelRailRelPressureKpa
        | Mode01Pid::FuelPressureKpa => match frame_idx {
            0..=2 => 3_500.0,
            3..=7 => 6_500.0,
            _ => 14_500.0,
        },
        Mode01Pid::EvapPurgePct => match frame_idx {
            6..=7 => 28.0,
            _ => 0.0,
        },
        Mode01Pid::EvapVaporPressurePa => -120.0,
        Mode01Pid::FuelLevelPct => 62.0,
        Mode01Pid::VehicleSpeedKmh => match frame_idx {
            0..=5 => 0.0,
            6..=7 => 65.0,
            _ => 95.0,
        },
        Mode01Pid::TimingAdvanceDeg => 14.0,
        Mode01Pid::ThrottlePositionPct => match frame_idx {
            0..=5 => 12.0,
            6..=7 => 28.0,
            _ => 92.0,
        },
        Mode01Pid::CalculatedLoadPct | Mode01Pid::AbsoluteLoadPct => match frame_idx {
            0..=2 => 0.0,
            3..=5 => 22.0,
            6..=7 => 45.0,
            _ => 95.0,
        },
        Mode01Pid::MafGramsPerSec => match frame_idx {
            0..=2 => 0.0,
            3..=5 => 4.2,
            6..=7 => 24.0,
            _ => 165.0,
        },
        _ => 0.0,
    }
}

fn build_synthetic_csv_for_pids(pids: &[Mode01Pid]) -> String {
    let mut csv = String::from("Time (ms)");
    for pid in pids {
        if pid.unit().is_empty() {
            let _ = write!(csv, ",{}", pid.canonical_name());
        } else {
            let _ = write!(csv, ",{} ({})", pid.canonical_name(), pid.unit());
        }
    }
    csv.push('\n');

    for frame_idx in 0..10 {
        let _ = write!(csv, "{}", frame_idx * 1_000);
        for &pid in pids {
            let _ = write!(csv, ",{:.3}", synthetic_value(pid, frame_idx));
        }
        csv.push('\n');
    }
    csv
}

fn health_status(
    checks: &[veda_core::health::HealthCheckResult],
    id: HealthCheckId,
) -> HealthStatus {
    checks
        .iter()
        .find(|c| c.id == id)
        .map_or(HealthStatus::NotRecorded, |c| c.status)
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "contract assertions across all 7 guided diagnostic presets"
)]
fn all_seven_guided_presets_satisfy_veda_core_analyzer_and_health_checks()
-> Result<(), Box<dyn std::error::Error>> {
    // Full supported-PID mask across all 4 banks so role deduplication runs cleanly.
    let all_supported = SupportedPidSet::from_banks([u32::MAX; 4]);

    for &preset in LivePreset::guided_presets() {
        let plan = build_capture_plan(
            preset,
            TransportProfile::StnAscii,
            Some(CanBus::HsCan500k),
            Some(&all_supported),
            None,
        );
        let csv = build_synthetic_csv_for_pids(&plan.mode01_pids);
        let session = parse_csv(csv.as_bytes())?;
        let analysis = analyze_session(&session);
        let checks = evaluate_first_look_health_with_profile(&session, &analysis, None);

        match preset {
            LivePreset::Baseline => {
                assert!(
                    analysis.koeo_map_baro.is_some(),
                    "Baseline missing koeo_map_baro"
                );
                assert!(
                    analysis.koeo_iat_ambient.is_some(),
                    "Baseline missing koeo_iat_ambient"
                );
                assert!(
                    analysis.closed_loop_frames >= 3,
                    "Baseline missing closed_loop_frames"
                );
                assert_ne!(
                    analysis.trim_by_airflow.len(),
                    0,
                    "Baseline missing trim_by_airflow"
                );
                assert_ne!(
                    health_status(&checks, HealthCheckId::FuelBalance),
                    HealthStatus::NotRecorded
                );
                assert_ne!(
                    health_status(&checks, HealthCheckId::KoeoParity),
                    HealthStatus::NotRecorded
                );
                assert_ne!(
                    health_status(&checks, HealthCheckId::Cooling),
                    HealthStatus::NotRecorded
                );
                assert_ne!(
                    health_status(&checks, HealthCheckId::ChargingVoltage),
                    HealthStatus::NotRecorded
                );
                assert_ne!(
                    health_status(&checks, HealthCheckId::LambdaControl),
                    HealthStatus::NotRecorded
                );
            }
            LivePreset::FuelTrim => {
                assert!(
                    analysis.koeo_map_baro.is_some(),
                    "FuelTrim missing koeo_map_baro"
                );
                assert!(
                    analysis.closed_loop_frames >= 3,
                    "FuelTrim missing closed_loop_frames"
                );
                assert_ne!(
                    analysis.trim_by_map.len(),
                    0,
                    "FuelTrim missing trim_by_map"
                );
                assert_ne!(
                    analysis.trim_by_rpm.len(),
                    0,
                    "FuelTrim missing trim_by_rpm"
                );
                assert_ne!(
                    analysis.trim_by_airflow.len(),
                    0,
                    "FuelTrim missing trim_by_airflow"
                );
                assert!(
                    analysis.evap_correlation.is_some(),
                    "FuelTrim missing evap_correlation"
                );
                assert_ne!(
                    health_status(&checks, HealthCheckId::FuelBalance),
                    HealthStatus::NotRecorded
                );
                assert_ne!(
                    health_status(&checks, HealthCheckId::LambdaControl),
                    HealthStatus::NotRecorded
                );
            }
            LivePreset::Misfire => {
                assert!(
                    analysis.closed_loop_frames >= 3,
                    "Misfire missing closed_loop_frames"
                );
                assert_ne!(analysis.trim_by_rpm.len(), 0, "Misfire missing trim_by_rpm");
                assert_ne!(
                    health_status(&checks, HealthCheckId::FuelBalance),
                    HealthStatus::NotRecorded
                );
                assert_ne!(
                    health_status(&checks, HealthCheckId::Cooling),
                    HealthStatus::NotRecorded
                );
            }
            LivePreset::BoostFuel => {
                assert!(
                    analysis.koeo_map_baro.is_some(),
                    "BoostFuel missing koeo_map_baro"
                );
                let Some(boost) = analysis.boost_peak.as_ref() else {
                    return Err("BoostFuel missing boost_peak".into());
                };
                assert!(
                    boost.lambda_at_peak.is_some(),
                    "BoostFuel missing lambda_at_peak"
                );
                assert!(boost.frp_at_peak.is_some(), "BoostFuel missing frp_at_peak");
                assert!(analysis.frp_peak.is_some(), "BoostFuel missing frp_peak");
                assert_ne!(
                    health_status(&checks, HealthCheckId::FuelRailPressure),
                    HealthStatus::NotRecorded
                );
                assert_ne!(
                    health_status(&checks, HealthCheckId::LambdaControl),
                    HealthStatus::NotRecorded
                );
            }
            LivePreset::Evap => {
                assert!(
                    analysis.closed_loop_frames >= 3,
                    "Evap missing closed_loop_frames"
                );
                assert!(
                    analysis.evap_correlation.is_some(),
                    "Evap missing evap_correlation"
                );
                assert_ne!(
                    health_status(&checks, HealthCheckId::FuelBalance),
                    HealthStatus::NotRecorded
                );
            }
            LivePreset::Cooling => {
                assert!(
                    analysis.koeo_iat_ambient.is_some(),
                    "Cooling missing koeo_iat_ambient"
                );
                assert_ne!(
                    health_status(&checks, HealthCheckId::Cooling),
                    HealthStatus::NotRecorded
                );
                assert_ne!(
                    health_status(&checks, HealthCheckId::ChargingVoltage),
                    HealthStatus::NotRecorded
                );
            }
            LivePreset::Charging => {
                assert_ne!(
                    health_status(&checks, HealthCheckId::ChargingVoltage),
                    HealthStatus::NotRecorded
                );
                assert_ne!(
                    health_status(&checks, HealthCheckId::Cooling),
                    HealthStatus::NotRecorded
                );
            }
            _ => unreachable!(),
        }
    }
    Ok(())
}

#[test]
fn smart_o2_deduplication_and_pre_drive_capability_notices_work() {
    let all_supported = SupportedPidSet::from_banks([u32::MAX; 4]);
    let plan = build_capture_plan(
        LivePreset::BoostFuel,
        TransportProfile::KingProRawCan,
        Some(CanBus::HsCan500k),
        Some(&all_supported),
        None,
    );
    // Wideband 0x34 wins; 0x24 and 0x14 are deduplicated away so poll slots aren't wasted.
    assert!(
        plan.mode01_pids
            .contains(&Mode01Pid::WidebandO2B1S1LambdaCurrent)
    );
    assert!(
        !plan
            .mode01_pids
            .contains(&Mode01Pid::WidebandO2B1S1LambdaVoltage)
    );
    assert!(!plan.mode01_pids.contains(&Mode01Pid::O2SensorB1S1VoltageV));
    // Gauge FRP 0x23 wins over fallback rail pressure PIDs.
    assert!(
        plan.mode01_pids
            .contains(&Mode01Pid::FuelRailGaugePressureKpa)
    );
    assert!(
        !plan
            .mode01_pids
            .contains(&Mode01Pid::FuelRailAbsPressureKpa)
    );
    assert!(!plan.mode01_pids.contains(&Mode01Pid::FuelPressureKpa));
    assert!(plan.mode01_pids.len() <= plan.budget.max_channels);

    // Older ECU lacking Ambient Air Temp (0x46) gets an upfront pre-drive capability notice.
    let no_ambient = SupportedPidSet::from_banks([u32::MAX, u32::MAX, 0, 0]);
    let cooling_plan = build_capture_plan(
        LivePreset::Cooling,
        TransportProfile::KingProRawCan,
        Some(CanBus::HsCan500k),
        Some(&no_ambient),
        None,
    );
    assert!(
        cooling_plan
            .notes
            .iter()
            .any(|n| n.contains("KOEO thermal parity")),
        "expected upfront pre-drive notice when Ambient Temp (0x46) is unsupported: {:?}",
        cooling_plan.notes
    );
}

#[test]
fn new_j1979_mode01_pid_decoders_match_standard_formulas() -> Result<(), Box<dyn std::error::Error>>
{
    // 0x01: MIL on (0x80) + 3 stored DTCs -> 3.0
    assert!((Mode01Pid::MonitorStatusDtcCount.decode(&[0x83, 0, 0, 0])? - 3.0).abs() < 1e-6);
    // 0x14: Narrowband O2 B1S1 = 90 / 200 = 0.45 V
    assert!((Mode01Pid::O2SensorB1S1VoltageV.decode(&[90, 128])? - 0.45).abs() < 1e-6);
    // 0x24 / 0x34 / 0x44: Stoichiometric lambda = 32768 * 2 / 65536 = 1.0
    assert!(
        (Mode01Pid::WidebandO2B1S1LambdaVoltage.decode(&[0x80, 0x00, 0, 0])? - 1.0).abs() < 1e-6
    );
    assert!(
        (Mode01Pid::WidebandO2B1S1LambdaCurrent.decode(&[0x80, 0x00, 0, 0])? - 1.0).abs() < 1e-6
    );
    assert!((Mode01Pid::CommandedLambda.decode(&[0x80, 0x00])? - 1.0).abs() < 1e-6);
    // 0x3C: Catalyst Temp = 6400 / 10 - 40 = 600.0 C
    assert!((Mode01Pid::CatalystTempB1S1C.decode(&[0x19, 0x00])? - 600.0).abs() < 1e-6);
    // 0x43: Absolute Load = 255 * 100 / 255 = 100.0 %
    assert!((Mode01Pid::AbsoluteLoadPct.decode(&[0x00, 0xFF])? - 100.0).abs() < 1e-6);
    // 0x52: Ethanol % = 128 * 100 / 255 = 50.196 %
    assert!((Mode01Pid::EthanolFuelPct.decode(&[128])? - 50.196).abs() < 0.01);
    // 0x5C: Engine Oil Temp = 135 - 40 = 95.0 C
    assert!((Mode01Pid::EngineOilTempC.decode(&[135])? - 95.0).abs() < 1e-6);
    // 0x31 / 0x21: Distance = 0x0100 = 256 km
    assert!((Mode01Pid::DistanceSinceClearKm.decode(&[0x01, 0x00])? - 256.0).abs() < 1e-6);
    assert!((Mode01Pid::DistanceWithMilKm.decode(&[0x00, 0x10])? - 16.0).abs() < 1e-6);
    // Round-trip from_byte <-> pid_byte for all new PIDs
    for pid in Mode01Pid::all_standard() {
        assert_eq!(Mode01Pid::from_byte(pid.pid_byte()), Some(*pid));
    }
    // Verify Mode01Pid::all_standard() and LivePreset::Full stay 100% in sync with from_byte().
    let from_bytes: Vec<Mode01Pid> = (0x01_u8..=0xFF).filter_map(Mode01Pid::from_byte).collect();
    assert_eq!(Mode01Pid::all_standard(), from_bytes.as_slice());
    assert_eq!(LivePreset::Full.pids(), Mode01Pid::all_standard());
    Ok(())
}
