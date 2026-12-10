#![forbid(unsafe_code)]

//! Command-line interface and MCP server entrypoint for VEDA.

use std::process::ExitCode;

fn main() -> ExitCode {
    let _version = veda_core::version();
    ExitCode::SUCCESS
}
