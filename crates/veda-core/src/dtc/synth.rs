//! Deterministic synthetic `.TC` fault draft generator.
//!
//! Produces reproducible fault recordings for `/inspector` demonstrations,
//! learning, and automated regression tests.

use serde::{Deserialize, Serialize};

use crate::inspect::{DraftChannel, TcDraftSpec};

/// Built-in deterministic synthetic fault templates for `/inspector` and regression tests.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyntheticFaultKind {
    /// `P0171` lean idle vacuum leak with +19% total trim during idle.
    #[default]
    P0171LeanIdle,
    /// `P0172` rich mixture with a -19% total trim window.
    P0172RichMixture,
    /// `P0299` underboost under high throttle/RPM load.
    P0299Underboost,
    /// `P0300` misfire counter increments + RPM drop.
    P0300Misfire,
    /// `P0420` downstream O2 mirroring upstream during warm cruise.
    P0420Catalyst,
    /// `P0128` thermostat stuck open with coolant drop under cruise airflow.
    P0128Thermostat,
    /// `P0562` charging voltage sag below 12.4 V while running.
    P0562LowVoltage,
    /// `P0087` fuel rail pressure sag under load with elevated STFT.
    P0087LowRailPressure,
    /// `P2135` dual throttle sensor track divergence > 5%.
    P2135ThrottleCorrelation,
}

impl SyntheticFaultKind {
    /// All built-in synthetic fault kinds in display order.
    pub const ALL: &'static [Self] = &[
        Self::P0171LeanIdle,
        Self::P0172RichMixture,
        Self::P0299Underboost,
        Self::P0300Misfire,
        Self::P0420Catalyst,
        Self::P0128Thermostat,
        Self::P0562LowVoltage,
        Self::P0087LowRailPressure,
        Self::P2135ThrottleCorrelation,
    ];

    /// Canonical 5-character DTC code for this synthetic fault.
    #[must_use]
    pub const fn dtc_code(self) -> &'static str {
        match self {
            Self::P0171LeanIdle => "P0171",
            Self::P0172RichMixture => "P0172",
            Self::P0299Underboost => "P0299",
            Self::P0300Misfire => "P0300",
            Self::P0420Catalyst => "P0420",
            Self::P0128Thermostat => "P0128",
            Self::P0562LowVoltage => "P0562",
            Self::P0087LowRailPressure => "P0087",
            Self::P2135ThrottleCorrelation => "P2135",
        }
    }

    /// Plain-language display label for UI dropdowns.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::P0171LeanIdle => "P0171 | Lean Idle Vacuum Leak",
            Self::P0172RichMixture => "P0172 | Rich Fuel Mixture",
            Self::P0299Underboost => "P0299 | Turbocharger Underboost",
            Self::P0300Misfire => "P0300 | Engine Misfire",
            Self::P0420Catalyst => "P0420 | Catalyst Efficiency",
            Self::P0128Thermostat => "P0128 | Stuck-Open Thermostat",
            Self::P0562LowVoltage => "P0562 | Low Charging Voltage",
            Self::P0087LowRailPressure => "P0087 | Low Fuel Rail Pressure",
            Self::P2135ThrottleCorrelation => "P2135 | Throttle Sensor Correlation",
        }
    }

    /// Parses a code or key string such as `"P0171"` or `"p0299"` into a [`SyntheticFaultKind`].
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_uppercase().as_str() {
            "P0171" | "P0171_LEAN_IDLE" => Some(Self::P0171LeanIdle),
            "P0172" | "P0172_RICH_MIXTURE" => Some(Self::P0172RichMixture),
            "P0299" | "P0299_UNDERBOOST" => Some(Self::P0299Underboost),
            "P0300" | "P0300_MISFIRE" => Some(Self::P0300Misfire),
            "P0420" | "P0420_CATALYST" => Some(Self::P0420Catalyst),
            "P0128" | "P0128_THERMOSTAT" => Some(Self::P0128Thermostat),
            "P0562" | "P0562_LOW_VOLTAGE" => Some(Self::P0562LowVoltage),
            "P0087" | "P0087_LOW_RAIL_PRESSURE" => Some(Self::P0087LowRailPressure),
            "P2135" | "P2135_THROTTLE_CORRELATION" => Some(Self::P2135ThrottleCorrelation),
            _ => None,
        }
    }
}

fn channel_const(name: &str, unit: &str, val: &str, n: usize) -> DraftChannel {
    DraftChannel {
        name: name.to_owned(),
        unit: unit.to_owned(),
        values: vec![val.to_owned(); n],
    }
}

fn channel_step(name: &str, unit: &str, normal: &str, fault: &str, n: usize) -> DraftChannel {
    DraftChannel {
        name: name.to_owned(),
        unit: unit.to_owned(),
        values: (0..n)
            .map(|i| if (6..12).contains(&i) { fault } else { normal }.to_owned())
            .collect(),
    }
}

/// Builds a deterministic [`TcDraftSpec`] for the requested synthetic fault.
///
/// Includes a normal driving baseline, an injected causal fault window
/// guaranteed to trip `evaluate_dtc`, and a clean recovery tail.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "deterministic synthetic waveform tables for 9 fault templates"
)]
pub fn synthesize_fault_draft(kind: SyntheticFaultKind) -> TcDraftSpec {
    let n = 18usize;
    let is_fault = |i: usize| (6..12).contains(&i);

    let channels = match kind {
        SyntheticFaultKind::P0171LeanIdle => vec![
            channel_step("Engine RPM", "rpm", "2100", "740", n),
            channel_step("Intake MAP", "kPa", "58.0", "36.5", n),
            channel_step("Short Term Fuel Trim", "%", "1.2", "12.8", n),
            channel_step("Long Term Fuel Trim", "%", "1.5", "6.2", n),
            channel_const("Fuel System Status", "", "CL", n),
        ],
        SyntheticFaultKind::P0172RichMixture => vec![
            channel_const("Engine RPM", "rpm", "1650", n),
            channel_step("Short Term Fuel Trim", "%", "-0.8", "-12.5", n),
            channel_step("Long Term Fuel Trim", "%", "-1.0", "-6.5", n),
            channel_const("Fuel System Status", "", "CL", n),
        ],
        SyntheticFaultKind::P0299Underboost => vec![
            channel_step("Engine RPM", "rpm", "1850", "3400", n),
            channel_step("Throttle Position", "%", "24.0", "86.0", n),
            channel_const("Barometric Pressure", "kPa", "100.0", n),
            channel_step("Intake MAP", "kPa", "62.0", "107.0", n),
            channel_step("Target Boost Pressure", "kPa", "95.0", "175.0", n),
        ],
        SyntheticFaultKind::P0300Misfire => vec![
            DraftChannel {
                name: "Engine RPM".to_owned(),
                unit: "rpm".to_owned(),
                values: (0..n)
                    .map(|i| {
                        if is_fault(i) && i % 2 == 1 {
                            "1820"
                        } else {
                            "2050"
                        }
                        .to_owned()
                    })
                    .collect(),
            },
            DraftChannel {
                name: "Misfire Counter".to_owned(),
                unit: "count".to_owned(),
                values: (0..n)
                    .map(|i| {
                        if i < 6 {
                            "0".to_owned()
                        } else if i < 12 {
                            format!("{}", (i - 5) * 3)
                        } else {
                            "18".to_owned()
                        }
                    })
                    .collect(),
            },
            channel_const("Throttle Position", "%", "28.0", n),
        ],
        SyntheticFaultKind::P0420Catalyst => vec![
            channel_const("Engine RPM", "rpm", "2200", n),
            channel_const("Engine Coolant Temp", "C", "90.0", n),
            DraftChannel {
                name: "Upstream O2 B1S1".to_owned(),
                unit: "V".to_owned(),
                values: (0..n)
                    .map(|i| if i % 2 == 0 { "0.14" } else { "0.82" }.to_owned())
                    .collect(),
            },
            DraftChannel {
                name: "Downstream O2 B1S2".to_owned(),
                unit: "V".to_owned(),
                values: (0..n)
                    .map(|i| {
                        if is_fault(i) {
                            if i % 2 == 0 { "0.16" } else { "0.78" }
                        } else {
                            "0.68"
                        }
                        .to_owned()
                    })
                    .collect(),
            },
        ],
        SyntheticFaultKind::P0128Thermostat => vec![
            channel_const("Engine RPM", "rpm", "2400", n),
            channel_const("Vehicle Speed", "km/h", "100", n),
            DraftChannel {
                name: "Engine Coolant Temp".to_owned(),
                unit: "C".to_owned(),
                values: (0..n)
                    .map(|i| {
                        if i < 6 {
                            "86.0"
                        } else if is_fault(i) {
                            "72.0"
                        } else {
                            "84.0"
                        }
                        .to_owned()
                    })
                    .collect(),
            },
        ],
        SyntheticFaultKind::P0562LowVoltage => vec![
            channel_const("Engine RPM", "rpm", "1800", n),
            channel_step("Control Module Voltage", "V", "14.15", "11.65", n),
        ],
        SyntheticFaultKind::P0087LowRailPressure => vec![
            channel_step("Engine RPM", "rpm", "1900", "3600", n),
            channel_step("Fuel Rail Pressure", "kPa", "11500", "4200", n),
            channel_step("Short Term Fuel Trim", "%", "1.0", "16.5", n),
        ],
        SyntheticFaultKind::P2135ThrottleCorrelation => vec![
            channel_const("Engine RPM", "rpm", "1950", n),
            channel_step("Throttle Sensor A", "%", "22.0", "44.0", n),
            channel_step("Throttle Sensor B", "%", "22.1", "31.5", n),
        ],
    };

    TcDraftSpec {
        magic: "LSX9".to_owned(),
        dongle_serial: "0000000000000000".to_owned(),
        vin: String::new(),
        channels,
    }
}
