#![forbid(unsafe_code)]

//! Laravel Rust hypermedia web application for VEDA vehicle diagnostics.
//!
//! Imports [`veda_core`] directly for in-process `.TC` and `.CSV` parsing,
//! deterministic telemetry analysis, and open-standard exports (CSV, JSON,
//! ASAM MDF4). Browser routes follow Carson Gross's hypermedia API design:
//! HTML pages, Jinja templates, and redirect-after-POST forms with no
//! general-purpose JSON CRUD API for the UI.

pub mod blobs;
pub mod charts;
pub mod handlers;
pub mod inspector;
pub mod realtime;
pub mod settings;
pub mod telemetry;
pub mod testing;

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel::routing::Router;

#[doc(inline)]
pub use blobs::{BlobError, BlobStore, MAX_BLOB_BYTES, StoredBlob};

laravel::db::migrations!(fn migrations = "database/migrations");

fn web_routes(route: &mut Router) {
    route.get("/health", handlers::health);
    route.get("/assets/uplot.min.js", handlers::asset_uplot_js);
    route.get("/assets/uplot.min.css", handlers::asset_uplot_css);
    route.get("/assets/htmx.min.js", handlers::asset_htmx_js);
    route.get("/", handlers::home);
    route.get("/vehicles", handlers::vehicles_index);
    route.post("/vehicles", handlers::vehicles_store);
    route.get("/sessions/new", handlers::sessions_new);
    route.post("/sessions", handlers::sessions_store);
    route.get("/sessions/{id}", handlers::sessions_show);
    route.get("/sessions/{id}/series", handlers::sessions_series);
    route.get("/sessions/{id}/bins", handlers::sessions_bins);
    route.get("/sessions/{id}/sidebar", handlers::sessions_sidebar);
    route.get("/sessions/{id}/export/{format}", handlers::sessions_export);
    route.get("/reports/{token}", handlers::reports_show);
    route.get("/reports/{token}/sidebar", handlers::reports_sidebar);
    route.get("/ws/sessions/{id}/reports", handlers::ws_session_reports);
    route.get("/inspector", inspector::inspector_index);
    route.get("/inspector/preset/{name}", inspector::inspector_preset);
    route.post("/inspector/inspect", inspector::inspector_inspect);
    route.post("/inspector/build", inspector::inspector_build);
    route.get("/sessions/{id}/inspector", inspector::session_inspector);
    route.get(
        "/sessions/{id}/inspector/slice",
        inspector::session_inspector_slice,
    );
    route.get("/settings", settings::settings_index);
    route.post("/settings", settings::settings_update);
}

fn data_api_routes(route: &mut Router) {
    route.get("/v1/health", handlers::api_v1_health);
    route.post("/v1/sessions", handlers::api_v1_sessions_store);
    route.post("/v1/sessions/{id}/reports", handlers::api_v1_reports_store);
    route.get(
        "/v1/sessions/{id}/analysis",
        handlers::api_v1_sessions_analysis,
    );
    route.get(
        "/v1/sessions/{id}/export/{format}",
        handlers::sessions_export,
    );
}

/// Builds the configured VEDA Laravel Rust [`ApplicationBuilder`].
pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(migrations())
        .with_views(|views, _| {
            views.namespace("veda", laravel::embed!("resources/views"));
        })
        .with_routing(|routing, _| {
            routing.web(web_routes).api(data_api_routes);
        })
}
