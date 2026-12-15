//! Centralized Neovim-style keybinding layer shared across every TUI screen.
//!
//! Wraps `opentui::keymap` so navigation (`h`/`j`/`k`/`l`, `gg`/`G`,
//! `ctrl+d`/`ctrl+u`, `tab`/`shift+tab`), actions (`/`, `r`, `b`, `enter`,
//! `<leader>o`, `?`, `:help`, `<leader>h`, `esc`, `q`), and the `?` help
//! overlay stay identical across all panes and views.

use std::rc::Rc;

use opentui::keymap::{Binding, Command, Keymap, Layer};

/// Named actions dispatched by the centralized VEDA Neovim keymap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TuiAction {
    /// Move selection down (`j` / `down`).
    MoveDown,
    /// Move selection up (`k` / `up`).
    MoveUp,
    /// Scrub cursor left by one visual column (`h` / `left`).
    FramePrev,
    /// Scrub cursor right by one visual column (`l` / `right`).
    FrameNext,
    /// Fine-scrub cursor left by exactly 1 frame (`,`).
    FramePrevFine,
    /// Fine-scrub cursor right by exactly 1 frame (`.`).
    FrameNextFine,
    /// Coarse scrub frame cursor left (`H` / `shift+left`).
    FramePrevFast,
    /// Coarse scrub frame cursor right (`L` / `shift+right`).
    FrameNextFast,
    /// Zoom chart time window in (`+` / `=`).
    ZoomIn,
    /// Zoom chart time window out (`-`).
    ZoomOut,
    /// Reset chart zoom to full recording (`0`).
    ZoomReset,
    /// Jump cursor to the selected channel's peak value (`p`).
    JumpPeak,
    /// Pin or unpin the selected channel in `[1] CHANNELS` for stacked comparison (`Space`).
    TogglePin,
    /// Jump cursor to the next detected driving-phase region (`]r`).
    NextRegion,
    /// Jump cursor to the previous detected driving-phase region (`[r`).
    PrevRegion,
    /// Jump to first row (`gg`).
    JumpTop,
    /// Jump to last row (`G`).
    JumpBottom,
    /// Page down (`ctrl+d`).
    PageDown,
    /// Page up (`ctrl+u`).
    PageUp,
    /// Focus next pane (`tab`).
    NextPane,
    /// Focus previous pane (`shift+tab`).
    PrevPane,
    /// Jump directly to `[1]` Channels pane (`1`).
    FocusChannels,
    /// Jump directly to `[2]` Graph pane (`2`).
    FocusChart,
    /// Jump directly to `[3]` Bins pane (`3`).
    FocusBins,
    /// Jump directly to `[4]` Summary/Findings pane (`4`).
    FocusFindings,
    /// Enter `/` filter mode.
    EnterFilter,
    /// Enter `:` ex-command mode (`:help`, `:open`, `:q`).
    EnterCommand,
    /// Toggle Plain English and Shop Tech register (`r`).
    ToggleRegister,
    /// Cycle diagnostic bin table (`b`: Airflow / MAP / RPM).
    CycleBinView,
    /// Open the interactive session launcher and file picker (`<Space>o` / `:open`).
    OpenLauncher,
    /// Open the interactive launcher in side-by-side comparison mode (`c` / `:compare`).
    OpenCompareLauncher,
    /// Toggle the `?` / `:help` / `<leader>h` keybinding overlay.
    ToggleHelp,
    /// Toggle the `i` inline sensor glossary info card for the selected channel.
    ToggleSensorInfo,
    /// Confirm selection, open file/dir, or jump to finding evidence (`enter`).
    Confirm,
    /// Close active overlay or exit filter/command mode (`esc`).
    Escape,
    /// Quit the application (`q`).
    Quit,
}

/// Static help entry rendered inside the `?` / `:help` overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HelpEntry {
    /// Section heading (`Navigate`, `Graph & Zoom`, `Files & Reports`).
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
