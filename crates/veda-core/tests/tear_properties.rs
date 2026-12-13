#![forbid(unsafe_code)]

//! Property-based bug-hunting suite for `veda-core` powered by `anomalyco/tear` (`tear-pbt`).
//!
//! Verifies crash-freedom, offset-preserving sanitization, ISO 3779 VIN masking,
//! SAE J2012 / UDS wire round-trips, LTTB downsampling invariants, and monotonic
//! runtime timestamp calibration across hundreds of generated & shrunk inputs.

use std::io::Cursor;

use tear_pbt::prelude::*;
use veda_core::dtc::{evaluate_dtc, from_wire_u16, from_wire_uds, parse_dtc};
use veda_core::inspect::{DraftChannel, TcDraftSpec, build_tc_draft, inspect_binary};
use veda_core::vin::{decode_vin, extract_vin_from_csv, extract_vin_from_tc};
use veda_core::{
    DownsampledPoint, FrameIndex, SanitizeOptions, analyze_session, check_tc_sanitized,
    downsample_lttb, parse_csv, parse_tc, sanitize_tc_in_place,
};

#[tear_pbt::test(profile = "pr", runs = 100)]
fn tc_parser_inspector_and_sanitizer_never_panic_on_arbitrary_bytes(
    cx: &mut PropCx,
    prefix_magic: bool,
    body: Vec<u8>,
) {
    let mut bytes = Vec::with_capacity(body.len() + 4);
    if prefix_magic {
        bytes.extend_from_slice(b"LSX9");
    }
    bytes.extend_from_slice(&body);
    cx.collect(if prefix_magic {
        "lsx9-prefixed"
    } else {
        "raw-random"
    });

    let orig_len = bytes.len();
    let _ = parse_tc(&bytes);
    let _ = inspect_binary(&bytes);
    let _ = extract_vin_from_tc(&bytes);
    let _ = check_tc_sanitized(&bytes, SanitizeOptions::default());

    // In-place sanitizer must never panic and must never shift or resize the buffer.
    let mut copy = bytes;
    let _ = sanitize_tc_in_place(&mut copy, SanitizeOptions::default());
    prop_assert_eq!(copy.len(), orig_len);
}

#[tear_pbt::test(profile = "pr", runs = 100)]
fn dtc_wire_u16_and_uds_round_trip_through_parse_dtc(raw_u16: u16, ftb: u8) {
    if raw_u16 == 0 {
        prop_assert!(from_wire_u16(0).is_none());
        return;
    }
    if let Some(parsed) = from_wire_u16(raw_u16) {
        let reparsed = parse_dtc(&parsed.canonical);
        prop_assert_eq!(reparsed, Some(parsed.clone()));
    }
    if let Some(uds) = from_wire_uds((raw_u16 >> 8) as u8, (raw_u16 & 0xFF) as u8, ftb) {
        let reparsed = parse_dtc(&uds.canonical);
        prop_assert_eq!(reparsed, Some(uds.clone()));
        prop_assert_eq!(uds.failure_type_byte, Some(ftb));
    }
}

#[tear_pbt::test(profile = "pr", runs = 100)]
fn vin_decode_masked_prefix_never_leaks_check_digit_or_serial(raw: String) {
    if let Some(decoded) = decode_vin(&raw) {
        prop_assert_eq!(decoded.masked_prefix.len(), 11);
        prop_assert_eq!(decoded.masked_prefix.as_bytes()[8], b'*');
        prop_assert_eq!(decoded.wmi.len(), 3);
        prop_assert!(decoded.masked_prefix.starts_with(&decoded.wmi));
    }
}

#[tear_pbt::test(profile = "pr", runs = 100)]
fn lttb_preserves_endpoints_budget_and_monotonic_x(values: Vec<i16>, budget_raw: u8) {
    if values.len() < 2 {
        return;
    }
    let points: Vec<DownsampledPoint> = values
        .iter()
        .enumerate()
        .map(|(idx, &v)| DownsampledPoint {
            frame: FrameIndex::new(idx),
            x: f64::from(u32::try_from(idx).unwrap_or(u32::MAX)),
            y: f64::from(v),
        })
        .collect();
    let budget = usize::from(budget_raw).clamp(2, 32);
    let out = downsample_lttb(&points, budget);

    prop_assert!(out.len() <= budget);
    prop_assert!(!out.is_empty());
    if let (Some(first), Some(last)) = (out.first(), out.last()) {
        prop_assert_eq!(first.frame, points[0].frame);
        prop_assert_eq!(last.frame, points[points.len() - 1].frame);
    }
    for pair in out.windows(2) {
        prop_assert!(pair[0].frame.as_usize() < pair[1].frame.as_usize());
    }
}

#[tear_pbt::test(profile = "pr", runs = 100)]
fn runtime_timestamp_calibration_is_always_monotonic_across_pauses_and_resets(
    raw_steps: Vec<Option<u16>>,
) {
    if raw_steps.len() < 2 || raw_steps.len() > 24 {
        return;
    }
    let mut rt_vals = Vec::with_capacity(raw_steps.len());
    let mut rpm_vals = Vec::with_capacity(raw_steps.len());
    for opt in &raw_steps {
        rpm_vals.push("1500".to_owned());
        match opt {
            Some(sec) => rt_vals.push(sec.to_string()),
            None => rt_vals.push(String::new()),
        }
    }

    let draft = TcDraftSpec {
        magic: "LSX9".to_owned(),
        dongle_serial: "0000000000000000".to_owned(),
        vin: String::new(),
        channels: vec![
            DraftChannel {
                name: "Engine RPM".to_owned(),
                unit: "rpm".to_owned(),
                values: rpm_vals,
            },
            DraftChannel {
                name: "Time Since Engine Start".to_owned(),
                unit: "S".to_owned(),
                values: rt_vals,
            },
        ],
    };

    let bytes = build_tc_draft(&draft);
    if let Ok(session) = parse_tc(&bytes) {
        prop_assert_eq!(session.frame_count(), raw_steps.len());
        let mut prev = 0u32;
        for i in 0..session.frame_count() {
            if let Some(ts) = session.timestamp_ms(FrameIndex::new(i)) {
                prop_assert!(
                    ts >= prev,
                    "non-monotonic timestamp at frame {i}: {ts} < {prev}"
                );
                prev = ts;
            }
        }
    }
}

#[tear_pbt::test(profile = "pr", runs = 100)]
fn csv_parser_and_vin_extractor_never_panic_on_arbitrary_bytes(raw: Vec<u8>) {
    let _ = parse_csv(Cursor::new(raw.as_slice()));
    let _ = extract_vin_from_csv(&raw);
}

#[tear_pbt::test(profile = "pr", runs = 100)]
fn analyze_and_dtc_evaluation_never_panic_or_emit_out_of_bounds_frames(
    rpm_samples: Vec<Option<u16>>,
    ltft_samples: Vec<Option<i8>>,
    dtc_code_idx: u8,
) {
    let frame_count = rpm_samples.len().min(ltft_samples.len());
    if !(2..=24).contains(&frame_count) {
        return;
    }

    let rpm_vals: Vec<String> = rpm_samples
        .iter()
        .take(frame_count)
        .map(|opt| opt.map_or_else(String::new, |v| v.to_string()))
        .collect();
    let ltft_vals: Vec<String> = ltft_samples
        .iter()
        .take(frame_count)
        .map(|opt| opt.map_or_else(String::new, |v| v.to_string()))
        .collect();

    let draft = TcDraftSpec {
        magic: "LSX9".to_owned(),
        dongle_serial: "0000000000000000".to_owned(),
        vin: String::new(),
        channels: vec![
            DraftChannel {
                name: "Engine RPM".to_owned(),
                unit: "rpm".to_owned(),
                values: rpm_vals,
            },
            DraftChannel {
                name: "Long Term Fuel Trim Bank 1".to_owned(),
                unit: "%".to_owned(),
                values: ltft_vals,
            },
        ],
    };

    let bytes = build_tc_draft(&draft);
    if let Ok(session) = parse_tc(&bytes) {
        let summary = analyze_session(&session);
        prop_assert_eq!(summary.frame_count, frame_count);

        let codes = ["P0171", "P0172", "P0300", "P0299", "P0420", "P1234"];
        let code = codes[usize::from(dtc_code_idx) % codes.len()];
        if let Some(eval) = evaluate_dtc(&session, &summary, code) {
            for win in &eval.windows {
                prop_assert!(win.start_frame < frame_count);
                prop_assert!(win.end_frame < frame_count);
                prop_assert!(win.start_frame <= win.end_frame);
                prop_assert!(win.start_s <= win.end_s);
            }
        }
    }
}
