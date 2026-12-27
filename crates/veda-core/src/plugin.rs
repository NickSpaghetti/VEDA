#![forbid(unsafe_code)]

//! Unified Hybrid 3-Tier BYOP Plugin manifest, capability, and config schema.
//!
//! Shared across `veda-web`, `veda-cli`, `veda-tui`, and `veda-mcp`. Built-in
//! first-party plugins, Tier-1 declarative TOML Data Packs, and Tier-2
//! sandboxed WASM plugins all describe themselves with the exact same
//! [`PluginManifest`] so the `/settings` Plugins Dashboard renders uniform
//! capability summaries, target badges, and encrypted-at-rest API key forms.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Default per-plugin WASM linear memory cap in MiB protecting 64 MB containers.
pub const DEFAULT_WASM_MAX_MEM_MB: u16 = 8;
/// Maximum allowed manifest memory request in MiB.
pub const MAX_MANIFEST_MEM_MB: u16 = 512;

/// Execution tier in VEDA's Hybrid 3-Tier BYOP Plugin Architecture.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PluginTier {
    /// First-party Rust plugin compiled into VEDA.
    #[default]
    Builtin,
    /// Tier-1 declarative TOML Data Pack with zero executable code.
    DataPack,
    /// Tier-2 sandboxed WebAssembly plugin executed in ephemeral `wasmi` stores.
    Wasm,
}

impl PluginTier {
    /// Canonical wire / database string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Builtin => "builtin",
            Self::DataPack => "data_pack",
            Self::Wasm => "wasm",
        }
    }

    /// Parses a canonical tier string.
    #[must_use]
    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "builtin" => Some(Self::Builtin),
            "data_pack" => Some(Self::DataPack),
            "wasm" => Some(Self::Wasm),
            _ => None,
        }
    }

    /// Human-readable UI badge label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Builtin => "Built-in",
            Self::DataPack => "Data Pack",
            Self::Wasm => "WASM",
        }
    }
}

/// Host runtime surfaces a plugin opts into supporting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PluginTarget {
    /// `veda-web` Laravel Rust web application.
    Web,
    /// `veda-cli` command-line tool.
    Cli,
    /// `veda-tui` `OpenTUI` terminal interface.
    Tui,
    /// `veda-mcp` Model Context Protocol server.
    Mcp,
}

impl PluginTarget {
    /// Canonical label shown on plugin cards.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Web => "Web",
            Self::Cli => "CLI",
            Self::Tui => "TUI",
            Self::Mcp => "MCP",
        }
    }
}

/// Typed configuration field kind for auto-generated `/settings` forms.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConfigFieldKind {
    /// Plain string setting.
    #[default]
    String,
    /// Boolean toggle.
    Bool,
    /// Sensitive API key or bearer token stored AEAD-encrypted at rest.
    Secret,
}

/// One typed configuration field declared by a plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConfigFieldSpec {
    /// Stable `snake_case` config key such as `"api_key"`.
    pub key: String,
    /// Human-readable label shown in `/settings`.
    pub label: String,
    /// Short explanation of what the field controls or where to obtain the key.
    pub description: String,
    /// Field data kind: `string`, `bool`, or `secret`.
    pub kind: ConfigFieldKind,
    /// Whether this field must be populated before the plugin can be enabled.
    #[serde(default)]
    pub required: bool,
    /// Optional default value, which must be `None` for `Secret` fields.
    #[serde(default)]
    pub default_value: Option<String>,
}

/// Declared default-deny capabilities shown on the Capability Consent Card.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PluginCapabilities {
    /// Plugin receives a masked 11-character VIN prefix with the serial stripped.
    #[serde(default)]
    pub reads_masked_vin: bool,
    /// Plugin receives read-only normalized telemetry channels.
    #[serde(default)]
    pub reads_session_telemetry: bool,
    /// Allowlisted HTTPS hostnames the host may proxy on the plugin's behalf.
    #[serde(default)]
    pub allowed_http_hosts: Vec<String>,
    /// Requested maximum WASM linear memory in MiB, defaulting to 8 MiB.
    #[serde(default)]
    pub max_memory_mb: Option<u16>,
}

/// Scope determining where a plugin's Right Tool Rail panel is available.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PluginPanelScope {
    /// Available on every page in VEDA.
    #[default]
    Global,
    /// Available only inside the Session Workbench and bound to the active recording.
    Session,
}

impl PluginPanelScope {
    /// Canonical lowercase scope string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Session => "session",
        }
    }
}

/// Declarative Right Tool Rail panel registered by a built-in or Tier-2 WASM plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PluginPanelSpec {
    /// Unique lowercase panel slug within this plugin.
    pub id: String,
    /// Display title shown in the drawer header and icon tooltip.
    pub title: String,
    /// Built-in VEDA icon key such as `search`, `calculator`, `activity`, `wrench`, or `plug`.
    #[serde(default = "default_panel_icon")]
    pub icon: String,
    /// Whether this panel is global or bound to a diagnostic session.
    #[serde(default)]
    pub scope: PluginPanelScope,
    /// When true, session panels receive debounced chart cursor updates.
    #[serde(default)]
    pub subscribes_to_cursor: bool,
}

fn default_panel_icon() -> String {
    "plug".to_owned()
}

/// Declarative full-page route registered by a plugin in the Left Navigation Sidebar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PluginPageSpec {
    /// Unique lowercase URL slug within this plugin.
    pub slug: String,
    /// Display title shown in the Left Navigation Sidebar.
    pub title: String,
    /// Built-in VEDA icon key.
    #[serde(default = "default_panel_icon")]
    pub icon: String,
}

/// Unified manifest shared by built-in plugins, Tier-1 Data Packs, and Tier-2 WASM plugins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PluginManifest {
    /// Unique lowercase slug such as `"nhtsa-vpic"` or `"auto-dev-vin"`.
    pub id: String,
    /// Human-readable display name.
    pub name: String,
    /// Semantic version string such as `"1.0.0"`.
    pub version: String,
    /// Execution tier: `builtin`, `data_pack`, or `wasm`.
    pub tier: PluginTier,
    /// Supported VEDA host surfaces.
    pub targets: Vec<PluginTarget>,
    /// Concise Plain English description shown on the plugin card.
    pub description: String,
    /// Declared runtime capabilities.
    #[serde(default)]
    pub capabilities: PluginCapabilities,
    /// Typed configuration fields auto-rendered in `/settings`.
    #[serde(default)]
    pub config_fields: Vec<ConfigFieldSpec>,
    /// Optional Right Tool Rail panels contributed by this plugin.
    #[serde(default)]
    pub ui_panels: Vec<PluginPanelSpec>,
    /// Optional full pages contributed to the Left Navigation Sidebar.
    #[serde(default)]
    pub ui_pages: Vec<PluginPageSpec>,
    /// Whether first-party built-ins seed as enabled on first boot.
    #[serde(default)]
    pub default_enabled: bool,
}

impl PluginManifest {
    /// Returns `true` if this plugin declares at least one required `Secret` config field.
    #[must_use]
    pub fn requires_api_key(&self) -> bool {
        self.config_fields
            .iter()
            .any(|f| f.kind == ConfigFieldKind::Secret && f.required)
    }

    /// Returns the first `Secret` config field specification, if any.
    #[must_use]
    pub fn primary_secret_field(&self) -> Option<&ConfigFieldSpec> {
        self.config_fields
            .iter()
            .find(|f| f.kind == ConfigFieldKind::Secret)
    }

    /// Returns `true` if this plugin opts into running on `target`.
    #[must_use]
    pub fn supports_target(&self, target: PluginTarget) -> bool {
        self.targets.contains(&target)
    }

    /// Effective requested memory cap in MiB.
    #[must_use]
    pub fn requested_memory_mb(&self) -> u16 {
        self.capabilities
            .max_memory_mb
            .unwrap_or(DEFAULT_WASM_MAX_MEM_MB)
    }

    /// Validates manifest invariants before installation or activation.
    ///
    /// # Errors
    ///
    /// Returns a human-readable validation error if any field is invalid.
    pub fn validate(&self) -> Result<(), String> {
        if self.id.is_empty()
            || self.id.len() > 64
            || !self
                .id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        {
            return Err(
                "Plugin ID must be 1 to 64 lowercase ASCII letters, digits, hyphens, or underscores."
                    .to_owned(),
            );
        }
        if self.name.trim().is_empty() || self.name.len() > 100 {
            return Err("Plugin name must be 1 to 100 characters.".to_owned());
        }
        if self.version.trim().is_empty() || self.version.len() > 32 {
            return Err("Plugin version is required.".to_owned());
        }
        if self.targets.is_empty() {
            return Err("Plugin must declare at least one supported target surface.".to_owned());
        }
        if let Some(mem) = self.capabilities.max_memory_mb
            && (mem == 0 || mem > MAX_MANIFEST_MEM_MB)
        {
            return Err(format!(
                "Plugin max_memory_mb must be between 1 and {MAX_MANIFEST_MEM_MB} MiB."
            ));
        }
        for host in &self.capabilities.allowed_http_hosts {
            let h = host.trim();
            if h.is_empty() || h.contains('/') || h.contains(' ') || h.contains(':') {
                return Err(format!(
                    "Allowed HTTP host '{host}' must be a bare hostname with no scheme or path."
                ));
            }
        }
        for f in &self.config_fields {
            if f.key.trim().is_empty()
                || !f
                    .key
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            {
                return Err(format!(
                    "Config field key '{}' must be lowercase snake_case.",
                    f.key
                ));
            }
            if f.kind == ConfigFieldKind::Secret && f.default_value.is_some() {
                return Err(format!(
                    "Secret config field '{}' must not specify a hardcoded default value.",
                    f.key
                ));
            }
        }
        for p in &self.ui_panels {
            if p.id.is_empty()
                || p.id.len() > 48
                || !p
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
            {
                return Err(format!(
                    "UI panel ID '{}' must be 1 to 48 lowercase ASCII slug characters.",
                    p.id
                ));
            }
            if p.title.trim().is_empty() || p.title.len() > 64 {
                return Err(format!("UI panel '{}' must have a title.", p.id));
            }
        }
        for page in &self.ui_pages {
            if page.slug.is_empty()
                || page.slug.len() > 48
                || !page
                    .slug
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
            {
                return Err(format!(
                    "UI page slug '{}' must be 1 to 48 lowercase ASCII slug characters.",
                    page.slug
                ));
            }
            if page.title.trim().is_empty() || page.title.len() > 64 {
                return Err(format!("UI page '{}' must have a title.", page.slug));
            }
        }
        Ok(())
    }
}

/// Parses and validates a `veda-plugin.toml` manifest string.
///
/// # Errors
///
/// Returns a human-readable error if TOML parsing or manifest validation fails.
pub fn parse_manifest_toml(raw: &str) -> Result<PluginManifest, String> {
    let manifest: PluginManifest =
        toml::from_str(raw).map_err(|e| format!("Invalid plugin manifest TOML: {e}"))?;
    manifest.validate()?;
    Ok(manifest)
}

/// Returns VEDA's first-party built-in plugin manifests.
///
/// Dogfoods the exact same [`PluginManifest`] schema used by external BYOP
/// packs and WASM plugins.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "declarative catalog of first-party built-in plugin manifests"
)]
pub fn builtin_plugin_manifests() -> Vec<PluginManifest> {
    vec![
        PluginManifest {
            id: "dtc-lookup".to_owned(),
            name: "DTC Lookup Sidebar Tool".to_owned(),
            version: "1.0.0".to_owned(),
            tier: PluginTier::Builtin,
            targets: vec![PluginTarget::Web, PluginTarget::Tui],
            description: "First-party sidebar tool for instant search across generic OBD-II and installed OEM Data Pack trouble codes.".to_owned(),
            capabilities: PluginCapabilities {
                reads_masked_vin: false,
                reads_session_telemetry: false,
                allowed_http_hosts: Vec::new(),
                max_memory_mb: Some(1),
            },
            config_fields: Vec::new(),
            ui_panels: vec![PluginPanelSpec {
                id: "dtc-lookup".to_owned(),
                title: "DTC Lookup".to_owned(),
                icon: "search".to_owned(),
                scope: PluginPanelScope::Global,
                subscribes_to_cursor: false,
            }],
            ui_pages: Vec::new(),
            default_enabled: true,
        },
        PluginManifest {
            id: "unit-calculators".to_owned(),
            name: "Automotive Unit Calculators".to_owned(),
            version: "1.0.0".to_owned(),
            tier: PluginTier::Builtin,
            targets: vec![PluginTarget::Web, PluginTarget::Tui],
            description: "First-party sidebar tool for instant Lambda to Air-Fuel Ratio, manifold pressure kPa to PSI and vacuum, and temperature conversions.".to_owned(),
            capabilities: PluginCapabilities {
                reads_masked_vin: false,
                reads_session_telemetry: false,
                allowed_http_hosts: Vec::new(),
                max_memory_mb: Some(1),
            },
            config_fields: Vec::new(),
            ui_panels: vec![PluginPanelSpec {
                id: "calculators".to_owned(),
                title: "Unit Calculators".to_owned(),
                icon: "calculator".to_owned(),
                scope: PluginPanelScope::Global,
                subscribes_to_cursor: false,
            }],
            ui_pages: Vec::new(),
            default_enabled: true,
        },
        PluginManifest {
            id: "engine-locator".to_owned(),
            name: "Engine and Wiring Locator".to_owned(),
            version: "1.0.0".to_owned(),
            tier: PluginTier::Builtin,
            targets: vec![PluginTarget::Web, PluginTarget::Mcp],
            description: "Interactive 3D engine bay, exhaust, smoke-test simulation, and 2D wiring locator driven by deterministic health findings and trouble codes.".to_owned(),
            capabilities: PluginCapabilities {
                reads_masked_vin: true,
                reads_session_telemetry: true,
                allowed_http_hosts: Vec::new(),
                max_memory_mb: Some(4),
            },
            config_fields: Vec::new(),
            ui_panels: vec![PluginPanelSpec {
                id: "locator-rail".to_owned(),
                title: "Engine Locator".to_owned(),
                icon: "engine-search".to_owned(),
                scope: PluginPanelScope::Session,
                subscribes_to_cursor: false,
            }],
            ui_pages: vec![PluginPageSpec {
                slug: "workbench".to_owned(),
                title: "Engine Locator".to_owned(),
                icon: "engine-search".to_owned(),
            }],
            default_enabled: false,
        },
        PluginManifest {
            id: "diagnostic-chat".to_owned(),
            name: "Diagnostic Agent Chat".to_owned(),
            version: "1.0.0".to_owned(),
            tier: PluginTier::Builtin,
            targets: vec![PluginTarget::Web],
            description: "Global page-aware OpenAI-compatible diagnostic chat on the Right Tool Rail. Reads active session, vehicle, or engine-locator context and steers the 3D workbench over SSE.".to_owned(),
            capabilities: PluginCapabilities {
                reads_masked_vin: true,
                reads_session_telemetry: true,
                allowed_http_hosts: vec![
                    "api.openai.com".to_owned(),
                    "127.0.0.1".to_owned(),
                    "localhost".to_owned(),
                ],
                max_memory_mb: Some(4),
            },
            config_fields: vec![
                ConfigFieldSpec {
                    key: "openai_base_url".to_owned(),
                    label: "OpenAI-Compatible Base URL".to_owned(),
                    description: "Optional endpoint such as https://api.openai.com/v1 or http://127.0.0.1:11434/v1 for local Ollama.".to_owned(),
                    kind: ConfigFieldKind::String,
                    required: false,
                    default_value: None,
                },
                ConfigFieldSpec {
                    key: "openai_model".to_owned(),
                    label: "Model Name".to_owned(),
                    description: "Optional model identifier for diagnostic chat.".to_owned(),
                    kind: ConfigFieldKind::String,
                    required: false,
                    default_value: None,
                },
                ConfigFieldSpec {
                    key: "api_key".to_owned(),
                    label: "OpenAI-Compatible API Key".to_owned(),
                    description: "Optional bearer token encrypted at rest with ChaCha20-Poly1305. Not required for local loopback Ollama.".to_owned(),
                    kind: ConfigFieldKind::Secret,
                    required: false,
                    default_value: None,
                },
            ],
            ui_panels: vec![PluginPanelSpec {
                id: "diagnostic-chat".to_owned(),
                title: "Diagnostic Agent".to_owned(),
                icon: "chat".to_owned(),
                scope: PluginPanelScope::Global,
                subscribes_to_cursor: true,
            }],
            ui_pages: Vec::new(),
            default_enabled: false,
        },
        PluginManifest {
            id: "nhtsa-vpic".to_owned(),
            name: "NHTSA vPIC VIN Enricher".to_owned(),
            version: "1.0.0".to_owned(),
            tier: PluginTier::Builtin,
            targets: vec![PluginTarget::Web, PluginTarget::Cli],
            description: "Fills in factory model, trim, aspiration, and fuel type hints from the free US government NHTSA vPIC API using only the masked 11-character VIN prefix.".to_owned(),
            capabilities: PluginCapabilities {
                reads_masked_vin: true,
                reads_session_telemetry: false,
                allowed_http_hosts: vec!["vpic.nhtsa.dot.gov".to_owned()],
                max_memory_mb: Some(4),
            },
            config_fields: Vec::new(),
            ui_panels: Vec::new(),
            ui_pages: Vec::new(),
            default_enabled: false,
        },
        PluginManifest {
            id: "auto-dev-vin".to_owned(),
            name: "Auto.dev Global VIN Lookup".to_owned(),
            version: "1.0.0".to_owned(),
            tier: PluginTier::Builtin,
            targets: vec![PluginTarget::Web, PluginTarget::Cli],
            description: "Optional bring-your-own-key VIN decoder for non-US and global vehicles (1,000 free requests per month on Auto.dev). API key is stored encrypted at rest.".to_owned(),
            capabilities: PluginCapabilities {
                reads_masked_vin: true,
                reads_session_telemetry: false,
                allowed_http_hosts: vec!["api.auto.dev".to_owned()],
                max_memory_mb: Some(4),
            },
            config_fields: vec![ConfigFieldSpec {
                key: "api_key".to_owned(),
                label: "Auto.dev API Key".to_owned(),
                description: "Paste your personal Auto.dev bearer token. Encrypted at rest with ChaCha20-Poly1305.".to_owned(),
                kind: ConfigFieldKind::Secret,
                required: true,
                default_value: None,
            }],
            ui_panels: Vec::new(),
            ui_pages: Vec::new(),
            default_enabled: false,
        },
        PluginManifest {
            id: "oem-dtc-packs".to_owned(),
            name: "Community OEM Trouble Code Packs".to_owned(),
            version: "1.0.0".to_owned(),
            tier: PluginTier::DataPack,
            targets: vec![
                PluginTarget::Web,
                PluginTarget::Cli,
                PluginTarget::Tui,
                PluginTarget::Mcp,
            ],
            description: "Declarative TOML trouble-code packs for manufacturer-specific P1xxx, B1xxx, C1xxx, and U1xxx codes. Zero executable code.".to_owned(),
            capabilities: PluginCapabilities {
                reads_masked_vin: false,
                reads_session_telemetry: false,
                allowed_http_hosts: Vec::new(),
                max_memory_mb: Some(1),
            },
            config_fields: Vec::new(),
            ui_panels: Vec::new(),
            ui_pages: Vec::new(),
            default_enabled: false,
        },
    ]
}
