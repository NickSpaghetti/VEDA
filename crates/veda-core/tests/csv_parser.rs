#![forbid(unsafe_code)]

//! Integration tests for the streaming OBD-II CSV parser.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use veda_core::{
    CsvParseError, FrameIndex, SourceFormat, Unit, VehicleProtocol, parse_csv, parse_csv_str,
};

#[test]
fn parses_committed_obd2_csv_fixture() -> Result<(), Box<dyn std::error::Error>> {
    let fixture_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
        .join("sample_obd2.csv");
    let reader = BufReader::new(File::open(fixture_path)?);

    let session = parse_csv(reader)?;
    assert_eq!(session.metadata().source_format, SourceFormat::Csv);
    assert_eq!(session.metadata().protocol, VehicleProtocol::Obd2);
    assert_eq!(session.frame_count(), 4);
    assert_eq!(session.channels().len(), 4);

    assert_eq!(session.timestamp_ms(FrameIndex::new(0)), Some(0));
    assert_eq!(session.timestamp_ms(FrameIndex::new(1)), Some(1_000));
    assert_eq!(session.timestamp_ms(FrameIndex::new(2)), Some(2_500));
    assert_eq!(session.timestamp_ms(FrameIndex::new(3)), Some(4_000));

    let rpm = session.channel_by_str("Engine RPM");
    assert!(rpm.is_some());
    if let Some(ch) = rpm {
        assert_eq!(ch.unit(), &Unit::Rpm);
        assert_eq!(ch.numeric_at(FrameIndex::new(0)), None);
        assert_eq!(ch.numeric_at(FrameIndex::new(1)), Some(780.0));
        assert_eq!(ch.numeric_at(FrameIndex::new(3)), Some(4200.0));
    }

    let ect = session.channel_by_str("Coolant Temp");
    assert!(ect.is_some());
    if let Some(ch) = ect {
        assert_eq!(ch.unit(), &Unit::Celsius);
        assert_eq!(ch.numeric_at(FrameIndex::new(2)), Some(85.0));
        assert_eq!(ch.numeric_at(FrameIndex::new(3)), None);
    }

    let loop_status = session.channel_by_str("Fuel System, Bank 1");
    assert!(loop_status.is_some());
    if let Some(ch) = loop_status {
        assert_eq!(ch.unit(), &Unit::Dimensionless);
        assert_eq!(ch.category_at(FrameIndex::new(0)), Some("OL"));
        assert_eq!(ch.category_at(FrameIndex::new(1)), Some("CL"));
        assert_eq!(ch.category_at(FrameIndex::new(3)), Some("DFCO"));
    }

    Ok(())
}

#[test]
fn handles_bom_crlf_ms_timestamps_ragged_rows_and_midstream_categorical_promotion()
-> Result<(), CsvParseError> {
    let input = "\u{feff}elapsed_ms,Status,MAP (kPa),MAP (kPa)\r\n1000,1,96.0,95.5\r\n1500,CL,28.0\r\n2250,N/A,180.0,179.0\r\n";
    let session = parse_csv_str(input)?;

    assert_eq!(session.frame_count(), 3);
    assert_eq!(session.timestamp_ms(FrameIndex::new(0)), Some(0));
    assert_eq!(session.timestamp_ms(FrameIndex::new(1)), Some(500));
    assert_eq!(session.timestamp_ms(FrameIndex::new(2)), Some(1_250));

    // "Status" started numeric ("1") then saw "CL" -> promoted cleanly to categorical.
    let status = session.channel_by_str("Status");
    assert!(status.is_some());
    if let Some(ch) = status {
        assert_eq!(ch.category_at(FrameIndex::new(0)), Some("1"));
        assert_eq!(ch.category_at(FrameIndex::new(1)), Some("CL"));
        assert_eq!(ch.category_at(FrameIndex::new(2)), None);
    }

    // Duplicate header deduplicated and ragged row padded with None.
    let map2 = session.channel_by_str("MAP_2");
    assert!(map2.is_some());
    if let Some(ch) = map2 {
        assert_eq!(ch.numeric_at(FrameIndex::new(0)), Some(95.5));
        assert_eq!(ch.numeric_at(FrameIndex::new(1)), None);
        assert_eq!(ch.numeric_at(FrameIndex::new(2)), Some(179.0));
    }

    Ok(())
}

#[test]
fn synthesizes_timestamps_when_no_time_column_present() -> Result<(), CsvParseError> {
    let input = "RPM (rpm),Load (%)\n800,20.5\n1600,45.0\n";
    let session = parse_csv_str(input)?;
    assert_eq!(session.frame_count(), 2);
    assert_eq!(session.timestamp_ms(FrameIndex::new(0)), Some(0));
    assert_eq!(session.timestamp_ms(FrameIndex::new(1)), Some(1_000));
    Ok(())
}

#[test]
fn rejects_empty_unterminated_quotes_and_overwide_rows() {
    assert!(matches!(parse_csv_str(""), Err(CsvParseError::EmptyInput)));
    assert!(matches!(
        parse_csv_str("Time (s)\n0.0\n"),
        Err(CsvParseError::NoChannels)
    ));
    assert!(matches!(
        parse_csv_str("RPM,MAP\n\"800,96\n"),
        Err(CsvParseError::UnterminatedQuote { line: 2 })
    ));
    assert!(matches!(
        parse_csv_str("RPM,MAP\n800,96,extra\n"),
        Err(CsvParseError::TooManyColumns {
            line: 2,
            expected: 2,
            actual: 3
        })
    ));
}
