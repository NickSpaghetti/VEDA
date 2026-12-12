//! Integration tests for `veda_core::vin` ISO 3779 validation, offline WMI decoding,
//! `.TC`/`.CSV` extraction, and keyed HMAC-SHA256 fingerprinting.

use veda_core::inspect::{TcDraftSpec, build_tc_draft};
use veda_core::vin::{
    VinRegion, decode_vin, extract_vin_from_csv, extract_vin_from_tc, vin_fingerprint,
};

#[test]
fn decodes_valid_north_american_vin_and_masks_serial() {
    // Valid ISO 3779 check digit (pos 9 = '1', pos 7 = 'C' -> 2010..2039 cycle, pos 10 = 'H' -> 2017).
    let decoded = decode_vin("1FA6P8CF1H5300123");
    assert!(decoded.is_some());
    if let Some(d) = decoded {
        assert_eq!(d.wmi, "1FA");
        assert_eq!(d.make.as_deref(), Some("Ford"));
        assert_eq!(d.model_year, Some(2017));
        assert_eq!(d.region, VinRegion::UnitedStates);
        assert_eq!(d.region.as_str(), "United States");
        assert!(d.check_digit_valid);
        assert_eq!(d.masked_prefix, "1FA6P8CF*H5");
        assert_eq!(d.default_display_name(), "2017 Ford");
    }
}

#[test]
fn rejects_repeated_digit_bypass_and_scanner_placeholders() {
    assert_eq!(decode_vin("00000000000000000"), None);
    assert_eq!(decode_vin("11111111111111111"), None);
    assert_eq!(decode_vin("99999999999999999"), None);
    assert_eq!(decode_vin("12345678976543210"), None);
    assert_eq!(decode_vin("12345678901234567"), None);
    // Invalid check digit on a North American VIN
    assert_eq!(decode_vin("1FA6P8CF0H5300123"), None);
    // Forbidden letters I, O, Q
    assert_eq!(decode_vin("1FA6P8IF5H5300123"), None);
}

#[test]
fn accepts_european_vin_with_z_fill_characters() {
    let decoded = decode_vin("WVWZZZ1KZAW123456");
    assert!(decoded.is_some());
    if let Some(d) = decoded {
        assert_eq!(d.make.as_deref(), Some("Volkswagen"));
        assert_eq!(d.region, VinRegion::Germany);
        assert_eq!(d.region.as_str(), "Germany");
        assert_eq!(d.model_year, Some(1980));
    }
}

#[test]
fn extracts_vin_from_tc_and_csv_and_computes_keyed_hmac() {
    let draft = TcDraftSpec::starter_pii_demo();
    let tc_bytes = build_tc_draft(&draft);
    let extracted = extract_vin_from_tc(&tc_bytes);
    assert!(extracted.is_some());
    if let Some((raw, dec)) = extracted {
        assert_eq!(raw, "1FA6P8CF1H5300123");
        assert_eq!(dec.make.as_deref(), Some("Ford"));
        let fp1 = vin_fingerprint(b"key-a", &raw);
        let fp2 = vin_fingerprint(b"key-b", &raw);
        assert_eq!(fp1.len(), 64);
        assert_ne!(fp1, fp2);
    }

    let csv = b"# VIN: 1FA6P8CF1H5300123\ntime_s,rpm\n0.0,700\n";
    let from_csv = extract_vin_from_csv(csv);
    assert!(from_csv.is_some());

    // Regression: real LSX9 recordings may store string-table payload_len = 0 (runs to EOF).
    let mut eof_tc = tc_bytes;
    let str_off =
        u32::from_le_bytes([eof_tc[0x0c], eof_tc[0x0d], eof_tc[0x0e], eof_tc[0x0f]]) as usize;
    eof_tc[str_off + 8..str_off + 12].copy_from_slice(&0u32.to_le_bytes());
    let from_eof_tc = extract_vin_from_tc(&eof_tc);
    assert!(from_eof_tc.is_some());
}
