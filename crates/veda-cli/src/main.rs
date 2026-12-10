#![forbid(unsafe_code)]

use std::process::ExitCode;

fn main() -> ExitCode {
    let _version = veda_core::version();
    ExitCode::SUCCESS
}
