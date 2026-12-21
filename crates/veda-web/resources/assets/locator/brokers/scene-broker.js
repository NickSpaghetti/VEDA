/**
 * @fileoverview Hardware-accelerated Three.js WebGL 3D Scene Broker for the
 * Engine and Wiring Locator. Consumes declarative `ArchetypeSceneSpec` and
 * precomputed visual overlays with zero diagnostic policy or foundation imports.
 */

import * as THREE from "/assets/vendor/three.module.min.js";
import {
    BOX_SHAPES,
    CUSTOM_EVENTS,
    DEFAULT_VISIBLE_LAYERS,
    DRAG_MODES,
    GROUNDS_LAYER_ID,
    LAYER_IDS,
    LAYER_LABELS,
    MARKER_KINDS,
    PROJECTIONS,
    REGISTERS,
    SCENE_ORIENTATION_LABELS,
    SMOKE_PARTICLE_KINDS,
    THEMES,
    WIRING_LAYER_ID,
} from "../models/locator-models.js";

/**
 * @typedef {import("../models/locator-models.js").ArchetypeSceneSpec} ArchetypeSceneSpec
 * @typedef {import("../models/locator-models.js").BoxSpec} BoxSpec
 * @typedef {import("../models/locator-models.js").TubeSpec} TubeSpec
 * @typedef {import("../models/locator-models.js").CameraState} CameraState
 * @typedef {import("../models/locator-models.js").SmokeEquipmentSpec} SmokeEquipmentSpec
 * @typedef {import("../models/locator-models.js").SmokeParticle} SmokeParticle
 * @typedef {import("../models/locator-models.js").ProjectionMode} ProjectionMode
 * @typedef {import("../models/locator-models.js").LanguageRegister} LanguageRegister
 * @typedef {import("../models/locator-models.js").ThemeMode} ThemeMode
 * @typedef {import("../models/locator-models.js").DragMode} DragMode
 * @typedef {import("../models/locator-models.js").HitRegion} HitRegion
 */

/**
 * @typedef {Object} SceneBrokerOptions
 * @property {CameraState} [initialCamera]
 * @property {ThemeMode} [initialTheme]
 * @property {(zoom: number) => number} [clampZoom]
 */

/**
 * @typedef {Object} BoxEntry
 * @property {THREE.Mesh} mesh
 * @property {THREE.MeshStandardMaterial} material
 * @property {THREE.LineSegments} edges
 * @property {THREE.LineBasicMaterial} edgeMaterial
 * @property {BoxSpec} spec
 * @property {number} layer
 */

/**
 * @typedef {Object} TubeEntry
 * @property {THREE.Mesh} mesh
 * @property {THREE.MeshStandardMaterial} material
 * @property {TubeSpec} spec
 * @property {number} layer
 */

/**
 * @typedef {Object} CalloutDomEntry
 * @property {HTMLDivElement} root
 * @property {HTMLSpanElement} badge
 * @property {HTMLSpanElement} stem
 */

const BASE_CAMERA_DISTANCE = 560;
const BASE_FRUSTUM_HALF = 200;
const MAX_SMOKE_INSTANCES = 512;

/**
 * Escapes HTML special characters for tooltip content.
 *
 * @param {string} text
 * @returns {string}
 */
function escapeHtml(text) {
    return String(text)
        .replace(/&/g, "&amp;")
        .replace(/</g, "&lt;")
        .replace(/>/g, "&gt;")
        .replace(/"/g, "&quot;");
}

/**
 * Generic 3D WebGL Scene Broker driven purely by `ArchetypeSceneSpec` and
 * precomputed visual inputs from the orchestration layer.
 * @class
 */
export class SceneBroker {
    /**
     * Creates a new `SceneBroker`.
     *
     * @param {HTMLCanvasElement} canvasEl
     * @param {HTMLElement | null} tooltipEl
     * @param {HTMLElement | null} viewCubeEl
     * @param {SceneBrokerOptions} [options={}]
     */
    constructor(canvasEl, tooltipEl, viewCubeEl, options = {}) {
        /** @type {HTMLCanvasElement} */
        this.canvas = canvasEl;
        /** @type {HTMLElement} */
        this.pane = /** @type {HTMLElement} */ (canvasEl.parentElement);
        /** @type {HTMLElement | null} */
        this.tooltip = tooltipEl;
        /** @type {HTMLElement | null} */
        this.viewCube = viewCubeEl;
        /** @type {(zoom: number) => number} */
        this.clampZoomFn = options.clampZoom || ((z) => z);

        /** @type {number} */
        this.width = 10;
        /** @type {number} */
        this.height = 10;
        /** @type {number} */
        this.dpr = Math.min(window.devicePixelRatio || 1, 2);

        const defaultCam = options.initialCamera || {
            yaw: 0.68,
            pitch: 0.44,
            zoom: 1.08,
            panX: 0,
            panY: 10,
        };
        /** @type {CameraState} */
        this.cam = { ...defaultCam };
        /** @type {CameraState} */
        this.targetCam = { ...defaultCam };
        /** @type {ProjectionMode} */
        this.projection = PROJECTIONS.PERSP;

        /** @type {number} */
        this.explode = 0;
        /** @type {number} */
        this.targetExplode = 0;
        /** @type {boolean} */
        this.xray = false;
        /** @type {boolean} */
        this.smokeActive = false;
        /** @type {Array<SmokeEquipmentSpec>} */
        this.smokeEquipment = [];
        /** @type {LanguageRegister} */
        this.register = REGISTERS.PLAIN;
        /** @type {ThemeMode} */
        this.theme = options.initialTheme === THEMES.LIGHT ? THEMES.LIGHT : THEMES.DARK;

        /** @type {Set<number>} */
        this.visibleLayers = new Set(DEFAULT_VISIBLE_LAYERS);
        /** @type {string} */
        this.selectedPartId = "";
        /** @type {string} */
        this.selectedWireId = "";
        /** @type {Map<string, string>} */
        this.wireColorOverrides = new Map();
        /** @type {Map<string, number>} */
        this.suspectRanks = new Map();
        /** @type {ArchetypeSceneSpec | null} */
        this.sceneSpec = null;

        /** @type {Map<number, { x: number, y: number }>} */
        this.activePointers = new Map();
        /** @type {boolean} */
        this.dragging = false;
        /** @type {DragMode} */
        this.dragMode = DRAG_MODES.ORBIT;
        /** @type {number} */
        this.lastX = 0;
        /** @type {number} */
        this.lastY = 0;
        /** @type {number} */
        this.dragDist = 0;
        /** @type {number | null} */
        this.lastPinchDist = null;
        /** @type {{ x: number, y: number } | null} */
        this.lastPinchMid = null;
        /** @type {HitRegion | null} */
        this.hoveredPart = null;

        /** @type {number} */
        this.lastFrameTime = performance.now();
        /** @type {((partId: string) => void) | null} */
        this.onPartSelect = null;
        /** @type {(() => void) | null} */
        this.onUserInteract = null;

        /** @type {boolean} */
        this.webglAvailable = false;
        /** @type {THREE.WebGLRenderer | null} */
        this.renderer = null;
        /** @type {THREE.Scene} */
        this.scene = new THREE.Scene();
        /** @type {THREE.PerspectiveCamera} */
        this.perspCamera = new THREE.PerspectiveCamera(38, 1, 1, 4000);
        /** @type {THREE.OrthographicCamera} */
        this.orthoCamera = new THREE.OrthographicCamera(
            -BASE_FRUSTUM_HALF,
            BASE_FRUSTUM_HALF,
            BASE_FRUSTUM_HALF,
            -BASE_FRUSTUM_HALF,
            1,
            4000,
        );
        /** @type {THREE.Group} */
        this.archetypeGroup = new THREE.Group();
        this.scene.add(this.archetypeGroup);

        /** @type {Array<BoxEntry>} */
        this.boxEntries = [];
        /** @type {Array<TubeEntry>} */
        this.tubeEntries = [];
        /** @type {Array<THREE.Object3D>} */
        this.pickableMeshes = [];

        /** @type {THREE.Raycaster} */
        this.raycaster = new THREE.Raycaster();
        /** @type {THREE.Vector2} */
        this.ndcPointer = new THREE.Vector2();
        /** @type {THREE.Vector3} */
        this.projVec = new THREE.Vector3();
        /** @type {THREE.Vector3} */
        this.camRightVec = new THREE.Vector3();
        /** @type {THREE.Vector3} */
        this.camUpVec = new THREE.Vector3();
        /** @type {THREE.Vector3} */
        this.camForwardVec = new THREE.Vector3();
        /** @type {THREE.Vector3} */
        this.camTargetVec = new THREE.Vector3();
        /** @type {THREE.Matrix4} */
        this.smokeDummyMatrix = new THREE.Matrix4();
        /** @type {THREE.Vector3} */
        this.smokePosVec = new THREE.Vector3();
        /** @type {THREE.Vector3} */
        this.smokeScaleVec = new THREE.Vector3();
        /** @type {THREE.Quaternion} */
        this.smokeQuat = new THREE.Quaternion();
        /** @type {THREE.Color} */
        this.smokeColor = new THREE.Color();

        /** @type {THREE.AmbientLight} */
        this.ambientLight = new THREE.AmbientLight(0xffffff, 0.72);
        /** @type {THREE.DirectionalLight} */
        this.keyLight = new THREE.DirectionalLight(0xffffff, 0.85);
        /** @type {THREE.DirectionalLight} */
        this.fillLight = new THREE.DirectionalLight(0xd8e2f0, 0.32);

        /** @type {THREE.LineBasicMaterial | null} */
        this.gridMaterial = null;
        /** @type {THREE.LineBasicMaterial | null} */
        this.axisMaterial = null;
        /** @type {THREE.LineBasicMaterial | null} */
        this.firewallMaterial = null;

        /** @type {THREE.InstancedMesh | null} */
        this.smokeMesh = null;

        /** @type {HTMLDivElement} */
        this.overlayLayer = document.createElement("div");
        /** @type {Array<{ el: HTMLSpanElement, pos: readonly [number, number, number] }>} */
        this.orientEls = [];
        /** @type {Array<CalloutDomEntry>} */
        this.calloutPool = [];

        this.initWebGL();
        this.initLightsAndReferenceGrid();
        this.initSmokeInstancedMesh();
        this.initOverlayLayer();
        this.applyThemeLighting();
        this.bindEvents();
        this.resize();
    }

    /**
     * Initializes the WebGL renderer with graceful fallback if WebGL is unavailable.
     *
     * @returns {void}
     */
    initWebGL() {
        try {
            const renderer = new THREE.WebGLRenderer({
                canvas: this.canvas,
                antialias: true,
                alpha: true,
                powerPreference: "high-performance",
            });
            renderer.setPixelRatio(this.dpr);
            renderer.setClearColor(0x000000, 0);
            this.renderer = renderer;
            this.webglAvailable = true;
        } catch {
            this.renderer = null;
            this.webglAvailable = false;
        }
    }

    /**
     * Sets up matte studio lighting, ground CAD grid, and firewall reference outline.
     *
     * @returns {void}
     */
    initLightsAndReferenceGrid() {
        this.keyLight.position.set(220, 340, 260);
        this.fillLight.position.set(-240, 120, -180);
        this.scene.add(this.ambientLight);
        this.scene.add(this.keyLight);
        this.scene.add(this.fillLight);

        const gridSize = 210;
        const step = 35;
        const gridY = -62;
        /** @type {Array<number>} */
        const gridPositions = [];
        /** @type {Array<number>} */
        const axisPositions = [];

        for (let i = -gridSize; i <= gridSize; i += step) {
            if (i === 0) {
                axisPositions.push(i, gridY, -gridSize, i, gridY, gridSize);
                axisPositions.push(-gridSize, gridY, i, gridSize, gridY, i);
            } else {
                gridPositions.push(i, gridY, -gridSize, i, gridY, gridSize);
                gridPositions.push(-gridSize, gridY, i, gridSize, gridY, i);
            }
        }

        const gridGeom = new THREE.BufferGeometry();
        gridGeom.setAttribute("position", new THREE.Float32BufferAttribute(gridPositions, 3));
        this.gridMaterial = new THREE.LineBasicMaterial({
            color: 0xffffff,
            transparent: true,
            opacity: 0.06,
        });
        this.scene.add(new THREE.LineSegments(gridGeom, this.gridMaterial));

        const axisGeom = new THREE.BufferGeometry();
        axisGeom.setAttribute("position", new THREE.Float32BufferAttribute(axisPositions, 3));
        this.axisMaterial = new THREE.LineBasicMaterial({
            color: 0x479ec2,
            transparent: true,
            opacity: 0.22,
        });
        this.scene.add(new THREE.LineSegments(axisGeom, this.axisMaterial));

        const fwPositions = [
            -125, -62, -135, 125, -62, -135, 125, -62, -135, 125, 48, -135, 125, 48, -135, -125, 48,
            -135, -125, 48, -135, -125, -62, -135,
        ];
        const fwGeom = new THREE.BufferGeometry();
        fwGeom.setAttribute("position", new THREE.Float32BufferAttribute(fwPositions, 3));
        this.firewallMaterial = new THREE.LineBasicMaterial({
            color: 0xffffff,
            transparent: true,
            opacity: 0.1,
        });
        this.scene.add(new THREE.LineSegments(fwGeom, this.firewallMaterial));
    }

    /**
     * Initializes a single `THREE.InstancedMesh` for 1-draw-call smoke particles.
     *
     * @returns {void}
     */
    initSmokeInstancedMesh() {
        const sphereGeom = new THREE.SphereGeometry(1, 8, 6);
        const smokeMat = new THREE.MeshBasicMaterial({
            color: 0xffffff,
            transparent: true,
            opacity: 0.62,
            depthWrite: false,
        });
        const mesh = new THREE.InstancedMesh(sphereGeom, smokeMat, MAX_SMOKE_INSTANCES);
        mesh.instanceMatrix.setUsage(THREE.DynamicDrawUsage);
        mesh.count = 0;
        mesh.visible = false;
        mesh.frustumCulled = false;
        this.scene.add(mesh);
        this.smokeMesh = mesh;
    }

    /**
     * Creates the lightweight 2D HTML overlay layer for razor-sharp labels and callouts.
     *
     * @returns {void}
     */
    initOverlayLayer() {
        this.overlayLayer.className = "loc-scene-overlay";
        this.pane.appendChild(this.overlayLayer);

        for (const item of SCENE_ORIENTATION_LABELS) {
            const span = document.createElement("span");
            span.className = "loc-orient-label mono";
            span.textContent = item.text;
            span.style.display = "none";
            this.overlayLayer.appendChild(span);
            this.orientEls.push({ el: span, pos: item.pos });
        }
    }

    /**
     * Synchronizes lighting and reference grid colors with the active light/dark theme.
     *
     * @returns {void}
     */
    applyThemeLighting() {
        const isLight = this.theme === THEMES.LIGHT;
        this.ambientLight.intensity = isLight ? 0.88 : 0.72;
        this.keyLight.intensity = isLight ? 0.74 : 0.85;
        this.fillLight.intensity = isLight ? 0.34 : 0.32;

        if (this.gridMaterial) {
            this.gridMaterial.color.setHex(isLight ? 0x16171a : 0xffffff);
            this.gridMaterial.opacity = isLight ? 0.08 : 0.05;
        }
        if (this.axisMaterial) {
            this.axisMaterial.color.setHex(isLight ? 0x0869cb : 0x479ec2);
            this.axisMaterial.opacity = isLight ? 0.2 : 0.24;
        }
        if (this.firewallMaterial) {
            this.firewallMaterial.color.setHex(isLight ? 0x16171a : 0xffffff);
            this.firewallMaterial.opacity = isLight ? 0.14 : 0.09;
        }
    }

    /**
     * Disposes existing archetype geometries and materials before loading a new scene spec.
     *
     * @returns {void}
     */
    clearArchetypeMeshes() {
        for (const entry of this.boxEntries) {
            this.archetypeGroup.remove(entry.mesh);
            entry.mesh.geometry.dispose();
            entry.material.dispose();
            entry.edges.geometry.dispose();
            entry.edgeMaterial.dispose();
        }
        for (const entry of this.tubeEntries) {
            this.archetypeGroup.remove(entry.mesh);
            entry.mesh.geometry.dispose();
            entry.material.dispose();
        }
        this.boxEntries = [];
        this.tubeEntries = [];
        this.pickableMeshes = [];
    }

    /**
     * Rebuilds Three.js box and tube meshes strictly from `this.sceneSpec`.
     *
     * @returns {void}
     */
    rebuildArchetypeMeshes() {
        this.clearArchetypeMeshes();
        if (!this.sceneSpec) {
            return;
        }

        if (Array.isArray(this.sceneSpec.boxes)) {
            for (const spec of this.sceneSpec.boxes) {
                const layer = spec.layer || LAYER_IDS.BLOCK;
                let geom;
                if (spec.shape === BOX_SHAPES.TORUS) {
                    const majorR = Math.max(4, Math.min(spec.w, spec.h) * 0.34);
                    const tubeR = Math.max(2.5, Math.min(spec.d, Math.min(spec.w, spec.h)) * 0.28);
                    geom = new THREE.TorusGeometry(majorR, tubeR, 14, 24);
                } else if (spec.shape === BOX_SHAPES.CYLINDER) {
                    const cylR = Math.max(2, Math.min(spec.w, spec.h) * 0.5);
                    geom = new THREE.CylinderGeometry(cylR, cylR, Math.max(2, spec.d), 18);
                    geom.rotateX(Math.PI * 0.5);
                } else {
                    geom = new THREE.BoxGeometry(spec.w, spec.h, spec.d);
                }
                const material = new THREE.MeshStandardMaterial({
                    color: new THREE.Color(spec.color || "#808080"),
                    roughness: 0.85,
                    metalness: 0.12,
                    transparent: true,
                    opacity: 0.98,
                });
                const mesh = new THREE.Mesh(geom, material);
                mesh.position.set(spec.cx, spec.cy, spec.cz);

                const edgeGeom = new THREE.EdgesGeometry(geom);
                const edgeMaterial = new THREE.LineBasicMaterial({
                    color: 0x16171a,
                    transparent: true,
                    opacity: 0.25,
                });
                const edges = new THREE.LineSegments(edgeGeom, edgeMaterial);
                mesh.add(edges);

                mesh.userData = {
                    partId: spec.id || "",
                    layer,
                    labelPlain: spec.label_plain || "",
                    labelTech: spec.label_technical || "",
                };

                this.archetypeGroup.add(mesh);
                this.boxEntries.push({ mesh, material, edges, edgeMaterial, spec, layer });
                if (spec.id) {
                    this.pickableMeshes.push(mesh);
                }
            }
        }

        if (Array.isArray(this.sceneSpec.tubes)) {
            for (const spec of this.sceneSpec.tubes) {
                if (!Array.isArray(spec.points) || spec.points.length < 2) {
                    continue;
                }
                const layer = spec.layer || LAYER_IDS.INTAKE;
                const curvePoints = spec.points.map((p) => new THREE.Vector3(p[0], p[1], p[2]));
                const curve = new THREE.CatmullRomCurve3(curvePoints);
                const tubularSegments = Math.min(64, Math.max(12, spec.points.length * 10));
                const radius = Math.max(1.0, (spec.radius || 3) * 0.5);
                const geom = new THREE.TubeGeometry(curve, tubularSegments, radius, 10, false);
                const material = new THREE.MeshStandardMaterial({
                    color: new THREE.Color(spec.color || "#808080"),
                    roughness: 0.82,
                    metalness: 0.14,
                    transparent: true,
                    opacity: 0.98,
                });
                const mesh = new THREE.Mesh(geom, material);
                mesh.userData = {
                    partId: spec.id || "",
                    layer,
                    labelPlain: spec.label_plain || "",
                    labelTech: spec.label_technical || "",
                };

                this.archetypeGroup.add(mesh);
                this.tubeEntries.push({ mesh, material, spec, layer });
                if (spec.id) {
                    this.pickableMeshes.push(mesh);
                }
            }
        }
    }

    /**
     * Loads a new data-driven `ArchetypeSceneSpec` and rebuilds 3D meshes.
     *
     * @param {ArchetypeSceneSpec | null} sceneSpec
     * @returns {void}
     */
    loadArchetype(sceneSpec) {
        this.setSceneSpec(sceneSpec);
    }

    /**
     * Loads a new data-driven `ArchetypeSceneSpec` and resets hover state.
     *
     * @param {ArchetypeSceneSpec | null} sceneSpec
     * @returns {void}
     */
    setSceneSpec(sceneSpec) {
        this.sceneSpec = sceneSpec;
        this.hoveredPart = null;
        this.hideTooltip();
        this.rebuildArchetypeMeshes();
    }

    /**
     * Sets the active UI theme (`dark` or `light`).
     *
     * @param {ThemeMode} theme
     * @returns {void}
     */
    setTheme(theme) {
        this.theme = theme === THEMES.LIGHT ? THEMES.LIGHT : THEMES.DARK;
        this.applyThemeLighting();
    }

    /**
     * Replaces the visible engine bay layer set.
     *
     * @param {Iterable<number>} layers
     * @returns {void}
     */
    setVisibleLayers(layers) {
        this.visibleLayers = new Set(layers);
    }

    /**
     * Sets the active 3D projection mode (`persp` or `ortho`).
     *
     * @param {ProjectionMode} projection
     * @returns {void}
     */
    setProjection(projection) {
        this.projection = projection === PROJECTIONS.ORTHO ? PROJECTIONS.ORTHO : PROJECTIONS.PERSP;
    }

    /**
     * Sets the target exploded-view factor (`0`..`1`).
     *
     * @param {number} value
     * @returns {void}
     */
    setTargetExplode(value) {
        this.targetExplode = Number.isFinite(value) ? value : 0;
    }

    /**
     * Enables or disables X-Ray transparency mode.
     *
     * @param {boolean} enabled
     * @returns {void}
     */
    setXray(enabled) {
        this.xray = Boolean(enabled);
    }

    /**
     * Updates smoke-test active state and optional smoke equipment callouts.
     *
     * @param {boolean} active
     * @param {Array<SmokeEquipmentSpec>} [equipment]
     * @returns {void}
     */
    setSmokeState(active, equipment) {
        this.smokeActive = Boolean(active);
        if (equipment !== undefined) {
            this.setSmokeEquipment(equipment);
        }
    }

    /**
     * Sets the selected component part ID.
     *
     * @param {string} partId
     * @returns {void}
     */
    setSelectedPart(partId) {
        this.selectedPartId = partId || "";
    }

    /**
     * Sets the selected wire net ID.
     *
     * @param {string} wireId
     * @returns {void}
     */
    setSelectedWire(wireId) {
        this.selectedWireId = wireId || "";
    }

    /**
     * Sets the active language register (`plain` or `tech`).
     *
     * @param {LanguageRegister} register
     * @returns {void}
     */
    setRegister(register) {
        this.register = register === REGISTERS.TECH ? REGISTERS.TECH : REGISTERS.PLAIN;
    }

    /**
     * Updates the suspect rank prefix map used when formatting part callouts.
     *
     * @param {Map<string, number>} rankMap
     * @returns {void}
     */
    setSuspectRanks(rankMap) {
        this.suspectRanks = rankMap;
    }

    /**
     * Updates precomputed 3D wire hex color overrides keyed by `wire_id`.
     *
     * @param {Map<string, string>} overrides
     * @returns {void}
     */
    setWireColorOverrides(overrides) {
        this.wireColorOverrides = overrides;
    }

    /**
     * Updates active smoke-test equipment callouts to render when smoke is active.
     *
     * @param {Array<SmokeEquipmentSpec>} equipment
     * @returns {void}
     */
    setSmokeEquipment(equipment) {
        this.smokeEquipment = Array.isArray(equipment) ? equipment : [];
    }

    /**
     * Sets the target camera pose for smooth interpolation.
     *
     * @param {CameraState} pose
     * @returns {void}
     */
    setTargetCamera(pose) {
        this.targetCam = { ...pose };
    }

    /**
     * Multiplies target camera zoom by `factor`, clamped via the configured bounds.
     *
     * @param {number} factor
     * @returns {void}
     */
    applyZoom(factor) {
        this.applyZoomFactor(factor);
    }

    /**
     * Multiplies target camera zoom by `factor`, clamped via the configured bounds.
     *
     * @param {number} factor
     * @returns {void}
     */
    applyZoomFactor(factor) {
        this.targetCam.zoom = this.clampZoomFn(this.targetCam.zoom * factor);
    }

    /**
     * Sets target camera zoom directly, clamped via the configured bounds.
     *
     * @param {number} zoom
     * @returns {void}
     */
    setTargetZoom(zoom) {
        this.targetCam.zoom = this.clampZoomFn(zoom);
    }

    /**
     * Returns the current target camera zoom multiplier.
     *
     * @returns {number}
     */
    getTargetZoom() {
        return this.targetCam.zoom;
    }

    /**
     * Returns the current interpolated camera zoom multiplier.
     *
     * @returns {number}
     */
    getCurrentZoom() {
        return this.cam.zoom;
    }

    /**
     * Schedules a deferred canvas resize after layout transitions settle.
     *
     * @returns {void}
     */
    scheduleResize() {
        setTimeout(() => this.resize(), 30);
    }

    /**
     * Binds mouse, trackpad, touch, and Safari gesture CAD navigation handlers.
     *
     * @returns {void}
     */
    bindEvents() {
        window.addEventListener("resize", () => this.resize());
        window.addEventListener(CUSTOM_EVENTS.LAYOUT_CHANGED, () => {
            this.scheduleResize();
        });

        this.pane.addEventListener("auxclick", (e) => {
            if (e.button === 1) {
                e.preventDefault();
            }
        });
        this.pane.addEventListener("contextmenu", (e) => e.preventDefault());

        this.canvas.addEventListener("pointerdown", (e) => {
            if (e.button === 1 || e.button === 2) {
                e.preventDefault();
            }
            this.canvas.setPointerCapture(e.pointerId);
            this.activePointers.set(e.pointerId, { x: e.clientX, y: e.clientY });

            if (this.activePointers.size === 2) {
                const pts = Array.from(this.activePointers.values());
                this.lastPinchDist = Math.hypot(pts[0].x - pts[1].x, pts[0].y - pts[1].y);
                this.lastPinchMid = {
                    x: (pts[0].x + pts[1].x) * 0.5,
                    y: (pts[0].y + pts[1].y) * 0.5,
                };
                this.dragging = false;
                this.dragDist = 999;
                return;
            }

            this.dragging = true;
            this.dragMode =
                e.button === 1 || e.button === 2 || e.shiftKey ? DRAG_MODES.PAN : DRAG_MODES.ORBIT;
            this.lastX = e.clientX;
            this.lastY = e.clientY;
            this.dragDist = 0;
        });

        this.canvas.addEventListener("pointermove", (e) => {
            const rect = this.canvas.getBoundingClientRect();
            const localX = e.clientX - rect.left;
            const localY = e.clientY - rect.top;

            if (this.activePointers.has(e.pointerId)) {
                this.activePointers.set(e.pointerId, { x: e.clientX, y: e.clientY });
            }

            if (this.activePointers.size === 2) {
                const pts = Array.from(this.activePointers.values());
                const dist = Math.hypot(pts[0].x - pts[1].x, pts[0].y - pts[1].y);
                const mid = {
                    x: (pts[0].x + pts[1].x) * 0.5,
                    y: (pts[0].y + pts[1].y) * 0.5,
                };
                if (this.lastPinchDist && dist > 0) {
                    this.applyZoomFactor(dist / this.lastPinchDist);
                }
                if (this.lastPinchMid) {
                    this.targetCam.panX += mid.x - this.lastPinchMid.x;
                    this.targetCam.panY += mid.y - this.lastPinchMid.y;
                }
                if (this.onUserInteract) {
                    this.onUserInteract();
                }
                this.lastPinchDist = dist;
                this.lastPinchMid = mid;
                this.hideTooltip();
                return;
            }

            if (this.dragging) {
                const dx = e.clientX - this.lastX;
                const dy = e.clientY - this.lastY;
                this.dragDist += Math.hypot(dx, dy);
                this.lastX = e.clientX;
                this.lastY = e.clientY;

                if (this.dragDist > 2 && this.onUserInteract) {
                    this.onUserInteract();
                }

                if (this.dragMode === DRAG_MODES.ORBIT) {
                    this.targetCam.yaw += dx * 0.0085;
                    this.targetCam.pitch = Math.max(
                        -1.15,
                        Math.min(1.32, this.targetCam.pitch + dy * 0.0075),
                    );
                } else {
                    this.targetCam.panX += dx;
                    this.targetCam.panY += dy;
                }
                this.hideTooltip();
                return;
            }

            if (localX >= 0 && localY >= 0 && localX <= rect.width && localY <= rect.height) {
                this.updateHover(localX, localY);
            } else {
                this.hideTooltip();
            }
        });

        /**
         * @param {PointerEvent} e
         */
        const endPointer = (e) => {
            const wasDragging = this.dragging;
            const dist = this.dragDist;
            const button = e.button;
            this.activePointers.delete(e.pointerId);
            if (this.activePointers.size < 2) {
                this.lastPinchDist = null;
                this.lastPinchMid = null;
            }
            if (this.activePointers.size === 0) {
                this.dragging = false;
            }
            if (wasDragging && button === 0 && dist < 5) {
                const rect = this.canvas.getBoundingClientRect();
                const lx = e.clientX - rect.left;
                const ly = e.clientY - rect.top;
                const hit = this.hitTest(lx, ly);
                if (hit && this.onPartSelect) {
                    this.onPartSelect(hit.id);
                }
            }
        };

        this.canvas.addEventListener("pointerup", endPointer);
        this.canvas.addEventListener("pointercancel", endPointer);

        this.pane.addEventListener(
            "wheel",
            (e) => {
                const targetEl = /** @type {HTMLElement | null} */ (e.target);
                if (targetEl?.closest(".loc-smoke-banner, .loc-viewcube-dock, .loc-agent-pill")) {
                    return;
                }
                e.preventDefault();
                if (this.onUserInteract) {
                    this.onUserInteract();
                }
                let dy = e.deltaY;
                let dx = e.deltaX;
                if (e.deltaMode === 1) {
                    dy *= 24;
                    dx *= 24;
                } else if (e.deltaMode === 2) {
                    dy *= 240;
                    dx *= 240;
                }

                if (e.ctrlKey) {
                    this.applyZoomFactor(Math.exp(-dy * 0.01));
                } else if (e.shiftKey) {
                    this.targetCam.panX -= dx || dy;
                    this.targetCam.panY -= dy;
                } else {
                    if (Math.abs(dy) > 0.01) {
                        this.applyZoomFactor(Math.exp(-dy * 0.0024));
                    }
                    if (Math.abs(dx) > Math.abs(dy) * 1.4) {
                        this.targetCam.panX -= dx * 0.7;
                    }
                }
            },
            { passive: false },
        );

        let gestureBaseZoom = this.targetCam.zoom;
        this.pane.addEventListener("gesturestart", (e) => {
            e.preventDefault();
            gestureBaseZoom = this.targetCam.zoom;
        });
        this.pane.addEventListener("gesturechange", (e) => {
            e.preventDefault();
            if (this.onUserInteract) {
                this.onUserInteract();
            }
            const scale = /** @type {{ scale?: number }} */ (/** @type {unknown} */ (e)).scale || 1;
            this.setTargetZoom(gestureBaseZoom * scale);
        });
    }

    /**
     * Resizes the WebGL renderer and frustum-matched cameras to fit the viewport pane.
     *
     * @returns {void}
     */
    resize() {
        const rect = this.pane.getBoundingClientRect();
        this.width = Math.max(10, rect.width);
        this.height = Math.max(10, rect.height);
        this.dpr = Math.min(window.devicePixelRatio || 1, 2);

        if (this.renderer) {
            this.renderer.setPixelRatio(this.dpr);
            this.renderer.setSize(this.width, this.height, false);
        }
        this.updateCameraFrustums();
    }

    /**
     * Computes frustum-matched perspective and orthographic projection parameters.
     *
     * @returns {{ halfH: number, halfW: number }}
     */
    updateCameraFrustums() {
        const aspect = this.width / this.height;
        const halfH = aspect >= 1 ? BASE_FRUSTUM_HALF : BASE_FRUSTUM_HALF / aspect;
        const halfW = halfH * aspect;

        const perspFov = 2 * Math.atan(halfH / BASE_CAMERA_DISTANCE) * (180 / Math.PI);
        this.perspCamera.fov = perspFov;
        this.perspCamera.aspect = aspect;
        this.perspCamera.zoom = this.cam.zoom;
        this.perspCamera.updateProjectionMatrix();

        this.orthoCamera.left = -halfW;
        this.orthoCamera.right = halfW;
        this.orthoCamera.top = halfH;
        this.orthoCamera.bottom = -halfH;
        this.orthoCamera.zoom = this.cam.zoom;
        this.orthoCamera.updateProjectionMatrix();

        return { halfH, halfW };
    }

    /**
     * Returns the currently active Three.js camera (`PerspectiveCamera` or `OrthographicCamera`).
     *
     * @returns {THREE.Camera}
     */
    getActiveCamera() {
        return this.projection === PROJECTIONS.ORTHO ? this.orthoCamera : this.perspCamera;
    }

    /**
     * Synchronizes both cameras' orbital pose and screen-space pan with `this.cam`.
     *
     * @returns {void}
     */
    syncCameraTransform() {
        const { halfH } = this.updateCameraFrustums();
        const cy = Math.cos(this.cam.yaw);
        const sy = Math.sin(this.cam.yaw);
        const cp = Math.cos(this.cam.pitch);
        const sp = Math.sin(this.cam.pitch);

        // Direction from origin toward the orbital camera
        const dirX = sy * cp;
        const dirY = sp;
        const dirZ = cy * cp;

        this.camForwardVec.set(-dirX, -dirY, -dirZ).normalize();
        this.camRightVec.set(cy, 0, -sy).normalize();
        this.camUpVec.crossVectors(this.camRightVec, this.camForwardVec).normalize();

        const worldUnitsPerPixel = (2 * halfH) / (this.height * Math.max(0.05, this.cam.zoom));
        this.camTargetVec
            .set(0, 0, 0)
            .addScaledVector(this.camRightVec, -this.cam.panX * worldUnitsPerPixel)
            .addScaledVector(this.camUpVec, this.cam.panY * worldUnitsPerPixel);

        const posX = this.camTargetVec.x + dirX * BASE_CAMERA_DISTANCE;
        const posY = this.camTargetVec.y + dirY * BASE_CAMERA_DISTANCE;
        const posZ = this.camTargetVec.z + dirZ * BASE_CAMERA_DISTANCE;

        this.perspCamera.position.set(posX, posY, posZ);
        this.perspCamera.up.copy(this.camUpVec);
        this.perspCamera.lookAt(this.camTargetVec);
        this.perspCamera.updateMatrixWorld();

        this.orthoCamera.position.set(posX, posY, posZ);
        this.orthoCamera.up.copy(this.camUpVec);
        this.orthoCamera.lookAt(this.camTargetVec);
        this.orthoCamera.updateMatrixWorld();
    }

    /**
     * Hides the hover tooltip element.
     *
     * @returns {void}
     */
    hideTooltip() {
        if (this.tooltip) {
            this.tooltip.style.display = "none";
        }
    }

    /**
     * Computes exploded-view translation offset for a numeric layer.
     *
     * @param {number} layer
     * @returns {[number, number, number]}
     */
    layerOffset(layer) {
        const e = this.explode;
        if (e < 0.001) {
            return [0, 0, 0];
        }
        /** @type {Record<number, [number, number, number]>} */
        const map = {
            [LAYER_IDS.BLOCK]: [0, 0, 0],
            [LAYER_IDS.INTAKE]: [-68 * e, 24 * e, 8 * e],
            [LAYER_IDS.FUEL]: [-34 * e, 48 * e, 0],
            [LAYER_IDS.IGNITION]: [14 * e, 54 * e, -38 * e],
            [LAYER_IDS.EXHAUST]: [74 * e, -6 * e, -12 * e],
            [LAYER_IDS.WIRING]: [22 * e, 62 * e, -46 * e],
            [LAYER_IDS.GROUNDS]: [-44 * e, -34 * e, -36 * e],
        };
        return map[layer] || [0, 0, 0];
    }

    /**
     * Checks whether a layer should be rendered given visibility toggles and explode state.
     * Wiring and Grounds remain hidden unless explicitly visible or revealed via explode.
     *
     * @param {number} layer
     * @returns {boolean}
     */
    isLayerRendered(layer) {
        if (layer === WIRING_LAYER_ID) {
            return this.visibleLayers.has(WIRING_LAYER_ID) || this.explode > 0.1;
        }
        if (layer === GROUNDS_LAYER_ID) {
            return this.visibleLayers.has(GROUNDS_LAYER_ID);
        }
        return this.visibleLayers.has(layer);
    }

    /**
     * Formats a component label with optional suspect rank prefix.
     *
     * @param {string | undefined} id
     * @param {string | undefined} plainLabel
     * @param {string | undefined} techLabel
     * @returns {string}
     */
    formatLabel(id, plainLabel, techLabel) {
        const isTech = this.register === REGISTERS.TECH;
        const base = (isTech ? techLabel || plainLabel : plainLabel || techLabel) || id || "";
        if (id && this.suspectRanks.has(id)) {
            return `#${this.suspectRanks.get(id)} ${base}`;
        }
        return base;
    }

    /**
     * Synchronizes mesh visibility, exploded offsets, X-Ray opacity, and selection/wire colors.
     *
     * @returns {void}
     */
    syncSceneMeshes() {
        const isLight = this.theme === THEMES.LIGHT;
        const accentHex = isLight ? 0x0869cb : 0x0a84ff;
        const hoverHex = isLight ? 0x16171a : 0xf2f3f5;
        const baseEdgeHex = isLight ? 0x16171a : 0x0c0d10;
        const wiringVisible = this.visibleLayers.has(WIRING_LAYER_ID) || this.explode > 0.1;

        for (const entry of this.boxEntries) {
            const visible = this.isLayerRendered(entry.layer);
            entry.mesh.visible = visible;
            if (!visible) {
                continue;
            }

            const [ox, oy, oz] = this.layerOffset(entry.layer);
            entry.mesh.position.set(entry.spec.cx + ox, entry.spec.cy + oy, entry.spec.cz + oz);

            const isSelected = Boolean(entry.spec.id && entry.spec.id === this.selectedPartId);
            const isHovered = Boolean(
                entry.spec.id && this.hoveredPart && entry.spec.id === this.hoveredPart.id,
            );
            const isSmokeTract =
                entry.layer === LAYER_IDS.INTAKE || entry.layer === LAYER_IDS.EXHAUST;
            const isXray = this.xray || (this.smokeActive && isSmokeTract);

            entry.material.opacity = isXray ? 0.22 : 0.98;
            entry.material.depthWrite = !isXray;

            if (isSelected) {
                entry.edgeMaterial.color.setHex(accentHex);
                entry.edgeMaterial.opacity = 1.0;
            } else if (isHovered) {
                entry.edgeMaterial.color.setHex(hoverHex);
                entry.edgeMaterial.opacity = 0.85;
            } else {
                entry.edgeMaterial.color.setHex(baseEdgeHex);
                entry.edgeMaterial.opacity = isXray ? 0.22 : 0.38;
            }
        }

        for (const entry of this.tubeEntries) {
            const hideForWiring = Boolean(entry.spec.reveal_with_wiring) && !wiringVisible;
            const visible = !hideForWiring && this.isLayerRendered(entry.layer);
            entry.mesh.visible = visible;
            if (!visible) {
                continue;
            }

            const [ox, oy, oz] = this.layerOffset(entry.layer);
            entry.mesh.position.set(ox, oy, oz);

            const isSelected = Boolean(
                (entry.spec.id && entry.spec.id === this.selectedPartId) ||
                    (entry.spec.wire_id && entry.spec.wire_id === this.selectedWireId),
            );
            const isSmokeTract =
                entry.layer === LAYER_IDS.INTAKE || entry.layer === LAYER_IDS.EXHAUST;
            const isXray =
                this.xray || (this.smokeActive && isSmokeTract && !entry.spec.solid_in_smoke);

            if (isSelected) {
                entry.material.color.setHex(accentHex);
            } else {
                const overrideColor = entry.spec.wire_id
                    ? this.wireColorOverrides.get(entry.spec.wire_id)
                    : undefined;
                entry.material.color.set(overrideColor || entry.spec.color || "#808080");
            }
            entry.material.opacity = isXray ? 0.26 : 0.98;
            entry.material.depthWrite = !isXray;
        }
    }

    /**
     * Updates the single `THREE.InstancedMesh` buffer for all active smoke particles.
     *
     * @param {ReadonlyArray<SmokeParticle>} particles
     * @returns {void}
     */
    syncSmokeParticles(particles) {
        if (!this.smokeMesh) {
            return;
        }
        const count = Math.min(particles.length, MAX_SMOKE_INSTANCES);
        if (count === 0) {
            this.smokeMesh.count = 0;
            this.smokeMesh.visible = false;
            return;
        }

        const isLight = this.theme === THEMES.LIGHT;
        const tractHex = isLight ? 0x0869cb : 0x5ac8fa;
        const leakHex = isLight ? 0x5a6676 : 0xe8eef5;

        for (let i = 0; i < count; i++) {
            const p = particles[i];
            const isTract = p.kind === SMOKE_PARTICLE_KINDS.TRACT;
            const lifeNorm = isTract
                ? Math.min(1, Math.max(0, p.t || 0))
                : Math.min(1, Math.max(0, p.life / Math.max(0.01, p.maxLife)));
            const envelope = Math.sin(lifeNorm * Math.PI);
            const scale = Math.max(
                0.6,
                p.size * (isTract ? 0.72 : 0.85) * (0.35 + 0.65 * envelope),
            );

            this.smokePosVec.set(p.x, p.y, p.z);
            this.smokeScaleVec.set(scale, scale, scale);
            this.smokeDummyMatrix.compose(this.smokePosVec, this.smokeQuat, this.smokeScaleVec);
            this.smokeMesh.setMatrixAt(i, this.smokeDummyMatrix);

            this.smokeColor.setHex(isTract ? tractHex : leakHex);
            this.smokeMesh.setColorAt(i, this.smokeColor);
        }

        this.smokeMesh.count = count;
        this.smokeMesh.visible = true;
        this.smokeMesh.instanceMatrix.needsUpdate = true;
        if (this.smokeMesh.instanceColor) {
            this.smokeMesh.instanceColor.needsUpdate = true;
        }
    }

    /**
     * Projects a 3D world point to 2D CSS pixel coordinates inside the viewport pane.
     *
     * @param {number} x
     * @param {number} y
     * @param {number} z
     * @param {THREE.Camera} camera
     * @returns {{ x: number, y: number, visible: boolean }}
     */
    projectToScreen(x, y, z, camera) {
        this.projVec.set(x, y, z).project(camera);
        const visible = this.projVec.z >= -1 && this.projVec.z <= 1;
        return {
            x: (this.projVec.x * 0.5 + 0.5) * this.width,
            y: (-this.projVec.y * 0.5 + 0.5) * this.height,
            visible,
        };
    }

    /**
     * Returns or creates a pooled DOM callout element at `index`.
     *
     * @param {number} index
     * @returns {CalloutDomEntry}
     */
    getCalloutEntry(index) {
        if (index < this.calloutPool.length) {
            return this.calloutPool[index];
        }
        const root = document.createElement("div");
        root.className = "loc-callout";
        const badge = document.createElement("span");
        badge.className = "loc-callout-badge mono";
        const stem = document.createElement("span");
        stem.className = "loc-callout-stem";
        root.appendChild(badge);
        root.appendChild(stem);
        this.overlayLayer.appendChild(root);
        const entry = { root, badge, stem };
        this.calloutPool.push(entry);
        return entry;
    }

    /**
     * Updates the 2D HTML overlay with ground orientation labels and part/smoke callouts.
     *
     * @param {THREE.Camera} camera
     * @returns {void}
     */
    syncOverlayLabels(camera) {
        for (const item of this.orientEls) {
            const pt = this.projectToScreen(item.pos[0], item.pos[1], item.pos[2], camera);
            if (!pt.visible) {
                item.el.style.display = "none";
                continue;
            }
            item.el.style.display = "block";
            item.el.style.transform = `translate3d(${pt.x.toFixed(1)}px, ${pt.y.toFixed(1)}px, 0) translate(-50%, -50%)`;
        }

        const isTech = this.register === REGISTERS.TECH;
        let usedCount = 0;

        if (this.sceneSpec && Array.isArray(this.sceneSpec.markers)) {
            for (const m of this.sceneSpec.markers) {
                const layer = m?.layer || LAYER_IDS.BLOCK;
                if (!m || !Array.isArray(m.pos) || !this.isLayerRendered(layer)) {
                    continue;
                }
                const [ox, oy, oz] = this.layerOffset(layer);
                const pt = this.projectToScreen(
                    m.pos[0] + ox,
                    m.pos[1] + oy,
                    m.pos[2] + oz,
                    camera,
                );
                if (!pt.visible) {
                    continue;
                }
                const entry = this.getCalloutEntry(usedCount);
                usedCount += 1;

                const tag = this.suspectRanks.has(m.id)
                    ? `#${this.suspectRanks.get(m.id)}`
                    : m.tag || "";
                const name = isTech
                    ? m.label_technical || m.label_plain
                    : m.label_plain || m.label_technical;
                entry.badge.textContent = tag ? `${tag} ${name || m.id}` : name || m.id;
                entry.root.className =
                    m.id === this.selectedPartId ? "loc-callout is-selected" : "loc-callout";
                entry.root.style.display = "flex";
                entry.root.style.transform = `translate3d(${pt.x.toFixed(1)}px, ${pt.y.toFixed(1)}px, 0)`;
            }
        }

        if (this.smokeActive) {
            for (const eq of this.smokeEquipment) {
                if (!eq || !Array.isArray(eq.pos)) {
                    continue;
                }
                const [ox, oy, oz] = this.layerOffset(eq.layer || LAYER_IDS.INTAKE);
                const pt = this.projectToScreen(
                    eq.pos[0] + ox,
                    eq.pos[1] + oy,
                    eq.pos[2] + oz,
                    camera,
                );
                if (!pt.visible) {
                    continue;
                }
                const entry = this.getCalloutEntry(usedCount);
                usedCount += 1;

                const name = isTech
                    ? eq.label_technical || eq.label_plain
                    : eq.label_plain || eq.label_technical;
                entry.badge.textContent = eq.tag ? `${eq.tag} ${name || eq.id}` : name || eq.id;
                const kindClass =
                    eq.kind === MARKER_KINDS.PLUG ? "loc-callout is-plug" : "loc-callout is-cone";
                entry.root.className = kindClass;
                entry.root.style.display = "flex";
                entry.root.style.transform = `translate3d(${pt.x.toFixed(1)}px, ${pt.y.toFixed(1)}px, 0)`;
            }
        }

        for (let i = usedCount; i < this.calloutPool.length; i++) {
            this.calloutPool[i].root.style.display = "none";
        }
    }

    /**
     * Synchronizes the CSS 3D Tinkercad-style ViewCube rotation with the camera.
     *
     * @returns {void}
     */
    updateViewCube() {
        if (!this.viewCube) {
            return;
        }
        const pitchDeg = -(this.cam.pitch * 180) / Math.PI;
        const yawDeg = -(this.cam.yaw * 180) / Math.PI;
        const transform = `rotateX(${pitchDeg.toFixed(1)}deg) rotateY(${yawDeg.toFixed(1)}deg)`;
        this.viewCube.style.transform = transform;
    }

    /**
     * Performs Three.js raycasting to find the closest visible component under `(x, y)`.
     *
     * @param {number} x
     * @param {number} y
     * @returns {HitRegion | null}
     */
    hitTest(x, y) {
        if (!this.webglAvailable || this.width <= 0 || this.height <= 0) {
            return null;
        }
        const visibleTargets = this.pickableMeshes.filter((mesh) => mesh.visible);
        if (visibleTargets.length === 0) {
            return null;
        }

        this.ndcPointer.set((x / this.width) * 2 - 1, -(y / this.height) * 2 + 1);
        this.raycaster.setFromCamera(this.ndcPointer, this.getActiveCamera());
        const hits = this.raycaster.intersectObjects(visibleTargets, false);
        if (hits.length === 0) {
            return null;
        }

        const hitMesh = hits[0].object;
        const data =
            /** @type {{ partId?: string, layer?: number, labelPlain?: string, labelTech?: string }} */ (
                hitMesh.userData || {}
            );
        if (!data.partId) {
            return null;
        }

        const layerNum = data.layer || LAYER_IDS.BLOCK;
        const layerTitle = LAYER_LABELS[layerNum] ? `Layer: ${LAYER_LABELS[layerNum]}` : "";
        return {
            id: data.partId,
            label: this.formatLabel(data.partId, data.labelPlain, data.labelTech),
            layerName: layerTitle,
            x,
            y,
            r: 0,
        };
    }

    /**
     * Updates hover highlight and tooltip positioning.
     *
     * @param {number} x
     * @param {number} y
     * @returns {void}
     */
    updateHover(x, y) {
        const hit = this.hitTest(x, y);
        this.hoveredPart = hit;
        if (hit && this.tooltip) {
            this.canvas.style.cursor = "pointer";
            const labelHtml = `<strong>${escapeHtml(hit.label)}</strong>`;
            const subHtml = `<span class="loc-tt-sub">${escapeHtml(hit.layerName)}</span>`;
            this.tooltip.innerHTML = `${labelHtml}${subHtml}`;
            this.tooltip.style.left = `${x + 14}px`;
            this.tooltip.style.top = `${y - 12}px`;
            this.tooltip.style.display = "block";
        } else {
            this.canvas.style.cursor = this.dragging ? "grabbing" : "grab";
            this.hideTooltip();
        }
    }

    /**
     * Advances the frame clock, interpolates camera and explode state,
     * updates the ViewCube, and returns clamped frame delta seconds.
     *
     * @param {number} now
     * @returns {number}
     */
    advanceFrame(now) {
        const dt = Math.min(0.05, Math.max(0, (now - this.lastFrameTime) / 1000));
        this.lastFrameTime = now;

        const lerp = 0.14;
        this.cam.yaw += (this.targetCam.yaw - this.cam.yaw) * lerp;
        this.cam.pitch += (this.targetCam.pitch - this.cam.pitch) * lerp;
        this.cam.zoom += (this.targetCam.zoom - this.cam.zoom) * lerp;
        this.cam.panX += (this.targetCam.panX - this.cam.panX) * lerp;
        this.cam.panY += (this.targetCam.panY - this.cam.panY) * lerp;
        this.explode += (this.targetExplode - this.explode) * 0.12;

        this.updateViewCube();
        return dt;
    }

    /**
     * Renders one matte WebGL 3D frame including instanced smoke particles and 2D overlays.
     *
     * @param {ReadonlyArray<SmokeParticle>} particles
     * @returns {void}
     */
    renderFrame(particles) {
        this.syncCameraTransform();
        this.syncSceneMeshes();
        this.syncSmokeParticles(particles);

        const activeCamera = this.getActiveCamera();
        if (this.renderer && this.webglAvailable) {
            this.renderer.render(this.scene, activeCamera);
        }
        this.syncOverlayLabels(activeCamera);
    }
}
