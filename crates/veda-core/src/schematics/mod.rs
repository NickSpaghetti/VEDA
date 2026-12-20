#![forbid(unsafe_code)]

//! Declarative 2D automotive wiring schematic engine and SVG renderer.
//!
//! Provides a pure-Rust, third-normal-form catalog of clean-room OBD-II
//! archetype wiring circuits, probe pinout specifications, fault simulation
//! outcomes, and theme-native SVG rendering for `veda-web`, `veda-cli`, and
//! `veda-tui`.
//!
//! # Guarantees
//!
//! - Zero `unsafe` code across every module and renderer helper.
//! - Zero regular expressions in catalog lookup or XML escaping.
//! - Flat matte SVG surfaces with zero gradients, glow, or hairline card
//!   borders.
//! - Dual-register copy separating Plain English without abbreviations from
//!   concise Shop Tech labels.

mod catalog;
mod render_svg;

use serde::{Deserialize, Serialize};

#[doc(inline)]
pub use catalog::{all_schematics, find_schematic, schematic_for_node, schematic_summaries};
#[doc(inline)]
pub use render_svg::render_svg;

/// Electrical function of a wire trace inside a wiring schematic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireRole {
    /// Constant unswitched 12-volt battery power feed.
    Battery12V,
    /// Switched 12-volt ignition or main relay power feed.
    Ignition12V,
    /// Regulated 5-volt sensor reference supply from the engine computer.
    Ref5V,
    /// Continuous analog sensor voltage or current output signal.
    SignalAnalog,
    /// Pulse-width modulated control or switched digital output signal.
    SignalPwm,
    /// Alternating-current variable reluctance magnetic pickup signal.
    SignalAcVr,
    /// High-speed controller area network high differential line.
    CanHigh,
    /// High-speed controller area network low differential line.
    CanLow,
    /// Single-wire local interconnect network serial communication bus.
    LinBus,
    /// Low-current precision sensor ground return to the engine computer.
    SensorGround,
    /// High-current chassis or engine block ground path.
    ChassisGround,
}

impl WireRole {
    /// Returns the VEDA CSS color token or hex string for this wire role.
    #[must_use]
    pub const fn css_color(&self) -> &'static str {
        match self {
            Self::Battery12V | Self::Ignition12V => "#e5484d",
            Self::Ref5V | Self::CanHigh => "var(--c-map)",
            Self::SignalAnalog => "var(--c-lam)",
            Self::SignalPwm | Self::CanLow => "var(--c-trim)",
            Self::SignalAcVr | Self::LinBus => "var(--c-frp)",
            Self::SensorGround | Self::ChassisGround => "#8b909d",
        }
    }

    /// Returns the resolved sRGB hex color for contexts without CSS variables.
    #[must_use]
    pub const fn hex_color(&self) -> &'static str {
        match self {
            Self::Battery12V | Self::Ignition12V => "#e5484d",
            Self::Ref5V | Self::CanHigh => "#479ec2",
            Self::SignalAnalog => "#26a439",
            Self::SignalPwm | Self::CanLow => "#cdac08",
            Self::SignalAcVr | Self::LinBus => "#9647bf",
            Self::SensorGround | Self::ChassisGround => "#8b909d",
        }
    }
}

/// Expected oscilloscope waveform shape for a probed schematic pin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaveformKind {
    /// Steady direct-current voltage rail or ground reference.
    FlatDc,
    /// Closed-loop narrowband oxygen sensor switching between lean and rich.
    NarrowbandSwitch,
    /// Planar wideband air-fuel sensor pump current or reference cell trace.
    WidebandPump,
    /// Digital 0-volt to 5-volt Hall-effect square wave pulse train.
    SquareHall,
    /// Zero-crossing alternating-current variable reluctance sine wave.
    SineVrAc,
    /// Low-side switched actuator ground pulse with inductive flyback spike.
    PwmLowSide,
    /// Mirror-image high-speed controller area network differential packets.
    CanDifferential,
    /// Single-wire local interconnect network serial data frames.
    LinSerial,
}

impl WaveformKind {
    /// Returns the canonical scope mode key used by interactive waveform views.
    #[must_use]
    pub const fn scope_mode(&self) -> &'static str {
        match self {
            Self::FlatDc => "flat_dc",
            Self::NarrowbandSwitch => "narrowband_switch",
            Self::WidebandPump => "wideband_pump",
            Self::SquareHall => "square_hall",
            Self::SineVrAc => "sine_vr_ac",
            Self::PwmLowSide => "pwm_low_side",
            Self::CanDifferential => "can_differential",
            Self::LinSerial => "lin_serial",
        }
    }
}

/// Visual block category for a component rendered on a 2D schematic sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComponentKind {
    /// Engine control computer or networked electronic control module.
    Ecu,
    /// Measurement transducer reporting physical engine conditions.
    Sensor,
    /// Electromechanical load driven by the engine computer.
    Actuator,
    /// Overcurrent protection fuse or battery distribution block.
    Fuse,
    /// Electromechanical switching relay supplying circuit power.
    Relay,
    /// Harness junction splice distributing a shared bus.
    Splice,
    /// Bolted chassis or engine block ground termination point.
    GroundPoint,
    /// Bulkhead, diagnostic port, or inline harness connector.
    Connector,
}

/// Clickable probe pin with expected electrical specifications and coordinates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchematicPin {
    /// Stable pin identifier unique within the parent diagram.
    pub id: String,
    /// Identifier of the [`SchematicWire`] terminated at this pin.
    pub wire_id: String,
    /// Short pin number or terminal tag rendered inside the pin circle.
    pub number: String,
    /// Plain-English pin label with zero abbreviations.
    pub label_plain: String,
    /// Concise shop-technician pin label.
    pub label_technical: String,
    /// Horizontal SVG coordinate of the pin center.
    pub x: i32,
    /// Vertical SVG coordinate of the pin center.
    pub y: i32,
    /// Expected voltage reading with key turned on and engine off.
    pub koeo_expected: String,
    /// Expected voltage or waveform reading with engine running.
    pub koer_expected: String,
    /// Expected resistance measurement with key turned off and connector unplugged.
    pub resistance_key_off: String,
    /// Expected oscilloscope waveform category for this pin.
    pub waveform: WaveformKind,
}

/// Rectangular component housing placed on a 2D schematic sheet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchematicComponent {
    /// Stable component identifier unique within the parent diagram.
    pub id: String,
    /// Structural category of this component block.
    pub kind: ComponentKind,
    /// Plain-English component title with zero abbreviations.
    pub title_plain: String,
    /// Concise shop-technician component title.
    pub title_technical: String,
    /// Plain-English component subtitle with zero abbreviations.
    pub subtitle_plain: String,
    /// Concise shop-technician component subtitle.
    pub subtitle_technical: String,
    /// Left SVG coordinate of the component box.
    pub x: i32,
    /// Top SVG coordinate of the component box.
    pub y: i32,
    /// Width of the component box in SVG units.
    pub w: i32,
    /// Height of the component box in SVG units.
    pub h: i32,
}

/// Orthogonal wire trace connecting schematic components and pins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchematicWire {
    /// Stable wire identifier unique within the parent diagram.
    pub id: String,
    /// Electrical role determining trace color and diagnostic semantics.
    pub role: WireRole,
    /// Plain-English wire callout with zero abbreviations.
    pub label_plain: String,
    /// Concise shop-technician wire callout.
    pub label_technical: String,
    /// Physical harness insulation color code.
    pub wire_color: String,
    /// Ordered orthogonal polyline vertices in SVG viewbox coordinates.
    pub points: Vec<[i32; 2]>,
    /// Anchor coordinates for the wire label text.
    pub label_pos: [i32; 2],
}

/// Interactive fault-simulation scenario attached to a schematic diagram.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchematicFaultOutcome {
    /// Stable machine key identifying this fault scenario.
    pub key: String,
    /// Plain-English button label with zero abbreviations.
    pub label_plain: String,
    /// Concise shop-technician button label.
    pub label_technical: String,
    /// Short human-readable health status label for this outcome.
    pub status_label: String,
    /// Canonical diagnostic trouble code or normal status token.
    pub status_code: String,
    /// Short badge text summarizing the electrical failure mode.
    pub badge: String,
    /// Plain-English diagnostic guidance with zero abbreviations.
    pub guidance_plain: String,
    /// Concise shop-technician diagnostic guidance.
    pub guidance_technical: String,
    /// Identifier of the primary [`SchematicWire`] highlighted by this fault.
    pub highlighted_wire_id: String,
    /// Scope mode key displayed when this fault scenario is active.
    pub scope_mode: String,
}

/// Complete declarative 2D wiring schematic sheet for an automotive circuit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchematicDiagram {
    /// Canonical lowercase URL slug for this schematic sheet.
    pub slug: String,
    /// Plain-English diagram title with zero abbreviations.
    pub title_plain: String,
    /// Concise shop-technician diagram title.
    pub title_technical: String,
    /// Plain-English sheet header label rendered on the SVG canvas.
    pub sheet_label_plain: String,
    /// Concise shop-technician sheet header label rendered on the SVG canvas.
    pub sheet_label_technical: String,
    /// Plain-English circuit overview with zero abbreviations.
    pub summary_plain: String,
    /// Concise shop-technician circuit overview.
    pub summary_technical: String,
    /// Three-dimensional locator node identifiers mapped to this schematic.
    pub node_ids: Vec<String>,
    /// Width of the SVG viewbox in user units.
    pub view_box_w: i32,
    /// Height of the SVG viewbox in user units.
    pub view_box_h: i32,
    /// Component blocks rendered on this schematic sheet.
    pub components: Vec<SchematicComponent>,
    /// Orthogonal wire traces rendered on this schematic sheet.
    pub wires: Vec<SchematicWire>,
    /// Interactive probe pins rendered on this schematic sheet.
    pub pins: Vec<SchematicPin>,
    /// What-if fault simulation outcomes for this circuit.
    pub fault_outcomes: Vec<SchematicFaultOutcome>,
}

/// Lightweight index entry summarizing an available schematic sheet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchematicSummary {
    /// Canonical lowercase URL slug for this schematic sheet.
    pub slug: String,
    /// Plain-English diagram title with zero abbreviations.
    pub title_plain: String,
    /// Concise shop-technician diagram title.
    pub title_technical: String,
    /// Three-dimensional locator node identifiers mapped to this schematic.
    pub node_ids: Vec<String>,
}
