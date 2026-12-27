/**
 * @fileoverview Shared JSDoc model definitions and frozen domain constants for
 * the Engine and Wiring Locator. All geometry, diagnostic copy, pinouts, and
 * fault models are hydrated from the Rust Engine and Wiring Locator plugin API.
 */

/**
 * @typedef {"3d" | "split" | "2d"} ViewMode
 * @typedef {"plain" | "tech"} LanguageRegister
 * @typedef {"persp" | "ortho"} ProjectionMode
 * @typedef {"probe" | "faults"} IslandTab
 * @typedef {"dark" | "light"} ThemeMode
 * @typedef {"tract" | "leak"} SmokeParticleKind
 * @typedef {"orbit" | "pan"} DragMode
 */

/**
 * @typedef {Object} CameraPose
 * @property {number} yaw
 * @property {number} pitch
 * @property {number} zoom
 * @property {number} pan_x
 * @property {number} pan_y
 */

/**
 * @typedef {Object} CameraState
 * @property {number} yaw
 * @property {number} pitch
 * @property {number} zoom
 * @property {number} panX
 * @property {number} panY
 */

/**
 * @typedef {Object} BoxSpec
 * @property {number} cx
 * @property {number} cy
 * @property {number} cz
 * @property {number} w
 * @property {number} h
 * @property {number} d
 * @property {string} color
 * @property {number} layer
 * @property {string} [id]
 * @property {string} [label_plain]
 * @property {string} [label_technical]
 */

/**
 * @typedef {Object} TubeSpec
 * @property {Array<[number, number, number]>} points
 * @property {number} radius
 * @property {string} color
 * @property {number} layer
 * @property {string} [id]
 * @property {string} [wire_id]
 * @property {string} [label_plain]
 * @property {string} [label_technical]
 * @property {boolean} [solid_in_smoke]
 * @property {boolean} [reveal_with_wiring]
 */

/**
 * @typedef {Object} MarkerSpec
 * @property {string} id
 * @property {string} tag
 * @property {string} label_plain
 * @property {string} label_technical
 * @property {number} layer
 * @property {[number, number, number]} pos
 */

/**
 * @typedef {Object} LeakJetSpec
 * @property {[number, number, number]} origin
 * @property {[number, number, number]} normal
 * @property {number} speed
 * @property {number} rate
 * @property {number} layer
 */

/**
 * @typedef {Object} SmokeEquipmentSpec
 * @property {string} id
 * @property {string} tag
 * @property {string} label_plain
 * @property {string} label_technical
 * @property {string} kind
 * @property {number} layer
 * @property {[number, number, number]} pos
 */

/**
 * @typedef {Object} SmokeProfileSpec
 * @property {string} mode
 * @property {string} banner_plain
 * @property {string} banner_technical
 * @property {boolean} is_danger
 * @property {string} [default_focus_node]
 * @property {Array<Array<[number, number, number]>>} tract_paths
 * @property {Array<LeakJetSpec>} leak_jets
 * @property {Array<SmokeEquipmentSpec>} equipment
 */

/**
 * @typedef {Object} ArchetypeSceneSpec
 * @property {string} archetype
 * @property {string} slug
 * @property {string} label_plain
 * @property {string} label_technical
 * @property {Array<BoxSpec>} boxes
 * @property {Array<TubeSpec>} tubes
 * @property {Array<MarkerSpec>} markers
 * @property {Record<string, CameraPose>} camera_presets
 * @property {Record<string, CameraPose>} part_focus_presets
 * @property {Record<string, SmokeProfileSpec>} smoke_profiles
 */

/**
 * @typedef {Object} ProbeTargetSpec
 * @property {string} koeo_expected
 * @property {string} koer_expected
 * @property {string} resistance_key_off
 * @property {string} normal_range_label
 * @property {string} [scope_kind]
 */

/**
 * @typedef {Object} SessionMetricsSpec
 * @property {boolean} attached
 * @property {string} [session_label]
 * @property {number | null} [idle_trim_pct]
 * @property {number | null} [cruise_trim_pct]
 * @property {number} [normal_min_pct]
 * @property {number} [normal_max_pct]
 */

/**
 * @typedef {Object} RankedSuspectSpec
 * @property {number} rank
 * @property {number} share_pct
 * @property {string} node_id
 * @property {string} title_plain
 * @property {string} title_technical
 * @property {string} rationale_plain
 * @property {string} rationale_technical
 * @property {string} primary_net_id
 * @property {ProbeTargetSpec} probe
 */

/**
 * @typedef {Object} NodeSpec
 * @property {string} id
 * @property {string} label_plain
 * @property {string} label_technical
 * @property {number} layer
 * @property {string} primary_net_id
 * @property {string} summary_plain
 * @property {string} summary_technical
 * @property {ProbeTargetSpec} probe
 */

/**
 * @typedef {Object} PinoutRowSpec
 * @property {string} wire_id
 * @property {string} pin_number
 * @property {string} circuit_plain
 * @property {string} circuit_technical
 * @property {string} wire_color
 * @property {string} swatch_color
 * @property {string} live_label
 */

/**
 * @typedef {Object} FaultModelSpec
 * @property {string} key
 * @property {string} label_plain
 * @property {string} label_technical
 * @property {string} status_label
 * @property {string} status_code
 * @property {string} badge
 * @property {string} guidance_plain
 * @property {string} guidance_technical
 * @property {string} [highlighted_wire_id]
 * @property {string} [scope_mode]
 */

/**
 * @typedef {Object} RankedLocatorPlan
 * @property {string} archetype
 * @property {string} status_label
 * @property {string} status_code
 * @property {string} headline_plain
 * @property {string} summary_plain
 * @property {string} headline_technical
 * @property {string} summary_technical
 * @property {string} recommended_smoke_mode
 * @property {SessionMetricsSpec} metrics
 * @property {Array<RankedSuspectSpec>} suspects
 * @property {Array<NodeSpec>} nodes
 * @property {Array<Object>} nets
 * @property {Array<PinoutRowSpec>} pinouts
 * @property {Array<FaultModelSpec>} fault_models
 */

/**
 * @typedef {Object} SchematicSummary
 * @property {string} slug
 * @property {string} title_plain
 * @property {string} title_technical
 * @property {Array<string>} node_ids
 */

/**
 * @typedef {Object} SchematicDiagramSpec
 * @property {string} slug
 * @property {string} title_plain
 * @property {string} title_technical
 * @property {Array<string>} [node_ids]
 * @property {string} [connector_plain]
 * @property {string} [connector_technical]
 */

/**
 * @typedef {Object} SchematicApiResponse
 * @property {SchematicDiagramSpec} diagram
 * @property {string} svg_plain
 * @property {string} svg_technical
 * @property {Array<PinoutRowSpec>} pinouts
 * @property {Array<FaultModelSpec>} fault_models
 */

/**
 * @typedef {Object} SmokeParticle
 * @property {SmokeParticleKind} kind
 * @property {Array<[number, number, number]>} [path]
 * @property {number} [t]
 * @property {number} [speed]
 * @property {number} x
 * @property {number} y
 * @property {number} z
 * @property {number} [vx]
 * @property {number} [vy]
 * @property {number} [vz]
 * @property {number} life
 * @property {number} maxLife
 * @property {number} size
 */

/**
 * @typedef {Object} SvgWireVisual
 * @property {string} stroke
 * @property {boolean} stopFlow
 */

/**
 * @typedef {Object} FaultBadgeVisual
 * @property {string} label
 * @property {string} dotClass
 * @property {string | null} tagClass
 */

/**
 * @typedef {Object} ScopeWaveformResult
 * @property {string} pathData
 * @property {string} stroke
 * @property {string} modeLabel
 * @property {string} peak
 * @property {string} min
 * @property {string} freq
 */

/**
 * @typedef {Object} FrameSyncState
 * @property {number} zoom
 * @property {number} zoomPercent
 * @property {string} zoomLabel
 */

/**
 * @typedef {Object} HitRegion
 * @property {string} id
 * @property {string} label
 * @property {string} layerName
 * @property {number} x
 * @property {number} y
 * @property {number} r
 */

/**
 * @typedef {Object} SceneMarker
 * @property {string} id
 * @property {string} tag
 * @property {string} name
 * @property {string} type
 * @property {{ x: number, y: number }} pos
 */

/**
 * @typedef {Object} LocatorDirective
 * @property {"focus_node" | "highlight_nets" | "set_layer" | "start_smoke_test"} op
 * @property {string} [node_id]
 * @property {number | null} [zoom]
 * @property {Array<string>} [net_ids]
 * @property {boolean} [pulse]
 * @property {string | number} [layer]
 * @property {boolean} [visible]
 * @property {string} [mode]
 */

/**
 * @typedef {Object} ChatMessage
 * @property {"user" | "assistant"} role
 * @property {string} text
 * @property {Array<string>} [verified_badges]
 * @property {Array<LocatorDirective>} [directives]
 * @property {string | null} [note]
 * @property {boolean} [isError]
 */

/**
 * @typedef {Object} ChatApiRequest
 * @property {string | null} [session_id]
 * @property {string} archetype
 * @property {string} message
 * @property {LanguageRegister} register
 */

/**
 * @typedef {Object} ChatApiResponse
 * @property {string} reply
 * @property {Array<LocatorDirective>} [directives]
 * @property {Array<string>} [verified_badges]
 * @property {string | null} [note]
 * @property {string} [provider]
 * @property {string} [error]
 */

/**
 * @typedef {Object} DirectiveBatchEvent
 * @property {string | null} [session_id]
 * @property {Array<LocatorDirective>} directives
 * @property {string | null} [note]
 * @property {string} [source]
 */

/**
 * @typedef {Object} WorkbenchState
 * @property {string} sessionId
 * @property {string} archetype
 * @property {Set<number>} layers
 * @property {ViewMode} viewMode
 * @property {boolean} smokeTest
 * @property {string} smokeMode
 * @property {boolean} explode
 * @property {boolean} xray
 * @property {ProjectionMode} projection
 * @property {LanguageRegister} register
 * @property {ThemeMode} theme
 * @property {string} selectedPart
 * @property {string} selectedWire
 * @property {string} activeSchematic
 * @property {string} activeFault
 * @property {IslandTab} activeTab
 * @property {boolean} agentControlling
 * @property {string} agentNote
 * @property {boolean} loading
 * @property {string | null} error
 */

/**
 * Viewport layout modes for the center workbench island.
 * @type {Readonly<{ THREE_D: "3d", SPLIT: "split", TWO_D: "2d" }>}
 */
export const VIEW_MODES = Object.freeze({
    THREE_D: "3d",
    SPLIT: "split",
    TWO_D: "2d",
});

/**
 * Language register identifiers for Plain English vs. Shop Tech copy.
 * @type {Readonly<{ PLAIN: "plain", TECH: "tech" }>}
 */
export const REGISTERS = Object.freeze({
    PLAIN: "plain",
    TECH: "tech",
});

/**
 * 3D viewport camera projection modes.
 * @type {Readonly<{ PERSP: "persp", ORTHO: "ortho" }>}
 */
export const PROJECTIONS = Object.freeze({
    PERSP: "persp",
    ORTHO: "ortho",
});

/**
 * Right-island tab identifiers.
 * @type {Readonly<{ PROBE: "probe", FAULTS: "faults" }>}
 */
export const ISLAND_TABS = Object.freeze({
    PROBE: "probe",
    FAULTS: "faults",
});

/**
 * Canonical diagnostic status codes returned by the plugin API.
 * @type {Readonly<{
 *   OK: "ok",
 *   WARN: "warn",
 *   DANGER: "danger",
 *   FAULT: "fault",
 *   ANOMALY: "anomaly"
 * }>}
 */
export const STATUS_CODES = Object.freeze({
    OK: "ok",
    WARN: "warn",
    DANGER: "danger",
    FAULT: "fault",
    ANOMALY: "anomaly",
});

/**
 * CSS signal indicator classes corresponding to diagnostic status severity.
 * @type {Readonly<{ OK: "signal-ok", WARN: "signal-warn", FAULT: "signal-fault" }>}
 */
export const SIGNAL_CLASSES = Object.freeze({
    OK: "signal-ok",
    WARN: "signal-warn",
    FAULT: "signal-fault",
});

/**
 * Supported UI color themes.
 * @type {Readonly<{ DARK: "dark", LIGHT: "light" }>}
 */
export const THEMES = Object.freeze({
    DARK: "dark",
    LIGHT: "light",
});

/**
 * Pressurized smoke particle stage kinds.
 * @type {Readonly<{ TRACT: "tract", LEAK: "leak" }>}
 */
export const SMOKE_PARTICLE_KINDS = Object.freeze({
    TRACT: "tract",
    LEAK: "leak",
});

/**
 * Default non-fault baseline key in `plan.fault_models`.
 * @type {string}
 */
export const DEFAULT_FAULT_KEY = "normal";

/**
 * Default engine archetype slug when none is supplied by the DOM shell.
 * @type {string}
 */
export const DEFAULT_ARCHETYPE_SLUG = "inline4-na";

/**
 * Default 2D schematic slug when no node-specific circuit match exists.
 * @type {string}
 */
export const DEFAULT_SCHEMATIC_SLUG = "o2-narrowband";

/**
 * Engine and Wiring Locator plugin REST API paths and query parameter keys.
 * @type {Readonly<{
 *   BASE: string,
 *   ARCHETYPES: string,
 *   PLAN: string,
 *   SCHEMATICS: string,
 *   EVENTS: string,
 *   DIRECTIVES: string,
 *   QUERY_SESSION: string,
 *   QUERY_ARCHETYPE: string,
 *   QUERY_PACK: string
 * }>}
 */
export const API_ENDPOINTS = Object.freeze({
    BASE: "/api/v1/plugins/engine-locator",
    ARCHETYPES: "/archetypes",
    PLAN: "/plan",
    SCHEMATICS: "/api/v1/plugins/engine-locator/schematics",
    EVENTS: "/api/v1/plugins/engine-locator/events",
    DIRECTIVES: "/api/v1/plugins/engine-locator/directives",
    QUERY_SESSION: "session",
    QUERY_ARCHETYPE: "archetype",
    QUERY_PACK: "pack",
});

/**
 * Validated agent UI directive operation identifiers.
 * @type {Readonly<{
 *   FOCUS_NODE: "focus_node",
 *   HIGHLIGHT_NETS: "highlight_nets",
 *   SET_LAYER: "set_layer",
 *   START_SMOKE_TEST: "start_smoke_test"
 * }>}
 */
export const DIRECTIVE_OPS = Object.freeze({
    FOCUS_NODE: "focus_node",
    HIGHLIGHT_NETS: "highlight_nets",
    SET_LAYER: "set_layer",
    START_SMOKE_TEST: "start_smoke_test",
});

/**
 * Server-Sent Events (SSE) channel event names for live locator directives.
 * @type {Readonly<{ DIRECTIVE: "directive" }>}
 */
export const SSE_EVENTS = Object.freeze({
    DIRECTIVE: "directive",
});

/**
 * CSRF cookie and header names used by Laravel Rust POST endpoints.
 * @type {Readonly<{ COOKIE_NAME: string, HEADER_NAME: string }>}
 */
export const CSRF_CONFIG = Object.freeze({
    COOKIE_NAME: "XSRF-TOKEN",
    HEADER_NAME: "X-XSRF-TOKEN",
});

/**
 * Numeric engine bay layer identifiers.
 * @type {Readonly<{
 *   BLOCK: 1,
 *   INTAKE: 2,
 *   FUEL: 3,
 *   IGNITION: 4,
 *   EXHAUST: 5,
 *   WIRING: 6,
 *   GROUNDS: 7
 * }>}
 */
export const LAYER_IDS = Object.freeze({
    BLOCK: 1,
    INTAKE: 2,
    FUEL: 3,
    IGNITION: 4,
    EXHAUST: 5,
    WIRING: 6,
    GROUNDS: 7,
});

/**
 * Numeric layer identifier for the wiring harness layer.
 * @type {number}
 */
export const WIRING_LAYER_ID = LAYER_IDS.WIRING;

/**
 * Numeric layer identifier for the chassis/engine grounds layer.
 * @type {number}
 */
export const GROUNDS_LAYER_ID = LAYER_IDS.GROUNDS;

/**
 * Default visible layers on initial workbench load (mechanical layers 1..5).
 * @type {ReadonlyArray<number>}
 */
export const DEFAULT_VISIBLE_LAYERS = Object.freeze([
    LAYER_IDS.BLOCK,
    LAYER_IDS.INTAKE,
    LAYER_IDS.FUEL,
    LAYER_IDS.IGNITION,
    LAYER_IDS.EXHAUST,
]);

/**
 * Layer display names keyed by numeric layer index.
 * @type {Readonly<Record<number, string>>}
 */
export const LAYER_LABELS = Object.freeze({
    [LAYER_IDS.BLOCK]: "Block",
    [LAYER_IDS.INTAKE]: "Intake",
    [LAYER_IDS.FUEL]: "Fuel",
    [LAYER_IDS.IGNITION]: "Ignition",
    [LAYER_IDS.EXHAUST]: "Exhaust",
    [LAYER_IDS.WIRING]: "Wiring",
    [LAYER_IDS.GROUNDS]: "Grounds",
});

/**
 * Snake-case spatial layer names mapped to numeric layer identifiers.
 * @type {Readonly<Record<string, number>>}
 */
export const LAYER_NAME_TO_ID = Object.freeze({
    block: LAYER_IDS.BLOCK,
    intake: LAYER_IDS.INTAKE,
    fuel: LAYER_IDS.FUEL,
    ignition: LAYER_IDS.IGNITION,
    exhaust: LAYER_IDS.EXHAUST,
    wiring: LAYER_IDS.WIRING,
    grounds: LAYER_IDS.GROUNDS,
});

/**
 * Total count of supported engine bay layers.
 * @type {number}
 */
export const TOTAL_LAYER_COUNT = Object.keys(LAYER_IDS).length;

/**
 * Named 3D ViewCube and camera snap preset keys.
 * @type {Readonly<{
 *   ISO: "iso",
 *   FRONT: "front",
 *   BACK: "back",
 *   LEFT: "left",
 *   RIGHT: "right",
 *   TOP: "top"
 * }>}
 */
export const CAMERA_PRESETS = Object.freeze({
    ISO: "iso",
    FRONT: "front",
    BACK: "back",
    LEFT: "left",
    RIGHT: "right",
    TOP: "top",
});

/**
 * Pointer drag interaction modes in the 3D scene canvas.
 * @type {Readonly<{ ORBIT: "orbit", PAN: "pan" }>}
 */
export const DRAG_MODES = Object.freeze({
    ORBIT: "orbit",
    PAN: "pan",
});

/**
 * Internal 2D painter's-algorithm primitive kinds rendered by `SceneBroker`.
 * @type {Readonly<{ LINE: "line", POLY: "poly", TUBE: "tube" }>}
 */
export const SCENE_PRIMITIVE_TYPES = Object.freeze({
    LINE: "line",
    POLY: "poly",
    TUBE: "tube",
});

/**
 * Declarative 3D solid primitive shapes supported by `SceneBroker`.
 * @type {Readonly<{ BOX: "box", CYLINDER: "cylinder", TORUS: "torus" }>}
 */
export const BOX_SHAPES = Object.freeze({
    BOX: "box",
    CYLINDER: "cylinder",
    TORUS: "torus",
});

/**
 * Callout and smoke-equipment marker visual kinds rendered by `SceneBroker`.
 * @type {Readonly<{ CALLOUT: "callout", CONE: "cone", PLUG: "plug" }>}
 */
export const MARKER_KINDS = Object.freeze({
    CALLOUT: "callout",
    CONE: "cone",
    PLUG: "plug",
});

/**
 * Custom window events dispatched by the VEDA web shell.
 * @type {Readonly<{ LAYOUT_CHANGED: string, THEME_CHANGED: string }>}
 */
export const CUSTOM_EVENTS = Object.freeze({
    LAYOUT_CHANGED: "veda:layout-changed",
    THEME_CHANGED: "veda:theme-changed",
});

/**
 * HTML `data-*` attribute names read from the DOM shell.
 * @type {Readonly<{
 *   THEME: string,
 *   SESSION_ID: string,
 *   ARCHETYPE: string,
 *   INITIAL_FOCUS: string,
 *   PACK_ID: string
 * }>}
 */
export const DATA_ATTRIBUTES = Object.freeze({
    THEME: "data-theme",
    SESSION_ID: "data-session-id",
    ARCHETYPE: "data-archetype",
    INITIAL_FOCUS: "data-initial-focus",
    PACK_ID: "data-pack-id",
});

/**
 * Lowercase fault and oscilloscope mode tokens used by `FaultSimService`.
 * @type {Readonly<{
 *   ZERO_VOLT: string,
 *   FIVE_VOLT: string,
 *   TWELVE_VOLT: string,
 *   OPEN: string,
 *   SHORT_GND: string,
 *   PWM: string,
 *   PIN4: string,
 *   REF_5V: string,
 *   DC_5V: string
 * }>}
 */
export const FAULT_MODE_TOKENS = Object.freeze({
    ZERO_VOLT: "0v",
    FIVE_VOLT: "5v",
    TWELVE_VOLT: "12v",
    OPEN: "open",
    SHORT_GND: "short_gnd",
    PWM: "pwm",
    PIN4: "pin4",
    REF_5V: "ref5v",
    DC_5V: "dc_5v",
});

/**
 * Ground-plane orientation labels projected onto the 3D scene overlay.
 * @type {ReadonlyArray<Readonly<{ text: string, pos: readonly [number, number, number] }>>}
 */
export const SCENE_ORIENTATION_LABELS = Object.freeze([
    Object.freeze({ text: "FRONT", pos: Object.freeze([0, -62, 185]) }),
    Object.freeze({ text: "FIREWALL", pos: Object.freeze([0, -62, -172]) }),
    Object.freeze({ text: "INTAKE", pos: Object.freeze([-145, -62, 0]) }),
    Object.freeze({ text: "EXHAUST", pos: Object.freeze([145, -62, 0]) }),
]);

/**
 * CSS selectors used by `SchematicDomBroker` to query server-rendered SVG elements.
 * @type {Readonly<{
 *   WIRE: string,
 *   FLOW: string,
 *   PIN: string,
 *   REGISTER_LABEL: string
 * }>}
 */
export const SCHEMATIC_SELECTORS = Object.freeze({
    WIRE: ".wire-base, .loc-wire-path",
    FLOW: ".wire-flow, .loc-wire-flow",
    PIN: ".pin-node, .loc-pin-node",
    REGISTER_LABEL: "[data-plain][data-tech]",
});
