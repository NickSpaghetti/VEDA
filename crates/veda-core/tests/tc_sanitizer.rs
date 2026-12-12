#![forbid(unsafe_code)]

//! Integration tests for `.TC` in-place sanitization and committed `fixtures/`.

use std::fs;
use std::path::Path;

use veda_core::{
    FrameIndex, SanitizeOptions, TcParseError, check_tc_sanitized, parse_tc, sanitize_tc,
};

#[test]
fn committed_fixtures_are_sanitized_and_parseable() -> Result<(), Box<dyn std::error::Error>> {
    let fixtures_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures");

    let mut checked = 0usize;
    for entry in fs::read_dir(&fixtures_dir)? {
        let path = entry?.path();
        let is_tc = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("tc"));
        if !is_tc {
            continue;
        }

        let bytes = fs::read(&path)?;
        let audit = check_tc_sanitized(&bytes, SanitizeOptions::strict())?;
        assert!(
            audit.is_clean(),
            "fixture {} failed sanitization check: {audit:?}",
            path.display()
        );

        let session = parse_tc(&bytes)?;
        assert!(session.frame_count() > 0);
        assert!(
            !session.channels().is_empty(),
            "expected at least one channel in fixture"
        );
        checked += 1;
    }

    assert!(
        checked >= 2,
        "expected at least 2 sanitized .tc fixtures, found {checked}"
    );
    Ok(())
}

#[test]
fn sanitizes_serial_vin_and_timestamps_in_place_without_shifting_offsets()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
        .join("sample_lsx9.tc");
    let mut dirty = fs::read(fixture_path)?;

    // Inject a synthetic fake hardware dongle serial at 0x24..0x30.
    dirty[0x24..0x30].copy_from_slice(b"9X9Z20269999");

    // Inject a synthetic fake 17-char ISO 3779 VIN (no I/O/Q) over the scrubbed VIN slot.
    let fake_vin = b"1HGCM82633A004352";
    let vin_pos = find_subslice(&dirty, b"00000000000000000");
    assert!(vin_pos.is_some());
    if let Some(pos) = vin_pos {
        dirty[pos..pos + 17].copy_from_slice(fake_vin);
    }

    // Inject synthetic non-epoch timestamps over the epoch placeholders.
    let ts_pos = find_subslice(&dirty, b"19700101000000");
    assert!(ts_pos.is_some());
    if let Some(pos) = ts_pos {
        dirty[pos..pos + 14].copy_from_slice(b"20261210153000");
    }
    let ctime_pos = find_subslice(&dirty, b"Thu Jan  1 00:00:00 1970");
    assert!(ctime_pos.is_some());
    if let Some(pos) = ctime_pos {
        dirty[pos..pos + 24].copy_from_slice(b"Thu Dec 10 15:30:00 2026");
    }

    // Default check catches serial + VIN (ignores timestamps unless strict).
    let default_audit = check_tc_sanitized(&dirty, SanitizeOptions::new())?;
    assert!(!default_audit.is_clean());
    assert!(default_audit.dongle_serial_present);
    assert_eq!(default_audit.unsanitized_vins, 1);
    assert_eq!(default_audit.unsanitized_timestamps, 0);

    // Strict check also catches both timestamps.
    let strict_audit = check_tc_sanitized(&dirty, SanitizeOptions::strict())?;
    assert!(!strict_audit.is_clean());
    assert!(strict_audit.dongle_serial_present);
    assert_eq!(strict_audit.unsanitized_vins, 1);
    assert_eq!(strict_audit.unsanitized_timestamps, 2);

    // Sanitize in place (copy) and verify zero-shift length + clean audit + identical telemetry.
    let cleaned = sanitize_tc(&dirty, SanitizeOptions::strict())?;
    assert_eq!(cleaned.len(), dirty.len());
    assert!(find_subslice(&cleaned, b"9X9Z20269999").is_none());
    assert!(find_subslice(&cleaned, fake_vin).is_none());
    assert!(find_subslice(&cleaned, b"20261210153000").is_none());

    let after_audit = check_tc_sanitized(&cleaned, SanitizeOptions::strict())?;
    assert!(after_audit.is_clean());

    let before_session = parse_tc(&dirty)?;
    let after_session = parse_tc(&cleaned)?;
    assert_eq!(before_session.frame_count(), after_session.frame_count());
    assert_eq!(
        before_session
            .channel_by_str("Intake MAP")
            .and_then(|c| c.numeric_at(FrameIndex::new(2))),
        after_session
            .channel_by_str("Intake MAP")
            .and_then(|c| c.numeric_at(FrameIndex::new(2)))
    );

    Ok(())
}

#[test]
fn check_rejects_corrupt_header() {
    assert_eq!(
        check_tc_sanitized(b"BAD!", SanitizeOptions::new()),
        Err(TcParseError::Truncated {
            context: "file header"
        })
    );
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}
