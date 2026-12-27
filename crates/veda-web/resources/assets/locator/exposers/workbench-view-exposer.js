/**
 * @fileoverview Exposer binding all Engine and Wiring Locator DOM controls,
 * dynamic API-driven checklists/tables/fault pills, honest Normal vs. Actual
 * telemetry display, live 20%-400% zoom slider, ViewCube, and theme observer.
 * Delegates all state changes and domain queries to `LocatorOrchestrationService`.
 */

import {
    CAMERA_PRESETS,
    CUSTOM_EVENTS,
    DATA_ATTRIBUTES,
    DEFAULT_FAULT_KEY,
    ISLAND_TABS,
    PROJECTIONS,
    REGISTERS,
    SIGNAL_CLASSES,
    STATUS_CODES,
    THEMES,
    TOTAL_LAYER_COUNT,
    VIEW_MODES,
} from "../models/locator-models.js";

/**
 * @typedef {import("../models/locator-models.js").WorkbenchState} WorkbenchState
 * @typedef {import("../models/locator-models.js").RankedLocatorPlan} RankedLocatorPlan
 * @typedef {import("../models/locator-models.js").SessionMetricsSpec} SessionMetricsSpec
 * @typedef {import("../models/locator-models.js").ViewMode} ViewMode
 * @typedef {import("../models/locator-models.js").LanguageRegister} LanguageRegister
 * @typedef {import("../models/locator-models.js").IslandTab} IslandTab
 * @typedef {import("../services/orchestrations/locator-orchestration-service.js").LocatorOrchestrationService} LocatorOrchestrationService
 */

/**
 * Formats a numeric fuel trim percentage with explicit sign.
 *
 * @param {number | null | undefined} value
 * @returns {string}
 */
function formatTrimPct(value) {
    if (typeof value !== "number" || !Number.isFinite(value)) {
        return "N/A";
    }
    const sign = value > 0 ? "+" : "";
    return `${sign}${value.toFixed(1)}%`;
}

/**
 * Checks whether a numeric trim falls outside `[minPct, maxPct]`.
 *
 * @param {number | null | undefined} value
 * @param {number} minPct
 * @param {number} maxPct
 * @returns {boolean}
 */
function isTrimOutsideSpec(value, minPct, maxPct) {
    return (
        typeof value === "number" && Number.isFinite(value) && (value < minPct || value > maxPct)
    );
}

/**
 * Exposer coordinating DOM events and dynamic rendering for the Locator workbench.
 * @class
 */
export class WorkbenchViewExposer {
    /**
     * Creates a new `WorkbenchViewExposer`.
     *
     * @param {LocatorOrchestrationService} service
     */
    constructor(service) {
        /** @type {LocatorOrchestrationService} */
        this.service = service;
        /** @type {number} */
        this.scopePhase = 0;
        /** @type {HTMLInputElement | null} */
        this.zoomSlider = null;
        /** @type {HTMLElement | null} */
        this.zoomPct = null;
        /** @type {string} */
        this.lastChatRenderKey = "";

        this.bindUI();
        this.observeThemeChanges();
        this.service.subscribe((state) => this.renderUI(state));
        this.startLoop();
    }

    /**
     * Observes `data-theme` attribute mutations on `document.documentElement`.
     *
     * @returns {void}
     */
    observeThemeChanges() {
        const syncTheme = () => {
            const next =
                document.documentElement.getAttribute(DATA_ATTRIBUTES.THEME) || THEMES.DARK;
            this.service.setTheme(next);
        };

        const observer = new MutationObserver((mutations) => {
            for (const m of mutations) {
                if (m.type === "attributes" && m.attributeName === DATA_ATTRIBUTES.THEME) {
                    syncTheme();
                    break;
                }
            }
        });
        observer.observe(document.documentElement, {
            attributes: true,
            attributeFilter: [DATA_ATTRIBUTES.THEME],
        });
        window.addEventListener(CUSTOM_EVENTS.THEME_CHANGED, syncTheme);
    }

    /**
     * Binds static and delegated DOM event listeners.
     *
     * @returns {void}
     */
    bindUI() {
        const archSelect = /** @type {HTMLSelectElement | null} */ (
            document.getElementById("archetype-select")
        );
        if (archSelect) {
            archSelect.addEventListener("change", (e) => {
                const target = /** @type {HTMLSelectElement} */ (e.target);
                this.service.changeArchetype(target.value).catch(() => undefined);
            });
        }

        const schematicSelect = /** @type {HTMLSelectElement | null} */ (
            document.getElementById("schematic-select")
        );
        if (schematicSelect) {
            schematicSelect.addEventListener("change", (e) => {
                const target = /** @type {HTMLSelectElement} */ (e.target);
                this.service.selectSchematic(target.value).catch(() => undefined);
            });
        }

        for (const btn of document.querySelectorAll("#layer-pills .loc-layer-btn")) {
            const htmlBtn = /** @type {HTMLElement} */ (btn);
            htmlBtn.addEventListener("click", () => {
                this.service.toggleLayer(Number(htmlBtn.dataset.layer));
            });
        }

        for (const btn of document.querySelectorAll("#view-mode-group .loc-seg-btn")) {
            const htmlBtn = /** @type {HTMLElement} */ (btn);
            htmlBtn.addEventListener("click", () => {
                const view = /** @type {ViewMode} */ (htmlBtn.dataset.view || VIEW_MODES.THREE_D);
                this.service.setViewMode(view);
            });
        }

        const btnSmoke = document.getElementById("btn-smoke");
        if (btnSmoke) {
            btnSmoke.addEventListener("click", () => this.service.toggleSmokeTest());
        }

        const btnExplode = document.getElementById("btn-explode");
        if (btnExplode) {
            btnExplode.addEventListener("click", () => this.service.toggleExplode());
        }

        const btnXray = document.getElementById("btn-xray");
        if (btnXray) {
            btnXray.addEventListener("click", () => this.service.toggleXray());
        }

        for (const btn of document.querySelectorAll("#register-group .loc-seg-btn")) {
            const htmlBtn = /** @type {HTMLElement} */ (btn);
            htmlBtn.addEventListener("click", () => {
                const reg = /** @type {LanguageRegister} */ (
                    htmlBtn.dataset.register || REGISTERS.PLAIN
                );
                this.service.setRegister(reg);
            });
        }

        const smokeModesEl = document.getElementById("smoke-modes");
        if (smokeModesEl) {
            smokeModesEl.addEventListener("click", (e) => {
                const target = /** @type {HTMLElement | null} */ (e.target);
                const btn = target?.closest(".loc-psi-btn");
                if (btn && /** @type {HTMLElement} */ (btn).dataset.smokeMode) {
                    this.service.setSmokeMode(
                        /** @type {HTMLElement} */ (btn).dataset.smokeMode || "",
                    );
                }
            });
        }

        for (const face of document.querySelectorAll(".loc-vc-face")) {
            const htmlFace = /** @type {HTMLElement} */ (face);
            htmlFace.addEventListener("click", () => {
                this.service.snapCamera(htmlFace.dataset.snap || CAMERA_PRESETS.ISO);
            });
        }

        const packSelect = /** @type {HTMLSelectElement | null} */ (
            document.getElementById("pack-select")
        );
        if (packSelect) {
            packSelect.addEventListener("change", () => {
                this.service.setPack(packSelect.value).catch(() => undefined);
            });
        }

        const btnProj = document.getElementById("btn-proj");
        if (btnProj) {
            btnProj.addEventListener("click", () => this.service.toggleProjection());
        }

        const btnResetCam = document.getElementById("btn-reset-cam");
        if (btnResetCam) {
            btnResetCam.addEventListener("click", () => {
                this.service.snapCamera(CAMERA_PRESETS.ISO);
            });
        }

        this.zoomSlider = /** @type {HTMLInputElement | null} */ (
            document.getElementById("zoom-slider")
        );
        this.zoomPct = document.getElementById("zoom-pct");
        if (this.zoomSlider) {
            this.zoomSlider.addEventListener("input", () => {
                if (!this.zoomSlider) {
                    return;
                }
                const label = this.service.setZoomPercent(Number(this.zoomSlider.value));
                if (this.zoomPct) {
                    this.zoomPct.textContent = label;
                }
            });
        }

        const btnZoomIn = document.getElementById("btn-zoom-in");
        if (btnZoomIn) {
            btnZoomIn.addEventListener("click", () => this.service.applyZoom(1.18));
        }

        const btnZoomOut = document.getElementById("btn-zoom-out");
        if (btnZoomOut) {
            btnZoomOut.addEventListener("click", () => this.service.applyZoom(1 / 1.18));
        }

        const suspectList = document.getElementById("suspect-list");
        if (suspectList) {
            suspectList.addEventListener("click", (e) => {
                const target = /** @type {HTMLElement | null} */ (e.target);
                const item = target?.closest(".loc-suspect-item");
                if (item && /** @type {HTMLElement} */ (item).dataset.suspect) {
                    this.service.selectPart(
                        /** @type {HTMLElement} */ (item).dataset.suspect || "",
                        true,
                    );
                }
            });
        }

        const hudSmokeBtn = document.getElementById("hud-smoke-btn");
        if (hudSmokeBtn) {
            hudSmokeBtn.addEventListener("click", () => this.service.toggleSmokeTest());
        }

        for (const btn of document.querySelectorAll("#island-tabs .loc-tab-btn")) {
            const htmlBtn = /** @type {HTMLElement} */ (btn);
            htmlBtn.addEventListener("click", () => {
                const tab = /** @type {IslandTab} */ (htmlBtn.dataset.tab || ISLAND_TABS.PROBE);
                this.service.setTab(tab);
            });
        }

        const pinTableBody = document.querySelector("#pin-table tbody");
        if (pinTableBody) {
            pinTableBody.addEventListener("click", (e) => {
                const target = /** @type {HTMLElement | null} */ (e.target);
                const row = target?.closest("tr[data-wire]");
                if (row && /** @type {HTMLElement} */ (row).dataset.wire) {
                    this.service.selectWire(/** @type {HTMLElement} */ (row).dataset.wire || "");
                }
            });
        }

        const faultPills = document.getElementById("fault-pills");
        if (faultPills) {
            faultPills.addEventListener("click", (e) => {
                const target = /** @type {HTMLElement | null} */ (e.target);
                const btn = target?.closest(".loc-fault-pill");
                if (btn && /** @type {HTMLElement} */ (btn).dataset.fault) {
                    this.service.setFault(
                        /** @type {HTMLElement} */ (btn).dataset.fault || DEFAULT_FAULT_KEY,
                    );
                }
            });
        }

        const btnTakeControl = document.getElementById("btn-take-control");
        if (btnTakeControl) {
            btnTakeControl.addEventListener("click", () => {
                this.service.takeManualControl();
            });
        }
    }

    /**
     * Renders the dynamic Ranked Suspect Checklist from `plan.suspects`.
     *
     * @param {RankedLocatorPlan | null} plan
     * @param {WorkbenchState} state
     * @returns {void}
     */
    renderSuspectChecklist(plan, state) {
        const listEl = document.getElementById("suspect-list");
        if (!listEl) {
            return;
        }
        const isTech = state.register === REGISTERS.TECH;
        const suspects = plan && Array.isArray(plan.suspects) ? plan.suspects : [];

        listEl.textContent = "";
        for (const s of suspects) {
            const btn = document.createElement("button");
            btn.type = "button";
            btn.className = `loc-suspect-item${s.node_id === state.selectedPart ? " active" : ""}`;
            btn.dataset.suspect = s.node_id;

            const rankSpan = document.createElement("span");
            rankSpan.className = "loc-suspect-rank mono";
            rankSpan.textContent = `#${s.rank}`;

            const metaSpan = document.createElement("span");
            metaSpan.className = "loc-suspect-meta";

            const rowSpan = document.createElement("span");
            rowSpan.className = "loc-suspect-row";

            const nameSpan = document.createElement("span");
            nameSpan.className = "loc-suspect-name";
            nameSpan.textContent = isTech
                ? s.title_technical || s.title_plain
                : s.title_plain || s.title_technical;

            const probSpan = document.createElement("span");
            probSpan.className = "loc-suspect-prob mono";
            probSpan.textContent = `${s.share_pct}%`;

            rowSpan.appendChild(nameSpan);
            rowSpan.appendChild(probSpan);

            const descSpan = document.createElement("span");
            descSpan.className = "loc-suspect-desc";
            descSpan.textContent = isTech
                ? s.rationale_technical || s.rationale_plain
                : s.rationale_plain || s.rationale_technical;

            metaSpan.appendChild(rowSpan);
            metaSpan.appendChild(descSpan);
            btn.appendChild(rankSpan);
            btn.appendChild(metaSpan);
            listEl.appendChild(btn);
        }
    }

    /**
     * Renders the dynamic Connector Pinout table from active schematic or plan pinouts.
     *
     * @param {WorkbenchState} state
     * @returns {void}
     */
    renderPinoutTable(state) {
        const tbody = document.querySelector("#pin-table tbody");
        if (!tbody) {
            return;
        }
        const isTech = state.register === REGISTERS.TECH;
        const pinouts = this.service.getActivePinouts();

        tbody.textContent = "";
        for (const row of pinouts) {
            const tr = document.createElement("tr");
            tr.dataset.wire = row.wire_id;
            if (row.wire_id === state.selectedWire) {
                tr.classList.add("active");
            }

            const tdPin = document.createElement("td");
            tdPin.className = "mono";
            tdPin.textContent = row.pin_number;

            const tdCircuit = document.createElement("td");
            tdCircuit.textContent = isTech
                ? row.circuit_technical || row.circuit_plain
                : row.circuit_plain || row.circuit_technical;

            const tdWire = document.createElement("td");
            const swatch = document.createElement("span");
            swatch.className = "loc-wire-swatch";
            swatch.style.background = row.swatch_color || "var(--text-3)";
            const wireLabel = document.createElement("span");
            wireLabel.textContent = row.wire_color;
            tdWire.appendChild(swatch);
            tdWire.appendChild(wireLabel);

            const tdLive = document.createElement("td");
            tdLive.className = "mono";
            tdLive.textContent = row.live_label;

            tr.appendChild(tdPin);
            tr.appendChild(tdCircuit);
            tr.appendChild(tdWire);
            tr.appendChild(tdLive);
            tbody.appendChild(tr);
        }
    }

    /**
     * Renders dynamic What-If Fault buttons and observed impact guidance from active fault models.
     *
     * @param {WorkbenchState} state
     * @returns {void}
     */
    renderFaultPanel(state) {
        const pillsEl = document.getElementById("fault-pills");
        const guidanceEl = document.getElementById("fault-guidance");
        const targetEl = document.getElementById("fault-target-label");
        const regEl = document.getElementById("fault-register-tag");
        const isTech = state.register === REGISTERS.TECH;

        if (regEl) {
            regEl.textContent = isTech ? "Shop Tech" : "Plain English";
        }
        if (targetEl) {
            targetEl.textContent = this.service.getWireLabel(state.selectedWire);
        }

        const models = this.service.getActiveFaultModels();
        if (pillsEl) {
            pillsEl.textContent = "";
            for (const m of models) {
                const btn = document.createElement("button");
                btn.type = "button";
                btn.className = "loc-fault-pill";
                btn.dataset.fault = m.key;
                if (m.key === state.activeFault) {
                    const activeClass =
                        m.key === DEFAULT_FAULT_KEY ? "active-normal" : "active-fault";
                    btn.classList.add(activeClass);
                }

                const titleSpan = document.createElement("span");
                titleSpan.textContent = isTech
                    ? m.label_technical || m.label_plain
                    : m.label_plain || m.label_technical;

                const subSpan = document.createElement("span");
                subSpan.className = "loc-fp-sub";
                subSpan.textContent = m.badge || m.status_label || "";

                btn.appendChild(titleSpan);
                btn.appendChild(subSpan);
                pillsEl.appendChild(btn);
            }
        }

        const activeFault = this.service.getActiveFaultModel();
        if (guidanceEl) {
            guidanceEl.textContent = "";
            if (activeFault) {
                const step = document.createElement("div");
                const isFault = this.service.isFaultActive();
                step.className = `loc-guidance-step${isFault ? " fault" : ""}`;
                step.textContent = isTech
                    ? activeFault.guidance_technical || activeFault.guidance_plain || ""
                    : activeFault.guidance_plain || activeFault.guidance_technical || "";
                guidanceEl.appendChild(step);
            }
        }
    }

    /**
     * Renders honest Normal vs. Actual telemetry in both the Left Island summary
     * and Right Island inline spec bar. Never displays fake numbers when no
     * session is attached.
     *
     * @param {RankedLocatorPlan | null} plan
     * @param {WorkbenchState} state
     * @returns {void}
     */
    renderMetrics(plan, state) {
        const isTech = state.register === REGISTERS.TECH;
        /** @type {SessionMetricsSpec | null} */
        const metrics = plan?.metrics || null;
        const attached = Boolean(metrics?.attached);
        const minSpec =
            metrics && typeof metrics.normal_min_pct === "number" ? metrics.normal_min_pct : -5;
        const maxSpec =
            metrics && typeof metrics.normal_max_pct === "number" ? metrics.normal_max_pct : 5;

        const idleLbl = document.getElementById("metric-idle-lbl");
        const cruiseLbl = document.getElementById("metric-cruise-lbl");
        const idleVal = document.getElementById("metric-idle-val");
        const cruiseVal = document.getElementById("metric-cruise-val");

        if (idleLbl) {
            idleLbl.textContent = isTech ? "Idle STFT" : "Idle Short-Term Fuel Trim";
        }
        if (cruiseLbl) {
            cruiseLbl.textContent = isTech ? "Cruise STFT" : "Cruise Short-Term Fuel Trim";
        }

        if (idleVal) {
            if (!attached || !metrics) {
                idleVal.textContent = "No session attached";
                idleVal.className = "loc-summary-metric-val";
            } else {
                idleVal.textContent = formatTrimPct(metrics.idle_trim_pct);
                const anom = isTrimOutsideSpec(metrics.idle_trim_pct, minSpec, maxSpec);
                idleVal.className = `loc-summary-metric-val mono${anom ? " anomaly" : ""}`;
            }
        }

        if (cruiseVal) {
            if (!attached || !metrics) {
                cruiseVal.textContent = "No session attached";
                cruiseVal.className = "loc-summary-metric-val";
            } else {
                cruiseVal.textContent = formatTrimPct(metrics.cruise_trim_pct);
                const anom = isTrimOutsideSpec(metrics.cruise_trim_pct, minSpec, maxSpec);
                cruiseVal.className = `loc-summary-metric-val mono${anom ? " anomaly" : ""}`;
            }
        }

        // Right Island: Normal vs. Actual Inline Spec Bar
        const specMetricName = document.getElementById("spec-metric-name");
        const specRangeLabel = document.getElementById("spec-range-label");
        const specActualVal = document.getElementById("spec-actual-val");
        const specBand = document.getElementById("spec-normal-band");
        const specMarker = document.getElementById("spec-marker");
        const specMin = document.getElementById("spec-min-lbl");
        const specMid = document.getElementById("spec-mid-lbl");
        const specMax = document.getElementById("spec-max-lbl");

        const selectedNode = this.service.getSelectedNode();
        const rangeText = selectedNode?.probe?.normal_range_label || `${minSpec}% to +${maxSpec}%`;

        if (specMetricName) {
            if (attached) {
                specMetricName.textContent = isTech ? "Idle STFT" : "Idle Short-Term Fuel Trim";
            } else {
                specMetricName.textContent = isTech ? "Session Telemetry" : "Attached Session";
            }
        }
        if (specRangeLabel) {
            const cleanRange = rangeText.replace(/^Normal:\s*/i, "");
            specRangeLabel.textContent = isTech ? `Spec: ${cleanRange}` : `Normal: ${cleanRange}`;
        }

        const scaleMin = -25;
        const scaleMax = 25;
        const span = scaleMax - scaleMin;
        const bandLeft = Math.max(0, Math.min(100, ((minSpec - scaleMin) / span) * 100));
        const bandWidth = Math.max(4, Math.min(100 - bandLeft, ((maxSpec - minSpec) / span) * 100));

        if (specBand) {
            specBand.style.left = `${bandLeft.toFixed(1)}%`;
            specBand.style.width = `${bandWidth.toFixed(1)}%`;
        }
        if (specMin) {
            specMin.textContent = `${scaleMin}%`;
        }
        if (specMid) {
            specMid.textContent = "0%";
        }
        if (specMax) {
            specMax.textContent = `+${scaleMax}%`;
        }

        if (
            !attached ||
            !metrics ||
            typeof metrics.idle_trim_pct !== "number" ||
            !Number.isFinite(metrics.idle_trim_pct)
        ) {
            if (specActualVal) {
                specActualVal.textContent = "No session attached";
                specActualVal.className = "loc-spec-actual-val";
            }
            if (specMarker) {
                specMarker.style.display = "none";
            }
        } else {
            const val = metrics.idle_trim_pct;
            const outside = isTrimOutsideSpec(val, minSpec, maxSpec);
            const pct = Math.max(2, Math.min(98, ((val - scaleMin) / span) * 100));
            if (specActualVal) {
                specActualVal.textContent = formatTrimPct(val);
                specActualVal.className = `loc-spec-actual-val mono${outside ? " anomaly" : ""}`;
            }
            if (specMarker) {
                specMarker.style.display = "block";
                specMarker.style.left = `${pct.toFixed(1)}%`;
                const markerClass = outside ? STATUS_CODES.ANOMALY : STATUS_CODES.OK;
                specMarker.className = `loc-spec-marker ${markerClass}`;
            }
        }
    }

    /**
     * Renders dynamic Smoke Test controls and safe-pressure guidance from `sceneSpec.smoke_profiles`.
     *
     * @param {WorkbenchState} state
     * @returns {void}
     */
    renderSmokeControls(state) {
        const isTech = state.register === REGISTERS.TECH;
        const profile = this.service.getActiveSmokeProfile();
        const isDanger = Boolean(profile?.is_danger);
        let bannerText = "";
        if (profile) {
            bannerText = isTech
                ? profile.banner_technical || profile.banner_plain
                : profile.banner_plain || profile.banner_technical;
        }

        const banner = document.getElementById("smoke-banner");
        const bannerDot = document.getElementById("smoke-banner-dot");
        const bannerTextEl = document.getElementById("smoke-banner-text");
        if (banner) {
            banner.classList.toggle("visible", state.smokeTest && Boolean(bannerText));
            banner.classList.toggle("evap-danger", isDanger);
        }
        if (bannerDot) {
            const dotClass = isDanger ? SIGNAL_CLASSES.FAULT : SIGNAL_CLASSES.WARN;
            bannerDot.className = `loc-status-dot ${dotClass}`;
        }
        if (bannerTextEl) {
            bannerTextEl.textContent = bannerText;
        }

        const smokePanel = document.getElementById("smoke-panel");
        const smokeModes = document.getElementById("smoke-modes");
        const smokePanelText = document.getElementById("smoke-panel-text");
        const smokeBtn = document.getElementById("hud-smoke-btn");
        const smokeStatus = document.getElementById("hud-smoke-status");

        if (smokePanel) {
            smokePanel.classList.toggle(STATUS_CODES.DANGER, state.smokeTest && isDanger);
        }
        if (smokeModes) {
            smokeModes.classList.toggle("visible", state.smokeTest);
        }
        if (smokePanelText) {
            smokePanelText.textContent = bannerText;
        }
        if (smokeBtn) {
            smokeBtn.textContent = state.smokeTest ? "Stop Smoke" : "Start Smoke";
            smokeBtn.classList.toggle("running", state.smokeTest);
        }
        if (smokeStatus) {
            smokeStatus.textContent = state.smokeTest ? "Active" : "Standby";
        }

        const availableProfiles = this.service.sceneSpec?.smoke_profiles || {};
        for (const btn of document.querySelectorAll("#smoke-modes .loc-psi-btn")) {
            const htmlBtn = /** @type {HTMLElement} */ (btn);
            const modeKey = htmlBtn.dataset.smokeMode || "";
            const hasProfile = Object.hasOwn(availableProfiles, modeKey);
            htmlBtn.style.display =
                Object.keys(availableProfiles).length === 0 || hasProfile ? "flex" : "none";
            htmlBtn.classList.toggle("active", modeKey === state.smokeMode);
            for (const span of htmlBtn.querySelectorAll("[data-plain][data-tech]")) {
                const htmlSpan = /** @type {HTMLElement} */ (span);
                htmlSpan.textContent = isTech
                    ? htmlSpan.dataset.tech || ""
                    : htmlSpan.dataset.plain || "";
            }
        }
    }

    /**
     * Synchronizes the full workbench DOM with canonical state.
     *
     * @param {WorkbenchState} state
     * @returns {void}
     */
    renderUI(state) {
        const isTech = state.register === REGISTERS.TECH;
        const plan = this.service.plan;
        const sceneSpec = this.service.sceneSpec;
        const faultModel = this.service.getActiveFaultModel();
        const isFaultActive = this.service.isFaultActive();

        // 1. Archetype select & viewport context label
        const archSelect = /** @type {HTMLSelectElement | null} */ (
            document.getElementById("archetype-select")
        );
        const viewportLabel = document.getElementById("viewport-label");
        if (archSelect) {
            for (const opt of Array.from(archSelect.options)) {
                if (opt.dataset.plain && opt.dataset.tech) {
                    opt.textContent = isTech ? opt.dataset.tech : opt.dataset.plain;
                }
            }
            if (archSelect.value !== state.archetype) {
                archSelect.value = state.archetype;
            }
        }
        if (viewportLabel && sceneSpec) {
            viewportLabel.textContent = isTech
                ? sceneSpec.label_technical || sceneSpec.label_plain
                : sceneSpec.label_plain || sceneSpec.label_technical;
        }

        // 2. Top status pill & finding urgency
        const topDot = document.getElementById("top-status-dot");
        const topText = document.getElementById("top-status-text");
        const urgencyDot = document.getElementById("finding-urgency-dot");
        const urgencyText = document.getElementById("finding-urgency");
        const planStatusLabel = plan?.status_label || (state.loading ? "Loading" : "Reference");
        const planDot = this.service.getStatusDotClass(plan?.status_code);

        if (topDot && topText) {
            topDot.className = "loc-status-dot";
            if (isFaultActive && faultModel) {
                topDot.classList.add(this.service.getStatusDotClass(faultModel.status_code));
                topText.textContent =
                    faultModel.status_label || faultModel.badge || planStatusLabel;
            } else {
                topDot.classList.add(planDot);
                topText.textContent = planStatusLabel;
            }
        }
        if (urgencyDot) {
            urgencyDot.className = `loc-status-dot ${planDot}`;
        }
        if (urgencyText) {
            urgencyText.textContent = planStatusLabel;
        }

        // 3. Layer toggles
        for (const btn of document.querySelectorAll("#layer-pills .loc-layer-btn")) {
            const htmlBtn = /** @type {HTMLElement} */ (btn);
            htmlBtn.classList.toggle("active", state.layers.has(Number(htmlBtn.dataset.layer)));
        }
        const layerCount = document.getElementById("layer-count-tag");
        if (layerCount) {
            layerCount.textContent = `${state.layers.size} of ${TOTAL_LAYER_COUNT} shown`;
        }

        // 4. View mode panes
        for (const btn of document.querySelectorAll("#view-mode-group .loc-seg-btn")) {
            const htmlBtn = /** @type {HTMLElement} */ (btn);
            htmlBtn.classList.toggle("active", htmlBtn.dataset.view === state.viewMode);
        }
        const centerIsland = document.getElementById("center-island");
        const pane3d = document.getElementById("pane-3d");
        const pane2d = document.getElementById("schematic-pane");
        if (centerIsland) {
            centerIsland.classList.toggle("split-mode", state.viewMode === VIEW_MODES.SPLIT);
        }
        if (pane3d) {
            pane3d.classList.toggle("hidden", state.viewMode === VIEW_MODES.TWO_D);
        }
        if (pane2d) {
            pane2d.classList.toggle("hidden", state.viewMode === VIEW_MODES.THREE_D);
        }

        // 5. Tools & Register
        const btnSmoke = document.getElementById("btn-smoke");
        const btnExplode = document.getElementById("btn-explode");
        const btnXray = document.getElementById("btn-xray");
        if (btnSmoke) {
            btnSmoke.classList.toggle("active-signal", state.smokeTest);
        }
        if (btnExplode) {
            btnExplode.classList.toggle("active", state.explode);
        }
        if (btnXray) {
            btnXray.classList.toggle("active", state.xray);
        }

        const projBtn = document.getElementById("btn-proj");
        if (projBtn) {
            if (state.projection === PROJECTIONS.PERSP) {
                projBtn.textContent = isTech ? "Persp" : "Perspective";
            } else {
                projBtn.textContent = isTech ? "Ortho" : "Flat";
            }
            projBtn.classList.toggle("active", state.projection === PROJECTIONS.ORTHO);
        }

        for (const btn of document.querySelectorAll("#register-group .loc-seg-btn")) {
            const htmlBtn = /** @type {HTMLElement} */ (btn);
            htmlBtn.classList.toggle("active", htmlBtn.dataset.register === state.register);
        }

        // 6. What VEDA Found Summary (100% API-driven)
        const headlineEl = document.getElementById("summary-headline");
        const bodyEl = document.getElementById("summary-body");
        const codeTagEl = document.getElementById("suspect-code-tag");
        if (headlineEl) {
            if (state.error) {
                headlineEl.textContent = state.error;
            } else if (plan) {
                headlineEl.textContent = isTech
                    ? plan.headline_technical || plan.headline_plain
                    : plan.headline_plain || plan.headline_technical;
            } else {
                headlineEl.textContent = "";
            }
        }
        if (bodyEl) {
            if (plan) {
                bodyEl.textContent = isTech
                    ? plan.summary_technical || plan.summary_plain
                    : plan.summary_plain || plan.summary_technical;
            } else {
                bodyEl.textContent = "";
            }
        }
        if (codeTagEl) {
            codeTagEl.textContent = planStatusLabel;
        }

        // 7. Honest Metrics, Suspect Checklist, Smoke Controls
        this.renderMetrics(plan, state);
        this.renderSuspectChecklist(plan, state);
        this.renderSmokeControls(state);

        // 8. 2D Schematic Header, Circuit Selector & Legend register sync
        this.renderSchematicControls(state);
        for (const el of document.querySelectorAll("#schematic-legend [data-plain][data-tech]")) {
            const htmlEl = /** @type {HTMLElement} */ (el);
            htmlEl.textContent = isTech ? htmlEl.dataset.tech || "" : htmlEl.dataset.plain || "";
        }

        // 9. Right Island Tabs
        for (const btn of document.querySelectorAll("#island-tabs .loc-tab-btn")) {
            const htmlBtn = /** @type {HTMLElement} */ (btn);
            htmlBtn.classList.toggle("active", htmlBtn.dataset.tab === state.activeTab);
        }
        for (const panel of document.querySelectorAll(".loc-tab-panel")) {
            panel.classList.toggle("active", panel.id === `panel-${state.activeTab}`);
        }

        // 10. Probe & Pinout Card
        const selectedNode = this.service.getSelectedNode();
        const selectedSuspect = this.service.getSelectedSuspect();
        const inspTitle = document.getElementById("insp-title");
        const inspDesc = document.getElementById("insp-desc");
        const inspBadge = document.getElementById("insp-badge");
        const inspBadgeDot = document.getElementById("insp-badge-dot");
        const inspBadgeText = document.getElementById("insp-badge-text");

        if (inspTitle) {
            const rankPrefix = selectedSuspect ? `#${selectedSuspect.rank} ` : "";
            let nodeLabel = "";
            if (selectedNode) {
                nodeLabel = isTech
                    ? selectedNode.label_technical || selectedNode.label_plain
                    : selectedNode.label_plain || selectedNode.label_technical;
            }
            inspTitle.textContent = `${rankPrefix}${nodeLabel}`.trim();
        }
        if (inspDesc) {
            if (selectedNode) {
                const baseSummary = isTech
                    ? selectedNode.summary_technical || selectedNode.summary_plain
                    : selectedNode.summary_plain || selectedNode.summary_technical;
                const extras = [];
                if (selectedNode.connector_id) {
                    extras.push(`Connector: ${selectedNode.connector_id}`);
                }
                if (selectedNode.access_note && selectedNode.access_note !== baseSummary) {
                    extras.push(`Access: ${selectedNode.access_note}`);
                }
                inspDesc.textContent =
                    extras.length > 0 ? `${baseSummary} ${extras.join(" | ")}` : baseSummary;
            } else {
                inspDesc.textContent = "";
            }
        }
        if (inspBadge && inspBadgeDot && inspBadgeText) {
            inspBadge.classList.remove(STATUS_CODES.FAULT, STATUS_CODES.WARN);
            inspBadgeDot.className = "loc-status-dot";
            if (isFaultActive && faultModel) {
                const badgeClass =
                    faultModel.status_code === STATUS_CODES.WARN
                        ? STATUS_CODES.WARN
                        : STATUS_CODES.FAULT;
                inspBadge.classList.add(badgeClass);
                inspBadgeDot.classList.add(this.service.getStatusDotClass(faultModel.status_code));
                inspBadgeText.textContent = faultModel.badge || faultModel.status_label || "Fault";
            } else {
                inspBadgeDot.classList.add(planDot);
                inspBadgeText.textContent = planStatusLabel;
            }
        }

        // Multimeter Reference
        const lblKoeo = document.getElementById("lbl-koeo");
        const lblKoer = document.getElementById("lbl-koer");
        const lblOhms = document.getElementById("lbl-ohms");
        if (lblKoeo) {
            lblKoeo.textContent = isTech ? "KOEO" : "Key On, Off";
        }
        if (lblKoer) {
            lblKoer.textContent = isTech ? "KOER" : "Running";
        }
        if (lblOhms) {
            lblOhms.textContent = isTech ? "Key-Off Ohms" : "Resistance";
        }

        const circuitTag = document.getElementById("insp-circuit-tag");
        if (circuitTag) {
            circuitTag.textContent = this.service.getWireLabel(state.selectedWire);
        }

        const probe = selectedNode?.probe;
        const valKoeo = document.getElementById("val-koeo");
        const valKoer = document.getElementById("val-koer");
        const valOhms = document.getElementById("val-ohms");
        if (valKoeo) {
            valKoeo.textContent = probe?.koeo_expected || "";
            valKoeo.className = `loc-meter-val mono${isFaultActive ? " fault" : ""}`;
        }
        if (valKoer) {
            valKoer.textContent = probe?.koer_expected || "";
            valKoer.className = `loc-meter-val mono${isFaultActive ? " fault" : ""}`;
        }
        if (valOhms) {
            valOhms.textContent = probe?.resistance_key_off || "";
            valOhms.className = `loc-meter-val mono${isFaultActive ? " fault" : ""}`;
        }

        const pinTableTitle = document.getElementById("pin-table-title");
        const activeMeta = this.service.getActiveSchematicMeta();
        if (pinTableTitle) {
            const packConnector = this.service.getActivePackConnectorId();
            if (packConnector) {
                pinTableTitle.textContent = `${packConnector} Connector Pinout`;
            } else if (activeMeta) {
                const connectorPlain =
                    "connector_plain" in activeMeta && activeMeta.connector_plain
                        ? activeMeta.connector_plain
                        : activeMeta.title_plain;
                const connectorTech =
                    "connector_technical" in activeMeta && activeMeta.connector_technical
                        ? activeMeta.connector_technical
                        : activeMeta.title_technical;
                pinTableTitle.textContent = isTech
                    ? connectorTech || connectorPlain
                    : connectorPlain || connectorTech;
            } else if (pinTableTitle.dataset.plain && pinTableTitle.dataset.tech) {
                pinTableTitle.textContent = isTech
                    ? pinTableTitle.dataset.tech
                    : pinTableTitle.dataset.plain;
            }
        }

        this.renderPinoutTable(state);
        this.renderFaultPanel(state);
        this.renderAgentControlPill(state);
        this.renderPackProvenance(plan, state);
    }

    /**
     * Renders the active Tier-1 Data Pack provenance pill, syncs `#pack-select`,
     * and applies mode-matched smoke guidance.
     *
     * @param {RankedLocatorPlan | null} plan
     * @param {WorkbenchState} state
     * @returns {void}
     */
    renderPackProvenance(plan, state) {
        const pillEl = document.getElementById("pack-provenance-pill");
        const packSelect = /** @type {HTMLSelectElement | null} */ (
            document.getElementById("pack-select")
        );
        const activePack = plan?.active_pack;
        if (packSelect) {
            const targetVal = state.packId || activePack?.id || "none";
            if (packSelect.value !== targetVal) {
                packSelect.value = targetVal;
            }
        }
        if (pillEl) {
            if (activePack?.name) {
                pillEl.textContent = activePack.version
                    ? `Pack: ${activePack.name} v${activePack.version}`
                    : `Pack: ${activePack.name}`;
                pillEl.style.display = "";
            } else if (state.packId && state.packId !== "none") {
                pillEl.textContent = "Pack has no entries for this archetype";
                pillEl.style.display = "";
            } else {
                pillEl.textContent = "";
                pillEl.style.display = "none";
            }
        }
        const smokeTextEl = document.getElementById("smoke-panel-text");
        const guide = plan?.smoke_guide;
        if (smokeTextEl && guide?.hookup_point && guide.mode === state.smokeMode) {
            const parts = [
                `[${guide.mode.toUpperCase()}] Hookup: ${guide.hookup_point} (max ${guide.pressure_psi} psi)`,
            ];
            if (Array.isArray(guide.blockoff_points) && guide.blockoff_points.length > 0) {
                parts.push(`Block off: ${guide.blockoff_points.join(", ")}`);
            }
            if (Array.isArray(guide.known_leak_points) && guide.known_leak_points.length > 0) {
                parts.push(`Common leaks: ${guide.known_leak_points.join(", ")}`);
            }
            if (guide.notes) {
                parts.push(guide.notes);
            }
            smokeTextEl.textContent = parts.join(" | ");
        }
    }

    /**
     * Renders the calm matte Agent Controlling View pill inside `#pane-3d`.
     *
     * @param {WorkbenchState} state
     * @returns {void}
     */
    renderAgentControlPill(state) {
        const pillEl = document.getElementById("agent-control-pill");
        const noteEl = document.getElementById("agent-control-note");
        if (pillEl) {
            pillEl.classList.toggle("visible", Boolean(state.agentControlling));
        }
        if (noteEl) {
            noteEl.textContent = state.agentNote || "Agent Controlling View";
        }
    }

    /**
     * Renders the 2D schematic dropdown catalog and active schematic header title.
     *
     * @param {WorkbenchState} state
     * @returns {void}
     */
    renderSchematicControls(state) {
        const isTech = state.register === REGISTERS.TECH;
        const catalog = this.service.getSchematicCatalog();
        const selectEl = /** @type {HTMLSelectElement | null} */ (
            document.getElementById("schematic-select")
        );

        if (selectEl && catalog.length > 0) {
            const needsRebuild =
                selectEl.options.length !== catalog.length ||
                catalog.some((item, idx) => selectEl.options[idx]?.value !== item.slug);
            if (needsRebuild) {
                selectEl.textContent = "";
                for (const item of catalog) {
                    const opt = document.createElement("option");
                    opt.value = item.slug;
                    opt.textContent = isTech
                        ? item.title_technical || item.title_plain
                        : item.title_plain || item.title_technical;
                    selectEl.appendChild(opt);
                }
            } else {
                for (let i = 0; i < catalog.length; i++) {
                    const item = catalog[i];
                    const opt = selectEl.options[i];
                    if (opt) {
                        opt.textContent = isTech
                            ? item.title_technical || item.title_plain
                            : item.title_plain || item.title_technical;
                    }
                }
            }
            if (selectEl.value !== state.activeSchematic) {
                selectEl.value = state.activeSchematic;
            }
        }

        const schematicTitle = document.getElementById("schematic-title-text");
        const activeMeta = this.service.getActiveSchematicMeta();
        if (schematicTitle) {
            if (activeMeta) {
                schematicTitle.textContent = isTech
                    ? activeMeta.title_technical || activeMeta.title_plain
                    : activeMeta.title_plain || activeMeta.title_technical;
            } else if (schematicTitle.dataset.plain && schematicTitle.dataset.tech) {
                schematicTitle.textContent = isTech
                    ? schematicTitle.dataset.tech
                    : schematicTitle.dataset.plain;
            }
        }
    }

    /**
     * Updates the mini-oscilloscope SVG trace via `LocatorOrchestrationService`.
     *
     * @returns {void}
     */
    updateMiniScope() {
        this.scopePhase += 0.085;
        const trace = document.getElementById("scope-trace");
        if (!trace) {
            return;
        }

        const wave = this.service.getMiniScopeWaveform(this.scopePhase);
        trace.setAttribute("stroke", wave.stroke);
        trace.setAttribute("d", wave.pathData);

        const modeLbl = document.getElementById("scope-mode-label");
        const peakEl = document.getElementById("scope-peak");
        const minEl = document.getElementById("scope-min");
        const freqEl = document.getElementById("scope-freq");
        if (modeLbl) {
            modeLbl.textContent = wave.modeLabel;
        }
        if (peakEl) {
            peakEl.textContent = wave.peak;
        }
        if (minEl) {
            minEl.textContent = wave.min;
        }
        if (freqEl) {
            freqEl.textContent = wave.freq;
        }
    }

    /**
     * Starts the `requestAnimationFrame` render loop syncing 3D scene,
     * live 20%-400% zoom slider, and mini-oscilloscope trace.
     *
     * @returns {void}
     */
    startLoop() {
        /**
         * @param {number} now
         */
        const tick = (now) => {
            const frame = this.service.stepAndRenderFrame(now);
            if (this.zoomSlider && document.activeElement !== this.zoomSlider) {
                if (Number(this.zoomSlider.value) !== frame.zoomPercent) {
                    this.zoomSlider.value = String(frame.zoomPercent);
                    if (this.zoomPct) {
                        this.zoomPct.textContent = frame.zoomLabel;
                    }
                }
            }
            this.updateMiniScope();
            requestAnimationFrame(tick);
        };
        requestAnimationFrame(tick);
    }
}
