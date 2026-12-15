#![forbid(unsafe_code)]

//! Integration tests for `veda_core::glossary`.

use veda_core::glossary::{RangeScope, all_patterns, all_sensors, lookup_sensor, search_glossary};

#[test]
fn glossary_covers_core_sensors_and_patterns_with_clear_scope_distinction() {
    let sensors = all_sensors();
    let patterns = all_patterns();
    assert!(sensors.len() >= 15);
    assert!(patterns.len() >= 5);

    // Must include both Universal and BuildDependent sensors so modified/tuned
    // builds are explained honestly alongside universal physics standards.
    assert!(sensors.iter().any(|s| s.scope == RangeScope::Universal));
    assert!(
        sensors
            .iter()
            .any(|s| s.scope == RangeScope::BuildDependent)
    );

    // Exact and substring alias lookup works case-insensitively.
    assert_eq!(
        lookup_sensor("Long Term Fuel Trim Bank 1").map(|e| e.id),
        Some("ltft")
    );
    assert_eq!(
        lookup_sensor("Intake Manifold Absolute Pressure").map(|e| e.id),
        Some("map")
    );
    assert_eq!(
        lookup_sensor("Fuel Rail Pressure").map(|e| e.scope),
        Some(RangeScope::BuildDependent)
    );
    assert!(lookup_sensor("").is_none());

    // Keyword search finds both sensors and classic fault patterns.
    let (s_hits, p_hits) = search_glossary("vacuum");
    assert_ne!(s_hits.len(), 0);
    assert!(p_hits.iter().any(|p| p.id == "vacuum_leak_curve"));
}
