/**
 * @fileoverview Orchestration service coordinating API hydration, 3D scene
 * state, 2D schematic state, camera focus, smoke test, and fault simulation.
 * Zero raw DOM element lookups.
 */

import {
    CAMERA_PRESETS,
    DEFAULT_ARCHETYPE_SLUG,
    DEFAULT_FAULT_KEY,
    DEFAULT_VISIBLE_LAYERS,
    ISLAND_TABS,
    LAYER_IDS,
    PROJECTIONS,
    REGISTERS,
    THEMES,
    VIEW_MODES,
    WIRING_LAYER_ID,
} from "../../models/locator-models.js";

/**
 * @typedef {import("../../models/locator-models.js").ArchetypeSceneSpec} ArchetypeSceneSpec
 * @typedef {import("../../models/locator-models.js").RankedLocatorPlan} RankedLocatorPlan
 * @typedef {import("../../models/locator-models.js").NodeSpec} NodeSpec
 * @typedef {import("../../models/locator-models.js").RankedSuspectSpec} RankedSuspectSpec
 * @typedef {import("../../models/locator-models.js").FaultModelSpec} FaultModelSpec
 * @typedef {import("../../models/locator-models.js").SmokeProfileSpec} SmokeProfileSpec
 * @typedef {import("../../models/locator-models.js").SmokeParticle} SmokeParticle
 * @typedef {import("../../models/locator-models.js").SvgWireVisual} SvgWireVisual
 * @typedef {import("../../models/locator-models.js").ScopeWaveformResult} ScopeWaveformResult
 * @typedef {import("../../models/locator-models.js").FrameSyncState} FrameSyncState
 * @typedef {import("../../models/locator-models.js").WorkbenchState} WorkbenchState
 * @typedef {import("../../models/locator-models.js").ViewMode} ViewMode
 * @typedef {import("../../models/locator-models.js").LanguageRegister} LanguageRegister
 * @typedef {import("../../models/locator-models.js").IslandTab} IslandTab
 * @typedef {import("../../models/locator-models.js").ThemeMode} ThemeMode
 * @typedef {import("../../brokers/locator-api-broker.js").LocatorApiBroker} LocatorApiBroker
 * @typedef {import("../../brokers/scene-broker.js").SceneBroker} SceneBroker
 * @typedef {import("../../brokers/schematic-dom-broker.js").SchematicDomBroker} SchematicDomBroker
 * @typedef {import("../foundations/camera-focus-service.js").CameraFocusService} CameraFocusService
 * @typedef {import("../foundations/smoke-test-service.js").SmokeTestService} SmokeTestService
 * @typedef {import("../foundations/fault-sim-service.js").FaultSimService} FaultSimService
 */

/**
 * Orchestration service managing canonical workbench state and coordinating
 * brokers and foundation services.
 * @class
 */
export class LocatorOrchestrationService {
    /**
     * Creates a new `LocatorOrchestrationService`.
     *
     * @param {LocatorApiBroker} apiBroker
     * @param {SceneBroker} sceneBroker
     * @param {SchematicDomBroker} schematicBroker
     * @param {CameraFocusService} cameraFocusService
     * @param {SmokeTestService} smokeTestService
     * @param {FaultSimService} faultSimService
     * @param {ThemeMode} [initialTheme=THEMES.DARK]
     */
    constructor(
        apiBroker,
        sceneBroker,
        schematicBroker,
        cameraFocusService,
        smokeTestService,
        faultSimService,
        initialTheme = THEMES.DARK,
    ) {
        /** @type {LocatorApiBroker} */
        this.apiBroker = apiBroker;
        /** @type {SceneBroker} */
        this.sceneBroker = sceneBroker;
        /** @type {SchematicDomBroker} */
        this.schematicBroker = schematicBroker;
        /** @type {CameraFocusService} */
        this.cameraFocusService = cameraFocusService;
        /** @type {SmokeTestService} */
        this.smokeTestService = smokeTestService;
        /** @type {FaultSimService} */
        this.faultSimService = faultSimService;

        /** @type {Array<(state: WorkbenchState) => void>} */
        this.listeners = [];
        /** @type {ArchetypeSceneSpec | null} */
        this.sceneSpec = null;
        /** @type {RankedLocatorPlan | null} */
        this.plan = null;
        /** @type {Map<string, NodeSpec>} */
        this.nodesById = new Map();
        /** @type {Map<string, RankedSuspectSpec>} */
        this.suspectsById = new Map();
        /** @type {Array<SmokeParticle>} */
        this.particles = [];
        /** @type {number} */
        this.loadGeneration = 0;

        const normalizedTheme = initialTheme === THEMES.LIGHT ? THEMES.LIGHT : THEMES.DARK;

        /** @type {WorkbenchState} */
        this.state = {
            sessionId: "",
            archetype: DEFAULT_ARCHETYPE_SLUG,
            layers: new Set(DEFAULT_VISIBLE_LAYERS),
            viewMode: VIEW_MODES.THREE_D,
            smokeTest: false,
            smokeMode: "",
            explode: false,
            xray: false,
            projection: PROJECTIONS.PERSP,
            register: REGISTERS.PLAIN,
            theme: normalizedTheme,
            selectedPart: "",
            selectedWire: "",
            activeFault: DEFAULT_FAULT_KEY,
            activeTab: ISLAND_TABS.PROBE,
            loading: false,
            error: null,
        };

        this.sceneBroker.onPartSelect = (partId) => this.selectPart(partId, false);
        this.schematicBroker.bindWireClicks((wireId) => this.selectWire(wireId));
    }

    /**
     * Subscribes a view listener to canonical workbench state updates.
     *
     * @param {(state: WorkbenchState) => void} listener
     * @returns {void}
     */
    subscribe(listener) {
        this.listeners.push(listener);
    }

    /**
     * Synchronizes brokers with current state and notifies all subscribers.
     *
     * @returns {void}
     */
    emit() {
        const isTech = this.state.register === REGISTERS.TECH;
        const faultModel = this.getActiveFaultModel();
        const smokeProfile = this.getActiveSmokeProfile();

        /** @type {Map<string, string>} */
        const wireColorOverrides = new Map();
        if (this.sceneSpec && Array.isArray(this.sceneSpec.tubes)) {
            for (const tube of this.sceneSpec.tubes) {
                if (tube?.wire_id) {
                    const resolved = this.faultSimService.resolveWireColor(
                        faultModel,
                        tube.wire_id,
                        tube.color,
                    );
                    wireColorOverrides.set(tube.wire_id, resolved);
                }
            }
        }

        this.sceneBroker.visibleLayers = new Set(this.state.layers);
        this.sceneBroker.targetExplode = this.state.explode ? 1 : 0;
        this.sceneBroker.xray = this.state.xray;
        this.sceneBroker.smokeActive = this.state.smokeTest;
        this.sceneBroker.projection = this.state.projection;
        this.sceneBroker.register = this.state.register;
        this.sceneBroker.theme = this.state.theme;
        this.sceneBroker.selectedPartId = this.state.selectedPart;
        this.sceneBroker.selectedWireId = this.state.selectedWire;
        this.sceneBroker.setWireColorOverrides(wireColorOverrides);
        this.sceneBroker.setSmokeEquipment(smokeProfile ? smokeProfile.equipment : []);

        /** @type {Map<string, SvgWireVisual>} */
        const svgVisuals = new Map();
        for (const [wireId, baseStroke] of this.schematicBroker.getWireBaseStrokes().entries()) {
            svgVisuals.set(
                wireId,
                this.faultSimService.resolveSvgWireVisual(faultModel, wireId, baseStroke),
            );
        }
        const badge = this.faultSimService.resolveFaultBadge(faultModel, isTech);

        this.schematicBroker.syncHighlight(this.state.selectedWire);
        this.schematicBroker.syncRegisterLabels(isTech);
        this.schematicBroker.applyWireVisuals(svgVisuals);
        this.schematicBroker.setFaultBadge(badge);

        for (const listener of this.listeners) {
            listener(this.state);
        }
    }

    /**
     * Hydrates scene specification and ranked diagnostic plan from the API.
     *
     * @param {string} sessionId
     * @param {string} archetypeSlug
     * @param {string} [initialFocus=""]
     * @returns {Promise<void>}
     */
    async initialize(sessionId, archetypeSlug, initialFocus = "") {
        this.state.sessionId = sessionId || "";
        const slug = archetypeSlug || DEFAULT_ARCHETYPE_SLUG;
        await this.loadArchetypeAndPlan(slug, initialFocus);
    }

    /**
     * Switches the active engine archetype and re-hydrates both 3D scene and plan.
     *
     * @param {string} slug
     * @returns {Promise<void>}
     */
    async changeArchetype(slug) {
        if (!slug) {
            return;
        }
        await this.loadArchetypeAndPlan(slug, "");
    }

    /**
     * Fetches scene spec and diagnostic plan concurrently and hydrates state.
     *
     * @param {string} slug
     * @param {string} focusNodeId
     * @returns {Promise<void>}
     */
    async loadArchetypeAndPlan(slug, focusNodeId) {
        const generation = ++this.loadGeneration;
        this.state.archetype = slug;
        this.state.loading = true;
        this.state.error = null;
        this.emit();

        try {
            const [sceneSpec, plan] = await Promise.all([
                this.apiBroker.fetchArchetypeScene(slug),
                this.apiBroker.fetchLocatorPlan(this.state.sessionId, slug),
            ]);

            if (generation !== this.loadGeneration) {
                return;
            }

            this.hydrate(sceneSpec, plan, focusNodeId);
        } catch (err) {
            if (generation !== this.loadGeneration) {
                return;
            }
            this.state.loading = false;
            this.state.error = err instanceof Error ? err.message : "Failed to load locator data";
            this.emit();
        }
    }

    /**
     * Applies fetched `ArchetypeSceneSpec` and `RankedLocatorPlan` to state and brokers.
     *
     * @param {ArchetypeSceneSpec} sceneSpec
     * @param {RankedLocatorPlan} plan
     * @param {string} focusNodeId
     * @returns {void}
     */
    hydrate(sceneSpec, plan, focusNodeId) {
        this.sceneSpec = sceneSpec;
        this.plan = plan;
        this.particles.length = 0;

        this.nodesById.clear();
        if (plan && Array.isArray(plan.nodes)) {
            for (const node of plan.nodes) {
                if (node?.id) {
                    this.nodesById.set(node.id, node);
                }
            }
        }

        this.suspectsById.clear();
        /** @type {Map<string, number>} */
        const rankMap = new Map();
        if (plan && Array.isArray(plan.suspects)) {
            for (const suspect of plan.suspects) {
                if (suspect?.node_id) {
                    this.suspectsById.set(suspect.node_id, suspect);
                    rankMap.set(suspect.node_id, suspect.rank);
                }
            }
        }

        this.sceneBroker.setSceneSpec(sceneSpec);
        this.sceneBroker.setSuspectRanks(rankMap);

        const firstSuspect =
            plan && Array.isArray(plan.suspects) && plan.suspects.length > 0
                ? plan.suspects[0].node_id
                : "";
        const firstNode =
            plan && Array.isArray(plan.nodes) && plan.nodes.length > 0 ? plan.nodes[0].id : "";

        const resolvedPart =
            focusNodeId && this.nodesById.has(focusNodeId)
                ? focusNodeId
                : firstSuspect || firstNode;

        const selectedNode = this.nodesById.get(resolvedPart);
        const firstPinWire =
            plan && Array.isArray(plan.pinouts) && plan.pinouts.length > 0
                ? plan.pinouts[0].wire_id
                : "";

        this.state.archetype = sceneSpec?.slug || this.state.archetype;
        this.state.selectedPart = resolvedPart;
        this.state.selectedWire = selectedNode?.primary_net_id || firstPinWire;

        const recommendedMode = plan?.recommended_smoke_mode || "";
        const resolvedProfile = this.smokeTestService.resolveProfile(sceneSpec, recommendedMode);
        this.state.smokeMode = resolvedProfile ? resolvedProfile.mode : recommendedMode;

        const defaultFault = this.faultSimService.resolveFaultModel(plan, DEFAULT_FAULT_KEY);
        this.state.activeFault = defaultFault ? defaultFault.key : DEFAULT_FAULT_KEY;
        this.state.loading = false;
        this.state.error = null;

        const focusPose = focusNodeId
            ? this.cameraFocusService.resolvePartFocusPreset(sceneSpec, focusNodeId)
            : null;
        if (focusPose) {
            this.sceneBroker.setTargetCamera(focusPose);
        } else {
            this.snapCamera(CAMERA_PRESETS.ISO);
        }

        this.emit();
    }

    /**
     * Advances animation clock, smoke physics, and renders one 3D frame.
     *
     * @param {number} now
     * @returns {FrameSyncState}
     */
    stepAndRenderFrame(now) {
        const dt = this.sceneBroker.advanceFrame(now);
        const activeProfile = this.getActiveSmokeProfile();
        this.smokeTestService.stepParticles(
            this.particles,
            dt,
            this.state.smokeTest,
            activeProfile,
            (layer) => this.sceneBroker.layerOffset(layer),
        );
        this.sceneBroker.renderFrame(this.particles);

        const zoom = this.cameraFocusService.clampZoom(this.sceneBroker.getTargetZoom());
        return {
            zoom,
            zoomPercent: Math.round(zoom * 100),
            zoomLabel: this.cameraFocusService.formatZoomPercent(zoom),
        };
    }

    /**
     * Computes the mini-oscilloscope SVG waveform for the current phase.
     *
     * @param {number} phase
     * @returns {ScopeWaveformResult}
     */
    getMiniScopeWaveform(phase) {
        const faultModel = this.getActiveFaultModel();
        const selectedNode = this.getSelectedNode();
        const probeScopeKind = selectedNode?.probe ? selectedNode.probe.scope_kind : undefined;
        return this.faultSimService.buildScopeWaveform(
            faultModel,
            this.state.selectedWire,
            probeScopeKind,
            phase,
        );
    }

    /**
     * Updates active UI theme.
     *
     * @param {string} theme
     * @returns {void}
     */
    setTheme(theme) {
        /** @type {ThemeMode} */
        const next = theme === THEMES.LIGHT ? THEMES.LIGHT : THEMES.DARK;
        if (this.state.theme === next) {
            return;
        }
        this.state.theme = next;
        this.emit();
    }

    /**
     * Toggles visibility of a numeric engine bay layer.
     *
     * @param {number} layerNum
     * @returns {void}
     */
    toggleLayer(layerNum) {
        if (this.state.layers.has(layerNum)) {
            this.state.layers.delete(layerNum);
        } else {
            this.state.layers.add(layerNum);
        }
        this.emit();
    }

    /**
     * Sets the center viewport layout mode (`3d`, `split`, or `2d`).
     *
     * @param {ViewMode} mode
     * @returns {void}
     */
    setViewMode(mode) {
        this.state.viewMode = mode;
        if (mode === VIEW_MODES.SPLIT || mode === VIEW_MODES.TWO_D) {
            this.state.layers.add(WIRING_LAYER_ID);
        }
        this.emit();
        this.sceneBroker.scheduleResize();
    }

    /**
     * Toggles the pressurized smoke test simulation on or off.
     *
     * @param {boolean} [forceState]
     * @returns {void}
     */
    toggleSmokeTest(forceState) {
        this.state.smokeTest = typeof forceState === "boolean" ? forceState : !this.state.smokeTest;
        this.emit();
    }

    /**
     * Selects a smoke profile mode and activates smoke simulation.
     *
     * @param {string} mode
     * @returns {void}
     */
    setSmokeMode(mode) {
        const profile = this.smokeTestService.resolveProfile(this.sceneSpec, mode);
        this.state.smokeMode = profile ? profile.mode : mode;
        this.state.smokeTest = true;
        if (profile?.default_focus_node) {
            this.selectPart(profile.default_focus_node, true);
            return;
        }
        this.emit();
    }

    /**
     * Toggles exploded view, revealing wiring when exploded.
     *
     * @returns {void}
     */
    toggleExplode() {
        this.state.explode = !this.state.explode;
        if (this.state.explode) {
            this.state.layers.add(WIRING_LAYER_ID);
        }
        this.emit();
    }

    /**
     * Toggles X-Ray transparency mode.
     *
     * @returns {void}
     */
    toggleXray() {
        this.state.xray = !this.state.xray;
        this.emit();
    }

    /**
     * Switches between perspective and orthographic 3D projection.
     *
     * @returns {void}
     */
    toggleProjection() {
        this.state.projection =
            this.state.projection === PROJECTIONS.PERSP ? PROJECTIONS.ORTHO : PROJECTIONS.PERSP;
        this.emit();
    }

    /**
     * Sets the language register (`plain` or `tech`).
     *
     * @param {LanguageRegister} register
     * @returns {void}
     */
    setRegister(register) {
        this.state.register = register === REGISTERS.TECH ? REGISTERS.TECH : REGISTERS.PLAIN;
        this.emit();
    }

    /**
     * Selects a component node and optionally focuses the 3D camera on it.
     *
     * @param {string} partId
     * @param {boolean} [focusCamera=false]
     * @returns {void}
     */
    selectPart(partId, focusCamera = false) {
        this.state.selectedPart = partId;
        const node = this.nodesById.get(partId);
        if (node) {
            if (node.primary_net_id) {
                this.state.selectedWire = node.primary_net_id;
            }
            if (node.layer === WIRING_LAYER_ID || node.layer === LAYER_IDS.IGNITION) {
                this.state.layers.add(WIRING_LAYER_ID);
            }
        }
        if (focusCamera) {
            const pose = this.cameraFocusService.resolvePartFocusPreset(this.sceneSpec, partId);
            if (pose) {
                this.sceneBroker.setTargetCamera(pose);
            }
        }
        this.emit();
    }

    /**
     * Selects a wire net ID and reveals the wiring layer.
     *
     * @param {string} wireId
     * @returns {void}
     */
    selectWire(wireId) {
        if (!wireId) {
            return;
        }
        this.state.selectedWire = wireId;
        this.state.layers.add(WIRING_LAYER_ID);
        for (const node of this.nodesById.values()) {
            if (node.primary_net_id === wireId) {
                this.state.selectedPart = node.id;
                break;
            }
        }
        this.emit();
    }

    /**
     * Activates a What-If fault model from `plan.fault_models`.
     *
     * @param {string} faultKey
     * @returns {void}
     */
    setFault(faultKey) {
        const model = this.faultSimService.resolveFaultModel(this.plan, faultKey);
        this.state.activeFault = model ? model.key : faultKey;
        this.state.layers.add(WIRING_LAYER_ID);
        if (model?.highlighted_wire_id) {
            this.state.selectedWire = model.highlighted_wire_id;
            for (const node of this.nodesById.values()) {
                if (node.primary_net_id === model.highlighted_wire_id) {
                    this.state.selectedPart = node.id;
                    break;
                }
            }
        }
        this.emit();
    }

    /**
     * Sets the active Right Island tab (`probe`, `faults`, or `chat`).
     *
     * @param {IslandTab} tabKey
     * @returns {void}
     */
    setTab(tabKey) {
        this.state.activeTab = tabKey;
        this.emit();
    }

    /**
     * Snaps the 3D camera to a named preset.
     *
     * @param {string} presetKey
     * @returns {void}
     */
    snapCamera(presetKey) {
        const pose = this.cameraFocusService.resolveCameraPreset(this.sceneSpec, presetKey);
        if (pose) {
            this.sceneBroker.setTargetCamera(pose);
        }
    }

    /**
     * Adjusts 3D camera zoom by a multiplicative factor.
     *
     * @param {number} factor
     * @returns {void}
     */
    applyZoom(factor) {
        this.sceneBroker.applyZoomFactor(factor);
    }

    /**
     * Sets 3D camera zoom from a slider percentage (20..400).
     *
     * @param {number} percent
     * @returns {string} Formatted zoom percentage label.
     */
    setZoomPercent(percent) {
        const zoom = this.cameraFocusService.zoomFromPercent(percent);
        this.sceneBroker.setTargetZoom(zoom);
        return this.cameraFocusService.formatZoomPercent(zoom);
    }

    /**
     * Returns whether an active What-If fault is currently simulated.
     *
     * @returns {boolean}
     */
    isFaultActive() {
        return this.faultSimService.isActiveFault(this.getActiveFaultModel());
    }

    /**
     * Resolves the canonical CSS status dot class for an API `status_code`.
     *
     * @param {string | undefined} statusCode
     * @returns {string}
     */
    getStatusDotClass(statusCode) {
        return this.faultSimService.resolveStatusDotClass(statusCode);
    }

    /**
     * Returns the currently selected `NodeSpec`, if available.
     *
     * @returns {NodeSpec | null}
     */
    getSelectedNode() {
        if (this.nodesById.has(this.state.selectedPart)) {
            return this.nodesById.get(this.state.selectedPart) || null;
        }
        const first = this.nodesById.values().next();
        return first.done ? null : first.value;
    }

    /**
     * Returns the `RankedSuspectSpec` for the currently selected node, if any.
     *
     * @returns {RankedSuspectSpec | null}
     */
    getSelectedSuspect() {
        return this.suspectsById.get(this.state.selectedPart) || null;
    }

    /**
     * Returns the active `FaultModelSpec` from the hydrated plan.
     *
     * @returns {FaultModelSpec | null}
     */
    getActiveFaultModel() {
        return this.faultSimService.resolveFaultModel(this.plan, this.state.activeFault);
    }

    /**
     * Returns the active `SmokeProfileSpec` from the hydrated scene specification.
     *
     * @returns {SmokeProfileSpec | null}
     */
    getActiveSmokeProfile() {
        return this.smokeTestService.resolveProfile(this.sceneSpec, this.state.smokeMode);
    }

    /**
     * Resolves a human-readable circuit label for a wire ID from `plan.pinouts`.
     *
     * @param {string} wireId
     * @returns {string}
     */
    getWireLabel(wireId) {
        const isTech = this.state.register === REGISTERS.TECH;
        const pinouts = this.plan && Array.isArray(this.plan.pinouts) ? this.plan.pinouts : [];
        const row = pinouts.find((p) => p && p.wire_id === wireId);
        if (row) {
            const circuit = isTech
                ? row.circuit_technical || row.circuit_plain
                : row.circuit_plain || row.circuit_technical;
            return row.pin_number ? `Pin ${row.pin_number} ${circuit}` : circuit;
        }
        return wireId || "";
    }
}
