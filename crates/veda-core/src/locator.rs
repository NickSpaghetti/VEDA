#![forbid(unsafe_code)]

//! Deterministic diagnostic-to-spatial graph and declarative 3D archetype specs.
//!
//! Single source of truth for the Engine and Wiring Locator plugin across
//! `veda-web`, `veda-cli`, and `veda-tui`. Computes ranked inspection targets,
//! probe specifications, pinouts, fault-simulation models, and declarative 3D
//! scene geometry with zero hardcoded frontend data.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::analysis::SessionAnalysis;
use crate::data_pack::{ActiveDataPackSummary, DataPack, SmokeProfilePackEntry};
use crate::dtc::ParsedDtc;
use crate::health::{HealthCheckId, HealthCheckResult, HealthStatus};

/// Reference engine bay layout archetype rendered by the 3D locator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum EngineArchetype {
    /// Longitudinal naturally aspirated inline-4 reference layout.
    #[default]
    Inline4Na,
    /// Turbocharged inline-4 with intercooler and charge pipes.
    Inline4Turbo,
    /// Longitudinal inline-6 layout.
    Inline6,
    /// Dual-bank 60-degree V6 layout.
    V6,
    /// Dual-bank 90-degree V8 layout.
    V8,
    /// Horizontally opposed flat-4 boxer layout.
    Boxer4,
}

impl EngineArchetype {
    /// Canonical lowercase URL slug for this archetype.
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Inline4Na => "inline4-na",
            Self::Inline4Turbo => "inline4-turbo",
            Self::Inline6 => "inline6",
            Self::V6 => "v6",
            Self::V8 => "v8",
            Self::Boxer4 => "boxer4",
        }
    }

    /// Parses a query slug into an [`EngineArchetype`], defaulting to [`Self::Inline4Na`].
    #[must_use]
    pub fn from_slug(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "inline4-turbo" | "i4-turbo" => Self::Inline4Turbo,
            "inline6" | "i6" => Self::Inline6,
            "v6" => Self::V6,
            "v8" => Self::V8,
            "boxer4" | "flat4" => Self::Boxer4,
            _ => Self::Inline4Na,
        }
    }

    /// Plain-English display label with zero abbreviations.
    #[must_use]
    pub const fn label_plain(self) -> &'static str {
        match self {
            Self::Inline4Na => "Naturally Aspirated Four-Cylinder Reference",
            Self::Inline4Turbo => "Turbocharged Four-Cylinder Reference",
            Self::Inline6 => "Inline Six-Cylinder Reference",
            Self::V6 => "Six-Cylinder V-Engine Reference",
            Self::V8 => "Eight-Cylinder V-Engine Reference",
            Self::Boxer4 => "Flat Four-Cylinder Boxer Reference",
        }
    }

    /// Concise shop-technician display label.
    #[must_use]
    pub const fn label_technical(self) -> &'static str {
        match self {
            Self::Inline4Na => "Inline-4 NA DOHC Reference",
            Self::Inline4Turbo => "Inline-4 Turbo GDI Reference",
            Self::Inline6 => "Inline-6 Reference",
            Self::V6 => "V6 Dual-Bank Reference",
            Self::V8 => "V8 Dual-Bank Reference",
            Self::Boxer4 => "Flat-4 Boxer Reference",
        }
    }

    /// Returns all supported engine archetypes in UI display order.
    #[must_use]
    pub const fn all() -> [Self; 6] {
        [
            Self::Inline4Na,
            Self::Inline4Turbo,
            Self::Inline6,
            Self::V6,
            Self::V8,
            Self::Boxer4,
        ]
    }
}

/// Infers the closest [`EngineArchetype`] from optional induction and engine metadata.
#[must_use]
pub fn infer_archetype(induction_hint: Option<&str>, engine_hint: Option<&str>) -> EngineArchetype {
    let eng = engine_hint.unwrap_or("").to_ascii_lowercase();
    let ind = induction_hint.unwrap_or("").to_ascii_lowercase();

    if eng.contains("boxer")
        || eng.contains("flat-4")
        || eng.contains("flat 4")
        || eng.contains("subaru")
    {
        return EngineArchetype::Boxer4;
    }
    if eng.contains("v8") || eng.contains("8 cyl") || eng.contains("8-cyl") {
        return EngineArchetype::V8;
    }
    if eng.contains("v6") {
        return EngineArchetype::V6;
    }
    if eng.contains("i6")
        || eng.contains("inline-6")
        || eng.contains("straight-6")
        || eng.contains("6 cyl")
    {
        return EngineArchetype::Inline6;
    }
    if ind.contains("turbo") || ind.contains("supercharg") || eng.contains("turbo") {
        return EngineArchetype::Inline4Turbo;
    }
    EngineArchetype::Inline4Na
}

/// Toggleable physical subsystem layer inside the 3D engine bay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SpatialLayer {
    /// Engine block, cylinder head, oil pan, and valve cover.
    Block,
    /// Airbox, mass airflow sensor, intake boot, throttle body, and plenum.
    Intake,
    /// Fuel rail, injectors, and rail pressure sensor.
    Fuel,
    /// Ignition coils and spark plug leads.
    Ignition,
    /// Exhaust manifold, flange gaskets, catalytic converter, and oxygen sensors.
    Exhaust,
    /// Sensor harnesses and engine control computer connectors.
    Wiring,
    /// Engine block and chassis ground straps.
    Grounds,
}

/// Electrical role of a 2D schematic and 3D harness net.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetKind {
    /// Switched or fused 12-volt battery power.
    Battery12V,
    /// Regulated 5-volt sensor reference rail.
    Ref5V,
    /// Analog or frequency sensor signal line.
    Signal,
    /// Low-side pulse-width modulated heater or actuator control.
    HeaterPwm,
    /// Dedicated engine-computer sensor ground return.
    SensorGround,
    /// High-current engine block or body chassis ground.
    ChassisGround,
}

/// Recommended smoke-test tract mode for leak diagnosis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SmokeTestMode {
    /// Intake boot, crankcase vent hose, vacuum tees, and manifold gasket.
    Intake,
    /// Turbo charge pipes, intercooler couplers, and diverter valve.
    Boost,
    /// Fuel vapor lines, purge solenoid, and filler cap under 1 PSI.
    Evap,
    /// Stone-cold exhaust manifold flange and pre-sensor joints.
    Exhaust,
}

impl SmokeTestMode {
    /// Canonical lowercase slug for UI state binding.
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Intake => "intake",
            Self::Boost => "boost",
            Self::Evap => "evap",
            Self::Exhaust => "exhaust",
        }
    }
}

/// Deterministic multimeter and oscilloscope reference targets for a node or net.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeSpec {
    /// Expected reading with key turned on and engine off.
    pub koeo_expected: String,
    /// Expected reading with engine running at warm idle.
    pub koer_expected: String,
    /// Expected key-off resistance or mechanical check note.
    pub resistance_key_off: String,
    /// Normal operating range summary shown next to observed values.
    pub normal_range_label: String,
    /// Inline oscilloscope waveform pattern key.
    pub scope_kind: String,
}

/// Normalized physical 3D component node in the engine bay or exhaust tract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpatialNode {
    /// Canonical stable node identifier.
    pub id: String,
    /// Plain-English component name with zero abbreviations.
    pub label_plain: String,
    /// Shop-technician component label.
    pub label_technical: String,
    /// Subsystem layer owning this component.
    pub layer: SpatialLayer,
    /// Primary 2D schematic net identifier associated with this component.
    pub primary_net_id: String,
    /// Plain-English physical description and failure mechanism.
    pub summary_plain: String,
    /// Shop-technician description and failure mechanism.
    pub summary_technical: String,
    /// Multimeter and oscilloscope probe targets.
    pub probe: ProbeSpec,
    /// Optional factory connector identifier supplied by an active Data Pack.
    #[serde(default)]
    pub connector_id: Option<String>,
    /// Optional physical access note supplied by an active Data Pack.
    #[serde(default)]
    pub access_note: Option<String>,
}

/// Normalized electrical circuit net shared between 2D schematics and 3D harnesses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CircuitNet {
    /// Canonical stable net identifier.
    pub id: String,
    /// Electrical role of the net.
    pub kind: NetKind,
    /// Plain-English circuit name.
    pub label_plain: String,
    /// Shop-technician circuit name.
    pub label_technical: String,
    /// Reference wire color note.
    pub wire_color: String,
    /// Connector pin number in the reference plug.
    pub pin_number: String,
}

/// Connector pinout row rendered in the inspector table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinoutRowSpec {
    /// Associated circuit net identifier.
    pub wire_id: String,
    /// Connector pin number label.
    pub pin_number: String,
    /// Plain-English circuit role.
    pub circuit_plain: String,
    /// Shop-technician circuit role.
    pub circuit_technical: String,
    /// Wire insulation color description.
    pub wire_color: String,
    /// Swatch hex color for the wire indicator dot.
    pub swatch_color: String,
    /// Typical live value reference.
    pub live_label: String,
    /// Optional owning component node ID when supplied by a Tier-1 Data Pack.
    #[serde(default)]
    pub node_id: Option<String>,
    /// Optional factory connector ID when supplied by a Tier-1 Data Pack.
    #[serde(default)]
    pub connector_id: Option<String>,
    /// Optional diagnostic note when supplied by a Tier-1 Data Pack.
    #[serde(default)]
    pub notes: Option<String>,
}

/// Interactive What-If multimeter fault scenario rendered by the inspector.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FaultModelSpec {
    /// Stable scenario key such as `normal` or `short_gnd`.
    pub key: String,
    /// Plain-English pill label.
    pub label_plain: String,
    /// Shop-technician pill label.
    pub label_technical: String,
    /// Paired status text label.
    pub status_label: String,
    /// UI status token: `ok`, `warn`, or `danger`.
    pub status_code: String,
    /// Short schematic status badge.
    pub badge: String,
    /// Plain-English diagnostic guidance with zero abbreviations.
    pub guidance_plain: String,
    /// Shop-technician diagnostic guidance.
    pub guidance_technical: String,
    /// Primary wire ID highlighted for this fault.
    pub highlighted_wire_id: String,
    /// Oscilloscope waveform mode key.
    pub scope_mode: String,
}

/// Honest observed session telemetry metrics attached to a locator plan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionMetricsSummary {
    /// Whether a real recorded session is attached to this plan.
    pub attached: bool,
    /// Optional session title when attached.
    pub session_label: Option<String>,
    /// Observed closed-loop idle total fuel trim percent, if recorded.
    pub idle_trim_pct: Option<f64>,
    /// Observed closed-loop cruise total fuel trim percent, if recorded.
    pub cruise_trim_pct: Option<f64>,
    /// Lower normal fuel-trim spec bound in percent.
    pub normal_min_pct: f64,
    /// Upper normal fuel-trim spec bound in percent.
    pub normal_max_pct: f64,
}

/// Ranked physical inspection target produced by [`rank_suspects`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RankedSuspect {
    /// One-based inspection order.
    pub rank: u8,
    /// Relative deterministic confidence share from 1 to 100.
    pub share_pct: u8,
    /// Canonical [`SpatialNode`] identifier.
    pub node_id: String,
    /// Plain-English component title.
    pub title_plain: String,
    /// Shop-technician component title.
    pub title_technical: String,
    /// Plain-English reason this spot should be checked.
    pub rationale_plain: String,
    /// Shop-technician reason this spot should be checked.
    pub rationale_technical: String,
    /// Primary associated electrical net identifier.
    pub primary_net_id: String,
    /// Probe specifications for quick verification.
    pub probe: ProbeSpec,
}

/// Complete deterministic locator plan bound to a session or reference preview.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RankedLocatorPlan {
    /// Selected engine bay archetype.
    pub archetype: EngineArchetype,
    /// Short status label paired with status indicator color.
    pub status_label: String,
    /// UI status token: `ok`, `warn`, `danger`, or `muted`.
    pub status_code: String,
    /// Plain-English headline summary.
    pub headline_plain: String,
    /// Plain-English narrative explanation with zero abbreviations.
    pub summary_plain: String,
    /// Shop-technician headline summary.
    pub headline_technical: String,
    /// Shop-technician quantitative summary.
    pub summary_technical: String,
    /// Recommended smoke-test tract mode.
    pub recommended_smoke_mode: SmokeTestMode,
    /// Honest observed telemetry summary when a session is attached.
    pub metrics: SessionMetricsSummary,
    /// Ranked components to inspect first.
    pub suspects: Vec<RankedSuspect>,
    /// All known spatial nodes for this archetype.
    pub nodes: Vec<SpatialNode>,
    /// All known electrical nets for this archetype.
    pub nets: Vec<CircuitNet>,
    /// Reference connector pinout rows.
    pub pinouts: Vec<PinoutRowSpec>,
    /// Interactive What-If multimeter fault scenarios.
    pub fault_models: Vec<FaultModelSpec>,
    /// Provenance summary when a Tier-1 Data Pack overlay is active.
    #[serde(default)]
    pub active_pack: Option<ActiveDataPackSummary>,
    /// Engine-specific smoke-test hookup guide supplied by an active Data Pack.
    #[serde(default)]
    pub smoke_guide: Option<SmokeProfilePackEntry>,
}

/// Declarative 3D solid primitive consumed by the frontend `SceneBroker`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoxSpec {
    /// Center X coordinate.
    pub cx: f32,
    /// Center Y coordinate.
    pub cy: f32,
    /// Center Z coordinate.
    pub cz: f32,
    /// Width along X.
    pub w: f32,
    /// Height along Y.
    pub h: f32,
    /// Depth along Z.
    pub d: f32,
    /// Matte base hex color.
    pub color: String,
    /// One-based layer index from 1 to 7.
    pub layer: u8,
    /// Optional interactive component identifier.
    pub id: Option<String>,
    /// Optional Plain-English hover label.
    pub label_plain: Option<String>,
    /// Optional Shop-Tech hover label.
    pub label_technical: Option<String>,
    /// Optional CAD primitive shape: `box`, `cylinder`, or `torus`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<String>,
}

/// Declarative 3D tube primitive for hoses, pipes, and wiring harnesses.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TubeSpec {
    /// Ordered 3D polyline points.
    pub points: Vec<[f32; 3]>,
    /// Base world-space tube radius.
    pub radius: f32,
    /// Matte base hex color.
    pub color: String,
    /// One-based layer index from 1 to 7.
    pub layer: u8,
    /// Optional interactive component identifier.
    pub id: Option<String>,
    /// Optional circuit net identifier for schematic sync.
    pub wire_id: Option<String>,
    /// Optional Plain-English hover label.
    pub label_plain: Option<String>,
    /// Optional Shop-Tech hover label.
    pub label_technical: Option<String>,
    /// Keep opaque during smoke X-ray mode.
    pub solid_in_smoke: bool,
    /// Hide until Wiring layer is active or the model is exploded.
    pub reveal_with_wiring: bool,
}

/// Declarative 3D callout marker pinned to a component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CalloutMarkerSpec {
    /// Target component node identifier.
    pub id: String,
    /// Short badge tag such as `#1`.
    pub tag: String,
    /// Plain-English callout label.
    pub label_plain: String,
    /// Shop-Tech callout label.
    pub label_technical: String,
    /// Layer index that controls marker visibility.
    pub layer: u8,
    /// World-space anchor coordinates.
    pub pos: [f32; 3],
}

/// Declarative 3D smoke-test hookup or block-off marker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SmokeEquipmentMarker {
    /// Marker identifier.
    pub id: String,
    /// Short badge text such as `IN` or `STOP`.
    pub tag: String,
    /// Plain-English label.
    pub label_plain: String,
    /// Shop-Tech label.
    pub label_technical: String,
    /// Marker kind: `cone` or `plug`.
    pub kind: String,
    /// Layer offset index applied during explode.
    pub layer: u8,
    /// World-space position.
    pub pos: [f32; 3],
}

/// Declarative directional pressurized leak jet for smoke-test simulation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LeakJetSpec {
    /// World-space seam origin.
    pub origin: [f32; 3],
    /// Outward unit-like escape direction vector.
    pub normal: [f32; 3],
    /// Initial jet speed in world units per second.
    pub speed: f32,
    /// Relative spawn rate multiplier.
    pub rate: f32,
    /// Layer offset index applied during explode.
    pub layer: u8,
}

/// Declarative smoke-test profile for one pressurized tract mode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SmokeProfileSpec {
    /// Smoke tract mode.
    pub mode: SmokeTestMode,
    /// Plain-English safety and inspection banner.
    pub banner_plain: String,
    /// Shop-Tech safety and inspection banner.
    pub banner_technical: String,
    /// Whether this mode carries a critical low-pressure safety warning.
    pub is_danger: bool,
    /// Component node focused when activating this mode.
    pub default_focus_node: String,
    /// Internal pressurized pipe centerlines for stage-1 smoke flow.
    pub tract_paths: Vec<Vec<[f32; 3]>>,
    /// Outward directional leak jets for stage-2 smoke escape.
    pub leak_jets: Vec<LeakJetSpec>,
    /// Injection cone and block-off plug markers.
    pub equipment: Vec<SmokeEquipmentMarker>,
}

/// Declarative camera orientation and zoom preset.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CameraPreset {
    /// Horizontal yaw in radians.
    pub yaw: f32,
    /// Vertical pitch in radians.
    pub pitch: f32,
    /// Zoom multiplier between 0.2 and 4.0.
    pub zoom: f32,
    /// Horizontal screen pan offset.
    pub pan_x: f32,
    /// Vertical screen pan offset.
    pub pan_y: f32,
}

/// Complete declarative 3D scene specification served by the locator API.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArchetypeSceneSpec {
    /// Engine archetype enum variant.
    pub archetype: EngineArchetype,
    /// Canonical lowercase archetype slug.
    pub slug: String,
    /// Plain-English display label.
    pub label_plain: String,
    /// Shop-Tech display label.
    pub label_technical: String,
    /// Declarative solid box primitives.
    pub boxes: Vec<BoxSpec>,
    /// Declarative hose, pipe, and harness tube primitives.
    pub tubes: Vec<TubeSpec>,
    /// Declarative component callout markers.
    pub markers: Vec<CalloutMarkerSpec>,
    /// Standard `ViewCube` camera presets keyed by face name.
    pub camera_presets: BTreeMap<String, CameraPreset>,
    /// Component focus camera presets keyed by node ID.
    pub part_focus_presets: BTreeMap<String, CameraPreset>,
    /// Smoke-test tract profiles keyed by mode slug.
    pub smoke_profiles: BTreeMap<String, SmokeProfileSpec>,
}

/// Validated UI command emitted by MCP or in-app diagnostic agents.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum LocatorDirective {
    /// Flies the 3D camera to a known component node.
    FocusNode {
        /// Target node identifier.
        node_id: String,
        /// Optional zoom multiplier between 0.2 and 4.0.
        zoom: Option<f32>,
    },
    /// Highlights one or more known 2D and 3D circuit nets.
    HighlightNets {
        /// Target net identifiers.
        net_ids: Vec<String>,
        /// Whether to pulse directional signal flow.
        pulse: bool,
    },
    /// Toggles visibility of a single 3D subsystem layer.
    SetLayer {
        /// Subsystem layer to toggle.
        layer: SpatialLayer,
        /// Desired visibility state.
        visible: bool,
    },
    /// Starts or switches the pressurized 3D smoke-test simulation.
    StartSmokeTest {
        /// Tract mode to pressurize.
        mode: SmokeTestMode,
    },
}

/// Returns the built-in clean-room spatial nodes and circuit nets for an archetype.
#[must_use]
pub fn default_locator_catalog(archetype: EngineArchetype) -> (Vec<SpatialNode>, Vec<CircuitNet>) {
    (default_nodes(archetype), default_nets())
}

#[expect(
    clippy::too_many_lines,
    reason = "declarative reference node catalog for engine bay archetypes"
)]
fn default_nodes(archetype: EngineArchetype) -> Vec<SpatialNode> {
    let intake_boot_plain = match archetype {
        EngineArchetype::Inline4Turbo => {
            "Silicone and rubber air hoses between the turbocharger, intercooler, and throttle body. Loose clamps or split couplers vent pressurized air under load."
        }
        _ => {
            "Rubber accordion hose between the Mass Airflow Sensor and throttle body. Flexing cracks the folds and lets unmeasured air sneak into the engine."
        }
    };
    let intake_boot_tech = match archetype {
        EngineArchetype::Inline4Turbo => {
            "Turbo charge pipe and silicone intercooler couplers. Split boots or loose T-bolt clamps cause underboost and rich-under-load or idle-lean trims."
        }
        _ => {
            "Post-MAF corrugated elastomer intake duct. Flex-fatigue cracks at lower pleats admit unmetered air, driving idle STFT above +15%."
        }
    };

    vec![
        SpatialNode {
            id: "intake-boot".to_owned(),
            label_plain: "Intake Boot".to_owned(),
            label_technical: "Post-MAF Intake Boot".to_owned(),
            layer: SpatialLayer::Intake,
            primary_net_id: "ref5v".to_owned(),
            summary_plain: intake_boot_plain.to_owned(),
            summary_technical: intake_boot_tech.to_owned(),
            probe: ProbeSpec {
                koeo_expected: "5.00 V".to_owned(),
                koer_expected: "2.1 g/s Idle".to_owned(),
                resistance_key_off: "Smoke Check".to_owned(),
                normal_range_label: "Normal: -5% to +5%".to_owned(),
                scope_kind: "flat_5v".to_owned(),
            },
            connector_id: None,
            access_note: None,
        },
        SpatialNode {
            id: "pcv-hose".to_owned(),
            label_plain: "Crankcase Vent Hose".to_owned(),
            label_technical: "PCV Breather Hose".to_owned(),
            layer: SpatialLayer::Intake,
            primary_net_id: "ref5v".to_owned(),
            summary_plain: "Short rubber hose pulling crankcase vapor from the valve cover into the intake. Heat hardens the rubber until it leaks vacuum at idle.".to_owned(),
            summary_technical: "Crankcase breather hose from valve cover PCV valve to intake plenum barb. Hardened rubber or split grommet creates a steady idle vacuum leak.".to_owned(),
            probe: ProbeSpec {
                koeo_expected: "0.0 inHg".to_owned(),
                koer_expected: "18.5 inHg".to_owned(),
                resistance_key_off: "Vacuum Only".to_owned(),
                normal_range_label: "Normal: 17 to 21 inHg".to_owned(),
                scope_kind: "flat_5v".to_owned(),
            },
            connector_id: None,
            access_note: None,
        },
        SpatialNode {
            id: "exhaust-flange".to_owned(),
            label_plain: "Exhaust Manifold Flange".to_owned(),
            label_technical: "Pre-B1S1 Exhaust Flange".to_owned(),
            layer: SpatialLayer::Exhaust,
            primary_net_id: "pin1".to_owned(),
            summary_plain: "Gasket joint right before the Upstream Oxygen Sensor. A small exhaust leak pulls outside air in and tricks the Engine Computer into adding extra fuel.".to_owned(),
            summary_technical: "Collector flange upstream of B1S1. Exhaust pulses draw ambient O2 across a blown gasket, causing false lean readings and positive fuel trims.".to_owned(),
            probe: ProbeSpec {
                koeo_expected: "0.45 V Bias".to_owned(),
                koer_expected: "0.12 to 0.86 V".to_owned(),
                resistance_key_off: "Cold Smoke".to_owned(),
                normal_range_label: "Normal: 0.1 to 0.9 V".to_owned(),
                scope_kind: "o2_switch".to_owned(),
            },
            connector_id: None,
            access_note: None,
        },
        SpatialNode {
            id: "b1s1-o2".to_owned(),
            label_plain: "Upstream Oxygen Sensor".to_owned(),
            label_technical: "B1S1 Heated O2 Sensor".to_owned(),
            layer: SpatialLayer::Exhaust,
            primary_net_id: "pin1".to_owned(),
            summary_plain: "Measures leftover oxygen in the exhaust before the catalytic converter and uses a built-in 12-volt heater to warm up quickly.".to_owned(),
            summary_technical: "Pre-catalyst Bank 1 Sensor 1 HO2S. 4-wire sensor with 12V fused heater supply, PCM low-side PWM control, and zirconia signal return.".to_owned(),
            probe: ProbeSpec {
                koeo_expected: "12.6 V Pin 3".to_owned(),
                koer_expected: "0.12 to 0.86 V".to_owned(),
                resistance_key_off: "5.8 Ohms Cold".to_owned(),
                normal_range_label: "Heater: 4 to 10 Ohms".to_owned(),
                scope_kind: "o2_switch".to_owned(),
            },
            connector_id: None,
            access_note: None,
        },
        SpatialNode {
            id: "maf-sensor".to_owned(),
            label_plain: "Mass Airflow Sensor".to_owned(),
            label_technical: "MAF + IAT Sensor".to_owned(),
            layer: SpatialLayer::Intake,
            primary_net_id: "ref5v".to_owned(),
            summary_plain: "Measures how much air enters the engine after the air filter. Contamination or a dropped 5-volt reference skews fuel delivery.".to_owned(),
            summary_technical: "Hot-film MAF sensor sharing regulated 5V reference rail. Verify 5.0V KOEO reference and clean airflow scaling across RPM.".to_owned(),
            probe: ProbeSpec {
                koeo_expected: "5.00 V Ref".to_owned(),
                koer_expected: "2.1 g/s Idle".to_owned(),
                resistance_key_off: "> 10 kOhms".to_owned(),
                normal_range_label: "Ref: 4.95 to 5.05 V".to_owned(),
                scope_kind: "flat_5v".to_owned(),
            },
            connector_id: None,
            access_note: None,
        },
    ]
}

fn default_nets() -> Vec<CircuitNet> {
    vec![
        CircuitNet {
            id: "pin1".to_owned(),
            kind: NetKind::Signal,
            label_plain: "Oxygen Sensor Signal".to_owned(),
            label_technical: "B1S1 O2 Signal".to_owned(),
            wire_color: "Green/White".to_owned(),
            pin_number: "1".to_owned(),
        },
        CircuitNet {
            id: "pin2".to_owned(),
            kind: NetKind::SensorGround,
            label_plain: "Sensor Ground Return".to_owned(),
            label_technical: "SGND Return".to_owned(),
            wire_color: "Black/Blue".to_owned(),
            pin_number: "2".to_owned(),
        },
        CircuitNet {
            id: "pin3".to_owned(),
            kind: NetKind::Battery12V,
            label_plain: "Heater 12-Volt Power".to_owned(),
            label_technical: "HO2S Heater B+".to_owned(),
            wire_color: "White/Red".to_owned(),
            pin_number: "3".to_owned(),
        },
        CircuitNet {
            id: "pin4".to_owned(),
            kind: NetKind::HeaterPwm,
            label_plain: "Heater Ground Control".to_owned(),
            label_technical: "HO2S Heater Low-Side PWM".to_owned(),
            wire_color: "Yellow/Black".to_owned(),
            pin_number: "4".to_owned(),
        },
        CircuitNet {
            id: "ref5v".to_owned(),
            kind: NetKind::Ref5V,
            label_plain: "Shared 5-Volt Sensor Rail".to_owned(),
            label_technical: "5V_REF_A Splice S104".to_owned(),
            wire_color: "Light Green/Red".to_owned(),
            pin_number: "2K".to_owned(),
        },
    ]
}

fn default_pinouts() -> Vec<PinoutRowSpec> {
    vec![
        PinoutRowSpec {
            wire_id: "pin1".to_owned(),
            pin_number: "1".to_owned(),
            circuit_plain: "Sensor Signal".to_owned(),
            circuit_technical: "B1S1 O2 Signal".to_owned(),
            wire_color: "Green/White".to_owned(),
            swatch_color: "#26a439".to_owned(),
            live_label: "0.12 to 0.86 V".to_owned(),
            node_id: None,
            connector_id: None,
            notes: None,
        },
        PinoutRowSpec {
            wire_id: "pin2".to_owned(),
            pin_number: "2".to_owned(),
            circuit_plain: "Signal Return".to_owned(),
            circuit_technical: "SGND Return".to_owned(),
            wire_color: "Black/Blue".to_owned(),
            swatch_color: "#8b909d".to_owned(),
            live_label: "< 0.05 V".to_owned(),
            node_id: None,
            connector_id: None,
            notes: None,
        },
        PinoutRowSpec {
            wire_id: "pin3".to_owned(),
            pin_number: "3".to_owned(),
            circuit_plain: "Heater Power".to_owned(),
            circuit_technical: "HO2S Heater B+".to_owned(),
            wire_color: "White/Red".to_owned(),
            swatch_color: "#e5484d".to_owned(),
            live_label: "12.6 V".to_owned(),
            node_id: None,
            connector_id: None,
            notes: None,
        },
        PinoutRowSpec {
            wire_id: "pin4".to_owned(),
            pin_number: "4".to_owned(),
            circuit_plain: "Heater Control".to_owned(),
            circuit_technical: "HO2S Heater PWM".to_owned(),
            wire_color: "Yellow/Black".to_owned(),
            swatch_color: "#cdac08".to_owned(),
            live_label: "PWM Duty".to_owned(),
            node_id: None,
            connector_id: None,
            notes: None,
        },
    ]
}

fn default_fault_models() -> Vec<FaultModelSpec> {
    vec![
        FaultModelSpec {
            key: "normal".to_owned(),
            label_plain: "Normal".to_owned(),
            label_technical: "Normal".to_owned(),
            status_label: "In Spec".to_owned(),
            status_code: "ok".to_owned(),
            badge: "NORMAL".to_owned(),
            guidance_plain: "Voltage switches cleanly between 0.1 and 0.9 volts once warm, showing the Upstream Oxygen Sensor and its wiring are healthy.".to_owned(),
            guidance_technical: "Healthy closed-loop zirconia switching 0.12-0.86V at ~1-2 Hz with 12.6V KOEO heater B+ on Pin 3.".to_owned(),
            highlighted_wire_id: "pin1".to_owned(),
            scope_mode: "o2_switch".to_owned(),
        },
        FaultModelSpec {
            key: "short_gnd".to_owned(),
            label_plain: "0.0 Volts".to_owned(),
            label_technical: "0.0 V Short/Open".to_owned(),
            status_label: "Service Soon".to_owned(),
            status_code: "danger".to_owned(),
            badge: "0.0V FAULT".to_owned(),
            guidance_plain: "Zero volts on a powered wire points to a blown fuse, a broken supply wire, or a shorted sensor pulling the shared 5-volt rail down. Unplug one sensor at a time while watching your meter.".to_owned(),
            guidance_technical: "0.0V on 5V_REF or B+ indicates open fuse/supply or shorted transducer on shared splice S104. Disconnect sensors sequentially until bus recovers.".to_owned(),
            highlighted_wire_id: "ref5v".to_owned(),
            scope_mode: "flat_0v".to_owned(),
        },
        FaultModelSpec {
            key: "open_gnd".to_owned(),
            label_plain: "5.0 Volts on Signal".to_owned(),
            label_technical: "5.0 V Signal Float".to_owned(),
            status_label: "Service Soon".to_owned(),
            status_code: "warn".to_owned(),
            badge: "OPEN GROUND".to_owned(),
            guidance_plain: "Because the sensor lost its ground wire, the 5-volt supply has nowhere to drain and pushes the signal wire all the way to 5 volts. Check the sensor ground return pin.".to_owned(),
            guidance_technical: "Signal pegged at 5.0V points to open SGND return at Pin 2 or splice. Backprobe SGND-to-battery-negative KOEO; >0.2V confirms high resistance.".to_owned(),
            highlighted_wire_id: "pin2".to_owned(),
            scope_mode: "flat_5v".to_owned(),
        },
        FaultModelSpec {
            key: "short_12v".to_owned(),
            label_plain: "12.6 Volts".to_owned(),
            label_technical: "12.6 V Short to B+".to_owned(),
            status_label: "Stop Driving".to_owned(),
            status_code: "danger".to_owned(),
            badge: "SHORT TO 12V".to_owned(),
            guidance_plain: "Battery voltage on a low-voltage sensor signal wire means melted insulation near the hot exhaust pipe is touching the 12-volt heater wire. Inspect the loom before replacing parts.".to_owned(),
            guidance_technical: "Signal shorted to 12V heater B+ inside exhaust loom. Unplug sensor and Engine Computer before continuity checks to avoid damaging ADC input.".to_owned(),
            highlighted_wire_id: "pin3".to_owned(),
            scope_mode: "flat_12v".to_owned(),
        },
    ]
}

fn extract_session_metrics(
    analysis: Option<&SessionAnalysis>,
    session_label: Option<String>,
) -> SessionMetricsSummary {
    let Some(a) = analysis else {
        return SessionMetricsSummary {
            attached: false,
            session_label: None,
            idle_trim_pct: None,
            cruise_trim_pct: None,
            normal_min_pct: -5.0,
            normal_max_pct: 5.0,
        };
    };

    let idle_trim_pct = a
        .trim_by_map
        .iter()
        .find(|b| b.sample_count > 0 && b.label.to_ascii_lowercase().contains("idle"))
        .or_else(|| {
            a.trim_by_rpm
                .iter()
                .find(|b| b.sample_count > 0 && b.label.contains("<1000"))
        })
        .map(|b| (b.mean_total * 10.0).round() / 10.0);

    let cruise_trim_pct = a
        .trim_by_map
        .iter()
        .find(|b| b.sample_count > 0 && b.label.to_ascii_lowercase().contains("cruise"))
        .or_else(|| {
            a.trim_by_rpm
                .iter()
                .find(|b| b.sample_count > 0 && b.label.contains("2000"))
        })
        .map(|b| (b.mean_total * 10.0).round() / 10.0);

    SessionMetricsSummary {
        attached: true,
        session_label,
        idle_trim_pct,
        cruise_trim_pct,
        normal_min_pct: -5.0,
        normal_max_pct: 5.0,
    }
}

/// Returns the declarative 3D geometry, smoke tracts, and camera presets for an archetype.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "declarative 3D engine archetype geometry catalog"
)]
pub fn archetype_scene_spec(archetype: EngineArchetype) -> ArchetypeSceneSpec {
    let mut boxes = vec![
        box_spec(
            0.0, -44.0, 0.0, 52.0, 22.0, 128.0, "#252932", 1, None, None, None,
        ),
        box_spec(
            0.0,
            -10.0,
            0.0,
            56.0,
            48.0,
            134.0,
            "#3b4250",
            1,
            Some("bp-block"),
            Some("Cast Iron Engine Block"),
            Some("Engine Block"),
        ),
        box_spec(
            0.0, 24.0, 0.0, 62.0, 22.0, 136.0, "#7b8494", 1, None, None, None,
        ),
        box_spec(
            -14.0,
            42.0,
            0.0,
            24.0,
            15.0,
            132.0,
            "#9aa3b2",
            1,
            Some("valve-cover"),
            Some("Twin-Cam Valve Cover"),
            Some("DOHC Valve Cover"),
        ),
        box_spec(
            14.0, 42.0, 0.0, 24.0, 15.0, 132.0, "#9aa3b2", 1, None, None, None,
        ),
        box_spec(
            0.0,
            -6.0,
            148.0,
            114.0,
            66.0,
            16.0,
            "#4e6873",
            1,
            Some("radiator"),
            Some("Front Radiator"),
            Some("Radiator"),
        ),
        box_spec(
            -66.0,
            28.0,
            -4.0,
            26.0,
            24.0,
            106.0,
            "#8d96a6",
            2,
            Some("intake-plenum"),
            Some("Intake Manifold Plenum"),
            Some("Intake Plenum"),
        ),
        box_spec(
            -66.0,
            30.0,
            58.0,
            20.0,
            20.0,
            18.0,
            "#6f7889",
            2,
            Some("throttle-body"),
            Some("Throttle Body"),
            Some("Throttle Body"),
        ),
        box_spec(
            -10.0,
            22.0,
            118.0,
            26.0,
            20.0,
            28.0,
            "#475060",
            2,
            Some("maf-sensor"),
            Some("Mass Airflow Sensor"),
            Some("MAF + IAT Sensor"),
        ),
        box_spec(
            -38.0,
            38.0,
            -2.0,
            12.0,
            10.0,
            112.0,
            "#9647bf",
            3,
            Some("fuel-rail"),
            Some("Fuel Rail and Injectors"),
            Some("Fuel Rail"),
        ),
        box_spec(
            12.0,
            42.0,
            -74.0,
            28.0,
            18.0,
            22.0,
            "#5b4bb5",
            4,
            Some("coil-pack"),
            Some("Ignition Coil Pack"),
            Some("Ignition Coil Pack"),
        ),
        box_spec(
            74.0,
            -28.0,
            -28.0,
            24.0,
            24.0,
            10.0,
            "#cd9036",
            5,
            Some("exhaust-flange"),
            Some("Exhaust Manifold Flange"),
            Some("Pre-B1S1 Exhaust Flange"),
        ),
        box_spec(
            68.0,
            -40.0,
            -106.0,
            26.0,
            22.0,
            46.0,
            "#756050",
            5,
            Some("cat-converter"),
            Some("Catalytic Converter"),
            Some("Catalytic Converter"),
        ),
        box_spec(
            -28.0, 30.0, -130.0, 32.0, 20.0, 12.0, "#2e3b4e", 6, None, None, None,
        ),
    ];

    let mut tubes = default_base_tubes();

    append_archetype_variant(archetype, &mut boxes, &mut tubes);

    let mut markers = vec![
        CalloutMarkerSpec {
            id: "intake-boot".to_owned(),
            tag: "#1".to_owned(),
            label_plain: "Intake Boot".to_owned(),
            label_technical: "Intake Boot".to_owned(),
            layer: 2,
            pos: [-52.0, 34.0, 108.0],
        },
        CalloutMarkerSpec {
            id: "pcv-hose".to_owned(),
            tag: "#2".to_owned(),
            label_plain: "Vent Hose".to_owned(),
            label_technical: "PCV Hose".to_owned(),
            layer: 2,
            pos: [-46.0, 56.0, -12.0],
        },
        CalloutMarkerSpec {
            id: "exhaust-flange".to_owned(),
            tag: "#3".to_owned(),
            label_plain: "Exhaust Flange".to_owned(),
            label_technical: "Exhaust Flange".to_owned(),
            layer: 5,
            pos: [78.0, -16.0, -28.0],
        },
        CalloutMarkerSpec {
            id: "b1s1-o2".to_owned(),
            tag: "#4".to_owned(),
            label_plain: "Oxygen Sensor".to_owned(),
            label_technical: "B1S1 O2".to_owned(),
            layer: 5,
            pos: [98.0, -2.0, -46.0],
        },
    ];
    if archetype == EngineArchetype::Inline4Turbo {
        markers.push(CalloutMarkerSpec {
            id: "turbocharger".to_owned(),
            tag: "T".to_owned(),
            label_plain: "Turbocharger".to_owned(),
            label_technical: "Turbo".to_owned(),
            layer: 5,
            pos: [72.0, 44.0, 36.0],
        });
    }

    ArchetypeSceneSpec {
        archetype,
        slug: archetype.slug().to_owned(),
        label_plain: archetype.label_plain().to_owned(),
        label_technical: archetype.label_technical().to_owned(),
        boxes,
        tubes,
        markers,
        camera_presets: default_camera_presets(),
        part_focus_presets: default_part_focus_presets(),
        smoke_profiles: default_smoke_profiles(),
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "declarative 3D geometry overrides for Inline4Turbo, Inline6, V6, V8, and Boxer4"
)]
fn append_archetype_variant(
    archetype: EngineArchetype,
    boxes: &mut Vec<BoxSpec>,
    tubes: &mut Vec<TubeSpec>,
) {
    match archetype {
        EngineArchetype::Inline4Na => {}
        EngineArchetype::Inline4Turbo => {
            boxes.push(box_spec(
                0.0,
                -28.0,
                174.0,
                108.0,
                34.0,
                16.0,
                "#479ec2",
                2,
                Some("intercooler"),
                Some("Front-Mount Intercooler"),
                Some("FMIC Intercooler"),
            ));
            boxes.push(shaped_spec(
                68.0,
                20.0,
                12.0,
                30.0,
                30.0,
                14.0,
                "#9c623d",
                5,
                Some("turbocharger"),
                Some("Turbocharger Turbine Scroll"),
                Some("Turbo Hot-Side Volute"),
                "torus",
            ));
            boxes.push(shaped_spec(
                68.0,
                20.0,
                26.0,
                16.0,
                16.0,
                14.0,
                "#4f5766",
                5,
                Some("turbocharger"),
                Some("Turbocharger Center Cartridge"),
                Some("Turbo CHRA"),
                "cylinder",
            ));
            boxes.push(shaped_spec(
                68.0,
                20.0,
                40.0,
                34.0,
                34.0,
                16.0,
                "#c4cddb",
                2,
                Some("turbocharger"),
                Some("Turbocharger Compressor Scroll"),
                Some("Turbo Cold-Side Volute"),
                "torus",
            ));
            boxes.push(shaped_spec(
                68.0,
                20.0,
                53.0,
                18.0,
                18.0,
                12.0,
                "#8d96a6",
                2,
                Some("turbocharger"),
                Some("Turbocharger Compressor Inlet"),
                Some("Compressor Inlet Bellmouth"),
                "cylinder",
            ));
            boxes.push(shaped_spec(
                52.0,
                38.0,
                30.0,
                11.0,
                11.0,
                16.0,
                "#cdac08",
                5,
                Some("turbocharger"),
                Some("Wastegate Actuator"),
                Some("Wastegate Actuator"),
                "cylinder",
            ));
            boxes.push(shaped_spec(
                -66.0,
                18.0,
                108.0,
                14.0,
                16.0,
                14.0,
                "#5ac8fa",
                2,
                Some("diverter-valve"),
                Some("Turbo Diverter Valve"),
                Some("BOV / Diverter Valve"),
                "cylinder",
            ));
            tubes.push(tube_spec(
                vec![
                    [68.0, 10.0, 44.0],
                    [68.0, -14.0, 122.0],
                    [46.0, -28.0, 166.0],
                ],
                6.5,
                "#c27847",
                2,
                None,
                None,
                None,
                None,
                false,
                false,
            ));
            tubes.push(tube_spec(
                vec![
                    [-46.0, -28.0, 166.0],
                    [-66.0, 10.0, 120.0],
                    [-66.0, 28.0, 72.0],
                ],
                6.8,
                "#479ec2",
                2,
                Some("intake-boot"),
                None,
                Some("Turbo Charge Pipe Coupler"),
                Some("Cold-Side Charge Coupler"),
                false,
                false,
            ));
        }
        EngineArchetype::Inline6 => {
            boxes.push(box_spec(
                0.0,
                -10.0,
                -82.0,
                56.0,
                48.0,
                44.0,
                "#3b4250",
                1,
                Some("i6-rear-cyls"),
                Some("Rear Inline-6 Cylinders"),
                Some("Cylinders 5-6 Block"),
            ));
            boxes.push(box_spec(
                0.0, 24.0, -82.0, 62.0, 22.0, 44.0, "#7b8494", 1, None, None, None,
            ));
            boxes.push(box_spec(
                0.0, 42.0, -82.0, 52.0, 15.0, 42.0, "#9aa3b2", 1, None, None, None,
            ));
            for z_pos in [-70.0_f32, -94.0] {
                tubes.push(tube_spec(
                    vec![[-30.0, 22.0, z_pos], [-58.0, 26.0, z_pos]],
                    5.5,
                    "#7c8698",
                    2,
                    None,
                    None,
                    None,
                    None,
                    false,
                    false,
                ));
                tubes.push(tube_spec(
                    vec![
                        [31.0, 22.0, z_pos],
                        [62.0, 18.0, z_pos],
                        [74.0, -26.0, -48.0],
                    ],
                    6.8,
                    "#b57a4a",
                    5,
                    None,
                    None,
                    None,
                    None,
                    false,
                    false,
                ));
            }
        }
        EngineArchetype::V6 | EngineArchetype::V8 => {
            let depth = if archetype == EngineArchetype::V8 {
                148.0
            } else {
                114.0
            };
            boxes.push(box_spec(
                -42.0,
                32.0,
                0.0,
                32.0,
                26.0,
                depth,
                "#8a93a3",
                1,
                Some("bank-2-head"),
                Some("Left Cylinder Bank"),
                Some("Bank 2 Cylinder Head"),
            ));
            boxes.push(box_spec(
                42.0,
                32.0,
                0.0,
                32.0,
                26.0,
                depth,
                "#8a93a3",
                1,
                Some("bank-1-head"),
                Some("Right Cylinder Bank"),
                Some("Bank 1 Cylinder Head"),
            ));
            boxes.push(box_spec(
                0.0,
                48.0,
                0.0,
                46.0,
                16.0,
                depth - 14.0,
                "#6d7686",
                2,
                Some("valley-intake"),
                Some("Central Valley Intake Manifold"),
                Some("Valley Plenum"),
            ));
            tubes.push(tube_spec(
                vec![
                    [-58.0, 16.0, 20.0],
                    [-78.0, -14.0, -24.0],
                    [-68.0, -40.0, -106.0],
                ],
                8.2,
                "#b57a4a",
                5,
                Some("bank-2-exhaust"),
                None,
                Some("Left Bank Exhaust Header"),
                Some("Bank 2 Exhaust Manifold"),
                false,
                false,
            ));
            boxes.push(box_spec(
                -68.0,
                -40.0,
                -106.0,
                24.0,
                20.0,
                42.0,
                "#756050",
                5,
                Some("cat-bank-2"),
                Some("Left Bank Catalytic Converter"),
                Some("Bank 2 Cat"),
            ));
        }
        EngineArchetype::Boxer4 => {
            boxes.push(box_spec(
                -56.0,
                -6.0,
                0.0,
                44.0,
                32.0,
                104.0,
                "#8a93a3",
                1,
                Some("boxer-bank-left"),
                Some("Left Horizontal Cylinder Bank"),
                Some("Boxer Bank 2 Head"),
            ));
            boxes.push(box_spec(
                56.0,
                -6.0,
                0.0,
                44.0,
                32.0,
                104.0,
                "#8a93a3",
                1,
                Some("boxer-bank-right"),
                Some("Right Horizontal Cylinder Bank"),
                Some("Boxer Bank 1 Head"),
            ));
            boxes.push(box_spec(
                0.0,
                36.0,
                0.0,
                56.0,
                18.0,
                94.0,
                "#9c4a4a",
                2,
                Some("boxer-intake"),
                Some("Top-Mount Boxer Intake Manifold"),
                Some("Boxer Spider Intake"),
            ));
            tubes.push(tube_spec(
                vec![
                    [-56.0, -24.0, 24.0],
                    [-44.0, -48.0, 36.0],
                    [20.0, -48.0, 36.0],
                    [68.0, -34.0, -24.0],
                ],
                7.6,
                "#b57a4a",
                5,
                Some("boxer-under-header"),
                None,
                Some("Under-Engine Crossover Exhaust Header"),
                Some("Boxer UEL Crossover Header"),
                false,
                false,
            ));
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "declarative 3D box primitive helper matching BoxSpec fields"
)]
fn box_spec(
    cx: f32,
    cy: f32,
    cz: f32,
    w: f32,
    h: f32,
    d: f32,
    color: &str,
    layer: u8,
    id: Option<&str>,
    label_plain: Option<&str>,
    label_technical: Option<&str>,
) -> BoxSpec {
    BoxSpec {
        cx,
        cy,
        cz,
        w,
        h,
        d,
        color: color.to_owned(),
        layer,
        id: id.map(str::to_owned),
        label_plain: label_plain.map(str::to_owned),
        label_technical: label_technical.map(str::to_owned),
        shape: None,
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "declarative 3D shaped primitive helper matching BoxSpec fields"
)]
fn shaped_spec(
    cx: f32,
    cy: f32,
    cz: f32,
    w: f32,
    h: f32,
    d: f32,
    color: &str,
    layer: u8,
    id: Option<&str>,
    label_plain: Option<&str>,
    label_technical: Option<&str>,
    shape: &str,
) -> BoxSpec {
    BoxSpec {
        cx,
        cy,
        cz,
        w,
        h,
        d,
        color: color.to_owned(),
        layer,
        id: id.map(str::to_owned),
        label_plain: label_plain.map(str::to_owned),
        label_technical: label_technical.map(str::to_owned),
        shape: Some(shape.to_owned()),
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "declarative 3D tube primitive helper matching TubeSpec fields"
)]
fn tube_spec(
    points: Vec<[f32; 3]>,
    radius: f32,
    color: &str,
    layer: u8,
    id: Option<&str>,
    wire_id: Option<&str>,
    label_plain: Option<&str>,
    label_technical: Option<&str>,
    solid_in_smoke: bool,
    reveal_with_wiring: bool,
) -> TubeSpec {
    TubeSpec {
        points,
        radius,
        color: color.to_owned(),
        layer,
        id: id.map(str::to_owned),
        wire_id: wire_id.map(str::to_owned),
        label_plain: label_plain.map(str::to_owned),
        label_technical: label_technical.map(str::to_owned),
        solid_in_smoke,
        reveal_with_wiring,
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "declarative 3D hose, exhaust, and harness tube catalog"
)]
fn default_base_tubes() -> Vec<TubeSpec> {
    let mut tubes = Vec::new();
    for z_pos in [-38.0_f32, -12.0, 14.0, 40.0] {
        tubes.push(tube_spec(
            vec![[-30.0, 22.0, z_pos], [-58.0, 26.0, z_pos]],
            5.5,
            "#7c8698",
            2,
            None,
            None,
            None,
            None,
            false,
            false,
        ));
        tubes.push(tube_spec(
            vec![[12.0, 48.0, -68.0], [0.0, 46.0, z_pos]],
            2.6,
            "#7c6be0",
            4,
            None,
            None,
            None,
            None,
            true,
            true,
        ));
    }
    tubes.push(tube_spec(
        vec![
            [-66.0, 30.0, 68.0],
            [-60.0, 28.0, 96.0],
            [-40.0, 26.0, 114.0],
            [-22.0, 24.0, 118.0],
        ],
        9.5,
        "#323846",
        2,
        Some("intake-boot"),
        None,
        Some("Intake Boot"),
        Some("Post-MAF Intake Boot"),
        false,
        false,
    ));
    tubes.push(tube_spec(
        vec![
            [-22.0, 48.0, -12.0],
            [-46.0, 50.0, -12.0],
            [-58.0, 36.0, -12.0],
        ],
        4.2,
        "#4d586e",
        2,
        Some("pcv-hose"),
        None,
        Some("Crankcase Vent Hose"),
        Some("PCV Breather Hose"),
        false,
        false,
    ));
    for (idx, z_pos) in [-42.0_f32, -14.0, 14.0, 42.0].into_iter().enumerate() {
        let collector_z = if idx < 2 { -24.0 } else { 20.0 };
        tubes.push(tube_spec(
            vec![
                [31.0, 22.0, z_pos],
                [62.0, 18.0, z_pos],
                [72.0, -4.0, collector_z],
                [74.0, -26.0, -18.0],
            ],
            7.2,
            "#b57a4a",
            5,
            None,
            None,
            None,
            None,
            false,
            false,
        ));
    }
    tubes.push(tube_spec(
        vec![
            [74.0, -28.0, -32.0],
            [72.0, -36.0, -78.0],
            [66.0, -42.0, -138.0],
        ],
        10.5,
        "#8f6748",
        5,
        None,
        None,
        None,
        None,
        false,
        false,
    ));
    tubes.push(tube_spec(
        vec![[74.0, -26.0, -46.0], [96.0, -10.0, -46.0]],
        6.0,
        "#cdac08",
        5,
        Some("b1s1-o2"),
        Some("pin1"),
        Some("Upstream Oxygen Sensor"),
        Some("B1S1 Heated O2 Sensor"),
        true,
        false,
    ));
    tubes.push(tube_spec(
        vec![
            [96.0, -10.0, -46.0],
            [94.0, 24.0, -54.0],
            [64.0, 38.0, -106.0],
            [-20.0, 32.0, -126.0],
        ],
        3.4,
        "#26a439",
        6,
        None,
        Some("pin1"),
        None,
        None,
        true,
        false,
    ));
    tubes.push(tube_spec(
        vec![
            [96.0, -10.0, -42.0],
            [90.0, 20.0, -50.0],
            [60.0, 34.0, -102.0],
            [-20.0, 28.0, -126.0],
        ],
        3.0,
        "#e5484d",
        6,
        None,
        Some("pin3"),
        None,
        None,
        true,
        false,
    ));
    tubes.push(tube_spec(
        vec![
            [96.0, -10.0, -50.0],
            [98.0, 28.0, -58.0],
            [68.0, 42.0, -110.0],
            [-20.0, 36.0, -126.0],
        ],
        3.0,
        "#cdac08",
        6,
        None,
        Some("pin4"),
        None,
        None,
        true,
        false,
    ));
    tubes.push(tube_spec(
        vec![
            [-28.0, 30.0, -124.0],
            [-86.0, 36.0, -68.0],
            [-86.0, 32.0, 58.0],
            [-42.0, 28.0, 118.0],
            [-8.0, 24.0, 122.0],
        ],
        3.4,
        "#479ec2",
        6,
        None,
        Some("ref5v"),
        None,
        None,
        true,
        false,
    ));
    tubes.push(tube_spec(
        vec![
            [-68.0, 12.0, -40.0],
            [-98.0, -10.0, -76.0],
            [-108.0, -28.0, -128.0],
        ],
        3.8,
        "#e5484d",
        7,
        Some("g101"),
        None,
        Some("Intake Manifold Ground Strap"),
        Some("G101 Intake Ground"),
        true,
        false,
    ));
    tubes.push(tube_spec(
        vec![
            [26.0, -18.0, -88.0],
            [76.0, -34.0, -118.0],
            [98.0, -40.0, -130.0],
        ],
        3.8,
        "#8b909d",
        7,
        Some("g102"),
        None,
        Some("Firewall Ground Strap"),
        Some("G102 Firewall Ground"),
        true,
        false,
    ));
    tubes
}

fn default_camera_presets() -> BTreeMap<String, CameraPreset> {
    BTreeMap::from([
        (
            "iso".to_owned(),
            CameraPreset {
                yaw: 0.68,
                pitch: 0.44,
                zoom: 1.08,
                pan_x: 0.0,
                pan_y: 16.0,
            },
        ),
        (
            "front".to_owned(),
            CameraPreset {
                yaw: 0.0,
                pitch: 0.16,
                zoom: 1.12,
                pan_x: 0.0,
                pan_y: 18.0,
            },
        ),
        (
            "back".to_owned(),
            CameraPreset {
                yaw: std::f32::consts::PI,
                pitch: 0.22,
                zoom: 1.12,
                pan_x: 0.0,
                pan_y: 18.0,
            },
        ),
        (
            "left".to_owned(),
            CameraPreset {
                yaw: -std::f32::consts::FRAC_PI_2,
                pitch: 0.24,
                zoom: 1.16,
                pan_x: 0.0,
                pan_y: 16.0,
            },
        ),
        (
            "right".to_owned(),
            CameraPreset {
                yaw: std::f32::consts::FRAC_PI_2,
                pitch: 0.24,
                zoom: 1.16,
                pan_x: 0.0,
                pan_y: 16.0,
            },
        ),
        (
            "top".to_owned(),
            CameraPreset {
                yaw: 0.02,
                pitch: 1.28,
                zoom: 1.05,
                pan_x: 0.0,
                pan_y: 10.0,
            },
        ),
    ])
}

fn default_part_focus_presets() -> BTreeMap<String, CameraPreset> {
    BTreeMap::from([
        (
            "intake-boot".to_owned(),
            CameraPreset {
                yaw: -0.82,
                pitch: 0.42,
                zoom: 1.48,
                pan_x: 46.0,
                pan_y: 22.0,
            },
        ),
        (
            "pcv-hose".to_owned(),
            CameraPreset {
                yaw: -0.58,
                pitch: 0.62,
                zoom: 1.55,
                pan_x: 28.0,
                pan_y: 12.0,
            },
        ),
        (
            "exhaust-flange".to_owned(),
            CameraPreset {
                yaw: 0.96,
                pitch: 0.36,
                zoom: 1.52,
                pan_x: -48.0,
                pan_y: 26.0,
            },
        ),
        (
            "b1s1-o2".to_owned(),
            CameraPreset {
                yaw: 1.12,
                pitch: 0.32,
                zoom: 1.62,
                pan_x: -62.0,
                pan_y: 34.0,
            },
        ),
        (
            "maf-sensor".to_owned(),
            CameraPreset {
                yaw: -0.68,
                pitch: 0.48,
                zoom: 1.45,
                pan_x: 64.0,
                pan_y: 20.0,
            },
        ),
    ])
}

fn default_smoke_profiles() -> BTreeMap<String, SmokeProfileSpec> {
    BTreeMap::from([
        (
            "intake".to_owned(),
            SmokeProfileSpec {
                mode: SmokeTestMode::Intake,
                banner_plain: "Safe Intake Limit (1 to 5 pounds per square inch): Feed gentle smoke at the airbox inlet and watch for white jets escaping sideways out of the Intake Boot or Crankcase Vent Hose.".to_owned(),
                banner_technical: "Intake Vacuum Test (1-5 PSI): Inject post-MAF with airbox capped. Watch #1 Intake Boot pleats and #2 PCV hose barb.".to_owned(),
                is_danger: false,
                default_focus_node: "intake-boot".to_owned(),
                tract_paths: vec![vec![
                    [-4.0, 22.0, 138.0],
                    [-24.0, 24.0, 122.0],
                    [-56.0, 26.0, 106.0],
                    [-68.0, 30.0, 68.0],
                    [-66.0, 28.0, 10.0],
                    [-46.0, 46.0, -12.0],
                ]],
                leak_jets: vec![
                    LeakJetSpec { origin: [-58.0, 24.0, 106.0], normal: [-1.0, -0.15, 0.35], speed: 58.0, rate: 2.2, layer: 2 },
                    LeakJetSpec { origin: [-48.0, 46.0, -12.0], normal: [-0.85, 0.45, -0.25], speed: 44.0, rate: 1.4, layer: 2 },
                ],
                equipment: vec![
                    SmokeEquipmentMarker { id: "cone".to_owned(), tag: "IN".to_owned(), label_plain: "Smoke Cone".to_owned(), label_technical: "Smoke Cone".to_owned(), kind: "cone".to_owned(), layer: 2, pos: [-4.0, 22.0, 138.0] },
                    SmokeEquipmentMarker { id: "plug".to_owned(), tag: "STOP".to_owned(), label_plain: "Block-Off Plug".to_owned(), label_technical: "Block-Off Plug".to_owned(), kind: "plug".to_owned(), layer: 2, pos: [-68.0, 34.0, 58.0] },
                ],
            },
        ),
        (
            "boost".to_owned(),
            SmokeProfileSpec {
                mode: SmokeTestMode::Boost,
                banner_plain: "Turbo Charge Limit (10 to 15 pounds per square inch): Disconnect and cap the crankcase vent before pressurizing so seals stay safe.".to_owned(),
                banner_technical: "Boost Leak Test (10-15 PSI): Cap turbo inlet and isolate crankcase vent. Inspect intercooler couplers and charge clamps.".to_owned(),
                is_danger: false,
                default_focus_node: "intake-boot".to_owned(),
                tract_paths: vec![vec![
                    [64.0, 4.0, 34.0],
                    [64.0, -18.0, 120.0],
                    [46.0, -28.0, 166.0],
                    [-46.0, -28.0, 166.0],
                    [-66.0, 10.0, 120.0],
                    [-66.0, 28.0, 72.0],
                ]],
                leak_jets: vec![
                    LeakJetSpec { origin: [-64.0, 16.0, 112.0], normal: [-1.0, 0.1, 0.3], speed: 70.0, rate: 2.4, layer: 2 },
                ],
                equipment: vec![
                    SmokeEquipmentMarker { id: "cone".to_owned(), tag: "IN".to_owned(), label_plain: "Turbo Inlet Cone".to_owned(), label_technical: "Turbo Inlet Cone".to_owned(), kind: "cone".to_owned(), layer: 2, pos: [64.0, 8.0, 40.0] },
                    SmokeEquipmentMarker { id: "plug".to_owned(), tag: "STOP".to_owned(), label_plain: "Vent Cap".to_owned(), label_technical: "PCV Cap".to_owned(), kind: "plug".to_owned(), layer: 2, pos: [-46.0, 50.0, -12.0] },
                ],
            },
        ),
        (
            "evap".to_owned(),
            SmokeProfileSpec {
                mode: SmokeTestMode::Evap,
                banner_plain: "Safety Limit: Keep Fuel Vapor System pressure strictly under 1 pound per square inch. Higher pressure can rupture fuel tank seals and sensors.".to_owned(),
                banner_technical: "EVAP WARNING (< 1 PSI MAX): Exceeding 1 PSI ruptures FTP sensor and charcoal canister seals. Command vent valve closed.".to_owned(),
                is_danger: true,
                default_focus_node: "pcv-hose".to_owned(),
                tract_paths: vec![vec![
                    [-4.0, 22.0, 138.0],
                    [-42.0, 30.0, 70.0],
                    [-46.0, 46.0, -12.0],
                ]],
                leak_jets: vec![
                    LeakJetSpec { origin: [-48.0, 46.0, -12.0], normal: [-0.9, 0.25, 0.2], speed: 26.0, rate: 1.2, layer: 2 },
                ],
                equipment: vec![
                    SmokeEquipmentMarker { id: "cone".to_owned(), tag: "IN".to_owned(), label_plain: "Vapor Service Port".to_owned(), label_technical: "EVAP Service Port".to_owned(), kind: "cone".to_owned(), layer: 2, pos: [-4.0, 22.0, 138.0] },
                ],
            },
        ),
        (
            "exhaust".to_owned(),
            SmokeProfileSpec {
                mode: SmokeTestMode::Exhaust,
                banner_plain: "Cold Exhaust Limit (1 to 3 pounds per square inch): Only test when the exhaust is stone cold. Watch for smoke jetting sideways out of the Exhaust Manifold Flange.".to_owned(),
                banner_technical: "Cold Exhaust Test (1-3 PSI): Inject at tailpipe on cold manifold only. Inspect #3 Pre-B1S1 collector flange.".to_owned(),
                is_danger: false,
                default_focus_node: "exhaust-flange".to_owned(),
                tract_paths: vec![vec![
                    [66.0, -42.0, -142.0],
                    [68.0, -40.0, -106.0],
                    [72.0, -36.0, -78.0],
                    [74.0, -28.0, -28.0],
                    [68.0, -4.0, -14.0],
                    [48.0, 18.0, 0.0],
                ]],
                leak_jets: vec![
                    LeakJetSpec { origin: [78.0, -28.0, -28.0], normal: [1.0, -0.1, -0.35], speed: 62.0, rate: 2.2, layer: 5 },
                ],
                equipment: vec![
                    SmokeEquipmentMarker { id: "cone".to_owned(), tag: "IN".to_owned(), label_plain: "Tailpipe Cone".to_owned(), label_technical: "Tailpipe Cone".to_owned(), kind: "cone".to_owned(), layer: 5, pos: [66.0, -38.0, -142.0] },
                ],
            },
        ),
    ])
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
enum PrimaryFault {
    #[default]
    None,
    LeanAtIdle,
    Evap,
    Boost,
    O2OrHeater,
}

fn apply_dtc_scores(
    dtcs: &[ParsedDtc],
    scores: &mut BTreeMap<&'static str, u32>,
    primary: &mut PrimaryFault,
    smoke_mode: &mut SmokeTestMode,
) {
    for dtc in dtcs {
        let code = dtc.base_code.as_str();
        if matches!(code, "P0171" | "P0174") {
            *primary = (*primary).max(PrimaryFault::LeanAtIdle);
            *scores.entry("intake-boot").or_insert(0) += 70;
            *scores.entry("pcv-hose").or_insert(0) += 40;
            *scores.entry("exhaust-flange").or_insert(0) += 25;
            *smoke_mode = SmokeTestMode::Intake;
        } else if matches!(code, "P0030" | "P0130" | "P0134" | "P0135" | "P2096") {
            *primary = (*primary).max(PrimaryFault::O2OrHeater);
            *scores.entry("b1s1-o2").or_insert(0) += 80;
            *scores.entry("exhaust-flange").or_insert(0) += 35;
            *smoke_mode = SmokeTestMode::Exhaust;
        } else if matches!(code, "P0442" | "P0455" | "P0456") {
            *primary = (*primary).max(PrimaryFault::Evap);
            *scores.entry("pcv-hose").or_insert(0) += 55;
            *smoke_mode = SmokeTestMode::Evap;
        } else if matches!(code, "P0299" | "P0234") {
            *primary = (*primary).max(PrimaryFault::Boost);
            *scores.entry("intake-boot").or_insert(0) += 80;
            *smoke_mode = SmokeTestMode::Boost;
        } else if matches!(code, "P0100" | "P0101" | "P0102" | "P0103") {
            *scores.entry("maf-sensor").or_insert(0) += 75;
            *scores.entry("intake-boot").or_insert(0) += 30;
        }
    }
}

/// Deterministically ranks engine-bay, exhaust, and wiring inspection targets.
#[must_use]
pub fn rank_suspects(
    archetype: EngineArchetype,
    analysis: Option<&SessionAnalysis>,
    health_checks: &[HealthCheckResult],
    dtcs: &[ParsedDtc],
) -> RankedLocatorPlan {
    let (nodes, nets) = default_locator_catalog(archetype);
    let mut scores: BTreeMap<&'static str, u32> = BTreeMap::from([
        ("intake-boot", 20),
        ("pcv-hose", 15),
        ("exhaust-flange", 10),
        ("b1s1-o2", 10),
        ("maf-sensor", 5),
    ]);

    let mut recommended_smoke_mode = if archetype == EngineArchetype::Inline4Turbo {
        SmokeTestMode::Boost
    } else {
        SmokeTestMode::Intake
    };
    let mut primary = PrimaryFault::None;

    for check in health_checks {
        if matches!(check.status, HealthStatus::Attention | HealthStatus::Watch) {
            match check.id {
                HealthCheckId::FuelBalance => {
                    primary = primary.max(PrimaryFault::LeanAtIdle);
                    *scores.entry("intake-boot").or_insert(0) += 60;
                    *scores.entry("pcv-hose").or_insert(0) += 35;
                    *scores.entry("exhaust-flange").or_insert(0) += 20;
                }
                HealthCheckId::LambdaControl => {
                    primary = primary.max(PrimaryFault::O2OrHeater);
                    *scores.entry("b1s1-o2").or_insert(0) += 55;
                    *scores.entry("exhaust-flange").or_insert(0) += 40;
                    recommended_smoke_mode = SmokeTestMode::Exhaust;
                }
                HealthCheckId::KoeoParity => {
                    *scores.entry("maf-sensor").or_insert(0) += 45;
                }
                HealthCheckId::BoostTracking => {
                    primary = primary.max(PrimaryFault::Boost);
                    *scores.entry("intake-boot").or_insert(0) += 65;
                    recommended_smoke_mode = SmokeTestMode::Boost;
                }
                HealthCheckId::Cooling
                | HealthCheckId::ChargingVoltage
                | HealthCheckId::FuelRailPressure => {}
            }
        }
    }

    apply_dtc_scores(dtcs, &mut scores, &mut primary, &mut recommended_smoke_mode);

    if let Some(a) = analysis
        && a.closed_loop_frames > 0
        && let Some(evap) = &a.evap_correlation
        && let (Some(active), Some(off)) = (evap.purge_active_mean_total, evap.purge_off_mean_total)
        && (active - off).abs() >= 4.0
    {
        *scores.entry("pcv-hose").or_insert(0) += 20;
    }

    let mut ranked_pairs: Vec<(&'static str, u32)> = scores.into_iter().collect();
    ranked_pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    ranked_pairs.truncate(4);

    let total_score: u32 = ranked_pairs.iter().map(|(_, s)| *s).sum::<u32>().max(1);
    let suspects: Vec<RankedSuspect> = ranked_pairs
        .into_iter()
        .enumerate()
        .filter_map(|(idx, (node_id, score))| {
            let node = nodes.iter().find(|n| n.id == node_id)?;
            let pct_u32 = score.saturating_mul(100).div_ceil(total_score).clamp(1, 99);
            let share_pct = u8::try_from(pct_u32).unwrap_or(1);
            let rank = u8::try_from(idx + 1).unwrap_or(4);
            Some(RankedSuspect {
                rank,
                share_pct,
                node_id: node.id.clone(),
                title_plain: node.label_plain.clone(),
                title_technical: node.label_technical.clone(),
                rationale_plain: node.summary_plain.clone(),
                rationale_technical: node.summary_technical.clone(),
                primary_net_id: node.primary_net_id.clone(),
                probe: node.probe.clone(),
            })
        })
        .collect();

    let (status_label, status_code, headline_plain, summary_plain, headline_tech, summary_tech) =
        build_plan_summary(primary);

    RankedLocatorPlan {
        archetype,
        status_label,
        status_code,
        headline_plain,
        summary_plain,
        headline_technical: headline_tech,
        summary_technical: summary_tech,
        recommended_smoke_mode,
        metrics: extract_session_metrics(analysis, None),
        suspects,
        nodes,
        nets,
        pinouts: default_pinouts(),
        fault_models: default_fault_models(),
        active_pack: None,
        smoke_guide: None,
    }
}

fn build_pack_pinout_rows(pack: &DataPack, arch_slug: &str) -> Vec<PinoutRowSpec> {
    let mut pack_rows = Vec::new();
    for pin in &pack.pinouts {
        if let Some(ref filter) = pin.archetype
            && filter.trim() != arch_slug
        {
            continue;
        }
        let idx = pack_rows.len() + 1;
        let role_tech = match pin.circuit_id.as_deref() {
            Some(cid) if !cid.trim().is_empty() => format!("{} ({cid})", pin.role),
            _ => pin.role.clone(),
        };
        let clean_pin = pin
            .pin
            .trim()
            .strip_prefix("Pin ")
            .or_else(|| pin.pin.trim().strip_prefix("pin "))
            .unwrap_or(pin.pin.trim());
        pack_rows.push(PinoutRowSpec {
            wire_id: format!("pack-{}-{idx}", pin.node_id),
            pin_number: match pin.connector_id.as_deref() {
                Some(conn) if !conn.trim().is_empty() => format!("{conn}-{clean_pin}"),
                _ => clean_pin.to_owned(),
            },
            circuit_plain: pin.role.clone(),
            circuit_technical: role_tech,
            wire_color: pin.wire_color.clone(),
            swatch_color: "#7aa2f7".to_owned(),
            live_label: format!(
                "KOEO {} | KOER {} | {}",
                pin.koeo_spec, pin.koer_spec, pin.resistance_spec
            ),
            node_id: Some(pin.node_id.clone()),
            connector_id: pin.connector_id.clone(),
            notes: pin.notes.clone(),
        });
    }
    pack_rows
}

/// Overlays a single Tier-1 [`DataPack`]'s locations, pinouts, and smoke profiles onto `plan`.
pub fn apply_data_pack_to_plan(plan: &mut RankedLocatorPlan, pack: &DataPack) {
    let arch_slug = plan.archetype.slug();
    let mut locations_applied = 0_usize;

    for loc in &pack.locations {
        if let Some(ref filter) = loc.archetype
            && filter.trim() != arch_slug
        {
            continue;
        }
        locations_applied += 1;
        if let Some(existing) = plan.nodes.iter_mut().find(|n| n.id == loc.node_id) {
            existing.label_plain.clone_from(&loc.label_plain);
            existing.label_technical.clone_from(&loc.label_technical);
            existing.connector_id.clone_from(&loc.connector_id);
            existing.access_note = Some(loc.access_note.clone());
            if let Some(layer) = loc.layer {
                existing.layer = layer;
            }
        } else {
            plan.nodes.push(SpatialNode {
                id: loc.node_id.clone(),
                label_plain: loc.label_plain.clone(),
                label_technical: loc.label_technical.clone(),
                layer: loc.layer.unwrap_or(SpatialLayer::Wiring),
                primary_net_id: "ref5v".to_owned(),
                summary_plain: loc.access_note.clone(),
                summary_technical: loc.access_note.clone(),
                probe: ProbeSpec {
                    koeo_expected: "See pinout".to_owned(),
                    koer_expected: "See pinout".to_owned(),
                    resistance_key_off: "See pinout".to_owned(),
                    normal_range_label: "Pack reference".to_owned(),
                    scope_kind: "flat_5v".to_owned(),
                },
                connector_id: loc.connector_id.clone(),
                access_note: Some(loc.access_note.clone()),
            });
        }
    }

    let mut pack_rows = build_pack_pinout_rows(pack, arch_slug);
    let pinouts_applied = pack_rows.len();
    if !pack_rows.is_empty() {
        pack_rows.append(&mut plan.pinouts);
        plan.pinouts = pack_rows;
    }

    let smoke_guide = pack
        .smoke_profiles
        .iter()
        .find(|s| {
            s.mode == plan.recommended_smoke_mode
                && s.archetype.as_deref().is_none_or(|a| a.trim() == arch_slug)
        })
        .or_else(|| {
            pack.smoke_profiles
                .iter()
                .find(|s| s.archetype.as_deref().is_none_or(|a| a.trim() == arch_slug))
        })
        .cloned();
    plan.smoke_guide = smoke_guide;

    if locations_applied > 0 || pinouts_applied > 0 || plan.smoke_guide.is_some() {
        plan.active_pack = Some(ActiveDataPackSummary {
            id: pack.manifest.id.clone(),
            name: pack.manifest.name.clone(),
            version: pack.manifest.version.clone(),
            locations_applied,
            pinouts_applied,
            smoke_profiles_available: pack.smoke_profiles.len(),
        });
    }
}

/// Selects the requested or highest-scoring auto-matched [`DataPack`] and overlays it onto `plan`.
///
/// # Errors
///
/// Returns an error if an explicit `requested_pack_id` does not match any enabled Data Pack.
pub fn select_and_apply_data_pack(
    plan: &mut RankedLocatorPlan,
    packs: &[DataPack],
    requested_pack_id: Option<&str>,
    vehicle_hint: Option<&str>,
) -> Result<(), String> {
    let explicit = requested_pack_id.map(str::trim).filter(|s| !s.is_empty());
    if explicit == Some("none") {
        return Ok(());
    }
    let chosen = if let Some(pid) = explicit {
        let Some(found) = packs.iter().find(|p| p.manifest.id == pid) else {
            return Err(format!("Unknown or disabled Data Pack '{pid}'."));
        };
        Some(found)
    } else if let Some(hint) = vehicle_hint.map(str::trim).filter(|s| !s.is_empty()) {
        packs
            .iter()
            .filter(|p| p.has_locator_data())
            .filter_map(|p| {
                let score = p.vehicle_match_score(hint);
                (score > 0).then_some((score, p))
            })
            .max_by(|(sa, pa), (sb, pb)| {
                sa.cmp(sb).then_with(|| pb.manifest.id.cmp(&pa.manifest.id))
            })
            .map(|(_, p)| p)
    } else {
        None
    };

    if let Some(pack) = chosen {
        apply_data_pack_to_plan(plan, pack);
    }
    Ok(())
}

fn build_plan_summary(primary: PrimaryFault) -> (String, String, String, String, String, String) {
    match primary {
        PrimaryFault::O2OrHeater => (
            "Service Soon".to_owned(),
            "warn".to_owned(),
            "Inspect the Upstream Oxygen Sensor and nearby exhaust joint".to_owned(),
            "Readings point to a slow or open oxygen sensor heater or an exhaust leak right before the sensor. Start by checking the four-pin plug and cold exhaust flange.".to_owned(),
            "B1S1 HO2S circuit or pre-cat exhaust leak suspected".to_owned(),
            "Verify B1S1 Pin 3 KOEO 12V supply, heater cold resistance 4-10 Ohms, and inspect pre-B1S1 collector flange for ambient O2 ingress.".to_owned(),
        ),
        PrimaryFault::Boost => (
            "Service Soon".to_owned(),
            "warn".to_owned(),
            "Pressurized air may be escaping under boost".to_owned(),
            "Measured intake pressure lags behind target under throttle. Inspect rubber couplers and clamps between the turbocharger and throttle body.".to_owned(),
            "Charge-tract boost leak suspected".to_owned(),
            "Pressure-test charge tract at 10-15 PSI with crankcase vent capped; inspect hot and cold intercooler couplers and diverter flange.".to_owned(),
        ),
        PrimaryFault::Evap => (
            "Monitor".to_owned(),
            "warn".to_owned(),
            "Small fuel vapor leak suspected".to_owned(),
            "The Fuel Vapor System failed to hold pressure. Keep any smoke test strictly below 1 pound per square inch to protect fuel tank seals.".to_owned(),
            "EVAP system leak detected".to_owned(),
            "Smoke-test EVAP service port at < 1 PSI with vent solenoid commanded closed; inspect filler cap, purge valve, and vapor lines.".to_owned(),
        ),
        PrimaryFault::LeanAtIdle => (
            "Running Lean".to_owned(),
            "warn".to_owned(),
            "Extra air is entering at idle".to_owned(),
            "The Engine Computer is adding extra fuel at idle and easing back toward normal while cruising. That pattern points to unmeasured air sneaking in after the Mass Airflow Sensor.".to_owned(),
            "Idle vacuum leak or unmetered air suspected".to_owned(),
            "Elevated closed-loop fuel trims at low load decaying at cruise point to post-MAF intake boot cracks, PCV hose leaks, or a pre-B1S1 exhaust flange leak.".to_owned(),
        ),
        PrimaryFault::None => (
            "Reference Guide".to_owned(),
            "ok".to_owned(),
            "Explore the engine bay, exhaust, and circuits".to_owned(),
            "Select any suspect on the left or click a component in the three-dimensional engine bay to inspect probe targets and simulate a smoke test.".to_owned(),
            "Interactive archetype locator ready".to_owned(),
            "Select a component node, toggle layers, or attach a recorded session to rank suspects automatically from deterministic health checks and DTCs.".to_owned(),
        ),
    }
}

/// Validates an agent-emitted [`LocatorDirective`] against a resolved [`RankedLocatorPlan`].
///
/// # Errors
///
/// Returns an error description if the directive references an unknown node,
/// unknown electrical net, or out-of-range camera zoom.
pub fn validate_directive(
    directive: &LocatorDirective,
    plan: &RankedLocatorPlan,
) -> Result<(), String> {
    match directive {
        LocatorDirective::FocusNode { node_id, zoom } => {
            if !plan.nodes.iter().any(|n| n.id == *node_id) {
                return Err(format!("Unknown locator node_id '{node_id}'."));
            }
            if let Some(z) = zoom
                && (!z.is_finite() || !(0.2..=4.0).contains(z))
            {
                return Err(format!(
                    "Zoom '{z}' must be finite and between 0.2 and 4.0."
                ));
            }
            Ok(())
        }
        LocatorDirective::HighlightNets { net_ids, .. } => {
            if net_ids.is_empty() {
                return Err("HighlightNets requires at least one net_id.".to_owned());
            }
            for net_id in net_ids {
                if !plan.nets.iter().any(|n| n.id == *net_id) {
                    return Err(format!("Unknown locator net_id '{net_id}'."));
                }
            }
            Ok(())
        }
        LocatorDirective::SetLayer { .. } | LocatorDirective::StartSmokeTest { .. } => Ok(()),
    }
}
