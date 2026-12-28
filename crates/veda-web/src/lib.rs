#![forbid(unsafe_code)]

//! Laravel Rust hypermedia web application for VEDA vehicle diagnostics.
//!
//! Imports [`veda_core`] directly for in-process `.TC` and `.CSV` parsing,
//! deterministic telemetry analysis, and open-standard exports including CSV,
//! JSON, and ASAM MDF4. Browser routes follow Carson Gross's hypermedia API design:
//! HTML pages, Jinja templates, and redirect-after-POST forms with no
//! general-purpose JSON CRUD API for the UI.

pub mod blobs;
pub mod charts;
pub mod chat;
pub mod handlers;
pub mod inspector;
pub mod kingpro;
pub mod live;
pub mod locator;
pub mod plugins;
pub mod profiles;
pub mod public_id;
pub mod realtime;
pub mod routes;
pub mod schema;
pub mod secrets;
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
    use routes::web;
    route.get(web::HEALTH, handlers::health);
    route.get(web::ASSET_UPLOT_JS, handlers::asset_uplot_js);
    route.get(web::ASSET_UPLOT_CSS, handlers::asset_uplot_css);
    route.get(web::ASSET_HTMX_JS, handlers::asset_htmx_js);
    route.get(web::ASSET_LOCATOR_MODULE, locator::asset_locator_module);
    route.get(web::ASSET_THREE_JS, locator::asset_three_js);
    route.get(web::API_LOCATOR_ARCHETYPE, locator::api_locator_archetype);
    route.get(web::API_LOCATOR_PLAN, locator::api_locator_plan);
    route.get(web::API_LOCATOR_SCHEMATICS, locator::api_locator_schematics);
    route.get(web::API_LOCATOR_SCHEMATIC, locator::api_locator_schematic);
    route.get(web::API_LOCATOR_EVENTS, locator::api_locator_events);
    route.get(web::FAVICON_SVG, handlers::asset_favicon_svg);
    route.get(web::FAVICON_PNG, handlers::asset_favicon_png);
    route.get(web::HOME, handlers::home);
    route.get(web::VEHICLES, handlers::vehicles_index);
    route.post(web::VEHICLES, handlers::vehicles_store);
    route.get(web::VEHICLE_SHOW, profiles::vehicle_show);
    route.post(web::VEHICLE_PROFILE, profiles::vehicle_profile_store);
    route.get(web::SESSIONS_NEW, handlers::sessions_new);
    route.post(web::SESSIONS, handlers::sessions_store);
    route.get(web::SESSION_SHOW, handlers::sessions_show);
    route.post(web::SESSION_BASELINE, profiles::session_pin_baseline);
    route.get(
        web::SESSION_COMPARE_BASELINE,
        profiles::session_compare_baseline,
    );
    route.get(web::SESSION_SERIES, handlers::sessions_series);
    route.get(web::SESSION_BINS, handlers::sessions_bins);
    route.get(web::SESSION_SIDEBAR, handlers::sessions_sidebar);
    route.get(web::SESSION_DTC, handlers::sessions_dtc);
    route.get(web::DTC_SUGGEST, handlers::dtc_suggest);
    route.get(web::GUIDES, handlers::guide_index);
    route.get(web::GUIDE, handlers::guide_index);
    route.get(web::GUIDE_SENSOR, handlers::guide_sensor);
    plugin_and_tool_routes(route);
    route.get(web::SESSION_EXPORT, handlers::sessions_export);
    route.get(web::REPORT_SHOW, handlers::reports_show);
    route.get(web::REPORT_SIDEBAR, handlers::reports_sidebar);
    route.get(web::REPORT_DTC, handlers::reports_dtc);
    route.get(web::WS_SESSION_REPORTS, handlers::ws_session_reports);
    route.get(web::LIVE, live::live_index);
    route.post(web::LIVE_START, live::live_start);
    route.post(web::LIVE_STOP, live::live_stop);
    route.get(web::LIVE_STATUS, live::live_status);
    route.post(web::LIVE_SCAN, live::live_scan);
    route.post(web::LIVE_PROBE, live::live_probe);
    route.post(web::LIVE_SAVE, live::live_save);
    route.get(web::LIVE_DOWNLOAD, live::live_download);
    route.get(web::LIVE_EVENTS, live::live_events);
    route.get(web::INSPECTOR, inspector::inspector_index);
    route.get(web::INSPECTOR_PRESET, inspector::inspector_preset);
    route.get(web::INSPECTOR_FAULT, inspector::inspector_fault);
    route.post(web::INSPECTOR_INSPECT, inspector::inspector_inspect);
    route.post(web::INSPECTOR_BUILD, inspector::inspector_build);
    route.post(
        web::INSPECTOR_OPEN_WORKBENCH,
        inspector::inspector_open_in_workbench,
    );
    route.get(web::SESSION_INSPECTOR, inspector::session_inspector);
    route.get(
        web::SESSION_INSPECTOR_SLICE,
        inspector::session_inspector_slice,
    );
    route.get(web::SETTINGS, settings::settings_index);
    route.post(web::SETTINGS, settings::settings_update);
    route.get(web::SETTINGS_PLUGINS_LIST, plugins::plugin_list_fragment);
    route.get(web::SETTINGS_PLUGIN_PANEL, plugins::plugin_config_panel);
    route.post(web::SETTINGS_PLUGIN_TOGGLE, plugins::plugin_toggle);
    route.post(web::SETTINGS_PLUGIN_SECRET, plugins::plugin_save_secret);
    route.post(web::SETTINGS_PLUGIN_CONFIG, plugins::plugin_save_config);
    route.post(
        web::SETTINGS_PLUGIN_SECRET_CLEAR,
        plugins::plugin_clear_secret,
    );
    route.post(
        web::SETTINGS_PLUGIN_INSTALL_PACK,
        plugins::plugin_install_pack,
    );
    route.post(
        web::SETTINGS_PLUGIN_INSTALL_WASM,
        plugins::plugin_install_wasm,
    );
    route.post(web::SETTINGS_PLUGIN_UNINSTALL, plugins::plugin_uninstall);
}

fn plugin_and_tool_routes(route: &mut Router) {
    use routes::web;
    route.get(web::TOOLS_RAIL, plugins::tools_rail_fragment);
    route.get(web::TOOLS_NAV_PLUGINS, plugins::tools_nav_plugins_fragment);
    route.get(web::PLUGIN_PANEL_SHOW, plugins::plugin_panel_show);
    route.post(web::PLUGIN_PANEL_ACTION, plugins::plugin_panel_action);
    route.get(web::PLUGIN_PAGE_SHOW, plugins::plugin_page_show);
    route.post(web::PLUGIN_PAGE_ACTION, plugins::plugin_page_action);
    route.post(web::KINGPRO_IMPORT_DIAGNOSELOG, kingpro::import_diagnoselog);
    route.post(
        web::KINGPRO_PULL_DIAGNOSELOG_ADB,
        kingpro::pull_diagnoselog_adb,
    );
    route.post(
        web::KINGPRO_PROBE_FIRMWARE,
        kingpro::probe_firmware_endpoint,
    );
    route.post(web::KINGPRO_LIVE_CHECK, kingpro::live_check_endpoint);
    route.get(web::TOOLS_DTC_LOOKUP, handlers::tools_dtc_lookup);
    route.get(web::TOOLS_CALCULATORS, handlers::tools_calculators);
    route.get(
        web::TOOLS_ENGINE_LOCATOR_PANEL,
        locator::tools_engine_locator_panel,
    );
    route.get(
        web::TOOLS_DIAGNOSTIC_CHAT,
        chat::tools_diagnostic_chat_panel,
    );
    route.post(
        web::TOOLS_DIAGNOSTIC_CHAT_SEND,
        chat::tools_diagnostic_chat_send,
    );
    route.get(
        web::TOOLS_DIAGNOSTIC_CHAT_MODELS,
        chat::tools_diagnostic_chat_models,
    );
    route.get(
        web::TOOLS_DIAGNOSTIC_CHAT_DETECT_LOCAL,
        chat::tools_diagnostic_chat_detect_local,
    );
    route.get(web::TOOLS_QUICK_JUMP, handlers::tools_quick_jump);
}

fn data_api_routes(route: &mut Router) {
    use routes::api_v1;
    route.get(api_v1::HEALTH_MOUNT, handlers::api_v1_health);
    route.post(api_v1::SESSIONS_MOUNT, handlers::api_v1_sessions_store);
    route.post(
        api_v1::SESSION_REPORTS_MOUNT,
        handlers::api_v1_reports_store,
    );
    route.get(
        api_v1::SESSION_ANALYSIS_MOUNT,
        handlers::api_v1_sessions_analysis,
    );
    route.get(api_v1::SESSION_EXPORT_MOUNT, handlers::sessions_export);
    route.post(
        api_v1::LOCATOR_DIRECTIVES_MOUNT,
        locator::api_locator_directives,
    );
}

/// Builds the configured VEDA Laravel Rust [`ApplicationBuilder`].
pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(migrations())
        .with_views(|views, _| {
            views.namespace(routes::views::NAMESPACE, laravel::embed!("resources/views"));
        })
        .with_routing(|routing, _| {
            routing.web(web_routes).api(data_api_routes);
        })
}
