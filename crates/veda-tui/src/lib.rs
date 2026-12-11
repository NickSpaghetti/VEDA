#![forbid(unsafe_code)]

//! `OpenTUI` terminal interface for VEDA with centralized Neovim keybindings.
//!
//! `veda-tui` imports [`veda_core`] directly in-process (zero subprocess
//! overhead) and renders a compact, gapless Studio Dark terminal workbench
//! matching `DESIGN.md`.

pub mod app;
pub mod keymap;
pub mod palette;

#[doc(inline)]
pub use app::{ActivePane, InputMode, Register, TuiState, build_tui, load_session_in_process};
#[doc(inline)]
pub use keymap::{HelpEntry, TuiAction, build_neovim_keymap, help_entries};
#[doc(inline)]
pub use palette::Palette;
