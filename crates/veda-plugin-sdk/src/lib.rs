#![forbid(unsafe_code)]

//! Lightweight, zero-unsafe fluent UI builder and WASI hook SDK for VEDA plugins.
//!
//! Dogfooded by `veda-core` and `veda-web`, and designed to be imported directly
//! by third-party Rust `wasm32-wasip1` plugins using only `serde` and `serde_json`.
//!
//! # Example
//!
//! ```no_run
//! use veda_plugin_sdk::{BadgeTone, Panel, PanelRequest, run_panel_plugin};
//!
//! fn main() {
//!     run_panel_plugin(|req: PanelRequest| {
//!         let target = req.f64_val("target_e", 50.0).clamp(10.0, 85.0);
//!         Panel::new("E85 Blend Advisor")
//!             .stat("Target Mix", format!("E{target:.0}"), BadgeTone::Accent)
//!             .number_input("target_e", "Target Ethanol Percent", target, 10.0, 85.0, 1.0, "%")
//!             .button("recalculate", "Recalculate Mix")
//!     });
//! }
//! ```

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{self, Read, Write};

use serde::{Deserialize, Serialize};

/// Current wire format schema version for plugin UI responses.
pub const PLUGIN_UI_SCHEMA_VERSION: u16 = 1;

/// Maximum number of top-level blocks accepted from a plugin.
pub const MAX_UI_BLOCKS: usize = 64;

/// Maximum number of rows accepted inside a single [`UiBlock::Table`].
pub const MAX_TABLE_ROWS: usize = 100;

/// Maximum number of characters allowed in any single text field.
pub const MAX_TEXT_LEN: usize = 2_048;

/// Maximum serialized byte size allowed for opaque panel state.
pub const MAX_PANEL_STATE_BYTES: usize = 16_384;

/// Outer WASI `stdin` JSON envelope sent by VEDA when invoking any plugin hook.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HookRequest {
    /// Hook name such as `"render_panel"`, `"render_page"`, or `"vin_enrich"`.
    pub hook: String,
    /// Hook-specific JSON input payload.
    #[serde(default)]
    pub input: serde_json::Value,
}

/// Typed input payload passed to `render_panel` and `render_page` hooks.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PanelRequest {
    /// Panel ID when invoked from the Right Tool Rail.
    #[serde(default)]
    pub panel_id: Option<String>,
    /// Page slug when invoked from the Left Navigation Sidebar.
    #[serde(default)]
    pub page_slug: Option<String>,
    /// Action ID of the clicked [`UiBlock::Button`], if this is a form submission.
    #[serde(default)]
    pub action_id: Option<String>,
    /// Submitted form field values keyed by control `name`.
    #[serde(default)]
    pub values: BTreeMap<String, String>,
    /// Verified opaque JSON state returned by the previous render, if any.
    #[serde(default)]
    pub state: Option<serde_json::Value>,
}

impl PanelRequest {
    /// Returns the trimmed string value for form control `name`, if present and non-empty.
    #[must_use]
    pub fn str_val(&self, name: &str) -> Option<&str> {
        self.values
            .get(name)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
    }

    /// Parses a finite `f64` from form control `name`, or returns `default`.
    #[must_use]
    pub fn f64_val(&self, name: &str, default: f64) -> f64 {
        self.str_val(name)
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or(default)
    }

    /// Returns `true` when checkbox toggle `name` was submitted checked.
    #[must_use]
    pub fn flag(&self, name: &str) -> bool {
        self.str_val(name)
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true") || v == "on")
    }
}

/// Runs a WASI `render_panel` or `render_page` handler over `stdin` and `stdout`.
///
/// Decodes the incoming [`HookRequest`] JSON envelope into a typed [`PanelRequest`]
/// and writes the serialized [`Panel`] JSON response to `stdout`.
pub fn run_panel_plugin(handler: impl FnOnce(PanelRequest) -> Panel) {
    let mut raw = String::new();
    let _ = io::stdin().read_to_string(&mut raw);
    let req = serde_json::from_str::<HookRequest>(&raw)
        .ok()
        .and_then(|env| serde_json::from_value::<PanelRequest>(env.input).ok())
        .unwrap_or_default();
    let panel = handler(req);
    if let Ok(bytes) = serde_json::to_vec(&panel) {
        let _ = io::stdout().write_all(&bytes);
    }
}

/// Semantic visual tone mapped by the VEDA host onto theme tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BadgeTone {
    /// Muted neutral surface tone.
    #[default]
    Neutral,
    /// Primary VEDA accent blue.
    Accent,
    /// Positive or healthy green.
    Success,
    /// Caution or attention tone.
    Warning,
    /// Critical fault tone.
    Danger,
}

impl BadgeTone {
    /// Canonical lowercase CSS modifier suffix.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Neutral => "neutral",
            Self::Accent => "accent",
            Self::Success => "success",
            Self::Warning => "warning",
            Self::Danger => "danger",
        }
    }
}

/// One labeled choice inside a [`UiBlock::Select`] control.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectOption {
    /// Submitted form value.
    pub value: String,
    /// Visible label shown to the user.
    pub label: String,
}

/// One key-value pair inside a [`UiBlock::KeyValueList`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyValueEntry {
    /// Row label.
    pub key: String,
    /// Monospace or plain value.
    pub value: String,
}

/// One typed UI primitive rendered safely by `veda-web` and `veda-tui`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UiBlock {
    /// Section heading.
    Heading {
        /// Heading text.
        text: String,
    },
    /// Plain English body paragraph.
    Text {
        /// Body text.
        text: String,
    },
    /// Highlighted metric card with label, value, and semantic tone.
    Stat {
        /// Metric label.
        label: String,
        /// Formatted metric value.
        value: String,
        /// Optional tone for the metric value.
        #[serde(default)]
        tone: BadgeTone,
    },
    /// Inline status pill.
    Badge {
        /// Pill label.
        label: String,
        /// Visual tone.
        #[serde(default)]
        tone: BadgeTone,
    },
    /// Highlighted notice or diagnostic callout card.
    Callout {
        /// Callout heading.
        title: String,
        /// Callout body text.
        text: String,
        /// Visual tone.
        #[serde(default)]
        tone: BadgeTone,
    },
    /// Compact two-column key-value list.
    KeyValueList {
        /// Ordered key-value rows.
        entries: Vec<KeyValueEntry>,
    },
    /// Structured data table.
    Table {
        /// Column header labels.
        headers: Vec<String>,
        /// Ordered data rows matching `headers`.
        rows: Vec<Vec<String>>,
    },
    /// Monospace preformatted block.
    CodeBlock {
        /// Preformatted text.
        text: String,
    },
    /// Subtle horizontal separator.
    Divider,
    /// Interactive action button posting back to the plugin.
    Button {
        /// Action identifier returned in the next invocation payload.
        action_id: String,
        /// Visible button label.
        label: String,
        /// Visual tone.
        #[serde(default)]
        tone: BadgeTone,
    },
    /// Interactive boolean checkbox toggle.
    Toggle {
        /// Form field name.
        name: String,
        /// Visible toggle label.
        label: String,
        /// Current checked state.
        #[serde(default)]
        checked: bool,
    },
    /// Interactive single-line text input.
    Input {
        /// Form field name.
        name: String,
        /// Visible input label.
        label: String,
        /// Placeholder hint.
        #[serde(default)]
        placeholder: String,
        /// Current value.
        #[serde(default)]
        value: String,
    },
    /// Interactive typed numeric input with bounds, step, and unit label.
    NumberInput {
        /// Form field name.
        name: String,
        /// Visible input label.
        label: String,
        /// Current formatted numeric value.
        value: String,
        /// Optional minimum value.
        #[serde(default)]
        min: Option<String>,
        /// Optional maximum value.
        #[serde(default)]
        max: Option<String>,
        /// Optional step increment.
        #[serde(default)]
        step: Option<String>,
        /// Optional short unit suffix such as `%`, `gal`, `kPa`, or `RPM`.
        #[serde(default)]
        unit: String,
    },
    /// Interactive dropdown selector.
    Select {
        /// Form field name.
        name: String,
        /// Visible select label.
        label: String,
        /// Available options.
        options: Vec<SelectOption>,
        /// Currently selected option value.
        #[serde(default)]
        selected: String,
    },
}

/// Typed declarative panel or page built with a fluent native Rust API.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Panel {
    /// Wire schema version.
    #[serde(default = "default_schema_version")]
    pub schema_version: u16,
    /// Panel or page title.
    pub title: String,
    /// Optional quiet subtitle rendered beneath the title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    /// Ordered list of UI primitives.
    #[serde(default)]
    pub blocks: Vec<UiBlock>,
    /// Optional opaque JSON state echoed back to the plugin on the next action.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<serde_json::Value>,
}

const fn default_schema_version() -> u16 {
    PLUGIN_UI_SCHEMA_VERSION
}

impl Panel {
    /// Starts building a new panel or page with the given title.
    #[must_use]
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            schema_version: PLUGIN_UI_SCHEMA_VERSION,
            title: title.into(),
            subtitle: None,
            blocks: Vec::new(),
            state: None,
        }
    }

    /// Sets a quiet subtitle beneath the title.
    #[must_use]
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    /// Appends a section heading.
    #[must_use]
    pub fn heading(mut self, text: impl Into<String>) -> Self {
        self.blocks.push(UiBlock::Heading { text: text.into() });
        self
    }

    /// Appends a Plain English body paragraph.
    #[must_use]
    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.blocks.push(UiBlock::Text { text: text.into() });
        self
    }

    /// Appends a highlighted metric card.
    #[must_use]
    pub fn stat(
        mut self,
        label: impl Into<String>,
        value: impl Into<String>,
        tone: BadgeTone,
    ) -> Self {
        self.blocks.push(UiBlock::Stat {
            label: label.into(),
            value: value.into(),
            tone,
        });
        self
    }

    /// Appends an inline status pill.
    #[must_use]
    pub fn badge(mut self, label: impl Into<String>, tone: BadgeTone) -> Self {
        self.blocks.push(UiBlock::Badge {
            label: label.into(),
            tone,
        });
        self
    }

    /// Appends a highlighted callout notice card.
    #[must_use]
    pub fn callout(
        mut self,
        title: impl Into<String>,
        text: impl Into<String>,
        tone: BadgeTone,
    ) -> Self {
        self.blocks.push(UiBlock::Callout {
            title: title.into(),
            text: text.into(),
            tone,
        });
        self
    }

    /// Appends a compact key-value list.
    #[must_use]
    pub fn kv_list<I, K, V>(mut self, entries: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: Into<String>,
    {
        self.blocks.push(UiBlock::KeyValueList {
            entries: entries
                .into_iter()
                .map(|(k, v)| KeyValueEntry {
                    key: k.into(),
                    value: v.into(),
                })
                .collect(),
        });
        self
    }

    /// Appends a structured data table.
    #[must_use]
    pub fn table<H, HS, R, RS>(mut self, headers: H, rows: R) -> Self
    where
        H: IntoIterator<Item = HS>,
        HS: Into<String>,
        R: IntoIterator<Item = RS>,
        RS: IntoIterator<Item = String>,
    {
        self.blocks.push(UiBlock::Table {
            headers: headers.into_iter().map(Into::into).collect(),
            rows: rows.into_iter().map(|r| r.into_iter().collect()).collect(),
        });
        self
    }

    /// Appends a monospace preformatted code block.
    #[must_use]
    pub fn code_block(mut self, text: impl Into<String>) -> Self {
        self.blocks.push(UiBlock::CodeBlock { text: text.into() });
        self
    }

    /// Appends a horizontal divider.
    #[must_use]
    pub fn divider(mut self) -> Self {
        self.blocks.push(UiBlock::Divider);
        self
    }

    /// Appends an interactive action button.
    #[must_use]
    pub fn button(mut self, action_id: impl Into<String>, label: impl Into<String>) -> Self {
        self.blocks.push(UiBlock::Button {
            action_id: action_id.into(),
            label: label.into(),
            tone: BadgeTone::Accent,
        });
        self
    }

    /// Appends an interactive checkbox toggle.
    #[must_use]
    pub fn toggle(
        mut self,
        name: impl Into<String>,
        label: impl Into<String>,
        checked: bool,
    ) -> Self {
        self.blocks.push(UiBlock::Toggle {
            name: name.into(),
            label: label.into(),
            checked,
        });
        self
    }

    /// Appends an interactive single-line text input.
    #[must_use]
    pub fn input(
        mut self,
        name: impl Into<String>,
        label: impl Into<String>,
        placeholder: impl Into<String>,
        value: impl Into<String>,
    ) -> Self {
        self.blocks.push(UiBlock::Input {
            name: name.into(),
            label: label.into(),
            placeholder: placeholder.into(),
            value: value.into(),
        });
        self
    }

    /// Appends a typed numeric input with bounds, step, and optional unit label.
    #[must_use]
    #[expect(
        clippy::too_many_arguments,
        reason = "fluent HTML number input builder takes self plus the seven standard field attributes"
    )]
    pub fn number_input(
        mut self,
        name: impl Into<String>,
        label: impl Into<String>,
        value: f64,
        min: f64,
        max: f64,
        step: f64,
        unit: impl Into<String>,
    ) -> Self {
        self.blocks.push(UiBlock::NumberInput {
            name: name.into(),
            label: label.into(),
            value: format!("{value}"),
            min: Some(format!("{min}")),
            max: Some(format!("{max}")),
            step: Some(format!("{step}")),
            unit: unit.into(),
        });
        self
    }

    /// Appends an interactive dropdown selector.
    #[must_use]
    pub fn select<I, V, L>(
        mut self,
        name: impl Into<String>,
        label: impl Into<String>,
        options: I,
        selected: impl Into<String>,
    ) -> Self
    where
        I: IntoIterator<Item = (V, L)>,
        V: Into<String>,
        L: Into<String>,
    {
        self.blocks.push(UiBlock::Select {
            name: name.into(),
            label: label.into(),
            options: options
                .into_iter()
                .map(|(value, label)| SelectOption {
                    value: value.into(),
                    label: label.into(),
                })
                .collect(),
            selected: selected.into(),
        });
        self
    }

    /// Attaches opaque JSON state echoed back to the plugin on the next action.
    #[must_use]
    pub fn with_state(mut self, state: serde_json::Value) -> Self {
        self.state = Some(state);
        self
    }

    /// Serializes this panel into a [`serde_json::Value`] suitable for WASI stdout.
    ///
    /// # Errors
    ///
    /// Returns an error if validation or JSON serialization fails.
    pub fn to_json_value(&self) -> Result<serde_json::Value, String> {
        self.validate()?;
        serde_json::to_value(self).map_err(|e| format!("Failed to serialize panel: {e}"))
    }

    /// Parses and validates a [`Panel`] from a plugin's JSON output payload.
    ///
    /// # Errors
    ///
    /// Returns a human-readable error if deserialization or bounds validation fails.
    pub fn from_json_value(value: serde_json::Value) -> Result<Self, String> {
        let panel: Self = serde_json::from_value(value)
            .map_err(|e| format!("Invalid plugin UI panel payload: {e}"))?;
        panel.validate()?;
        Ok(panel)
    }

    /// Validates safety and size bounds on an untrusted plugin UI payload.
    ///
    /// # Errors
    ///
    /// Returns a human-readable validation error if any bound or slug rule is violated.
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != PLUGIN_UI_SCHEMA_VERSION {
            return Err(format!(
                "Unsupported plugin UI schema version {}.",
                self.schema_version
            ));
        }
        if self.title.trim().is_empty() || self.title.len() > 120 {
            return Err("Panel title must be 1 to 120 characters.".to_owned());
        }
        if let Some(sub) = &self.subtitle {
            if sub.len() > 240 {
                return Err("Panel subtitle exceeds 240 characters.".to_owned());
            }
        }
        if let Some(state) = &self.state {
            let state_bytes =
                serde_json::to_vec(state).map_err(|e| format!("Invalid panel state JSON: {e}"))?;
            if state_bytes.len() > MAX_PANEL_STATE_BYTES {
                return Err(format!(
                    "Panel state exceeds maximum size of {MAX_PANEL_STATE_BYTES} bytes."
                ));
            }
        }
        if self.blocks.len() > MAX_UI_BLOCKS {
            return Err(format!(
                "Panel contains {} blocks, exceeding limit of {MAX_UI_BLOCKS}.",
                self.blocks.len()
            ));
        }
        for block in &self.blocks {
            validate_block(block)?;
        }
        Ok(())
    }

    /// Renders a clean plain-text representation for `veda-tui` and `veda-cli` parity.
    #[must_use]
    pub fn render_plain_text(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "{}", self.title);
        if let Some(sub) = &self.subtitle {
            let _ = writeln!(out, "{sub}");
        }
        for block in &self.blocks {
            match block {
                UiBlock::Heading { text } => {
                    let _ = writeln!(out, "\n{text}");
                }
                UiBlock::Text { text } | UiBlock::CodeBlock { text } => {
                    let _ = writeln!(out, "{text}");
                }
                UiBlock::Stat { label, value, .. }
                | UiBlock::Input { label, value, .. }
                | UiBlock::NumberInput { label, value, .. } => {
                    let _ = writeln!(out, "{label}: {value}");
                }
                UiBlock::Badge { label, .. } => {
                    let _ = writeln!(out, "[{label}]");
                }
                UiBlock::Callout { title, text, .. } => {
                    let _ = writeln!(out, "[{title}] {text}");
                }
                UiBlock::KeyValueList { entries } => {
                    for e in entries {
                        let _ = writeln!(out, "  {}: {}", e.key, e.value);
                    }
                }
                UiBlock::Table { headers, rows } => {
                    let _ = writeln!(out, "{}", headers.join(" | "));
                    for row in rows {
                        let _ = writeln!(out, "{}", row.join(" | "));
                    }
                }
                UiBlock::Divider => {
                    let _ = writeln!(out, "---");
                }
                UiBlock::Button { label, .. } => {
                    let _ = writeln!(out, "<{label}>");
                }
                UiBlock::Toggle { label, checked, .. } => {
                    let mark = if *checked { "x" } else { " " };
                    let _ = writeln!(out, "[{mark}] {label}");
                }
                UiBlock::Select {
                    label, selected, ..
                } => {
                    let _ = writeln!(out, "{label}: {selected}");
                }
            }
        }
        out
    }
}

fn is_valid_slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && !s.starts_with("__")
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

#[expect(
    clippy::too_many_lines,
    reason = "validates all UiBlock variants and field length bounds"
)]
fn validate_block(block: &UiBlock) -> Result<(), String> {
    match block {
        UiBlock::Heading { text } | UiBlock::Text { text } | UiBlock::CodeBlock { text } => {
            if text.len() > MAX_TEXT_LEN {
                return Err("UI text block exceeds maximum length.".to_owned());
            }
        }
        UiBlock::Stat { label, value, .. } => {
            if label.len() > 120 || value.len() > 120 {
                return Err("UI stat label or value exceeds maximum length.".to_owned());
            }
        }
        UiBlock::Badge { label, .. } => {
            if label.len() > 64 {
                return Err("UI badge label exceeds maximum length.".to_owned());
            }
        }
        UiBlock::Callout { title, text, .. } => {
            if title.trim().is_empty() || title.len() > 120 || text.len() > MAX_TEXT_LEN {
                return Err("UI callout title or text exceeds maximum length.".to_owned());
            }
        }
        UiBlock::KeyValueList { entries } => {
            if entries.len() > MAX_TABLE_ROWS {
                return Err("UI key-value list exceeds maximum row count.".to_owned());
            }
            for e in entries {
                if e.key.len() > 120 || e.value.len() > 512 {
                    return Err("UI key-value entry exceeds maximum length.".to_owned());
                }
            }
        }
        UiBlock::Table { headers, rows } => {
            if headers.len() > 12 || rows.len() > MAX_TABLE_ROWS {
                return Err("UI table exceeds maximum dimensions.".to_owned());
            }
            for h in headers {
                if h.len() > 64 {
                    return Err("UI table header exceeds maximum length.".to_owned());
                }
            }
            for row in rows {
                if row.len() > 12 {
                    return Err("UI table row exceeds maximum column count.".to_owned());
                }
                for cell in row {
                    if cell.len() > 256 {
                        return Err("UI table cell exceeds maximum length.".to_owned());
                    }
                }
            }
        }
        UiBlock::Button {
            action_id, label, ..
        } => {
            if !is_valid_slug(action_id) {
                return Err(format!("Invalid UI button action_id '{action_id}'."));
            }
            if label.trim().is_empty() || label.len() > 80 {
                return Err("UI button label must be 1 to 80 characters.".to_owned());
            }
        }
        UiBlock::Toggle { name, label, .. } => {
            if !is_valid_slug(name) {
                return Err(format!("Invalid UI control name '{name}'."));
            }
            if label.trim().is_empty() || label.len() > 120 {
                return Err("UI control label must be 1 to 120 characters.".to_owned());
            }
        }
        UiBlock::Input {
            name,
            label,
            placeholder,
            value,
        } => {
            if !is_valid_slug(name) {
                return Err(format!("Invalid UI control name '{name}'."));
            }
            if label.trim().is_empty() || label.len() > 120 {
                return Err("UI control label must be 1 to 120 characters.".to_owned());
            }
            if placeholder.len() > 120 || value.len() > 512 {
                return Err("UI input placeholder or value exceeds maximum length.".to_owned());
            }
        }
        UiBlock::NumberInput {
            name,
            label,
            value,
            unit,
            ..
        } => {
            if !is_valid_slug(name) {
                return Err(format!("Invalid UI control name '{name}'."));
            }
            if label.trim().is_empty() || label.len() > 120 {
                return Err("UI control label must be 1 to 120 characters.".to_owned());
            }
            if value.len() > 32 || unit.len() > 16 {
                return Err("UI number input value or unit exceeds maximum length.".to_owned());
            }
        }
        UiBlock::Select {
            name,
            label,
            options,
            selected,
        } => {
            if !is_valid_slug(name) {
                return Err(format!("Invalid UI control name '{name}'."));
            }
            if label.trim().is_empty() || label.len() > 120 {
                return Err("UI control label must be 1 to 120 characters.".to_owned());
            }
            if options.len() > 64 || selected.len() > 64 {
                return Err("UI select options exceed maximum bounds.".to_owned());
            }
            for opt in options {
                if opt.value.len() > 64 || opt.label.len() > 120 {
                    return Err("UI select option exceeds maximum length.".to_owned());
                }
            }
        }
        UiBlock::Divider => {}
    }
    Ok(())
}
