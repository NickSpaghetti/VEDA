#![forbid(unsafe_code)]

//! Golden and unit integration tests for deterministic analysis and LTTB downsampling.

use std::fs;
use std::path::Path;

use veda_core::{
    CanonicalChannel, CategoricalColumn, Channel, ChannelId, DownsampledPoint, FrameIndex, Session,
    SessionMetadata, SourceFormat, Unit, VehicleProtocol, analyze_session, downsample_channel,
    downsample_lttb, is_closed_loop_frame, parse_tc, resolve_canonical_channel,
};

#[test]
fn golden_analysis_against_sanitized_lsx9_fixture() -> Result<(), Box<dyn std::error::Error>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
        .join("sample_lsx9.tc");
    let session = parse_tc(&fs::read(path)?)?;

    assert!(resolve_canonical_channel(&session, CanonicalChannel::Rpm).is_some());
    assert!(resolve_canonical_channel(&session, CanonicalChannel::Map).is_some());
    assert!(resolve_canonical_channel(&session, CanonicalChannel::FuelSystem).is_some());

    let analysis = analyze_session(&session);
    assert_eq!(analysis.frame_count, 5);
    assert_eq!(analysis.closed_loop_frames, 3);
    assert!(analysis.has_fuel_system_channel);
    assert!(!is_closed_loop_frame(&session, FrameIndex::new(0)));
    assert!(!is_closed_loop_frame(&session, FrameIndex::new(1)));
    assert!(is_closed_loop_frame(&session, FrameIndex::new(2)));

    let peak = analysis.boost_peak;
    assert!(peak.is_some());
    if let Some(p) = peak {
        assert_eq!(p.frame, FrameIndex::new(4));
        assert!((p.value - 175.0).abs() < 1e-3);
    }

    let ds = downsample_channel(&session, "Intake MAP", 3);
    assert_eq!(ds.len(), 3);
    assert_eq!(ds[0].frame, FrameIndex::new(1));
    assert_eq!(ds[2].frame, FrameIndex::new(4));
    Ok(())
}

fn add_num(
    session: &mut Session,
    name: &str,
    unit: Unit,
    values: &[f32],
) -> Result<(), Box<dyn std::error::Error>> {
    let opts = values.iter().map(|&v| v.is_finite().then_some(v)).collect();
    session.add_channel(Channel::numeric(ChannelId::new(name)?, name, unit, opts))?;
    Ok(())
}

fn build_multi_regime_session() -> Result<Session, Box<dyn std::error::Error>> {
    let meta = SessionMetadata::new(SourceFormat::Csv, VehicleProtocol::Obd2);
    let mut session = Session::new(meta, vec![0, 1_000, 2_000, 3_000, 4_000, 5_000]);

    add_num(
        &mut session,
        "Engine RPM",
        Unit::Rpm,
        &[0.0, 800.0, 800.0, 2_000.0, 4_000.0, 2_500.0],
    )?;
    add_num(
        &mut session,
        "Intake MAP",
        Unit::Kpa,
        &[96.0, 28.0, 28.0, 50.0, 180.0, 22.0],
    )?;
    add_num(&mut session, "Barometric Pressure", Unit::Kpa, &[96.0; 6])?;
    add_num(
        &mut session,
        "Intake Air Temperature",
        Unit::Celsius,
        &[21.0, 22.0, 23.0, 24.0, 30.0, 25.0],
    )?;
    add_num(
        &mut session,
        "Ambient Air Temperature",
        Unit::Celsius,
        &[20.0; 6],
    )?;
    add_num(
        &mut session,
        "Short Term Fuel Trim Bank 1",
        Unit::Percent,
        &[0.0, 1.0, 2.0, 0.0, -1.0, -99.0],
    )?;
    add_num(
        &mut session,
        "Long Term Fuel Trim Bank 1",
        Unit::Percent,
        &[25.0, 25.0, 25.0, 10.0, 0.0, -99.0],
    )?;
    add_num(
        &mut session,
        "Lambda",
        Unit::Lambda,
        &[f32::NAN, 1.00, 1.00, 1.00, 0.82, 2.00],
    )?;
    add_num(
        &mut session,
        "Fuel Rail Pressure",
        Unit::Kpa,
        &[1_800.0, 1_850.0, 1_850.0, 6_000.0, 18_000.0, 2_000.0],
    )?;
    add_num(
        &mut session,
        "Commanded Evaporative Purge",
        Unit::Percent,
        &[0.0, 0.0, 30.0, 0.0, 0.0, 0.0],
    )?;

    let mut fuel_sys = CategoricalColumn::with_capacity(6);
    for status in ["OL", "CL", "CL", "CL", "CL", "OL-Drive"] {
        fuel_sys.push(Some(status))?;
    }
    session.add_channel(Channel::categorical(
        ChannelId::new("Fuel System 1")?,
        "Fuel System 1",
        fuel_sys,
    ))?;

    Ok(session)
}

#[test]
fn deterministic_analysis_computes_koeo_cl_bins_peaks_and_evap_split()
-> Result<(), Box<dyn std::error::Error>> {
    let session = build_multi_regime_session()?;

    let analysis = analyze_session(&session);
    assert_eq!(analysis.closed_loop_frames, 4);

    let map_parity = analysis.koeo_map_baro;
    assert!(map_parity.is_some());
    if let Some(p) = map_parity {
        assert_eq!(p.sample_count, 1);
        assert!(p.abs_delta < 1e-6);
    }
    let iat_parity = analysis.koeo_iat_ambient;
    assert!(iat_parity.is_some());
    if let Some(p) = iat_parity {
        assert!((p.abs_delta - 1.0).abs() < 1e-6);
    }

    let idle_bin = analysis
        .trim_by_airflow
        .iter()
        .find(|b| b.label.as_ref() == "Idle (<30k)");
    assert!(idle_bin.is_some());
    if let Some(b) = idle_bin {
        assert_eq!(b.sample_count, 2);
        assert!((b.mean_total - 26.5).abs() < 1e-6);
    }

    let boost = analysis.boost_peak;
    assert!(boost.is_some());
    if let Some(p) = boost {
        assert_eq!(p.frame, FrameIndex::new(4));
        assert!((p.value - 180.0).abs() < 1e-6);
        assert!(p.lambda_at_peak.is_some_and(|l| (l - 0.82).abs() < 1e-4));
        assert!(p.frp_at_peak.is_some_and(|f| (f - 18_000.0).abs() < 1e-3));
    }

    let evap = analysis.evap_correlation;
    assert!(evap.is_some());
    if let Some(e) = evap {
        assert_eq!(e.purge_off_samples, 3);
        assert_eq!(e.purge_active_samples, 1);
        assert!(
            e.purge_active_mean_total
                .is_some_and(|v| (v - 27.0).abs() < 1e-6)
        );
    }

    Ok(())
}

#[test]
fn lttb_downsamples_fifty_thousand_points_preserving_endpoints_and_spike() {
    let mut points = Vec::with_capacity(50_000);
    for i in 0..50_000 {
        #[expect(
            clippy::cast_precision_loss,
            reason = "synthetic waveform fixture does not require exact f64 integer representation"
        )]
        let x = i as f64;
        let y = if i == 25_000 { 250.0 } else { 25.0 };
        points.push(DownsampledPoint {
            frame: FrameIndex::new(i),
            x,
            y,
        });
    }

    let reduced = downsample_lttb(&points, 1_500);
    assert_eq!(reduced.len(), 1_500);
    assert_eq!(reduced[0].frame, FrameIndex::new(0));
    assert_eq!(reduced[1_499].frame, FrameIndex::new(49_999));
    assert!(reduced.iter().any(|p| p.frame == FrameIndex::new(25_000)));
    assert!(reduced.windows(2).all(|w| w[0].x < w[1].x));

    assert_eq!(downsample_lttb(&points[..10], 0).len(), 0);
    assert_eq!(downsample_lttb(&points[..10], 2).len(), 2);
    assert_eq!(downsample_lttb(&points[..10], 20).len(), 10);
}

#[test]
fn driving_phase_classifier_detects_key_on_idle_cruise_accel_and_boost()
-> Result<(), Box<dyn std::error::Error>> {
    use veda_core::{DrivingPhase, classify_driving_phases};

    let timestamps: Vec<u32> = (0..10).map(|i| i * 1_000).collect();
    let mut session = Session::new(
        SessionMetadata::new(SourceFormat::Csv, VehicleProtocol::Obd2),
        timestamps,
    );
    session.add_channel(Channel::numeric(
        ChannelId::new("rpm")?,
        "Engine RPM",
        Unit::Rpm,
        vec![
            Some(0.0),
            Some(0.0),
            Some(750.0),
            Some(780.0),
            Some(2_100.0),
            Some(2_150.0),
            Some(3_000.0),
            Some(3_400.0),
            Some(4_200.0),
            Some(4_500.0),
        ],
    ))?;
    session.add_channel(Channel::numeric(
        ChannelId::new("map")?,
        "Intake MAP",
        Unit::Kpa,
        vec![
            Some(100.0),
            Some(100.0),
            Some(32.0),
            Some(33.0),
            Some(55.0),
            Some(56.0),
            Some(88.0),
            Some(92.0),
            Some(165.0),
            Some(172.0),
        ],
    ))?;
    session.add_channel(Channel::numeric(
        ChannelId::new("baro")?,
        "Barometric Pressure",
        Unit::Kpa,
        vec![Some(100.0); 10],
    ))?;

    let analysis = analyze_session(&session);
    let regions = classify_driving_phases(&session, &analysis);
    let phases: Vec<DrivingPhase> = regions.iter().map(|r| r.phase).collect();
    assert_eq!(
        phases,
        vec![
            DrivingPhase::KeyOn,
            DrivingPhase::Idle,
            DrivingPhase::Cruise,
            DrivingPhase::Acceleration,
            DrivingPhase::Boost,
        ]
    );
    assert_eq!(regions[0].start_frame, FrameIndex::new(0));
    assert_eq!(regions[0].end_frame, FrameIndex::new(1));
    assert_eq!(regions[4].start_frame, FrameIndex::new(8));
    assert_eq!(regions[4].end_frame, FrameIndex::new(9));
    Ok(())
}

#[test]
fn numeric_fuel_system_status_closed_loop_codes_populate_trim_bins_and_evap_split()
-> Result<(), Box<dyn std::error::Error>> {
    let csv = concat!(
        "Time (ms),Fuel System Status,Engine Speed (rpm),Intake Manifold Absolute Pressure (kPa),Short Term Fuel Trim Bank 1 (%),Long Term Fuel Trim Bank 1 (%),Commanded Evaporative Purge (%)\n",
        "0,1.000,750,35,0.0,0.0,0.0\n",
        "500,2.000,800,36,4.0,6.0,0.0\n",
        "1000,2.000,2200,55,2.0,6.0,25.0\n",
        "1500,4.000,2400,60,3.0,5.0,30.0\n",
        "2000,8.000,4000,140,0.0,0.0,0.0\n"
    );
    let session = veda_core::parse_csv(csv.as_bytes())?;
    let analysis = analyze_session(&session);

    assert!(analysis.has_fuel_system_channel);
    assert_eq!(analysis.closed_loop_frames, 3);
    assert_ne!(analysis.trim_by_map.len(), 0);
    assert_ne!(analysis.trim_by_rpm.len(), 0);
    assert_ne!(analysis.trim_by_airflow.len(), 0);
    assert!(analysis.evap_correlation.is_some());
    Ok(())
}
