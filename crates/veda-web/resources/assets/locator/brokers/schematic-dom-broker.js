/**
 * @fileoverview Pure DOM broker for the 2D Interactive SVG Wiring Schematic.
 * Contains zero diagnostic or fault-simulation policy.
 */

import { STATUS_CODES } from "../models/locator-models.js";

/**
 * @typedef {import("../models/locator-models.js").SvgWireVisual} SvgWireVisual
 * @typedef {import("../models/locator-models.js").FaultBadgeVisual} FaultBadgeVisual
 */

/**
 * Broker encapsulating 2D SVG net highlighting, pin click binding,
 * register text synchronization, wire visual overrides, and fault badge DOM updates.
 * @class
 */
export class SchematicDomBroker {
    /**
     * Creates a new `SchematicDomBroker`.
     *
     * @param {SVGSVGElement} svgEl
     * @param {HTMLElement | null} faultTagEl
     * @param {HTMLElement | null} faultDotEl
     * @param {HTMLElement | null} faultLabelEl
     */
    constructor(svgEl, faultTagEl, faultDotEl, faultLabelEl) {
        /** @type {SVGSVGElement} */
        this.svg = svgEl;
        /** @type {HTMLElement | null} */
        this.faultTag = faultTagEl;
        /** @type {HTMLElement | null} */
        this.faultDot = faultDotEl;
        /** @type {HTMLElement | null} */
        this.faultLabel = faultLabelEl;
        /** @type {Array<SVGElement>} */
        this.wires = Array.from(svgEl.querySelectorAll(".loc-wire-path"));
        /** @type {Array<SVGElement>} */
        this.pins = Array.from(svgEl.querySelectorAll(".loc-pin-node"));
        /** @type {Map<string, string>} */
        this.baseStrokes = new Map();

        for (const wire of this.wires) {
            const wireId = wire.dataset.wire;
            const stroke = wire.getAttribute("stroke");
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
     * Binds click listeners on every SVG wire trace and pin node.
     *
     * @param {(wireId: string) => void} handler
     * @returns {void}
     */
    bindWireClicks(handler) {
        for (const wire of this.wires) {
            wire.addEventListener("click", () => {
                if (wire.dataset.wire) {
                    handler(wire.dataset.wire);
                }
            });
        }
        for (const pin of this.pins) {
            pin.addEventListener("click", () => {
                if (pin.dataset.wire) {
                    handler(pin.dataset.wire);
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
            wire.classList.toggle("selected", wire.dataset.wire === selectedWireId);
        }
        for (const pin of this.pins) {
            pin.classList.toggle("selected", pin.dataset.wire === selectedWireId);
        }
    }

    /**
     * Updates SVG labels carrying `data-plain` and `data-tech` attributes.
     *
     * @param {boolean} isTech
     * @returns {void}
     */
    syncRegisterLabels(isTech) {
        for (const el of this.svg.querySelectorAll("[data-plain][data-tech]")) {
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
        for (const [wireId, visual] of visualsByWireId.entries()) {
            const wireEl = this.svg.querySelector(`#wire-${wireId}`);
            const flowEl = this.svg.querySelector(`#flow-${wireId}`);
            if (wireEl) {
                wireEl.setAttribute("stroke", visual.stroke);
            }
            if (flowEl) {
                flowEl.classList.toggle("stopped", visual.stopFlow);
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
