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
    /// Prefixed `NanoID` public identifier column (`veh_*`).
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
    /// Keyed HMAC-SHA256 VIN fingerprint column (never exported).
    pub const VIN_FINGERPRINT: &str = "vin_fingerprint";
    /// Masked 11-character VIN prefix column (serial stripped).
    pub const VIN_PREFIX: &str = "vin_prefix";
    /// 3-character World Manufacturer Identifier column.
    pub const VIN_WMI: &str = "vin_wmi";
    /// Optional vehicle trim level column.
    pub const TRIM: &str = "trim";
    /// Optional engine aspiration column.
    pub const ASPIRATION: &str = "aspiration";
    /// Optional primary fuel type column.
    pub const FUEL_TYPE: &str = "fuel_type";
    /// Provenance of the VIN decode (`offline_wmi` or plugin ID).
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
    /// Prefixed `NanoID` public identifier column (`ses_*`).
    pub const PUBLIC_ID: &str = super::PUBLIC_ID;
    /// Optional foreign key to `vehicles.id`.
    pub const VEHICLE_ID: &str = "vehicle_id";
    /// Session display title column.
    pub const TITLE: &str = "title";
    /// Original sanitized upload filename column.
    pub const ORIGINAL_FILENAME: &str = "original_filename";
    /// Source recording format (`tc` or `csv`) column.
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
    /// Prefixed `NanoID` public identifier column (`rpt_*`).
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
    /// Default reading register (`plain` or `technical`) column.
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
