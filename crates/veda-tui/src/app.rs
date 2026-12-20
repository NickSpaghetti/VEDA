//! Compact Studio Dark `OpenTUI` application state and layout builder.
//!
//! Loads `.TC` and OBD-II `.CSV` sessions in-process via `veda-core` without
//! subprocess overhead, rendering synchronized LTTB sparklines, deterministic
//! diagnostic bin tables, validated dual-register reports, and an interactive
//! file-picker launcher.

use std::cell::RefCell;
use std::error::Error;
use std::fmt;
use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use opentui::input::{KeyCode, KeyEvent, Modifiers};
use opentui::prelude::*;
use veda_core::schematics::{SchematicDiagram, all_schematics};
use veda_core::{
    ChannelValues, CsvParseError, DiagnosticReport, DrivingRegion, FrameIndex, ReportContractError,
    Session, SessionAnalysis, TcParseError, ValidationOptions, ValidationViolation,
    analyze_session, classify_driving_phases, parse_csv, parse_report_json, parse_tc,
    validate_report_json,
};

use crate::keymap::{TuiAction, build_neovim_keymap, help_entries};
use crate::launcher::{
    LauncherEntry, PathSuggestion, apply_bash_tab, expand_tilde, list_launcher_entries,
    suggest_paths,
};
use crate::locator::{
    SchematicCanvas, circuit_tab_options, format_fault_guidance, pin_table_columns, pin_table_rows,
};
use crate::palette::Palette;
use crate::render::{
    BinView, CHART_ROWS, MAX_PLOT_WIDTH, SampledWindow, build_channel_chart,
    build_channel_chart_lane, channel_peak_frame, default_channel_index, finding_frame_range,
    format_elapsed_ms, initial_cursor_frame, render_comparison_bins, render_comparison_summary,
    render_diagnostic_bins, render_findings, render_regions_track, resolve_view_window,
    sample_window_buckets, sanitize_for_terminal, scroll_window, truncate_ascii,
};

/// Maximum `.TC` or `.CSV` session file size of 512 MiB accepted by the TUI loader.
pub const MAX_SESSION_BYTES: u64 = 512 * 1024 * 1024;

/// Maximum diagnostic report JSON size of 8 MiB accepted by the TUI loader.
pub const MAX_REPORT_BYTES: u64 = 8 * 1024 * 1024;

/// Maximum number of simultaneously pinned channels rendered in stacked Braille lanes.
pub const MAX_PINNED_CHANNELS: usize = 3;

/// Concrete error type returned by `veda-tui` session and report loaders.
#[derive(Debug)]
pub enum TuiError {
    /// Filesystem I/O failure while opening or reading `path`.
    Io {
        /// Path that failed to open or read.
        path: PathBuf,
        /// Underlying OS error.
        source: io::Error,
    },
    /// Rejected non-regular file such as `/dev/zero`, a FIFO, or a directory.
    NonRegularFile {
        /// Rejected path.
        path: PathBuf,
    },
    /// File exceeded the loader safety size cap.
    FileTooLarge {
        /// Path that exceeded `max_bytes`.
        path: PathBuf,
        /// Maximum permitted size in bytes.
        max_bytes: u64,
    },
    /// Failed to parse an OBD-II `.CSV` recording.
    CsvParse {
        /// Path of the `.CSV` file.
        path: PathBuf,
        /// Underlying parser error.
        source: CsvParseError,
    },
    /// Failed to parse a `.TC` recording.
    TcParse {
        /// Path of the `.TC` file.
        path: PathBuf,
        /// Underlying parser error.
        source: TcParseError,
    },
    /// Report failed deterministic guardrail validation against the loaded session.
    ReportValidation {
        /// Path of the rejected report file.
        path: PathBuf,
        /// Structured guardrail violations returned by `veda_core::validate`.
        violations: Vec<ValidationViolation>,
    },
    /// Report JSON failed schema/contract deserialization.
    ReportContract {
        /// Path of the invalid report file.
        path: PathBuf,
        /// Underlying contract error.
        source: ReportContractError,
    },
}

impl fmt::Display for TuiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "failed to read {}: {source}", path.display()),
            Self::NonRegularFile { path } => {
                write!(f, "refused non-regular file {}", path.display())
            }
            Self::FileTooLarge { path, max_bytes } => {
                write!(
                    f,
                    "refused {}: file exceeds {} MiB limit",
                    path.display(),
                    max_bytes / (1024 * 1024)
                )
            }
            Self::CsvParse { path, source } => {
                write!(f, "failed to parse CSV {}: {source}", path.display())
            }
            Self::TcParse { path, source } => {
                write!(f, "failed to parse .TC {}: {source}", path.display())
            }
            Self::ReportValidation { path, violations } => {
                let summary: Vec<String> = violations
                    .iter()
                    .take(3)
                    .map(|v| format!("[{}] {}", v.code, v.message))
                    .collect();
                write!(
                    f,
                    "{} failed guardrail validation ({} violation(s)): {}",
                    path.display(),
                    violations.len(),
                    summary.join("; ")
                )
            }
            Self::ReportContract { path, source } => {
                write!(f, "report contract error in {}: {source}", path.display())
            }
        }
    }
}

impl Error for TuiError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::CsvParse { source, .. } => Some(source),
            Self::TcParse { source, .. } => Some(source),
            Self::ReportContract { source, .. } => Some(source),
            Self::NonRegularFile { .. }
            | Self::FileTooLarge { .. }
            | Self::ReportValidation { .. } => None,
        }
    }
}

/// Top-level screen displayed by `veda-tui`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    /// Interactive session launcher and directory/file picker.
    Launcher,
    /// Full Studio Dark telemetry workbench with channels, sparklines, bins, and findings.
    Workbench,
    /// Native wiring and circuit locator with 2D schematics and multimeter probe pinouts.
    Locator,
}

/// Active text register displayed in the top status bar and findings pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Register {
    /// Owner-friendly plain English register, displayed as `[PLAIN]`.
    Plain,
    /// Shop-technician technical register, displayed as `[TECH]`.
    Tech,
}

impl Register {
    /// Toggles between [`Self::Plain`] and [`Self::Tech`].
    #[must_use]
    pub const fn toggled(self) -> Self {
        match self {
            Self::Plain => Self::Tech,
            Self::Tech => Self::Plain,
        }
    }

    /// Returns the short top-bar badge text.
    #[must_use]
    pub const fn badge(self) -> &'static str {
        match self {
            Self::Plain => "[PLAIN]",
            Self::Tech => "[TECH]",
        }
    }
}

/// Active focus pane inside the workbench split-pane or compact-tab layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivePane {
    /// `[1]` Channels list pane.
    Channels,
    /// `[2]` Signal graph pane, selectable via `2` or `Tab` in compact mode.
    Chart,
    /// `[3]` Diagnostic bins pane.
    Bins,
    /// `[4]` Summary / verified report findings pane.
    Findings,
}

impl ActivePane {
    /// Advances focus to the next pane for the active layout tier.
    #[must_use]
    pub const fn next_for(self, compact: bool) -> Self {
        match (self, compact) {
            (Self::Channels, true) => Self::Chart,
            (Self::Channels | Self::Chart, false) | (Self::Chart, true) => Self::Bins,
            (Self::Bins, _) => Self::Findings,
            (Self::Findings, _) => Self::Channels,
        }
    }

    /// Moves focus to the previous pane for the active layout tier.
    #[must_use]
    pub const fn prev_for(self, compact: bool) -> Self {
        match (self, compact) {
            (Self::Channels, _) => Self::Findings,
            (Self::Chart, _) | (Self::Bins, false) => Self::Channels,
            (Self::Bins, true) => Self::Chart,
            (Self::Findings, _) => Self::Bins,
        }
    }
}

/// Responsive layout tier derived from the live terminal dimensions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutTier {
    /// Full 2-column workbench with 6-row chart for terminals at least 90x28.
    Tall,
    /// 2-column workbench with 4-row chart for terminals at least 78x18.
    Medium,
    /// Single-pane tabbed workbench for terminals smaller than 78x18.
    Compact,
}

#[derive(Debug, Clone, Copy)]
struct LayoutMetrics {
    tier: LayoutTier,
    cols: usize,
    rows: usize,
    left_cols: usize,
    right_cols: usize,
    chart_rows: usize,
    channel_visible_rows: usize,
    launcher_visible_rows: usize,
    findings_visible_rows: usize,
}

impl LayoutMetrics {
    fn from_size(cols: u16, rows: u16) -> Self {
        let cols = usize::from(cols).max(20);
        let rows = usize::from(rows).max(8);
        let tier = if rows >= 28 && cols >= 90 {
            LayoutTier::Tall
        } else if rows >= 18 && cols >= 78 {
            LayoutTier::Medium
        } else {
            LayoutTier::Compact
        };
        let launcher_visible_rows = rows.saturating_sub(4).max(3);
        let (left_cols, right_cols, chart_rows, channel_visible_rows, findings_visible_rows) =
            match tier {
                LayoutTier::Tall => {
                    let left = (cols * 34 / 100).clamp(28, 44);
                    let right = cols.saturating_sub(left).max(32);
                    let f_rows = rows.saturating_sub(20).max(5);
                    (
                        left,
                        right,
                        CHART_ROWS,
                        rows.saturating_sub(4).max(4),
                        f_rows,
                    )
                }
                LayoutTier::Medium => {
                    let left = (cols * 34 / 100).clamp(24, 38);
                    let right = cols.saturating_sub(left).max(32);
                    let f_rows = rows.saturating_sub(16).max(3);
                    (left, right, 5, rows.saturating_sub(4).max(4), f_rows)
                }
                LayoutTier::Compact => {
                    let list_rows = rows.saturating_sub(5).max(3);
                    let raw_plot = rows.saturating_sub(7);
                    let plot_rows = match raw_plot {
                        0..=4 => 3,
                        5..=6 => 5,
                        _ => CHART_ROWS,
                    };
                    (cols, cols, plot_rows, list_rows, list_rows)
                }
            };
        Self {
            tier,
            cols,
            rows,
            left_cols,
            right_cols,
            chart_rows,
            channel_visible_rows,
            launcher_visible_rows,
            findings_visible_rows,
        }
    }

    fn channel_label_width(self) -> usize {
        // Row layout: " {marker} {label:<w} {val:>8}" => 3 + w + 1 + 8 + 1 margin = w + 13.
        self.left_cols.saturating_sub(13).max(6)
    }

    fn chart_plot_width(self) -> usize {
        self.right_cols
            .saturating_sub(1)
            .saturating_sub(12)
            .min(MAX_PLOT_WIDTH)
    }
}

#[derive(Debug, Clone)]
struct ChartCache {
    ch_idx: usize,
    win_start: usize,
    win_end: usize,
    sub_cols: usize,
    sampled: Option<SampledWindow>,
}

/// Current keyboard input mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputMode {
    /// Standard Neovim normal navigation mode.
    Normal,
    /// `/` filter entry mode.
    Filter,
    /// `:` ex-command entry mode for `:help`, `:open`, and `:q`.
    Command,
}

/// Mutable state for the VEDA `OpenTUI` application.
#[derive(Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent modal visibility, compare launcher, and quit flags"
)]
pub struct TuiState {
    /// Active top-level screen.
    pub screen: Screen,
    /// Current directory shown in the interactive launcher.
    pub launcher_dir: PathBuf,
    /// Entries listed in `launcher_dir`.
    pub launcher_entries: Vec<LauncherEntry>,
    /// Live path-autocomplete suggestions when typing a path in the launcher.
    pub path_suggestions: Vec<PathSuggestion>,
    /// Selected index within the filtered launcher list or path suggestions.
    pub selected_entry: usize,
    /// Optional status or validation error message shown in the launcher/footer.
    pub status_message: Option<String>,

    /// Display name of the loaded session file.
    pub session_name: String,
    /// Loaded in-process telemetry session, if any.
    pub session: Option<Session>,
    /// Precomputed deterministic analysis for `session`.
    pub analysis: Option<SessionAnalysis>,
    /// Optional comparison session display name for side-by-side delta mode.
    pub compare_name: Option<String>,
    /// Optional second loaded telemetry session for side-by-side comparison.
    pub compare_session: Option<Session>,
    /// Precomputed deterministic analysis for `compare_session`.
    pub compare_analysis: Option<SessionAnalysis>,
    /// When `true`, opening a `.TC`/`.CSV` from the launcher loads it as the comparison session.
    pub launcher_compare_mode: bool,
    /// Validated diagnostic report, if loaded and verified by `veda_core::validate`.
    pub report: Option<DiagnosticReport>,

    /// Selected index within the currently filtered channel list.
    pub selected_channel: usize,
    /// Up to 3 pinned session channel indices rendered as synchronized stacked lanes.
    pub pinned_channels: Vec<usize>,
    /// Deterministic driving-phase regions detected for the active session.
    pub driving_regions: Vec<DrivingRegion>,
    /// Horizontal marquee tick for the currently selected channel label only.
    pub label_scroll_tick: usize,
    /// Active responsive layout tier: `Tall`, `Medium`, or `Compact`.
    pub layout_tier: LayoutTier,
    /// Current chart plot width in columns, used for 1-column-per-press scrubbing.
    pub chart_plot_width: usize,
    /// Selected index within `report.findings`.
    pub selected_finding: usize,
    /// Highlighted evidence window `(start_frame, end_frame)` from the active finding.
    pub evidence_window: Option<(usize, usize)>,
    /// Active zoomed frame window `(start_frame, end_frame)`, or `None` for full recording.
    pub view_window: Option<(usize, usize)>,
    /// Active zero-based telemetry frame cursor.
    pub cursor_frame: usize,
    /// Active focused pane in [`Screen::Workbench`].
    pub active_pane: ActivePane,
    /// Active deterministic bin view in pane `[3]`.
    pub bin_view: BinView,
    /// Active report/text register.
    pub register: Register,
    /// Current keyboard input mode.
    pub mode: InputMode,
    /// Active `/` filter query string.
    pub filter_query: String,
    /// Active `:` command buffer.
    pub command_buf: String,
    /// Whether the `?` / `:help` overlay is visible.
    pub show_help: bool,
    /// Whether the `i` inline sensor glossary card is visible.
    pub show_sensor_info: bool,
    /// Optional `(header, body)` overlay populated by `:plugin` or `:plugin-verify`.
    pub plugin_overlay: Option<(String, String)>,
    /// All loaded clean-room wiring schematic diagrams from `veda_core::schematics`.
    pub locator_diagrams: Vec<SchematicDiagram>,
    /// Selected circuit index within `locator_diagrams`.
    pub locator_circuit: usize,
    /// Selected probe pin index within the active schematic diagram.
    pub locator_pin: usize,
    /// Selected What-If fault outcome index within the active schematic diagram.
    pub locator_fault: usize,
    /// Screen restored when closing [`Screen::Locator`] via `Esc`.
    pub locator_return_screen: Screen,
    /// Whether a quit action was requested.
    pub should_quit: bool,

    filtered_channels: Vec<usize>,
    chart_cache: Option<ChartCache>,
}

impl TuiState {
    /// Creates initial workbench state for an already-loaded `session`.
    #[must_use]
    pub fn new(session_name: String, session: Session) -> Self {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let mut state = Self {
            screen: Screen::Workbench,
            launcher_dir: cwd,
            launcher_entries: Vec::new(),
            path_suggestions: Vec::new(),
            selected_entry: 0,
            status_message: None,
            session_name: String::new(),
            session: None,
            analysis: None,
            compare_name: None,
            compare_session: None,
            compare_analysis: None,
            launcher_compare_mode: false,
            report: None,
            selected_channel: 0,
            pinned_channels: Vec::new(),
            driving_regions: Vec::new(),
            label_scroll_tick: 0,
            layout_tier: LayoutTier::Tall,
            chart_plot_width: 60,
            selected_finding: 0,
            evidence_window: None,
            view_window: None,
            cursor_frame: 0,
            active_pane: ActivePane::Channels,
            bin_view: BinView::Airflow,
            register: Register::Tech,
            mode: InputMode::Normal,
            filter_query: String::new(),
            command_buf: String::new(),
            show_help: false,
            show_sensor_info: false,
            plugin_overlay: None,
            locator_diagrams: all_schematics(),
            locator_circuit: 0,
            locator_pin: 0,
            locator_fault: 0,
            locator_return_screen: Screen::Workbench,
            should_quit: false,
            filtered_channels: Vec::new(),
            chart_cache: None,
        };
        state.load_session(session_name, session);
        state
    }

    /// Creates initial state starting on the interactive [`Screen::Launcher`] in `dir`.
    #[must_use]
    pub fn launcher(dir: PathBuf) -> Self {
        let launcher_entries = list_launcher_entries(&dir);
        Self {
            screen: Screen::Launcher,
            launcher_dir: dir,
            launcher_entries,
            path_suggestions: Vec::new(),
            selected_entry: 0,
            status_message: None,
            session_name: "(no session)".to_owned(),
            session: None,
            analysis: None,
            compare_name: None,
            compare_session: None,
            compare_analysis: None,
            launcher_compare_mode: false,
            report: None,
            selected_channel: 0,
            pinned_channels: Vec::new(),
            driving_regions: Vec::new(),
            label_scroll_tick: 0,
            layout_tier: LayoutTier::Tall,
            chart_plot_width: 60,
            selected_finding: 0,
            evidence_window: None,
            view_window: None,
            cursor_frame: 0,
            active_pane: ActivePane::Channels,
            bin_view: BinView::Airflow,
            register: Register::Tech,
            mode: InputMode::Normal,
            filter_query: String::new(),
            command_buf: String::new(),
            show_help: false,
            show_sensor_info: false,
            plugin_overlay: None,
            locator_diagrams: all_schematics(),
            locator_circuit: 0,
            locator_pin: 0,
            locator_fault: 0,
            locator_return_screen: Screen::Launcher,
            should_quit: false,
            filtered_channels: Vec::new(),
            chart_cache: None,
        }
    }

    /// Replaces the active telemetry session and resets all session-scoped state and caches.
    pub fn load_session(&mut self, name: String, session: Session) {
        let analysis = analyze_session(&session);
        let driving_regions = classify_driving_phases(&session, &analysis);
        let default_ch = default_channel_index(&session);
        let start_frame = initial_cursor_frame(&session);
        self.session_name = name;
        self.session = Some(session);
        self.analysis = Some(analysis);
        self.driving_regions = driving_regions;
        self.pinned_channels.clear();
        self.report = None;
        self.selected_channel = default_ch;
        self.label_scroll_tick = 0;
        self.selected_finding = 0;
        self.cursor_frame = start_frame;
        self.evidence_window = None;
        self.view_window = None;
        self.filter_query.clear();
        self.status_message = None;
        self.chart_cache = None;
        self.rebuild_filtered_channels();
        self.screen = Screen::Workbench;
    }

    fn rebuild_filtered_channels(&mut self) {
        let Some(ref session) = self.session else {
            self.filtered_channels.clear();
            return;
        };
        let needle = self.filter_query.trim().to_ascii_lowercase();
        self.filtered_channels = session
            .channels()
            .iter()
            .enumerate()
            .filter(|(_, ch)| {
                needle.is_empty()
                    || ch.label().to_ascii_lowercase().contains(&needle)
                    || ch.id().as_str().to_ascii_lowercase().contains(&needle)
            })
            .map(|(idx, _)| idx)
            .collect();
    }

    fn sampled_window_for(
        &mut self,
        ch_idx: usize,
        win_start: usize,
        win_end: usize,
        sub_cols: usize,
    ) -> Option<&SampledWindow> {
        let hit = self.chart_cache.as_ref().is_some_and(|c| {
            c.ch_idx == ch_idx
                && c.win_start == win_start
                && c.win_end == win_end
                && c.sub_cols == sub_cols
        });
        if !hit {
            let sampled = self.session.as_ref().and_then(|session| {
                let ch = session.channels().get(ch_idx)?;
                sample_window_buckets(session, ch, win_start, win_end, sub_cols)
            });
            self.chart_cache = Some(ChartCache {
                ch_idx,
                win_start,
                win_end,
                sub_cols,
                sampled,
            });
        }
        self.chart_cache.as_ref().and_then(|c| c.sampled.as_ref())
    }

    /// Attaches a pre-validated [`DiagnosticReport`] to this state.
    #[must_use]
    pub fn with_validated_report(mut self, report: DiagnosticReport) -> Self {
        self.report = Some(report);
        self
    }

    /// Attaches a second recording for side-by-side deterministic delta comparison.
    #[must_use]
    pub fn with_comparison_session(mut self, name: String, session: Session) -> Self {
        self.load_comparison_session(name, session);
        self
    }

    /// Loads or replaces the `Drive B` comparison recording for side-by-side deltas.
    pub fn load_comparison_session(&mut self, name: String, session: Session) {
        let analysis = analyze_session(&session);
        self.status_message = Some(format!(
            "Comparing {} vs {name} (:uncompare to exit)",
            self.session_name
        ));
        self.compare_name = Some(name);
        self.compare_session = Some(session);
        self.compare_analysis = Some(analysis);
        self.launcher_compare_mode = false;
        self.screen = Screen::Workbench;
    }

    /// Exits side-by-side comparison mode and returns to single-recording views.
    pub fn clear_comparison(&mut self) {
        self.compare_name = None;
        self.compare_session = None;
        self.compare_analysis = None;
        self.launcher_compare_mode = false;
        self.status_message = Some("Exited comparison mode".to_owned());
    }

    /// Returns cached channel indices matching the active `/` filter query.
    #[must_use]
    pub fn filtered_channel_indices(&self) -> &[usize] {
        &self.filtered_channels
    }

    /// Returns launcher entry indices matching the active `/` filter query.
    #[must_use]
    pub fn filtered_launcher_indices(&self) -> Vec<usize> {
        let needle = self.filter_query.trim().to_ascii_lowercase();
        self.launcher_entries
            .iter()
            .enumerate()
            .filter(|(_, e)| needle.is_empty() || e.label.to_ascii_lowercase().contains(&needle))
            .map(|(idx, _)| idx)
            .collect()
    }

    /// Returns the currently active wiring schematic diagram, if any.
    #[must_use]
    pub fn active_schematic(&self) -> Option<&SchematicDiagram> {
        self.locator_diagrams.get(self.locator_circuit)
    }

    /// Opens [`Screen::Locator`], optionally selecting a schematic by slug or node identifier.
    pub fn open_locator(&mut self, slug: Option<&str>) {
        if self.screen != Screen::Locator {
            self.locator_return_screen = self.screen;
        }
        self.show_help = false;
        self.show_sensor_info = false;
        self.plugin_overlay = None;
        if let Some(raw) = slug {
            let key = raw.trim().to_ascii_lowercase();
            if !key.is_empty() {
                if let Some(idx) = self
                    .locator_diagrams
                    .iter()
                    .position(|d| d.slug == key || d.node_ids.iter().any(|n| n == &key))
                {
                    self.locator_circuit = idx;
                    self.locator_pin = 0;
                    self.locator_fault = 0;
                    self.status_message = None;
                } else {
                    self.status_message = Some(format!(
                        "Unknown schematic slug: {}",
                        sanitize_for_terminal(raw.trim())
                    ));
                }
            }
        }
        self.screen = Screen::Locator;
    }

    /// Selects a wiring schematic circuit by index and resets pin and fault selection.
    pub fn select_locator_circuit(&mut self, idx: usize) {
        let len = self.locator_diagrams.len();
        if len == 0 {
            return;
        }
        self.locator_circuit = idx % len;
        self.locator_pin = 0;
        self.locator_fault = 0;
        self.status_message = None;
    }

    /// Advances to the next wiring schematic circuit, wrapping around.
    pub fn next_locator_circuit(&mut self) {
        let len = self.locator_diagrams.len();
        if len > 0 {
            self.select_locator_circuit((self.locator_circuit + 1) % len);
        }
    }

    /// Moves to the previous wiring schematic circuit, wrapping around.
    pub fn prev_locator_circuit(&mut self) {
        let len = self.locator_diagrams.len();
        if len > 0 {
            self.select_locator_circuit((self.locator_circuit + len - 1) % len);
        }
    }

    /// Cycles through the active schematic's What-If fault outcomes.
    pub fn cycle_locator_fault(&mut self) {
        let len = self
            .active_schematic()
            .map_or(0, |d| d.fault_outcomes.len());
        if len > 0 {
            self.locator_fault = (self.locator_fault + 1) % len;
        }
    }

    /// Applies a centralized Neovim [`TuiAction`] to this state.
    pub fn apply_action(&mut self, action: TuiAction) {
        match action {
            TuiAction::EnterFilter => {
                self.show_help = false;
                self.mode = InputMode::Filter;
                return;
            }
            TuiAction::EnterCommand => {
                self.show_help = false;
                self.command_buf.clear();
                self.mode = InputMode::Command;
                return;
            }
            TuiAction::ToggleRegister => {
                self.register = self.register.toggled();
                return;
            }
            TuiAction::ToggleHelp => {
                self.show_sensor_info = false;
                self.show_help = !self.show_help;
                return;
            }
            TuiAction::ToggleSensorInfo => {
                if self.screen == Screen::Workbench && self.session.is_some() {
                    self.show_help = false;
                    self.show_sensor_info = !self.show_sensor_info;
                }
                return;
            }
            TuiAction::OpenLauncher => {
                self.show_help = false;
                self.launcher_compare_mode = false;
                self.filter_query.clear();
                self.rebuild_filtered_channels();
                self.launcher_entries = list_launcher_entries(&self.launcher_dir);
                self.selected_entry = 0;
                self.screen = Screen::Launcher;
                return;
            }
            TuiAction::OpenCompareLauncher => {
                if self.session.is_none() {
                    self.status_message =
                        Some("Load a primary .TC or .CSV session before comparing".to_owned());
                    return;
                }
                self.show_help = false;
                self.launcher_compare_mode = true;
                self.filter_query.clear();
                self.rebuild_filtered_channels();
                self.launcher_entries = list_launcher_entries(&self.launcher_dir);
                self.selected_entry = 0;
                self.screen = Screen::Launcher;
                return;
            }
            TuiAction::OpenLocator => {
                self.open_locator(None);
                return;
            }
            TuiAction::Escape => {
                let had_overlay =
                    self.show_help || self.show_sensor_info || self.plugin_overlay.is_some();
                self.show_help = false;
                self.show_sensor_info = false;
                self.plugin_overlay = None;
                self.mode = InputMode::Normal;
                if !had_overlay {
                    if self.screen == Screen::Locator {
                        self.screen = self.locator_return_screen;
                    } else if self.screen == Screen::Launcher && self.session.is_some() {
                        self.launcher_compare_mode = false;
                        self.screen = Screen::Workbench;
                    }
                }
                return;
            }
            TuiAction::Quit => {
                self.should_quit = true;
                return;
            }
            _ => {}
        }

        match self.screen {
            Screen::Launcher => self.apply_launcher_action(action),
            Screen::Workbench => self.apply_workbench_action(action),
            Screen::Locator => self.apply_locator_action(action),
        }
    }

    fn apply_locator_action(&mut self, action: TuiAction) {
        let pin_len = self.active_schematic().map_or(0, |d| d.pins.len());
        match action {
            TuiAction::MoveDown if pin_len > 0 => {
                self.locator_pin = (self.locator_pin + 1) % pin_len;
            }
            TuiAction::MoveUp if pin_len > 0 => {
                self.locator_pin = (self.locator_pin + pin_len - 1) % pin_len;
            }
            TuiAction::JumpTop => {
                self.locator_pin = 0;
            }
            TuiAction::JumpBottom if pin_len > 0 => {
                self.locator_pin = pin_len - 1;
            }
            TuiAction::FramePrev | TuiAction::PrevLocatorCircuit => {
                self.prev_locator_circuit();
            }
            TuiAction::FrameNext | TuiAction::NextLocatorCircuit => {
                self.next_locator_circuit();
            }
            TuiAction::CycleLocatorFault => {
                self.cycle_locator_fault();
            }
            _ => {}
        }
    }

    fn apply_launcher_action(&mut self, action: TuiAction) {
        if !self.path_suggestions.is_empty() {
            let len = self.path_suggestions.len();
            match action {
                TuiAction::MoveDown => self.selected_entry = (self.selected_entry + 1) % len,
                TuiAction::MoveUp => self.selected_entry = (self.selected_entry + len - 1) % len,
                TuiAction::JumpTop => self.selected_entry = 0,
                TuiAction::JumpBottom => self.selected_entry = len - 1,
                TuiAction::Confirm => {
                    let chosen = self.path_suggestions[self.selected_entry.min(len - 1)].clone();
                    self.open_typed_path(&chosen.full_path);
                }
                _ => {}
            }
            return;
        }

        let visible = self.filtered_launcher_indices();
        let len = visible.len();

        match action {
            TuiAction::MoveDown if len > 0 => {
                self.selected_entry = (self.selected_entry + 1) % len;
            }
            TuiAction::MoveUp if len > 0 => {
                self.selected_entry = (self.selected_entry + len - 1) % len;
            }
            TuiAction::JumpTop => self.selected_entry = 0,
            TuiAction::JumpBottom if len > 0 => self.selected_entry = len - 1,
            TuiAction::PageDown if len > 0 => {
                self.selected_entry = (self.selected_entry + 5).min(len - 1);
            }
            TuiAction::PageUp => {
                self.selected_entry = self.selected_entry.saturating_sub(5);
            }
            TuiAction::FramePrev => {
                if let Some(parent) = self.launcher_dir.parent().map(Path::to_path_buf) {
                    self.enter_directory(parent);
                }
            }
            TuiAction::Confirm => {
                if let Some(&entry_idx) = visible.get(self.selected_entry) {
                    let entry = self.launcher_entries[entry_idx].clone();
                    self.open_launcher_entry(&entry);
                }
            }
            _ => {}
        }
    }

    fn open_typed_path(&mut self, raw: &str) {
        let expanded = expand_tilde(raw.trim());
        let candidate = Path::new(&expanded);
        let resolved = if candidate.is_absolute() {
            candidate.to_path_buf()
        } else {
            self.launcher_dir.join(candidate)
        };
        if resolved.is_dir() {
            self.enter_directory(resolved);
            return;
        }
        let label = resolved
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(raw)
            .to_owned();
        let entry = LauncherEntry {
            label,
            path: resolved,
            is_dir: false,
            size_bytes: 0,
        };
        self.open_launcher_entry(&entry);
    }

    fn refresh_path_suggestions(&mut self) {
        if self.screen == Screen::Launcher && !self.filter_query.trim().is_empty() {
            self.path_suggestions = suggest_paths(&self.filter_query, &self.launcher_dir);
        } else {
            self.path_suggestions.clear();
        }
        self.clamp_selection();
    }

    fn apply_workbench_action(&mut self, action: TuiAction) {
        let ch_len = self.filtered_channel_indices().len();
        let finding_len = self.report.as_ref().map_or(0, |r| r.findings.len());
        let max_frame = self
            .session
            .as_ref()
            .map_or(0, |s| s.frame_count().saturating_sub(1));

        let compact = self.layout_tier == LayoutTier::Compact;
        match action {
            TuiAction::MoveDown => match self.active_pane {
                ActivePane::Channels | ActivePane::Chart if ch_len > 0 => {
                    self.selected_channel = (self.selected_channel + 1) % ch_len;
                    self.label_scroll_tick = 0;
                }
                ActivePane::Findings if finding_len > 0 => {
                    self.selected_finding = (self.selected_finding + 1) % finding_len;
                }
                ActivePane::Bins => self.bin_view = self.bin_view.next(),
                _ => {}
            },
            TuiAction::MoveUp => match self.active_pane {
                ActivePane::Channels | ActivePane::Chart if ch_len > 0 => {
                    self.selected_channel = (self.selected_channel + ch_len - 1) % ch_len;
                    self.label_scroll_tick = 0;
                }
                ActivePane::Findings if finding_len > 0 => {
                    self.selected_finding = (self.selected_finding + finding_len - 1) % finding_len;
                }
                ActivePane::Bins => self.bin_view = self.bin_view.next(),
                _ => {}
            },
            TuiAction::FramePrev => {
                let step = self.column_scrub_step(max_frame);
                self.scrub_cursor(-step, max_frame);
            }
            TuiAction::FrameNext => {
                let step = self.column_scrub_step(max_frame);
                self.scrub_cursor(step, max_frame);
            }
            TuiAction::FramePrevFine => {
                self.scrub_cursor(-1, max_frame);
            }
            TuiAction::FrameNextFine => {
                self.scrub_cursor(1, max_frame);
            }
            TuiAction::FramePrevFast => {
                let step = self.fast_scrub_step(max_frame);
                self.scrub_cursor(-step, max_frame);
            }
            TuiAction::FrameNextFast => {
                let step = self.fast_scrub_step(max_frame);
                self.scrub_cursor(step, max_frame);
            }
            TuiAction::ZoomIn => self.zoom_in(max_frame),
            TuiAction::ZoomOut => self.zoom_out(max_frame),
            TuiAction::ZoomReset => self.view_window = None,
            TuiAction::JumpPeak => self.jump_to_channel_peak(max_frame),
            TuiAction::TogglePin => self.toggle_pin_selected_channel(),
            TuiAction::NextRegion => self.jump_to_region(true, max_frame),
            TuiAction::PrevRegion => self.jump_to_region(false, max_frame),
            TuiAction::JumpTop => match self.active_pane {
                ActivePane::Channels | ActivePane::Chart => {
                    self.selected_channel = 0;
                    self.label_scroll_tick = 0;
                }
                ActivePane::Findings => self.selected_finding = 0,
                ActivePane::Bins => {}
            },
            TuiAction::JumpBottom => match self.active_pane {
                ActivePane::Channels | ActivePane::Chart if ch_len > 0 => {
                    self.selected_channel = ch_len - 1;
                    self.label_scroll_tick = 0;
                }
                ActivePane::Findings if finding_len > 0 => self.selected_finding = finding_len - 1,
                _ => {}
            },
            TuiAction::PageDown => {
                if matches!(self.active_pane, ActivePane::Channels | ActivePane::Chart)
                    && ch_len > 0
                {
                    self.selected_channel = (self.selected_channel + 5).min(ch_len - 1);
                    self.label_scroll_tick = 0;
                }
            }
            TuiAction::PageUp => {
                if matches!(self.active_pane, ActivePane::Channels | ActivePane::Chart) {
                    self.selected_channel = self.selected_channel.saturating_sub(5);
                    self.label_scroll_tick = 0;
                }
            }
            TuiAction::NextPane => self.active_pane = self.active_pane.next_for(compact),
            TuiAction::PrevPane => self.active_pane = self.active_pane.prev_for(compact),
            TuiAction::FocusChannels => self.active_pane = ActivePane::Channels,
            TuiAction::FocusChart => self.active_pane = ActivePane::Chart,
            TuiAction::FocusBins => self.active_pane = ActivePane::Bins,
            TuiAction::FocusFindings => self.active_pane = ActivePane::Findings,
            TuiAction::CycleBinView => self.bin_view = self.bin_view.next(),
            TuiAction::Confirm => self.jump_to_selected_finding(),
            _ => {}
        }
    }

    fn column_scrub_step(&self, max_frame: usize) -> isize {
        let span = match self.view_window {
            Some((a, b)) => b.saturating_sub(a),
            None => max_frame,
        };
        let cols = self.chart_plot_width.max(1);
        let step = span.div_ceil(cols).max(1);
        isize::try_from(step).unwrap_or(1)
    }

    fn fast_scrub_step(&self, max_frame: usize) -> isize {
        let span = match self.view_window {
            Some((a, b)) => b.saturating_sub(a),
            None => max_frame,
        };
        let col_step = self.column_scrub_step(max_frame).unsigned_abs();
        let step = (span / 10).max(col_step.saturating_mul(2)).max(2);
        isize::try_from(step).unwrap_or(10)
    }

    fn scrub_cursor(&mut self, delta: isize, max_frame: usize) {
        let next = if delta < 0 {
            self.cursor_frame.saturating_sub(delta.unsigned_abs())
        } else {
            self.cursor_frame
                .saturating_add(delta.unsigned_abs())
                .min(max_frame)
        };
        self.cursor_frame = next;
        self.ensure_cursor_in_window(max_frame);
    }

    fn ensure_cursor_in_window(&mut self, max_frame: usize) {
        let Some((a, b)) = self.view_window else {
            return;
        };
        let span = b.saturating_sub(a);
        if self.cursor_frame < a {
            let new_a = self.cursor_frame;
            self.view_window = Some((new_a, (new_a + span).min(max_frame)));
        } else if self.cursor_frame > b {
            let new_b = self.cursor_frame.min(max_frame);
            self.view_window = Some((new_b.saturating_sub(span), new_b));
        }
    }

    fn zoom_in(&mut self, max_frame: usize) {
        if max_frame < 12 {
            return;
        }
        let (cur_a, cur_b) = self.view_window.unwrap_or((0, max_frame));
        let cur_span = cur_b.saturating_sub(cur_a);
        let next_span = (cur_span / 2).max(12);
        let half = next_span / 2;
        let start = self
            .cursor_frame
            .saturating_sub(half)
            .min(max_frame.saturating_sub(next_span));
        let end = (start + next_span).min(max_frame);
        self.view_window = Some((start, end));
    }

    fn zoom_out(&mut self, max_frame: usize) {
        let Some((cur_a, cur_b)) = self.view_window else {
            return;
        };
        let next_span = cur_b.saturating_sub(cur_a).saturating_mul(2).max(24);
        if next_span >= max_frame {
            self.view_window = None;
            return;
        }
        let half = next_span / 2;
        let start = self
            .cursor_frame
            .saturating_sub(half)
            .min(max_frame.saturating_sub(next_span));
        let end = (start + next_span).min(max_frame);
        self.view_window = Some((start, end));
    }

    fn jump_to_channel_peak(&mut self, max_frame: usize) {
        let Some(ref session) = self.session else {
            return;
        };
        let filtered = self.filtered_channel_indices();
        let Some(&ch_idx) = filtered.get(self.selected_channel) else {
            return;
        };
        if let Some(peak_frame) = channel_peak_frame(session, ch_idx) {
            self.cursor_frame = peak_frame.min(max_frame);
            self.ensure_cursor_in_window(max_frame);
        }
    }

    fn toggle_pin_selected_channel(&mut self) {
        let filtered = self.filtered_channel_indices();
        let Some(&ch_idx) = filtered.get(self.selected_channel) else {
            return;
        };
        if let Some(pos) = self.pinned_channels.iter().position(|&c| c == ch_idx) {
            self.pinned_channels.remove(pos);
            let remaining = self.pinned_channels.len();
            self.status_message = if remaining == 0 {
                Some("Unpinned last channel (back to single-lane view)".to_owned())
            } else {
                Some(format!("Unpinned channel ({remaining} pinned)"))
            };
        } else if self.pinned_channels.len() < MAX_PINNED_CHANNELS {
            self.pinned_channels.push(ch_idx);
            let count = self.pinned_channels.len();
            self.status_message = Some(format!(
                "Pinned channel {count}/{MAX_PINNED_CHANNELS} (Space to unpin)"
            ));
        } else {
            self.status_message = Some(format!(
                "Max {MAX_PINNED_CHANNELS} pinned channels (unpin one with Space first)"
            ));
        }
    }

    fn jump_to_region(&mut self, forward: bool, max_frame: usize) {
        if self.driving_regions.is_empty() {
            self.status_message = Some("No driving phases detected in this session".to_owned());
            return;
        }
        let target = if forward {
            self.driving_regions
                .iter()
                .find(|r| r.start_frame.as_usize() > self.cursor_frame)
                .or_else(|| self.driving_regions.first())
                .copied()
        } else {
            self.driving_regions
                .iter()
                .rev()
                .find(|r| r.start_frame.as_usize() < self.cursor_frame)
                .or_else(|| self.driving_regions.last())
                .copied()
        };
        if let Some(region) = target {
            let start = region.start_frame.as_usize().min(max_frame);
            let end = region.end_frame.as_usize().min(max_frame);
            self.cursor_frame = start;
            self.ensure_cursor_in_window(max_frame);
            let label = match self.register {
                Register::Plain => region.phase.plain_label(),
                Register::Tech => region.phase.short_label(),
            };
            self.status_message = Some(format!("Phase: {label} (F{start}-F{end})"));
        }
    }

    fn jump_to_selected_finding(&mut self) {
        let Some((finding_id, raw_start, raw_end)) = self
            .report
            .as_ref()
            .and_then(|r| r.findings.get(self.selected_finding))
            .and_then(|f| finding_frame_range(f).map(|(a, b)| (f.id.clone(), a, b)))
        else {
            return;
        };
        let max_frame = self
            .session
            .as_ref()
            .map_or(0, |s| s.frame_count().saturating_sub(1));
        let start = raw_start.min(raw_end).min(max_frame);
        let end = raw_start.max(raw_end).min(max_frame);
        self.cursor_frame = start;
        self.evidence_window = Some((start, end));
        if let Some((va, vb)) = self.view_window {
            let win_span = vb.saturating_sub(va);
            if end.saturating_sub(start) > win_span {
                self.view_window = None;
            } else {
                self.ensure_cursor_in_window(max_frame);
            }
        }
        self.status_message = Some(format!("Jumped to {finding_id} evidence F{start}-F{end}"));
    }

    fn enter_directory(&mut self, dir: PathBuf) {
        self.launcher_dir = dir;
        self.launcher_entries = list_launcher_entries(&self.launcher_dir);
        self.path_suggestions.clear();
        self.selected_entry = 0;
        self.filter_query.clear();
        self.rebuild_filtered_channels();
        self.status_message = None;
    }

    fn open_launcher_entry(&mut self, entry: &LauncherEntry) {
        if entry.is_dir {
            self.enter_directory(entry.path.clone());
            return;
        }
        let is_json = entry
            .path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("json"));

        if is_json {
            let Some(ref session) = self.session else {
                self.status_message = Some(
                    "Load a .TC or .CSV session first before loading a report.json".to_owned(),
                );
                return;
            };
            match load_validated_report(session, &entry.path) {
                Ok(report) => {
                    self.report = Some(report);
                    self.selected_finding = 0;
                    self.evidence_window = None;
                    self.status_message = Some(format!("Validated report: {}", entry.label));
                    self.screen = Screen::Workbench;
                }
                Err(err) => {
                    self.status_message = Some(format!("Refused unvalidated report: {err}"));
                }
            }
            return;
        }

        match load_session_in_process(&entry.path) {
            Ok((name, session)) => {
                if self.launcher_compare_mode && self.session.is_some() {
                    self.load_comparison_session(name, session);
                } else {
                    self.load_session(name, session);
                }
            }
            Err(err) => {
                self.status_message = Some(sanitize_for_terminal(&err.to_string()));
            }
        }
    }

    fn clamp_selection(&mut self) {
        match self.screen {
            Screen::Launcher => {
                let count = if self.path_suggestions.is_empty() {
                    self.filtered_launcher_indices().len()
                } else {
                    self.path_suggestions.len()
                };
                if count == 0 {
                    self.selected_entry = 0;
                } else if self.selected_entry >= count {
                    self.selected_entry = count - 1;
                }
            }
            Screen::Workbench => {
                let count = self.filtered_channel_indices().len();
                if count == 0 {
                    self.selected_channel = 0;
                } else if self.selected_channel >= count {
                    self.selected_channel = count - 1;
                }
            }
            Screen::Locator => {
                let pin_count = self.active_schematic().map_or(0, |d| d.pins.len());
                if pin_count == 0 {
                    self.locator_pin = 0;
                } else if self.locator_pin >= pin_count {
                    self.locator_pin = pin_count - 1;
                }
                let fault_count = self
                    .active_schematic()
                    .map_or(0, |d| d.fault_outcomes.len());
                if fault_count == 0 {
                    self.locator_fault = 0;
                } else if self.locator_fault >= fault_count {
                    self.locator_fault = fault_count - 1;
                }
            }
        }
    }

    fn handle_text_mode_key(&mut self, key: &KeyEvent) -> bool {
        let plain_char =
            !key.modifiers.contains(Modifiers::CTRL) && !key.modifiers.contains(Modifiers::ALT);
        match self.mode {
            InputMode::Normal => false,
            InputMode::Filter => {
                match key.code {
                    KeyCode::Escape => {
                        self.mode = InputMode::Normal;
                    }
                    KeyCode::Enter => {
                        self.mode = InputMode::Normal;
                        if self.screen == Screen::Launcher && !self.filter_query.trim().is_empty() {
                            if self.path_suggestions.is_empty() {
                                let raw = self.filter_query.clone();
                                if raw.contains('/') || raw.starts_with('~') {
                                    self.open_typed_path(&raw);
                                }
                            } else {
                                let idx = self.selected_entry.min(self.path_suggestions.len() - 1);
                                let full = self.path_suggestions[idx].full_path.clone();
                                self.open_typed_path(&full);
                            }
                        }
                    }
                    KeyCode::Tab if self.screen == Screen::Launcher => {
                        if let Some(completed) = apply_bash_tab(
                            &self.filter_query,
                            &self.path_suggestions,
                            self.selected_entry,
                        ) {
                            self.filter_query = completed;
                            self.refresh_path_suggestions();
                        }
                    }
                    KeyCode::Down if self.screen == Screen::Launcher => {
                        let len = if self.path_suggestions.is_empty() {
                            self.filtered_launcher_indices().len()
                        } else {
                            self.path_suggestions.len()
                        };
                        if len > 0 {
                            self.selected_entry = (self.selected_entry + 1).min(len - 1);
                        }
                    }
                    KeyCode::Up if self.screen == Screen::Launcher => {
                        self.selected_entry = self.selected_entry.saturating_sub(1);
                    }
                    KeyCode::Backspace => {
                        let _ = self.filter_query.pop();
                        if self.screen == Screen::Workbench {
                            self.rebuild_filtered_channels();
                        }
                        self.refresh_path_suggestions();
                    }
                    KeyCode::Char(ch) if plain_char => {
                        self.filter_query.push(ch);
                        if self.screen == Screen::Workbench {
                            self.rebuild_filtered_channels();
                        }
                        self.refresh_path_suggestions();
                    }
                    _ => {}
                }
                true
            }
            InputMode::Command => {
                match key.code {
                    KeyCode::Escape => {
                        self.command_buf.clear();
                        self.mode = InputMode::Normal;
                    }
                    KeyCode::Backspace => {
                        let _ = self.command_buf.pop();
                    }
                    KeyCode::Enter => {
                        let raw_cmd = self.command_buf.trim().to_owned();
                        self.command_buf.clear();
                        self.mode = InputMode::Normal;
                        self.execute_ex_command(&raw_cmd);
                    }
                    KeyCode::Char(ch) if plain_char => {
                        self.command_buf.push(ch);
                    }
                    _ => {}
                }
                true
            }
        }
    }

    fn execute_ex_command(&mut self, raw_cmd: &str) {
        if let Some(arg) = raw_cmd.strip_prefix("plugin-verify ") {
            self.run_plugin_verify_command(arg.trim());
            return;
        }
        if let Some(arg) = raw_cmd.strip_prefix("plugin ") {
            self.run_plugin_preview_command(arg.trim());
            return;
        }
        if let Some(arg) = raw_cmd
            .strip_prefix("compare ")
            .or_else(|| raw_cmd.strip_prefix("cmp "))
        {
            let path = expand_tilde(arg.trim());
            if self.session.is_none() {
                self.status_message =
                    Some("Load a primary .TC or .CSV session before comparing".to_owned());
            } else {
                match load_session_in_process(Path::new(&path)) {
                    Ok((name, session)) => {
                        self.load_comparison_session(name, session);
                    }
                    Err(err) => {
                        self.status_message = Some(sanitize_for_terminal(&err.to_string()));
                    }
                }
            }
            return;
        }
        let lower = raw_cmd.to_ascii_lowercase();
        if let Some(arg) = lower
            .strip_prefix("schematic ")
            .or_else(|| lower.strip_prefix("locator "))
        {
            self.open_locator(Some(arg.trim()));
            return;
        }
        match lower.as_str() {
            "help" | "h" => self.show_help = true,
            "open" | "o" => self.apply_action(TuiAction::OpenLauncher),
            "compare" | "cmp" => self.apply_action(TuiAction::OpenCompareLauncher),
            "uncompare" | "clear-compare" => self.clear_comparison(),
            "locator" | "schematic" => self.open_locator(None),
            "q" | "quit" => self.should_quit = true,
            _ => {}
        }
    }

    fn run_plugin_verify_command(&mut self, raw_path: &str) {
        let expanded = expand_tilde(raw_path);
        let path = Path::new(&expanded);
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(err) => {
                self.status_message = Some(sanitize_for_terminal(&format!(
                    "Plugin verify failed: {err}"
                )));
                return;
            }
        };
        let sha256 = veda_core::data_pack::data_pack_sha256(&bytes);
        let short_sha: String = sha256.chars().take(16).collect();
        let is_wasm = bytes.starts_with(b"\0asm")
            || path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("wasm"));

        if is_wasm {
            if let Err(msg) = veda_core::wasm_runtime::validate_wasm_binary(&bytes) {
                self.status_message = Some(sanitize_for_terminal(&msg));
                return;
            }
            let manifest_text = match veda_core::wasm_runtime::extract_manifest_from_wasm(&bytes) {
                Ok(Some(t)) => t,
                Ok(None) => {
                    self.status_message =
                        Some("WASM binary has no embedded veda_manifest custom section".to_owned());
                    return;
                }
                Err(msg) => {
                    self.status_message = Some(sanitize_for_terminal(&msg));
                    return;
                }
            };
            match veda_core::plugin::parse_manifest_toml(&manifest_text) {
                Ok(m) => {
                    let body = format!(
                        "Valid WASM Plugin\nID: {}\nName: {}\nVersion: {}\nPanels: {} | Pages: {}\nSHA-256: {}...",
                        m.id,
                        m.name,
                        m.version,
                        m.ui_panels.len(),
                        m.ui_pages.len(),
                        short_sha
                    );
                    self.status_message = Some(format!("Verified plugin {} v{}", m.id, m.version));
                    self.plugin_overlay = Some((format!("Plugin Verify: {}", m.id), body));
                }
                Err(msg) => self.status_message = Some(sanitize_for_terminal(&msg)),
            }
        } else if let Ok(text) = std::str::from_utf8(&bytes) {
            let res = if text.contains("[manifest]") {
                veda_core::data_pack::parse_data_pack_toml(text).map(|p| {
                    (
                        p.manifest.id,
                        p.manifest.name,
                        p.manifest.version,
                        format!(
                            "Valid Data Pack\nSpecs: {} | OEM DTCs: {}\nSHA-256: {}...",
                            p.vehicle_specs.len(),
                            p.oem_dtcs.len(),
                            short_sha
                        ),
                    )
                })
            } else {
                veda_core::plugin::parse_manifest_toml(text).map(|m| {
                    (
                        m.id,
                        m.name,
                        m.version,
                        format!(
                            "Valid Manifest ({})\nPanels: {} | Pages: {}\nSHA-256: {}...",
                            m.tier.label(),
                            m.ui_panels.len(),
                            m.ui_pages.len(),
                            short_sha
                        ),
                    )
                })
            };
            match res {
                Ok((id, name, ver, body)) => {
                    self.status_message = Some(format!("Verified {id} v{ver}"));
                    self.plugin_overlay = Some((format!("Plugin Verify: {name}"), body));
                }
                Err(msg) => self.status_message = Some(sanitize_for_terminal(&msg)),
            }
        } else {
            self.status_message = Some("File must be valid UTF-8 TOML or .wasm".to_owned());
        }
    }

    fn run_plugin_preview_command(&mut self, raw_path: &str) {
        let expanded = expand_tilde(raw_path);
        let bytes = match std::fs::read(Path::new(&expanded)) {
            Ok(b) => b,
            Err(err) => {
                self.status_message =
                    Some(sanitize_for_terminal(&format!("Plugin load failed: {err}")));
                return;
            }
        };
        let report = veda_core::wasm_runtime::invoke_wasm_plugin(
            &bytes,
            "render_panel",
            &serde_json::json!({}),
            veda_core::wasm_runtime::WasmLimits::default(),
        );
        if report.status != veda_core::wasm_runtime::WasmStatus::Ok {
            let msg = report
                .error
                .unwrap_or_else(|| "WASM plugin execution failed".to_owned());
            self.status_message = Some(sanitize_for_terminal(&msg));
            return;
        }
        let Some(out) = report.output else {
            self.status_message = Some("Plugin returned no UI output".to_owned());
            return;
        };
        match veda_core::plugin_ui::Panel::from_json_value(out) {
            Ok(panel) => {
                let title = panel.title.clone();
                let body = format!(
                    "{}\nmetrics: mem={}B fuel={} dur={}ms",
                    panel.render_plain_text(),
                    report.peak_memory_bytes,
                    report.fuel_consumed,
                    report.duration_ms
                );
                self.status_message = Some(format!("Plugin: {title}"));
                self.plugin_overlay = Some((format!("Plugin: {title}"), body));
            }
            Err(msg) => self.status_message = Some(sanitize_for_terminal(&msg)),
        }
    }
}

fn open_regular_file(path: &Path, max_bytes: u64) -> Result<File, TuiError> {
    let file = File::open(path).map_err(|source| TuiError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let meta = file.metadata().map_err(|source| TuiError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    if !meta.is_file() {
        return Err(TuiError::NonRegularFile {
            path: path.to_path_buf(),
        });
    }
    if meta.len() > max_bytes {
        return Err(TuiError::FileTooLarge {
            path: path.to_path_buf(),
            max_bytes,
        });
    }
    Ok(file)
}

fn read_bounded_bytes(path: &Path, max_bytes: u64) -> Result<Vec<u8>, TuiError> {
    let file = open_regular_file(path, max_bytes)?;
    let mut buf = Vec::new();
    let read = file
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|source| TuiError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    if u64::try_from(read).unwrap_or(u64::MAX) > max_bytes {
        return Err(TuiError::FileTooLarge {
            path: path.to_path_buf(),
            max_bytes,
        });
    }
    Ok(buf)
}

/// Loads a `.TC` or `.CSV` session in-process via `veda-core`.
///
/// Enforces regular-file and [`MAX_SESSION_BYTES`] safety bounds before
/// parsing.
///
/// # Errors
///
/// Returns [`TuiError`] if the file is non-regular, exceeds the size cap,
/// cannot be read, or fails to parse.
pub fn load_session_in_process(path: &Path) -> Result<(String, Session), TuiError> {
    let name = sanitize_for_terminal(
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("session"),
    );
    let is_csv = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("csv"));

    let session = if is_csv {
        let file = open_regular_file(path, MAX_SESSION_BYTES)?;
        let mut reader = BufReader::new(file.take(MAX_SESSION_BYTES.saturating_add(1)));
        let parsed = parse_csv(&mut reader).map_err(|source| TuiError::CsvParse {
            path: path.to_path_buf(),
            source,
        })?;
        if reader.into_inner().limit() == 0 {
            return Err(TuiError::FileTooLarge {
                path: path.to_path_buf(),
                max_bytes: MAX_SESSION_BYTES,
            });
        }
        parsed
    } else {
        let bytes = read_bounded_bytes(path, MAX_SESSION_BYTES)?;
        parse_tc(&bytes).map_err(|source| TuiError::TcParse {
            path: path.to_path_buf(),
            source,
        })?
    };

    Ok((name, session))
}

/// Loads and validates a `report.json` against `session` via `veda_core::validate`.
///
/// Enforces regular-file and [`MAX_REPORT_BYTES`] safety bounds and refuses any
/// report that fails contract or deterministic telemetry checks.
///
/// # Errors
///
/// Returns [`TuiError`] if the file is non-regular, exceeds the size cap,
/// cannot be read, or fails guardrail or contract validation.
pub fn load_validated_report(session: &Session, path: &Path) -> Result<DiagnosticReport, TuiError> {
    let bytes = read_bounded_bytes(path, MAX_REPORT_BYTES)?;
    let raw = String::from_utf8(bytes).map_err(|e| TuiError::Io {
        path: path.to_path_buf(),
        source: io::Error::new(io::ErrorKind::InvalidData, e),
    })?;
    let validation = validate_report_json(session, &raw, ValidationOptions::new());
    if !validation.valid {
        return Err(TuiError::ReportValidation {
            path: path.to_path_buf(),
            violations: validation.violations,
        });
    }
    parse_report_json(&raw).map_err(|source| TuiError::ReportContract {
        path: path.to_path_buf(),
        source,
    })
}

#[derive(Clone)]
struct UiWidgets {
    top_bar: Text,
    compact_tabs: Text,
    launcher_view: View,
    launcher_splash: View,
    launcher_hdr: Text,
    launcher_list: Text,
    workbench_view: View,
    left_pane: View,
    left_hdr: Text,
    channel_col_hdr: Text,
    channel_list: Text,
    right_pane: View,
    chart_section: View,
    chart_hdr: Text,
    regions_bar: Text,
    chart_body: Text,
    lane1_hdr: Text,
    lane1_body: Text,
    lane2_hdr: Text,
    lane2_body: Text,
    chart_note: Text,
    bins_section: View,
    bins_hdr: Text,
    bins_body: Text,
    findings_section: View,
    findings_hdr: Text,
    findings_body: Text,
    locator_view: View,
    locator_tabs: TabSelect,
    locator_hdr: Text,
    locator_canvas: Custom<SchematicCanvas>,
    locator_fault_bar: Text,
    locator_pin_table: Table,
    bottom_bar: Text,
    help_modal: View,
    help_ctx_hdr: Text,
    help_ctx_keys: Text,
    help_ctx_desc: Text,
    sensor_info_modal: View,
    sensor_info_hdr: Text,
    sensor_info_body: Text,
}

/// Mounts the compact Ghostty Apple Dark VEDA TUI onto `app` and wires Neovim keybindings.
#[must_use]
pub fn build_tui(app: &App, initial: TuiState) -> Rc<RefCell<TuiState>> {
    build_tui_with_palette(app, initial, Palette::apple_dark())
}

/// Mounts the VEDA TUI onto `app` using a resolved [`Palette`].
///
/// The palette may come from TOML config, `VEDA_THEME`, or `--theme`.
#[must_use]
pub fn build_tui_with_palette(
    app: &App,
    initial: TuiState,
    palette: Palette,
) -> Rc<RefCell<TuiState>> {
    let state = Rc::new(RefCell::new(initial));
    let widgets = build_widgets(app, palette, &state.borrow().locator_diagrams);

    let (init_cols, init_rows) = app.size();
    let metrics = LayoutMetrics::from_size(init_cols, init_rows);
    {
        let mut s = state.borrow_mut();
        s.layout_tier = metrics.tier;
        s.chart_plot_width = metrics.chart_plot_width();
    }
    refresh_ui(&mut state.borrow_mut(), &widgets, palette, metrics);
    wire_events(app, &state, widgets, palette);
    state
}

struct RightPaneWidgets {
    right_pane: View,
    chart_section: View,
    chart_hdr: Text,
    regions_bar: Text,
    chart_body: Text,
    lane1_hdr: Text,
    lane1_body: Text,
    lane2_hdr: Text,
    lane2_body: Text,
    chart_note: Text,
    bins_section: View,
    bins_hdr: Text,
    bins_body: Text,
    findings_section: View,
    findings_hdr: Text,
    findings_body: Text,
}

struct LocatorWidgets {
    view: View,
    tabs: TabSelect,
    hdr: Text,
    canvas: Custom<SchematicCanvas>,
    fault_bar: Text,
    pin_table: Table,
}

fn build_locator_view(
    app: &App,
    palette: Palette,
    diagrams: &[SchematicDiagram],
) -> LocatorWidgets {
    let tabs = TabSelect::new(app)
        .options(circuit_tab_options(diagrams))
        .tab_width(18)
        .show_underline(false)
        .show_description(false)
        .show_arrows(true)
        .wrap_selection(true)
        .colors(palette.text_2, palette.surface_1)
        .selected_colors(palette.text, palette.surface_active)
        .arrow_color(palette.accent)
        .height(1);

    let hdr = Text::new(app, "")
        .fg(palette.text)
        .bg(palette.surface_1)
        .height(1);

    let initial_diagram = diagrams
        .first()
        .cloned()
        .unwrap_or_else(|| veda_core::schematics::schematic_for_node("b1s1-o2"));
    let canvas = Custom::new(
        app,
        SchematicCanvas::new(initial_diagram, Register::Tech, palette),
    )
    .grow(1.0)
    .min_height(6);

    let fault_bar = Text::new(app, "")
        .fg(palette.c_trim)
        .bg(palette.surface_1)
        .height(1);

    let pin_table = Table::new(app)
        .set_columns(pin_table_columns(Register::Tech))
        .show_header(true)
        .striped(true)
        .fg(palette.text)
        .stripe_color(palette.surface_1)
        .header_colors(palette.text_2, palette.surface_2)
        .selected_colors(palette.text, palette.surface_active)
        .height(7);

    let view = View::new(app)
        .column()
        .grow(1.0)
        .bg(palette.bg)
        .visible(false)
        .child(&tabs)
        .child(&hdr)
        .child(&canvas)
        .child(&fault_bar)
        .child(&pin_table);

    LocatorWidgets {
        view,
        tabs,
        hdr,
        canvas,
        fault_bar,
        pin_table,
    }
}

fn build_widgets(app: &App, palette: Palette, diagrams: &[SchematicDiagram]) -> UiWidgets {
    let top_bar = Text::new(app, "")
        .fg(palette.text)
        .bg(palette.surface_1)
        .height(1);
    let compact_tabs = Text::new(app, "")
        .fg(palette.text)
        .bg(palette.surface_2)
        .height(1)
        .visible(false);
    let (launcher_view, launcher_splash, launcher_hdr, launcher_list) =
        build_launcher_view(app, palette);
    let (left_pane, left_hdr, channel_col_hdr, channel_list) = build_left_pane(app, palette);
    let right = build_right_pane(app, palette);
    let locator = build_locator_view(app, palette, diagrams);

    let workbench_view = View::new(app)
        .row()
        .grow(1.0)
        .bg(palette.bg)
        .child(&left_pane)
        .child(&right.right_pane);
    let bottom_bar = Text::new(app, "")
        .fg(palette.text_3)
        .bg(palette.surface_1)
        .height(1);
    let (help_modal, help_ctx_hdr, help_ctx_keys, help_ctx_desc) = build_help_modal(app, palette);
    let (sensor_info_modal, sensor_info_hdr, sensor_info_body) =
        build_sensor_info_modal(app, palette);

    app.root()
        .column()
        .bg(palette.bg)
        .add(&top_bar)
        .add(&compact_tabs)
        .add(&launcher_view)
        .add(&workbench_view)
        .add(&locator.view)
        .add(&bottom_bar)
        .add(&help_modal)
        .add(&sensor_info_modal);

    UiWidgets {
        top_bar,
        compact_tabs,
        launcher_view,
        launcher_splash,
        launcher_hdr,
        launcher_list,
        workbench_view,
        left_pane,
        left_hdr,
        channel_col_hdr,
        channel_list,
        right_pane: right.right_pane,
        chart_section: right.chart_section,
        chart_hdr: right.chart_hdr,
        regions_bar: right.regions_bar,
        chart_body: right.chart_body,
        lane1_hdr: right.lane1_hdr,
        lane1_body: right.lane1_body,
        lane2_hdr: right.lane2_hdr,
        lane2_body: right.lane2_body,
        chart_note: right.chart_note,
        bins_section: right.bins_section,
        bins_hdr: right.bins_hdr,
        bins_body: right.bins_body,
        findings_section: right.findings_section,
        findings_hdr: right.findings_hdr,
        findings_body: right.findings_body,
        locator_view: locator.view,
        locator_tabs: locator.tabs,
        locator_hdr: locator.hdr,
        locator_canvas: locator.canvas,
        locator_fault_bar: locator.fault_bar,
        locator_pin_table: locator.pin_table,
        bottom_bar,
        help_modal,
        help_ctx_hdr,
        help_ctx_keys,
        help_ctx_desc,
        sensor_info_modal,
        sensor_info_hdr,
        sensor_info_body,
    }
}

fn build_left_pane(app: &App, palette: Palette) -> (View, Text, Text, Text) {
    let left_hdr = Text::new(app, "")
        .fg(palette.text)
        .bg(palette.surface_active)
        .height(1);
    let channel_col_hdr = Text::new(app, "")
        .fg(palette.text_3)
        .bg(palette.surface_1)
        .height(1);
    let channel_list = Text::new(app, "")
        .fg(palette.text_2)
        .bg(palette.surface_1)
        .grow(1.0);
    let left_pane = View::new(app)
        .column()
        .width(Length::percent(34.0))
        .bg(palette.surface_1)
        .child(&left_hdr)
        .child(&channel_col_hdr)
        .child(&channel_list);
    (left_pane, left_hdr, channel_col_hdr, channel_list)
}

fn build_right_pane(app: &App, palette: Palette) -> RightPaneWidgets {
    let chart_hdr = Text::new(app, " [2] SIGNAL GRAPH")
        .fg(palette.text)
        .bg(palette.surface_1)
        .height(1);
    let regions_bar = Text::new(app, "")
        .fg(palette.text_2)
        .bg(palette.surface_1)
        .height(1);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "CHART_ROWS + 2 is a small constant (9)"
    )]
    let chart_height = (CHART_ROWS + 2) as u16;
    let chart_body = Text::new(app, "")
        .fg(palette.c_trim)
        .bg(palette.bg)
        .height(chart_height);
    let lane1_hdr = Text::new(app, "")
        .fg(palette.text_2)
        .bg(palette.surface_1)
        .height(1)
        .visible(false);
    let lane1_body = Text::new(app, "")
        .fg(palette.c_map)
        .bg(palette.bg)
        .height(3)
        .visible(false);
    let lane2_hdr = Text::new(app, "")
        .fg(palette.text_2)
        .bg(palette.surface_1)
        .height(1)
        .visible(false);
    let lane2_body = Text::new(app, "")
        .fg(palette.c_lam)
        .bg(palette.bg)
        .height(5)
        .visible(false);
    let chart_note = Text::new(app, "")
        .fg(palette.text_2)
        .bg(palette.surface_1)
        .height(1);
    let chart_section = View::new(app)
        .column()
        .bg(palette.bg)
        .child(&chart_hdr)
        .child(&regions_bar)
        .child(&chart_body)
        .child(&lane1_hdr)
        .child(&lane1_body)
        .child(&lane2_hdr)
        .child(&lane2_body)
        .child(&chart_note);

    let bins_hdr = Text::new(app, "")
        .fg(palette.text_2)
        .bg(palette.surface_1)
        .height(1);
    let bins_body = Text::new(app, "").fg(palette.text).bg(palette.bg).grow(1.0);
    let bins_section = View::new(app)
        .column()
        .grow(1.0)
        .bg(palette.bg)
        .child(&bins_hdr)
        .child(&bins_body);

    let findings_hdr = Text::new(app, " [4] SUMMARY")
        .fg(palette.text_2)
        .bg(palette.surface_1)
        .height(1);
    let findings_body = Text::new(app, "").fg(palette.text).bg(palette.bg).grow(1.0);
    let findings_section = View::new(app)
        .column()
        .grow(1.0)
        .bg(palette.bg)
        .child(&findings_hdr)
        .child(&findings_body);

    let right_pane = View::new(app)
        .column()
        .grow(1.0)
        .bg(palette.bg)
        .child(&chart_section)
        .child(&bins_section)
        .child(&findings_section);
    RightPaneWidgets {
        right_pane,
        chart_section,
        chart_hdr,
        regions_bar,
        chart_body,
        lane1_hdr,
        lane1_body,
        lane2_hdr,
        lane2_body,
        chart_note,
        bins_section,
        bins_hdr,
        bins_body,
        findings_section,
        findings_hdr,
        findings_body,
    }
}

fn build_launcher_view(app: &App, palette: Palette) -> (View, View, Text, Text) {
    let bezel = Color::rgb(0x2e, 0x3b, 0x4e);
    let ascii_rows: [(&str, Color); 18] = [
        ("   .:====================================:.", bezel),
        (" .=----------------------------------------=.", bezel),
        (" :                                          :", bezel),
        (
            " :   @@@@@@@                    @@@@@@@     :",
            Color::rgb(0xe0, 0xf6, 0xff),
        ),
        (
            " :   %%%%%%%                    %%%%%%%     :",
            Color::rgb(0x8a, 0xe0, 0xff),
        ),
        (" :                                          :", bezel),
        (
            " :     #######                #######       :",
            Color::rgb(0x5a, 0xc8, 0xfa),
        ),
        (
            " :     *******                *******       :",
            Color::rgb(0x38, 0x9d, 0xff),
        ),
        (" :                                          :", bezel),
        (
            " :       *******            *******         :",
            Color::rgb(0x38, 0x9d, 0xff),
        ),
        (
            " :         +++++++        +++++++           :",
            Color::rgb(0x0a, 0x84, 0xff),
        ),
        (" :                                          :", bezel),
        (
            " :           +++++++    +++++++             :",
            Color::rgb(0x0a, 0x84, 0xff),
        ),
        (
            " :              ############                :",
            Color::rgb(0x08, 0x69, 0xcb),
        ),
        (" :                                          :", bezel),
        (
            " :    ===  ===  ===  ===  ===  %%%  %%%     :",
            Color::rgb(0x64, 0xd2, 0xff),
        ),
        (" '=----------------------------------------='", bezel),
        ("   ':====================================:'", bezel),
    ];

    let mut bg_inner = View::new(app)
        .column()
        .align_items(Align::Center)
        .justify(Justify::Center)
        .grow(1.0);
    for (line, color) in ascii_rows {
        let row = Text::new(app, line).fg(color).height(1);
        bg_inner = bg_inner.child(&row);
    }
    let launcher_splash = View::new(app)
        .column()
        .absolute()
        .width(Length::percent(100.0))
        .height(Length::percent(100.0))
        .child(&bg_inner);

    let launcher_hdr = Text::new(app, "")
        .fg(palette.text)
        .bg(palette.surface_active)
        .height(1);
    let launcher_list = Text::new(app, "").fg(palette.text_2).grow(1.0);
    let fg_col = View::new(app)
        .column()
        .grow(1.0)
        .child(&launcher_hdr)
        .child(&launcher_list);

    let launcher_view = View::new(app)
        .column()
        .grow(1.0)
        .bg(palette.bg)
        .child(&launcher_splash)
        .child(&fg_col);
    (launcher_view, launcher_splash, launcher_hdr, launcher_list)
}

fn build_help_group_block(app: &App, palette: Palette, group_name: &str) -> View {
    let mut keys = Vec::new();
    let mut descs = Vec::new();
    for entry in help_entries() {
        if entry.group == group_name {
            keys.push(entry.keys);
            descs.push(entry.description);
        }
    }
    #[expect(
        clippy::cast_possible_truncation,
        reason = "each help group has at most 8 static rows"
    )]
    let row_count = keys.len().max(1) as u16;
    let heading = Text::new(app, group_name.to_ascii_uppercase())
        .fg(palette.text_3)
        .bg(palette.surface_2)
        .height(1);
    let key_col = Text::new(app, keys.join("\n"))
        .fg(palette.text)
        .bg(palette.surface_2)
        .width(12)
        .height(row_count);
    let desc_col = Text::new(app, descs.join("\n"))
        .fg(palette.text_2)
        .bg(palette.surface_2)
        .width(34)
        .height(row_count);
    let table = View::new(app)
        .row()
        .bg(palette.surface_2)
        .child(&key_col)
        .child(&desc_col);
    View::new(app)
        .column()
        .bg(palette.surface_2)
        .child(&heading)
        .child(&table)
}

fn build_help_modal(app: &App, palette: Palette) -> (View, Text, Text, Text) {
    let title_row = Text::new(app, "VEDA TUI Keybindings   (Esc or ? to close)")
        .fg(palette.text)
        .bg(palette.surface_2)
        .height(1);

    let help_ctx_hdr = Text::new(app, "")
        .fg(palette.c_map)
        .bg(palette.surface_1)
        .height(1);
    let help_ctx_keys = Text::new(app, "")
        .fg(palette.text)
        .bg(palette.surface_1)
        .width(12)
        .height(4);
    let help_ctx_desc = Text::new(app, "")
        .fg(palette.text_2)
        .bg(palette.surface_1)
        .width(78)
        .height(4);
    let ctx_table = View::new(app)
        .row()
        .bg(palette.surface_1)
        .child(&help_ctx_keys)
        .child(&help_ctx_desc);
    let ctx_card = View::new(app)
        .column()
        .bg(palette.surface_1)
        .padding(1)
        .child(&help_ctx_hdr)
        .child(&ctx_table);

    let nav_block = build_help_group_block(app, palette, "Navigate");
    let files_block = build_help_group_block(app, palette, "Files & Reports");
    let graph_block = build_help_group_block(app, palette, "Graph & Zoom");

    let left_col = View::new(app)
        .column()
        .bg(palette.surface_2)
        .child(&nav_block)
        .child(&Text::new(app, "").bg(palette.surface_2).height(1))
        .child(&files_block);
    let right_col = View::new(app)
        .column()
        .bg(palette.surface_2)
        .child(&graph_block);
    let ref_columns = View::new(app)
        .row()
        .bg(palette.surface_2)
        .child(&left_col)
        .child(
            &Text::new(app, "  ")
                .bg(palette.surface_2)
                .width(2)
                .height(1),
        )
        .child(&right_col);

    let modal = View::new(app)
        .column()
        .border(BorderStyle::Single)
        .title(" Help ")
        .bg(palette.surface_2)
        .padding(1)
        .absolute()
        .visible(false)
        .child(&title_row)
        .child(&ctx_card)
        .child(&Text::new(app, "").bg(palette.surface_2).height(1))
        .child(&ref_columns);

    (modal, help_ctx_hdr, help_ctx_keys, help_ctx_desc)
}

fn context_help_for(state: &TuiState) -> (&'static str, &'static [(&'static str, &'static str)]) {
    if state.screen == Screen::Launcher {
        return (
            "ACTIVE VIEW: SESSION LAUNCHER",
            &[
                ("j/k  ↑/↓", "Move file or directory selection"),
                ("/", "Type path (+ Tab bash autocomplete)"),
                ("Enter", "Open .TC / .CSV session or verified report"),
                ("← / h", "Go up to parent directory"),
            ],
        );
    }
    if state.screen == Screen::Locator {
        return (
            "ACTIVE VIEW: WIRING & CIRCUIT LOCATOR",
            &[
                ("j/k  ↑/↓", "Select probe pin and highlight wire"),
                ("[/]  h/l", "Switch across all 10 wiring circuits"),
                ("f", "Cycle What-If fault simulation scenarios"),
                ("r / Esc", "Toggle Plain/Tech or return to previous view"),
            ],
        );
    }
    match state.active_pane {
        ActivePane::Channels => (
            "ACTIVE PANE: [1] CHANNELS",
            &[
                ("j/k  ↑/↓", "Select sensor channel"),
                ("Space", "Pin / unpin stacked lane (up to 3)"),
                ("/", "Filter channels by name or ID"),
                ("p", "Jump cursor to selected channel peak"),
            ],
        ),
        ActivePane::Chart => (
            "ACTIVE PANE: [2] SIGNAL GRAPH",
            &[
                ("h/l  ←/→", "Scrub cursor 1 col (, / . for 1 frame)"),
                ("+ / - / 0", "Zoom time window in / out / reset"),
                ("]r / [r", "Jump to next / previous driving phase"),
                ("p", "Jump cursor to channel peak"),
            ],
        ),
        ActivePane::Bins => (
            "ACTIVE PANE: [3] DIAGNOSTIC BINS",
            &[
                ("b", "Cycle Airflow / MAP / RPM bin tables"),
                ("h/l  ←/→", "Scrub session time cursor"),
                ("r", "Toggle Plain English / Shop Tech"),
                ("Tab / 1-4", "Switch active pane"),
            ],
        ),
        ActivePane::Findings => (
            "ACTIVE PANE: [4] SUMMARY & REPORT",
            &[
                ("j/k  ↑/↓", "Select validated diagnostic finding"),
                ("Enter", "Jump graph straight to finding evidence"),
                ("r", "Toggle Plain English / Shop Tech"),
                ("o / :open", "Load a verified report.json"),
            ],
        ),
    }
}

fn resolve_direct_action(state: &TuiState, key: &KeyEvent) -> Option<TuiAction> {
    if state.mode != InputMode::Normal || state.show_help || key.modifiers != Modifiers::NONE {
        return None;
    }
    match (state.screen, key.code) {
        (Screen::Workbench, KeyCode::Char(' ')) if state.active_pane == ActivePane::Channels => {
            Some(TuiAction::TogglePin)
        }
        (Screen::Locator, KeyCode::Char('[')) => Some(TuiAction::PrevLocatorCircuit),
        (Screen::Locator, KeyCode::Char(']')) => Some(TuiAction::NextLocatorCircuit),
        _ => None,
    }
}

fn wire_events(app: &App, state: &Rc<RefCell<TuiState>>, widgets: UiWidgets, palette: Palette) {
    let state_for_km = Rc::clone(state);
    let keymap = build_neovim_keymap(move |action| {
        state_for_km.borrow_mut().apply_action(action);
    });

    let state_for_key = Rc::clone(state);
    let widgets_for_key = widgets.clone();
    app.on_key(move |cx, key| {
        let (cols, rows) = cx.app().size();
        let metrics = LayoutMetrics::from_size(cols, rows);
        {
            let mut s = state_for_key.borrow_mut();
            s.layout_tier = metrics.tier;
            s.chart_plot_width = metrics.chart_plot_width();
        }
        let handled_text = state_for_key.borrow_mut().handle_text_mode_key(key);
        if !handled_text {
            let direct_action = resolve_direct_action(&state_for_key.borrow(), key);
            if let Some(action) = direct_action {
                state_for_key.borrow_mut().apply_action(action);
            } else {
                let _ = keymap.handle_key(key);
            }
        }
        let mut s = state_for_key.borrow_mut();
        refresh_ui(&mut s, &widgets_for_key, palette, metrics);
        if s.should_quit {
            cx.quit();
        }
    });

    let state_for_resize = Rc::clone(state);
    let widgets_for_resize = widgets.clone();
    app.on_resize(move |_cx, cols, rows| {
        let metrics = LayoutMetrics::from_size(cols, rows);
        let mut s = state_for_resize.borrow_mut();
        s.layout_tier = metrics.tier;
        s.chart_plot_width = metrics.chart_plot_width();
        refresh_ui(&mut s, &widgets_for_resize, palette, metrics);
    });

    for (hdr, target_pane) in [
        (&widgets.left_hdr, ActivePane::Channels),
        (&widgets.chart_hdr, ActivePane::Chart),
        (&widgets.bins_hdr, ActivePane::Bins),
        (&widgets.findings_hdr, ActivePane::Findings),
    ] {
        let state_for_click = Rc::clone(state);
        let widgets_for_click = widgets.clone();
        hdr.on_click(move |cx, _ev| {
            let (cols, rows) = cx.app().size();
            let metrics = LayoutMetrics::from_size(cols, rows);
            let mut s = state_for_click.borrow_mut();
            if s.screen == Screen::Workbench && s.mode == InputMode::Normal {
                s.active_pane = target_pane;
                s.layout_tier = metrics.tier;
                s.chart_plot_width = metrics.chart_plot_width();
            }
            refresh_ui(&mut s, &widgets_for_click, palette, metrics);
        });
    }

    // Tick only when the selected channel label overflows its column, and
    // refresh only the channel list so chart, bins, and findings are never rescanned.
    let state_for_tick = Rc::clone(state);
    let widgets_for_tick = widgets;
    let _ = app.set_interval(Duration::from_millis(300), move |cx| {
        let (cols, rows) = cx.app().size();
        let metrics = LayoutMetrics::from_size(cols, rows);
        let mut s = state_for_tick.borrow_mut();
        let channels_visible =
            metrics.tier != LayoutTier::Compact || s.active_pane == ActivePane::Channels;
        let should_scroll = s.screen == Screen::Workbench
            && s.mode == InputMode::Normal
            && !s.show_help
            && channels_visible
            && selected_label_exceeds(&s, metrics.channel_label_width());
        if should_scroll {
            s.label_scroll_tick = s.label_scroll_tick.wrapping_add(1);
            if let Some(ref session) = s.session {
                let ch_bg = if s.active_pane == ActivePane::Channels {
                    palette.surface_active
                } else {
                    palette.surface_1
                };
                refresh_channel_list(
                    &s,
                    session,
                    s.filtered_channel_indices(),
                    &widgets_for_tick,
                    ch_bg,
                    metrics,
                );
            }
        }
    });
}

fn selected_label_exceeds(state: &TuiState, label_width: usize) -> bool {
    let Some(ref session) = state.session else {
        return false;
    };
    let filtered = state.filtered_channel_indices();
    let Some(&ch_idx) = filtered.get(state.selected_channel) else {
        return false;
    };
    session.channels()[ch_idx].label().chars().count() > label_width
}

fn format_top_bar_text(state: &TuiState, max_cols: usize) -> String {
    let total_frames = state.session.as_ref().map_or(0, Session::frame_count);
    let pos_label = match state.register {
        Register::Plain => {
            let cur_ms = state
                .session
                .as_ref()
                .and_then(|s| s.timestamp_ms(FrameIndex::new(state.cursor_frame)))
                .unwrap_or(0);
            let end_ms = state
                .session
                .as_ref()
                .and_then(|s| s.timestamp_ms(FrameIndex::new(total_frames.saturating_sub(1))))
                .unwrap_or(0);
            format!(
                "Time {} / {}",
                format_elapsed_ms(cur_ms),
                format_elapsed_ms(end_ms)
            )
        }
        Register::Tech => format!("F{}/{total_frames}", state.cursor_frame),
    };
    let session_banner = match state.compare_name.as_deref() {
        Some(cmp) => format!("{} vs {cmp}", state.session_name),
        None => state.session_name.clone(),
    };
    truncate_ascii(
        &format!(
            " VEDA TUI | {session_banner} | {pos_label} | {} | ? help",
            state.register.badge()
        ),
        max_cols,
    )
}

fn refresh_ui(state: &mut TuiState, widgets: &UiWidgets, palette: Palette, metrics: LayoutMetrics) {
    widgets
        .top_bar
        .set_text(format_top_bar_text(state, metrics.cols.saturating_sub(1)));

    let is_launcher = state.screen == Screen::Launcher;
    let is_locator = state.screen == Screen::Locator;
    let is_workbench = state.screen == Screen::Workbench;
    let is_compact_wb = is_workbench && metrics.tier == LayoutTier::Compact;
    widgets.compact_tabs.visible(is_compact_wb);
    widgets.launcher_view.visible(is_launcher);
    widgets
        .launcher_splash
        .visible(is_launcher && metrics.cols >= 90 && metrics.rows >= 18);
    widgets.workbench_view.visible(is_workbench);
    widgets.locator_view.visible(is_locator);

    if is_launcher {
        refresh_launcher(state, widgets, metrics);
    } else if is_locator {
        refresh_locator(state, widgets, palette, metrics);
    } else {
        refresh_workbench(state, widgets, palette, metrics);
    }

    let (bottom, bottom_fg) = match state.mode {
        InputMode::Normal => {
            if let Some(ref msg) = state.status_message {
                (format!(" {msg}"), palette.c_trim)
            } else if is_launcher {
                (
                    " ↑↓ select  ← up dir  / path+Tab  Enter open  W locator  ? help  q quit"
                        .to_owned(),
                    palette.text_3,
                )
            } else if is_locator {
                (
                    " j/k pin  [/] or h/l circuit  f fault  r plain/tech  Esc back  ? help  q quit"
                        .to_owned(),
                    palette.text_3,
                )
            } else {
                (
                    context_bottom_hint(state, is_compact_wb).to_owned(),
                    palette.text_3,
                )
            }
        }
        InputMode::Filter => (format!(" /{}", state.filter_query), palette.text),
        InputMode::Command => (format!(" :{}", state.command_buf), palette.text),
    };
    widgets
        .bottom_bar
        .set_text(truncate_ascii(&bottom, metrics.cols.saturating_sub(1)))
        .fg(bottom_fg);
    if state.show_help {
        let (ctx_title, ctx_rows) = context_help_for(state);
        let keys_str = ctx_rows
            .iter()
            .map(|(k, _)| *k)
            .collect::<Vec<_>>()
            .join("\n");
        let desc_str = ctx_rows
            .iter()
            .map(|(_, d)| *d)
            .collect::<Vec<_>>()
            .join("\n");
        widgets.help_ctx_hdr.set_text(ctx_title);
        widgets.help_ctx_keys.set_text(keys_str);
        widgets.help_ctx_desc.set_text(desc_str);
    }
    widgets.help_modal.visible(state.show_help);

    if let Some((ref hdr, ref body)) = state.plugin_overlay {
        widgets.sensor_info_hdr.set_text(hdr.clone());
        widgets.sensor_info_body.set_text(body.clone());
        widgets.sensor_info_modal.visible(true);
    } else if state.show_sensor_info {
        let (hdr, body) = format_selected_sensor_info(state);
        widgets.sensor_info_hdr.set_text(hdr);
        widgets.sensor_info_body.set_text(body);
        widgets.sensor_info_modal.visible(true);
    } else {
        widgets.sensor_info_modal.visible(false);
    }
}

fn build_sensor_info_modal(app: &App, palette: Palette) -> (View, Text, Text) {
    let hdr = Text::new(app, "")
        .fg(palette.c_map)
        .bg(palette.surface_2)
        .width(74)
        .height(1);
    let body = Text::new(app, "")
        .fg(palette.text_2)
        .bg(palette.surface_2)
        .width(74)
        .height(10);
    let modal = View::new(app)
        .column()
        .border(BorderStyle::Single)
        .title(" Sensor Guide (i or Esc to close) ")
        .bg(palette.surface_2)
        .padding(1)
        .absolute()
        .visible(false)
        .child(&hdr)
        .child(&Text::new(app, "").bg(palette.surface_2).height(1))
        .child(&body);
    (modal, hdr, body)
}

fn format_selected_sensor_info(state: &TuiState) -> (String, String) {
    let Some(ref session) = state.session else {
        return ("No session loaded".to_owned(), String::new());
    };
    let ch_opt = state
        .filtered_channel_indices()
        .get(state.selected_channel)
        .and_then(|&idx| session.channels().get(idx));
    let Some(ch) = ch_opt else {
        return ("No sensor selected".to_owned(), String::new());
    };

    let cur_val = format_channel_value(ch, FrameIndex::new(state.cursor_frame));
    let entry = veda_core::glossary::lookup_sensor(ch.label())
        .or_else(|| veda_core::glossary::lookup_sensor(ch.id().as_str()));

    let Some(g) = entry else {
        let hdr = format!("{} (current: {cur_val})", ch.label());
        let body = "No built-in glossary note matched this channel yet.\nUse the /guide page in veda-web to browse all core sensors and fault patterns.".to_owned();
        return (hdr, body);
    };

    let (name, what, norm, hilo) = match state.register {
        Register::Plain => (
            g.name_plain,
            g.what_it_measures_plain,
            g.normal_range_plain,
            g.high_vs_low_plain,
        ),
        Register::Tech => (
            g.name_technical,
            g.what_it_measures_technical,
            g.normal_range_technical,
            g.high_vs_low_technical,
        ),
    };
    let hdr = format!("{name}  [{}]  (now: {cur_val})", g.scope_label);
    let body = format!("Measures:\n  {what}\n\nNormal context:\n  {norm}\n\nHigh / Low:\n  {hilo}");
    (hdr, body)
}

fn context_bottom_hint(state: &TuiState, is_compact: bool) -> &'static str {
    if is_compact {
        return " 1-4/Tab pane  ↑↓ move  ←→ time  +/- zoom  o open  r plain/tech  ? help";
    }
    match state.active_pane {
        ActivePane::Channels => {
            " ↑↓ sensor  Space pin  ←→ time  ]r/[r phase  / filter  o open  ? help  q quit"
        }
        ActivePane::Chart => {
            " ←→ scrub  Shift+←→ fast  +/- zoom  0 reset  p peak  ]r/[r phase  ? help  q quit"
        }
        ActivePane::Bins => {
            " b/↑↓ switch table  ←→ time  Tab/1-4 pane  r plain/tech  o open  ? help  q quit"
        }
        ActivePane::Findings if state.report.is_some() => {
            " ↑↓ finding  Enter jump to graph  r plain/tech  o open  Tab/1-4 pane  ? help  q quit"
        }
        ActivePane::Findings => {
            " o load verified report  r plain/tech  Tab/1-4 pane  ? help  q quit"
        }
    }
}

fn refresh_launcher(state: &TuiState, widgets: &UiWidgets, metrics: LayoutMetrics) {
    let max_w = metrics.cols.saturating_sub(1);
    let hdr_prefix = if state.launcher_compare_mode {
        "COMPARE LAUNCHER"
    } else {
        "SESSION LAUNCHER"
    };
    widgets.launcher_hdr.set_text(truncate_ascii(
        &format!(
            " {hdr_prefix} | {} (/ path + Tab autocomplete, Enter open)",
            state.launcher_dir.display()
        ),
        max_w,
    ));

    let name_w = max_w.saturating_sub(15).clamp(10, 48);
    let visible_count = metrics.launcher_visible_rows.max(1);
    if !state.path_suggestions.is_empty() {
        let total = state.path_suggestions.len();
        let start = if total <= visible_count {
            0
        } else {
            state
                .selected_entry
                .saturating_sub(visible_count / 2)
                .min(total - visible_count)
        };
        let end = (start + visible_count).min(total);
        let mut rows = Vec::with_capacity(end.saturating_sub(start) + 1);
        rows.push(truncate_ascii(
            &format!(" Path: {}", state.filter_query),
            max_w,
        ));
        for (idx, sug) in state
            .path_suggestions
            .iter()
            .enumerate()
            .take(end)
            .skip(start)
        {
            let marker = if idx == state.selected_entry {
                ">"
            } else {
                " "
            };
            let kind = if sug.is_dir { "DIR" } else { "FILE" };
            let name = truncate_ascii(&sug.display, name_w);
            rows.push(truncate_ascii(
                &format!(" {marker} {name:<name_w$} {kind:>6}"),
                max_w,
            ));
        }
        widgets.launcher_list.set_text(rows.join("\n"));
        return;
    }

    let filtered = state.filtered_launcher_indices();
    let total = filtered.len();
    let start = if total <= visible_count {
        0
    } else {
        state
            .selected_entry
            .saturating_sub(visible_count / 2)
            .min(total - visible_count)
    };
    let end = (start + visible_count).min(total);
    let mut rows = Vec::with_capacity(end.saturating_sub(start).max(1));
    for (vis_idx, &entry_idx) in filtered.iter().enumerate().take(end).skip(start) {
        let entry = &state.launcher_entries[entry_idx];
        let marker = if vis_idx == state.selected_entry {
            ">"
        } else {
            " "
        };
        let meta = if entry.is_dir {
            "DIR".to_owned()
        } else {
            format!("{} B", entry.size_bytes)
        };
        let name = truncate_ascii(&entry.label, name_w);
        rows.push(truncate_ascii(
            &format!(" {marker} {name:<name_w$} {meta:>10}"),
            max_w,
        ));
    }
    if rows.is_empty() {
        rows.push("   (no .tc, .csv, or .json files in this directory)".to_owned());
    }
    widgets.launcher_list.set_text(rows.join("\n"));
}

fn refresh_locator(
    state: &TuiState,
    widgets: &UiWidgets,
    palette: Palette,
    metrics: LayoutMetrics,
) {
    let Some(diagram) = state.active_schematic() else {
        return;
    };
    let max_w = metrics.cols.saturating_sub(1);
    widgets.locator_tabs.select(state.locator_circuit);

    let title = match state.register {
        Register::Plain => &diagram.title_plain,
        Register::Tech => &diagram.title_technical,
    };
    let sheet_hdr = format!(
        " WIRING LOCATOR [{}/{}] | {} | {}",
        state.locator_circuit + 1,
        state.locator_diagrams.len(),
        diagram.slug,
        sanitize_for_terminal(title),
    );
    widgets
        .locator_hdr
        .set_text(truncate_ascii(&sheet_hdr, max_w));

    widgets.locator_canvas.update(|canvas| {
        canvas.sync(
            diagram,
            state.locator_pin,
            state.locator_fault,
            state.register,
            palette,
        );
    });

    let fault_line = format_fault_guidance(diagram, state.locator_fault, state.register, max_w);
    widgets.locator_fault_bar.set_text(fault_line);

    let table_rows = pin_table_rows(diagram, state.register);
    let table_h = u16::try_from((table_rows.len() + 1).clamp(3, 8)).unwrap_or(6);
    let max_table_h = u16::try_from(metrics.rows.saturating_sub(10).max(3)).unwrap_or(3);
    widgets
        .locator_pin_table
        .set_columns(pin_table_columns(state.register))
        .set_rows(table_rows)
        .select(if diagram.pins.is_empty() {
            None
        } else {
            Some(state.locator_pin.min(diagram.pins.len() - 1))
        })
        .height(table_h.min(max_table_h));
}

fn refresh_workbench(
    state: &mut TuiState,
    widgets: &UiWidgets,
    palette: Palette,
    metrics: LayoutMetrics,
) {
    if state.session.is_none() {
        return;
    }

    apply_workbench_tier_visibility(state, widgets, metrics);

    let is_compact = metrics.tier == LayoutTier::Compact;
    let show_channels = !is_compact || state.active_pane == ActivePane::Channels;
    let show_chart = !is_compact || state.active_pane == ActivePane::Chart;
    let show_bins = !is_compact || state.active_pane == ActivePane::Bins;
    let show_findings = !is_compact || state.active_pane == ActivePane::Findings;

    let active = state.active_pane;
    let bg_for = |pane: ActivePane| {
        if active == pane {
            palette.surface_active
        } else {
            palette.surface_1
        }
    };

    if show_channels && let Some(ref session) = state.session {
        refresh_channel_list(
            state,
            session,
            state.filtered_channel_indices(),
            widgets,
            bg_for(ActivePane::Channels),
            metrics,
        );
    }

    let right_max_w = metrics.right_cols.saturating_sub(1);
    if show_chart {
        refresh_chart(
            state,
            widgets,
            palette,
            bg_for(ActivePane::Chart),
            metrics,
            right_max_w,
        );
    }
    if show_bins {
        refresh_bins(state, widgets, bg_for(ActivePane::Bins), right_max_w);
    }
    if show_findings {
        refresh_findings(
            state,
            widgets,
            bg_for(ActivePane::Findings),
            right_max_w,
            metrics.findings_visible_rows,
        );
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "dispatches REGIONS track, pinned lanes, compare lanes, or single-lane chart in one pass"
)]
fn refresh_chart(
    state: &mut TuiState,
    widgets: &UiWidgets,
    palette: Palette,
    chart_bg: Color,
    metrics: LayoutMetrics,
    right_max_w: usize,
) {
    let selected_ch_idx = state
        .filtered_channel_indices()
        .get(state.selected_channel)
        .copied();
    let plot_width = right_max_w.saturating_sub(12).min(MAX_PLOT_WIDTH);
    let pinned_count = state.pinned_channels.len();

    if pinned_count == 0
        && let Some(ch_idx) = selected_ch_idx
        && plot_width >= 4
        && let Some(ref session) = state.session
    {
        let (win_start, win_end, _) = resolve_view_window(session.frame_count(), state.view_window);
        let _ = state.sampled_window_for(ch_idx, win_start, win_end, plot_width * 2);
    }

    let Some(ref session) = state.session else {
        return;
    };

    let show_regions = !state.driving_regions.is_empty() && metrics.rows >= 12;
    if show_regions {
        let track = render_regions_track(
            session,
            &state.driving_regions,
            state.view_window,
            state.cursor_frame,
            state.register,
            right_max_w,
        );
        widgets.regions_bar.set_text(track).visible(true);
    } else {
        widgets.regions_bar.visible(false);
    }

    if pinned_count > 1 {
        refresh_pinned_lanes(
            state,
            session,
            widgets,
            palette,
            chart_bg,
            metrics,
            right_max_w,
        );
        return;
    }

    if pinned_count == 0
        && let Some(ref cmp_session) = state.compare_session
    {
        refresh_compare_lanes(
            state,
            session,
            cmp_session,
            selected_ch_idx,
            widgets,
            palette,
            chart_bg,
            metrics,
            right_max_w,
        );
        return;
    }

    widgets.lane1_hdr.visible(false);
    widgets.lane1_body.visible(false);
    widgets.lane2_hdr.visible(false);
    widgets.lane2_body.visible(false);

    let active_ch_idx = state.pinned_channels.first().copied().or(selected_ch_idx);
    let cached = state.chart_cache.as_ref().and_then(|c| {
        let ch_idx = active_ch_idx?;
        let (win_start, win_end, _) = resolve_view_window(session.frame_count(), state.view_window);
        if c.ch_idx == ch_idx
            && c.win_start == win_start
            && c.win_end == win_end
            && c.sub_cols == plot_width * 2
        {
            Some(c.sampled.as_ref())
        } else {
            None
        }
    });

    let chart = build_channel_chart(
        session,
        active_ch_idx,
        state.cursor_frame,
        state.view_window,
        state.evidence_window,
        cached,
        state.register,
        metrics.chart_rows,
        right_max_w,
    );
    #[expect(
        clippy::cast_possible_truncation,
        reason = "metrics.chart_rows is clamped in 3..=7"
    )]
    let chart_h = (metrics.chart_rows + 2) as u16;
    widgets.chart_hdr.set_text(chart.title).bg(chart_bg);
    widgets
        .chart_body
        .set_text(chart.body)
        .fg(palette.trace_color(chart.color_slot))
        .height(chart_h);
    widgets
        .chart_note
        .set_text(chart.annotation)
        .visible(metrics.rows >= 10);
}

fn refresh_pinned_lanes(
    state: &TuiState,
    session: &Session,
    widgets: &UiWidgets,
    palette: Palette,
    chart_bg: Color,
    metrics: LayoutMetrics,
    right_max_w: usize,
) {
    let lanes = &state.pinned_channels;
    let last_slot = lanes.len() - 1;
    let lane_rows = 3usize;

    for (slot, &ch_idx) in lanes.iter().enumerate().take(MAX_PINNED_CHANNELS) {
        let show_x = slot == last_slot;
        let lane_chart = build_channel_chart_lane(
            session,
            Some(ch_idx),
            state.cursor_frame,
            state.view_window,
            state.evidence_window,
            None,
            state.register,
            lane_rows,
            right_max_w,
            show_x,
        );
        #[expect(
            clippy::cast_possible_truncation,
            reason = "lane_rows is 3 so height is 3 or 5"
        )]
        let lane_h = if show_x {
            (lane_rows + 2) as u16
        } else {
            lane_rows as u16
        };
        let color = palette.trace_color(slot);
        let trimmed = lane_chart.title.trim_start_matches(" [2] ");
        match slot {
            0 => {
                let hdr = format!(
                    " [2] PINNED ({}/{}) | {trimmed}",
                    lanes.len(),
                    MAX_PINNED_CHANNELS
                );
                widgets
                    .chart_hdr
                    .set_text(truncate_ascii(&hdr, right_max_w))
                    .bg(chart_bg);
                widgets
                    .chart_body
                    .set_text(lane_chart.body)
                    .fg(color)
                    .height(lane_h);
            }
            1 => {
                widgets
                    .lane1_hdr
                    .set_text(truncate_ascii(&format!(" [P2] {trimmed}"), right_max_w))
                    .visible(true);
                widgets
                    .lane1_body
                    .set_text(lane_chart.body)
                    .fg(color)
                    .height(lane_h)
                    .visible(true);
            }
            _ => {
                widgets
                    .lane2_hdr
                    .set_text(truncate_ascii(&format!(" [P3] {trimmed}"), right_max_w))
                    .visible(true);
                widgets
                    .lane2_body
                    .set_text(lane_chart.body)
                    .fg(color)
                    .height(lane_h)
                    .visible(true);
            }
        }
    }
    if lanes.len() < 3 {
        widgets.lane2_hdr.visible(false);
        widgets.lane2_body.visible(false);
    }
    widgets
        .chart_note
        .set_text(truncate_ascii(
            " Synchronized pinned lanes (Space in [1] to pin/unpin, ]r/[r jump phase)",
            right_max_w,
        ))
        .visible(metrics.rows >= 14);
}

#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "renders stacked Drive A vs Drive B lanes for the active channel"
)]
fn refresh_compare_lanes(
    state: &TuiState,
    primary: &Session,
    compare: &Session,
    selected_ch_idx: Option<usize>,
    widgets: &UiWidgets,
    palette: Palette,
    chart_bg: Color,
    metrics: LayoutMetrics,
    right_max_w: usize,
) {
    let lane_rows = 3usize;
    let chart_a = build_channel_chart_lane(
        primary,
        selected_ch_idx,
        state.cursor_frame,
        state.view_window,
        state.evidence_window,
        None,
        state.register,
        lane_rows,
        right_max_w,
        true,
    );
    let a_name = truncate_ascii(&state.session_name, 14);
    let a_hdr = format!(
        " [2] [A:{a_name}] {}",
        chart_a.title.trim_start_matches(" [2] ")
    );
    widgets
        .chart_hdr
        .set_text(truncate_ascii(&a_hdr, right_max_w))
        .bg(chart_bg);
    widgets
        .chart_body
        .set_text(chart_a.body)
        .fg(palette.trace_color(0))
        .height(5);

    let cmp_ch_idx = selected_ch_idx
        .and_then(|idx| primary.channels().get(idx))
        .and_then(|ch_a| {
            let id_a = ch_a.id().as_str();
            let lbl_a = ch_a.label().to_ascii_lowercase();
            compare
                .channels()
                .iter()
                .position(|ch_b| ch_b.id().as_str() == id_a)
                .or_else(|| {
                    compare
                        .channels()
                        .iter()
                        .position(|ch_b| ch_b.label().to_ascii_lowercase() == lbl_a)
                })
        });

    let b_name = truncate_ascii(state.compare_name.as_deref().unwrap_or("Drive B"), 14);
    if let Some(b_idx) = cmp_ch_idx {
        let max_a = primary.frame_count().saturating_sub(1).max(1);
        let max_b = compare.frame_count().saturating_sub(1);
        let b_cursor = state
            .cursor_frame
            .saturating_mul(max_b)
            .checked_div(max_a)
            .unwrap_or(0)
            .min(max_b);
        let chart_b = build_channel_chart_lane(
            compare,
            Some(b_idx),
            b_cursor,
            None,
            None,
            None,
            state.register,
            lane_rows,
            right_max_w,
            true,
        );
        let b_hdr = format!(
            " [B:{b_name}] {}",
            chart_b.title.trim_start_matches(" [2] ")
        );
        widgets
            .lane1_hdr
            .set_text(truncate_ascii(&b_hdr, right_max_w))
            .visible(true);
        widgets
            .lane1_body
            .set_text(chart_b.body)
            .fg(palette.trace_color(1))
            .height(5)
            .visible(true);
    } else {
        widgets
            .lane1_hdr
            .set_text(truncate_ascii(
                &format!(" [B:{b_name}] (channel not recorded in Drive B)"),
                right_max_w,
            ))
            .visible(true);
        widgets
            .lane1_body
            .set_text(" Select another channel in [1] to compare waveforms.")
            .fg(palette.text_3)
            .height(1)
            .visible(true);
    }
    widgets.lane2_hdr.visible(false);
    widgets.lane2_body.visible(false);
    widgets
        .chart_note
        .set_text(truncate_ascii(
            " Comparing Drive A (top) vs Drive B (bottom)  |  ↑↓ switch sensor  b cycle bins  :uncompare exit",
            right_max_w,
        ))
        .visible(metrics.rows >= 14);
}

fn refresh_bins(state: &TuiState, widgets: &UiWidgets, bins_bg: Color, right_max_w: usize) {
    let cmp_tag = if state.compare_analysis.is_some() {
        " [COMPARE]"
    } else {
        ""
    };
    let bins_title = if state.active_pane == ActivePane::Bins {
        format!(
            " [3] {}{cmp_tag}  (b cycle)",
            state.bin_view.title(state.register)
        )
    } else {
        format!(" [3] {}{cmp_tag}", state.bin_view.title(state.register))
    };
    widgets
        .bins_hdr
        .set_text(truncate_ascii(&bins_title, right_max_w))
        .bg(bins_bg);
    if let (Some(primary), Some(compare)) = (&state.analysis, &state.compare_analysis) {
        let cmp_name = state.compare_name.as_deref().unwrap_or("compare");
        widgets.bins_body.set_text(render_comparison_bins(
            primary,
            compare,
            &state.session_name,
            cmp_name,
            state.bin_view,
            state.register,
            right_max_w,
        ));
    } else if let Some(ref analysis) = state.analysis {
        widgets.bins_body.set_text(render_diagnostic_bins(
            analysis,
            state.bin_view,
            state.register,
            right_max_w,
        ));
    }
}

fn refresh_findings(
    state: &TuiState,
    widgets: &UiWidgets,
    findings_bg: Color,
    right_max_w: usize,
    max_rows: usize,
) {
    if state.report.is_none()
        && let (Some(primary), Some(compare)) = (&state.analysis, &state.compare_analysis)
    {
        let cmp_name = state.compare_name.as_deref().unwrap_or("compare");
        let title = format!(" [4] COMPARISON SUMMARY {}", state.register.badge());
        widgets
            .findings_hdr
            .set_text(truncate_ascii(&title, right_max_w))
            .bg(findings_bg);
        widgets.findings_body.set_text(render_comparison_summary(
            primary,
            compare,
            &state.session_name,
            cmp_name,
            state.register,
            right_max_w,
        ));
        return;
    }

    let finding_title = if let Some(ref rep) = state.report {
        if state.active_pane == ActivePane::Findings {
            format!(
                " [4] VERIFIED REPORT ({}) {}  (Enter jump)",
                rep.findings.len(),
                state.register.badge()
            )
        } else {
            format!(
                " [4] VERIFIED REPORT ({}) {}",
                rep.findings.len(),
                state.register.badge()
            )
        }
    } else if state.active_pane == ActivePane::Findings {
        format!(
            " [4] AUTOMATIC SUMMARY {}  (o load report)",
            state.register.badge()
        )
    } else {
        format!(" [4] AUTOMATIC SUMMARY {}", state.register.badge())
    };
    widgets
        .findings_hdr
        .set_text(truncate_ascii(&finding_title, right_max_w))
        .bg(findings_bg);
    widgets.findings_body.set_text(render_findings(
        state.report.as_ref(),
        state.analysis.as_ref(),
        state.register,
        state.selected_finding,
        right_max_w,
        max_rows,
    ));
}

fn refresh_channel_list(
    state: &TuiState,
    session: &Session,
    filtered: &[usize],
    widgets: &UiWidgets,
    ch_bg: Color,
    metrics: LayoutMetrics,
) {
    let label_w = metrics.channel_label_width();
    let left_title = if state.active_pane == ActivePane::Channels {
        format!(" [1] CHANNELS ({})  (/ filter)", filtered.len())
    } else {
        format!(" [1] CHANNELS ({})", filtered.len())
    };
    widgets
        .left_hdr
        .set_text(truncate_ascii(
            &left_title,
            metrics.left_cols.saturating_sub(1),
        ))
        .bg(ch_bg);

    let (col_left, col_right) = match state.register {
        Register::Plain => ("SENSOR", "NOW"),
        Register::Tech => ("CHANNEL", "VALUE"),
    };
    widgets
        .channel_col_hdr
        .set_text(format!("   {col_left:<label_w$} {col_right:>8}"));

    let frame = FrameIndex::new(state.cursor_frame);
    let visible_count = metrics.channel_visible_rows.max(1);
    let start_row = if filtered.len() <= visible_count {
        0
    } else {
        state
            .selected_channel
            .saturating_sub(visible_count / 2)
            .min(filtered.len() - visible_count)
    };
    let end_row = (start_row + visible_count).min(filtered.len());

    let mut rows = Vec::with_capacity(end_row.saturating_sub(start_row).max(1));
    for (vis_idx, &ch_idx) in filtered.iter().enumerate().take(end_row).skip(start_row) {
        let ch = &session.channels()[ch_idx];
        let is_selected = vis_idx == state.selected_channel;
        let is_pinned = state.pinned_channels.contains(&ch_idx);
        let marker = match (is_selected, is_pinned) {
            (true, true) => "»",
            (true, false) => ">",
            (false, true) => "*",
            (false, false) => " ",
        };
        let cur_val = truncate_ascii(&format_channel_value(ch, frame), 8);
        let label = if is_selected {
            scroll_window(ch.label(), label_w, state.label_scroll_tick)
        } else {
            truncate_ascii(ch.label(), label_w)
        };
        rows.push(format!(" {marker} {label:<label_w$} {cur_val:>8}"));
    }
    if rows.is_empty() {
        rows.push("   (no matching channels)".to_owned());
    }
    widgets.channel_list.set_text(rows.join("\n"));
}

fn apply_workbench_tier_visibility(state: &TuiState, widgets: &UiWidgets, metrics: LayoutMetrics) {
    if metrics.tier == LayoutTier::Compact {
        let tab = |pane: ActivePane, num: &str, name: &str| -> String {
            if state.active_pane == pane {
                format!(">[{num}] {name}<")
            } else {
                format!(" [{num}] {name} ")
            }
        };
        let bar = format!(
            " {} | {} | {} | {}",
            tab(ActivePane::Channels, "1", "Channels"),
            tab(ActivePane::Chart, "2", "Graph"),
            tab(ActivePane::Bins, "3", "Bins"),
            tab(ActivePane::Findings, "4", "Summary")
        );
        widgets
            .compact_tabs
            .set_text(truncate_ascii(&bar, metrics.cols.saturating_sub(1)));

        let show_left = state.active_pane == ActivePane::Channels;
        widgets
            .left_pane
            .visible(show_left)
            .width(Length::percent(100.0));
        widgets.right_pane.visible(!show_left);
        widgets
            .chart_section
            .visible(state.active_pane == ActivePane::Chart);
        widgets
            .bins_section
            .visible(state.active_pane == ActivePane::Bins);
        widgets
            .findings_section
            .visible(state.active_pane == ActivePane::Findings);
    } else {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "left_cols is clamped in 24..=44"
        )]
        let left_w = metrics.left_cols as u16;
        widgets.left_pane.visible(true).width(left_w);
        widgets.right_pane.visible(true);
        widgets.chart_section.visible(true);
        widgets.bins_section.visible(true);
        widgets.findings_section.visible(true);
    }
}

fn format_channel_value(ch: &veda_core::Channel, frame: FrameIndex) -> String {
    match ch.values() {
        ChannelValues::Numeric(_) => ch
            .numeric_at(frame)
            .map_or_else(|| "-".to_owned(), |v| format!("{v:.2}")),
        ChannelValues::Categorical(_) => ch.category_at(frame).unwrap_or("-").to_owned(),
    }
}
