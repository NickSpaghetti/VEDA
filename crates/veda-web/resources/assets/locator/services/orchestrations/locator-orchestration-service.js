/**
 * @fileoverview Orchestration service coordinating API hydration, 3D scene
 * state, 2D schematic state, camera focus, smoke test, and fault simulation.
 * Zero raw DOM element lookups.
 */

import {
    CAMERA_PRESETS,
    DEFAULT_ARCHETYPE_SLUG,
    DEFAULT_FAULT_KEY,
    DEFAULT_SCHEMATIC_SLUG,
    DEFAULT_VISIBLE_LAYERS,
    DIRECTIVE_OPS,
    ISLAND_TABS,
    LAYER_IDS,
    LAYER_LABELS,
    LAYER_NAME_TO_ID,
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
 * @typedef {import("../../models/locator-models.js").PinoutRowSpec} PinoutRowSpec
 * @typedef {import("../../models/locator-models.js").FaultModelSpec} FaultModelSpec
 * @typedef {import("../../models/locator-models.js").SchematicSummary} SchematicSummary
 * @typedef {import("../../models/locator-models.js").SchematicDiagramSpec} SchematicDiagramSpec
 * @typedef {import("../../models/locator-models.js").SchematicApiResponse} SchematicApiResponse
 * @typedef {import("../../models/locator-models.js").SmokeProfileSpec} SmokeProfileSpec
 * @typedef {import("../../models/locator-models.js").SmokeParticle} SmokeParticle
 * @typedef {import("../../models/locator-models.js").SvgWireVisual} SvgWireVisual
 * @typedef {import("../../models/locator-models.js").ScopeWaveformResult} ScopeWaveformResult
 * @typedef {import("../../models/locator-models.js").FrameSyncState} FrameSyncState
 * @typedef {import("../../models/locator-models.js").LocatorDirective} LocatorDirective
 * @typedef {import("../../models/locator-models.js").DirectiveBatchEvent} DirectiveBatchEvent
 * @typedef {import("../../models/locator-models.js").WorkbenchState} WorkbenchState
 * @typedef {import("../../models/locator-models.js").ViewMode} ViewMode
 * @typedef {import("../../models/locator-models.js").LanguageRegister} LanguageRegister
 * @typedef {import("../../models/locator-models.js").IslandTab} IslandTab
 * @typedef {import("../../models/locator-models.js").ThemeMode} ThemeMode
 * @typedef {import("../../brokers/locator-api-broker.js").LocatorApiBroker} LocatorApiBroker
 * @typedef {import("../../brokers/realtime-stream-broker.js").RealtimeStreamBroker} RealtimeStreamBroker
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
     * @param {RealtimeStreamBroker} realtimeBroker
     * @param {CameraFocusService} cameraFocusService
     * @param {SmokeTestService} smokeTestService
     * @param {FaultSimService} faultSimService
     * @param {ThemeMode} [initialTheme=THEMES.DARK]
     */
    constructor(
        apiBroker,
        sceneBroker,
        schematicBroker,
        realtimeBroker,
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
        /** @type {RealtimeStreamBroker} */
        this.realtimeBroker = realtimeBroker;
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
        /** @type {number} */
        this.schematicGeneration = 0;
        /** @type {Array<SchematicSummary>} */
        this.schematicCatalog = [];
        /** @type {SchematicApiResponse | null} */
        this.activeSchematicData = null;
        /** @type {string} */
        this.mountedSvgMarkup = "";

        const normalizedTheme = initialTheme === THEMES.LIGHT ? THEMES.LIGHT : THEMES.DARK;

        /** @type {WorkbenchState} */
        this.state = {
            sessionId: "",
            archetype: DEFAULT_ARCHETYPE_SLUG,
            packId: "",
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
            activeSchematic: DEFAULT_SCHEMATIC_SLUG,
            activeFault: DEFAULT_FAULT_KEY,
            activeTab: ISLAND_TABS.PROBE,
            agentControlling: false,
            agentNote: "",
            loading: false,
            error: null,
        };

        this.sceneBroker.onPartSelect = (partId) => this.selectPart(partId, false);
        this.sceneBroker.onUserInteract = () => this.takeManualControl();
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

        this.sceneBroker.setVisibleLayers(this.state.layers);
        this.sceneBroker.setTargetExplode(this.state.explode ? 1 : 0);
        this.sceneBroker.setXray(this.state.xray);
        this.sceneBroker.setSmokeState(
            this.state.smokeTest,
            smokeProfile ? smokeProfile.equipment : [],
        );
        this.sceneBroker.setProjection(this.state.projection);
        this.sceneBroker.setRegister(this.state.register);
        this.sceneBroker.setTheme(this.state.theme);
        this.sceneBroker.setSelectedPart(this.state.selectedPart);
        this.sceneBroker.setSelectedWire(this.state.selectedWire);
        this.sceneBroker.setWireColorOverrides(wireColorOverrides);

        if (this.activeSchematicData) {
            const nextSvg = isTech
                ? this.activeSchematicData.svg_technical || this.activeSchematicData.svg_plain
                : this.activeSchematicData.svg_plain || this.activeSchematicData.svg_technical;
            if (nextSvg && nextSvg !== this.mountedSvgMarkup) {
                this.schematicBroker.mountSvg(nextSvg);
                this.mountedSvgMarkup = nextSvg;
            }
        }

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
     * Hydrates schematic catalog, scene specification, ranked diagnostic plan,
     * and the initial node-matched pure-Rust 2D schematic from the API.
     *
     * @param {string} sessionId
     * @param {string} archetypeSlug
     * @param {string} [initialFocus=""]
     * @param {string} [initialPackId=""]
     * @returns {Promise<void>}
     */
    async initialize(sessionId, archetypeSlug, initialFocus = "", initialPackId = "") {
        this.state.sessionId = sessionId || "";
        this.state.packId = initialPackId || "";
        if (this.realtimeBroker) {
            this.realtimeBroker.connect(this.state.sessionId, (batch) => {
                this.applyDirectiveBatch(batch);
            });
        }
        const slug = archetypeSlug || DEFAULT_ARCHETYPE_SLUG;
        const [catalog] = await Promise.all([
            this.apiBroker.fetchSchematicCatalog().catch(() => []),
            this.loadArchetypeAndPlan(slug, initialFocus),
        ]);
        this.schematicCatalog = Array.isArray(catalog) ? catalog : [];
        const matchedSlug =
            this.resolveSchematicSlugForNode(this.state.selectedPart) || DEFAULT_SCHEMATIC_SLUG;
        await this.selectSchematic(matchedSlug);
    }

    /**
     * Resolves a schematic slug whose `node_ids` include `nodeId`, or `null` if none match.
     *
     * @param {string} nodeId
     * @returns {string | null}
     */
    resolveSchematicSlugForNode(nodeId) {
        if (!nodeId || !Array.isArray(this.schematicCatalog)) {
            return null;
        }
        for (const item of this.schematicCatalog) {
            if (item && Array.isArray(item.node_ids) && item.node_ids.includes(nodeId)) {
                return item.slug;
            }
        }
        return null;
    }

    /**
     * Loads a pure-Rust 2D schematic by slug, mounts its register-matched SVG,
     * updates pinouts and fault models, and re-renders the workbench.
     *
     * @param {string} slug
     * @returns {Promise<void>}
     */
    async selectSchematic(slug) {
        const cleanSlug = String(slug || "").trim();
        if (!cleanSlug) {
            return;
        }
        const generation = ++this.schematicGeneration;
        try {
            const response = await this.apiBroker.fetchSchematic(cleanSlug);
            if (generation !== this.schematicGeneration) {
                return;
            }
            this.activeSchematicData = response;
            this.state.activeSchematic = response?.diagram?.slug || cleanSlug;

            const activePinouts = this.getActivePinouts();
            const hasSelectedWire = activePinouts.some(
                (row) => row && row.wire_id === this.state.selectedWire,
            );
            if (!hasSelectedWire && activePinouts.length > 0) {
                this.state.selectedWire = activePinouts[0].wire_id;
            }

            const defaultFault = this.faultSimService.resolveFaultModel(
                this.buildFaultModelContainer(),
                DEFAULT_FAULT_KEY,
            );
            this.state.activeFault = defaultFault ? defaultFault.key : DEFAULT_FAULT_KEY;
            this.mountedSvgMarkup = "";
            this.emit();
        } catch {
            if (generation !== this.schematicGeneration) {
                return;
            }
            this.emit();
        }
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
                this.apiBroker.fetchLocatorPlan(
                    this.state.sessionId,
                    slug,
                    this.state.packId || "",
                ),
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
     * Switches the active Tier-1 Data Pack overlay and reloads the diagnostic plan.
     *
     * @param {string} packId
     * @returns {Promise<void>}
     */
    async setPack(packId) {
        this.state.packId = String(packId || "").trim();
        await this.loadArchetypeAndPlan(this.state.archetype, this.state.selectedPart);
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

        this.sceneBroker.loadArchetype(sceneSpec);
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
        const mappedSlug = this.resolveSchematicSlugForNode(partId);
        if (mappedSlug && mappedSlug !== this.state.activeSchematic) {
            this.selectSchematic(mappedSlug).catch(() => undefined);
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
     * Activates a What-If fault model from the active schematic or plan.
     *
     * @param {string} faultKey
     * @returns {void}
     */
    setFault(faultKey) {
        const model = this.faultSimService.resolveFaultModel(
            this.buildFaultModelContainer(),
            faultKey,
        );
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
     * Returns the catalog of available 2D schematics.
     *
     * @returns {ReadonlyArray<SchematicSummary>}
     */
    getSchematicCatalog() {
        return this.schematicCatalog;
    }

    /**
     * Returns the active schematic diagram metadata, if loaded.
     *
     * @returns {SchematicDiagramSpec | SchematicSummary | null}
     */
    getActiveSchematicMeta() {
        if (this.activeSchematicData?.diagram) {
            return this.activeSchematicData.diagram;
        }
        const match = this.schematicCatalog.find((s) => s && s.slug === this.state.activeSchematic);
        return match || null;
    }

    /**
     * Returns pack pinout rows matching the selected node when present, otherwise
     * the active 2D schematic pinouts, falling back to `plan.pinouts`.
     *
     * @returns {Array<PinoutRowSpec>}
     */
    getActivePinouts() {
        if (this.plan && Array.isArray(this.plan.pinouts) && this.state.selectedPart) {
            const packMatches = this.plan.pinouts.filter(
                (row) => row && row.node_id === this.state.selectedPart,
            );
            if (packMatches.length > 0) {
                return packMatches;
            }
        }
        if (
            this.activeSchematicData &&
            Array.isArray(this.activeSchematicData.pinouts) &&
            this.activeSchematicData.pinouts.length > 0
        ) {
            return this.activeSchematicData.pinouts;
        }
        return this.plan && Array.isArray(this.plan.pinouts) ? this.plan.pinouts : [];
    }

    /**
     * Returns the factory connector ID for the active pack pinout rows, if any.
     *
     * @returns {string}
     */
    getActivePackConnectorId() {
        if (!this.plan || !Array.isArray(this.plan.pinouts) || !this.state.selectedPart) {
            return "";
        }
        const match = this.plan.pinouts.find(
            (row) => row && row.node_id === this.state.selectedPart && row.connector_id,
        );
        return match?.connector_id || "";
    }

    /**
     * Returns the active fault models (from the active schematic, falling back to `plan.fault_models`).
     *
     * @returns {Array<FaultModelSpec>}
     */
    getActiveFaultModels() {
        if (
            this.activeSchematicData &&
            Array.isArray(this.activeSchematicData.fault_models) &&
            this.activeSchematicData.fault_models.length > 0
        ) {
            return this.activeSchematicData.fault_models;
        }
        return this.plan && Array.isArray(this.plan.fault_models) ? this.plan.fault_models : [];
    }

    /**
     * Builds a lightweight container matching `FaultSimService.resolveFaultModel`.
     *
     * @returns {RankedLocatorPlan}
     */
    buildFaultModelContainer() {
        return /** @type {RankedLocatorPlan} */ (
            /** @type {unknown} */ ({ fault_models: this.getActiveFaultModels() })
        );
    }

    /**
     * Returns the active `FaultModelSpec` from the active schematic or hydrated plan.
     *
     * @returns {FaultModelSpec | null}
     */
    getActiveFaultModel() {
        return this.faultSimService.resolveFaultModel(
            this.buildFaultModelContainer(),
            this.state.activeFault,
        );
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
     * Resolves a numeric layer ID from either a numeric ID or snake-case layer name.
     *
     * @param {string | number | undefined} rawLayer
     * @returns {number | null}
     */
    resolveLayerId(rawLayer) {
        if (typeof rawLayer === "number" && Number.isInteger(rawLayer)) {
            return Object.hasOwn(LAYER_LABELS, rawLayer) ? rawLayer : null;
        }
        if (typeof rawLayer === "string") {
            const key = rawLayer.trim().toLowerCase();
            if (Object.hasOwn(LAYER_NAME_TO_ID, key)) {
                return LAYER_NAME_TO_ID[key];
            }
            const parsed = Number.parseInt(key, 10);
            if (Number.isInteger(parsed) && Object.hasOwn(LAYER_LABELS, parsed)) {
                return parsed;
            }
        }
        return null;
    }

    /**
     * Applies a single validated `LocatorDirective` to the 3D and 2D workbench.
     *
     * @param {LocatorDirective} directive
     * @returns {void}
     */
    applyDirective(directive) {
        if (!directive || typeof directive !== "object") {
            return;
        }
        switch (directive.op) {
            case DIRECTIVE_OPS.FOCUS_NODE: {
                if (typeof directive.node_id === "string" && directive.node_id.trim().length > 0) {
                    this.selectPart(directive.node_id.trim(), true);
                }
                if (typeof directive.zoom === "number" && Number.isFinite(directive.zoom)) {
                    this.sceneBroker.setTargetZoom(directive.zoom);
                }
                break;
            }
            case DIRECTIVE_OPS.HIGHLIGHT_NETS: {
                if (Array.isArray(directive.net_ids) && directive.net_ids.length > 0) {
                    const firstNet = String(directive.net_ids[0] || "").trim();
                    if (firstNet) {
                        this.state.layers.add(WIRING_LAYER_ID);
                        this.selectWire(firstNet);
                    }
                }
                break;
            }
            case DIRECTIVE_OPS.SET_LAYER: {
                const layerId = this.resolveLayerId(directive.layer);
                if (layerId !== null) {
                    if (typeof directive.visible === "boolean") {
                        if (directive.visible) {
                            this.state.layers.add(layerId);
                        } else {
                            this.state.layers.delete(layerId);
                        }
                        this.emit();
                    } else {
                        this.toggleLayer(layerId);
                    }
                }
                break;
            }
            case DIRECTIVE_OPS.START_SMOKE_TEST: {
                if (typeof directive.mode === "string" && directive.mode.trim().length > 0) {
                    this.setSmokeMode(directive.mode.trim());
                } else {
                    this.toggleSmokeTest(true);
                }
                break;
            }
            default: {
                break;
            }
        }
    }

    /**
     * Applies a batch of validated agent directives and marks the view as agent-controlled.
     *
     * @param {DirectiveBatchEvent} batch
     * @returns {void}
     */
    applyDirectiveBatch(batch) {
        if (!batch || typeof batch !== "object") {
            return;
        }
        this.state.agentControlling = true;
        this.state.agentNote =
            typeof batch.note === "string" && batch.note.trim().length > 0
                ? batch.note.trim()
                : "Agent updated view";

        if (Array.isArray(batch.directives)) {
            for (const directive of batch.directives) {
                this.applyDirective(directive);
            }
        }
        this.emit();
    }

    /**
     * Returns manual camera control to the user and hides the agent control pill.
     *
     * @returns {void}
     */
    takeManualControl() {
        if (!this.state.agentControlling) {
            return;
        }
        this.state.agentControlling = false;
        this.state.agentNote = "";
        this.emit();
    }

    /**
     * Formats a concise action-chip label for a validated `LocatorDirective`.
     *
     * @param {LocatorDirective} directive
     * @returns {string}
     */
    formatDirectiveLabel(directive) {
        if (!directive || typeof directive !== "object") {
            return "Apply Action";
        }
        const isTech = this.state.register === REGISTERS.TECH;
        switch (directive.op) {
            case DIRECTIVE_OPS.FOCUS_NODE: {
                const nodeId = directive.node_id || "";
                const node = this.nodesById.get(nodeId);
                if (node) {
                    const name = isTech
                        ? node.label_technical || node.label_plain
                        : node.label_plain || node.label_technical;
                    return `Focus: ${name}`;
                }
                return `Focus: ${nodeId}`;
            }
            case DIRECTIVE_OPS.HIGHLIGHT_NETS: {
                const firstNet =
                    Array.isArray(directive.net_ids) && directive.net_ids.length > 0
                        ? directive.net_ids[0]
                        : "";
                return `Highlight: ${this.getWireLabel(firstNet) || firstNet}`;
            }
            case DIRECTIVE_OPS.SET_LAYER: {
                const layerId = this.resolveLayerId(directive.layer);
                const label = layerId !== null ? LAYER_LABELS[layerId] : String(directive.layer);
                const stateLabel = directive.visible === false ? "Off" : "On";
                return `Layer: ${label} (${stateLabel})`;
            }
            case DIRECTIVE_OPS.START_SMOKE_TEST: {
                const mode = directive.mode || "intake";
                return `Smoke Test: ${mode}`;
            }
            default: {
                return "Apply Action";
            }
        }
    }

    /**
     * Resolves a human-readable circuit label for a wire ID from active pinouts.
     *
     * @param {string} wireId
     * @returns {string}
     */
    getWireLabel(wireId) {
        const isTech = this.state.register === REGISTERS.TECH;
        const pinouts = this.getActivePinouts();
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
