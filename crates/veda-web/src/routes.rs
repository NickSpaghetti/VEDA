//! Canonical route paths, view template names, and environment variable keys.
//!
//! Shared across router registration, redirects, handlers, and integration tests.

/// View template namespace and canonical template identifiers.
pub mod views {
    /// Embedded view namespace registered on the Laravel application.
    pub const NAMESPACE: &str = "veda";
    /// Session library home page.
    pub const HOME: &str = "veda::home";
    /// Vehicle management index page.
    pub const VEHICLES_INDEX: &str = "veda::vehicles.index";
    /// Vehicle detail, Build Profile, and Known-Good Baseline page.
    pub const VEHICLES_SHOW: &str = "veda::vehicles.show";
    /// New session upload page.
    pub const SESSIONS_NEW: &str = "veda::sessions.new";
    /// Interactive session workbench and shared report page.
    pub const SESSIONS_SHOW: &str = "veda::sessions.show";
    /// Session vs. Known-Good Baseline drift comparison page.
    pub const SESSIONS_COMPARE_BASELINE: &str = "veda::sessions.compare_baseline";
    /// HTMX fuel-trim bins fragment.
    pub const SESSIONS_BINS: &str = "veda::sessions._bins";
    /// HTMX workbench sidebar fragment.
    pub const SESSIONS_SIDEBAR: &str = "veda::sessions._sidebar";
    /// Binary Inspector playground and session inspector page.
    pub const INSPECTOR_INDEX: &str = "veda::inspector.index";
    /// Live OBD-II and UDS telemetry streaming dashboard page.
    pub const LIVE_INDEX: &str = "veda::live.index";
    /// Application settings and opt-in plugins page.
    pub const SETTINGS_INDEX: &str = "veda::settings.index";
    /// Unified filterable plugins list fragment for `/settings#sec-plugins`.
    pub const SETTINGS_PLUGINS_LIST: &str = "veda::settings._plugins_list";
    /// Single compact RuneLite-style plugin row fragment.
    pub const SETTINGS_PLUGIN_ROW: &str = "veda::settings._plugin_row";
    /// Single-source-of-truth focused plugin configuration partial shared by `/settings` and Right Tool Rail.
    pub const SETTINGS_PLUGIN_CONFIG: &str = "veda::settings._plugin_config";
    /// Diagnostic sensor and pattern glossary guide page.
    pub const GUIDE_INDEX: &str = "veda::guide.index";
    /// Right tool rail dynamic buttons fragment.
    pub const TOOLS_RAIL: &str = "veda::tools._rail";
    /// Left sidebar dynamic plugin pages fragment.
    pub const TOOLS_NAV_PLUGINS: &str = "veda::tools._nav_plugins";
    /// Declarative plugin UI panel body fragment rendered from `veda_core::plugin_ui::Panel`.
    pub const TOOLS_PLUGIN_PANEL: &str = "veda::tools._plugin_panel";
    /// Full-page plugin view rendered inside the unified app shell.
    pub const PLUGIN_PAGE_SHOW: &str = "veda::plugins.page";
    /// Right tool rail native DTC Lookup panel fragment.
    pub const TOOLS_DTC_LOOKUP: &str = "veda::tools._dtc_lookup";
    /// Right tool rail native automotive unit calculators fragment.
    pub const TOOLS_CALCULATORS: &str = "veda::tools._calculators";
    /// Right tool rail compact Engine and Wiring Locator drawer fragment.
    pub const TOOLS_ENGINE_LOCATOR_PANEL: &str = "veda::tools._engine_locator_panel";
    /// Right tool rail global page-aware Diagnostic Agent Chat fragment.
    pub const TOOLS_DIAGNOSTIC_CHAT: &str = "veda::tools._diagnostic_chat";
    /// Full-page Engine and Wiring Locator workbench.
    pub const LOCATOR_WORKBENCH: &str = "veda::locator.workbench";
    /// Command palette Quick Jump dialog results fragment.
    pub const TOOLS_QUICK_JUMP: &str = "veda::tools._quick_jump";
}

/// Process environment variable keys read by `veda-web`.
pub mod env_keys {
    /// Runtime environment name such as `production`, `local`, or `testing`.
    pub const APP_ENV: &str = "APP_ENV";
    /// Testing environment marker value.
    pub const APP_ENV_TESTING: &str = "testing";
    /// Application secret key used to key HMAC-SHA256 VIN fingerprints.
    pub const APP_KEY: &str = "APP_KEY";
    /// Directory storing content-addressed telemetry blobs.
    pub const VEDA_BLOB_DIR: &str = "VEDA_BLOB_DIR";
    /// OpenTelemetry OTLP exporter endpoint.
    pub const OTEL_EXPORTER_OTLP_ENDPOINT: &str = "OTEL_EXPORTER_OTLP_ENDPOINT";
    /// OpenTelemetry service name override.
    pub const OTEL_SERVICE_NAME: &str = "OTEL_SERVICE_NAME";
}

/// Browser HTML, HTMX, WebSocket, and static asset routes.
pub mod web {
    /// Liveness health endpoint.
    pub const HEALTH: &str = "/health";
    /// Embedded uPlot JS asset.
    pub const ASSET_UPLOT_JS: &str = "/assets/uplot.min.js";
    /// Embedded uPlot CSS asset.
    pub const ASSET_UPLOT_CSS: &str = "/assets/uplot.min.css";
    /// Embedded HTMX JS asset.
    pub const ASSET_HTMX_JS: &str = "/assets/htmx.min.js";
    /// Embedded Engine and Wiring Locator ES module asset prefix.
    pub const ASSET_LOCATOR_MODULE: &str = "/assets/locator/{*path}";
    /// Embedded pre-compressed Three.js ES module asset.
    pub const ASSET_THREE_JS: &str = "/assets/vendor/three.module.min.js";
    /// Plugin API route returning a declarative 3D engine archetype spec.
    pub const API_LOCATOR_ARCHETYPE: &str = "/api/v1/plugins/engine-locator/archetypes/{slug}";
    /// Plugin API route returning a deterministic ranked locator plan.
    pub const API_LOCATOR_PLAN: &str = "/api/v1/plugins/engine-locator/plan";
    /// Plugin API route listing all clean-room 2D schematic summaries.
    pub const API_LOCATOR_SCHEMATICS: &str = "/api/v1/plugins/engine-locator/schematics";
    /// Plugin API route returning one rendered pure-Rust 2D schematic and metadata.
    pub const API_LOCATOR_SCHEMATIC: &str = "/api/v1/plugins/engine-locator/schematics/{slug}";
    /// Plugin SSE stream pushing live validated locator directives to the workbench.
    pub const API_LOCATOR_EVENTS: &str = "/api/v1/plugins/engine-locator/events";
    /// Plugin API route accepting validated locator directives from MCP or agents.
    pub const API_LOCATOR_DIRECTIVES: &str = "/api/v1/plugins/engine-locator/directives";
    /// Embedded Ice-Cyan VFD SVG browser favicon and brand mark.
    pub const FAVICON_SVG: &str = "/favicon.svg";
    /// Embedded 32x32 Ice-Cyan VFD PNG browser favicon.
    pub const FAVICON_PNG: &str = "/favicon.png";
    /// Home session library route.
    pub const HOME: &str = "/";
    /// Vehicles list and store route.
    pub const VEHICLES: &str = "/vehicles";
    /// Single vehicle Build Profile and Known-Good Baseline route pattern.
    pub const VEHICLE_SHOW: &str = "/vehicles/{id}";
    /// Vehicle Build Profile SCD Type 2 save route pattern.
    pub const VEHICLE_PROFILE: &str = "/vehicles/{id}/profile";
    /// New session upload form route.
    pub const SESSIONS_NEW: &str = "/sessions/new";
    /// Session upload POST route.
    pub const SESSIONS: &str = "/sessions";
    /// Session detail route pattern.
    pub const SESSION_SHOW: &str = "/sessions/{id}";
    /// Pin session as vehicle's Known-Good Baseline route pattern.
    pub const SESSION_BASELINE: &str = "/sessions/{id}/baseline";
    /// Compare session against vehicle's Known-Good Baseline route pattern.
    pub const SESSION_COMPARE_BASELINE: &str = "/sessions/{id}/compare-baseline";
    /// Session series JSON route pattern.
    pub const SESSION_SERIES: &str = "/sessions/{id}/series";
    /// Session fuel-trim bins HTMX route pattern.
    pub const SESSION_BINS: &str = "/sessions/{id}/bins";
    /// Session sidebar HTMX route pattern.
    pub const SESSION_SIDEBAR: &str = "/sessions/{id}/sidebar";
    /// Session DTC code-to-graph evaluation route pattern.
    pub const SESSION_DTC: &str = "/sessions/{id}/dtc";
    /// Generic OBD-II autocomplete suggestion route.
    pub const DTC_SUGGEST: &str = "/dtc/suggest";
    /// Session open-standard export route pattern.
    pub const SESSION_EXPORT: &str = "/sessions/{id}/export/{format}";
    /// Shared report view route pattern.
    pub const REPORT_SHOW: &str = "/reports/{token}";
    /// Shared report sidebar HTMX route pattern.
    pub const REPORT_SIDEBAR: &str = "/reports/{token}/sidebar";
    /// Shared report DTC code-to-graph evaluation route pattern.
    pub const REPORT_DTC: &str = "/reports/{token}/dtc";
    /// Live report broadcast WebSocket route pattern.
    pub const WS_SESSION_REPORTS: &str = "/ws/sessions/{id}/reports";
    /// Live OBD-II and UDS telemetry streaming dashboard page.
    pub const LIVE: &str = "/live";
    /// Start a live OBD-II, UDS, or replay capture session.
    pub const LIVE_START: &str = "/live/start";
    /// Stop the active live capture and save its CSV into the session library.
    pub const LIVE_STOP: &str = "/live/stop";
    /// Current live capture status JSON endpoint.
    pub const LIVE_STATUS: &str = "/live/status";
    /// Run a live OBD-II and UDS DTC scan and recommend a generic capture preset.
    /// Guided live DTC scan and preset recommender endpoint.
    pub const LIVE_SCAN: &str = "/live/scan";
    /// Ad-hoc live Mode 01 PID or UDS Mode 22 DID probe endpoint.
    pub const LIVE_PROBE: &str = "/live/probe";
    /// Save a completed pending live capture with custom title and vehicle assignment.
    pub const LIVE_SAVE: &str = "/live/save";
    /// Download the completed pending live capture CSV.
    pub const LIVE_DOWNLOAD: &str = "/live/download";
    /// Server-Sent Events stream pushing live telemetry frames to uPlot.
    pub const LIVE_EVENTS: &str = "/live/events";
    /// Binary Inspector playground route.
    pub const INSPECTOR: &str = "/inspector";
    /// Binary Inspector preset route pattern.
    pub const INSPECTOR_PRESET: &str = "/inspector/preset/{name}";
    /// Binary Inspector synthetic fault draft route pattern.
    pub const INSPECTOR_FAULT: &str = "/inspector/fault/{code}";
    /// Binary Inspector inspect POST route.
    pub const INSPECTOR_INSPECT: &str = "/inspector/inspect";
    /// Binary Inspector build POST route.
    pub const INSPECTOR_BUILD: &str = "/inspector/build";
    /// Binary Inspector one-click open-in-workbench POST route.
    pub const INSPECTOR_OPEN_WORKBENCH: &str = "/inspector/open-in-workbench";
    /// Session Binary Inspector route pattern.
    pub const SESSION_INSPECTOR: &str = "/sessions/{id}/inspector";
    /// Session Binary Inspector chunk slice route pattern.
    pub const SESSION_INSPECTOR_SLICE: &str = "/sessions/{id}/inspector/slice";
    /// Application settings route.
    pub const SETTINGS: &str = "/settings";
    /// HTMX fragment returning the filterable plugin list for `/settings#sec-plugins`.
    pub const SETTINGS_PLUGINS_LIST: &str = "/settings/plugins/list";
    /// HTMX fragment returning one plugin's unified configuration partial.
    pub const SETTINGS_PLUGIN_PANEL: &str = "/settings/plugins/{plugin_id}/panel";
    /// Toggle a plugin's enabled state.
    pub const SETTINGS_PLUGIN_TOGGLE: &str = "/settings/plugins/{plugin_id}/toggle";
    /// Save or rotate an AEAD-encrypted plugin API key.
    pub const SETTINGS_PLUGIN_SECRET: &str = "/settings/plugins/{plugin_id}/secret";
    /// Save non-secret plugin configuration fields.
    pub const SETTINGS_PLUGIN_CONFIG: &str = "/settings/plugins/{plugin_id}/config";
    /// Clear a stored encrypted plugin API key.
    pub const SETTINGS_PLUGIN_SECRET_CLEAR: &str = "/settings/plugins/{plugin_id}/secret/clear";
    /// Install a Tier-1 declarative TOML Data Pack via multipart upload.
    pub const SETTINGS_PLUGIN_INSTALL_PACK: &str = "/settings/plugins/install-pack";
    /// Install a Tier-2 sandboxed `.wasm` plugin + manifest via multipart upload.
    pub const SETTINGS_PLUGIN_INSTALL_WASM: &str = "/settings/plugins/install-wasm";
    /// Uninstall a user-installed BYOP plugin or Data Pack.
    pub const SETTINGS_PLUGIN_UNINSTALL: &str = "/settings/plugins/{plugin_id}/uninstall";
    /// Application settings redirect after save.
    pub const SETTINGS_SAVED: &str = "/settings?saved=1";
    /// Diagnostic guides & sensor glossary route.
    pub const GUIDES: &str = "/guides";
    /// Legacy singular alias for `/guides`.
    pub const GUIDE: &str = "/guide";
    /// Inline sensor glossary JSON lookup route for `GET /guides/sensor?channel=...`.
    pub const GUIDE_SENSOR: &str = "/guides/sensor";
    /// Right tool rail dynamic buttons route.
    pub const TOOLS_RAIL: &str = "/tools/rail";
    /// Left sidebar dynamic plugin pages route.
    pub const TOOLS_NAV_PLUGINS: &str = "/tools/nav-plugins";
    /// Tier-2 WASM plugin Right Tool Rail panel render route.
    pub const PLUGIN_PANEL_SHOW: &str = "/plugins/{plugin_id}/panels/{panel_id}";
    /// Tier-2 WASM plugin Right Tool Rail interactive action route.
    pub const PLUGIN_PANEL_ACTION: &str = "/plugins/{plugin_id}/panels/{panel_id}/action";
    /// Tier-2 WASM plugin full page render route.
    pub const PLUGIN_PAGE_SHOW: &str = "/p/{plugin_id}/{page_slug}";
    /// Tier-2 WASM plugin full page interactive action route.
    pub const PLUGIN_PAGE_ACTION: &str = "/p/{plugin_id}/{page_slug}/action";
    /// Host hook accepting streaming multipart `DiagnoseLog` uploads for `kingpro-setup-wizard`.
    pub const KINGPRO_IMPORT_DIAGNOSELOG: &str = "/plugins/kingpro-setup-wizard/import-diagnoselog";
    /// Host hook pulling the newest `DiagnoseLog` from a USB-connected Android phone via ADB.
    pub const KINGPRO_PULL_DIAGNOSELOG_ADB: &str =
        "/plugins/kingpro-setup-wizard/pull-diagnoselog-adb";
    /// Host hook probing `KingPro` dongle identity (`21 03`) and firmware (`21 05`).
    pub const KINGPRO_PROBE_FIRMWARE: &str = "/plugins/kingpro-setup-wizard/probe-firmware";
    /// Host hook running a live vehicle sanity check over `KingPro` raw CAN.
    pub const KINGPRO_LIVE_CHECK: &str = "/plugins/kingpro-setup-wizard/live-check";
    /// Right tool rail native DTC Lookup panel route.
    pub const TOOLS_DTC_LOOKUP: &str = "/tools/dtc-lookup";
    /// Right tool rail native unit calculators panel route.
    pub const TOOLS_CALCULATORS: &str = "/tools/calculators";
    /// Right tool rail compact Engine and Wiring Locator session panel route.
    pub const TOOLS_ENGINE_LOCATOR_PANEL: &str = "/tools/engine-locator/panel";
    /// Right tool rail global page-aware Diagnostic Agent Chat panel route.
    pub const TOOLS_DIAGNOSTIC_CHAT: &str = "/tools/diagnostic-chat";
    /// Right tool rail global page-aware Diagnostic Agent Chat send endpoint.
    pub const TOOLS_DIAGNOSTIC_CHAT_SEND: &str = "/tools/diagnostic-chat/send";
    /// Model auto-discovery endpoint querying `GET {base_url}/models` for Diagnostic Agent Chat.
    pub const TOOLS_DIAGNOSTIC_CHAT_MODELS: &str = "/tools/diagnostic-chat/models";
    /// Local loopback harness auto-detection endpoint for Ollama, LM Studio, llama.cpp, and vLLM.
    pub const TOOLS_DIAGNOSTIC_CHAT_DETECT_LOCAL: &str = "/tools/diagnostic-chat/detect-local";
    /// Command palette Quick Jump search route.
    pub const TOOLS_QUICK_JUMP: &str = "/tools/quick-jump";

    /// Builds the concrete `/sessions/{id}` detail URL.
    #[must_use]
    pub fn session_url(id: &str) -> String {
        format!("/sessions/{id}")
    }

    /// Builds the concrete `/sessions/{id}/series` URL.
    #[must_use]
    pub fn session_series_url(id: &str) -> String {
        format!("/sessions/{id}/series")
    }

    /// Builds the concrete `/sessions/{id}/bins` URL.
    #[must_use]
    pub fn session_bins_url(id: &str) -> String {
        format!("/sessions/{id}/bins")
    }

    /// Builds the concrete `/sessions/{id}/sidebar` URL.
    #[must_use]
    pub fn session_sidebar_url(id: &str) -> String {
        format!("/sessions/{id}/sidebar")
    }

    /// Builds the concrete `/sessions/{id}/dtc` filter URL.
    #[must_use]
    pub fn session_dtc_url(id: &str) -> String {
        format!("/sessions/{id}/dtc")
    }

    /// Builds the concrete `/sessions/{id}/export/{format}` URL.
    #[must_use]
    pub fn session_export_url(id: &str, format: &str) -> String {
        format!("/sessions/{id}/export/{format}")
    }

    /// Builds the concrete `/sessions/{id}/inspector` URL.
    #[must_use]
    pub fn session_inspector_url(id: &str) -> String {
        format!("/sessions/{id}/inspector")
    }

    /// Builds the concrete `/sessions/{id}/inspector/slice` URL.
    #[must_use]
    pub fn session_inspector_slice_url(id: &str) -> String {
        format!("/sessions/{id}/inspector/slice")
    }

    /// Builds the concrete `/reports/{token}` shared report URL.
    #[must_use]
    pub fn report_url(token: &str) -> String {
        format!("/reports/{token}")
    }

    /// Builds the concrete `/reports/{token}/sidebar` URL.
    #[must_use]
    pub fn report_sidebar_url(token: &str) -> String {
        format!("/reports/{token}/sidebar")
    }

    /// Builds the concrete `/reports/{token}/dtc` filter URL.
    #[must_use]
    pub fn report_dtc_url(token: &str) -> String {
        format!("/reports/{token}/dtc")
    }
}

/// Versioned `/api/v1/*` data API route patterns mounted under `/api`.
pub mod api_v1 {
    /// Mounted pattern for `GET /api/v1/health`.
    pub const HEALTH_MOUNT: &str = "/v1/health";
    /// Mounted pattern for `POST /api/v1/sessions`.
    pub const SESSIONS_MOUNT: &str = "/v1/sessions";
    /// Mounted pattern for `POST /api/v1/sessions/{id}/reports`.
    pub const SESSION_REPORTS_MOUNT: &str = "/v1/sessions/{id}/reports";
    /// Mounted pattern for `GET /api/v1/sessions/{id}/analysis`.
    pub const SESSION_ANALYSIS_MOUNT: &str = "/v1/sessions/{id}/analysis";
    /// Mounted pattern for `GET /api/v1/sessions/{id}/export/{format}`.
    pub const SESSION_EXPORT_MOUNT: &str = "/v1/sessions/{id}/export/{format}";
    /// Mounted pattern for `POST /api/v1/plugins/engine-locator/directives`.
    pub const LOCATOR_DIRECTIVES_MOUNT: &str = "/v1/plugins/engine-locator/directives";

    /// Full path for `GET /api/v1/health`.
    pub const HEALTH: &str = "/api/v1/health";
    /// Full path for `POST /api/v1/sessions`.
    pub const SESSIONS: &str = "/api/v1/sessions";

    /// Builds `POST /api/v1/sessions/{id}/reports`.
    #[must_use]
    pub fn session_reports_url(id: &str) -> String {
        format!("/api/v1/sessions/{id}/reports")
    }

    /// Builds `GET /api/v1/sessions/{id}/analysis`.
    #[must_use]
    pub fn session_analysis_url(id: &str) -> String {
        format!("/api/v1/sessions/{id}/analysis")
    }

    /// Builds `GET /api/v1/sessions/{id}/export/{format}`.
    #[must_use]
    pub fn session_export_url(id: &str, format: &str) -> String {
        format!("/api/v1/sessions/{id}/export/{format}")
    }
}
