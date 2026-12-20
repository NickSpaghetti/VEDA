//! Clean-room catalog of 10 OBD-II automotive archetype wiring schematics.
//!
//! Each circuit uses orthogonal 680 by 380 SVG coordinates with non-overlapping
//! component housings, wire traces, wire labels, and probe pins.

use super::{
    ComponentKind, SchematicComponent, SchematicDiagram, SchematicFaultOutcome, SchematicPin,
    SchematicSummary, SchematicWire, WaveformKind, WireRole,
};

const VIEW_BOX_W: i32 = 680;
const VIEW_BOX_H: i32 = 380;

/// Returns all 10 clean-room OBD-II archetype wiring schematics in catalog order.
#[must_use]
pub fn all_schematics() -> Vec<SchematicDiagram> {
    vec![
        build_5v_3wire(),
        build_o2_narrowband(),
        build_o2_wideband(),
        build_maf_iat(),
        build_ntc_thermistor(),
        build_ckp_cmp(),
        build_smart_alternator(),
        build_can_bus(),
        build_switched_actuators(),
        build_power_ground_tree(),
    ]
}

/// Returns lightweight summary metadata for every schematic in the catalog.
#[must_use]
pub fn schematic_summaries() -> Vec<SchematicSummary> {
    all_schematics()
        .into_iter()
        .map(|diagram| SchematicSummary {
            slug: diagram.slug,
            title_plain: diagram.title_plain,
            title_technical: diagram.title_technical,
            node_ids: diagram.node_ids,
        })
        .collect()
}

/// Looks up a single schematic diagram by its canonical lowercase slug.
#[must_use]
pub fn find_schematic(slug: &str) -> Option<SchematicDiagram> {
    let key = slug.trim().to_ascii_lowercase();
    all_schematics()
        .into_iter()
        .find(|diagram| diagram.slug == key)
}

/// Maps a 3D engine-bay locator node identifier to its primary wiring schematic.
///
/// Unrecognized node identifiers fall back to the four-wire heated narrowband
/// oxygen sensor circuit.
#[must_use]
pub fn schematic_for_node(node_id: &str) -> SchematicDiagram {
    let normalized = node_id.trim().to_ascii_lowercase();
    all_schematics()
        .into_iter()
        .find(|diagram| diagram.node_ids.iter().any(|id| id == &normalized))
        .unwrap_or_else(build_o2_narrowband)
}

fn comp(
    id: &str,
    kind: ComponentKind,
    titles: (&str, &str),
    subtitles: (&str, &str),
    rect: [i32; 4],
) -> SchematicComponent {
    SchematicComponent {
        id: id.to_owned(),
        kind,
        title_plain: titles.0.to_owned(),
        title_technical: titles.1.to_owned(),
        subtitle_plain: subtitles.0.to_owned(),
        subtitle_technical: subtitles.1.to_owned(),
        x: rect[0],
        y: rect[1],
        w: rect[2],
        h: rect[3],
    }
}

fn wire(
    id: &str,
    role: WireRole,
    labels: (&str, &str),
    wire_color: &str,
    points: &[[i32; 2]],
    label_pos: [i32; 2],
) -> SchematicWire {
    SchematicWire {
        id: id.to_owned(),
        role,
        label_plain: labels.0.to_owned(),
        label_technical: labels.1.to_owned(),
        wire_color: wire_color.to_owned(),
        points: points.to_vec(),
        label_pos,
    }
}

fn pin(
    ids: (&str, &str, &str),
    labels: (&str, &str),
    pos: [i32; 2],
    specs: (&str, &str, &str),
    waveform: WaveformKind,
) -> SchematicPin {
    SchematicPin {
        id: ids.0.to_owned(),
        wire_id: ids.1.to_owned(),
        number: ids.2.to_owned(),
        label_plain: labels.0.to_owned(),
        label_technical: labels.1.to_owned(),
        x: pos[0],
        y: pos[1],
        koeo_expected: specs.0.to_owned(),
        koer_expected: specs.1.to_owned(),
        resistance_key_off: specs.2.to_owned(),
        waveform,
    }
}

fn fault(
    key: &str,
    labels: (&str, &str),
    status: (&str, &str, &str),
    guidance: (&str, &str),
    wire_and_scope: (&str, &str),
) -> SchematicFaultOutcome {
    SchematicFaultOutcome {
        key: key.to_owned(),
        label_plain: labels.0.to_owned(),
        label_technical: labels.1.to_owned(),
        status_label: status.0.to_owned(),
        status_code: status.1.to_owned(),
        badge: status.2.to_owned(),
        guidance_plain: guidance.0.to_owned(),
        guidance_technical: guidance.1.to_owned(),
        highlighted_wire_id: wire_and_scope.0.to_owned(),
        scope_mode: wire_and_scope.1.to_owned(),
    }
}

fn build_5v_3wire() -> SchematicDiagram {
    SchematicDiagram {
        slug: "5v-3wire".to_owned(),
        title_plain: "Three-Wire 5-Volt Ratiometric Sensors".to_owned(),
        title_technical: "3-Wire 5V Ratiometric Sensors (MAP / FRP / TPS)".to_owned(),
        sheet_label_plain: "SHEET 01   THREE-WIRE 5-VOLT RATIOMETRIC SENSOR CIRCUIT".to_owned(),
        sheet_label_technical: "SHEET 01   3-WIRE 5V RATIOMETRIC (MAP / FRP / TPS)".to_owned(),
        summary_plain: "Manifold Absolute Pressure, Fuel Rail Pressure, and Throttle Position sensors share a regulated 5-Volt supply and return a proportional voltage to the Engine Computer.".to_owned(),
        summary_technical: "Ratiometric 5V reference transducer architecture for MAP, FRP, and TPS channels.".to_owned(),
        node_ids: vec![
            "map-sensor".to_owned(),
            "tps-sensor".to_owned(),
            "frp-sensor".to_owned(),
            "pcv-hose".to_owned(),
        ],
        view_box_w: VIEW_BOX_W,
        view_box_h: VIEW_BOX_H,
        components: vec![
            comp("ecu", ComponentKind::Ecu, ("Engine Computer", "ECU / PCM"), ("5-Volt Regulator and Input", "5V REF + ADC Channel"), [20, 48, 164, 240]),
            comp("splice-5v", ComponentKind::Splice, ("Shared 5-Volt Splice", "Splice S104"), ("Feeds Three Sensors", "5.00V Shared Rail"), [20, 306, 164, 52]),
            comp("sensor-3w", ComponentKind::Sensor, ("Pressure or Position Sensor", "MAP / FRP / TPS Sensor"), ("Three-Pin Connector", "3-Pin Ratiometric"), [456, 56, 204, 212]),
            comp("gnd-101", ComponentKind::GroundPoint, ("Sensor Return Ground", "Ground Point G101"), ("Intake Manifold Stud", "Low-Current Return"), [456, 296, 204, 62]),
        ],
        wires: vec![
            wire("ref5v", WireRole::Ref5V, ("5.00 Volts Reference", "5.00V REF (LG/R)"), "LG/R", &[[184, 108], [456, 108]], [230, 99]),
            wire("sig", WireRole::SignalAnalog, ("0.5 to 4.5 Volts Signal", "SENS SIG 0.5-4.5V (G/Y)"), "G/Y", &[[184, 168], [456, 168]], [230, 159]),
            wire("rtn", WireRole::SensorGround, ("Sensor Ground Return", "SENS RTN <0.05V (B/L)"), "B/L", &[[184, 228], [456, 228]], [230, 219]),
            wire("bus-gnd", WireRole::ChassisGround, ("Shared Ground Tie", "G101 Bus Tie (BK)"), "BK", &[[184, 328], [456, 328]], [230, 319]),
        ],
        pins: vec![
            pin(("p1", "ref5v", "1"), ("5-Volt Reference Supply", "Pin 1 5V REF"), [456, 108], ("4.95 to 5.05 V", "4.95 to 5.05 V", "Open to ground"), WaveformKind::FlatDc),
            pin(("p2", "sig", "2"), ("Sensor Output Signal", "Pin 2 SENS SIG"), [456, 168], ("4.0 to 4.5 V atmospheric", "1.1 to 1.6 V idle vacuum", "High impedance"), WaveformKind::FlatDc),
            pin(("p3", "rtn", "3"), ("Sensor Ground Return", "Pin 3 SENS RTN"), [456, 228], ("Under 0.05 V", "Under 0.05 V", "Under 0.5 Ohms to G101"), WaveformKind::FlatDc),
        ],
        fault_outcomes: vec![
            fault("normal", ("Healthy Circuit", "Normal Operation"), ("In Spec", "OK", "5.00V Rail"), ("Reference stays locked at 5.00 Volts while the signal tracks intake vacuum or fuel pressure smoothly.", "5.00V rail steady; ratiometric output tracks manifold kPa or rail psi."), ("sig", "flat_dc")),
            fault("short_gnd", ("5-Volt Shorted to Ground", "5V REF Short to GND"), ("Stop Driving", "P0642", "0.00V Bus"), ("A ground short on the 5-Volt bus drags every shared sensor to zero Volts and can prevent starting.", "5V rail collapsed to 0.0V; unplug sensors one by one to isolate pull-down."), ("ref5v", "flat_dc")),
            fault("open_gnd", ("Open Sensor Ground", "Open Sensor Return"), ("Service Soon", "P0108", "5.00V High"), ("Without a ground return, the sensor signal floats near 5.00 Volts and falsely reports full pressure.", "Missing sensor ground biases signal to 4.95V; triggers high-input DTC."), ("rtn", "flat_dc")),
            fault("short_12v", ("Signal Shorted to Power", "Signal Short to 12V"), ("Stop Driving", "P0108", "Over-Voltage"), ("Battery voltage on the signal wire pegs the Engine Computer input and risks internal damage.", "12V backfeed on ADC input; inspect harness rub near intake bracket."), ("sig", "flat_dc")),
        ],
    }
}

fn build_o2_narrowband() -> SchematicDiagram {
    SchematicDiagram {
        slug: "o2-narrowband".to_owned(),
        title_plain: "Four-Wire Heated Narrowband Oxygen Sensor".to_owned(),
        title_technical: "4-Wire Heated Narrowband O2 Sensor (B1S1)".to_owned(),
        sheet_label_plain: "SHEET 02   FOUR-WIRE HEATED NARROWBAND OXYGEN SENSOR".to_owned(),
        sheet_label_technical: "SHEET 02   4-WIRE HEATED O2 SENSOR (B1S1)".to_owned(),
        summary_plain: "The Upstream Oxygen Sensor generates 0.1 to 0.9 Volts to guide Short-Term Fuel Trim while an internal heater brings the element to operating temperature quickly.".to_owned(),
        summary_technical: "Zirconia narrowband B1S1 switching sensor with low-side PWM heater control.".to_owned(),
        node_ids: vec![
            "b1s1-o2".to_owned(),
            "exhaust-flange".to_owned(),
            "b1s2-o2".to_owned(),
        ],
        view_box_w: VIEW_BOX_W,
        view_box_h: VIEW_BOX_H,
        components: vec![
            comp("fuse-htr", ComponentKind::Fuse, ("Heater Power Fuse", "Fuse F14 15A"), ("Switched 12-Volt Feed", "IG1 Switched B+"), [20, 44, 164, 56]),
            comp("ecu", ComponentKind::Ecu, ("Engine Computer", "ECU / PCM"), ("Heater Driver and Input", "HTR PWM + O2 ADC"), [20, 118, 164, 238]),
            comp("o2-sensor", ComponentKind::Sensor, ("Upstream Oxygen Sensor", "B1S1 Heated O2"), ("Four-Pin Connector", "4-Pin Zirconia Cell"), [456, 56, 204, 214]),
            comp("gnd-101", ComponentKind::GroundPoint, ("Sensor Reference Ground", "Ground Point G101"), ("Cylinder Head Ground", "Shielded Return"), [456, 296, 204, 60]),
        ],
        wires: vec![
            wire("pin3", WireRole::Ignition12V, ("12.6 Volts Heater Feed", "12.6V HTR B+ (W/R)"), "W/R", &[[184, 72], [312, 72], [312, 108], [456, 108]], [204, 64]),
            wire("pin4", WireRole::SignalPwm, ("Heater Ground Pulse", "HTR PWM CTRL (Y/B)"), "Y/B", &[[184, 158], [456, 158]], [230, 149]),
            wire("pin1", WireRole::SignalAnalog, ("0.1 to 0.9 Volts Signal", "O2 SIG 0.1-0.9V (G/W)"), "G/W", &[[184, 206], [456, 206]], [230, 197]),
            wire("pin2", WireRole::SensorGround, ("Sensor Ground Return", "SENS RTN <0.05V (B/L)"), "B/L", &[[184, 248], [456, 248]], [230, 239]),
            wire("gnd-tie", WireRole::ChassisGround, ("Engine Computer Ground", "ECU Ground G101 (BK)"), "BK", &[[184, 326], [456, 326]], [230, 317]),
        ],
        pins: vec![
            pin(("p3", "pin3", "3"), ("Heater 12-Volt Supply", "Pin 3 HTR B+"), [456, 108], ("12.2 to 12.8 V", "13.8 to 14.4 V", "5 to 8 Ohms to Pin 4"), WaveformKind::FlatDc),
            pin(("p4", "pin4", "4"), ("Heater Ground Control", "Pin 4 HTR PWM"), [456, 158], ("12.2 V pull-up", "0.2 to 14 V pulsed", "5 to 8 Ohms to Pin 3"), WaveformKind::PwmLowSide),
            pin(("p1", "pin1", "1"), ("Oxygen Signal Output", "Pin 1 O2 SIG"), [456, 206], ("0.45 V bias", "0.10 to 0.88 V switching", "Open when cold"), WaveformKind::NarrowbandSwitch),
            pin(("p2", "pin2", "2"), ("Sensor Ground Return", "Pin 2 SENS RTN"), [456, 248], ("Under 0.05 V", "Under 0.05 V", "Under 0.5 Ohms to G101"), WaveformKind::FlatDc),
        ],
        fault_outcomes: vec![
            fault("normal", ("Healthy Switching", "Normal Closed Loop"), ("In Spec", "OK", "Active Switch"), ("Signal switches cleanly between 0.1 and 0.9 Volts every second once warm, keeping Short-Term Fuel Trim near zero.", "B1S1 switches 0.1-0.88V at 1-2 Hz; STFT within plus or minus 5 percent."), ("pin1", "narrowband_switch")),
            fault("short_gnd", ("Signal Shorted to Ground", "O2 Signal Short to GND"), ("Service Soon", "P0131", "Stuck Lean"), ("A grounded signal wire locks the reading near 0.00 Volts, tricking the Engine Computer into adding maximum fuel.", "Signal clamped near 0.0V; PCM commands +25% STFT rich correction."), ("pin1", "flat_dc")),
            fault("open_gnd", ("Open Sensor Ground", "Open O2 Return"), ("Service Soon", "P0134", "No Activity"), ("An open return wire leaves the signal stuck at the 0.45-Volt bias with no closed-loop fuel control.", "Signal flatlines at 0.45V bias; verify continuity from Pin 2 to ECU."), ("pin2", "flat_dc")),
            fault("short_12v", ("Heater Circuit Open", "Open Heater Element"), ("Service Soon", "P0030", "Slow Warmup"), ("A blown heater fuse or open element delays sensor warmup and disables closed-loop fuel correction.", "Measure 5-8 Ohms across Pins 3 and 4; load-test F14 15A feed."), ("pin3", "flat_dc")),
        ],
    }
}

fn build_o2_wideband() -> SchematicDiagram {
    SchematicDiagram {
        slug: "o2-wideband".to_owned(),
        title_plain: "Five-Wire Planar Wideband Air-Fuel Ratio Sensor".to_owned(),
        title_technical: "5-Wire Planar Wideband AFR Sensor (LSU 4.9)".to_owned(),
        sheet_label_plain: "SHEET 03   FIVE-WIRE PLANAR WIDEBAND AIR-FUEL RATIO SENSOR".to_owned(),
        sheet_label_technical: "SHEET 03   5-WIRE WIDEBAND AFR (LSU 4.9)".to_owned(),
        summary_plain: "The Engine Computer varies pump cell current to hold the internal reference cell steady, measuring exact Air-Fuel Ratio across lean and rich conditions.".to_owned(),
        summary_technical: "Planar LSU 4.9 pump-current wideband AFR circuit with trim resistor connector.".to_owned(),
        node_ids: vec!["wideband-o2".to_owned(), "afr-sensor".to_owned()],
        view_box_w: VIEW_BOX_W,
        view_box_h: VIEW_BOX_H,
        components: vec![
            comp("fuse-afr", ComponentKind::Fuse, ("Wideband Heater Fuse", "Fuse F16 15A"), ("Switched 12-Volt Supply", "IG1 Switched B+"), [20, 42, 164, 52]),
            comp("ecu", ComponentKind::Ecu, ("Engine Computer", "ECU Wideband IC"), ("Pump Current Controller", "Ip / Vs / HTR Driver"), [20, 108, 164, 248]),
            comp("afr-sensor", ComponentKind::Sensor, ("Wideband Air-Fuel Sensor", "LSU 4.9 Planar AFR"), ("Five-Wire Planar Cell", "Pump + Nernst + Heater"), [456, 46, 204, 242]),
            comp("conn-trim", ComponentKind::Connector, ("Calibration Connector", "Trim Resistor Rcal"), ("Factory Laser Trimmed", "Pin 2 Calibration"), [456, 304, 204, 52]),
        ],
        wires: vec![
            wire("htr-bplus", WireRole::Ignition12V, ("12-Volt Heater Power", "12V HTR B+ (GY)"), "GY", &[[184, 68], [316, 68], [316, 94], [456, 94]], [200, 60]),
            wire("htr-pwm", WireRole::SignalPwm, ("Heater Ground Pulse", "HTR PWM (W)"), "W", &[[184, 138], [456, 138]], [230, 130]),
            wire("pump-ip", WireRole::SignalAnalog, ("Pump Cell Current", "APE / Ip Pump (R)"), "R", &[[184, 182], [456, 182]], [230, 174]),
            wire("nernst-vs", WireRole::Ref5V, ("Reference Cell Voltage", "VS Nernst Cell (BK)"), "BK", &[[184, 226], [456, 226]], [230, 218]),
            wire("virtual-gnd", WireRole::SensorGround, ("Virtual Ground Return", "VM 2.5V Return (Y)"), "Y", &[[184, 268], [456, 268]], [230, 260]),
            wire("rcal-tie", WireRole::SensorGround, ("Calibration Trim Return", "Rcal Trim Sense (G)"), "G", &[[184, 330], [456, 330]], [230, 322]),
        ],
        pins: vec![
            pin(("p3", "htr-bplus", "3"), ("Heater 12-Volt Supply", "Pin 3 HTR B+"), [456, 94], ("12.2 to 12.8 V", "13.8 to 14.4 V", "2.5 to 4.5 Ohms cold"), WaveformKind::FlatDc),
            pin(("p4", "htr-pwm", "4"), ("Heater Ground Control", "Pin 4 HTR PWM"), [456, 138], ("12.2 V pull-up", "100 Hz PWM duty", "2.5 to 4.5 Ohms to Pin 3"), WaveformKind::PwmLowSide),
            pin(("p1", "pump-ip", "1"), ("Pump Cell Current", "Pin 1 Ip Pump"), [456, 182], ("2.50 V idle bias", "2.50 V plus pump shift", "Open when cold"), WaveformKind::WidebandPump),
            pin(("p5", "nernst-vs", "5"), ("Reference Cell Voltage", "Pin 5 Vs Nernst"), [456, 226], ("2.95 V bias", "2.95 V regulated", "High impedance"), WaveformKind::WidebandPump),
            pin(("p2", "virtual-gnd", "2"), ("Virtual Ground Return", "Pin 2 VM Return"), [456, 268], ("2.50 V virtual ground", "2.50 V steady", "100 to 300 Ohms Rcal"), WaveformKind::FlatDc),
        ],
        fault_outcomes: vec![
            fault("normal", ("Healthy Wideband Control", "Normal Lambda 1.00"), ("In Spec", "OK", "Lambda 1.00"), ("Pump current stays near zero milliamperes at balanced combustion and tracks lean or rich steps smoothly.", "Pump current near 0 mA at lambda 1.00; Nernst cell locked at 450 mV above VM."), ("pump-ip", "wideband_pump")),
            fault("short_gnd", ("Pump Wire Shorted to Ground", "Ip Short to GND"), ("Service Soon", "P2237", "Pump Open"), ("Shorting the pump current wire collapses wideband feedback and forces open-loop fuel delivery.", "Ip line pulled to chassis ground; ECU logs P2237 and disables closed loop."), ("pump-ip", "flat_dc")),
            fault("open_gnd", ("Open Virtual Ground", "Open VM Return"), ("Service Soon", "P2243", "Ref Floating"), ("Without the 2.5-Volt virtual ground return, the Engine Computer cannot read the reference cell.", "Reference voltage circuit open; inspect connector pins for moisture."), ("virtual-gnd", "flat_dc")),
            fault("short_12v", ("Heater Shorted to Power", "Heater Short to B+"), ("Service Soon", "P0032", "Heater High"), ("A power short on the heater control wire prevents duty-cycle control and can overheat the ceramic cell.", "HTR PWM stuck high at 12V; test harness isolation from battery feed."), ("htr-pwm", "flat_dc")),
        ],
    }
}

fn build_maf_iat() -> SchematicDiagram {
    SchematicDiagram {
        slug: "maf-iat".to_owned(),
        title_plain: "Five-Wire Hot-Film Mass Airflow and Intake Air Temperature Sensor".to_owned(),
        title_technical: "5-Wire Hot-Film MAF and IAT Sensor".to_owned(),
        sheet_label_plain: "SHEET 04   HOT-FILM MASS AIRFLOW AND INTAKE AIR TEMPERATURE".to_owned(),
        sheet_label_technical: "SHEET 04   5-WIRE HOT-FILM MAF + IAT SENSOR".to_owned(),
        summary_plain: "The Mass Airflow Sensor measures incoming air weight with a heated film while a built-in Intake Air Temperature Sensor measures incoming air density.".to_owned(),
        summary_technical: "5-wire hot-film MAF bridge with integrated NTC IAT thermistor.".to_owned(),
        node_ids: vec![
            "intake-boot".to_owned(),
            "maf-sensor".to_owned(),
            "iat-sensor".to_owned(),
        ],
        view_box_w: VIEW_BOX_W,
        view_box_h: VIEW_BOX_H,
        components: vec![
            comp("fuse-maf", ComponentKind::Fuse, ("Sensor Power Fuse", "Fuse F11 10A"), ("Main Relay 12-Volt Feed", "Main Relay B+"), [20, 42, 164, 52]),
            comp("ecu", ComponentKind::Ecu, ("Engine Computer", "ECU / PCM"), ("Airflow and Temperature Inputs", "MAF ADC + IAT 5V Pull-Up"), [20, 108, 164, 248]),
            comp("maf-sensor", ComponentKind::Sensor, ("Mass Airflow Sensor", "Hot-Film MAF + IAT"), ("Five-Pin Intake Housing", "5-Pin Bridge + NTC"), [456, 46, 204, 242]),
            comp("gnd-102", ComponentKind::GroundPoint, ("Intake Harness Ground", "Ground Point G102"), ("Fender Apron Stud", "Bridge Power Ground"), [456, 304, 204, 52]),
        ],
        wires: vec![
            wire("maf-12v", WireRole::Ignition12V, ("12-Volt Hot-Film Power", "12V MAF B+ (R/W)"), "R/W", &[[184, 68], [316, 68], [316, 94], [456, 94]], [200, 60]),
            wire("maf-gnd", WireRole::ChassisGround, ("Hot-Film Power Ground", "MAF PWR GND (BK)"), "BK", &[[184, 138], [456, 138]], [230, 130]),
            wire("maf-sig", WireRole::SignalAnalog, ("Airflow Output Signal", "MAF SIG 0.8-4.2V (G)"), "G", &[[184, 182], [456, 182]], [230, 174]),
            wire("iat-sig", WireRole::Ref5V, ("Intake Air Temperature", "IAT 5V Pull-Up (Y/L)"), "Y/L", &[[184, 226], [456, 226]], [230, 218]),
            wire("iat-rtn", WireRole::SensorGround, ("Temperature Ground Return", "IAT SENS RTN (BR)"), "BR", &[[184, 268], [456, 268]], [230, 260]),
            wire("gnd-102-tie", WireRole::ChassisGround, ("Apron Ground Strap", "G102 Chassis Tie (BK)"), "BK", &[[184, 330], [456, 330]], [230, 322]),
        ],
        pins: vec![
            pin(("p1", "maf-12v", "1"), ("12-Volt Sensor Supply", "Pin 1 MAF B+"), [456, 94], ("12.2 to 12.8 V", "13.8 to 14.4 V", "Open to ground"), WaveformKind::FlatDc),
            pin(("p2", "maf-gnd", "2"), ("Hot-Film Power Ground", "Pin 2 PWR GND"), [456, 138], ("Under 0.08 V", "Under 0.10 V", "Under 0.5 Ohms to G102"), WaveformKind::FlatDc),
            pin(("p3", "maf-sig", "3"), ("Mass Airflow Signal", "Pin 3 MAF SIG"), [456, 182], ("0.45 to 0.70 V zero flow", "1.1 to 1.5 V idle", "High impedance"), WaveformKind::FlatDc),
            pin(("p4", "iat-sig", "4"), ("Intake Air Temperature Signal", "Pin 4 IAT SIG"), [456, 226], ("2.0 to 3.2 V ambient", "1.5 to 2.8 V warm", "2.2 kOhms at 20 C"), WaveformKind::FlatDc),
            pin(("p5", "iat-rtn", "5"), ("Temperature Return Ground", "Pin 5 IAT RTN"), [456, 268], ("Under 0.05 V", "Under 0.05 V", "Under 0.5 Ohms to ECU"), WaveformKind::FlatDc),
        ],
        fault_outcomes: vec![
            fault("normal", ("Healthy Airflow Signal", "Normal MAF + IAT"), ("In Spec", "OK", "Clean Flow"), ("Airflow voltage rises smoothly with throttle opening and Intake Air Temperature matches ambient air.", "MAF reads 2.5-4.0 g/s at warm idle; IAT tracks ambient within 5 C."), ("maf-sig", "flat_dc")),
            fault("short_gnd", ("Airflow Signal Shorted", "MAF Signal Short to GND"), ("Service Soon", "P0102", "0.00V Signal"), ("A shorted airflow wire reads zero grams per second, causing harsh stalls and rich backup fueling.", "MAF input clamped at 0.0V; ECU defaults to alpha-N speed-density fallback."), ("maf-sig", "flat_dc")),
            fault("open_gnd", ("Open Power Ground", "Open MAF Ground"), ("Service Soon", "P0103", "Biased High"), ("A corroded or broken power ground raises the airflow signal voltage and over-fuels the engine.", "Ground drop >0.3V skews hot-film bridge high; check G102 voltage drop."), ("maf-gnd", "flat_dc")),
            fault("short_12v", ("Missing 12-Volt Supply", "Open MAF 12V Fuse"), ("Service Soon", "P0102", "No Supply"), ("Without 12-Volt battery power, the hot-film element stays cold and cannot report engine airflow.", "Verify 12.6V under load at Pin 1 with key on; inspect Fuse F11."), ("maf-12v", "flat_dc")),
        ],
    }
}

fn build_ntc_thermistor() -> SchematicDiagram {
    SchematicDiagram {
        slug: "ntc-thermistor".to_owned(),
        title_plain: "Two-Wire Temperature Thermistor Voltage Divider".to_owned(),
        title_technical: "2-Wire NTC Thermistor Divider (ECT / IAT)".to_owned(),
        sheet_label_plain: "SHEET 05   TWO-WIRE TEMPERATURE THERMISTOR VOLTAGE DIVIDER".to_owned(),
        sheet_label_technical: "SHEET 05   2-WIRE NTC THERMISTOR (ECT / IAT)".to_owned(),
        summary_plain: "The Engine Computer applies 5 Volts through an internal resistor to a temperature-sensitive sensor whose resistance drops as coolant warms up.".to_owned(),
        summary_technical: "Internal 5V pull-up divider across a 2-wire NTC coolant or air thermistor.".to_owned(),
        node_ids: vec![
            "ect-sensor".to_owned(),
            "coolant-sensor".to_owned(),
            "temp-sensor".to_owned(),
        ],
        view_box_w: VIEW_BOX_W,
        view_box_h: VIEW_BOX_H,
        components: vec![
            comp("ecu", ComponentKind::Ecu, ("Engine Computer", "ECU 5V Pull-Up"), ("Internal Divider Resistor", "5V + 2.2 kOhm Pull-Up"), [20, 52, 164, 218]),
            comp("conn-c108", ComponentKind::Connector, ("Engine Bulkhead Connector", "Connector C108"), ("Two-Way Weather Seal", "Inline Engine Harness"), [20, 294, 164, 60]),
            comp("ect-sensor", ComponentKind::Sensor, ("Engine Coolant Temperature", "ECT NTC Thermistor"), ("Brass Cylinder Head Probe", "2-Pin NTC Element"), [456, 62, 204, 198]),
            comp("gnd-101", ComponentKind::GroundPoint, ("Sensor Ground Reference", "Ground Point G101"), ("Cylinder Head Stud", "Low-Noise Return"), [456, 294, 204, 60]),
        ],
        wires: vec![
            wire("ect-sig", WireRole::SignalAnalog, ("5-Volt Divider Signal", "ECT SIG 0.5-4.5V (LG/B)"), "LG/B", &[[184, 124], [456, 124]], [230, 115]),
            wire("ect-rtn", WireRole::SensorGround, ("Sensor Ground Return", "SENS RTN <0.05V (BR/W)"), "BR/W", &[[184, 206], [456, 206]], [230, 197]),
            wire("ecu-gnd", WireRole::ChassisGround, ("Computer Ground Reference", "ECU G101 Ground (BK)"), "BK", &[[184, 324], [456, 324]], [230, 315]),
        ],
        pins: vec![
            pin(("p1", "ect-sig", "1"), ("Temperature Divider Signal", "Pin 1 ECT SIG"), [456, 124], ("2.8 to 3.6 V cold", "0.55 to 0.85 V at 90 C", "2.5 kOhms at 20 C"), WaveformKind::FlatDc),
            pin(("p2", "ect-rtn", "2"), ("Sensor Ground Return", "Pin 2 SENS RTN"), [456, 206], ("Under 0.05 V", "Under 0.05 V", "Under 0.5 Ohms to G101"), WaveformKind::FlatDc),
            pin(("p3", "ecu-gnd", "G"), ("Chassis Ground Reference", "G101 Reference"), [456, 324], ("Under 0.05 V", "Under 0.05 V", "Under 0.3 Ohms to battery"), WaveformKind::FlatDc),
        ],
        fault_outcomes: vec![
            fault("normal", ("Healthy Warmup Curve", "Normal NTC Curve"), ("In Spec", "OK", "90 C Warm"), ("Voltage starts near 3.2 Volts cold and drops smoothly below 0.8 Volts as coolant reaches operating temperature.", "Cold key-on matches ambient; warm idle settles near 0.65V at 90 C."), ("ect-sig", "flat_dc")),
            fault("open_gnd", ("Open Sensor or Wire", "Open Circuit (-40 C)"), ("Service Soon", "P0118", "4.98V Cold"), ("An unplugged connector or broken wire reads 5.00 Volts, making the Engine Computer think coolant is minus 40 degrees.", "Pull-up floats to 4.98V; PCM reads -40 C and runs cooling fans full speed."), ("ect-sig", "flat_dc")),
            fault("short_gnd", ("Signal Shorted to Ground", "Signal Short to GND"), ("Stop Driving", "P0117", "0.00V Hot"), ("A grounded signal wire reads 0.00 Volts, reporting extreme overheating even on a stone-cold engine.", "Divider pulled to 0.0V; PCM reads 140 C and cuts fuel or limits power."), ("ect-sig", "flat_dc")),
            fault("short_12v", ("Corroded Ground Return", "High-Resistance Return"), ("Monitor", "P0116", "Skewed Cold"), ("Extra resistance in the ground return adds voltage offset so the engine appears cooler than it really is.", "0.4V ground offset shifts warm reading 15 C cold; clean G101 eyelet."), ("ect-rtn", "flat_dc")),
        ],
    }
}

fn build_ckp_cmp() -> SchematicDiagram {
    SchematicDiagram {
        slug: "ckp-cmp".to_owned(),
        title_plain: "Crankshaft and Camshaft Position Sensors".to_owned(),
        title_technical: "CKP Variable Reluctance and CMP Hall Effect".to_owned(),
        sheet_label_plain: "SHEET 06   CRANKSHAFT AND CAMSHAFT POSITION SENSORS".to_owned(),
        sheet_label_technical: "SHEET 06   CKP VR PICKUP + CMP HALL EFFECT".to_owned(),
        summary_plain: "The Crankshaft Position Sensor generates an alternating voltage wave from the flywheel teeth while the Camshaft Position Sensor outputs a 5-Volt square wave for timing sync.".to_owned(),
        summary_technical: "2-wire AC VR crank pickup paired with 3-wire 5V Hall-effect cam sensor.".to_owned(),
        node_ids: vec![
            "ckp-sensor".to_owned(),
            "cmp-sensor".to_owned(),
            "crank-sensor".to_owned(),
            "cam-sensor".to_owned(),
        ],
        view_box_w: VIEW_BOX_W,
        view_box_h: VIEW_BOX_H,
        components: vec![
            comp("ecu", ComponentKind::Ecu, ("Engine Computer", "ECU Timing Capture"), ("Ignition and Injection Sync", "VR Conditioner + Hall"), [20, 48, 164, 298]),
            comp("ckp-vr", ComponentKind::Sensor, ("Crankshaft Position Sensor", "CKP 2-Wire VR Pickup"), ("Two-Wire Magnetic Coil", "Twisted Shielded Pair"), [456, 48, 204, 114]),
            comp("cmp-hall", ComponentKind::Sensor, ("Camshaft Position Sensor", "CMP 3-Wire Hall Effect"), ("Three-Wire Digital Switch", "0-5V Square Output"), [456, 178, 204, 128]),
            comp("gnd-shield", ComponentKind::GroundPoint, ("Cable Shield Ground", "Shield Ground G101"), ("Noise Drain Termination", "Single-End Shield"), [456, 320, 204, 40]),
        ],
        wires: vec![
            wire("ckp-pos", WireRole::SignalAcVr, ("Crankshaft Signal Positive", "CKP+ AC Sine (W/L)"), "W/L", &[[184, 92], [456, 92]], [224, 84]),
            wire("ckp-neg", WireRole::SensorGround, ("Crankshaft Signal Negative", "CKP- Return (G/B)"), "G/B", &[[184, 136], [456, 136]], [224, 128]),
            wire("cmp-5v", WireRole::Ref5V, ("Camshaft 5-Volt Supply", "CMP 5.00V REF (O)"), "O", &[[184, 214], [456, 214]], [224, 206]),
            wire("cmp-sig", WireRole::SignalPwm, ("Camshaft Square Wave", "CMP 0-5V Hall (BL/Y)"), "BL/Y", &[[184, 254], [456, 254]], [224, 246]),
            wire("cmp-gnd", WireRole::SensorGround, ("Camshaft Ground Return", "CMP GND Return (BK/W)"), "BK/W", &[[184, 290], [456, 290]], [224, 282]),
            wire("shield-drain", WireRole::ChassisGround, ("Twisted Shield Drain", "EMI Shield Drain (SH)"), "SH", &[[184, 336], [456, 336]], [224, 328]),
        ],
        pins: vec![
            pin(("p1", "ckp-pos", "1"), ("Crankshaft Positive Signal", "CKP Pin 1 VR+"), [456, 92], ("0.0 V static", "1.5 to 12 V AC sine", "500 to 1200 Ohms to Pin 2"), WaveformKind::SineVrAc),
            pin(("p2", "ckp-neg", "2"), ("Crankshaft Negative Return", "CKP Pin 2 VR-"), [456, 136], ("0.0 V static", "Reference return", "500 to 1200 Ohms to Pin 1"), WaveformKind::FlatDc),
            pin(("p3", "cmp-5v", "A"), ("Camshaft 5-Volt Supply", "CMP Pin A 5V"), [456, 214], ("4.95 to 5.05 V", "4.95 to 5.05 V", "Open to ground"), WaveformKind::FlatDc),
            pin(("p4", "cmp-sig", "B"), ("Camshaft Hall Signal", "CMP Pin B SIG"), [456, 254], ("0.2 V or 5.0 V", "0 to 5 V square wave", "High impedance"), WaveformKind::SquareHall),
            pin(("p5", "cmp-gnd", "C"), ("Camshaft Ground Return", "CMP Pin C GND"), [456, 290], ("Under 0.05 V", "Under 0.05 V", "Under 0.5 Ohms to G101"), WaveformKind::FlatDc),
        ],
        fault_outcomes: vec![
            fault("normal", ("Healthy Timing Sync", "Normal CKP + CMP Sync"), ("In Spec", "OK", "Synced"), ("Crankshaft sine wave shows clean missing-tooth gap while Camshaft square wave transitions on phase.", "VR amplitude scales with RPM; Hall edges stay crisp 0.1-4.9V."), ("ckp-pos", "sine_vr_ac")),
            fault("short_gnd", ("Open Crankshaft Coil", "Open CKP VR Winding"), ("Stop Driving", "P0335", "No Start"), ("An open Crankshaft Position Sensor coil produces zero voltage during cranking, cutting spark and fuel.", "Infinite resistance across CKP Pins 1 and 2; zero RPM on scan data."), ("ckp-pos", "flat_dc")),
            fault("open_gnd", ("Camshaft Signal Shorted", "CMP Signal Short to GND"), ("Service Soon", "P0340", "Long Crank"), ("A grounded Camshaft Position Sensor signal causes extended cranking and disables sequential injection.", "Hall output stuck at 0.0V; check 5V pull-up and sensor air gap."), ("cmp-sig", "flat_dc")),
            fault("short_12v", ("Excessive Sensor Air Gap", "Weak VR Amplitude"), ("Monitor", "P0336", "Low Volts"), ("Metal debris or a wide gap weakens the alternating wave at low Revolutions Per Minute, causing misfire.", "Cranking VR peak below 0.8V AC; inspect reluctor teeth and mounting depth."), ("ckp-pos", "sine_vr_ac")),
        ],
    }
}

fn build_smart_alternator() -> SchematicDiagram {
    SchematicDiagram {
        slug: "smart-alternator".to_owned(),
        title_plain: "Smart Alternator Charging Control".to_owned(),
        title_technical: "Smart Alternator Charging (LIN / Sense)".to_owned(),
        sheet_label_plain: "SHEET 07   SMART ALTERNATOR CHARGING CONTROL CIRCUIT".to_owned(),
        sheet_label_technical: "SHEET 07   SMART ALTERNATOR (B+ / SENSE / LIN)".to_owned(),
        summary_plain: "The Engine Computer commands target charging voltage over a single-wire serial bus while the regulator monitors battery voltage and charges through the main cable.".to_owned(),
        summary_technical: "ECU-managed smart alternator with battery sense and LIN field target bus.".to_owned(),
        node_ids: vec![
            "alternator".to_owned(),
            "battery".to_owned(),
            "charging-system".to_owned(),
        ],
        view_box_w: VIEW_BOX_W,
        view_box_h: VIEW_BOX_H,
        components: vec![
            comp("battery", ComponentKind::Fuse, ("12-Volt Battery and Fuse", "Battery + 120A ALT Fuse"), ("Main Charging Bus", "Primary B+ Storage"), [20, 44, 164, 72]),
            comp("ecu", ComponentKind::Ecu, ("Engine Computer", "ECU Charging Manager"), ("Smart Target Controller", "LIN Master + Load Calc"), [20, 138, 164, 216]),
            comp("alternator", ComponentKind::Actuator, ("Smart Alternator", "Alternator + LIN Reg"), ("Rectifier and Regulator", "B+ / Sense / LIN Plug"), [456, 52, 204, 216]),
            comp("gnd-block", ComponentKind::GroundPoint, ("Engine Block Ground Strap", "Ground Strap G100"), ("High-Current Return", "Block to Battery Neg"), [456, 294, 204, 60]),
        ],
        wires: vec![
            wire("alt-bplus", WireRole::Battery12V, ("Main Charging Cable", "B+ 120A Feed (RD)"), "RD", &[[184, 80], [320, 80], [320, 108], [456, 108]], [204, 72]),
            wire("alt-sense", WireRole::Ignition12V, ("Battery Voltage Sense", "B+ Sense 7.5A (W/B)"), "W/B", &[[184, 174], [456, 174]], [226, 165]),
            wire("alt-lin", WireRole::LinBus, ("Charging Target Bus", "LIN Bus Command (V/W)"), "V/W", &[[184, 226], [456, 226]], [226, 217]),
            wire("alt-gnd", WireRole::ChassisGround, ("Engine Block Return", "G100 Block Strap (BK)"), "BK", &[[184, 324], [456, 324]], [226, 315]),
        ],
        pins: vec![
            pin(("pb", "alt-bplus", "B+"), ("Main Charging Output Stud", "Stud B+ Output"), [456, 108], ("12.4 to 12.7 V", "13.2 to 14.8 V", "Under 0.2 Ohms to battery"), WaveformKind::FlatDc),
            pin(("ps", "alt-sense", "S"), ("Battery Voltage Sense", "Pin S Sense"), [456, 174], ("12.4 to 12.7 V", "Matches battery post", "Check 7.5A fuse"), WaveformKind::FlatDc),
            pin(("pl", "alt-lin", "C"), ("Serial Charging Command", "Pin C LIN Bus"), [456, 226], ("9 to 11 V recessive", "1 to 12 V serial frames", "High impedance"), WaveformKind::LinSerial),
            pin(("pg", "alt-gnd", "G"), ("Alternator Case Ground", "Case to G100"), [456, 324], ("Under 0.05 V", "Under 0.20 V loaded", "Under 0.2 Ohms to neg"), WaveformKind::FlatDc),
        ],
        fault_outcomes: vec![
            fault("normal", ("Healthy Smart Charging", "Normal LIN Charging"), ("In Spec", "OK", "14.2V Target"), ("Alternator tracks the Engine Computer voltage target between 12.8 and 14.6 Volts depending on electrical load.", "LIN frames active; charging voltage matches commanded setpoint within 0.2V."), ("alt-lin", "lin_serial")),
            fault("open_gnd", ("Open Serial Command Wire", "Open LIN Bus"), ("Monitor", "P0620", "13.8V Fail-Safe"), ("With the serial wire open, the regulator falls back to a fixed 13.8-Volt default and turns on the battery lamp.", "LIN bus silent; regulator enters standalone 13.8V limp mode."), ("alt-lin", "flat_dc")),
            fault("short_gnd", ("Open Voltage Sense Fuse", "Open Sense Wire"), ("Stop Driving", "P0563", "Overcharge"), ("If the sense wire reads zero Volts, the regulator may drive charging output above 15.5 Volts.", "Missing B+ sense causes runaway output; check sense fuse immediately."), ("alt-sense", "flat_dc")),
            fault("short_12v", ("Corroded Block Ground", "High-Resistance G100"), ("Service Soon", "P0562", "Low Charge"), ("A corroded engine block ground strap drops charging voltage under headlight and blower load.", "Measure >0.4V drop from alternator housing to battery negative under load."), ("alt-gnd", "flat_dc")),
        ],
    }
}

fn build_can_bus() -> SchematicDiagram {
    SchematicDiagram {
        slug: "can-bus".to_owned(),
        title_plain: "High-Speed Controller Area Network Bus".to_owned(),
        title_technical: "High-Speed CAN Bus (Dual 120-Ohm Termination)".to_owned(),
        sheet_label_plain: "SHEET 08   HIGH-SPEED CONTROLLER AREA NETWORK BUS".to_owned(),
        sheet_label_technical: "SHEET 08   HIGH-SPEED CAN BUS (60 OHM PARALLEL)".to_owned(),
        summary_plain: "Vehicle computers share data over a twisted pair terminated by two 120-Ohm resistors that measure 60 Ohms across the diagnostic port with the key turned off.".to_owned(),
        summary_technical: "ISO 11898-2 500 kbps twisted-pair CAN backbone with dual 120-Ohm terminators.".to_owned(),
        node_ids: vec![
            "can-bus".to_owned(),
            "obd-port".to_owned(),
            "ecu-connector".to_owned(),
            "abs-module".to_owned(),
        ],
        view_box_w: VIEW_BOX_W,
        view_box_h: VIEW_BOX_H,
        components: vec![
            comp("ecu", ComponentKind::Ecu, ("Engine Computer", "ECU (120 Ohm Term)"), ("Internal 120-Ohm Resistor", "End Node Terminator"), [20, 48, 164, 134]),
            comp("obd-dlc", ComponentKind::Connector, ("Diagnostic Link Connector", "OBD-II DLC (J1962)"), ("Scan Tool Access Port", "Pins 6, 14, 16, 4"), [20, 206, 164, 148]),
            comp("abs-mod", ComponentKind::Ecu, ("Anti-Lock Brake Computer", "ABS / BCM (120 Ohm)"), ("Internal 120-Ohm Resistor", "Far End Terminator"), [456, 48, 204, 134]),
            comp("gnd-dlc", ComponentKind::GroundPoint, ("Diagnostic Chassis Ground", "DLC Pin 4 & 5 Ground"), ("Kick Panel Ground Stud", "Scan Tool Return"), [456, 206, 204, 148]),
        ],
        wires: vec![
            wire("can-h", WireRole::CanHigh, ("Network High Line", "CAN-H 2.5-3.5V (Y)"), "Y", &[[184, 92], [456, 92]], [230, 84]),
            wire("can-l", WireRole::CanLow, ("Network Low Line", "CAN-L 1.5-2.5V (G)"), "G", &[[184, 142], [456, 142]], [230, 134]),
            wire("dlc-12v", WireRole::Battery12V, ("Diagnostic 12-Volt Power", "DLC Pin 16 B+ (R/Y)"), "R/Y", &[[184, 254], [456, 254]], [230, 246]),
            wire("dlc-gnd", WireRole::ChassisGround, ("Diagnostic Ground Return", "DLC Pin 4 GND (BK)"), "BK", &[[184, 314], [456, 314]], [230, 306]),
        ],
        pins: vec![
            pin(("p6", "can-h", "6"), ("Network High Terminal", "DLC Pin 6 CAN-H"), [456, 92], ("2.50 to 2.75 V average", "2.5 to 3.5 V pulses", "58 to 62 Ohms to Pin 14"), WaveformKind::CanDifferential),
            pin(("p14", "can-l", "14"), ("Network Low Terminal", "DLC Pin 14 CAN-L"), [456, 142], ("2.25 to 2.50 V average", "1.5 to 2.5 V pulses", "58 to 62 Ohms to Pin 6"), WaveformKind::CanDifferential),
            pin(("p16", "dlc-12v", "16"), ("Diagnostic Battery Power", "DLC Pin 16 B+"), [456, 254], ("12.2 to 12.8 V", "13.8 to 14.4 V", "Check 10A DLC fuse"), WaveformKind::FlatDc),
            pin(("p4", "dlc-gnd", "4"), ("Diagnostic Chassis Ground", "DLC Pin 4 GND"), [456, 314], ("Under 0.05 V", "Under 0.05 V", "Under 0.5 Ohms to chassis"), WaveformKind::FlatDc),
        ],
        fault_outcomes: vec![
            fault("normal", ("Healthy 60-Ohm Bus", "Normal 60-Ohm CAN"), ("In Spec", "OK", "60 Ohms"), ("Both network wires mirror each other around 2.50 Volts and measure 60 Ohms with the battery disconnected.", "CAN-H and CAN-L sum to 5.0V; key-off resistance is 60 Ohms across Pins 6 and 14."), ("can-h", "can_differential")),
            fault("short_gnd", ("Network Wires Shorted Together", "CAN-H Short to CAN-L"), ("Stop Driving", "U0001", "0 Ohms Bus"), ("Shorting the two network wires together collapses the voltage difference and stops all module communication.", "Pins 6 and 14 measure near 0 Ohms; unplug splice pack to isolate branch."), ("can-h", "flat_dc")),
            fault("open_gnd", ("Open End Terminator", "Open 120-Ohm Leg"), ("Service Soon", "U0100", "120 Ohms"), ("A broken backbone wire leaves only one 120-Ohm resistor connected, causing data reflections and dropped frames.", "Key-off bus measures 120 Ohms instead of 60 Ohms; trace open backbone."), ("can-l", "can_differential")),
            fault("short_12v", ("Network Shorted to Ground", "CAN-H Short to GND"), ("Stop Driving", "U0073", "Bus Off"), ("A ground short on either wire pulls both lines down and locks every computer into bus-off state.", "CAN-H clamped near 0.0V; check harness routing near steering column."), ("can-h", "flat_dc")),
        ],
    }
}

fn build_switched_actuators() -> SchematicDiagram {
    SchematicDiagram {
        slug: "switched-actuators".to_owned(),
        title_plain: "Low-Side Switched Actuators".to_owned(),
        title_technical: "Low-Side Switched Actuators (Injectors / Purge / Coils)".to_owned(),
        sheet_label_plain: "SHEET 09   LOW-SIDE SWITCHED ACTUATORS".to_owned(),
        sheet_label_technical: "SHEET 09   LOW-SIDE SWITCHED LOADS (INJ / EVAP / COIL)".to_owned(),
        summary_plain: "Fuel injectors, purge valves, and ignition coils receive constant switched 12-Volt power while the Engine Computer pulses their ground wires to fire each load.".to_owned(),
        summary_technical: "Shared main-relay 12V feed with ECU low-side MOSFET ground switching.".to_owned(),
        node_ids: vec![
            "fuel-rail".to_owned(),
            "coil-pack".to_owned(),
            "injector-1".to_owned(),
            "evap-purge".to_owned(),
        ],
        view_box_w: VIEW_BOX_W,
        view_box_h: VIEW_BOX_H,
        components: vec![
            comp("relay-main", ComponentKind::Relay, ("Engine Main Power Relay", "Main Relay + 20A Fuse"), ("Switched 12-Volt Rail", "Shared Actuator B+"), [20, 44, 164, 72]),
            comp("ecu", ComponentKind::Ecu, ("Engine Computer Drivers", "ECU Low-Side Drivers"), ("Pulsed Ground Switches", "Injector + EVAP FETs"), [20, 136, 164, 218]),
            comp("actuator-bank", ComponentKind::Actuator, ("Injectors and Purge Valve", "Injectors / EVAP / Coils"), ("Inductive Solenoid Loads", "12-16 Ohm Coils"), [456, 56, 204, 210]),
            comp("gnd-pwr", ComponentKind::GroundPoint, ("Power Driver Ground", "Ground Point G103"), ("Engine Block Ground", "High-Current Sink"), [456, 292, 204, 62]),
        ],
        wires: vec![
            wire("act-12v", WireRole::Ignition12V, ("Shared 12-Volt Supply", "Switched 12V B+ (R/G)"), "R/G", &[[184, 80], [320, 80], [320, 108], [456, 108]], [204, 72]),
            wire("inj-ctrl", WireRole::SignalPwm, ("Fuel Injector Ground Pulse", "INJ1 Low-Side (BL/W)"), "BL/W", &[[184, 174], [456, 174]], [222, 165]),
            wire("purge-ctrl", WireRole::SignalPwm, ("Vapor Purge Ground Pulse", "EVAP Purge PWM (P/B)"), "P/B", &[[184, 226], [456, 226]], [222, 217]),
            wire("drv-gnd", WireRole::ChassisGround, ("Driver Power Ground", "ECU Power GND G103 (BK)"), "BK", &[[184, 322], [456, 322]], [222, 313]),
        ],
        pins: vec![
            pin(("p1", "act-12v", "1"), ("Shared 12-Volt Feed", "Pin 1 Switched B+"), [456, 108], ("12.2 to 12.8 V", "13.8 to 14.4 V", "12 to 16 Ohms to Pin 2"), WaveformKind::FlatDc),
            pin(("p2", "inj-ctrl", "2"), ("Fuel Injector Ground Control", "Pin 2 INJ1 CTRL"), [456, 174], ("12.2 V through coil", "2 to 4 ms ground pulse", "12 to 16 Ohms to Pin 1"), WaveformKind::PwmLowSide),
            pin(("p3", "purge-ctrl", "3"), ("Vapor Purge Ground Control", "Pin 3 EVAP CTRL"), [456, 226], ("12.2 V through coil", "10 to 30 Hz PWM ground", "20 to 35 Ohms to Pin 1"), WaveformKind::PwmLowSide),
            pin(("p4", "drv-gnd", "4"), ("Driver Power Ground", "Pin 4 G103 GND"), [456, 322], ("Under 0.05 V", "Under 0.15 V firing", "Under 0.4 Ohms to block"), WaveformKind::FlatDc),
        ],
        fault_outcomes: vec![
            fault("normal", ("Healthy Pulsed Firing", "Normal Low-Side PWM"), ("In Spec", "OK", "Crisp Flyback"), ("Each actuator pulls cleanly to zero Volts during its command window and shows a sharp inductive kick when released.", "2.8 ms idle injector pulse with 55V inductive flyback confirms healthy coil."), ("inj-ctrl", "pwm_low_side")),
            fault("short_gnd", ("Control Wire Shorted to Ground", "Driver Short to GND"), ("Stop Driving", "P0201", "Stuck Open"), ("A control wire pinched to ground holds the injector open continuously and floods the cylinder with fuel.", "Injector energized full-time with key on; check harness pinch at fuel rail."), ("inj-ctrl", "flat_dc")),
            fault("open_gnd", ("Open Main Relay Supply", "Missing 12V Feed"), ("Stop Driving", "P0300", "No Power"), ("A blown 20-Ampere fuse or failed main relay removes 12-Volt power from every injector and coil at once.", "0.0V at Pin 1 with key on; verify Main Relay coil and 20A fuse."), ("act-12v", "flat_dc")),
            fault("short_12v", ("Open Injector Winding", "Open Coil or Driver"), ("Service Soon", "P0201", "No Pulse"), ("An open injector coil or damaged Engine Computer driver stops fuel delivery and causes a dead misfire.", "Measure 12-16 Ohms across injector pins; verify noid light pulse."), ("inj-ctrl", "flat_dc")),
        ],
    }
}

fn build_power_ground_tree() -> SchematicDiagram {
    SchematicDiagram {
        slug: "power-ground-tree".to_owned(),
        title_plain: "Master 5-Volt Reference and Ground Distribution Tree".to_owned(),
        title_technical: "Master 5V Reference and Ground Tree (G101 / G102)".to_owned(),
        sheet_label_plain: "SHEET 10   MASTER 5-VOLT REFERENCE AND GROUND TREE".to_owned(),
        sheet_label_technical: "SHEET 10   MASTER 5V REF + G101 / G102 GROUND TREE".to_owned(),
        summary_plain: "Separates clean low-current sensor return grounds from high-current engine block grounds so starter and coil currents never corrupt sensitive 5-Volt sensor readings.".to_owned(),
        summary_technical: "Star-topology power feed, 5V reference bus S104, sensor ground G101, and block ground G102.".to_owned(),
        node_ids: vec![
            "g101".to_owned(),
            "g102".to_owned(),
            "g103".to_owned(),
            "5v-bus".to_owned(),
            "ground-tree".to_owned(),
        ],
        view_box_w: VIEW_BOX_W,
        view_box_h: VIEW_BOX_H,
        components: vec![
            comp("ecu", ComponentKind::Ecu, ("Engine Computer", "ECU Power & 5V Reg"), ("Master Bus Distribution", "IG1 + 5V + Dual GND"), [20, 48, 164, 302]),
            comp("fuse-ign", ComponentKind::Fuse, ("Ignition Feed Fuse", "Fuse F04 20A IG1"), ("Switched 12-Volt Input", "Key-On Power Rail"), [456, 48, 204, 60]),
            comp("splice-5v", ComponentKind::Splice, ("Master 5-Volt Splice", "Splice S104 (5.00V)"), ("All Ratiometric Sensors", "Protected 5V Bus"), [456, 126, 204, 62]),
            comp("g101", ComponentKind::GroundPoint, ("Sensor Return Ground", "Ground Point G101"), ("Clean Low-Current Return", "Intake Stud Reference"), [456, 206, 204, 62]),
            comp("g102", ComponentKind::GroundPoint, ("Engine Block Ground", "Ground Point G102"), ("High-Current Chassis Path", "Block to Battery Neg"), [456, 286, 204, 64]),
        ],
        wires: vec![
            wire("ign-12v", WireRole::Ignition12V, ("Ignition 12-Volt Feed", "IG1 12.6V Feed (R/B)"), "R/B", &[[184, 78], [456, 78]], [226, 70]),
            wire("ref-5v-bus", WireRole::Ref5V, ("Master 5-Volt Sensor Bus", "S104 5.00V Bus (LG/R)"), "LG/R", &[[184, 157], [456, 157]], [226, 149]),
            wire("sens-gnd", WireRole::SensorGround, ("Clean Sensor Ground", "G101 SENS RTN (B/L)"), "B/L", &[[184, 237], [456, 237]], [226, 229]),
            wire("chassis-gnd", WireRole::ChassisGround, ("High-Current Block Ground", "G102 PWR GND (BK)"), "BK", &[[184, 318], [456, 318]], [226, 310]),
        ],
        pins: vec![
            pin(("p1", "ign-12v", "1"), ("Ignition 12-Volt Supply", "Pin 1 IG1 12V"), [456, 78], ("12.2 to 12.8 V", "13.8 to 14.4 V", "Check 20A IG1 fuse"), WaveformKind::FlatDc),
            pin(("p2", "ref-5v-bus", "2"), ("Master 5-Volt Reference Bus", "Pin 2 S104 5V"), [456, 157], ("4.95 to 5.05 V", "4.95 to 5.05 V", "Open to ground"), WaveformKind::FlatDc),
            pin(("p3", "sens-gnd", "3"), ("Clean Sensor Ground", "Pin 3 G101 RTN"), [456, 237], ("Under 0.03 V", "Under 0.05 V", "Under 0.3 Ohms to neg"), WaveformKind::FlatDc),
            pin(("p4", "chassis-gnd", "4"), ("Engine Block Ground", "Pin 4 G102 PWR"), [456, 318], ("Under 0.05 V", "Under 0.15 V loaded", "Under 0.2 Ohms to neg"), WaveformKind::FlatDc),
        ],
        fault_outcomes: vec![
            fault("normal", ("Healthy Power and Grounds", "Normal Tree"), ("In Spec", "OK", "Clean Rails"), ("Ignition supply, 5-Volt reference, and both ground paths show minimal voltage drop under full electrical load.", "5.00V rail within 50 mV; G101 and G102 voltage drops below 0.10V loaded."), ("ref-5v-bus", "flat_dc")),
            fault("short_gnd", ("5-Volt Bus Shorted to Ground", "S104 Short to GND"), ("Stop Driving", "P0642", "Rail Down"), ("A single shorted sensor pulls down the entire 5-Volt splice and triggers multiple sensor trouble codes at once.", "Multiple 5V sensor low-input DTCs; isolate branches at Splice S104."), ("ref-5v-bus", "flat_dc")),
            fault("open_gnd", ("Open Sensor Ground", "Open G101 Return"), ("Service Soon", "P0108", "All Skewed"), ("Losing the shared sensor return ground causes pressure and temperature readings to drift upward together.", "Shared sensor ground open; all analog signals float high simultaneously."), ("sens-gnd", "flat_dc")),
            fault("short_12v", ("Corroded Engine Block Ground", "High-Resistance G102"), ("Service Soon", "P0562", "Voltage Drop"), ("Rust or paint under the engine block ground stud causes weak spark, slow cranking, and erratic resets.", "Loaded voltage drop >0.3V at G102; wire-brush mating surface to bare metal."), ("chassis-gnd", "flat_dc")),
        ],
    }
}
