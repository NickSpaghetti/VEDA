//! Integration tests for `veda_core::dtc`: SAE J2012 / ISO 14229 UDS parsing,
//! OEM subsystem fallback, Top-12 causal predicates, and synthetic `.TC` fault round-trips.

use veda_core::dtc::{
    DtcDomain, DtcScope, DtcSubsystem, SyntheticFaultKind, evaluate_dtc, from_wire_u16,
    from_wire_uds, parse_dtc, synthesize_fault_draft,
};
use veda_core::inspect::build_tc_draft;
use veda_core::{analyze_session, parse_tc};

#[test]
fn parses_obd2_uds_and_wire_encodings() {
    let p0171 = parse_dtc("p0171");
    assert!(p0171.is_some());
    if let Some(d) = p0171 {
        assert_eq!(d.canonical, "P0171");
        assert_eq!(d.domain, DtcDomain::Powertrain);
        assert_eq!(d.scope, DtcScope::Generic);
        assert_eq!(d.subsystem, DtcSubsystem::FuelAndAirMetering);
        assert_eq!(d.failure_type_byte, None);
    }

    let uds = parse_dtc("P0299-13");
    assert!(uds.is_some());
    if let Some(d) = uds {
        assert_eq!(d.canonical, "P0299-13");
        assert_eq!(d.base_code, "P0299");
        assert_eq!(d.failure_type_byte, Some(0x13));
        assert_eq!(d.failure_type_label, Some("Circuit Open"));
    }

    // Wire 2-byte and 3-byte decoding
    assert_eq!(
        from_wire_u16(0x0171).map(|d| d.canonical),
        Some("P0171".to_owned())
    );
    assert_eq!(
        from_wire_uds(0x02, 0x99, 0x13).map(|d| d.canonical),
        Some("P0299-13".to_owned())
    );

    // Scope boundary checks: P3000..P3399 OEM vs P3400..P3999 Generic
    assert_eq!(
        parse_dtc("P1128").map(|d| d.scope),
        Some(DtcScope::OemSpecific)
    );
    assert_eq!(
        parse_dtc("P3005").map(|d| d.scope),
        Some(DtcScope::OemSpecific)
    );
    assert_eq!(parse_dtc("P3400").map(|d| d.scope), Some(DtcScope::Generic));
    assert_eq!(parse_dtc("P2135").map(|d| d.scope), Some(DtcScope::Generic));
    assert_eq!(
        parse_dtc("U0100").map(|d| d.domain),
        Some(DtcDomain::Network)
    );

    // Invalid inputs rejected
    assert_eq!(parse_dtc(""), None);
    assert_eq!(parse_dtc("Z0171"), None);
    assert_eq!(parse_dtc("P4171"), None);
    assert_eq!(parse_dtc("P017"), None);
}

#[test]
fn all_synthetic_fault_drafts_round_trip_and_trip_causal_predicates() {
    for &kind in SyntheticFaultKind::ALL {
        let draft = synthesize_fault_draft(kind);
        let tc_bytes = build_tc_draft(&draft);
        let parsed_session = parse_tc(&tc_bytes);
        assert!(
            parsed_session.is_ok(),
            "synthetic {} must parse",
            kind.dtc_code()
        );
        let Ok(session) = parsed_session else {
            continue;
        };
        let analysis = analyze_session(&session);
        let eval_opt = evaluate_dtc(&session, &analysis, kind.dtc_code());
        assert!(eval_opt.is_some());
        let Some(eval) = eval_opt else {
            continue;
        };

        assert!(
            !eval.windows.is_empty(),
            "expected >= 1 causal window for {}, got none",
            kind.dtc_code()
        );
        assert!(
            !eval.matched_channel_ids.is_empty(),
            "expected matched diagnostic channels for {}",
            kind.dtc_code()
        );
        // Verify +-2s padding expanded the [6..11] fault window cleanly.
        let win = &eval.windows[0];
        assert!(win.start_frame <= 6);
        assert!(win.end_frame >= 11);
    }
}

#[test]
fn oem_specific_code_falls_back_to_subsystem_channels_with_context_note() {
    let draft = synthesize_fault_draft(SyntheticFaultKind::P0171LeanIdle);
    let tc_bytes = build_tc_draft(&draft);
    let parsed = parse_tc(&tc_bytes);
    assert!(parsed.is_ok());
    if let Ok(session) = parsed {
        let analysis = analyze_session(&session);

        let eval_opt = evaluate_dtc(&session, &analysis, "P1128");
        assert!(eval_opt.is_some());
        if let Some(eval) = eval_opt {
            assert_eq!(eval.parsed.scope, DtcScope::OemSpecific);
            assert_eq!(eval.parsed.subsystem, DtcSubsystem::FuelAndAirMetering);
            assert!(eval.oem_context_note.is_some());
            assert_ne!(eval.matched_channel_ids.len(), 0);
            assert_eq!(eval.windows.len(), 0);
        }
    }
}
