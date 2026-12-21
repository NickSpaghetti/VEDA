/**
 * @fileoverview Thin Server-Sent Events (SSE) broker subscribing to live
 * Engine and Wiring Locator directive streams. Zero business logic and zero DOM access.
 */

import { API_ENDPOINTS, SSE_EVENTS } from "../models/locator-models.js";

/**
 * @typedef {import("../models/locator-models.js").DirectiveBatchEvent} DirectiveBatchEvent
 */

/**
 * Broker wrapping `EventSource` for live locator camera and highlight directives.
 * @class
 */
export class RealtimeStreamBroker {
    /**
     * Creates a new `RealtimeStreamBroker`.
     *
     * @param {string} [eventsUrl=API_ENDPOINTS.EVENTS]
     * @param {typeof EventSource} [eventSourceCtor]
     */
    constructor(eventsUrl = API_ENDPOINTS.EVENTS, eventSourceCtor) {
        /** @type {string} */
        this.eventsUrl = eventsUrl;
        /** @type {typeof EventSource | undefined} */
        this.eventSourceCtor = eventSourceCtor || globalThis.EventSource;
        /** @type {EventSource | null} */
        this.eventSource = null;
    }

    /**
     * Builds the SSE endpoint URL with an optional `session` query parameter.
     *
     * @param {string} sessionId
     * @returns {string}
     */
    buildStreamUrl(sessionId) {
        const cleanSession = String(sessionId || "").trim();
        if (cleanSession.length === 0) {
            return this.eventsUrl;
        }
        const params = new URLSearchParams();
        params.set(API_ENDPOINTS.QUERY_SESSION, cleanSession);
        return `${this.eventsUrl}?${params.toString()}`;
    }

    /**
     * Connects to the SSE directive stream and forwards parsed `directive` events
     * to `onDirectiveBatch`.
     *
     * @param {string} sessionId
     * @param {(batch: DirectiveBatchEvent) => void} onDirectiveBatch
     * @returns {void}
     */
    connect(sessionId, onDirectiveBatch) {
        this.disconnect();
        if (typeof this.eventSourceCtor !== "function") {
            return;
        }

        const url = this.buildStreamUrl(sessionId);
        const source = new this.eventSourceCtor(url);
        source.addEventListener(SSE_EVENTS.DIRECTIVE, (event) => {
            const messageEvent = /** @type {MessageEvent} */ (event);
            if (!messageEvent || typeof messageEvent.data !== "string") {
                return;
            }
            try {
                const parsed = /** @type {DirectiveBatchEvent} */ (JSON.parse(messageEvent.data));
                if (
                    parsed &&
                    typeof parsed === "object" &&
                    typeof onDirectiveBatch === "function"
                ) {
                    onDirectiveBatch(parsed);
                }
            } catch {
                // Ignore malformed SSE directive frames.
            }
        });
        this.eventSource = source;
    }

    /**
     * Closes any active SSE connection.
     *
     * @returns {void}
     */
    disconnect() {
        if (this.eventSource) {
            this.eventSource.close();
            this.eventSource = null;
        }
    }
}
