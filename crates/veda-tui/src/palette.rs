//! Ghostty Apple System Colors palette and TOML theme configuration.
//!
//! Defines plain `opentui::Color` values loaded from `~/.config/veda/config.toml`
//! with zero custom DSL parsers, zero regular expressions, and graceful
//! fallbacks to `apple-dark` on missing or malformed overrides.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use opentui::prelude::Color;
use serde::Deserialize;

/// Maximum theme config file size of 64 KiB accepted by [`load_palette`].
pub const MAX_CONFIG_BYTES: u64 = 64 * 1024;

/// Unified Ghostty Apple System Colors surface and trace palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    /// Primary canvas background, `#1e1e1e` dark or `#feffff` light.
    pub bg: Color,
    /// Secondary panel background, `#252526` dark or `#f5f5f7` light.
    pub surface_1: Color,
    /// Selected row and modal surface, `#2f2f31` dark or `#eaeaee` light.
    pub surface_2: Color,
    /// Active pane header and selection surface, `#3f638b` dark or `#abd8ff` light.
    pub surface_active: Color,
    /// Primary accent color, `#0a84ff` dark or `#0869cb` light.
    pub accent: Color,
    /// Primary foreground text, `#ffffff` dark or `#1a1a1a` light.
    pub text: Color,
    /// Secondary muted text, `#98989d` dark or `#5c5c60` light.
    pub text_2: Color,
    /// Dim metadata and hints, `#6e6e73` dark or `#8e8e93` light.
    pub text_3: Color,
    /// Fuel-trim and warning trace, `#cdac08` dark or `#b58900` light.
    pub c_trim: Color,
    /// Intake MAP and blue trace, `#479ec2` dark or `#0869cb` light.
    pub c_map: Color,
    /// Lambda and green trace, `#26a439`.
    pub c_lam: Color,
    /// Fuel rail pressure and purple trace, `#9647bf`.
    pub c_frp: Color,
}

/// Optional per-token `#RRGGBB` color overrides deserialized from TOML.
///
/// Accepts both hyphenated keys like `surface-1` and `trace-0` and underscored
/// keys like `surface_1` and `trace_0`.
#[derive(Debug, Default, Clone, Deserialize)]
pub struct ColorOverrides {
    /// Optional base preset such as `"apple-dark"` or `"apple-light"` for named themes.
    pub base: Option<String>,
    /// Canvas background hex color.
    pub background: Option<String>,
    /// Secondary panel surface hex color.
    #[serde(alias = "surface-1")]
    pub surface_1: Option<String>,
    /// Modal / selected row surface hex color.
    #[serde(alias = "surface-2")]
    pub surface_2: Option<String>,
    /// Active pane header surface hex color.
    #[serde(alias = "surface-active")]
    pub surface_active: Option<String>,
    /// Primary accent hex color.
    pub accent: Option<String>,
    /// Primary foreground text hex color.
    #[serde(alias = "text")]
    pub foreground: Option<String>,
    /// Secondary muted text hex color.
    #[serde(alias = "text-2")]
    pub text_2: Option<String>,
    /// Dim metadata text hex color.
    #[serde(alias = "text-3")]
    pub text_3: Option<String>,
    /// Trace color 0 for fuel trim and the primary lane.
    #[serde(alias = "trace-0")]
    pub trace_0: Option<String>,
    /// Trace color 1 for MAP and the second lane.
    #[serde(alias = "trace-1")]
    pub trace_1: Option<String>,
    /// Trace color 2 for Lambda and the third lane.
    #[serde(alias = "trace-2")]
    pub trace_2: Option<String>,
    /// Trace color 3 for fuel rail pressure and the fourth lane.
    #[serde(alias = "trace-3")]
    pub trace_3: Option<String>,
}

/// Declarative TOML theme configuration loaded from `~/.config/veda/config.toml`.
#[derive(Debug, Default, Clone, Deserialize)]
pub struct ThemeConfig {
    /// Selected preset or user-defined theme name such as `apple-dark` or `apple-light`.
    pub theme: Option<String>,
    /// Optional `[colors]` override table.
    #[serde(default)]
    pub colors: ColorOverrides,
    /// Optional named custom themes under `[themes.<name>]`.
    #[serde(default)]
    pub themes: BTreeMap<String, ColorOverrides>,
    /// Optional top-level Ghostty-style flat `key = "#rrggbb"` color overrides.
    #[serde(flatten)]
    pub root_colors: ColorOverrides,
}

impl ThemeConfig {
    /// Parses a TOML configuration string into a [`ThemeConfig`].
    ///
    /// Returns [`ThemeConfig::default`] on syntax or type errors so malformed
    /// user configs never prevent `veda-tui` from launching.
    #[must_use]
    pub fn parse_toml(raw: &str) -> Self {
        toml::from_str(raw).unwrap_or_default()
    }
}

fn non_empty(opt: Option<&str>) -> Option<&str> {
    opt.map(str::trim).filter(|s| !s.is_empty())
}

/// Parses a `#RRGGBB` or `RRGGBB` hex color string without regular expressions.
#[must_use]
pub fn parse_hex_color(raw: &str) -> Option<Color> {
    let trimmed = raw.trim();
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    let bytes = hex.as_bytes();
    if bytes.len() != 6 || !bytes.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some(Color::rgb(r, g, b))
}

impl Palette {
    /// Returns the default Ghostty Apple System Colors Dark palette from `DESIGN.md`.
    #[must_use]
    pub const fn apple_dark() -> Self {
        Self {
            bg: Color::rgb(0x1e, 0x1e, 0x1e),
            surface_1: Color::rgb(0x25, 0x25, 0x26),
            surface_2: Color::rgb(0x2f, 0x2f, 0x31),
            surface_active: Color::rgb(0x3f, 0x63, 0x8b),
            accent: Color::rgb(0x0a, 0x84, 0xff),
            text: Color::rgb(0xff, 0xff, 0xff),
            text_2: Color::rgb(0x98, 0x98, 0x9d),
            text_3: Color::rgb(0x6e, 0x6e, 0x73),
            c_trim: Color::rgb(0xcd, 0xac, 0x08),
            c_map: Color::rgb(0x47, 0x9e, 0xc2),
            c_lam: Color::rgb(0x26, 0xa4, 0x39),
            c_frp: Color::rgb(0x96, 0x47, 0xbf),
        }
    }

    /// Returns the Ghostty Apple System Colors Light palette from `DESIGN.md`.
    #[must_use]
    pub const fn apple_light() -> Self {
        Self {
            bg: Color::rgb(0xfe, 0xff, 0xff),
            surface_1: Color::rgb(0xf5, 0xf5, 0xf7),
            surface_2: Color::rgb(0xea, 0xea, 0xee),
            surface_active: Color::rgb(0xab, 0xd8, 0xff),
            accent: Color::rgb(0x08, 0x69, 0xcb),
            text: Color::rgb(0x1a, 0x1a, 0x1a),
            text_2: Color::rgb(0x5c, 0x5c, 0x60),
            text_3: Color::rgb(0x8e, 0x8e, 0x93),
            c_trim: Color::rgb(0xb5, 0x89, 0x00),
            c_map: Color::rgb(0x08, 0x69, 0xcb),
            c_lam: Color::rgb(0x26, 0xa4, 0x39),
            c_frp: Color::rgb(0x96, 0x47, 0xbf),
        }
    }

    /// Applies valid `#RRGGBB` entries from `overrides` onto `self`.
    ///
    /// Missing or malformed hex values are ignored.
    #[must_use]
    pub fn with_overrides(mut self, overrides: &ColorOverrides) -> Self {
        if let Some(c) = overrides.background.as_deref().and_then(parse_hex_color) {
            self.bg = c;
        }
        if let Some(c) = overrides.surface_1.as_deref().and_then(parse_hex_color) {
            self.surface_1 = c;
        }
        if let Some(c) = overrides.surface_2.as_deref().and_then(parse_hex_color) {
            self.surface_2 = c;
        }
        if let Some(c) = overrides
            .surface_active
            .as_deref()
            .and_then(parse_hex_color)
        {
            self.surface_active = c;
        }
        if let Some(c) = overrides.accent.as_deref().and_then(parse_hex_color) {
            self.accent = c;
        }
        if let Some(c) = overrides.foreground.as_deref().and_then(parse_hex_color) {
            self.text = c;
        }
        if let Some(c) = overrides.text_2.as_deref().and_then(parse_hex_color) {
            self.text_2 = c;
        }
        if let Some(c) = overrides.text_3.as_deref().and_then(parse_hex_color) {
            self.text_3 = c;
        }
        if let Some(c) = overrides.trace_0.as_deref().and_then(parse_hex_color) {
            self.c_trim = c;
        }
        if let Some(c) = overrides.trace_1.as_deref().and_then(parse_hex_color) {
            self.c_map = c;
        }
        if let Some(c) = overrides.trace_2.as_deref().and_then(parse_hex_color) {
            self.c_lam = c;
        }
        if let Some(c) = overrides.trace_3.as_deref().and_then(parse_hex_color) {
            self.c_frp = c;
        }
        self
    }

    /// Resolves a [`Palette`] from CLI, environment, and TOML theme configuration.
    ///
    /// Precedence follows `--theme`, then `VEDA_THEME`, then `config.theme`, and
    /// finally `apple-dark`, ignoring empty or whitespace-only values at each
    /// tier. User-defined named theme overrides are matched case-insensitively
    /// before individual color overrides are layered on top.
    #[must_use]
    pub fn resolve(config: &ThemeConfig, cli_theme: Option<&str>, env_theme: Option<&str>) -> Self {
        let selected = non_empty(cli_theme)
            .or_else(|| non_empty(env_theme))
            .or_else(|| non_empty(config.theme.as_deref()))
            .unwrap_or("apple-dark");

        let named = config.themes.get(selected).or_else(|| {
            config
                .themes
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(selected))
                .map(|(_, v)| v)
        });

        let base_name = named
            .and_then(|n| n.base.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(selected);

        let mut palette = if base_name.eq_ignore_ascii_case("apple-light")
            || base_name.eq_ignore_ascii_case("light")
        {
            Self::apple_light()
        } else {
            Self::apple_dark()
        };

        if let Some(named_overrides) = named {
            palette = palette.with_overrides(named_overrides);
        }
        palette = palette.with_overrides(&config.root_colors);
        palette = palette.with_overrides(&config.colors);
        palette
    }

    /// Returns the trace color for lane slot `0..4`.
    pub const fn trace_color(self, slot: usize) -> Color {
        match slot % 4 {
            0 => self.c_trim,
            1 => self.c_map,
            2 => self.c_lam,
            _ => self.c_frp,
        }
    }
}

impl Default for Palette {
    fn default() -> Self {
        Self::apple_dark()
    }
}

/// Returns the default VEDA TOML config path under XDG or `$HOME`.
///
/// Checks `$XDG_CONFIG_HOME/veda/config.toml` before
/// `$HOME/.config/veda/config.toml` and ignores relative paths per the XDG Base
/// Directory Specification.
#[must_use]
pub fn default_config_path() -> Option<PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        let trimmed = xdg.trim();
        let xdg_path = Path::new(trimmed);
        if !trimmed.is_empty() && xdg_path.is_absolute() {
            return Some(xdg_path.join("veda").join("config.toml"));
        }
    }
    let home = std::env::var("HOME").ok()?;
    let trimmed = home.trim();
    let home_path = Path::new(trimmed);
    if trimmed.is_empty() || !home_path.is_absolute() {
        return None;
    }
    Some(home_path.join(".config").join("veda").join("config.toml"))
}

/// Loads the VEDA theme config and resolves a ready-to-use [`Palette`].
///
/// Reads `explicit_path` or `~/.config/veda/config.toml`, merges `VEDA_THEME`
/// and `cli_theme`, and falls back safely to `apple-dark`.
#[must_use]
pub fn load_palette(cli_theme: Option<&str>, explicit_path: Option<&Path>) -> Palette {
    let env_theme = std::env::var("VEDA_THEME").ok();
    load_palette_with_env(cli_theme, env_theme.as_deref(), explicit_path)
}

/// Testable core of [`load_palette`] accepting an explicit `env_theme` value.
#[must_use]
pub fn load_palette_with_env(
    cli_theme: Option<&str>,
    env_theme: Option<&str>,
    explicit_path: Option<&Path>,
) -> Palette {
    let path_opt = explicit_path
        .map(Path::to_path_buf)
        .or_else(default_config_path);
    let config = path_opt
        .as_deref()
        .and_then(|path| match read_bounded_config(path) {
            Ok(raw) => Some(ThemeConfig::parse_toml(&raw)),
            Err(ConfigLoadError::NotFound) => None,
            Err(err) => {
                if explicit_path.is_some() {
                    let _ = std::io::Write::write_fmt(
                        &mut std::io::stderr(),
                        format_args!(
                            "veda-tui warning: ignoring theme config {} ({err})\n",
                            path.display()
                        ),
                    );
                }
                None
            }
        })
        .unwrap_or_default();
    Palette::resolve(&config, cli_theme, env_theme)
}

#[derive(Debug)]
enum ConfigLoadError {
    NotFound,
    NonRegularFile,
    TooLarge,
    Io(std::io::Error),
}

impl std::fmt::Display for ConfigLoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => f.write_str("file not found"),
            Self::NonRegularFile => f.write_str("not a regular file"),
            Self::TooLarge => write!(f, "exceeds {MAX_CONFIG_BYTES} byte limit"),
            Self::Io(err) => write!(f, "{err}"),
        }
    }
}

fn read_bounded_config(path: &Path) -> Result<String, ConfigLoadError> {
    // Pre-open stat prevents blocking on a named pipe while still following
    // symlinks to regular files.
    let pre_meta = std::fs::metadata(path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            ConfigLoadError::NotFound
        } else {
            ConfigLoadError::Io(err)
        }
    })?;
    if !pre_meta.is_file() {
        return Err(ConfigLoadError::NonRegularFile);
    }
    if pre_meta.len() > MAX_CONFIG_BYTES {
        return Err(ConfigLoadError::TooLarge);
    }

    let file = File::open(path).map_err(ConfigLoadError::Io)?;
    let post_meta = file.metadata().map_err(ConfigLoadError::Io)?;
    if !post_meta.is_file() {
        return Err(ConfigLoadError::NonRegularFile);
    }
    if post_meta.len() > MAX_CONFIG_BYTES {
        return Err(ConfigLoadError::TooLarge);
    }

    // Read up to MAX_CONFIG_BYTES + 1 so TOCTOU growth past the cap is rejected
    // rather than silently parsed as a truncated prefix.
    let mut raw = Vec::new();
    let read = file
        .take(MAX_CONFIG_BYTES.saturating_add(1))
        .read_to_end(&mut raw)
        .map_err(ConfigLoadError::Io)?;
    if u64::try_from(read).unwrap_or(u64::MAX) > MAX_CONFIG_BYTES {
        return Err(ConfigLoadError::TooLarge);
    }
    String::from_utf8(raw).map_err(|err| {
        ConfigLoadError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, err))
    })
}
