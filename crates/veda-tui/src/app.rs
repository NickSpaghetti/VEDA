//! Compact Studio Dark `OpenTUI` application state and layout builder.
//!
//! Loads `.TC` and OBD-II `.CSV` sessions in-process via `veda-core` with zero
//! subprocess overhead and builds a dense, gapless split-pane terminal UI.

use std::cell::RefCell;
use std::fs::{self, File};
use std::io::BufReader;
use std::path::Path;
use std::rc::Rc;

use opentui::input::{KeyCode, KeyEvent, Modifiers};
use opentui::prelude::*;
use veda_core::{ChannelValues, FrameIndex, Session, parse_csv, parse_tc};

use crate::keymap::{TuiAction, build_neovim_keymap, help_entries};
use crate::palette::Palette;

/// Active text register displayed in the top status bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Register {
    /// Owner-friendly plain English register (`[PLAIN]`).
    Plain,
    /// Shop-technician technical register (`[TECH]`).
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

/// Active focus pane inside the split-pane layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivePane {
    /// Left `[1] CHANNELS` list pane.
    Channels,
    /// Right `[2] DETAILS` inspection pane.
    Details,
}

impl ActivePane {
    /// Cycles between panes.
    #[must_use]
    pub const fn toggled(self) -> Self {
        match self {
            Self::Channels => Self::Details,
            Self::Details => Self::Channels,
        }
    }
}

/// Current keyboard input mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputMode {
    /// Standard Neovim normal navigation mode.
    Normal,
    /// `/` channel filter entry mode.
    Filter,
    /// `:` ex-command entry mode (`:help`, `:q`).
    Command,
}

/// Mutable state for the VEDA `OpenTUI` application.
#[derive(Debug)]
pub struct TuiState {
    /// Display name of the loaded session file.
    pub session_name: String,
    /// Loaded in-process telemetry session.
    pub session: Session,
    /// Selected index within the currently filtered channel list.
    pub selected_channel: usize,
    /// Active zero-based telemetry frame cursor.
    pub cursor_frame: usize,
    /// Active focused pane.
    pub active_pane: ActivePane,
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
    /// Whether a quit action was requested.
    pub should_quit: bool,
}

impl TuiState {
    /// Creates initial TUI state for `session_name` and `session`.
    #[must_use]
    pub fn new(session_name: String, session: Session) -> Self {
        Self {
            session_name,
            session,
            selected_channel: 0,
            cursor_frame: 0,
            active_pane: ActivePane::Channels,
            register: Register::Tech,
            mode: InputMode::Normal,
            filter_query: String::new(),
            command_buf: String::new(),
            show_help: false,
            should_quit: false,
        }
    }

    /// Returns channel indices matching the active `/` filter query.
    #[must_use]
    pub fn filtered_channel_indices(&self) -> Vec<usize> {
        let needle = self.filter_query.trim().to_ascii_lowercase();
        self.session
            .channels()
            .iter()
            .enumerate()
            .filter(|(_, ch)| {
                needle.is_empty()
                    || ch.label().to_ascii_lowercase().contains(&needle)
                    || ch.id().as_str().to_ascii_lowercase().contains(&needle)
            })
            .map(|(idx, _)| idx)
            .collect()
    }

    /// Applies a centralized Neovim [`TuiAction`] to this state.
    pub fn apply_action(&mut self, action: TuiAction) {
        let visible_len = self.filtered_channel_indices().len();
        let max_frame = self.session.frame_count().saturating_sub(1);

        match action {
            TuiAction::MoveDown => {
                if visible_len > 0 {
                    self.selected_channel = (self.selected_channel + 1).min(visible_len - 1);
                }
            }
            TuiAction::MoveUp => {
                self.selected_channel = self.selected_channel.saturating_sub(1);
            }
            TuiAction::FramePrev => {
                self.cursor_frame = self.cursor_frame.saturating_sub(1);
            }
            TuiAction::FrameNext => {
                self.cursor_frame = (self.cursor_frame + 1).min(max_frame);
            }
            TuiAction::JumpTop => {
                self.selected_channel = 0;
            }
            TuiAction::JumpBottom => {
                if visible_len > 0 {
                    self.selected_channel = visible_len - 1;
                }
            }
            TuiAction::PageDown => {
                if visible_len > 0 {
                    self.selected_channel = (self.selected_channel + 5).min(visible_len - 1);
                }
            }
            TuiAction::PageUp => {
                self.selected_channel = self.selected_channel.saturating_sub(5);
            }
            TuiAction::NextPane | TuiAction::PrevPane => {
                self.active_pane = self.active_pane.toggled();
            }
            TuiAction::EnterFilter => {
                self.show_help = false;
                self.mode = InputMode::Filter;
            }
            TuiAction::EnterCommand => {
                self.show_help = false;
                self.command_buf.clear();
                self.mode = InputMode::Command;
            }
            TuiAction::ToggleRegister => {
                self.register = self.register.toggled();
            }
            TuiAction::ToggleHelp => {
                self.show_help = !self.show_help;
            }
            TuiAction::Confirm => {
                self.active_pane = ActivePane::Details;
            }
            TuiAction::Escape => {
                self.show_help = false;
                self.mode = InputMode::Normal;
            }
            TuiAction::Quit => {
                self.should_quit = true;
            }
        }
    }

    fn clamp_selection(&mut self) {
        let count = self.filtered_channel_indices().len();
        if count == 0 {
            self.selected_channel = 0;
        } else if self.selected_channel >= count {
            self.selected_channel = count - 1;
        }
    }

    fn handle_text_mode_key(&mut self, key: &KeyEvent) -> bool {
        let plain_char =
            !key.modifiers.contains(Modifiers::CTRL) && !key.modifiers.contains(Modifiers::ALT);
        match self.mode {
            InputMode::Normal => false,
            InputMode::Filter => {
                match key.code {
                    KeyCode::Escape | KeyCode::Enter => {
                        self.mode = InputMode::Normal;
                    }
                    KeyCode::Backspace => {
                        let _ = self.filter_query.pop();
                        self.clamp_selection();
                    }
                    KeyCode::Char(ch) if plain_char => {
                        self.filter_query.push(ch);
                        self.clamp_selection();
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
                        let cmd = self.command_buf.trim().to_ascii_lowercase();
                        self.command_buf.clear();
                        self.mode = InputMode::Normal;
                        match cmd.as_str() {
                            "help" | "h" => self.show_help = true,
                            "q" | "quit" => self.should_quit = true,
                            _ => {}
                        }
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
}

/// Loads a `.TC` or `.CSV` session in-process via `veda-core`.
///
/// # Errors
///
/// Returns an error string if the file cannot be read or parsed.
pub fn load_session_in_process(path: &Path) -> Result<(String, Session), String> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("session")
        .to_owned();
    let is_csv = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("csv"));

    let session = if is_csv {
        let file =
            File::open(path).map_err(|e| format!("failed to open {}: {e}", path.display()))?;
        parse_csv(BufReader::new(file))
            .map_err(|e| format!("failed to parse CSV {}: {e}", path.display()))?
    } else {
        let bytes =
            fs::read(path).map_err(|e| format!("failed to read {}: {e}", path.display()))?;
        parse_tc(&bytes).map_err(|e| format!("failed to parse .TC {}: {e}", path.display()))?
    };

    Ok((name, session))
}

#[derive(Clone)]
struct UiWidgets {
    top_bar: Text,
    left_hdr: Text,
    channel_list: Text,
    right_hdr: Text,
    detail_body: Text,
    bottom_bar: Text,
    help_modal: View,
}

/// Mounts the compact Studio Dark VEDA TUI onto `app` and wires Neovim keybindings.
#[must_use]
pub fn build_tui(app: &App, initial: TuiState) -> Rc<RefCell<TuiState>> {
    let palette = Palette::studio_dark();
    let state = Rc::new(RefCell::new(initial));

    let top_bar = Text::new(app, "")
        .fg(palette.text)
        .bg(palette.surface_1)
        .height(1);

    let left_hdr = Text::new(app, "")
        .fg(palette.text)
        .bg(palette.surface_active)
        .height(1);
    let channel_list = Text::new(app, "")
        .fg(palette.text_2)
        .bg(palette.surface_1)
        .grow(1.0);
    let left_pane = View::new(app)
        .column()
        .width(Length::percent(38.0))
        .bg(palette.surface_1)
        .child(&left_hdr)
        .child(&channel_list);

    let right_hdr = Text::new(app, "")
        .fg(palette.text_2)
        .bg(palette.bg)
        .height(1);
    let detail_body = Text::new(app, "").fg(palette.text).bg(palette.bg).grow(1.0);
    let right_pane = View::new(app)
        .column()
        .grow(1.0)
        .bg(palette.bg)
        .child(&right_hdr)
        .child(&detail_body);

    let body = View::new(app)
        .row()
        .grow(1.0)
        .bg(palette.bg)
        .child(&left_pane)
        .child(&right_pane);

    let bottom_bar = Text::new(app, "")
        .fg(palette.text_3)
        .bg(palette.surface_1)
        .height(1);

    let help_lines: String = help_entries()
        .iter()
        .map(|entry| format!("  {:<22} {}", entry.keys, entry.description))
        .collect::<Vec<_>>()
        .join("\n");
    let help_text = Text::new(
        app,
        format!("VEDA TUI Keybindings (Esc or ? to close)\n\n{help_lines}"),
    )
    .fg(palette.text)
    .bg(palette.surface_2);
    let help_modal = View::new(app)
        .border(BorderStyle::Single)
        .title(" Help ")
        .bg(palette.surface_2)
        .padding(1)
        .absolute()
        .visible(false)
        .child(&help_text);

    app.root()
        .column()
        .bg(palette.bg)
        .add(&top_bar)
        .add(&body)
        .add(&bottom_bar)
        .add(&help_modal);

    let widgets = UiWidgets {
        top_bar,
        left_hdr,
        channel_list,
        right_hdr,
        detail_body,
        bottom_bar,
        help_modal,
    };

    refresh_ui(&state.borrow(), &widgets, palette);

    let state_for_km = Rc::clone(&state);
    let keymap = build_neovim_keymap(move |action| {
        state_for_km.borrow_mut().apply_action(action);
    });

    let state_for_key = Rc::clone(&state);
    let widgets_for_key = widgets;
    app.on_key(move |cx, key| {
        let handled_text = state_for_key.borrow_mut().handle_text_mode_key(key);
        if !handled_text {
            let _ = keymap.handle_key(key);
        }
        let s = state_for_key.borrow();
        refresh_ui(&s, &widgets_for_key, palette);
        if s.should_quit {
            cx.quit();
        }
    });

    state
}

fn refresh_ui(state: &TuiState, widgets: &UiWidgets, palette: Palette) {
    let total_frames = state.session.frame_count();
    let top_text = format!(
        " VEDA TUI · {} · F{}/{} · {} · ? help",
        state.session_name,
        state.cursor_frame,
        total_frames,
        state.register.badge()
    );
    widgets.top_bar.set_text(top_text);

    let (left_bg, right_bg) = match state.active_pane {
        ActivePane::Channels => (palette.surface_active, palette.bg),
        ActivePane::Details => (palette.bg, palette.surface_active),
    };
    widgets
        .left_hdr
        .set_text(format!(
            " [1] CHANNELS ({})",
            state.filtered_channel_indices().len()
        ))
        .bg(left_bg);
    widgets
        .right_hdr
        .set_text(" [2] CHANNEL DETAILS")
        .bg(right_bg);

    let frame = FrameIndex::new(state.cursor_frame);
    let filtered = state.filtered_channel_indices();
    let mut rows = Vec::with_capacity(filtered.len());
    for (vis_idx, &ch_idx) in filtered.iter().enumerate() {
        let ch = &state.session.channels()[ch_idx];
        let marker = if vis_idx == state.selected_channel {
            "▸"
        } else {
            " "
        };
        let cur_val = format_channel_value(ch, frame);
        rows.push(format!(" {marker} {:<24} {:>10}", ch.label(), cur_val));
    }
    if rows.is_empty() {
        rows.push("   (no matching channels)".to_owned());
    }
    widgets.channel_list.set_text(rows.join("\n"));

    let detail = filtered
        .get(state.selected_channel)
        .and_then(|&idx| state.session.channels().get(idx))
        .map_or_else(
            || " No channel selected.".to_owned(),
            |ch| {
                let cur_val = format_channel_value(ch, frame);
                let ts_ms = state.session.timestamp_ms(frame).unwrap_or(0);
                let kind = match ch.values() {
                    ChannelValues::Numeric(_) => "numeric",
                    ChannelValues::Categorical(_) => "categorical",
                };
                format!(
                    " Channel : {}\n ID      : {}\n Unit    : {}\n Kind    : {}\n Frame   : F{} ({} ms)\n Value   : {}\n Register: {}",
                    ch.label(),
                    ch.id(),
                    ch.unit(),
                    kind,
                    state.cursor_frame,
                    ts_ms,
                    cur_val,
                    state.register.badge()
                )
            },
        );
    widgets.detail_body.set_text(detail);

    let bottom = match state.mode {
        InputMode::Normal => {
            " h/j/k/l move  gg/G top/bot  Tab pane  / filter  r Plain/Tech  ? help  :q quit"
                .to_owned()
        }
        InputMode::Filter => format!(" /{}", state.filter_query),
        InputMode::Command => format!(" :{}", state.command_buf),
    };
    widgets.bottom_bar.set_text(bottom);
    widgets.help_modal.visible(state.show_help);
}

fn format_channel_value(ch: &veda_core::Channel, frame: FrameIndex) -> String {
    match ch.values() {
        ChannelValues::Numeric(_) => ch
            .numeric_at(frame)
            .map_or_else(|| "—".to_owned(), |v| format!("{v:.2}")),
        ChannelValues::Categorical(_) => ch.category_at(frame).unwrap_or("—").to_owned(),
    }
}
