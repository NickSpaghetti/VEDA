#![forbid(unsafe_code)]

//! Integration tests for the `.TC` (`LSX8` and `LSX9`) binary parser.
//!
//! Uses 100% synthetic `.TC` buffers so no personal vehicle recordings are
//! ever committed to the repository.

use veda_core::{FrameIndex, SourceFormat, TcParseError, Unit, VehicleProtocol, parse_tc};

/// Builds a synthetic `LSX8` or `LSX9` `.TC` binary buffer with arbitrary
/// padding between the PID-definition block and the frame-data block to verify
/// dynamic `next`-pointer traversal.
fn build_synthetic_tc(
    magic: [u8; 4],
    channels: &[(&str, &str)],
    frames: &[Vec<Option<&str>>],
    gap_between_pid_and_frames: usize,
) -> Vec<u8> {
    let mut strings: Vec<String> = Vec::new();
    let mut intern = |s: &str| -> u32 {
        if let Some(pos) = strings.iter().position(|existing| existing == s) {
            return u32::try_from(pos + 1).unwrap_or(0);
        }
        strings.push(s.to_owned());
        u32::try_from(strings.len()).unwrap_or(0)
    };

    let row_bytes = channels.len() * 4;
    let mut pid_payload = Vec::with_capacity(row_bytes * 2);
    // Row 0: channel names (u16, u16)
    for &(name, _) in channels {
        let idx = u16::try_from(intern(name)).unwrap_or(0);
        pid_payload.extend_from_slice(&idx.to_le_bytes());
        pid_payload.extend_from_slice(&idx.to_le_bytes());
    }
    // Row 1: channel units (u16, u16)
    for &(_, unit) in channels {
        let idx = if unit.is_empty() {
            0u16
        } else {
            u16::try_from(intern(unit)).unwrap_or(0)
        };
        pid_payload.extend_from_slice(&idx.to_le_bytes());
        pid_payload.extend_from_slice(&idx.to_le_bytes());
    }

    let mut frame_payload = Vec::with_capacity(frames.len() * row_bytes);
    for row in frames {
        for cell in row {
            let idx = cell.map_or(0u32, &mut intern);
            frame_payload.extend_from_slice(&idx.to_le_bytes());
        }
    }

    let mut str_payload = Vec::new();
    for s in &strings {
        let raw = s.as_bytes();
        let rec_len = u16::try_from(raw.len() + 3).unwrap_or(3);
        str_payload.extend_from_slice(&rec_len.to_le_bytes());
        str_payload.extend_from_slice(raw);
        str_payload.push(0);
    }

    let group_offset: usize = 0x100;
    let group_hdr_size: usize = 0x28;
    let pid_offset = group_offset + group_hdr_size;
    let frame_offset = pid_offset + 16 + pid_payload.len() + gap_between_pid_and_frames;
    let string_table_offset = frame_offset + 16 + frame_payload.len();
    let total_len = string_table_offset + 16 + str_payload.len();

    let mut buf = vec![0u8; total_len];

    // File header
    buf[0..4].copy_from_slice(&magic);
    buf[0x08..0x0c].copy_from_slice(&u32::try_from(group_offset).unwrap_or(0).to_le_bytes());
    buf[0x0c..0x10].copy_from_slice(
        &u32::try_from(string_table_offset)
            .unwrap_or(0)
            .to_le_bytes(),
    );

    // Group block (type 1)
    let group_payload_len = string_table_offset - pid_offset;
    buf[group_offset..group_offset + 2]
        .copy_from_slice(&u16::try_from(group_hdr_size).unwrap_or(0).to_le_bytes());
    buf[group_offset + 2..group_offset + 4].copy_from_slice(&1u16.to_le_bytes());
    buf[group_offset + 4..group_offset + 8].copy_from_slice(
        &u32::try_from(string_table_offset)
            .unwrap_or(0)
            .to_le_bytes(),
    );
    buf[group_offset + 8..group_offset + 12]
        .copy_from_slice(&u32::try_from(group_payload_len).unwrap_or(0).to_le_bytes());

    // PID-definition sub-block (type 5)
    buf[pid_offset..pid_offset + 2].copy_from_slice(&16u16.to_le_bytes());
    buf[pid_offset + 2..pid_offset + 4].copy_from_slice(&5u16.to_le_bytes());
    buf[pid_offset + 4..pid_offset + 8]
        .copy_from_slice(&u32::try_from(frame_offset).unwrap_or(0).to_le_bytes());
    buf[pid_offset + 8..pid_offset + 12]
        .copy_from_slice(&u32::try_from(pid_payload.len()).unwrap_or(0).to_le_bytes());
    buf[pid_offset + 12..pid_offset + 16]
        .copy_from_slice(&u32::try_from(row_bytes).unwrap_or(0).to_le_bytes());
    buf[pid_offset + 16..pid_offset + 16 + pid_payload.len()].copy_from_slice(&pid_payload);

    // Frame-data sub-block (type 4)
    buf[frame_offset..frame_offset + 2].copy_from_slice(&16u16.to_le_bytes());
    buf[frame_offset + 2..frame_offset + 4].copy_from_slice(&4u16.to_le_bytes());
    buf[frame_offset + 4..frame_offset + 8].copy_from_slice(&0u32.to_le_bytes());
    buf[frame_offset + 8..frame_offset + 12].copy_from_slice(
        &u32::try_from(frame_payload.len())
            .unwrap_or(0)
            .to_le_bytes(),
    );
    buf[frame_offset + 12..frame_offset + 16]
        .copy_from_slice(&u32::try_from(row_bytes).unwrap_or(0).to_le_bytes());
    buf[frame_offset + 16..frame_offset + 16 + frame_payload.len()].copy_from_slice(&frame_payload);

    // String table block (type 2)
    buf[string_table_offset..string_table_offset + 2].copy_from_slice(&16u16.to_le_bytes());
    buf[string_table_offset + 2..string_table_offset + 4].copy_from_slice(&2u16.to_le_bytes());
    buf[string_table_offset + 4..string_table_offset + 8].copy_from_slice(&0u32.to_le_bytes());
    buf[string_table_offset + 8..string_table_offset + 12]
        .copy_from_slice(&u32::try_from(str_payload.len()).unwrap_or(0).to_le_bytes());
    buf[string_table_offset + 12..string_table_offset + 16]
        .copy_from_slice(&u32::try_from(strings.len()).unwrap_or(0).to_le_bytes());
    buf[string_table_offset + 16..string_table_offset + 16 + str_payload.len()]
        .copy_from_slice(&str_payload);

    buf
}

#[test]
fn parses_lsx9_numeric_categorical_nulls_and_dynamic_next_offset() -> Result<(), TcParseError> {
    let bytes = build_synthetic_tc(
        *b"LSX9",
        &[
            ("Intake MAP", "kPa"),
            ("Coolant Temp", "degree C"),
            ("Fuel System Status", ""),
        ],
        &[
            vec![None, None, None],
            vec![Some("96.0"), Some("24"), Some("OL")],
            vec![Some("28.5"), Some("82"), Some("CL")],
            vec![Some("180.0"), Some("84"), Some("CL")],
        ],
        64, // non-zero padding proves dynamic next-pointer traversal
    );

    let session = parse_tc(&bytes)?;
    assert_eq!(session.metadata().source_format, SourceFormat::Tc);
    assert_eq!(session.metadata().protocol, VehicleProtocol::Obd2);
    assert!(!session.metadata().sanitized);
    assert_eq!(session.frame_count(), 4);
    assert_eq!(session.channels().len(), 3);

    let map = session.channel_by_str("Intake MAP");
    assert!(map.is_some());
    if let Some(ch) = map {
        assert_eq!(ch.unit(), &Unit::Kpa);
        assert_eq!(ch.numeric_at(FrameIndex::new(0)), None);
        assert_eq!(ch.numeric_at(FrameIndex::new(1)), Some(96.0));
        assert_eq!(ch.numeric_at(FrameIndex::new(2)), Some(28.5));
        assert_eq!(ch.numeric_at(FrameIndex::new(3)), Some(180.0));
    }

    let ect = session.channel_by_str("Coolant Temp");
    assert!(ect.is_some());
    if let Some(ch) = ect {
        assert_eq!(ch.unit(), &Unit::Celsius);
        assert_eq!(ch.numeric_at(FrameIndex::new(2)), Some(82.0));
    }

    let loop_status = session.channel_by_str("Fuel System Status");
    assert!(loop_status.is_some());
    if let Some(ch) = loop_status {
        assert_eq!(ch.unit(), &Unit::Dimensionless);
        assert_eq!(ch.category_at(FrameIndex::new(0)), None);
        assert_eq!(ch.category_at(FrameIndex::new(1)), Some("OL"));
        assert_eq!(ch.category_at(FrameIndex::new(2)), Some("CL"));
        assert_eq!(ch.category_at(FrameIndex::new(3)), Some("CL"));
        let cat = ch.values().as_categorical();
        assert!(cat.is_some());
        if let Some(c) = cat {
            assert_eq!(c.dictionary().len(), 2);
        }
    }

    Ok(())
}

#[test]
fn parses_lsx8_and_deduplicates_channel_names() -> Result<(), TcParseError> {
    let bytes = build_synthetic_tc(
        *b"LSX8",
        &[("Engine RPM", "rpm"), ("Engine RPM", "rpm")],
        &[vec![Some("800"), Some("805")]],
        0,
    );

    let session = parse_tc(&bytes)?;
    assert_eq!(session.channels().len(), 2);
    assert!(session.channel_by_str("Engine RPM").is_some());
    assert!(session.channel_by_str("Engine RPM_2").is_some());
    Ok(())
}

#[test]
fn calibrates_timestamps_from_time_since_engine_start_channel() -> Result<(), TcParseError> {
    let bytes = build_synthetic_tc(
        *b"LSX9",
        &[("Engine RPM", "rpm"), ("Time Since Engine Start", "S")],
        &[
            vec![Some("800"), Some("100")],
            vec![Some("1800"), Some("106")],
            vec![Some("2200"), Some("112")],
            vec![Some("0"), None],
        ],
        0,
    );
    let session = parse_tc(&bytes)?;
    assert_eq!(session.timestamp_ms(FrameIndex::new(0)), Some(0));
    assert_eq!(session.timestamp_ms(FrameIndex::new(1)), Some(6_000));
    assert_eq!(session.timestamp_ms(FrameIndex::new(2)), Some(12_000));
    assert_eq!(session.timestamp_ms(FrameIndex::new(3)), Some(18_000));
    Ok(())
}

#[test]
fn rejects_corrupt_or_truncated_inputs_without_panicking() {
    assert_eq!(
        parse_tc(&[]),
        Err(TcParseError::Truncated {
            context: "file header"
        })
    );

    assert_eq!(
        parse_tc(b"NOT_A_TC_FILE_HEADER_1234"),
        Err(TcParseError::InvalidMagic { found: *b"NOT_" })
    );

    let mut bad_offset = build_synthetic_tc(*b"LSX9", &[("MAP", "kPa")], &[vec![Some("96")]], 0);
    bad_offset[0x0c..0x10].copy_from_slice(&0x00ff_ffff_u32.to_le_bytes());
    assert!(matches!(
        parse_tc(&bad_offset),
        Err(TcParseError::InvalidOffset {
            context: "string table",
            ..
        })
    ));

    let valid = build_synthetic_tc(*b"LSX9", &[("MAP", "kPa")], &[vec![Some("96")]], 0);
    let truncated = &valid[..valid.len() - 4];
    assert!(matches!(
        parse_tc(truncated),
        Err(TcParseError::Truncated { .. })
    ));
}
