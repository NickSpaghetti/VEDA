#![forbid(unsafe_code)]

//! Binary entrypoint for the VEDA `OpenTUI` terminal application.

use std::env;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use opentui::prelude::*;
use veda_tui::{
    TuiState, build_tui, load_session_in_process, load_validated_report, sanitize_for_terminal,
};

#[derive(Debug, Parser)]
#[command(name = "veda-tui", version, about = "VEDA OpenTUI terminal analyzer")]
struct Cli {
    /// Optional path to a .TC or OBD-II .CSV recording (opens launcher when omitted).
    input: Option<PathBuf>,
    /// Optional path to a diagnostic report JSON (validated on load via veda-core).
    #[arg(long)]
    report: Option<PathBuf>,
    /// Optional path to a second .TC or .CSV recording for side-by-side delta comparison.
    #[arg(long)]
    compare: Option<PathBuf>,
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    let initial_state = if let Some(input_path) = cli.input {
        if input_path.is_dir() {
            TuiState::launcher(input_path)
        } else {
            let (name, session) = match load_session_in_process(&input_path) {
                Ok(loaded) => loaded,
                Err(err) => {
                    let clean = sanitize_for_terminal(&err.to_string());
                    let _ = writeln!(io::stderr(), "veda-tui error: {clean}");
                    return ExitCode::FAILURE;
                }
            };

            let mut state = if let Some(report_path) = cli.report {
                match load_validated_report(&session, &report_path) {
                    Ok(report) => TuiState::new(name, session).with_validated_report(report),
                    Err(err) => {
                        let clean = sanitize_for_terminal(&err.to_string());
                        let _ =
                            writeln!(io::stderr(), "veda-tui refused unvalidated report: {clean}");
                        return ExitCode::FAILURE;
                    }
                }
            } else {
                TuiState::new(name, session)
            };

            if let Some(compare_path) = cli.compare {
                match load_session_in_process(&compare_path) {
                    Ok((cmp_name, cmp_session)) => {
                        state = state.with_comparison_session(cmp_name, cmp_session);
                    }
                    Err(err) => {
                        let clean = sanitize_for_terminal(&err.to_string());
                        let _ = writeln!(io::stderr(), "veda-tui compare error: {clean}");
                        return ExitCode::FAILURE;
                    }
                }
            }

            state
        }
    } else {
        if cli.report.is_some() || cli.compare.is_some() {
            let _ = writeln!(
                io::stderr(),
                "veda-tui error: --report and --compare require an input .TC or .CSV session"
            );
            return ExitCode::FAILURE;
        }
        let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        TuiState::launcher(cwd)
    };

    let app = match App::new(AppOptions::default()) {
        Ok(a) => a,
        Err(err) => {
            let _ = writeln!(io::stderr(), "failed to initialize OpenTUI: {err}");
            return ExitCode::FAILURE;
        }
    };

    let _state = build_tui(&app, initial_state);
    if let Err(err) = app.run() {
        let _ = writeln!(io::stderr(), "OpenTUI runtime error: {err}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}
