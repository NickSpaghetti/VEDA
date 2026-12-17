//! Single-source-of-truth database table and column identifiers for `veda-web`.
//!
//! Shared across query builders, `Values::new().set(...)` inserts, and tests so
//! column or table renames are caught at compile time.

/// Common primary key column name across tables.
pub const ID: &str = "id";
/// Common prefixed `NanoID` public identifier column name.
pub const PUBLIC_ID: &str = "public_id";
/// Common creation timestamp column name across tables.
pub const CREATED_AT: &str = "created_at";
/// Common update timestamp column name across tables.
pub const UPDATED_AT: &str = "updated_at";

/// `vehicles` table schema constants.
pub mod vehicles {
    /// Table name.
    pub const TABLE: &str = "vehicles";
    /// Primary key column.
    pub const ID: &str = super::ID;
    /// Prefixed `NanoID` public identifier column with the `veh_` prefix.
    pub const PUBLIC_ID: &str = super::PUBLIC_ID;
    /// Display name column.
    pub const NAME: &str = "name";
    /// Manufacturer make column.
    pub const MAKE: &str = "make";
    /// Model name column.
    pub const MODEL: &str = "model";
    /// Model year column.
    pub const YEAR: &str = "year";
    /// Diagnostic protocol code column.
    pub const PROTOCOL: &str = "protocol";
    /// Free-form notes column.
    pub const NOTES: &str = "notes";
    /// Keyed HMAC-SHA256 VIN fingerprint column, never exported.
    pub const VIN_FINGERPRINT: &str = "vin_fingerprint";
    /// Masked 11-character VIN prefix column with the serial stripped.
    pub const VIN_PREFIX: &str = "vin_prefix";
    /// 3-character World Manufacturer Identifier column.
    pub const VIN_WMI: &str = "vin_wmi";
    /// Optional vehicle trim level column.
    pub const TRIM: &str = "trim";
    /// Optional engine aspiration column.
    pub const ASPIRATION: &str = "aspiration";
    /// Optional primary fuel type column.
    pub const FUEL_TYPE: &str = "fuel_type";
    /// Provenance of the VIN decode, either `offline_wmi` or a plugin ID.
    pub const VIN_DECODE_SOURCE: &str = "vin_decode_source";
    /// Creation timestamp column.
    pub const CREATED_AT: &str = super::CREATED_AT;
    /// Update timestamp column.
    pub const UPDATED_AT: &str = super::UPDATED_AT;
}

/// `telemetry_blobs` table schema constants.
pub mod telemetry_blobs {
    /// Table name.
    pub const TABLE: &str = "telemetry_blobs";
    /// Primary key column.
    pub const ID: &str = super::ID;
    /// Content-addressed SHA-256 hex digest column.
    pub const SHA256: &str = "sha256";
    /// Blob byte length column.
    pub const BYTE_SIZE: &str = "byte_size";
    /// Relative on-disk storage path column.
    pub const STORAGE_PATH: &str = "storage_path";
    /// Creation timestamp column.
    pub const CREATED_AT: &str = super::CREATED_AT;
    /// Update timestamp column.
    pub const UPDATED_AT: &str = super::UPDATED_AT;
}

/// `diagnostic_sessions` table schema constants.
pub mod diagnostic_sessions {
    /// Table name.
    pub const TABLE: &str = "diagnostic_sessions";
    /// Primary key column.
    pub const ID: &str = super::ID;
    /// Prefixed `NanoID` public identifier column with the `ses_` prefix.
    pub const PUBLIC_ID: &str = super::PUBLIC_ID;
    /// Optional foreign key to `vehicles.id`.
    pub const VEHICLE_ID: &str = "vehicle_id";
    /// Optional foreign key to `vehicle_build_profiles.id` stamped at ingest.
    pub const BUILD_PROFILE_ID: &str = "build_profile_id";
    /// Session display title column.
    pub const TITLE: &str = "title";
    /// Original sanitized upload filename column.
    pub const ORIGINAL_FILENAME: &str = "original_filename";
    /// Source recording format column: `tc` or `csv`.
    pub const SOURCE_FORMAT: &str = "source_format";
    /// Diagnostic protocol column.
    pub const PROTOCOL: &str = "protocol";
    /// Frame count column.
    pub const FRAME_COUNT: &str = "frame_count";
    /// Channel count column.
    pub const CHANNEL_COUNT: &str = "channel_count";
    /// Total recording duration in milliseconds column.
    pub const DURATION_MS: &str = "duration_ms";
    /// Foreign key to raw uploaded blob in `telemetry_blobs`.
    pub const RAW_BLOB_ID: &str = "raw_blob_id";
    /// Foreign key to normalized JSON blob in `telemetry_blobs`.
    pub const NORMALIZED_BLOB_ID: &str = "normalized_blob_id";
    /// Foreign key to deterministic analysis blob in `telemetry_blobs`.
    pub const ANALYSIS_BLOB_ID: &str = "analysis_blob_id";
    /// Creation timestamp column.
    pub const CREATED_AT: &str = super::CREATED_AT;
    /// Update timestamp column.
    pub const UPDATED_AT: &str = super::UPDATED_AT;
}

/// `diagnostic_reports` table schema constants.
pub mod diagnostic_reports {
    /// Table name.
    pub const TABLE: &str = "diagnostic_reports";
    /// Primary key column.
    pub const ID: &str = super::ID;
    /// Prefixed `NanoID` public identifier column with the `rpt_` prefix.
    pub const PUBLIC_ID: &str = super::PUBLIC_ID;
    /// Foreign key to `diagnostic_sessions.id`.
    pub const SESSION_ID: &str = "session_id";
    /// Foreign key to report JSON blob in `telemetry_blobs`.
    pub const REPORT_BLOB_ID: &str = "report_blob_id";
    /// Opaque public share token column.
    pub const SHARE_TOKEN: &str = "share_token";
    /// Report contract schema version column.
    pub const SCHEMA_VERSION: &str = "schema_version";
    /// Report urgency wire string column.
    pub const URGENCY: &str = "urgency";
    /// Count of findings in the report column.
    pub const FINDING_COUNT: &str = "finding_count";
    /// Default reading register column: `plain` or `technical`.
    pub const DEFAULT_REGISTER: &str = "default_register";
    /// Creation timestamp column.
    pub const CREATED_AT: &str = super::CREATED_AT;
    /// Update timestamp column.
    pub const UPDATED_AT: &str = super::UPDATED_AT;
}

/// `app_settings` table schema constants.
pub mod app_settings {
    /// Table name.
    pub const TABLE: &str = "app_settings";
    /// Primary key setting key column.
    pub const KEY: &str = "key";
    /// Setting string value column.
    pub const VALUE: &str = "value";
    /// Update timestamp column.
    pub const UPDATED_AT: &str = super::UPDATED_AT;
}

/// `vehicle_build_profiles` 3NF SCD Type 2 table schema constants.
pub mod vehicle_build_profiles {
    /// Table name.
    pub const TABLE: &str = "vehicle_build_profiles";
    /// Primary key column.
    pub const ID: &str = super::ID;
    /// 12-char `PlanetScale` `NanoID` public identifier.
    pub const PUBLIC_ID: &str = super::PUBLIC_ID;
    /// Foreign key to `vehicles.id`.
    pub const VEHICLE_ID: &str = "vehicle_id";
    /// Build revision label column.
    pub const LABEL: &str = "label";
    /// Primary fuel type enum column.
    pub const FUEL_TYPE: &str = "fuel_type";
    /// Optional North American AKI octane rating.
    pub const FUEL_OCTANE_AKI: &str = "fuel_octane_aki";
    /// Optional ethanol content percentage.
    pub const ETHANOL_CONTENT_PCT: &str = "ethanol_content_pct";
    /// Induction architecture enum column.
    pub const INDUCTION_TYPE: &str = "induction_type";
    /// Fueling architecture enum column.
    pub const FUELING_ARCHITECTURE: &str = "fueling_architecture";
    /// Profile provenance enum column: `manual`, `archetype_preset`, `vin_hint`, or `data_pack`.
    pub const PROFILE_SOURCE: &str = "profile_source";
    /// Optional archetype or Data Pack preset key.
    pub const PRESET_KEY: &str = "preset_key";
    /// Optional preset / Data Pack version.
    pub const PRESET_VERSION: &str = "preset_version";
    /// Gauge boost target in `kPa`.
    pub const TARGET_BOOST_GAUGE_KPA: &str = "target_boost_gauge_kpa";
    /// Cruise lambda target.
    pub const TARGET_CRUISE_LAMBDA: &str = "target_cruise_lambda";
    /// Full-throttle lambda target.
    pub const TARGET_WOT_LAMBDA: &str = "target_wot_lambda";
    /// Base / warm-idle fuel rail pressure target in `kPa`.
    pub const TARGET_FRP_IDLE_KPA: &str = "target_frp_idle_kpa";
    /// Full-throttle fuel rail pressure target in `kPa`.
    pub const TARGET_FRP_WOT_KPA: &str = "target_frp_wot_kpa";
    /// Warm closed-loop idle speed target in `rpm`.
    pub const IDLE_RPM_TARGET: &str = "idle_rpm_target";
    /// Engine redline in `rpm`.
    pub const REDLINE_RPM: &str = "redline_rpm";
    /// Thermostat opening temperature in degrees Celsius.
    pub const THERMOSTAT_OPEN_C: &str = "thermostat_open_c";
    /// Safe intake air temperature ceiling in degrees Celsius.
    pub const MAX_IAT_C: &str = "max_iat_c";
    /// Optional build notes.
    pub const NOTES: &str = "notes";
    /// SCD Type 2 start timestamp.
    pub const EFFECTIVE_FROM: &str = "effective_from";
    /// SCD Type 2 end timestamp, `NULL` while active.
    pub const EFFECTIVE_TO: &str = "effective_to";
    /// Creation timestamp column.
    pub const CREATED_AT: &str = super::CREATED_AT;
    /// Update timestamp column.
    pub const UPDATED_AT: &str = super::UPDATED_AT;
}

/// `vehicle_baselines` Known-Good Baseline history table schema constants.
pub mod vehicle_baselines {
    /// Table name.
    pub const TABLE: &str = "vehicle_baselines";
    /// Primary key column.
    pub const ID: &str = super::ID;
    /// 12-char `PlanetScale` `NanoID` public identifier.
    pub const PUBLIC_ID: &str = super::PUBLIC_ID;
    /// Foreign key to `vehicles.id`.
    pub const VEHICLE_ID: &str = "vehicle_id";
    /// Foreign key to `diagnostic_sessions.id`.
    pub const SESSION_ID: &str = "session_id";
    /// Optional foreign key to `vehicle_build_profiles.id`.
    pub const BUILD_PROFILE_ID: &str = "build_profile_id";
    /// Readiness status: `ready`, `marginal`, or `overridden`.
    pub const READINESS_STATUS: &str = "readiness_status";
    /// Deterministic quality score in `0..=100`.
    pub const READINESS_SCORE: &str = "readiness_score";
    /// Warm idle coverage duration in milliseconds.
    pub const WARM_IDLE_DURATION_MS: &str = "warm_idle_duration_ms";
    /// Cruise coverage duration in milliseconds.
    pub const CRUISE_DURATION_MS: &str = "cruise_duration_ms";
    /// Acceleration / boost coverage duration in milliseconds.
    pub const WOT_DURATION_MS: &str = "wot_duration_ms";
    /// Count of First-Look `Attention` checks at pin time.
    pub const ATTENTION_CHECK_COUNT: &str = "attention_check_count";
    /// Count of First-Look `Watch` checks at pin time.
    pub const WATCH_CHECK_COUNT: &str = "watch_check_count";
    /// Count of stored fault codes at pin time.
    pub const ACTIVE_DTC_COUNT: &str = "active_dtc_count";
    /// Required explanation when pinning an overridden baseline.
    pub const OVERRIDE_REASON: &str = "override_reason";
    /// Pin timestamp.
    pub const PINNED_AT: &str = "pinned_at";
    /// Superseded timestamp, `NULL` while active.
    pub const SUPERSEDED_AT: &str = "superseded_at";
    /// Creation timestamp column.
    pub const CREATED_AT: &str = super::CREATED_AT;
    /// Update timestamp column.
    pub const UPDATED_AT: &str = super::UPDATED_AT;
}

/// `installed_plugins` 3NF table schema constants.
pub mod installed_plugins {
    /// Table name.
    pub const TABLE: &str = "installed_plugins";
    /// Primary key column.
    pub const ID: &str = super::ID;
    /// 12-char `PlanetScale` `NanoID` public identifier.
    pub const PUBLIC_ID: &str = super::PUBLIC_ID;
    /// Unique lowercase plugin slug such as `"nhtsa-vpic"`.
    pub const PLUGIN_ID: &str = "plugin_id";
    /// Human-readable display name.
    pub const NAME: &str = "name";
    /// Semantic version string.
    pub const VERSION: &str = "version";
    /// Tier enum: `builtin`, `data_pack`, or `wasm`.
    pub const TIER: &str = "tier";
    /// Source type: `builtin`, `local`, or `url`.
    pub const SOURCE_TYPE: &str = "source_type";
    /// Optional origin URL for BYOP URL installs.
    pub const SOURCE_URL: &str = "source_url";
    /// Optional SHA-256 digest of the installed pack/WASM binary.
    pub const SHA256: &str = "sha256";
    /// Optional foreign key to `telemetry_blobs.id` storing a Tier-1 Data Pack or manifest.
    pub const PACK_BLOB_ID: &str = "pack_blob_id";
    /// Optional foreign key to `telemetry_blobs.id` storing a Tier-2 `.wasm` binary.
    pub const WASM_BLOB_ID: &str = "wasm_blob_id";
    /// Requested memory ceiling in MiB.
    pub const MAX_MEMORY_MB: &str = "max_memory_mb";
    /// Enabled flag: `0` or `1`.
    pub const ENABLED: &str = "enabled";
    /// Timestamp when the user accepted the capability consent card.
    pub const CONSENT_ACCEPTED_AT: &str = "consent_accepted_at";
    /// Creation timestamp column.
    pub const CREATED_AT: &str = super::CREATED_AT;
    /// Update timestamp column.
    pub const UPDATED_AT: &str = super::UPDATED_AT;
}

/// `plugin_config_values` 3NF table schema constants with DB-enforced secret isolation.
pub mod plugin_config_values {
    /// Table name.
    pub const TABLE: &str = "plugin_config_values";
    /// Primary key column.
    pub const ID: &str = super::ID;
    /// Foreign key to `installed_plugins.id`.
    pub const INSTALLED_PLUGIN_ID: &str = "installed_plugin_id";
    /// Lowercase `snake_case` config key.
    pub const CONFIG_KEY: &str = "config_key";
    /// Secret isolation flag: `0` for plain, `1` for AEAD encrypted.
    pub const IS_SECRET: &str = "is_secret";
    /// Plaintext config value, `NULL` when `is_secret = 1`.
    pub const PLAIN_VALUE: &str = "plain_value";
    /// Hex-encoded `ChaCha20-Poly1305` ciphertext, `NULL` when `is_secret = 0`.
    pub const CIPHERTEXT_HEX: &str = "ciphertext_hex";
    /// Hex-encoded 96-bit nonce, `NULL` when `is_secret = 0`.
    pub const NONCE_HEX: &str = "nonce_hex";
    /// Masked display hint such as `"••••4f9a"`.
    pub const KEY_HINT: &str = "key_hint";
    /// Creation timestamp column.
    pub const CREATED_AT: &str = super::CREATED_AT;
    /// Update timestamp column.
    pub const UPDATED_AT: &str = super::UPDATED_AT;
}
