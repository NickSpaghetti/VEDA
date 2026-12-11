#![forbid(unsafe_code)]

//! Command-line interface and MCP server entrypoint for VEDA.

mod pull;

use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use pull::{PullOptions, SystemAdb, pull_tc_files};
use veda_core::{
    SanitizeOptions, ValidationOptions, check_tc_sanitized, parse_csv_str, parse_tc,
    sanitize_tc_in_place, validate_report_json,
};

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        return ExitCode::SUCCESS;
    }

    match args[0].as_str() {
        "--version" | "-V" => {
            let _ = writeln!(io::stdout(), "veda {}", veda_core::version());
            ExitCode::SUCCESS
        }
        "--help" | "-h" => {
            let _ = writeln!(
                io::stdout(),
                "Usage:\n  veda pull [--output <dir>] [--sanitize] [--scrub-timestamps] [--dry-run]\n  veda sanitize [--check] [--scrub-timestamps] <input.tc> [-o <output.tc>]\n  veda validate <session.tc|session.csv> <report.json>"
            );
            ExitCode::SUCCESS
        }
        "pull" => run_pull(&args[1..]),
        "sanitize" => run_sanitize(&args[1..]),
        "validate" => run_validate(&args[1..]),
        unknown => {
            let _ = writeln!(io::stderr(), "unknown subcommand: {unknown}");
            ExitCode::FAILURE
        }
    }
}

fn run_pull(args: &[String]) -> ExitCode {
    let mut opts = PullOptions {
        output_dir: PathBuf::from("."),
        sanitize: false,
        scrub_timestamps: false,
        dry_run: false,
    };

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--sanitize" => opts.sanitize = true,
            "--scrub-timestamps" => opts.scrub_timestamps = true,
            "--dry-run" => opts.dry_run = true,
            "-o" | "--output" => {
                i += 1;
                if let Some(dir) = args.get(i) {
                    opts.output_dir = PathBuf::from(dir);
                } else {
                    let _ = writeln!(io::stderr(), "missing directory after -o/--output");
                    return ExitCode::FAILURE;
                }
            }
            arg => {
                let _ = writeln!(io::stderr(), "unknown pull argument: {arg}");
                return ExitCode::FAILURE;
            }
        }
        i += 1;
    }

    match pull_tc_files(&SystemAdb, &opts) {
        Ok(summary) => {
            if let Ok(json) = serde_json::to_string_pretty(&summary) {
                let _ = writeln!(io::stdout(), "{json}");
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            let _ = writeln!(io::stderr(), "veda pull error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run_validate(args: &[String]) -> ExitCode {
    if args.len() != 2 {
        let _ = writeln!(
            io::stderr(),
            "Usage: veda validate <session.tc|session.csv> <report.json>"
        );
        return ExitCode::FAILURE;
    }
    let session_path = &args[0];
    let report_path = &args[1];

    let session = if session_path.to_ascii_lowercase().ends_with(".csv") {
        let raw = match fs::read_to_string(session_path) {
            Ok(s) => s,
            Err(err) => {
                let _ = writeln!(io::stderr(), "failed to read {session_path}: {err}");
                return ExitCode::FAILURE;
            }
        };
        match parse_csv_str(&raw) {
            Ok(s) => s,
            Err(err) => {
                let _ = writeln!(io::stderr(), "failed to parse {session_path}: {err}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        let raw = match fs::read(session_path) {
            Ok(b) => b,
            Err(err) => {
                let _ = writeln!(io::stderr(), "failed to read {session_path}: {err}");
                return ExitCode::FAILURE;
            }
        };
        match parse_tc(&raw) {
            Ok(s) => s,
            Err(err) => {
                let _ = writeln!(io::stderr(), "failed to parse {session_path}: {err}");
                return ExitCode::FAILURE;
            }
        }
    };

    let report_json = match fs::read_to_string(report_path) {
        Ok(s) => s,
        Err(err) => {
            let _ = writeln!(io::stderr(), "failed to read {report_path}: {err}");
            return ExitCode::FAILURE;
        }
    };

    let result = validate_report_json(&session, &report_json, ValidationOptions::new());
    match serde_json::to_string_pretty(&result) {
        Ok(text) => {
            let _ = writeln!(io::stdout(), "{text}");
        }
        Err(err) => {
            let _ = writeln!(io::stderr(), "failed to serialize validation report: {err}");
            return ExitCode::FAILURE;
        }
    }

    if result.valid {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn run_sanitize(args: &[String]) -> ExitCode {
    let mut check_only = false;
    let mut options = SanitizeOptions::new();
    let mut input_path: Option<&str> = None;
    let mut output_path: Option<&str> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--check" => check_only = true,
            "--scrub-timestamps" => options.scrub_timestamps = true,
            "-o" | "--output" => {
                i += 1;
                if let Some(path) = args.get(i) {
                    output_path = Some(path.as_str());
                } else {
                    let _ = writeln!(io::stderr(), "missing path after -o/--output");
                    return ExitCode::FAILURE;
                }
            }
            arg if arg.starts_with('-') => {
                let _ = writeln!(io::stderr(), "unknown flag: {arg}");
                return ExitCode::FAILURE;
            }
            path => {
                if input_path.is_none() {
                    input_path = Some(path);
                } else {
                    let _ = writeln!(io::stderr(), "unexpected positional argument: {path}");
                    return ExitCode::FAILURE;
                }
            }
        }
        i += 1;
    }

    let Some(in_path) = input_path else {
        let _ = writeln!(io::stderr(), "missing input .TC file path");
        return ExitCode::FAILURE;
    };

    let mut bytes = match fs::read(in_path) {
        Ok(data) => data,
        Err(err) => {
            let _ = writeln!(io::stderr(), "failed to read {in_path}: {err}");
            return ExitCode::FAILURE;
        }
    };

    if check_only {
        match check_tc_sanitized(&bytes, options) {
            Ok(audit) if audit.is_clean() => {
                let _ = writeln!(io::stdout(), "{in_path}: sanitized (clean)");
                ExitCode::SUCCESS
            }
            Ok(audit) => {
                let _ = writeln!(
                    io::stderr(),
                    "{in_path}: unsanitized (serial={}, vins={}, timestamps={})",
                    audit.dongle_serial_present,
                    audit.unsanitized_vins,
                    audit.unsanitized_timestamps
                );
                ExitCode::FAILURE
            }
            Err(err) => {
                let _ = writeln!(io::stderr(), "{in_path}: parse error: {err}");
                ExitCode::FAILURE
            }
        }
    } else {
        let audit = match sanitize_tc_in_place(&mut bytes, options) {
            Ok(a) => a,
            Err(err) => {
                let _ = writeln!(io::stderr(), "{in_path}: sanitize error: {err}");
                return ExitCode::FAILURE;
            }
        };
        let out_path = output_path.unwrap_or(in_path);
        if let Err(err) = fs::write(out_path, &bytes) {
            let _ = writeln!(io::stderr(), "failed to write {out_path}: {err}");
            return ExitCode::FAILURE;
        }
        let _ = writeln!(
            io::stdout(),
            "sanitized {out_path} (serial={}, vins={}, timestamps={})",
            audit.dongle_serial_present,
            audit.unsanitized_vins,
            audit.unsanitized_timestamps
        );
        ExitCode::SUCCESS
    }
}
