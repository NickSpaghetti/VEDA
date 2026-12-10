#![forbid(unsafe_code)]

//! Public-API integration tests for the protocol-agnostic `Session` domain model.

use veda_core::{
    CategoricalColumn, Channel, ChannelId, FaultCode, FaultStatus, FaultSystem, FrameIndex,
    FrameRange, ModelError, PointMeasurement, Session, SessionMetadata, SourceFormat, Unit,
    VehicleProtocol,
};

#[test]
fn frame_index_and_range_invariants() -> Result<(), ModelError> {
    let f0 = FrameIndex::new(0);
    let f12 = FrameIndex::new(12);
    let f25 = FrameIndex::new(25);

    assert_eq!(f12.to_string(), "F12");

    let range = FrameRange::new(f12, f25)?;
    assert_eq!(range.len(), 14);
    assert!(!range.is_empty());
    assert!(range.contains(f12));
    assert!(range.contains(f25));
    assert!(!range.contains(f0));
    assert_eq!(range.to_string(), "F12-25");

    let single = FrameRange::new(f12, f12)?;
    assert_eq!(single.len(), 1);
    assert_eq!(single.to_string(), "F12");

    let invalid = FrameRange::new(f25, f12);
    assert_eq!(
        invalid,
        Err(ModelError::InvalidFrameRange { start: 25, end: 12 })
    );
    Ok(())
}

#[test]
fn channel_id_and_unit_validation() -> Result<(), ModelError> {
    let id = ChannelId::new("  intake_map  ")?;
    assert_eq!(id.as_str(), "intake_map");
    assert_eq!(id.to_string(), "intake_map");

    assert_eq!(ChannelId::new("   "), Err(ModelError::EmptyChannelId));
    assert!(matches!(
        ChannelId::new("map\nnewline"),
        Err(ModelError::InvalidChannelId { .. })
    ));

    assert_eq!(Unit::parse("kPa"), Unit::Kpa);
    assert_eq!(Unit::parse("RPM"), Unit::Rpm);
    assert_eq!(Unit::parse("%"), Unit::Percent);
    assert_eq!(Unit::parse("λ"), Unit::Lambda);
    assert_eq!(Unit::parse(""), Unit::Dimensionless);
    assert_eq!(Unit::parse("psi"), Unit::Custom("psi".into()));
    Ok(())
}

#[test]
fn fault_codes_support_obd2_obd1_and_oem() -> Result<(), ModelError> {
    let obd2 = FaultCode::new(FaultSystem::Obd2, "p0300", FaultStatus::Confirmed)?
        .with_description("Random or multiple cylinder misfire detected");
    assert_eq!(obd2.code(), "P0300");
    assert_eq!(obd2.system(), FaultSystem::Obd2);
    assert_eq!(obd2.status(), FaultStatus::Confirmed);
    assert_eq!(
        obd2.description(),
        Some("Random or multiple cylinder misfire detected")
    );

    let blink = FaultCode::new(FaultSystem::Obd1Blink, "12", FaultStatus::Historic)?;
    assert_eq!(blink.code(), "12");
    assert_eq!(blink.system(), FaultSystem::Obd1Blink);

    let oem = FaultCode::new(FaultSystem::Manufacturer, "OEM-42A", FaultStatus::Pending)?;
    assert_eq!(oem.code(), "OEM-42A");

    assert!(matches!(
        FaultCode::new(FaultSystem::Obd2, "X0300", FaultStatus::Confirmed),
        Err(ModelError::InvalidFaultCode { .. })
    ));
    assert!(matches!(
        FaultCode::new(FaultSystem::Obd2, "P03", FaultStatus::Confirmed),
        Err(ModelError::InvalidFaultCode { .. })
    ));
    assert!(matches!(
        FaultCode::new(FaultSystem::Obd1Blink, "12A", FaultStatus::Historic),
        Err(ModelError::InvalidFaultCode { .. })
    ));
    Ok(())
}

#[test]
fn session_enforces_columnar_invariants_and_interns_categories() -> Result<(), ModelError> {
    let mut meta = SessionMetadata::new(SourceFormat::Tc, VehicleProtocol::Obd2);
    meta.sanitized = true;
    meta.sample_rate_hz = Some(1.0);

    let mut session = Session::new(meta, vec![0, 1_000, 2_000, 3_000]);
    assert_eq!(session.frame_count(), 4);
    assert_eq!(session.timestamp_ms(FrameIndex::new(2)), Some(2_000));

    let map_id = ChannelId::new("map_kpa")?;
    let map_channel = Channel::numeric(
        map_id.clone(),
        "Intake MAP",
        Unit::Kpa,
        vec![None, Some(96.0), Some(28.5), Some(185.0)],
    );
    session.add_channel(map_channel)?;

    let mut loop_col = CategoricalColumn::with_capacity(4);
    loop_col.push(None)?;
    loop_col.push(Some("OL"))?;
    loop_col.push(Some("CL"))?;
    loop_col.push(Some("CL"))?;
    assert_eq!(loop_col.dictionary().len(), 2);

    let loop_id = ChannelId::new("fuel_loop")?;
    session.add_channel(Channel::categorical(
        loop_id.clone(),
        "Fuel System Status",
        loop_col,
    ))?;

    let stored_map = session.channel(&map_id);
    assert!(stored_map.is_some());
    if let Some(ch) = stored_map {
        assert_eq!(ch.numeric_at(FrameIndex::new(0)), None);
        assert_eq!(ch.numeric_at(FrameIndex::new(1)), Some(96.0));
        assert_eq!(ch.numeric_at(FrameIndex::new(3)), Some(185.0));
    }

    let stored_loop = session.channel_by_str("fuel_loop");
    assert!(stored_loop.is_some());
    if let Some(ch) = stored_loop {
        assert_eq!(ch.category_at(FrameIndex::new(0)), None);
        assert_eq!(ch.category_at(FrameIndex::new(1)), Some("OL"));
        assert_eq!(ch.category_at(FrameIndex::new(2)), Some("CL"));
        assert_eq!(ch.category_at(FrameIndex::new(3)), Some("CL"));
    }

    // Reject duplicate channel ID.
    let dup = Channel::numeric(map_id, "Duplicate", Unit::Kpa, vec![None; 4]);
    assert!(matches!(
        session.add_channel(dup),
        Err(ModelError::DuplicateChannel { .. })
    ));

    // Reject mismatched frame count.
    let bad_len = Channel::numeric(
        ChannelId::new("rpm")?,
        "Engine RPM",
        Unit::Rpm,
        vec![Some(800.0); 3],
    );
    assert_eq!(
        session.add_channel(bad_len),
        Err(ModelError::FrameCountMismatch {
            channel: "rpm".into(),
            expected: 4,
            actual: 3,
        })
    );

    // Faults and manual point measurements.
    session.add_fault(FaultCode::new(
        FaultSystem::Obd2,
        "P0300",
        FaultStatus::Confirmed,
    )?);
    assert_eq!(session.faults().len(), 1);

    let gauge = PointMeasurement::new("Battery voltage (KOEO)", 12.6, Unit::Volts)?
        .with_note("Measured at battery posts");
    session.add_point_measurement(gauge);
    assert_eq!(session.point_measurements().len(), 1);
    assert_eq!(
        PointMeasurement::new("   ", 0.0, Unit::Volts),
        Err(ModelError::EmptyMeasurementLabel)
    );

    Ok(())
}
