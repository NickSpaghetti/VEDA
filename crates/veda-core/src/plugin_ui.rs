#![forbid(unsafe_code)]

//! Explicit re-exports of [`veda_plugin_sdk`] types for `veda-core` and `veda-web`.
//!
//! Re-exporting here lets internal VEDA crates dogfood the exact same panel types
//! and limits that third-party WASM plugins import.

pub use veda_plugin_sdk::{
    BadgeTone, HookRequest, KeyValueEntry, MAX_PANEL_STATE_BYTES, MAX_TABLE_ROWS, MAX_TEXT_LEN,
    MAX_UI_BLOCKS, PLUGIN_UI_SCHEMA_VERSION, Panel, PanelRequest, SelectOption, UiBlock,
    run_panel_plugin,
};
