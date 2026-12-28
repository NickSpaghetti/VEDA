#![forbid(unsafe_code)]

//! Binary entrypoint for the VEDA `OpenTUI` terminal application.

use std::env;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use opentui::prelude::*;
use veda_tui::{
    TuiLiveConfig, TuiState, build_tui_with_palette, load_palette, load_session_in_process,
    load_validated_report, run_tui_live_capture, sanitize_for_terminal,
};

#[derive(Debug, Parser)]
#[command(name = "veda-tui", version, about = "VEDA OpenTUI terminal analyzer")]
struct Cli {
    /// Optional path to a .TC or OBD-II .CSV recording.
    ///
    /// Opens the interactive launcher when omitted.
    input: Option<PathBuf>,
    /// Optional path to a diagnostic report JSON validated on load via `veda-core`.
    #[arg(long)]
    report: Option<PathBuf>,
    /// Optional path to a second .TC or .CSV recording for side-by-side delta comparison.
    #[arg(long)]
    compare: Option<PathBuf>,
    /// Theme preset or user-defined `[themes.<name>]` from `~/.config/veda/config.toml`.
    ///
    /// Overrides `VEDA_THEME` and the config file theme setting.
    #[arg(long)]
    theme: Option<String>,
    /// Optional path to a custom TOML theme config file.
    ///
    /// Defaults to `~/.config/veda/config.toml`.
    #[arg(long)]
    config: Option<PathBuf>,
    /// Capture live telemetry before opening the workbench (`replay`, `elm327`, or `kingpro`).
    #[arg(long)]
    live: Option<String>,
    /// Adapter target for `--live` (BT MAC, TCP `host:port`, serial path, or `.TC`/`.CSV` path).
    #[arg(long)]
    target: Option<String>,
    /// Optional `DiagnoseLog` path when using `--live kingpro`.
    #[arg(long)]
    diagnoselog: Option<PathBuf>,
    /// Target CAN bus profile for `--live` (`hs-can` or `ms-can`).
    #[arg(long, default_value = "hs-can")]
    bus: String,
    /// Generic Mode 01 preset for `--live` (`baseline`, `fuel-trim`, `misfire`, `boost-fuel`,
    /// `evap`, `cooling`, `charging`, `basic`, `powertrain`, or `full`).
    #[arg(long, default_value = "baseline")]
    preset: String,
    /// Optional Tier-1 Data Pack `.toml` supplying additional OEM `[[signal_defs]]`.
    #[arg(long)]
    data_pack: Option<PathBuf>,
    /// Target polling rate in Hz for `--live`.
    #[arg(long, default_value_t = 1.5)]
    hz: f64,
    /// Replay speed multiplier for `--live replay` (`1.0` real-time, `0.0` instant).
    #[arg(long, default_value_t = 1.0)]
    speed: f64,
    /// Enable guided 5-second KOEO parity start and preset drive cues on stderr.
    #[arg(long, default_value_t = false)]
    guided: bool,
    /// Number of frames to capture in `--live` mode before opening the interactive workbench.
    #[arg(long, default_value_t = 60)]
    max_frames: usize,
    /// Optional output path to retain the crash-safe CSV recorded in `--live` mode.
    #[arg(long)]
    output: Option<PathBuf>,
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    let initial_state = if let Some(live_adapter) = cli.live {
        let Some(target) = cli.target else {
            let _ = writeln!(
                io::stderr(),
                "veda-tui error: --target is required with --live"
            );
            return ExitCode::FAILURE;
        };
        let cfg = TuiLiveConfig {
            adapter: live_adapter,
            target,
            diagnoselog: cli.diagnoselog,
            bus: cli.bus,
            preset: cli.preset,
            data_pack: cli.data_pack,
            hz: cli.hz,
            speed: cli.speed,
            guided: cli.guided,
            max_frames: cli.max_frames,
            output: cli.output,
        };
        match run_tui_live_capture(&cfg) {
            Ok((name, session)) => TuiState::new(name, session),
            Err(err) => {
                let clean = sanitize_for_terminal(&err);
                let _ = writeln!(io::stderr(), "veda-tui live error: {clean}");
                return ExitCode::FAILURE;
            }
        }
    } else if let Some(input_path) = cli.input {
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

    let palette = load_palette(cli.theme.as_deref(), cli.config.as_deref());

    let app = match App::new(AppOptions::default()) {
        Ok(a) => a,
        Err(err) => {
            let _ = writeln!(io::stderr(), "failed to initialize OpenTUI: {err}");
            return ExitCode::FAILURE;
        }
    };

    let _state = build_tui_with_palette(&app, initial_state, palette);
    if let Err(err) = app.run() {
        let _ = writeln!(io::stderr(), "OpenTUI runtime error: {err}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}
