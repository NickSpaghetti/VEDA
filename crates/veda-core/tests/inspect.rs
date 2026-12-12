//! Integration tests for `veda_core::inspect` binary spans, validation, and `.TC` / `.MF4` draft building.

use veda_core::inspect::{
    BinaryFormat, DiagnosticSeverity, TcDraftSpec, build_mdf4_draft, build_tc_draft,
    extract_tc_draft, inspect_binary,
};
use veda_core::parse_tc;

#[test]
fn starter_tc_draft_builds_valid_binary_and_inspects_cleanly()
-> Result<(), Box<dyn std::error::Error>> {
    let spec = TcDraftSpec::starter_valid();
    let bytes = build_tc_draft(&spec);

    let session = parse_tc(&bytes)?;
    assert_eq!(session.frame_count(), 4);
    assert_eq!(session.channels().len(), 4);

    let report = inspect_binary(&bytes);
    assert_eq!(report.format, BinaryFormat::TcLsx9);
    assert!(report.valid);
    assert_eq!(report.diagnostics.len(), 0);
    assert_eq!(report.sanitizer_diff.len(), 0);
    assert!(report.regions.len() >= 4);
    Ok(())
}

#[test]
fn pii_demo_emits_warnings_quick_fixes_and_sanitizer_diff() {
    let spec = TcDraftSpec::starter_pii_demo();
    let bytes = build_tc_draft(&spec);

    let report = inspect_binary(&bytes);
    assert!(report.valid);
    assert!(
        report
            .diagnostics
            .iter()
            .any(|d| d.code == "TC_PII_DONGLE_SERIAL" && d.quick_fix.is_some())
    );
    assert!(
        report
            .diagnostics
            .iter()
            .any(|d| d.code == "TC_PII_VIN" && d.quick_fix.is_some())
    );
    assert_eq!(report.sanitizer_diff.len(), 2);
}

#[test]
fn corrupt_magic_and_block_type_emit_actionable_errors() {
    let mut bytes = build_tc_draft(&TcDraftSpec::starter_valid());
    bytes[0..4].copy_from_slice(b"BAD!");
    let unknown = inspect_binary(&bytes);
    assert_eq!(unknown.format, BinaryFormat::Unknown);
    assert!(!unknown.valid);
    assert!(
        unknown
            .diagnostics
            .iter()
            .any(|d| d.severity == DiagnosticSeverity::Error && d.quick_fix.is_some())
    );

    // Restore magic, corrupt string table block type at 0x36 (0x34 + 2).
    bytes[0..4].copy_from_slice(b"LSX9");
    bytes[0x36] = 0xFF;
    let bad_blk = inspect_binary(&bytes);
    assert!(!bad_blk.valid);
    assert!(
        bad_blk
            .diagnostics
            .iter()
            .any(|d| d.code == "TC_BAD_STRING_BLOCK_TYPE" && d.quick_fix.is_some())
    );
}

#[test]
fn mdf4_draft_builds_and_inspects_blocks() -> Result<(), Box<dyn std::error::Error>> {
    let spec = TcDraftSpec::starter_valid();
    let mdf4 = build_mdf4_draft(&spec)?;
    let report = inspect_binary(&mdf4);
    assert_eq!(report.format, BinaryFormat::Mdf4);
    assert!(report.valid);
    assert!(report.spans.iter().any(|s| s.label.starts_with("##HD")));
    assert!(report.spans.iter().any(|s| s.label.starts_with("##DG")));
    Ok(())
}

#[test]
fn extract_tc_draft_round_trips_sanitized_fixture() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = include_bytes!("../../../fixtures/sample_lsx9.tc");
    let draft = extract_tc_draft(fixture)?;
    assert_eq!(draft.magic, "LSX9");
    assert_ne!(draft.channels.len(), 0);
    let rebuilt = build_tc_draft(&draft);
    let report = inspect_binary(&rebuilt);
    assert!(report.valid);
    Ok(())
}
