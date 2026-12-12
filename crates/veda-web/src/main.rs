#![forbid(unsafe_code)]

//! Binary entrypoint for the VEDA Laravel Rust web application.

use std::process::ExitCode;

fn main() -> ExitCode {
    veda_web::configure().run()
}
