/**
 * @fileoverview Pure DOM broker for the 2D Interactive SVG Wiring Schematic.
 * Mounts server-rendered pure-Rust SVG markup into `#schematic-svg-host`,
 * re-caches wire/flow/pin nodes, and applies visual state with zero diagnostic policy.
 */

import { SCHEMATIC_SELECTORS, STATUS_CODES } from "../models/locator-models.js";

/**
 * @typedef {import("../models/locator-models.js").SvgWireVisual} SvgWireVisual
 * @typedef {import("../models/locator-models.js").FaultBadgeVisual} FaultBadgeVisual
 */

/**
 * Broker encapsulating 2D SVG mounting, net highlighting, pin click binding,
 * register text synchronization, wire visual overrides, and fault badge DOM updates.
 * @class
 */
export class SchematicDomBroker {
    /**
     * Creates a new `SchematicDomBroker`.
     *
     * @param {HTMLElement} hostEl
     * @param {HTMLElement | null} faultTagEl
     * @param {HTMLElement | null} faultDotEl
     * @param {HTMLElement | null} faultLabelEl
     */
    constructor(hostEl, faultTagEl, faultDotEl, faultLabelEl) {
        /** @type {HTMLElement} */
        this.host = hostEl;
        /** @type {SVGSVGElement | null} */
        this.svg = null;
        /** @type {HTMLElement | null} */
        this.faultTag = faultTagEl;
        /** @type {HTMLElement | null} */
        this.faultDot = faultDotEl;
        /** @type {HTMLElement | null} */
        this.faultLabel = faultLabelEl;
        /** @type {Array<SVGElement>} */
        this.wires = [];
        /** @type {Array<SVGElement>} */
        this.flows = [];
        /** @type {Array<SVGElement>} */
        this.pins = [];
        /** @type {Map<string, string>} */
        this.baseStrokes = new Map();
        /** @type {((wireId: string) => void) | null} */
        this.wireClickHandler = null;

        this.cacheElements();
    }

    /**
     * Injects server-rendered pure-Rust SVG markup into the host container,
     * re-caches `.wire-base`/`.wire-flow`/`.pin-node` elements, and re-binds click handlers.
     *
     * @param {string} svgMarkup
     * @returns {void}
     */
    mountSvg(svgMarkup) {
        this.host.innerHTML = svgMarkup || "";
        this.cacheElements();
        if (this.wireClickHandler) {
            this.attachClickListeners(this.wireClickHandler);
        }
    }

    /**
     * Re-queries and caches interactive SVG elements and their original wire strokes.
     *
     * @returns {void}
     */
    cacheElements() {
        const foundSvg = this.host.querySelector("svg");
        this.svg = /** @type {SVGSVGElement | null} */ (/** @type {unknown} */ (foundSvg));
        this.wires = [];
        this.flows = [];
        this.pins = [];
        this.baseStrokes.clear();

        if (!this.svg) {
            return;
        }

        this.wires = /** @type {Array<SVGElement>} */ (
            Array.from(this.svg.querySelectorAll(SCHEMATIC_SELECTORS.WIRE))
        );
        this.flows = /** @type {Array<SVGElement>} */ (
            Array.from(this.svg.querySelectorAll(SCHEMATIC_SELECTORS.FLOW))
        );
        this.pins = /** @type {Array<SVGElement>} */ (
            Array.from(this.svg.querySelectorAll(SCHEMATIC_SELECTORS.PIN))
        );

        for (const wire of this.wires) {
            const wireId = wire.dataset.wire || wire.getAttribute("data-wire") || "";
            const stroke = wire.getAttribute("stroke") || "";
            if (wireId && stroke) {
                this.baseStrokes.set(wireId, stroke);
            }
        }
    }

    /**
     * Returns the immutable map of SVG wire IDs to their original stroke attributes.
     *
     * @returns {ReadonlyMap<string, string>}
     */
    getWireBaseStrokes() {
        return this.baseStrokes;
    }

    /**
     * Registers and attaches click listeners on every mounted SVG wire trace and pin node.
     *
     * @param {(wireId: string) => void} handler
     * @returns {void}
     */
    bindWireClicks(handler) {
        this.wireClickHandler = handler;
        this.attachClickListeners(handler);
    }

    /**
     * Attaches click listeners to the currently cached wire and pin SVG elements.
     *
     * @param {(wireId: string) => void} handler
     * @returns {void}
     */
    attachClickListeners(handler) {
        for (const wire of this.wires) {
            wire.addEventListener("click", () => {
                const wireId = wire.dataset.wire || wire.getAttribute("data-wire");
                if (wireId) {
                    handler(wireId);
                }
            });
        }
        for (const pin of this.pins) {
            pin.addEventListener("click", () => {
                const wireId = pin.dataset.wire || pin.getAttribute("data-wire");
                if (wireId) {
                    handler(wireId);
                }
            });
        }
    }

    /**
     * Highlights the active wire trace and its corresponding connector pin.
     *
     * @param {string} selectedWireId
     * @returns {void}
     */
    syncHighlight(selectedWireId) {
        for (const wire of this.wires) {
            const wireId = wire.dataset.wire || wire.getAttribute("data-wire") || "";
            wire.classList.toggle("selected", wireId === selectedWireId);
        }
        for (const pin of this.pins) {
            const wireId = pin.dataset.wire || pin.getAttribute("data-wire") || "";
            pin.classList.toggle("selected", wireId === selectedWireId);
        }
    }

    /**
     * Updates SVG labels carrying `data-plain` and `data-tech` attributes.
     *
     * @param {boolean} isTech
     * @returns {void}
     */
    syncRegisterLabels(isTech) {
        if (!this.svg) {
            return;
        }
        for (const el of this.svg.querySelectorAll(SCHEMATIC_SELECTORS.REGISTER_LABEL)) {
            const htmlEl = /** @type {HTMLElement} */ (/** @type {unknown} */ (el));
            htmlEl.textContent = isTech ? htmlEl.dataset.tech || "" : htmlEl.dataset.plain || "";
        }
    }

    /**
     * Applies precomputed stroke and current-flow visual states to SVG wire elements.
     *
     * @param {ReadonlyMap<string, SvgWireVisual>} visualsByWireId
     * @returns {void}
     */
    applyWireVisuals(visualsByWireId) {
        if (!this.svg) {
            return;
        }
        for (const [wireId, visual] of visualsByWireId.entries()) {
            let matchedWire = false;
            for (const wire of this.wires) {
                const id = wire.dataset.wire || wire.getAttribute("data-wire") || "";
                if (id === wireId || wire.id === `wire-${wireId}`) {
                    wire.setAttribute("stroke", visual.stroke);
                    matchedWire = true;
                }
            }
            if (!matchedWire) {
                const fallbackWire = this.svg.querySelector(`#wire-${wireId}`);
                if (fallbackWire) {
                    fallbackWire.setAttribute("stroke", visual.stroke);
                }
            }

            let matchedFlow = false;
            for (const flow of this.flows) {
                const id = flow.dataset.wire || flow.getAttribute("data-wire") || "";
                if (id === wireId || flow.id === `flow-${wireId}`) {
                    flow.classList.toggle("stopped", visual.stopFlow);
                    matchedFlow = true;
                }
            }
            if (!matchedFlow) {
                const fallbackFlow = this.svg.querySelector(`#flow-${wireId}`);
                if (fallbackFlow) {
                    fallbackFlow.classList.toggle("stopped", visual.stopFlow);
                }
            }
        }
    }

    /**
     * Updates the schematic fault status badge DOM from precomputed presentation data.
     *
     * @param {FaultBadgeVisual} badge
     * @returns {void}
     */
    setFaultBadge(badge) {
        if (!this.faultTag || !this.faultDot || !this.faultLabel) {
            return;
        }
        this.faultTag.classList.remove(STATUS_CODES.FAULT, STATUS_CODES.WARN);
        this.faultDot.className = "loc-status-dot";
        this.faultLabel.textContent = badge.label;
        this.faultDot.classList.add(badge.dotClass);
        if (badge.tagClass) {
            this.faultTag.classList.add(badge.tagClass);
        }
    }
}
