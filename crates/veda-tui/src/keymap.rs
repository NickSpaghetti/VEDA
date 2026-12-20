//! Centralized Neovim-style keybinding layer shared across every TUI screen.
//!
//! Wraps `opentui::keymap` so navigation chords such as `h`/`j`/`k`/`l`,
//! `gg`/`G`, `ctrl+d`/`ctrl+u`, and `tab`/`shift+tab`, actions including `/`,
//! `r`, `b`, `enter`, `<leader>o`, `?`, `:help`, `<leader>h`, `esc`, and `q`,
//! and the `?` help overlay stay identical across all panes and views.

use std::rc::Rc;

use opentui::keymap::{Binding, Command, Keymap, Layer};

/// Named actions dispatched by the centralized VEDA Neovim keymap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TuiAction {
    /// Move selection down via `j` or `down`.
    MoveDown,
    /// Move selection up via `k` or `up`.
    MoveUp,
    /// Scrub cursor left by one visual column via `h` or `left`.
    FramePrev,
    /// Scrub cursor right by one visual column via `l` or `right`.
    FrameNext,
    /// Fine-scrub cursor left by one frame via `,`.
    FramePrevFine,
    /// Fine-scrub cursor right by one frame via `.`.
    FrameNextFine,
    /// Coarse scrub frame cursor left via `H` or `shift+left`.
    FramePrevFast,
    /// Coarse scrub frame cursor right via `L` or `shift+right`.
    FrameNextFast,
    /// Zoom chart time window in via `+` or `=`.
    ZoomIn,
    /// Zoom chart time window out via `-`.
    ZoomOut,
    /// Reset chart zoom to the full recording via `0`.
    ZoomReset,
    /// Jump cursor to the selected channel's peak value via `p`.
    JumpPeak,
    /// Pin or unpin the selected channel in `[1] CHANNELS` via `Space`.
    TogglePin,
    /// Jump cursor to the next detected driving-phase region via `]r`.
    NextRegion,
    /// Jump cursor to the previous detected driving-phase region via `[r`.
    PrevRegion,
    /// Jump to the first row via `gg`.
    JumpTop,
    /// Jump to the last row via `G`.
    JumpBottom,
    /// Page down via `ctrl+d`.
    PageDown,
    /// Page up via `ctrl+u`.
    PageUp,
    /// Focus the next pane via `tab`.
    NextPane,
    /// Focus the previous pane via `shift+tab`.
    PrevPane,
    /// Jump directly to `[1]` Channels pane via `1`.
    FocusChannels,
    /// Jump directly to `[2]` Graph pane via `2`.
    FocusChart,
    /// Jump directly to `[3]` Bins pane via `3`.
    FocusBins,
    /// Jump directly to `[4]` Summary/Findings pane via `4`.
    FocusFindings,
    /// Enter `/` filter mode.
    EnterFilter,
    /// Enter `:` ex-command mode for `:help`, `:open`, or `:q`.
    EnterCommand,
    /// Toggle Plain English and Shop Tech register via `r`.
    ToggleRegister,
    /// Cycle diagnostic bin table across Airflow, MAP, and RPM via `b`.
    CycleBinView,
    /// Open the interactive session launcher and file picker via `<Space>o` or `:open`.
    OpenLauncher,
    /// Open the interactive launcher in comparison mode via `c` or `:compare`.
    OpenCompareLauncher,
    /// Open the native wiring and circuit locator via `W`, `:locator`, or `:schematic`.
    OpenLocator,
    /// Cycle What-If fault simulation outcomes on the wiring locator via `f`.
    CycleLocatorFault,
    /// Switch to the previous wiring circuit on the locator via `[`.
    PrevLocatorCircuit,
    /// Switch to the next wiring circuit on the locator via `]`.
    NextLocatorCircuit,
    /// Toggle the `?`, `:help`, or `<leader>h` keybinding overlay.
    ToggleHelp,
    /// Toggle the `i` inline sensor glossary info card for the selected channel.
    ToggleSensorInfo,
    /// Confirm selection, open a file or directory, or jump to finding evidence via `enter`.
    Confirm,
    /// Close active overlay or exit filter or command mode via `esc`.
    Escape,
    /// Quit the application via `q`.
    Quit,
}

/// Static help entry rendered inside the `?` / `:help` overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HelpEntry {
    /// Section heading such as `Navigate`, `Graph & Zoom`, or `Files & Reports`.
    pub group: &'static str,
    /// Key chord or sequence shown on the left.
    pub keys: &'static str,
    /// Short description shown on the right.
    pub description: &'static str,
}

/// Returns the canonical keybinding help rows for the `?` / `:help` overlay.
#[must_use]
pub const fn help_entries() -> &'static [HelpEntry] {
    &[
        HelpEntry {
            group: "Navigate",
            keys: "j/k  ↑/↓",
            description: "Move selection (wraps top <-> bottom)",
        },
        HelpEntry {
            group: "Navigate",
            keys: "gg / G",
            description: "Jump first / last (Ctrl-d/u half-page)",
        },
        HelpEntry {
            group: "Navigate",
            keys: "Tab / 1-4",
            description: "Switch pane (Channels / Graph / Bins / Report)",
        },
        HelpEntry {
            group: "Navigate",
            keys: "/",
            description: "Filter channels or type path (+ Tab complete)",
        },
        HelpEntry {
            group: "Graph & Zoom",
            keys: "h/l  ←/→",
            description: "Scrub 1 col (, / . for 1 exact frame)",
        },
        HelpEntry {
            group: "Graph & Zoom",
            keys: "H / L",
            description: "Fast-scrub 10% of visible time window",
        },
        HelpEntry {
            group: "Graph & Zoom",
            keys: "+ / - / 0",
            description: "Zoom graph time window in / out / reset",
        },
        HelpEntry {
            group: "Graph & Zoom",
            keys: "p",
            description: "Jump cursor to selected channel peak",
        },
        HelpEntry {
            group: "Graph & Zoom",
            keys: "Space [1]",
            description: "Pin / unpin stacked lane (up to 3)",
        },
        HelpEntry {
            group: "Graph & Zoom",
            keys: "]r / [r",
            description: "Jump to next / previous driving phase",
        },
        HelpEntry {
            group: "Graph & Zoom",
            keys: "b",
            description: "Cycle bin table (Airflow / MAP / RPM)",
        },
        HelpEntry {
            group: "Files & Reports",
            keys: "r",
            description: "Toggle Plain English / Shop Tech register",
        },
        HelpEntry {
            group: "Files & Reports",
            keys: "Enter",
            description: "Open file/dir or jump to finding evidence",
        },
        HelpEntry {
            group: "Files & Reports",
            keys: "o / :open",
            description: "Open session or verified report launcher",
        },
        HelpEntry {
            group: "Files & Reports",
            keys: "c / :compare",
            description: "Compare second recording side-by-side",
        },
        HelpEntry {
            group: "Files & Reports",
            keys: "W / :locator",
            description: "Open wiring and circuit locator",
        },
        HelpEntry {
            group: "Files & Reports",
            keys: "? / Esc / q",
            description: "Toggle help / close overlay / quit",
        },
        HelpEntry {
            group: "Graph & Zoom",
            keys: "i",
            description: "Explain selected sensor (normal & faults)",
        },
    ]
}

/// Builds the centralized Neovim [`Keymap`] that forwards resolved actions to `on_action`.
#[must_use]
pub fn build_neovim_keymap<F>(on_action: F) -> Keymap<u32>
where
    F: Fn(TuiAction) + 'static,
{
    let keymap = Keymap::<u32>::new();
    keymap.register_token("leader", "space").forget();

    let handler: Rc<dyn Fn(TuiAction)> = Rc::new(on_action);

    let mut layer = Layer::new().require("mode", "normal");

    let specs: &[(&str, &str, TuiAction)] = &[
        ("nav.down", "j", TuiAction::MoveDown),
        ("nav.up", "k", TuiAction::MoveUp),
        ("nav.left", "h", TuiAction::FramePrev),
        ("nav.right", "l", TuiAction::FrameNext),
        ("nav.left_fine", ",", TuiAction::FramePrevFine),
        ("nav.right_fine", ".", TuiAction::FrameNextFine),
        ("nav.left_fast", "shift+h", TuiAction::FramePrevFast),
        ("nav.right_fast", "shift+l", TuiAction::FrameNextFast),
        ("chart.zoom_in", "+", TuiAction::ZoomIn),
        ("chart.zoom_in_eq", "=", TuiAction::ZoomIn),
        ("chart.zoom_out", "-", TuiAction::ZoomOut),
        ("chart.zoom_reset", "0", TuiAction::ZoomReset),
        ("chart.jump_peak", "p", TuiAction::JumpPeak),
        ("chart.region_next", "]r", TuiAction::NextRegion),
        ("chart.region_prev", "[r", TuiAction::PrevRegion),
        ("nav.top", "gg", TuiAction::JumpTop),
        ("nav.bottom", "shift+g", TuiAction::JumpBottom),
        ("nav.page_down", "ctrl+d", TuiAction::PageDown),
        ("nav.page_up", "ctrl+u", TuiAction::PageUp),
        ("pane.next", "tab", TuiAction::NextPane),
        ("pane.prev", "shift+tab", TuiAction::PrevPane),
        ("pane.channels", "1", TuiAction::FocusChannels),
        ("pane.chart", "2", TuiAction::FocusChart),
        ("pane.bins", "3", TuiAction::FocusBins),
        ("pane.findings", "4", TuiAction::FocusFindings),
        ("mode.filter", "/", TuiAction::EnterFilter),
        ("mode.command", ":", TuiAction::EnterCommand),
        ("view.register", "r", TuiAction::ToggleRegister),
        ("view.bins", "b", TuiAction::CycleBinView),
        ("view.launcher", "<leader>o", TuiAction::OpenLauncher),
        ("view.compare", "c", TuiAction::OpenCompareLauncher),
        ("view.locator", "shift+w", TuiAction::OpenLocator),
        ("locator.fault", "f", TuiAction::CycleLocatorFault),
        ("view.help", "?", TuiAction::ToggleHelp),
        ("view.help_leader", "<leader>h", TuiAction::ToggleHelp),
        ("view.sensor_info", "i", TuiAction::ToggleSensorInfo),
        ("action.confirm", "return", TuiAction::Confirm),
        ("action.escape", "escape", TuiAction::Escape),
        ("app.quit", "q", TuiAction::Quit),
    ];

    for &(cmd_name, key_seq, action) in specs {
        let cb = Rc::clone(&handler);
        layer = layer
            .command(Command::new(cmd_name, move |_| {
                cb(action);
                true
            }))
            .binding(Binding::new(key_seq).cmd(cmd_name));
    }

    layer = layer
        .binding(Binding::new("down").cmd("nav.down"))
        .binding(Binding::new("up").cmd("nav.up"))
        .binding(Binding::new("left").cmd("nav.left"))
        .binding(Binding::new("right").cmd("nav.right"))
        .binding(Binding::new("shift+left").cmd("nav.left_fast"))
        .binding(Binding::new("shift+right").cmd("nav.right_fast"))
        .binding(Binding::new("o").cmd("view.launcher"));

    keymap.set_data("mode", "normal");
    keymap.register_layer(layer).forget();
    keymap
}
