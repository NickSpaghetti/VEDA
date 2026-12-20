/**
 * @fileoverview Generic, 100% data-driven 3D Canvas renderer broker for the
 * Engine and Wiring Locator. Consumes `ArchetypeSceneSpec` and precomputed
 * visual overlays with zero diagnostic policy or foundation-service imports.
 */

import {
    CUSTOM_EVENTS,
    DEFAULT_VISIBLE_LAYERS,
    DRAG_MODES,
    GROUNDS_LAYER_ID,
    LAYER_IDS,
    LAYER_LABELS,
    MARKER_KINDS,
    PROJECTIONS,
    REGISTERS,
    SCENE_PRIMITIVE_TYPES,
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
 * @typedef {import("../models/locator-models.js").SceneMarker} SceneMarker
 */

/**
 * @typedef {Object} SceneBrokerOptions
 * @property {CameraState} [initialCamera]
 * @property {ThemeMode} [initialTheme]
 * @property {(zoom: number) => number} [clampZoom]
 */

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
 * Generic 3D Canvas Scene Broker driven purely by `ArchetypeSceneSpec` and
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
        /** @type {CanvasRenderingContext2D} */
        this.ctx = /** @type {CanvasRenderingContext2D} */ (canvasEl.getContext("2d"));
        /** @type {HTMLElement | null} */
        this.tooltip = tooltipEl;
        /** @type {HTMLElement | null} */
        this.viewCube = viewCubeEl;
        /** @type {(zoom: number) => number} */
        this.clampZoomFn = options.clampZoom || ((z) => z);

        /** @type {number} */
        this.width = 0;
        /** @type {number} */
        this.height = 0;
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
        /** @type {Array<HitRegion>} */
        this.hitRegions = [];

        /** @type {number} */
        this.lastFrameTime = performance.now();
        /** @type {((partId: string) => void) | null} */
        this.onPartSelect = null;

        this.bindEvents();
        this.resize();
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
                if (targetEl?.closest(".loc-smoke-banner, .loc-viewcube-dock")) {
                    return;
                }
                e.preventDefault();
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
            const scale = /** @type {{ scale?: number }} */ (/** @type {unknown} */ (e)).scale || 1;
            this.setTargetZoom(gestureBaseZoom * scale);
        });
    }

    /**
     * Resizes the canvas backing buffer to match its container and device pixel ratio.
     *
     * @returns {void}
     */
    resize() {
        const rect = this.pane.getBoundingClientRect();
        this.width = Math.max(10, rect.width);
        this.height = Math.max(10, rect.height);
        this.canvas.width = Math.floor(this.width * this.dpr);
        this.canvas.height = Math.floor(this.height * this.dpr);
        this.ctx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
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
     * Projects a 3D world point into 2D screen coordinates.
     *
     * @param {number} x
     * @param {number} y
     * @param {number} z
     * @returns {{ x: number, y: number, z: number, scale: number }}
     */
    project(x, y, z) {
        const cy = Math.cos(this.cam.yaw);
        const sy = Math.sin(this.cam.yaw);
        const cp = Math.cos(this.cam.pitch);
        const sp = Math.sin(this.cam.pitch);

        const rx = x * cy - z * sy;
        const rz = x * sy + z * cy;
        const ry = y * cp - rz * sp;
        const tz = y * sp + rz * cp;

        const baseScale = (Math.min(this.width, this.height) / 440) * this.cam.zoom;
        let scale = baseScale;
        if (this.projection === PROJECTIONS.PERSP) {
            const fov = 760;
            scale = (fov / (fov - tz + 260)) * baseScale * 1.25;
        }

        return {
            x: this.width * 0.5 + this.cam.panX + rx * scale,
            y: this.height * 0.5 + this.cam.panY - ry * scale,
            z: tz,
            scale,
        };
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
     * Shades a 6-digit hex color by a flat matte luminance multiplier.
     *
     * @param {string} hex
     * @param {number} factor
     * @returns {string}
     */
    shadeHex(hex, factor) {
        const h = String(hex || "#808080").replace("#", "");
        if (h.length !== 6) {
            return hex;
        }
        const r = Math.min(
            255,
            Math.max(0, Math.round(Number.parseInt(h.slice(0, 2), 16) * factor)),
        );
        const g = Math.min(
            255,
            Math.max(0, Math.round(Number.parseInt(h.slice(2, 4), 16) * factor)),
        );
        const b = Math.min(
            255,
            Math.max(0, Math.round(Number.parseInt(h.slice(4, 6), 16) * factor)),
        );
        return `rgb(${r},${g},${b})`;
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
     * Adds a projected box primitive from a `BoxSpec` to the painter's list.
     *
     * @param {Array<Object>} faces
     * @param {BoxSpec} spec
     * @returns {void}
     */
    addBox(faces, spec) {
        const layer = spec.layer || LAYER_IDS.BLOCK;
        if (!this.isLayerRendered(layer)) {
            return;
        }

        const [ox, oy, oz] = this.layerOffset(layer);
        const x0 = spec.cx + ox - spec.w / 2;
        const x1 = spec.cx + ox + spec.w / 2;
        const y0 = spec.cy + oy - spec.h / 2;
        const y1 = spec.cy + oy + spec.h / 2;
        const z0 = spec.cz + oz - spec.d / 2;
        const z1 = spec.cz + oz + spec.d / 2;

        const verts = [
            [x0, y0, z0],
            [x1, y0, z0],
            [x1, y1, z0],
            [x0, y1, z0],
            [x0, y0, z1],
            [x1, y0, z1],
            [x1, y1, z1],
            [x0, y1, z1],
        ].map((v) => this.project(v[0], v[1], v[2]));

        const quads = [
            { idx: [4, 5, 6, 7], shade: 1.06 },
            { idx: [1, 0, 3, 2], shade: 0.78 },
            { idx: [3, 2, 6, 7], shade: 1.16 },
            { idx: [0, 1, 5, 4], shade: 0.64 },
            { idx: [5, 1, 2, 6], shade: 0.92 },
            { idx: [0, 4, 7, 3], shade: 0.84 },
        ];

        const isLight = this.theme === THEMES.LIGHT;
        const isSelected = Boolean(spec.id && spec.id === this.selectedPartId);
        const isHovered = Boolean(spec.id && this.hoveredPart && spec.id === this.hoveredPart.id);
        const isSmokeTractLayer = layer === LAYER_IDS.INTAKE || layer === LAYER_IDS.EXHAUST;
        const isXray = this.xray || (this.smokeActive && isSmokeTractLayer);
        const accentCol = isLight ? "#0869cb" : "#0a84ff";
        const baseEdge = isLight ? "rgba(22,23,26,0.16)" : "rgba(255,255,255,0.12)";

        for (const q of quads) {
            const pts = q.idx.map((i) => verts[i]);
            const avgZ = (pts[0].z + pts[1].z + pts[2].z + pts[3].z) * 0.25;
            let strokeColor = baseEdge;
            if (isSelected) {
                strokeColor = accentCol;
            } else if (isHovered) {
                strokeColor = isLight ? "#16171a" : "#f2f3f5";
            }
            faces.push({
                type: SCENE_PRIMITIVE_TYPES.POLY,
                pts,
                z: avgZ,
                color: spec.color,
                shade: q.shade,
                stroke: strokeColor,
                lineWidth: isSelected ? 2 : 0.8,
                alpha: isXray ? 0.22 : 0.96,
            });
        }

        if (spec.id) {
            const center = this.project(spec.cx + ox, spec.cy + oy, spec.cz + oz);
            const layerTitle = LAYER_LABELS[layer] ? `Layer: ${LAYER_LABELS[layer]}` : "";
            this.hitRegions.push({
                id: spec.id,
                label: this.formatLabel(spec.id, spec.label_plain, spec.label_technical),
                layerName: layerTitle,
                x: center.x,
                y: center.y,
                r: Math.max(
                    18,
                    Math.min(54, Math.max(spec.w, spec.h, spec.d) * center.scale * 0.55),
                ),
            });
        }
    }

    /**
     * Adds a projected tube primitive from a `TubeSpec` to the painter's list.
     *
     * @param {Array<Object>} faces
     * @param {TubeSpec} spec
     * @returns {void}
     */
    addTube(faces, spec) {
        const layer = spec.layer || LAYER_IDS.INTAKE;
        const wiringVisible = this.visibleLayers.has(WIRING_LAYER_ID) || this.explode > 0.1;
        if (spec.reveal_with_wiring && !wiringVisible) {
            return;
        }
        if (!this.isLayerRendered(layer)) {
            return;
        }
        if (!Array.isArray(spec.points) || spec.points.length < 2) {
            return;
        }

        const [ox, oy, oz] = this.layerOffset(layer);
        const isSelected = Boolean(
            (spec.id && spec.id === this.selectedPartId) ||
                (spec.wire_id && spec.wire_id === this.selectedWireId),
        );
        const isSmokeTractLayer = layer === LAYER_IDS.INTAKE || layer === LAYER_IDS.EXHAUST;
        const isXray = this.xray || (this.smokeActive && isSmokeTractLayer && !spec.solid_in_smoke);
        const color = (spec.wire_id && this.wireColorOverrides.get(spec.wire_id)) || spec.color;
        const zBias = layer === WIRING_LAYER_ID ? 10 : 0;

        const projected = spec.points.map((p) => this.project(p[0] + ox, p[1] + oy, p[2] + oz));
        for (let i = 0; i < projected.length - 1; i++) {
            const a = projected[i];
            const b = projected[i + 1];
            faces.push({
                type: SCENE_PRIMITIVE_TYPES.TUBE,
                a,
                b,
                z: (a.z + b.z) * 0.5 + zBias,
                width: Math.max(2.2, spec.radius * ((a.scale + b.scale) * 0.5)),
                color,
                selected: isSelected,
                xray: isXray,
            });
        }

        if (spec.id) {
            const mid = projected[Math.floor(projected.length / 2)];
            const layerTitle = LAYER_LABELS[layer] ? `Layer: ${LAYER_LABELS[layer]}` : "";
            this.hitRegions.push({
                id: spec.id,
                label: this.formatLabel(spec.id, spec.label_plain, spec.label_technical),
                layerName: layerTitle,
                x: mid.x,
                y: mid.y,
                r: Math.max(18, Math.min(46, spec.radius * mid.scale * 1.4)),
            });
        }
    }

    /**
     * Builds the entire 3D scene strictly from `this.sceneSpec`.
     *
     * @param {Array<Object>} faces
     * @param {Array<SceneMarker>} markers
     * @returns {void}
     */
    buildScene(faces, markers) {
        this.hitRegions = [];
        const isLight = this.theme === THEMES.LIGHT;
        const isTech = this.register === REGISTERS.TECH;

        const gridColor = isLight ? "rgba(22,23,26,0.06)" : "rgba(255,255,255,0.045)";
        const axisColor = isLight ? "rgba(8,105,203,0.18)" : "rgba(71,158,194,0.22)";
        const fwColor = isLight ? "rgba(22,23,26,0.12)" : "rgba(255,255,255,0.08)";

        // Generic Ground CAD Reference Grid
        const gridSize = 210;
        const step = 35;
        for (let i = -gridSize; i <= gridSize; i += step) {
            const p1 = this.project(i, -62, -gridSize);
            const p2 = this.project(i, -62, gridSize);
            faces.push({
                type: SCENE_PRIMITIVE_TYPES.LINE,
                a: p1,
                b: p2,
                z: -900,
                color: i === 0 ? axisColor : gridColor,
                width: 1,
            });

            const q1 = this.project(-gridSize, -62, i);
            const q2 = this.project(gridSize, -62, i);
            faces.push({
                type: SCENE_PRIMITIVE_TYPES.LINE,
                a: q1,
                b: q2,
                z: -900,
                color: i === 0 ? axisColor : gridColor,
                width: 1,
            });
        }

        // Generic Firewall Reference Outline
        const fw = [
            [-125, -62, -135],
            [125, -62, -135],
            [125, 48, -135],
            [-125, 48, -135],
        ].map((p) => this.project(p[0], p[1], p[2]));
        for (let i = 0; i < 4; i++) {
            faces.push({
                type: SCENE_PRIMITIVE_TYPES.LINE,
                a: fw[i],
                b: fw[(i + 1) % 4],
                z: -850,
                color: fwColor,
                width: 1,
            });
        }

        if (!this.sceneSpec) {
            return;
        }

        if (Array.isArray(this.sceneSpec.boxes)) {
            for (const box of this.sceneSpec.boxes) {
                this.addBox(faces, box);
            }
        }

        if (Array.isArray(this.sceneSpec.tubes)) {
            for (const tube of this.sceneSpec.tubes) {
                this.addTube(faces, tube);
            }
        }

        if (Array.isArray(this.sceneSpec.markers)) {
            for (const m of this.sceneSpec.markers) {
                const layer = m?.layer || LAYER_IDS.BLOCK;
                if (!m || !Array.isArray(m.pos) || !this.isLayerRendered(layer)) {
                    continue;
                }
                const [ox, oy, oz] = this.layerOffset(layer);
                const tag = this.suspectRanks.has(m.id)
                    ? `#${this.suspectRanks.get(m.id)}`
                    : m.tag || "";
                const name = isTech
                    ? m.label_technical || m.label_plain
                    : m.label_plain || m.label_technical;
                markers.push({
                    id: m.id,
                    tag,
                    name: name || m.id,
                    type: MARKER_KINDS.CALLOUT,
                    pos: this.project(m.pos[0] + ox, m.pos[1] + oy, m.pos[2] + oz),
                });
            }
        }

        if (this.smokeActive) {
            for (const eq of this.smokeEquipment) {
                if (!eq || !Array.isArray(eq.pos)) {
                    continue;
                }
                const [ox, oy, oz] = this.layerOffset(eq.layer || LAYER_IDS.INTAKE);
                const name = isTech
                    ? eq.label_technical || eq.label_plain
                    : eq.label_plain || eq.label_technical;
                markers.push({
                    id: eq.id,
                    tag: eq.tag || "",
                    name: name || eq.id,
                    type: eq.kind || MARKER_KINDS.CONE,
                    pos: this.project(eq.pos[0] + ox, eq.pos[1] + oy, eq.pos[2] + oz),
                });
            }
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
     * Finds the closest interactive component hit region under `(x, y)`.
     *
     * @param {number} x
     * @param {number} y
     * @returns {HitRegion | null}
     */
    hitTest(x, y) {
        let best = null;
        let bestDist = Number.POSITIVE_INFINITY;
        for (const r of this.hitRegions) {
            const d = Math.hypot(x - r.x, y - r.y);
            if (d <= r.r && d < bestDist) {
                best = r;
                bestDist = d;
            }
        }
        return best;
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
     * Draws one flat matte 3D frame including pre-stepped smoke particles and callout markers.
     *
     * @param {ReadonlyArray<SmokeParticle>} particles
     * @returns {void}
     */
    renderFrame(particles) {
        const ctx = this.ctx;
        const isLight = this.theme === THEMES.LIGHT;
        ctx.clearRect(0, 0, this.width, this.height);

        const frontLbl = this.project(0, -62, 185);
        const rearLbl = this.project(0, -62, -172);
        const leftLbl = this.project(-145, -62, 0);
        const rightLbl = this.project(145, -62, 0);

        /** @type {Array<any>} */
        const faces = [];
        /** @type {Array<SceneMarker>} */
        const markers = [];
        this.buildScene(faces, markers);

        faces.sort((a, b) => a.z - b.z);

        const accentCol = isLight ? "#0869cb" : "#0a84ff";

        for (const f of faces) {
            if (f.type === SCENE_PRIMITIVE_TYPES.LINE) {
                ctx.beginPath();
                ctx.moveTo(f.a.x, f.a.y);
                ctx.lineTo(f.b.x, f.b.y);
                ctx.strokeStyle = f.color;
                ctx.lineWidth = f.width;
                ctx.stroke();
            } else if (f.type === SCENE_PRIMITIVE_TYPES.POLY) {
                ctx.save();
                ctx.globalAlpha = f.alpha;
                ctx.beginPath();
                ctx.moveTo(f.pts[0].x, f.pts[0].y);
                for (let i = 1; i < f.pts.length; i++) {
                    ctx.lineTo(f.pts[i].x, f.pts[i].y);
                }
                ctx.closePath();
                ctx.fillStyle = this.shadeHex(f.color, f.shade);
                ctx.fill();
                ctx.strokeStyle = f.stroke;
                ctx.lineWidth = f.lineWidth;
                ctx.stroke();
                ctx.restore();
            } else if (f.type === SCENE_PRIMITIVE_TYPES.TUBE) {
                ctx.save();
                ctx.globalAlpha = f.xray ? 0.3 : 0.96;
                ctx.lineCap = "round";
                ctx.beginPath();
                ctx.moveTo(f.a.x, f.a.y);
                ctx.lineTo(f.b.x, f.b.y);
                ctx.strokeStyle = f.selected ? accentCol : f.color;
                ctx.lineWidth = f.selected ? f.width + 2 : f.width;
                ctx.stroke();
                ctx.restore();
            }
        }

        // Generic Bay Orientation Labels
        ctx.save();
        ctx.font = "600 10px ui-monospace, monospace";
        ctx.fillStyle = isLight ? "rgba(78, 82, 94, 0.55)" : "rgba(164, 168, 179, 0.45)";
        ctx.textAlign = "center";
        ctx.fillText("FRONT", frontLbl.x, frontLbl.y);
        ctx.fillText("FIREWALL", rearLbl.x, rearLbl.y);
        ctx.fillText("LEFT", leftLbl.x, leftLbl.y);
        ctx.fillText("RIGHT", rightLbl.x, rightLbl.y);
        ctx.restore();

        // 2-Stage Pressurized Smoke Particles (flat matte circles)
        for (const p of particles) {
            const sp = this.project(p.x, p.y, p.z);
            const t = p.life / p.maxLife;
            const r = Math.max(2, p.size * sp.scale * 1.15);
            ctx.save();
            if (p.kind === SMOKE_PARTICLE_KINDS.TRACT) {
                const alpha = Math.sin(Math.min(1, p.t || 0) * Math.PI) * 0.55;
                ctx.fillStyle = isLight
                    ? `rgba(8, 105, 203, ${alpha.toFixed(3)})`
                    : `rgba(90, 200, 250, ${alpha.toFixed(3)})`;
                ctx.beginPath();
                ctx.arc(sp.x, sp.y, r * 0.85, 0, Math.PI * 2);
                ctx.fill();
            } else {
                const alpha = Math.sin(Math.min(1, t) * Math.PI) * 0.52;
                ctx.fillStyle = isLight
                    ? `rgba(90, 102, 118, ${alpha.toFixed(3)})`
                    : `rgba(232, 238, 245, ${alpha.toFixed(3)})`;
                ctx.beginPath();
                ctx.arc(sp.x, sp.y, r, 0, Math.PI * 2);
                ctx.fill();
            }
            ctx.restore();
        }

        // Flat Matte Callout Markers
        for (const m of markers) {
            const isSelected = m.id === this.selectedPartId;
            ctx.save();
            let bg = isLight ? "#e9eaef" : "#24262b";
            let textCol = isLight ? "#16171a" : "#f2f3f5";
            let tickCol = isLight ? "#626673" : "#8b909d";

            if (m.type === MARKER_KINDS.CONE) {
                bg = accentCol;
                textCol = "#ffffff";
                tickCol = accentCol;
            } else if (m.type === MARKER_KINDS.PLUG) {
                bg = isLight ? "#c9343a" : "#e5484d";
                textCol = "#ffffff";
                tickCol = bg;
            } else if (isSelected) {
                bg = accentCol;
                textCol = "#ffffff";
                tickCol = accentCol;
            }

            ctx.font = "600 10.5px ui-monospace, monospace";
            const label = m.tag ? `${m.tag} ${m.name}` : m.name;
            const tw = ctx.measureText(label).width;
            const pw = tw + 14;
            const ph = 20;
            const rx = m.pos.x - pw / 2;
            const ry = m.pos.y - ph - 8;

            ctx.beginPath();
            ctx.moveTo(m.pos.x, m.pos.y);
            ctx.lineTo(m.pos.x, ry + ph);
            ctx.strokeStyle = tickCol;
            ctx.lineWidth = 1.4;
            ctx.stroke();

            ctx.beginPath();
            ctx.roundRect(rx, ry, pw, ph, 6);
            ctx.fillStyle = bg;
            ctx.fill();

            ctx.fillStyle = textCol;
            ctx.textAlign = "center";
            ctx.textBaseline = "middle";
            ctx.fillText(label, m.pos.x, ry + ph / 2 + 0.5);
            ctx.restore();
        }
    }
}
