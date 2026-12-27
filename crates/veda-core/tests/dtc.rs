//! Integration tests for `veda_core::dtc`.
//!
//! Covers SAE J2012 and ISO 14229 UDS parsing, OEM subsystem fallback, Top-12
//! causal predicates, and synthetic `.TC` fault round-trips.

use veda_core::dtc::{
    DtcCorrelationKind, DtcDomain, DtcScope, DtcSubsystem, SyntheticFaultKind, evaluate_dtc,
    evaluate_dtcs, from_wire_u16, from_wire_uds, parse_dtc, parse_dtc_list, search_dtc_catalog,
    synthesize_fault_draft,
};
use veda_core::inspect::{DraftChannel, TcDraftSpec, build_tc_draft};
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

    assert_eq!(
        from_wire_u16(0x0171).map(|d| d.canonical),
        Some("P0171".to_owned())
    );
    assert_eq!(
        from_wire_uds(0x02, 0x99, 0x13).map(|d| d.canonical),
        Some("P0299-13".to_owned())
    );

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

#[test]
fn catalog_search_and_multi_dtc_list_parsing_work() {
    let lean_hits = search_dtc_catalog("lean", 8);
    assert!(lean_hits.iter().any(|e| e.code == "P0171"));
    assert!(lean_hits.iter().any(|e| e.code == "P0174"));

    let prefix_hits = search_dtc_catalog("P017", 4);
    assert_eq!(prefix_hits.len(), 4);
    assert!(prefix_hits.iter().all(|e| e.code.starts_with("P017")));

    let boost_hits = search_dtc_catalog("boost", 5);
    assert_eq!(boost_hits.first().map(|e| e.code), Some("P0299"));

    let (valid, invalid) = parse_dtc_list("P0171, p0300; P0171 BADCODE");
    assert_eq!(valid, vec!["P0171".to_owned(), "P0300".to_owned()]);
    assert_eq!(invalid, vec!["BADCODE".to_owned()]);
}

#[test]
fn parses_iso_14229_uds_status_bytes_and_flags() -> Result<(), Box<dyn std::error::Error>> {
    let p0234 = parse_dtc("P0234:00-EC").ok_or("valid UDS code with status byte")?;
    assert_eq!(p0234.canonical, "P0234:00-EC");
    assert_eq!(p0234.base_code, "P0234");
    assert_eq!(p0234.failure_type_byte, Some(0x00));
    assert_eq!(p0234.status_byte, Some(0xEC));
    let flags = p0234.status_flags.ok_or("decoded UDS status flags")?;
    assert!(flags.warning_indicator_requested);
    assert!(flags.confirmed_dtc);
    assert!(flags.pending_dtc);
    assert!(flags.test_failed_since_clear);
    assert!(!flags.test_failed);
    assert!(flags.labels_plain().contains(&"Check Engine Light On"));
    assert!(flags.labels_technical().contains(&"confirmedDTC"));

    let p0316 = parse_dtc("P0316:00-28").ok_or("valid UDS code")?;
    assert_eq!(p0316.status_byte, Some(0x28));
    let f2 = p0316.status_flags.ok_or("flags")?;
    assert!(!f2.warning_indicator_requested);
    assert!(f2.confirmed_dtc);
    assert!(f2.test_failed_since_clear);
    Ok(())
}

#[test]
fn multi_dtc_evaluation_unions_channels_and_detects_sequential_correlation() {
    let n = 20usize;
    let runtime: Vec<String> = (0..n).map(|i| i.to_string()).collect();
    let rpm: Vec<String> = vec!["1500".to_owned(); n];
    let stft: Vec<String> = (0..n)
        .map(|i| {
            if (2..=8).contains(&i) {
                "12.0".to_owned()
            } else {
                "1.0".to_owned()
            }
        })
        .collect();
    let ltft: Vec<String> = (0..n)
        .map(|i| {
            if (2..=8).contains(&i) {
                "8.0".to_owned()
            } else {
                "0.5".to_owned()
            }
        })
        .collect();
    let misfire: Vec<String> = (0..n)
        .map(|i| {
            if i < 6 {
                "0".to_owned()
            } else if i <= 12 {
                (i - 5).to_string()
            } else {
                "7".to_owned()
            }
        })
        .collect();

    let draft = TcDraftSpec {
        magic: "LSX9".to_owned(),
        dongle_serial: "0000000000000000".to_owned(),
        vin: String::new(),
        channels: vec![
            DraftChannel {
                name: "Time Since Engine Start".to_owned(),
                unit: "S".to_owned(),
                values: runtime,
            },
            DraftChannel {
                name: "Engine RPM".to_owned(),
                unit: "rpm".to_owned(),
                values: rpm,
            },
            DraftChannel {
                name: "Short Term Fuel Trim Bank 1".to_owned(),
                unit: "%".to_owned(),
                values: stft,
            },
            DraftChannel {
                name: "Long Term Fuel Trim Bank 1".to_owned(),
                unit: "%".to_owned(),
                values: ltft,
            },
            DraftChannel {
                name: "Misfire Count".to_owned(),
                unit: "count".to_owned(),
                values: misfire,
            },
        ],
    };

    let bytes = build_tc_draft(&draft);
    let parsed = parse_tc(&bytes);
    assert!(parsed.is_ok(), "combined fault draft must parse");
    let Ok(session) = parsed else {
        return;
    };
    let analysis = analyze_session(&session);

    let multi_opt = evaluate_dtcs(
        &session,
        &analysis,
        &["P0171".to_owned(), "P0300".to_owned()],
    );
    assert!(multi_opt.is_some(), "multi-DTC evaluation must succeed");
    let Some(multi) = multi_opt else {
        return;
    };

    assert_eq!(multi.evaluations.len(), 2);
    assert!(multi.matched_channel_ids.len() >= 3);
    assert!(
        !multi.correlations.is_empty(),
        "expected P0171 -> P0300 correlation"
    );
    let corr = &multi.correlations[0];
    assert_eq!(corr.primary_code, "P0171");
    assert_eq!(corr.secondary_code, "P0300");
    assert_eq!(corr.kind, DtcCorrelationKind::Preceding);
    assert!(corr.lead_seconds >= 1.0);
}
