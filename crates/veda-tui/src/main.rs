#![forbid(unsafe_code)]

//! Binary entrypoint for the VEDA `OpenTUI` terminal application.

use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use opentui::prelude::*;
use veda_tui::{TuiState, build_tui, load_session_in_process};

#[derive(Debug, Parser)]
#[command(name = "veda-tui", version, about = "VEDA OpenTUI terminal analyzer")]
struct Cli {
    /// Path to a .TC or OBD-II .CSV telemetry recording.
    input: PathBuf,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let (name, session) = match load_session_in_process(&cli.input) {
        Ok(loaded) => loaded,
        Err(err) => {
            let _ = writeln!(io::stderr(), "veda-tui error: {err}");
            return ExitCode::FAILURE;
        }
    };

    let app = match App::new(AppOptions::default()) {
        Ok(a) => a,
        Err(err) => {
            let _ = writeln!(io::stderr(), "failed to initialize OpenTUI: {err}");
            return ExitCode::FAILURE;
        }
    };

    let _state = build_tui(&app, TuiState::new(name, session));
    if let Err(err) = app.run() {
        let _ = writeln!(io::stderr(), "OpenTUI runtime error: {err}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}
