//! Centralized Neovim-style keybinding layer shared across every TUI screen.
//!
//! Wraps `opentui::keymap` so navigation (`h`/`j`/`k`/`l`, `gg`/`G`,
//! `ctrl+d`/`ctrl+u`, `tab`/`shift+tab`), actions (`/`, `r`, `enter`, `?`,
//! `:help`, `<leader>h`, `esc`, `q`), and the `?` help overlay stay identical
//! across all panes and views.

use std::rc::Rc;

use opentui::keymap::{Binding, Command, Keymap, Layer};

/// Named actions dispatched by the centralized VEDA Neovim keymap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TuiAction {
    /// Move selection down (`j` / `down`).
    MoveDown,
    /// Move selection up (`k` / `up`).
    MoveUp,
    /// Scrub frame cursor left (`h` / `left`).
    FramePrev,
    /// Scrub frame cursor right (`l` / `right`).
    FrameNext,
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
    /// Enter `/` channel filter mode.
    EnterFilter,
    /// Enter `:` ex-command mode (supports `:help` and `:q`).
    EnterCommand,
    /// Toggle Plain English and Shop Tech register (`r`).
    ToggleRegister,
    /// Toggle the `?` / `:help` / `<leader>h` keybinding overlay.
    ToggleHelp,
    /// Confirm or jump to the selected item (`enter`).
    Confirm,
    /// Close active overlay or exit filter/command mode (`esc`).
    Escape,
    /// Quit the application (`q`).
    Quit,
}

/// Static help entry rendered inside the `?` / `:help` overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HelpEntry {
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
            keys: "j / k",
            description: "Move channel selection down / up",
        },
        HelpEntry {
            keys: "h / l",
            description: "Scrub frame cursor backward / forward",
        },
        HelpEntry {
            keys: "gg / G",
            description: "Jump to first / last channel",
        },
        HelpEntry {
            keys: "Ctrl-d / Ctrl-u",
            description: "Jump down / up half page",
        },
        HelpEntry {
            keys: "Tab / Shift-Tab",
            description: "Switch active pane",
        },
        HelpEntry {
            keys: "/",
            description: "Filter channels by name",
        },
        HelpEntry {
            keys: "r",
            description: "Toggle Plain English / Shop Tech register",
        },
        HelpEntry {
            keys: "Enter",
            description: "Jump to evidence window",
        },
        HelpEntry {
            keys: "? / :help / <Space>h",
            description: "Toggle this keybinding help overlay",
        },
        HelpEntry {
            keys: "Esc",
            description: "Close overlay or exit filter/command mode",
        },
        HelpEntry {
            keys: "q / :q",
            description: "Quit VEDA TUI",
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
    let _ = keymap.register_token("leader", "space");

    let handler: Rc<dyn Fn(TuiAction)> = Rc::new(on_action);

    let mut layer = Layer::new().require("mode", "normal");

    let specs: &[(&str, &str, TuiAction)] = &[
        ("nav.down", "j", TuiAction::MoveDown),
        ("nav.up", "k", TuiAction::MoveUp),
        ("nav.left", "h", TuiAction::FramePrev),
        ("nav.right", "l", TuiAction::FrameNext),
        ("nav.top", "gg", TuiAction::JumpTop),
        ("nav.bottom", "shift+g", TuiAction::JumpBottom),
        ("nav.page_down", "ctrl+d", TuiAction::PageDown),
        ("nav.page_up", "ctrl+u", TuiAction::PageUp),
        ("pane.next", "tab", TuiAction::NextPane),
        ("pane.prev", "shift+tab", TuiAction::PrevPane),
        ("mode.filter", "/", TuiAction::EnterFilter),
        ("mode.command", ":", TuiAction::EnterCommand),
        ("view.register", "r", TuiAction::ToggleRegister),
        ("view.help", "?", TuiAction::ToggleHelp),
        ("view.help_leader", "<leader>h", TuiAction::ToggleHelp),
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

    // Arrow-key fallbacks bound to the same navigation commands.
    layer = layer
        .binding(Binding::new("down").cmd("nav.down"))
        .binding(Binding::new("up").cmd("nav.up"))
        .binding(Binding::new("left").cmd("nav.left"))
        .binding(Binding::new("right").cmd("nav.right"));

    keymap.set_data("mode", "normal");
    keymap.register_layer(layer).forget();
    keymap
}
