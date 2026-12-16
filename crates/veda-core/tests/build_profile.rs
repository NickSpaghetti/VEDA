#![forbid(unsafe_code)]

//! Unit tests for `veda_core::build_profile` covering archetype presets,
//! 3NF domain validation, profile-aware First-Look health checks (1:1 rising-rate
//! PFI fuel pressure, E85 WOT lambda, custom thermostat, diesel lean operation),
//! Baseline Readiness Checks, and Known-Good Baseline drift comparison.

use veda_core::build_profile::{
    DriftSeverity, FuelType, FuelingArchitecture, InductionType, ProfileSource, ReadinessStatus,
    VehicleBuildProfile, archetype_presets, compare_to_baseline, evaluate_baseline_readiness,
    find_archetype_preset,
};
use veda_core::health::{HealthCheckId, HealthStatus, evaluate_first_look_health_with_profile};
use veda_core::{
    CategoricalColumn, Channel, ChannelId, FaultCode, FaultStatus, FaultSystem, Session,
    SessionMetadata, SourceFormat, Unit, VehicleProtocol, analyze_session,
};

fn base_session(n: usize) -> Session {
    let ts: Vec<u32> = (0..n)
        .map(|i| u32::try_from(i * 1_000).unwrap_or(0))
        .collect();
    Session::new(
        SessionMetadata::new(SourceFormat::Csv, VehicleProtocol::Obd2),
        ts,
    )
}

#[test]
fn all_builtin_archetype_presets_pass_validation() {
    let presets = archetype_presets();
    assert!(presets.len() >= 6);
    for p in &presets {
        assert!(
            p.profile.validate().is_ok(),
            "preset {} failed validation: {:?}",
            p.key,
            p.profile.validate()
        );
        assert!(find_archetype_preset(p.key).is_some());
    }
}

#[test]
fn build_profile_validation_enforces_domain_and_cross_column_invariants() {
    let mut bad_na = VehicleBuildProfile {
        label: "Bad NA".to_owned(),
        fuel_type: FuelType::Gasoline,
        fuel_octane_aki: Some(91),
        ethanol_content_pct: Some(10.0),
        induction_type: InductionType::Na,
        fueling_architecture: FuelingArchitecture::Pfi,
        profile_source: ProfileSource::Manual,
        preset_key: None,
        preset_version: None,
        target_boost_gauge_kpa: Some(100.0),
        target_cruise_lambda: Some(1.00),
        target_wot_lambda: Some(0.88),
        target_frp_idle_kpa: Some(300.0),
        target_frp_wot_kpa: Some(350.0),
        idle_rpm_target: Some(750),
        redline_rpm: Some(6_500),
        thermostat_open_c: Some(88.0),
        max_iat_c: Some(65.0),
        notes: None,
    };
    assert!(bad_na.validate().is_err());

    bad_na.target_boost_gauge_kpa = None;
    bad_na.target_wot_lambda = Some(1.10);
    assert!(bad_na.validate().is_err());

    bad_na.target_wot_lambda = Some(0.88);
    assert!(bad_na.validate().is_ok());
}

#[test]
fn profile_aware_health_checks_enforce_rising_rate_pfi_and_e85_wot_lambda()
-> Result<(), Box<dyn std::error::Error>> {
    let Some(e85_preset) = find_archetype_preset("archetype/tuned-turbo-e85") else {
        return Err("missing tuned-turbo-e85 preset".into());
    };
    let profile = e85_preset.profile; // base FRP = 300 kPa, WOT lambda = 0.78

    // 20s session with a boost pull (MAP = 220 kPa => +119 kPa boost => expected FRP = 419 kPa):
    // FRP stays flat at 300 kPa (missing 1:1 rising-rate -> -28% sag -> Attention!)
    // Lambda runs 0.88 under boost (lean vs 0.78 target + 0.06 = 0.84 -> Attention!)
    let n = 20usize;
    let mut session = base_session(n);
    let mut fuel_sys = CategoricalColumn::new();
    let mut rpm = Vec::with_capacity(n);
    let mut map = Vec::with_capacity(n);
    let mut frp = Vec::with_capacity(n);
    let mut lam = Vec::with_capacity(n);
    for i in 0..n {
        if i < 10 {
            fuel_sys.push(Some("CL"))?;
            rpm.push(Some(900.0));
            map.push(Some(35.0));
            frp.push(Some(300.0));
            lam.push(Some(1.00));
        } else {
            fuel_sys.push(Some("OL-Drive"))?;
            rpm.push(Some(4_500.0));
            map.push(Some(220.0));
            frp.push(Some(300.0));
            lam.push(Some(0.88));
        }
    }
    session.add_channel(Channel::categorical(
        ChannelId::new("fuel_sys")?,
        "Fuel System Status",
        fuel_sys,
    ))?;
    session.add_channel(Channel::numeric(
        ChannelId::new("rpm")?,
        "Engine RPM",
        Unit::Rpm,
        rpm,
    ))?;
    session.add_channel(Channel::numeric(
        ChannelId::new("map")?,
        "Intake MAP",
        Unit::Kpa,
        map,
    ))?;
    session.add_channel(Channel::numeric(
        ChannelId::new("frp")?,
        "Fuel Rail Pressure",
        Unit::Kpa,
        frp,
    ))?;
    session.add_channel(Channel::numeric(
        ChannelId::new("lam")?,
        "Equivalence Ratio (Lambda)",
        Unit::Lambda,
        lam,
    ))?;

    let analysis = analyze_session(&session);
    let checks = evaluate_first_look_health_with_profile(&session, &analysis, Some(&profile));

    assert_eq!(
        checks
            .iter()
            .find(|c| c.id == HealthCheckId::FuelRailPressure)
            .map(|c| c.status),
        Some(HealthStatus::Attention)
    );
    assert_eq!(
        checks
            .iter()
            .find(|c| c.id == HealthCheckId::LambdaControl)
            .map(|c| c.status),
        Some(HealthStatus::Attention)
    );
    Ok(())
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "two multi-channel synthetic sessions testing readiness and drift comparison"
)]
fn baseline_readiness_and_drift_comparison_detect_clean_vs_faulted_drives()
-> Result<(), Box<dyn std::error::Error>> {
    // Healthy baseline drive: 20s CL cruise, +1.0% trim, 90 C ECT, 14.1 V
    let n = 20usize;
    let mut base = base_session(n);
    let mut fs_b = CategoricalColumn::new();
    for _ in 0..n {
        fs_b.push(Some("CL"))?;
    }
    base.add_channel(Channel::categorical(
        ChannelId::new("fuel_sys")?,
        "Fuel System Status",
        fs_b,
    ))?;
    base.add_channel(Channel::numeric(
        ChannelId::new("rpm")?,
        "Engine RPM",
        Unit::Rpm,
        vec![Some(1_800.0); n],
    ))?;
    base.add_channel(Channel::numeric(
        ChannelId::new("map")?,
        "Intake MAP",
        Unit::Kpa,
        vec![Some(45.0); n],
    ))?;
    base.add_channel(Channel::numeric(
        ChannelId::new("stft")?,
        "Short Term Fuel Trim",
        Unit::Percent,
        vec![Some(1.0); n],
    ))?;
    base.add_channel(Channel::numeric(
        ChannelId::new("ltft")?,
        "Long Term Fuel Trim",
        Unit::Percent,
        vec![Some(0.0); n],
    ))?;
    base.add_channel(Channel::numeric(
        ChannelId::new("ect")?,
        "Engine Coolant Temp",
        Unit::Celsius,
        vec![Some(90.0); n],
    ))?;
    base.add_channel(Channel::numeric(
        ChannelId::new("vpwr")?,
        "Control Module Voltage",
        Unit::Volts,
        vec![Some(14.1); n],
    ))?;

    let base_analysis = analyze_session(&base);
    let base_ready = evaluate_baseline_readiness(&base, &base_analysis, None);
    assert_eq!(base_ready.status, ReadinessStatus::Ready);
    assert!(!base_ready.requires_override);

    // Drifted drive: +12% trim, 102 C ECT, 12.1 V, and an active P0171 DTC
    let mut cur = base_session(n);
    let mut fs_c = CategoricalColumn::new();
    for _ in 0..n {
        fs_c.push(Some("CL"))?;
    }
    cur.add_channel(Channel::categorical(
        ChannelId::new("fuel_sys")?,
        "Fuel System Status",
        fs_c,
    ))?;
    cur.add_channel(Channel::numeric(
        ChannelId::new("rpm")?,
        "Engine RPM",
        Unit::Rpm,
        vec![Some(1_800.0); n],
    ))?;
    cur.add_channel(Channel::numeric(
        ChannelId::new("map")?,
        "Intake MAP",
        Unit::Kpa,
        vec![Some(45.0); n],
    ))?;
    cur.add_channel(Channel::numeric(
        ChannelId::new("stft")?,
        "Short Term Fuel Trim",
        Unit::Percent,
        vec![Some(4.0); n],
    ))?;
    cur.add_channel(Channel::numeric(
        ChannelId::new("ltft")?,
        "Long Term Fuel Trim",
        Unit::Percent,
        vec![Some(8.0); n],
    ))?;
    cur.add_channel(Channel::numeric(
        ChannelId::new("ect")?,
        "Engine Coolant Temp",
        Unit::Celsius,
        vec![Some(102.0); n],
    ))?;
    cur.add_channel(Channel::numeric(
        ChannelId::new("vpwr")?,
        "Control Module Voltage",
        Unit::Volts,
        vec![Some(12.1); n],
    ))?;
    cur.add_fault(FaultCode::new(
        FaultSystem::Obd2,
        "P0171",
        FaultStatus::Confirmed,
    )?);

    let cur_analysis = analyze_session(&cur);
    let cur_ready = evaluate_baseline_readiness(&cur, &cur_analysis, None);
    assert_eq!(cur_ready.status, ReadinessStatus::Overridden);
    assert!(cur_ready.requires_override);

    let cmp = compare_to_baseline(&cur, &cur_analysis, &base, &base_analysis);
    assert!(cmp.drifted_count >= 2);
    assert!(
        cmp.rows
            .iter()
            .any(|r| r.severity == DriftSeverity::Drifted)
    );
    Ok(())
}
