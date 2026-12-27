#![forbid(unsafe_code)]

//! Integration tests for `veda_core::health` First-Look health checks.
//!
//! Verifies all six checks and real-world false-positive guards including smart
//! alternators, short cold starts, healthy GDI decel versus mid-pull collapse,
//! DFCO lambda, hot-restart IAT heatsoak, high-altitude KOEO, and
//! missing-channel `NotRecorded` handling.

use veda_core::health::{HealthCheckId, HealthStatus, evaluate_first_look_health};
use veda_core::{
    CategoricalColumn, Channel, ChannelId, Session, SessionMetadata, SourceFormat, Unit,
    VehicleProtocol, analyze_session,
};

fn build_base_session(timestamps: Vec<u32>) -> Session {
    Session::new(
        SessionMetadata::new(SourceFormat::Csv, VehicleProtocol::Obd2),
        timestamps,
    )
}

fn find_check(
    checks: &[veda_core::health::HealthCheckResult],
    id: HealthCheckId,
) -> Option<&veda_core::health::HealthCheckResult> {
    checks.iter().find(|c| c.id == id)
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "multi-sensor synthetic fixture testing 6 false-positive guards"
)]
fn smart_alternator_float_short_cold_start_and_high_altitude_koeo_do_not_false_alarm()
-> Result<(), Box<dyn std::error::Error>> {
    let n = 30usize;
    let timestamps: Vec<u32> = (0..n)
        .map(|i| u32::try_from(i * 1_000).unwrap_or(0))
        .collect();
    let mut session = build_base_session(timestamps);

    let rpm: Vec<Option<f32>> = (0..n)
        .map(|i| Some(if i < 5 { 0.0 } else { 1_600.0 }))
        .collect();
    let map: Vec<Option<f32>> = (0..n)
        .map(|i| Some(if i < 5 { 84.0 } else { 42.0 }))
        .collect();
    let baro: Vec<Option<f32>> = vec![Some(83.0); n];
    let iat: Vec<Option<f32>> = vec![Some(38.0); n];
    let amb: Vec<Option<f32>> = vec![Some(20.0); n];
    let ect: Vec<Option<f32>> = (0..n)
        .map(|i| {
            #[expect(clippy::cast_precision_loss, reason = "small test index")]
            let c = 40.0 + (i as f32) * 0.75;
            Some(c)
        })
        .collect();
    let volt: Vec<Option<f32>> = (0..n)
        .map(|i| {
            if i < 5 {
                Some(12.4)
            } else if i == 5 {
                Some(10.2)
            } else if i < 20 {
                Some(12.7)
            } else {
                Some(14.3)
            }
        })
        .collect();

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
        ChannelId::new("baro")?,
        "Barometric Pressure",
        Unit::Kpa,
        baro,
    ))?;
    session.add_channel(Channel::numeric(
        ChannelId::new("iat")?,
        "Intake Air Temp",
        Unit::Celsius,
        iat,
    ))?;
    session.add_channel(Channel::numeric(
        ChannelId::new("amb")?,
        "Ambient Air Temp",
        Unit::Celsius,
        amb,
    ))?;
    session.add_channel(Channel::numeric(
        ChannelId::new("ect")?,
        "Engine Coolant Temp",
        Unit::Celsius,
        ect,
    ))?;
    session.add_channel(Channel::numeric(
        ChannelId::new("vpwr")?,
        "Control Module Voltage",
        Unit::Volts,
        volt,
    ))?;

    let analysis = analyze_session(&session);
    let checks = evaluate_first_look_health(&session, &analysis);
    assert_eq!(checks.len(), 6);

    let koeo_chk = find_check(&checks, HealthCheckId::KoeoParity);
    assert_eq!(koeo_chk.map(|c| c.status), Some(HealthStatus::Watch));
    assert!(
        koeo_chk.is_some_and(|c| c.title_technical.contains("IAT")),
        "expected IAT heatsoak copy when MAP is healthy"
    );
    assert_eq!(
        find_check(&checks, HealthCheckId::ChargingVoltage).map(|c| c.status),
        Some(HealthStatus::Normal)
    );
    assert_eq!(
        find_check(&checks, HealthCheckId::Cooling).map(|c| c.status),
        Some(HealthStatus::InsufficientData)
    );
    assert_eq!(
        find_check(&checks, HealthCheckId::FuelBalance).map(|c| c.status),
        Some(HealthStatus::NotRecorded)
    );
    assert_eq!(
        find_check(&checks, HealthCheckId::LambdaControl).map(|c| c.status),
        Some(HealthStatus::NotRecorded)
    );
    assert_eq!(
        find_check(&checks, HealthCheckId::FuelRailPressure).map(|c| c.status),
        Some(HealthStatus::NotRecorded)
    );
    Ok(())
}

#[test]
fn healthy_gdi_decel_is_normal_while_mid_pull_collapse_and_lean_boost_flag_attention()
-> Result<(), Box<dyn std::error::Error>> {
    let n = 25usize;
    let timestamps: Vec<u32> = (0..n)
        .map(|i| u32::try_from(i * 1_000).unwrap_or(0))
        .collect();
    let mut session = build_base_session(timestamps);

    let mut fuel_sys = CategoricalColumn::new();
    let mut rpm = Vec::with_capacity(n);
    let mut map = Vec::with_capacity(n);
    let mut frp = Vec::with_capacity(n);
    let mut lam = Vec::with_capacity(n);

    for i in 0..n {
        if i < 10 {
            fuel_sys.push(Some("CL"))?;
            rpm.push(Some(1_500.0));
            map.push(Some(45.0));
            frp.push(Some(4_500.0));
            lam.push(Some(1.00));
        } else if i < 18 {
            fuel_sys.push(Some("OL-Drive"))?;
            #[expect(clippy::cast_precision_loss, reason = "small test index")]
            let r = 2_800.0 + ((i - 10) as f32) * 350.0;
            rpm.push(Some(r));
            map.push(Some(170.0));
            frp.push(Some(if i <= 12 { 18_000.0 } else { 12_000.0 }));
            lam.push(Some(1.02));
        } else {
            fuel_sys.push(Some("DFCO"))?;
            rpm.push(Some(1_800.0));
            map.push(Some(22.0));
            frp.push(Some(4_200.0));
            lam.push(Some(2.00));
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
    let checks = evaluate_first_look_health(&session, &analysis);

    assert_eq!(
        find_check(&checks, HealthCheckId::LambdaControl).map(|c| c.status),
        Some(HealthStatus::Attention)
    );
    assert_eq!(
        find_check(&checks, HealthCheckId::FuelRailPressure).map(|c| c.status),
        Some(HealthStatus::Attention)
    );
    Ok(())
}

#[test]
fn healthy_gdi_decel_and_euro6_light_boost_stoich_return_normal()
-> Result<(), Box<dyn std::error::Error>> {
    let n = 30usize;
    let timestamps: Vec<u32> = (0..n)
        .map(|i| u32::try_from(i * 1_000).unwrap_or(0))
        .collect();
    let mut session = build_base_session(timestamps);

    let mut fuel_sys = CategoricalColumn::new();
    let mut rpm = Vec::with_capacity(n);
    let mut map = Vec::with_capacity(n);
    let mut frp = Vec::with_capacity(n);
    let mut lam = Vec::with_capacity(n);

    for i in 0..n {
        if i < 16 {
            fuel_sys.push(Some("CL"))?;
            rpm.push(Some(1_800.0));
            map.push(Some(50.0));
            frp.push(Some(4_500.0));
            lam.push(Some(1.00));
        } else if i < 23 {
            fuel_sys.push(Some("CL"))?;
            rpm.push(Some(2_600.0));
            map.push(Some(118.0));
            frp.push(Some(16_000.0));
            lam.push(Some(1.00));
        } else {
            fuel_sys.push(Some("DFCO"))?;
            rpm.push(Some(1_700.0));
            map.push(Some(24.0));
            frp.push(Some(4_200.0));
            lam.push(Some(2.00));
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
    let checks = evaluate_first_look_health(&session, &analysis);
    assert_eq!(
        find_check(&checks, HealthCheckId::LambdaControl).map(|c| c.status),
        Some(HealthStatus::Normal)
    );
    assert_eq!(
        find_check(&checks, HealthCheckId::FuelRailPressure).map(|c| c.status),
        Some(HealthStatus::Normal)
    );
    Ok(())
}

#[test]
fn rich_at_idle_and_intermittent_overheat_are_classified_accurately()
-> Result<(), Box<dyn std::error::Error>> {
    let n = 25usize;
    let timestamps: Vec<u32> = (0..n)
        .map(|i| u32::try_from(i * 1_000).unwrap_or(0))
        .collect();
    let mut session = build_base_session(timestamps);

    let mut fuel_sys = CategoricalColumn::new();
    let mut rpm = Vec::with_capacity(n);
    let mut map = Vec::with_capacity(n);
    let mut stft = Vec::with_capacity(n);
    let mut ltft = Vec::with_capacity(n);
    let mut ect = Vec::with_capacity(n);

    for i in 0..n {
        fuel_sys.push(Some("CL"))?;
        if i < 15 {
            rpm.push(Some(750.0));
            map.push(Some(30.0));
            stft.push(Some(-8.0));
            ltft.push(Some(-10.0));
        } else {
            rpm.push(Some(2_400.0));
            map.push(Some(50.0));
            stft.push(Some(-2.0));
            ltft.push(Some(-8.0));
        }
        ect.push(Some(if i == 10 { 113.0 } else { 109.0 }));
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
        ChannelId::new("stft")?,
        "Short Term Fuel Trim",
        Unit::Percent,
        stft,
    ))?;
    session.add_channel(Channel::numeric(
        ChannelId::new("ltft")?,
        "Long Term Fuel Trim",
        Unit::Percent,
        ltft,
    ))?;
    session.add_channel(Channel::numeric(
        ChannelId::new("ect")?,
        "Engine Coolant Temp",
        Unit::Celsius,
        ect,
    ))?;

    let analysis = analyze_session(&session);
    let checks = evaluate_first_look_health(&session, &analysis);

    let fuel = find_check(&checks, HealthCheckId::FuelBalance);
    assert_eq!(fuel.map(|c| c.status), Some(HealthStatus::Attention));
    assert!(
        fuel.is_some_and(|c| c.title_technical.contains("rich")),
        "rich-at-idle must not be misclassified as load-rising lean"
    );
    assert_eq!(
        find_check(&checks, HealthCheckId::Cooling).map(|c| c.status),
        Some(HealthStatus::Watch)
    );
    Ok(())
}

#[test]
fn boost_tracking_detects_real_mechanical_overboost_with_sensor_parity()
-> Result<(), Box<dyn std::error::Error>> {
    let mut session = build_base_session(vec![0, 1000, 2000, 3000, 4000, 5000]);
    session.add_channel(Channel::numeric(
        ChannelId::new("rpm")?,
        "Engine Revolutions Per Minute(rpm)",
        Unit::parse("rpm"),
        vec![
            Some(850.0),
            Some(860.0),
            Some(2176.0),
            Some(2920.0),
            Some(2400.0),
            Some(900.0),
        ],
    ))?;
    session.add_channel(Channel::numeric(
        ChannelId::new("baro")?,
        "Barometric Pressure1(kPa)/(psi)",
        Unit::parse("kPa"),
        vec![Some(97.0); 6],
    ))?;
    session.add_channel(Channel::numeric(
        ChannelId::new("boost_des")?,
        "Desired Boost Pressure(kPa)/(psi)",
        Unit::parse("kPa"),
        vec![
            Some(98.0),
            Some(98.0),
            Some(167.3),
            Some(172.0),
            Some(136.0),
            Some(98.0),
        ],
    ))?;
    session.add_channel(Channel::numeric(
        ChannelId::new("boost_act")?,
        "Measured Boost At Throttle Inlet Pressure Sensor(kPa)/(psi)",
        Unit::parse("kPa"),
        vec![
            Some(97.8),
            Some(97.9),
            Some(221.7),
            Some(213.7),
            Some(135.0),
            Some(97.6),
        ],
    ))?;
    session.add_channel(Channel::numeric(
        ChannelId::new("thr_cmd")?,
        "Commanded Throttle Actuator Control(%)",
        Unit::parse("%"),
        vec![
            Some(3.0),
            Some(3.0),
            Some(58.4),
            Some(22.8),
            Some(20.0),
            Some(3.0),
        ],
    ))?;

    let analysis = analyze_session(&session);
    let bt = analysis
        .boost_tracking
        .as_ref()
        .ok_or("expected boost_tracking summary")?;
    assert!((bt.max_overshoot_kpa - 54.4).abs() < 0.1);
    assert_eq!(bt.max_overshoot_frame, 2);
    assert!(bt.throttle_cut_during_overshoot);
    assert!(bt.idle_sensor_baro_delta_kpa.is_some_and(|d| d < 1.5));

    let checks = evaluate_first_look_health(&session, &analysis);
    let boost = find_check(&checks, HealthCheckId::BoostTracking)
        .ok_or("expected BoostTracking health check")?;
    assert_eq!(boost.status, HealthStatus::Attention);
    assert!(
        boost
            .detail_plain
            .contains("confirming real physical overboost")
    );
    assert!(boost.detail_plain.contains("closed the throttle"));
    Ok(())
}
