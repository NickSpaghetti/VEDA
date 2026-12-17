#![forbid(unsafe_code)]

//! Re-exports the standalone [`veda_plugin_sdk`] crate so `veda-core` and
//! `veda-web` dogfood the exact same types third-party WASM plugins import.

pub use veda_plugin_sdk::*;
