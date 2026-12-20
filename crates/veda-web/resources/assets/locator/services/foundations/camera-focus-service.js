/**
 * @fileoverview Pure foundation service for 3D camera presets, zoom clamping,
 * and zoom percentage formatting. Zero DOM, Canvas, or network access.
 */

import { CAMERA_PRESETS } from "../../models/locator-models.js";

/**
 * @typedef {import("../../models/locator-models.js").ArchetypeSceneSpec} ArchetypeSceneSpec
 * @typedef {import("../../models/locator-models.js").CameraPose} CameraPose
 * @typedef {import("../../models/locator-models.js").CameraState} CameraState
 */

/**
 * Foundation service managing pure camera preset resolution and zoom bounds.
 * @class
 */
export class CameraFocusService {
    /**
     * Creates a new `CameraFocusService` with 20%..400% zoom bounds.
     */
    constructor() {
        /** @type {number} */
        this.minZoom = 0.2;
        /** @type {number} */
        this.maxZoom = 4.0;
        /** @type {Readonly<CameraState>} */
        this.fallbackCamera = Object.freeze({
            yaw: 0.68,
            pitch: 0.44,
            zoom: 1.08,
            panX: 0,
            panY: 10,
        });
    }

    /**
     * Clamps a zoom multiplier strictly within 0.20 (20%) to 4.00 (400%).
     *
     * @param {number} zoom
     * @returns {number}
     */
    clampZoom(zoom) {
        const numeric = Number(zoom);
        if (!Number.isFinite(numeric)) {
            return this.fallbackCamera.zoom;
        }
        return Math.max(this.minZoom, Math.min(this.maxZoom, numeric));
    }

    /**
     * Formats a zoom multiplier as an integer percentage string (e.g. "108%").
     *
     * @param {number} zoom
     * @returns {string}
     */
    formatZoomPercent(zoom) {
        return `${Math.round(this.clampZoom(zoom) * 100)}%`;
    }

    /**
     * Converts a zoom percentage (20..400) into a clamped zoom multiplier.
     *
     * @param {number} percent
     * @returns {number}
     */
    zoomFromPercent(percent) {
        return this.clampZoom(Number(percent) / 100);
    }

    /**
     * Normalizes an API `CameraPose` into an internal `CameraState`.
     *
     * @param {Partial<CameraPose> & Partial<CameraState> | null | undefined} pose
     * @returns {CameraState}
     */
    normalizePose(pose) {
        if (!pose || typeof pose !== "object") {
            return { ...this.fallbackCamera };
        }
        let panX = this.fallbackCamera.panX;
        if (Number.isFinite(pose.pan_x)) {
            panX = /** @type {number} */ (pose.pan_x);
        } else if (Number.isFinite(pose.panX)) {
            panX = /** @type {number} */ (pose.panX);
        }

        let panY = this.fallbackCamera.panY;
        if (Number.isFinite(pose.pan_y)) {
            panY = /** @type {number} */ (pose.pan_y);
        } else if (Number.isFinite(pose.panY)) {
            panY = /** @type {number} */ (pose.panY);
        }

        return {
            yaw: Number.isFinite(pose.yaw)
                ? /** @type {number} */ (pose.yaw)
                : this.fallbackCamera.yaw,
            pitch: Number.isFinite(pose.pitch)
                ? /** @type {number} */ (pose.pitch)
                : this.fallbackCamera.pitch,
            zoom: this.clampZoom(pose.zoom !== undefined ? pose.zoom : this.fallbackCamera.zoom),
            panX,
            panY,
        };
    }

    /**
     * Looks up a named camera preset from the active scene specification.
     *
     * @param {ArchetypeSceneSpec | null | undefined} sceneSpec
     * @param {string} presetKey
     * @returns {CameraState | null}
     */
    resolveCameraPreset(sceneSpec, presetKey) {
        const presets = sceneSpec?.camera_presets;
        if (!presets || typeof presets !== "object") {
            return null;
        }
        const raw =
            presets[presetKey] ||
            (presetKey === CAMERA_PRESETS.ISO ? presets[CAMERA_PRESETS.ISO] : null);
        if (!raw) {
            return null;
        }
        return this.normalizePose(raw);
    }

    /**
     * Looks up a part focus camera preset from the active scene specification.
     *
     * @param {ArchetypeSceneSpec | null | undefined} sceneSpec
     * @param {string} nodeId
     * @returns {CameraState | null}
     */
    resolvePartFocusPreset(sceneSpec, nodeId) {
        const focusPresets = sceneSpec?.part_focus_presets;
        if (!focusPresets || typeof focusPresets !== "object" || !nodeId) {
            return null;
        }
        const raw = focusPresets[nodeId];
        if (!raw) {
            return null;
        }
        return this.normalizePose(raw);
    }
}
