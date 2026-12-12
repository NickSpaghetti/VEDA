#![forbid(unsafe_code)]

//! Binary entrypoint for the VEDA Laravel Rust web application.

use std::process::ExitCode;

fn main() -> ExitCode {
    let _telemetry = veda_web::telemetry::init_from_env();
    veda_web::configure().run()
}
