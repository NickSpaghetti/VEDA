//! In-process WebSocket broadcast hub for live validated report refreshes.
//!
//! When an agent validates and publishes a [`veda_core::DiagnosticReport`] via
//! `POST /api/v1/sessions/{id}/reports`, [`publish_report_update`] broadcasts a
//! lightweight notification carrying the target `session_id`, `share_token`,
//! urgency label, and `share_url`. Connected WebSocket clients receive a
//! Hypermedia HTMX trigger payload so the browser swaps `#sidebar-body` in
//! place without resetting live `uPlot` zoom or pinned crosshairs.

use std::sync::OnceLock;

use tokio::sync::broadcast;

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
