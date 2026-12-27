/**
 * @fileoverview Composition root for the Engine and Wiring Locator workbench.
 * Wires brokers, foundation services, orchestration service, and view exposer
 * on `DOMContentLoaded` and hydrates completely from the plugin REST API.
 */

import { LocatorApiBroker } from "./brokers/locator-api-broker.js";
import { RealtimeStreamBroker } from "./brokers/realtime-stream-broker.js";
import { SceneBroker } from "./brokers/scene-broker.js";
import { SchematicDomBroker } from "./brokers/schematic-dom-broker.js";
import { WorkbenchViewExposer } from "./exposers/workbench-view-exposer.js";
import { DATA_ATTRIBUTES, DEFAULT_ARCHETYPE_SLUG, THEMES } from "./models/locator-models.js";
import { CameraFocusService } from "./services/foundations/camera-focus-service.js";
import { FaultSimService } from "./services/foundations/fault-sim-service.js";
import { SmokeTestService } from "./services/foundations/smoke-test-service.js";
import { LocatorOrchestrationService } from "./services/orchestrations/locator-orchestration-service.js";

/**
 * Bootstraps the Engine and Wiring Locator workbench when the DOM is ready.
 *
 * @returns {Promise<void>}
 */
async function bootstrapLocatorWorkbench() {
    const shellEl = document.getElementById("locator-shell");
    const canvasEl = /** @type {HTMLCanvasElement | null} */ (
        document.getElementById("scene-canvas")
    );
    const schematicHostEl = document.getElementById("schematic-svg-host");
    if (!shellEl || !canvasEl || !schematicHostEl) {
        return;
    }

    const sessionId = shellEl.getAttribute(DATA_ATTRIBUTES.SESSION_ID) || "";
    const archetype = shellEl.getAttribute(DATA_ATTRIBUTES.ARCHETYPE) || DEFAULT_ARCHETYPE_SLUG;
    const initialFocus = shellEl.getAttribute(DATA_ATTRIBUTES.INITIAL_FOCUS) || "";
    const initialPackId = shellEl.getAttribute(DATA_ATTRIBUTES.PACK_ID) || "";
    const rawTheme = document.documentElement.getAttribute(DATA_ATTRIBUTES.THEME);
    const initialTheme = rawTheme === THEMES.LIGHT ? THEMES.LIGHT : THEMES.DARK;

    const apiBroker = new LocatorApiBroker();
    const realtimeBroker = new RealtimeStreamBroker();
    const cameraFocusService = new CameraFocusService();
    const smokeTestService = new SmokeTestService();
    const faultSimService = new FaultSimService();

    const sceneBroker = new SceneBroker(
        canvasEl,
        document.getElementById("scene-tooltip"),
        document.getElementById("viewcube-3d"),
        {
            initialCamera: cameraFocusService.fallbackCamera,
            initialTheme,
            clampZoom: (zoom) => cameraFocusService.clampZoom(zoom),
        },
    );

    const schematicBroker = new SchematicDomBroker(
        schematicHostEl,
        document.getElementById("schematic-fault-tag"),
        document.getElementById("schematic-fault-dot"),
        document.getElementById("schematic-fault-label"),
    );

    const orchestrationService = new LocatorOrchestrationService(
        apiBroker,
        sceneBroker,
        schematicBroker,
        realtimeBroker,
        cameraFocusService,
        smokeTestService,
        faultSimService,
        initialTheme,
    );

    new WorkbenchViewExposer(orchestrationService);

    await orchestrationService.initialize(sessionId, archetype, initialFocus, initialPackId);
}

window.addEventListener("DOMContentLoaded", () => {
    bootstrapLocatorWorkbench().catch((err) => {
        const headlineEl = document.getElementById("summary-headline");
        if (headlineEl) {
            const detail = err instanceof Error ? err.message : "Failed to initialize locator.";
            headlineEl.textContent = detail;
        }
    });
});
