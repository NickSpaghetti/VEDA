//! In-process WebSocket broadcast hub for live validated report refreshes.
//!
//! When an agent validates and publishes a [`veda_core::DiagnosticReport`] via
//! `POST /api/v1/sessions/{id}/reports`, [`publish_report_update`] broadcasts a
//! lightweight notification carrying the target `session_id`, `share_token`,
//! urgency label, and `share_url`. Connected WebSocket clients receive a
//! Hypermedia HTMX trigger payload so the browser swaps `#sidebar-body` in
//! place without resetting live `uPlot` zoom or pinned crosshairs.

use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

use tokio::sync::broadcast;
use veda_core::locator::LocatorDirective;

/// Live update event emitted whenever a validated report is persisted.
#[derive(Debug, Clone)]
pub struct ReportPublishedEvent {
    /// Target diagnostic session public identifier with the `ses_` prefix.
    pub session_id: String,
    /// Opaque read-only share token for `/reports/{token}`.
    pub share_token: String,
    /// Explicit urgency label: `Info`, `Monitor`, `Service soon`, or `Stop driving`.
    pub urgency_label: String,
    /// CSS urgency modifier: `info`, `monitor`, `service_soon`, or `stop_driving`.
    pub urgency_code: String,
}

static REPORT_HUB: OnceLock<broadcast::Sender<ReportPublishedEvent>> = OnceLock::new();

fn hub() -> &'static broadcast::Sender<ReportPublishedEvent> {
    REPORT_HUB.get_or_init(|| {
        let (tx, _rx) = broadcast::channel(64);
        tx
    })
}

/// Broadcasts a newly validated report event to all connected WebSocket listeners.
pub fn publish_report_update(event: ReportPublishedEvent) {
    let _ = hub().send(event);
}

/// Subscribes to live validated report update events.
#[must_use]
pub fn subscribe_report_updates() -> broadcast::Receiver<ReportPublishedEvent> {
    hub().subscribe()
}

/// Live camera and highlight directive batch pushed to connected locator clients.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocatorDirectiveEvent {
    /// Optional target session public ID; `None` broadcasts to standalone views.
    pub session_id: Option<String>,
    /// Validated UI directives to apply in the 3D and 2D workbench.
    pub directives: Vec<LocatorDirective>,
    /// Optional concise note describing why the agent moved the view.
    pub note: Option<String>,
    /// Origin label such as `mcp` or `chat`.
    pub source: String,
}

static LOCATOR_HUB: OnceLock<broadcast::Sender<LocatorDirectiveEvent>> = OnceLock::new();

fn locator_hub() -> &'static broadcast::Sender<LocatorDirectiveEvent> {
    LOCATOR_HUB.get_or_init(|| {
        let (tx, _rx) = broadcast::channel(64);
        tx
    })
}

/// Broadcasts validated locator directives to connected SSE workbench clients.
#[must_use]
pub fn publish_locator_directives(event: LocatorDirectiveEvent) -> usize {
    locator_hub().send(event).unwrap_or(0)
}

/// Subscribes to live locator directive SSE events.
#[must_use]
pub fn subscribe_locator_directives() -> broadcast::Receiver<LocatorDirectiveEvent> {
    locator_hub().subscribe()
}
