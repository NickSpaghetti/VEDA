#![forbid(unsafe_code)]

//! `OpenTUI` terminal interface for VEDA with centralized Neovim keybindings.
//!
//! `veda-tui` imports [`veda_core`] directly in-process without subprocess
//! overhead and renders a compact, gapless Studio Dark terminal workbench
//! matching `DESIGN.md`.

pub mod app;
pub mod keymap;
pub mod launcher;
pub mod live;
pub mod locator;
pub mod palette;
pub mod render;

#[doc(inline)]
pub use app::{
    ActivePane, InputMode, LayoutTier, MAX_REPORT_BYTES, MAX_SESSION_BYTES, Register, Screen,
    TuiError, TuiState, build_tui, build_tui_with_palette, load_session_in_process,
    load_validated_report,
};
#[doc(inline)]
pub use keymap::{HelpEntry, TuiAction, build_neovim_keymap, help_entries};
#[doc(inline)]
pub use launcher::{
    LauncherEntry, PathSuggestion, apply_bash_tab, common_prefix, expand_tilde,
    list_launcher_entries, suggest_paths,
};
#[doc(inline)]
pub use live::{TuiLiveConfig, capture_source_to_session, run_tui_live_capture};
#[doc(inline)]
pub use locator::{
    SchematicCanvas, circuit_tab_options, component_kind_color, fault_severity_color,
    format_fault_guidance, pin_table_columns, pin_table_rows, wire_role_color,
};
#[doc(inline)]
pub use palette::{
    ColorOverrides, MAX_CONFIG_BYTES, Palette, ThemeConfig, default_config_path, load_palette,
    load_palette_with_env, parse_hex_color,
};
#[doc(inline)]
pub use render::{
    BinView, CHART_ROWS, ChannelChart, MAX_PLOT_WIDTH, SampledWindow, build_channel_chart,
    channel_peak_frame, default_channel_index, format_elapsed_ms, initial_cursor_frame,
    nice_axis_bounds, render_comparison_bins, render_comparison_summary, render_diagnostic_bins,
    render_findings, render_regions_track, resolve_view_window, sample_window_buckets,
    sanitize_for_terminal, scroll_window,
};
