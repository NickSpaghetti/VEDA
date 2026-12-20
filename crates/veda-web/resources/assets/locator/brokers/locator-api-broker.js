/**
 * @fileoverview HTTP broker for the Engine and Wiring Locator plugin API.
 */

import { API_ENDPOINTS } from "../models/locator-models.js";

/**
 * @typedef {import("../models/locator-models.js").ArchetypeSceneSpec} ArchetypeSceneSpec
 * @typedef {import("../models/locator-models.js").RankedLocatorPlan} RankedLocatorPlan
 */

/**
 * Broker wrapping `fetch` calls to the Engine and Wiring Locator REST endpoints.
 * @class
 */
export class LocatorApiBroker {
    /**
     * Creates a new `LocatorApiBroker`.
     *
     * @param {string} [baseUrl=API_ENDPOINTS.BASE]
     * @param {typeof fetch} [fetchImpl]
     */
    constructor(baseUrl = API_ENDPOINTS.BASE, fetchImpl) {
        /** @type {string} */
        this.baseUrl = baseUrl.replace(/\/+$/, "");
        /** @type {typeof fetch} */
        this.fetchImpl = fetchImpl || globalThis.fetch.bind(globalThis);
    }

    /**
     * Fetches the data-driven 3D scene specification for an engine archetype.
     *
     * @param {string} slug
     * @returns {Promise<ArchetypeSceneSpec>}
     */
    async fetchArchetypeScene(slug) {
        const encodedSlug = encodeURIComponent(String(slug || "").trim());
        const url = `${this.baseUrl}${API_ENDPOINTS.ARCHETYPES}/${encodedSlug}`;
        const response = await this.fetchImpl(url, {
            headers: { Accept: "application/json" },
        });
        if (!response.ok) {
            throw new Error(`Failed to load archetype scene (${response.status})`);
        }
        return /** @type {Promise<ArchetypeSceneSpec>} */ (response.json());
    }

    /**
     * Fetches the ranked diagnostic locator plan for an optional session and archetype.
     *
     * @param {string} sessionId
     * @param {string} archetypeSlug
     * @returns {Promise<RankedLocatorPlan>}
     */
    async fetchLocatorPlan(sessionId, archetypeSlug) {
        const params = new URLSearchParams();
        if (sessionId && String(sessionId).trim().length > 0) {
            params.set(API_ENDPOINTS.QUERY_SESSION, String(sessionId).trim());
        }
        if (archetypeSlug && String(archetypeSlug).trim().length > 0) {
            params.set(API_ENDPOINTS.QUERY_ARCHETYPE, String(archetypeSlug).trim());
        }
        const query = params.toString();
        const planPath = `${this.baseUrl}${API_ENDPOINTS.PLAN}`;
        const url = query ? `${planPath}?${query}` : planPath;
        const response = await this.fetchImpl(url, {
            headers: { Accept: "application/json" },
        });
        if (!response.ok) {
            throw new Error(`Failed to load locator plan (${response.status})`);
        }
        return /** @type {Promise<RankedLocatorPlan>} */ (response.json());
    }
}
