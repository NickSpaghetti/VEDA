//! Shared pure-Rust OBD-II sensor and diagnostic pattern glossary.
//!
//! Provides MIT-safe, dual-register (Plain English with zero abbreviations and
//! Shop Tech) explanations shared across `veda-web`, `veda-tui`, and `veda-cli`.
//! Explicitly separates **universal physics/standards** from **build-dependent**
//! ranges so stock and modified/tuned vehicles are both explained honestly.

use serde::{Deserialize, Serialize};

/// Whether a sensor's reference range is universal across gas engines or
/// depends on vehicle architecture and tuning (injectors, turbo, fuel type).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RangeScope {
    /// Governed by universal physics or SAE OBD-II stoichiometric standards.
    Universal,
    /// Varies by engine architecture, fuel type, or aftermarket tuning.
    BuildDependent,
}

impl RangeScope {
    /// Human-readable badge label for UI cards.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Universal => "Universal standard",
            Self::BuildDependent => "Build-dependent",
        }
    }
}

/// One diagnostic sensor reference entry shared across Web, TUI, and CLI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SensorGlossaryEntry {
    /// Stable lowercase identifier (e.g. `"total_trim"`, `"map"`).
    pub id: &'static str,
    /// Plain English name (zero abbreviations).
    pub name_plain: &'static str,
    /// Shop-technician name.
    pub name_technical: &'static str,
    /// Typical physical unit label.
    pub unit_hint: &'static str,
    /// Whether normal ranges are universal or depend on vehicle build/tune.
    pub scope: RangeScope,
    /// Human-readable scope badge.
    pub scope_label: &'static str,
    /// One-sentence Plain English explanation of what the sensor measures.
    pub what_it_measures_plain: &'static str,
    /// Concise Shop Tech explanation.
    pub what_it_measures_technical: &'static str,
    /// Plain English normal-range guidance (honest about build variance).
    pub normal_range_plain: &'static str,
    /// Shop Tech normal-range guidance.
    pub normal_range_technical: &'static str,
    /// Plain English explanation of too high vs. too low readings.
    pub high_vs_low_plain: &'static str,
    /// Shop Tech explanation of high vs. low readings.
    pub high_vs_low_technical: &'static str,
    /// Lowercase channel ID/label substrings matched by [`lookup_sensor`].
    #[serde(skip_serializing)]
    pub aliases: &'static [&'static str],
}

/// One classic multi-sensor diagnostic pattern cheat card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiagnosticPatternEntry {
    /// Stable lowercase identifier.
    pub id: &'static str,
    /// Plain English pattern title (zero abbreviations).
    pub title_plain: &'static str,
    /// Shop Tech pattern title.
    pub title_technical: &'static str,
    /// Plain English description of what the graph shape looks like.
    pub signature_plain: &'static str,
    /// Shop Tech graph signature.
    pub signature_technical: &'static str,
    /// Plain English next verification step.
    pub what_to_check_plain: &'static str,
    /// Shop Tech next verification step.
    pub what_to_check_technical: &'static str,
    /// Key sensor names involved in this pattern.
    pub sensors: &'static [&'static str],
}

const SENSORS: &[SensorGlossaryEntry] = &[
    SensorGlossaryEntry {
        id: "total_trim",
        name_plain: "Total Fuel Adjustment",
        name_technical: "Total Fuel Trim (STFT + LTFT)",
        unit_hint: "%",
        scope: RangeScope::Universal,
        scope_label: "Universal standard",
        what_it_measures_plain: "Combined percentage of extra or reduced fuel the engine computer is commanding to keep combustion balanced.",
        what_it_measures_technical: "Sum of Short-Term and Long-Term Fuel Trim corrections during closed-loop fuel control.",
        normal_range_plain: "Within plus or minus 5 percent on a healthy, well-tuned engine (plus or minus 10 percent is watch territory).",
        normal_range_technical: "-5% to +5% healthy; +/-10% watch; sustained >= +/-15% typically sets P0171/P0172.",
        high_vs_low_plain: "High positive means the computer is adding fuel (air leak or weak fuel delivery). High negative means it is pulling fuel back (excess fuel or biased airflow reading).",
        high_vs_low_technical: "Positive = lean compensation (vacuum leak, low fuel pressure, MAF under-read). Negative = rich compensation (leaking injector, stuck purge, MAF over-read).",
        aliases: &["total_trim", "total fuel trim", "total_fuel_trim"],
    },
    SensorGlossaryEntry {
        id: "stft",
        name_plain: "Immediate Fuel Adjustment",
        name_technical: "Short-Term Fuel Trim (STFT)",
        unit_hint: "%",
        scope: RangeScope::Universal,
        scope_label: "Universal standard",
        what_it_measures_plain: "Instant second-by-second fuel correction based on live exhaust oxygen readings.",
        what_it_measures_technical: "Fast closed-loop feedback correction driven by the upstream O2 / wideband sensor.",
        normal_range_plain: "Hovering near 0 percent (typically within plus or minus 5 percent at steady idle and cruise).",
        normal_range_technical: "-5% to +5% around 0% in steady closed loop.",
        high_vs_low_plain: "Sudden positive spikes show a momentary lean event; sustained spikes soon transfer into Long-Term Fuel Adjustment.",
        high_vs_low_technical: "Rapid positive swing = acute lean event; rapid negative swing = acute rich event (e.g. purge opening).",
        aliases: &[
            "stft",
            "short term fuel trim",
            "short_term_fuel_trim",
            "short-term fuel trim",
        ],
    },
    SensorGlossaryEntry {
        id: "ltft",
        name_plain: "Learned Fuel Adjustment",
        name_technical: "Long-Term Fuel Trim (LTFT)",
        unit_hint: "%",
        scope: RangeScope::Universal,
        scope_label: "Universal standard",
        what_it_measures_plain: "Persistent fuel offset the engine computer has learned over multiple drives to compensate for ongoing drift.",
        what_it_measures_technical: "Adaptive memory fuel correction learned from sustained STFT bias across load cells.",
        normal_range_plain: "Within plus or minus 5 percent on both stock and properly tuned modified engines.",
        normal_range_technical: "-5% to +5% ideal; >= +15% or <= -15% indicates persistent fueling or airflow error.",
        high_vs_low_plain: "High positive at idle that drops near zero under load strongly points to an unmetered air leak.",
        high_vs_low_technical: "High positive at idle decaying under load = vacuum leak; rising with load = fuel delivery or MAF scaling error.",
        aliases: &[
            "ltft",
            "long term fuel trim",
            "long_term_fuel_trim",
            "long-term fuel trim",
        ],
    },
    SensorGlossaryEntry {
        id: "map",
        name_plain: "Intake Manifold Air Pressure",
        name_technical: "Manifold Absolute Pressure (MAP)",
        unit_hint: "kPa",
        scope: RangeScope::BuildDependent,
        scope_label: "Build-dependent",
        what_it_measures_plain: "Absolute air pressure inside the intake manifold behind the throttle plate.",
        what_it_measures_technical: "Absolute intake plenum pressure used for load calculation and boost measurement.",
        normal_range_plain: "Key-on engine-off must match outside air pressure (about 95 to 101 kilopascals at sea level). Warm idle is usually 25 to 42 kilopascals. Peak pressure under acceleration depends on whether the engine is naturally aspirated or turbocharged.",
        normal_range_technical: "KOEO = Baro (+/-3 kPa); warm idle ~25-42 kPa; NA WOT ~Baro; boosted WOT depends on tune target.",
        high_vs_low_plain: "Higher than normal idle pressure can mean a vacuum leak, high engine load, or low compression. Lower than expected peak pressure on a turbo engine points to a boost leak or wastegate issue.",
        high_vs_low_technical: "Elevated idle MAP = vacuum leak or mechanical load; lagging MAP - Baro under WOT = underboost / charge-pipe leak.",
        aliases: &[
            "intake manifold absolute pressure",
            "intake_map",
            "intake map",
            "map_kpa",
            "map",
        ],
    },
    SensorGlossaryEntry {
        id: "baro",
        name_plain: "Outside Air Pressure",
        name_technical: "Barometric Pressure (Baro)",
        unit_hint: "kPa",
        scope: RangeScope::Universal,
        scope_label: "Universal standard",
        what_it_measures_plain: "Ambient atmospheric air pressure used as the zero-boost reference baseline.",
        what_it_measures_technical: "Ambient atmospheric pressure reference for altitude compensation and gauge boost (MAP - Baro).",
        normal_range_plain: "About 101 kilopascals at sea level, dropping roughly 11 kilopascals per 1,000 meters of elevation. Should stay steady during a drive.",
        normal_range_technical: "~101.3 kPa at sea level (~84 kPa at 1,600 m); must match KOEO MAP within 3-5 kPa.",
        high_vs_low_plain: "If key-on intake pressure disagrees with outside air pressure by more than 5 kilopascals, one of the two pressure sensors is biased.",
        high_vs_low_technical: "KOEO |MAP - Baro| > 5 kPa indicates MAP or Baro sensor bias / wiring fault.",
        aliases: &["baro", "barometric"],
    },
    SensorGlossaryEntry {
        id: "maf",
        name_plain: "Intake Airflow Rate",
        name_technical: "Mass Air Flow (MAF)",
        unit_hint: "g/s",
        scope: RangeScope::BuildDependent,
        scope_label: "Build-dependent",
        what_it_measures_plain: "Weight of air entering the engine every second through the intake duct.",
        what_it_measures_technical: "Direct intake air mass rate measured by the hot-wire or hot-film MAF element.",
        normal_range_plain: "Scales with engine size: warm idle is roughly 1 gram per second per liter of engine displacement (for example about 2 grams per second on a 2.0-liter engine). Peak airflow depends on engine size and boost.",
        normal_range_technical: "~1.0 g/s per liter displacement at warm idle; smooth rise with RPM and throttle.",
        high_vs_low_plain: "Reading too low at idle or cruise can indicate an air leak after the sensor or a dirty sensor element, forcing positive fuel trims.",
        high_vs_low_technical: "Under-reading MAF = dirty element or post-MAF intake leak (+fuel trims); flatlined signal = circuit fault.",
        aliases: &["maf", "mass air flow", "mass airflow", "airflow"],
    },
    SensorGlossaryEntry {
        id: "lambda",
        name_plain: "Exhaust Fuel-to-Air Balance (Lambda)",
        name_technical: "Equivalence Ratio (Lambda / Wideband O2)",
        unit_hint: "lambda",
        scope: RangeScope::Universal,
        scope_label: "Universal standard",
        what_it_measures_plain: "Fuel-independent ratio of actual air-to-fuel mixture compared to ideal balanced combustion (1.00 works identically on pump gasoline and ethanol blends).",
        what_it_measures_technical: "Normalized air-fuel equivalence ratio (1.00 = stoich regardless of pump gas vs. E85).",
        normal_range_plain: "Near 1.00 at steady idle and cruise on every car. Under heavy acceleration or boost, engines intentionally run richer (commonly 0.78 to 0.86 on turbocharged builds) to protect internal parts.",
        normal_range_technical: "~1.00 in closed-loop idle/cruise; ~0.82-0.88 NA WOT; ~0.76-0.83 boosted WOT (tune-dependent).",
        high_vs_low_plain: "Above 1.00 under heavy load or boost is dangerously lean. Below 0.75 at steady cruise is excessively rich.",
        high_vs_low_technical: ">1.00 under load = lean misfire/detonation risk; <0.75 in cruise = rich fault.",
        aliases: &[
            "lambda",
            "equivalence ratio",
            "afr",
            "o2 b1s1",
            "o2_b1s1",
            "bank 1 sensor 1",
        ],
    },
    SensorGlossaryEntry {
        id: "o2_downstream",
        name_plain: "Rear Exhaust Oxygen Sensor",
        name_technical: "Downstream O2 Sensor (B1S2)",
        unit_hint: "V",
        scope: RangeScope::Universal,
        scope_label: "Universal standard",
        what_it_measures_plain: "Oxygen level after the catalytic converter to verify the converter is storing and cleaning exhaust gases.",
        what_it_measures_technical: "Post-catalyst narrowband O2 voltage used to monitor catalyst oxygen storage capacity.",
        normal_range_plain: "Steady around 0.6 to 0.8 volts during warm steady cruising, with very little up-and-down swinging.",
        normal_range_technical: "Relatively steady ~0.60-0.80 V during warm steady cruise (minimal switching).",
        high_vs_low_plain: "If it swings rapidly up and down like the front sensor during warm cruise, the catalytic converter is no longer storing oxygen effectively.",
        high_vs_low_technical: "Peak-to-peak swings >= 0.35 V mirroring B1S1 during warm cruise = catalyst efficiency loss (P0420/P0430).",
        aliases: &[
            "o2 b1s2",
            "o2_b1s2",
            "o2s2",
            "downstream o2",
            "bank 1 sensor 2",
        ],
    },
    SensorGlossaryEntry {
        id: "frp",
        name_plain: "Fuel Rail Pressure",
        name_technical: "Fuel Rail Pressure (FRP)",
        unit_hint: "kPa",
        scope: RangeScope::BuildDependent,
        scope_label: "Build-dependent",
        what_it_measures_plain: "Pressure of the fuel feeding the injectors.",
        what_it_measures_technical: "Fuel pressure at the rail (low-pressure PFI or high-pressure GDI rail).",
        normal_range_plain: "Depends strongly on fuel system design: port-injected engines typically run 250 to 450 kilopascals (rising 1-to-1 with boost on turbo builds), while direct-injected engines run 3,000 to 20,000+ kilopascals.",
        normal_range_technical: "PFI ~250-450 kPa (+1:1 with boost on rising-rate FPR); GDI ~3,000-20,000+ kPa. Focus on stability vs. target/baseline.",
        high_vs_low_plain: "A sharp pressure drop while accelerating points to a weak fuel pump, clogged filter, or failing pressure regulator.",
        high_vs_low_technical: "Pressure sag >= 25% under load (or dropping differential = FRP - (Base + Boost)) = fuel supply starvation (P0087).",
        aliases: &["fuel rail", "frp", "rail pressure", "fuel_rail_pressure"],
    },
    SensorGlossaryEntry {
        id: "ect",
        name_plain: "Engine Coolant Temperature",
        name_technical: "Engine Coolant Temperature (ECT)",
        unit_hint: "C",
        scope: RangeScope::Universal,
        scope_label: "Universal standard",
        what_it_measures_plain: "Operating temperature of the liquid cooling the engine block and cylinder head.",
        what_it_measures_technical: "Coolant thermistor temperature governing warm-up enrichment, fan control, and closed-loop entry.",
        normal_range_plain: "Should match outside air temperature after an overnight cold soak, then climb smoothly to roughly 85 to 105 degrees Celsius (some modern engines target up to 110 degrees at light cruise).",
        normal_range_technical: "Cold soak = Ambient (+/-5 C); warm operating ~85-105 C (some OEMs up to 110 C at light cruise).",
        high_vs_low_plain: "Staying below 80 degrees after several minutes of driving or cooling down on the highway points to a thermostat stuck open. Climbing above 112 degrees signals overheating.",
        high_vs_low_technical: "Slow warm-up or >= 6 C drop under cruise airflow = stuck-open thermostat (P0128); >112 C = cooling system fault.",
        aliases: &["coolant", "ect", "engine coolant"],
    },
    SensorGlossaryEntry {
        id: "iat",
        name_plain: "Intake Air Temperature",
        name_technical: "Intake Air Temperature (IAT)",
        unit_hint: "C",
        scope: RangeScope::Universal,
        scope_label: "Universal standard",
        what_it_measures_plain: "Temperature of the air entering the engine so the computer can calculate air density.",
        what_it_measures_technical: "Intake air thermistor reading used in speed-density and timing compensation.",
        normal_range_plain: "Close to outside air temperature on a cold start, rising moderately from engine-bay heat soak at idle and cooling down while moving.",
        normal_range_technical: "Cold KOEO ~= Ambient (+/-5 C); heat-soaks at idle, drops toward ambient + 5-15 C in cruise.",
        high_vs_low_plain: "Extremely high temperatures under boost can signal an undersized or heat-soaked intercooler, causing the computer to pull back power.",
        high_vs_low_technical: "High IAT under boost triggers timing retard; fixed -40 C or +140 C = open/shorted sensor circuit.",
        aliases: &["intake air temp", "iat"],
    },
    SensorGlossaryEntry {
        id: "evap_purge",
        name_plain: "Fuel Vapor Purge Valve Command",
        name_technical: "EVAP Purge Solenoid Duty (%)",
        unit_hint: "%",
        scope: RangeScope::Universal,
        scope_label: "Universal standard",
        what_it_measures_plain: "How far the computer is opening the valve that draws stored fuel tank vapors into the engine to be burned.",
        what_it_measures_technical: "Commanded duty cycle of the evaporative emission canister purge solenoid.",
        normal_range_plain: "0 percent at cold start and key-on, cycling smoothly during warm idle and cruising.",
        normal_range_technical: "0% cold/KOEO; modulated 0-100% during warm closed-loop operation.",
        high_vs_low_plain: "Useful for ruling out vapor leaks: if fuel trim is still very high when purge command is 0 percent, a stuck-open purge valve is not the only problem.",
        high_vs_low_technical: "Compare total fuel trim with purge == 0% vs. purge > 5% to isolate EVAP-induced rich/lean shifts.",
        aliases: &["evap", "purge"],
    },
    SensorGlossaryEntry {
        id: "tps",
        name_plain: "Throttle Opening",
        name_technical: "Throttle Position Sensor (TPS)",
        unit_hint: "%",
        scope: RangeScope::Universal,
        scope_label: "Universal standard",
        what_it_measures_plain: "How far open the intake throttle blade is in response to the accelerator pedal.",
        what_it_measures_technical: "Relative or absolute throttle plate opening percentage.",
        normal_range_plain: "Low and steady at idle (often 2 to 18 percent depending on sensor scaling), rising smoothly without dropouts as you press the pedal.",
        normal_range_technical: "Smooth monotonic response from idle baseline to WOT (~80-100% absolute).",
        high_vs_low_plain: "Sudden dropouts or disagreement between dual throttle sensors can trigger reduced-power safety mode.",
        high_vs_low_technical: "Track A/B divergence > 5% sets P2135 and limp mode.",
        aliases: &["throttle", "tps", "pedal"],
    },
    SensorGlossaryEntry {
        id: "rpm",
        name_plain: "Engine Speed",
        name_technical: "Engine RPM",
        unit_hint: "rpm",
        scope: RangeScope::BuildDependent,
        scope_label: "Build-dependent",
        what_it_measures_plain: "How fast the engine crankshaft is spinning in revolutions per minute.",
        what_it_measures_technical: "Crankshaft rotational speed derived from the CKP sensor.",
        normal_range_plain: "0 when key-on engine-off; typically 600 to 900 at warm idle (higher during cold start), with redline depending on the specific engine.",
        normal_range_technical: "0 RPM at KOEO; ~600-900 RPM warm idle (engine-dependent); steady without sudden drops.",
        high_vs_low_plain: "Sudden sharp dips during steady throttle can indicate a cylinder misfire or crank sensor dropout.",
        high_vs_low_technical: "Sharp RPM drop >= 120 RPM at steady throttle correlates with misfire events.",
        aliases: &["engine rpm", "engine_rpm", "engine speed", "rpm"],
    },
    SensorGlossaryEntry {
        id: "timing",
        name_plain: "Spark Ignition Timing",
        name_technical: "Ignition Timing Advance",
        unit_hint: "deg",
        scope: RangeScope::BuildDependent,
        scope_label: "Build-dependent",
        what_it_measures_plain: "How many degrees before top dead center the spark plug fires to ignite the air-fuel mixture.",
        what_it_measures_technical: "Spark advance before top dead center (BTDC) after knock and temperature modifiers.",
        normal_range_plain: "Varies widely by engine, fuel octane, and boost level (commonly 5 to 20 degrees at idle, higher at light cruise, and lower under high boost).",
        normal_range_technical: "Build/fuel-dependent: higher at light cruise (~25-40 deg), lower under high boost; watch for abrupt knock retard.",
        high_vs_low_plain: "Sudden sharp drops in spark advance during steady acceleration usually mean the knock sensor detected detonation and pulled power for safety.",
        high_vs_low_technical: "Abrupt negative timing step under steady WOT load = active knock retard.",
        aliases: &["timing", "spark", "ignition"],
    },
    SensorGlossaryEntry {
        id: "voltage",
        name_plain: "Electrical System Voltage",
        name_technical: "Control Module / Battery Voltage (VPWR)",
        unit_hint: "V",
        scope: RangeScope::Universal,
        scope_label: "Universal standard",
        what_it_measures_plain: "Power supply voltage from the battery and alternator feeding the engine computer and sensors.",
        what_it_measures_technical: "System bus voltage at the ECU.",
        normal_range_plain: "About 12.2 to 12.8 volts with the engine off, and 13.2 to 14.8 volts while running (smart charging systems may briefly dip near 12.6 volts while coasting).",
        normal_range_technical: "12.2-12.8 V KOEO; 13.2-14.8 V running (smart alternators may float ~12.6 V on decel).",
        high_vs_low_plain: "Dropping below 12.4 volts while running points to a weak alternator, slipping belt, or poor ground connection. Above 15.2 volts indicates overcharging.",
        high_vs_low_technical: "<12.4 V with RPM > 500 = charging fault (P0562); >15.2 V = regulator overcharge.",
        aliases: &["voltage", "battery", "vpwr"],
    },
    SensorGlossaryEntry {
        id: "idc",
        name_plain: "Fuel Injector Workload",
        name_technical: "Injector Duty Cycle (IDC)",
        unit_hint: "%",
        scope: RangeScope::Universal,
        scope_label: "Universal standard",
        what_it_measures_plain: "Percentage of available engine-cycle time the fuel injectors spend sprayed open.",
        what_it_measures_technical: "Fraction of available cycle window spent pulsing the injectors open.",
        normal_range_plain: "Below 80 to 85 percent at maximum acceleration on any stock or modified build.",
        normal_range_technical: "<= 80-85% ceiling at peak RPM/load across all injector sizes.",
        high_vs_low_plain: "Exceeding 85 to 90 percent means the injectors are nearly maxed out and cannot safely supply more fuel.",
        high_vs_low_technical: ">85-90% = injector capacity limit reached; risk of lean condition at high RPM.",
        aliases: &["injector duty", "idc", "duty cycle"],
    },
];

const PATTERNS: &[DiagnosticPatternEntry] = &[
    DiagnosticPatternEntry {
        id: "vacuum_leak_curve",
        title_plain: "Unmeasured Air Leak (Vacuum Leak) Curve",
        title_technical: "Idle-High / Load-Low Positive Trim Decay",
        signature_plain: "Total fuel adjustment is very high positive at idle (often +15 to +30 percent) and drops steadily toward 0 percent as engine load or boost increases.",
        signature_technical: "High positive STFT+LTFT in low-airflow/vacuum cells decaying toward 0% as MAP approaches/exceeds Baro.",
        what_to_check_plain: "Smoke-test intake hoses, vacuum lines, crankcase ventilation hoses, intake gaskets, and charge pipes.",
        what_to_check_technical: "Smoke-test post-MAF intake tract, PCV hoses, brake booster line, and manifold gaskets.",
        sensors: &["Total Fuel Trim", "Intake MAP", "Engine RPM"],
    },
    DiagnosticPatternEntry {
        id: "fuel_starvation_curve",
        title_plain: "Weak Fuel Delivery or Under-Reading Airflow",
        title_technical: "Load-Rising Positive Trim Curve",
        signature_plain: "Fuel adjustment looks nearly normal at idle, then climbs sharply positive as you accelerate harder.",
        signature_technical: "Near-0% trim at idle climbing strongly positive with RPM*MAP load, often alongside sagging FRP.",
        what_to_check_plain: "Check fuel rail pressure stability under load, fuel filter restriction, fuel pump health, and mass airflow sensor cleanliness.",
        what_to_check_technical: "Verify FRP vs. load/target, fuel pump voltage/flow, and MAF calibration.",
        sensors: &["Total Fuel Trim", "Fuel Rail Pressure", "Mass Air Flow"],
    },
    DiagnosticPatternEntry {
        id: "koeo_parity",
        title_plain: "Key-On Engine-Off Sensor Sanity Check",
        title_technical: "KOEO MAP vs. Baro & Cold Thermal Parity",
        signature_plain: "Before starting the engine, intake pressure must match outside air pressure, and after an overnight soak coolant and intake air temperatures must match outside air.",
        signature_technical: "With RPM == 0: |MAP - Baro| <= 3-5 kPa and cold |ECT - Ambient| <= 5 C.",
        what_to_check_plain: "If readings disagree while the engine is off, suspect a biased sensor, bad ground, or wiring resistance before replacing mechanical parts.",
        what_to_check_technical: "Check 5V sensor reference, sensor ground offset, and MAP/Baro scaling before mechanical teardown.",
        sensors: &["Intake MAP", "Barometric Pressure", "Coolant Temperature"],
    },
    DiagnosticPatternEntry {
        id: "evap_rule_out",
        title_plain: "Ruling Out a Stuck Fuel Vapor Purge Valve",
        title_technical: "EVAP Purge-Off vs. Purge-Active Trim Split",
        signature_plain: "Compare fuel adjustment when the vapor purge valve is 0 percent closed versus when it is actively open.",
        signature_technical: "Split closed-loop Total Trim by EVAP purge == 0% vs. > 5%.",
        what_to_check_plain: "If fuel adjustment stays heavily positive even when purge is 0 percent closed, a leaking purge valve is not the only cause.",
        what_to_check_technical: "Persistent high trim at 0% purge rules out commanded purge as sole cause; test purge solenoid seal mechanically if needed.",
        sensors: &["EVAP Purge", "Total Fuel Trim"],
    },
    DiagnosticPatternEntry {
        id: "rising_rate_fpr",
        title_plain: "Turbocharged 1-to-1 Fuel Pressure Check",
        title_technical: "Boost-Referenced Fuel Pressure Differential",
        signature_plain: "On port-injected turbocharged engines with a boost-referenced regulator, fuel pressure must rise 1 unit for every 1 unit of boost pressure.",
        signature_technical: "Differential = FRP - (Base_FRP + Boost) must stay flat across WOT pulls.",
        what_to_check_plain: "If fuel pressure flattens out or sags while boost climbs, stop pushing boost and inspect the fuel pump, wiring, and regulator reference line.",
        what_to_check_technical: "Falling differential pressure under boost indicates fuel pump flow limit, voltage drop, or leaking FPR reference hose.",
        sensors: &["Fuel Rail Pressure", "Intake MAP", "Lambda"],
    },
    DiagnosticPatternEntry {
        id: "lambda_vs_afr",
        title_plain: "Why Lambda Works on Both Pump Gas and Ethanol Blends",
        title_technical: "Fuel-Agnostic Lambda vs. Stoichiometric AFR",
        signature_plain: "Balanced combustion is always 1.00 Lambda whether the tank holds pump gasoline or E85 ethanol, while raw air-fuel ratio numbers shift dramatically between fuels.",
        signature_technical: "1.00 lambda = 14.7 AFR (E0), 14.1 (E10), 9.8 (E85); WOT boosted target ~0.78-0.82 lambda stays intuitive across fuels.",
        what_to_check_plain: "Use Lambda to compare mixture safety across different cars and fuels; expect near 1.00 at cruise and richer (below 0.86) under heavy boost.",
        what_to_check_technical: "Evaluate measured lambda against target lambda rather than comparing raw AFR across fuel blends.",
        sensors: &["Lambda", "Intake MAP", "Total Fuel Trim"],
    },
];

/// Returns all built-in diagnostic sensor glossary entries.
#[must_use]
pub const fn all_sensors() -> &'static [SensorGlossaryEntry] {
    SENSORS
}

/// Returns all built-in classic diagnostic pattern cheat cards.
#[must_use]
pub const fn all_patterns() -> &'static [DiagnosticPatternEntry] {
    PATTERNS
}

/// Looks up the best matching [`SensorGlossaryEntry`] for a channel ID or
/// human-readable channel label (case-insensitive, zero regex).
#[must_use]
pub fn lookup_sensor(channel_id_or_label: &str) -> Option<&'static SensorGlossaryEntry> {
    let needle = channel_id_or_label.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return None;
    }

    // Prefer exact ID or exact alias match first.
    if let Some(exact) = SENSORS
        .iter()
        .find(|s| s.id == needle || s.aliases.iter().any(|a| *a == needle))
    {
        return Some(exact);
    }

    // Then longest matching alias substring so "intake manifold absolute pressure"
    // or "short term fuel trim" beats shorter generic tokens.
    let mut best: Option<(usize, &'static SensorGlossaryEntry)> = None;
    for entry in SENSORS {
        for alias in entry.aliases {
            if needle.contains(alias) {
                let len = alias.len();
                if best.is_none_or(|(best_len, _)| len > best_len) {
                    best = Some((len, entry));
                }
            }
        }
    }
    best.map(|(_, entry)| entry)
}

/// Searches both sensors and diagnostic patterns by keyword (case-insensitive, zero regex).
#[must_use]
pub fn search_glossary(
    query: &str,
) -> (
    Vec<&'static SensorGlossaryEntry>,
    Vec<&'static DiagnosticPatternEntry>,
) {
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return (SENSORS.iter().collect(), PATTERNS.iter().collect());
    }

    let sensors = SENSORS
        .iter()
        .filter(|s| {
            s.id.contains(&needle)
                || s.name_plain.to_ascii_lowercase().contains(&needle)
                || s.name_technical.to_ascii_lowercase().contains(&needle)
                || s.what_it_measures_plain
                    .to_ascii_lowercase()
                    .contains(&needle)
                || s.what_it_measures_technical
                    .to_ascii_lowercase()
                    .contains(&needle)
                || s.normal_range_plain.to_ascii_lowercase().contains(&needle)
                || s.high_vs_low_plain.to_ascii_lowercase().contains(&needle)
                || s.aliases.iter().any(|a| a.contains(&needle))
        })
        .collect();

    let patterns = PATTERNS
        .iter()
        .filter(|p| {
            p.id.contains(&needle)
                || p.title_plain.to_ascii_lowercase().contains(&needle)
                || p.title_technical.to_ascii_lowercase().contains(&needle)
                || p.signature_plain.to_ascii_lowercase().contains(&needle)
                || p.signature_technical.to_ascii_lowercase().contains(&needle)
                || p.what_to_check_plain.to_ascii_lowercase().contains(&needle)
        })
        .collect();

    (sensors, patterns)
}
