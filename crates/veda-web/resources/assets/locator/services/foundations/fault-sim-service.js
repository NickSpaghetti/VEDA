/**
 * @fileoverview Pure foundation service for fault model lookup, wire color
 * overrides, badge presentation, and mini-oscilloscope waveform generation.
 * Zero DOM, Canvas, or network access.
 */

import {
    DEFAULT_FAULT_KEY,
    FAULT_MODE_TOKENS,
    SIGNAL_CLASSES,
    STATUS_CODES,
} from "../../models/locator-models.js";

/**
 * @typedef {import("../../models/locator-models.js").RankedLocatorPlan} RankedLocatorPlan
 * @typedef {import("../../models/locator-models.js").FaultModelSpec} FaultModelSpec
 * @typedef {import("../../models/locator-models.js").SvgWireVisual} SvgWireVisual
 * @typedef {import("../../models/locator-models.js").FaultBadgeVisual} FaultBadgeVisual
 * @typedef {import("../../models/locator-models.js").ScopeWaveformResult} ScopeWaveformResult
 */

/**
 * Foundation service resolving fault models from API plans and computing
 * wire overrides, badge states, and reference oscilloscope waveforms.
 * @class
 */
export class FaultSimService {
    /**
     * Resolves a `FaultModelSpec` by key from `plan.fault_models`.
     *
     * @param {RankedLocatorPlan | null | undefined} plan
     * @param {string} faultKey
     * @returns {FaultModelSpec | null}
     */
    resolveFaultModel(plan, faultKey) {
        const models = plan && Array.isArray(plan.fault_models) ? plan.fault_models : [];
        if (models.length === 0) {
            return null;
        }
        const exact = models.find((m) => m && m.key === faultKey);
        if (exact) {
            return exact;
        }
        const normal = models.find((m) => m && m.key === DEFAULT_FAULT_KEY);
        return normal || models[0];
    }

    /**
     * Returns whether a resolved fault model represents an active simulated fault.
     *
     * @param {FaultModelSpec | null | undefined} faultModel
     * @returns {boolean}
     */
    isActiveFault(faultModel) {
        return Boolean(faultModel?.key && faultModel.key !== DEFAULT_FAULT_KEY);
    }

    /**
     * Maps an API `status_code` to its canonical signal CSS class.
     *
     * @param {string | undefined} statusCode
     * @returns {string}
     */
    resolveStatusDotClass(statusCode) {
        if (statusCode === STATUS_CODES.DANGER || statusCode === STATUS_CODES.FAULT) {
            return SIGNAL_CLASSES.FAULT;
        }
        if (statusCode === STATUS_CODES.WARN || statusCode === STATUS_CODES.ANOMALY) {
            return SIGNAL_CLASSES.WARN;
        }
        return SIGNAL_CLASSES.OK;
    }

    /**
     * Resolves the 2D schematic fault badge label and CSS classes.
     *
     * @param {FaultModelSpec | null | undefined} faultModel
     * @param {boolean} isTech
     * @returns {FaultBadgeVisual}
     */
    resolveFaultBadge(faultModel, isTech) {
        const isFault = this.isActiveFault(faultModel);
        if (!faultModel || !isFault) {
            return {
                label: faultModel?.badge || "In Spec",
                dotClass: SIGNAL_CLASSES.OK,
                tagClass: null,
            };
        }

        const label = isTech
            ? faultModel.label_technical || faultModel.badge || faultModel.status_label
            : faultModel.label_plain || faultModel.badge || faultModel.status_label;

        if (faultModel.status_code === STATUS_CODES.WARN) {
            return {
                label: label || "Fault",
                dotClass: SIGNAL_CLASSES.WARN,
                tagClass: STATUS_CODES.WARN,
            };
        }
        return {
            label: label || "Fault",
            dotClass: SIGNAL_CLASSES.FAULT,
            tagClass: STATUS_CODES.FAULT,
        };
    }

    /**
     * Resolves a 3D hex wire color override when a fault model highlights a wire.
     *
     * @param {FaultModelSpec | null | undefined} faultModel
     * @param {string | undefined} wireId
     * @param {string} baseColor
     * @returns {string}
     */
    resolveWireColor(faultModel, wireId, baseColor) {
        if (!this.isActiveFault(faultModel) || !wireId || !faultModel) {
            return baseColor;
        }
        if (faultModel.highlighted_wire_id && wireId !== faultModel.highlighted_wire_id) {
            return baseColor;
        }
        const mode = String(faultModel.scope_mode || faultModel.key || "").toLowerCase();
        if (
            mode.includes(FAULT_MODE_TOKENS.ZERO_VOLT) ||
            mode === FAULT_MODE_TOKENS.OPEN ||
            mode === FAULT_MODE_TOKENS.SHORT_GND
        ) {
            return "#626673";
        }
        if (mode.includes(FAULT_MODE_TOKENS.FIVE_VOLT)) {
            return "#479ec2";
        }
        if (
            mode.includes(FAULT_MODE_TOKENS.TWELVE_VOLT) ||
            faultModel.status_code === STATUS_CODES.DANGER
        ) {
            return "#e5484d";
        }
        if (faultModel.status_code === STATUS_CODES.WARN) {
            return "#cdac08";
        }
        return baseColor;
    }

    /**
     * Resolves a 2D SVG CSS stroke token for a wire under the active fault model.
     *
     * @param {FaultModelSpec | null | undefined} faultModel
     * @param {string} wireId
     * @param {string} baseStroke
     * @returns {SvgWireVisual}
     */
    resolveSvgWireVisual(faultModel, wireId, baseStroke) {
        if (!this.isActiveFault(faultModel) || !wireId || !faultModel) {
            return { stroke: baseStroke, stopFlow: false };
        }
        if (faultModel.highlighted_wire_id && wireId !== faultModel.highlighted_wire_id) {
            return { stroke: baseStroke, stopFlow: false };
        }
        const mode = String(faultModel.scope_mode || faultModel.key || "").toLowerCase();
        if (
            mode.includes(FAULT_MODE_TOKENS.ZERO_VOLT) ||
            mode === FAULT_MODE_TOKENS.OPEN ||
            mode === FAULT_MODE_TOKENS.SHORT_GND
        ) {
            return { stroke: "var(--text-3)", stopFlow: true };
        }
        if (mode.includes(FAULT_MODE_TOKENS.FIVE_VOLT)) {
            return { stroke: "var(--c-map)", stopFlow: false };
        }
        if (
            mode.includes(FAULT_MODE_TOKENS.TWELVE_VOLT) ||
            faultModel.status_code === STATUS_CODES.DANGER
        ) {
            return { stroke: "var(--c-fault)", stopFlow: false };
        }
        if (faultModel.status_code === STATUS_CODES.WARN) {
            return { stroke: "var(--c-trim)", stopFlow: false };
        }
        return { stroke: baseStroke, stopFlow: false };
    }

    /**
     * Generates crisp unshaded SVG path commands and reference readouts for the
     * mini-oscilloscope based on the active fault's `scope_mode` or selected wire.
     *
     * @param {FaultModelSpec | null | undefined} faultModel
     * @param {string} wireId
     * @param {string | undefined} probeScopeKind
     * @param {number} phase
     * @param {number} [width=176]
     * @returns {ScopeWaveformResult}
     */
    buildScopeWaveform(faultModel, wireId, probeScopeKind, phase, width = 176) {
        const isFault = this.isActiveFault(faultModel);
        const mode = isFault
            ? String((faultModel && (faultModel.scope_mode || faultModel.key)) || "").toLowerCase()
            : String(probeScopeKind || wireId || DEFAULT_FAULT_KEY).toLowerCase();
        const pts = [];

        if (
            mode.includes(FAULT_MODE_TOKENS.ZERO_VOLT) ||
            mode === FAULT_MODE_TOKENS.OPEN ||
            mode === FAULT_MODE_TOKENS.SHORT_GND
        ) {
            for (let x = 0; x <= width; x += 6) {
                const y = 49 + Math.sin(x * 0.4 + phase) * 0.35;
                pts.push(`${x === 0 ? "M" : "L"} ${x} ${y.toFixed(1)}`);
            }
            return {
                pathData: pts.join(" "),
                stroke: "var(--c-fault)",
                modeLabel: "200ms/div   0.0V",
                peak: "0.01 V",
                min: "0.00 V",
                freq: "0.0 Hz",
            };
        }

        if (mode.includes(FAULT_MODE_TOKENS.FIVE_VOLT) && isFault) {
            for (let x = 0; x <= width; x += 6) {
                const y = 9 + Math.sin(x * 0.3 + phase) * 0.3;
                pts.push(`${x === 0 ? "M" : "L"} ${x} ${y.toFixed(1)}`);
            }
            return {
                pathData: pts.join(" "),
                stroke: "var(--c-map)",
                modeLabel: "200ms/div   0-6.0V",
                peak: "5.00 V",
                min: "4.98 V",
                freq: "0.0 Hz",
            };
        }

        if (mode.includes(FAULT_MODE_TOKENS.TWELVE_VOLT)) {
            for (let x = 0; x <= width; x += 6) {
                const y = 6 + Math.sin(x * 0.25 + phase) * 1.0;
                pts.push(`${x === 0 ? "M" : "L"} ${x} ${y.toFixed(1)}`);
            }
            return {
                pathData: pts.join(" "),
                stroke: "var(--c-fault)",
                modeLabel: "200ms/div   0-15V",
                peak: "14.1 V",
                min: "12.6 V",
                freq: "0.0 Hz",
            };
        }

        if (wireId === FAULT_MODE_TOKENS.PIN4 || mode.includes(FAULT_MODE_TOKENS.PWM)) {
            for (let x = 0; x <= width; x += 2) {
                const cycle = (((x * 0.045 + phase * 0.2) % 1) + 1) % 1;
                const y = cycle < 0.35 ? 45 : 12;
                pts.push(`${x === 0 ? "M" : "L"} ${x} ${y}`);
            }
            return {
                pathData: pts.join(" "),
                stroke: "var(--c-trim)",
                modeLabel: "20ms/div   0-14V PWM",
                peak: "12.6 V",
                min: "0.1 V",
                freq: "35% DC",
            };
        }

        if (
            wireId === FAULT_MODE_TOKENS.REF_5V ||
            mode.includes(FAULT_MODE_TOKENS.REF_5V) ||
            mode.includes(FAULT_MODE_TOKENS.DC_5V)
        ) {
            for (let x = 0; x <= width; x += 6) {
                pts.push(`${x === 0 ? "M" : "L"} ${x} 16`);
            }
            return {
                pathData: pts.join(" "),
                stroke: "var(--c-map)",
                modeLabel: "200ms/div   5.0V Ref",
                peak: "5.00 V",
                min: "5.00 V",
                freq: "DC",
            };
        }

        for (let x = 0; x <= width; x += 3) {
            const s = Math.sin(x * 0.075 - phase);
            const shaped = Math.tanh(s * 2.2);
            const y = 28 - shaped * 16;
            pts.push(`${x === 0 ? "M" : "L"} ${x} ${y.toFixed(1)}`);
        }
        return {
            pathData: pts.join(" "),
            stroke: "var(--c-lam)",
            modeLabel: "200ms/div   0-1.2V",
            peak: "0.86 V",
            min: "0.12 V",
            freq: "1.4 Hz",
        };
    }
}
