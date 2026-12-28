#![forbid(unsafe_code)]

//! Command-line interface and MCP server entrypoint for VEDA.

mod live;
mod mcp;
mod obd;
mod plugin;
mod pull;

use std::env;
use std::fs::{self, File};
use std::io::{self, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use pull::{PullOptions, SystemAdb, pull_tc_files};
use serde::Serialize;
use tracing::{debug, error, info};
use veda_core::{
    SanitizeOptions, Session, ValidationOptions, analyze_session, check_tc_sanitized,
    core_contract_files, export_csv, export_json, export_mdf4_to_writer, format_contract_json,
    parse_csv, parse_tc, sanitize_tc_in_place, validate_report_json,
};

#[derive(Debug, Parser)]
#[command(
    name = "veda",
    version,
    about = "Vehicle Evidence and Diagnostic Analyzer (VEDA)"
)]
struct Cli {
    /// Emit verbose diagnostic logs to stderr.
    #[arg(short, long, global = true)]
    verbose: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Clone, Copy)]
enum CliErrorCode {
    Io,
    Parse,
    Export,
    Pull,
    Runtime,
    Mcp,
    Serialize,
}

impl CliErrorCode {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Io => "io_error",
            Self::Parse => "parse_error",
            Self::Export => "export_error",
            Self::Pull => "pull_error",
            Self::Runtime => "runtime_error",
            Self::Mcp => "mcp_error",
            Self::Serialize => "serialize_error",
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ExportFormat {
    Csv,
    Json,
    Mf4,
}

impl From<ExportFormat> for veda_core::ExportFormat {
    fn from(value: ExportFormat) -> Self {
        match value {
            ExportFormat::Csv => Self::Csv,
            ExportFormat::Json => Self::Json,
            ExportFormat::Mf4 => Self::Mf4,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum McpTransport {
    Stdio,
    Http,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Incrementally pull .TC recordings from an Android device over ADB.
    Pull {
        /// Local output directory for pulled .TC files.
        #[arg(short, long, default_value = ".")]
        output: PathBuf,
        /// Sanitize pulled .TC files in place immediately after transfer.
        #[arg(long)]
        sanitize: bool,
        /// Also scrub recording timestamps when --sanitize is enabled.
        #[arg(long)]
        scrub_timestamps: bool,
        /// Discover and report files without transferring them.
        #[arg(long)]
        dry_run: bool,
        /// Pull plaintext eDiag `DiagnoseLog` files instead of `.TC` recordings.
        #[arg(long)]
        diagnoselog: bool,
    },
    /// Scrub identifying metadata in a .TC file in place or audit with --check.
    Sanitize {
        /// Audit only without modifying the file; exits non-zero if unsanitized.
        #[arg(long)]
        check: bool,
        /// Also scrub or audit recording timestamps in the string table.
        #[arg(long)]
        scrub_timestamps: bool,
        /// Path to the input .TC file.
        input: PathBuf,
        /// Optional output path; defaults to modifying input in place.
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Convert a .TC or OBD-II CSV session to CSV, JSON, or ASAM MDF4.
    Convert {
        /// Target open-standard format.
        #[arg(long, value_enum)]
        to: ExportFormat,
        /// Path to the input .TC or .CSV recording.
        input: PathBuf,
        /// Optional output file path; streams to stdout when omitted.
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Run deterministic telemetry analysis and print structured JSON to stdout.
    Analyze {
        /// Path to the input .TC or .CSV recording.
        input: PathBuf,
    },
    /// Validate an agent-authored diagnostic report against raw session telemetry.
    Validate {
        /// Path to the raw .TC or .CSV session.
        session: PathBuf,
        /// Path to the candidate diagnostic report JSON.
        report: PathBuf,
    },
    /// Run the VEDA MCP server over stdio or Streamable HTTP.
    Mcp {
        /// MCP transport mode, either `stdio` or `http`.
        #[arg(long, value_enum, default_value_t = McpTransport::Stdio)]
        transport: McpTransport,
        /// Bind address when `--transport http` is selected.
        #[arg(long, default_value = "127.0.0.1:8080")]
        bind: String,
    },
    /// Generate or verify open data contract schemas and `OpenAPI` 3.1 specs.
    Contracts {
        #[command(subcommand)]
        action: ContractsAction,
    },
    /// Scaffold and verify BYOP Data Packs and plugin manifests.
    Plugin {
        #[command(subcommand)]
        action: plugin::PluginAction,
    },
    /// Direct live OBD-II and raw-CAN VCI diagnostics (`veda-obd`).
    Obd {
        #[command(subcommand)]
        action: obd::ObdAction,
    },
    /// Stream and crash-safely record live OBD-II telemetry (`kingpro`, `elm327`, or `replay`).
    Live {
        /// Adapter backend (`kingpro`, `elm327`, or `replay`).
        #[arg(long, value_enum, default_value_t = live::LiveAdapter::Elm327)]
        adapter: live::LiveAdapter,
        /// Bluetooth MAC, TCP `host:port`, serial device path, or `.TC`/`.CSV` path for `replay`.
        #[arg(long)]
        target: String,
        /// Path to a local `DiagnoseLog` file (required for `--adapter kingpro`).
        #[arg(long)]
        diagnoselog: Option<PathBuf>,
        /// Target CAN bus profile (`hs-can` or `ms-can`).
        #[arg(long, default_value = "hs-can")]
        bus: String,
        /// Generic Mode 01 polling preset (`basic`, `fuel-trim`, `powertrain`, `full`).
        #[arg(long, default_value = "basic")]
        preset: String,
        /// Optional Tier-1 Data Pack `.toml` file supplying additional OEM `[[signal_defs]]`.
        #[arg(long)]
        data_pack: Option<PathBuf>,
        /// Optional diagnostic domain filter for `[[signal_defs]]` (e.g. `boost`, `misfire`, `fuel_trim`).
        #[arg(long)]
        domain: Option<String>,
        /// Target polling rate in Hz (`0.2..=20.0`).
        #[arg(long, default_value_t = 2.0)]
        hz: f64,
        /// Stop automatically after writing `N` frames.
        #[arg(long)]
        max_frames: Option<usize>,
        /// Replay speed multiplier for `--adapter replay` (`1.0` real-time, `0.0` instant).
        #[arg(long, default_value_t = 1.0)]
        speed: f64,
        /// Enable guided 5-second KOEO parity start and preset drive cues on stderr.
        #[arg(long, default_value_t = false)]
        guided: bool,
        /// Output CSV path for crash-safe incremental recording.
        #[arg(short, long)]
        output: PathBuf,
    },
}

#[derive(Debug, Subcommand)]
enum ContractsAction {
    /// Emit canonical JSON Schema and `OpenAPI` 3.1 files from Rust code.
    Generate {
        /// Output directory for generated contract files.
        #[arg(short, long, default_value = "schemas")]
        output: PathBuf,
    },
    /// Verify checked-in contract files match code-generated specs and fail on drift.
    Check {
        /// Directory containing checked-in contract files.
        #[arg(short, long, default_value = "schemas")]
        dir: PathBuf,
    },
}

#[derive(Debug, Serialize)]
struct CliErrorOutput<'a> {
    code: &'a str,
    error: String,
}

#[derive(Debug, Serialize)]
struct SanitizeOutput<'a> {
    path: &'a str,
    mode: &'a str,
    clean: bool,
    dongle_serial_present: bool,
    unsanitized_vins: usize,
    unsanitized_timestamps: usize,
}

#[derive(Debug, Serialize)]
struct ConvertOutput<'a> {
    format: &'a str,
    output: &'a str,
    frame_count: usize,
    channel_count: usize,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    init_tracing(cli.verbose);

    match cli.command {
        Commands::Pull {
            output,
            sanitize,
            scrub_timestamps,
            dry_run,
            diagnoselog,
        } => run_pull(&PullOptions {
            output_dir: output,
            sanitize,
            scrub_timestamps,
            dry_run,
            diagnoselog,
        }),
        Commands::Sanitize {
            check,
            scrub_timestamps,
            input,
            output,
        } => run_sanitize(check, scrub_timestamps, &input, output.as_deref()),
        Commands::Convert { to, input, output } => run_convert(to, &input, output.as_deref()),
        Commands::Analyze { input } => run_analyze(&input),
        Commands::Validate { session, report } => run_validate(&session, &report),
        Commands::Mcp { transport, bind } => run_mcp(transport, &bind),
        Commands::Contracts { action } => run_contracts(action),
        Commands::Plugin { action } => plugin::run_plugin(action),
        Commands::Obd { action } => obd::run_obd(action),
        Commands::Live {
            adapter,
            target,
            diagnoselog,
            bus,
            preset,
            data_pack,
            domain,
            hz,
            max_frames,
            speed,
            guided,
            output,
        } => live::run_live(&live::LiveOptions {
            adapter,
            target,
            diagnoselog,
            bus,
            preset,
            data_pack,
            domain,
            hz,
            max_frames,
            speed,
            guided,
            output,
        }),
    }
}

fn all_contract_files() -> Vec<(&'static str, serde_json::Value)> {
    let mut files = core_contract_files();
    files.push(("mcp-tools.json", mcp::pinned_tools_schema()));
    files
}

fn run_contracts(action: ContractsAction) -> ExitCode {
    let specs = all_contract_files();
    match action {
        ContractsAction::Generate { output } => {
            if let Err(err) = fs::create_dir_all(&output) {
                return emit_error(
                    CliErrorCode::Io,
                    format!("failed to create {}: {err}", output.display()),
                );
            }
            let mut written = Vec::with_capacity(specs.len());
            for (name, value) in specs {
                let rendered = format_contract_json(&value);
                let target = output.join(name);
                if let Err(err) = fs::write(&target, rendered) {
                    return emit_error(
                        CliErrorCode::Io,
                        format!("failed to write {}: {err}", target.display()),
                    );
                }
                written.push(target.display().to_string());
            }
            emit_json(&serde_json::json!({ "generated": written }))
        }
        ContractsAction::Check { dir } => {
            let mut drifted = Vec::new();
            for (name, value) in specs {
                let expected = format_contract_json(&value);
                let target = dir.join(name);
                match fs::read_to_string(&target) {
                    Ok(actual) if actual == expected => {}
                    Ok(_) => drifted.push(format!("{name}: content differs from code")),
                    Err(_) => drifted.push(format!("{name}: missing at {}", target.display())),
                }
            }
            if drifted.is_empty() {
                return emit_json(&serde_json::json!({ "valid": true, "drifted": [] }));
            }
            let _ = emit_json(&serde_json::json!({ "valid": false, "drifted": drifted }));
            ExitCode::FAILURE
        }
    }
}

fn run_mcp(transport: McpTransport, bind: &str) -> ExitCode {
    let runtime = match transport {
        McpTransport::Stdio => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build(),
        McpTransport::Http => tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build(),
    };

    let runtime = match runtime {
        Ok(rt) => rt,
        Err(err) => {
            return emit_error(
                CliErrorCode::Runtime,
                format!("failed to start tokio: {err}"),
            );
        }
    };

    let result = match transport {
        McpTransport::Stdio => runtime.block_on(mcp::run_stdio()),
        McpTransport::Http => runtime.block_on(mcp::run_http(bind)),
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => emit_error(CliErrorCode::Mcp, format!("MCP server error: {err}")),
    }
}

fn init_tracing(verbose: bool) {
    let level = if verbose {
        tracing::Level::DEBUG
    } else {
        match env::var("VEDA_LOG")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "trace" => tracing::Level::TRACE,
            "debug" => tracing::Level::DEBUG,
            "info" => tracing::Level::INFO,
            "error" => tracing::Level::ERROR,
            _ => tracing::Level::WARN,
        }
    };

    let _ = tracing_subscriber::fmt()
        .with_writer(io::stderr)
        .with_max_level(level)
        .with_ansi(false)
        .try_init();
}

fn emit_json<T: Serialize>(value: &T) -> ExitCode {
    match serde_json::to_string_pretty(value) {
        Ok(text) => {
            if let Err(err) = writeln!(io::stdout(), "{text}") {
                error!("failed to write stdout: {err}");
                return ExitCode::FAILURE;
            }
            ExitCode::SUCCESS
        }
        Err(err) => emit_error(
            CliErrorCode::Serialize,
            format!("JSON serialization failed: {err}"),
        ),
    }
}

fn emit_error(code: CliErrorCode, message: String) -> ExitCode {
    let code_str = code.as_str();
    error!(code = code_str, "{message}");
    let payload = CliErrorOutput {
        code: code_str,
        error: message,
    };
    if let Ok(text) = serde_json::to_string(&payload) {
        let _ = writeln!(io::stderr(), "{text}");
    }
    ExitCode::FAILURE
}

fn load_session(path: &Path) -> Result<Session, (CliErrorCode, String)> {
    debug!(path = %path.display(), "loading telemetry session");
    let is_csv = path
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(veda_core::SourceFormat::from_filename)
        == Some(veda_core::SourceFormat::Csv);

    if is_csv {
        let file = File::open(path).map_err(|err| {
            (
                CliErrorCode::Io,
                format!("failed to open {}: {err}", path.display()),
            )
        })?;
        parse_csv(BufReader::new(file)).map_err(|err| {
            (
                CliErrorCode::Parse,
                format!("failed to parse CSV {}: {err}", path.display()),
            )
        })
    } else {
        let bytes = fs::read(path).map_err(|err| {
            (
                CliErrorCode::Io,
                format!("failed to read {}: {err}", path.display()),
            )
        })?;
        parse_tc(&bytes).map_err(|err| {
            (
                CliErrorCode::Parse,
                format!("failed to parse .TC {}: {err}", path.display()),
            )
        })
    }
}

fn run_pull(opts: &PullOptions) -> ExitCode {
    info!(output = %opts.output_dir.display(), sanitize = opts.sanitize, "running veda pull");
    match pull_tc_files(&SystemAdb, opts) {
        Ok(summary) => emit_json(&summary),
        Err(err) => emit_error(CliErrorCode::Pull, err.to_string()),
    }
}

fn run_sanitize(
    check_only: bool,
    scrub_timestamps: bool,
    input: &Path,
    output: Option<&Path>,
) -> ExitCode {
    let options = SanitizeOptions { scrub_timestamps };
    let mut bytes = match fs::read(input) {
        Ok(b) => b,
        Err(err) => {
            return emit_error(
                CliErrorCode::Io,
                format!("failed to read {}: {err}", input.display()),
            );
        }
    };

    if check_only {
        match check_tc_sanitized(&bytes, options) {
            Ok(audit) => {
                let out = SanitizeOutput {
                    path: &input.to_string_lossy(),
                    mode: "check",
                    clean: audit.is_clean(),
                    dongle_serial_present: audit.dongle_serial_present,
                    unsanitized_vins: audit.unsanitized_vins,
                    unsanitized_timestamps: audit.unsanitized_timestamps,
                };
                let _ = emit_json(&out);
                if audit.is_clean() {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                }
            }
            Err(err) => emit_error(CliErrorCode::Parse, format!("{}: {err}", input.display())),
        }
    } else {
        let audit = match sanitize_tc_in_place(&mut bytes, options) {
            Ok(a) => a,
            Err(err) => {
                return emit_error(CliErrorCode::Parse, format!("{}: {err}", input.display()));
            }
        };
        let target = output.unwrap_or(input);
        if let Err(err) = fs::write(target, &bytes) {
            return emit_error(
                CliErrorCode::Io,
                format!("failed to write {}: {err}", target.display()),
            );
        }
        let out = SanitizeOutput {
            path: &target.to_string_lossy(),
            mode: "sanitize",
            clean: true,
            dongle_serial_present: audit.dongle_serial_present,
            unsanitized_vins: audit.unsanitized_vins,
            unsanitized_timestamps: audit.unsanitized_timestamps,
        };
        emit_json(&out)
    }
}

fn run_convert(format: ExportFormat, input: &Path, output: Option<&Path>) -> ExitCode {
    let session = match load_session(input) {
        Ok(s) => s,
        Err((code, msg)) => return emit_error(code, msg),
    };

    let format_name = veda_core::ExportFormat::from(format).as_str();

    if let Some(out_path) = output {
        let file = match File::create(out_path) {
            Ok(f) => f,
            Err(err) => {
                return emit_error(
                    CliErrorCode::Io,
                    format!("failed to create {}: {err}", out_path.display()),
                );
            }
        };
        if let Err(err) = write_export(format, &session, file) {
            return emit_error(CliErrorCode::Export, err);
        }
        let summary = ConvertOutput {
            format: format_name,
            output: &out_path.to_string_lossy(),
            frame_count: session.frame_count(),
            channel_count: session.channels().len(),
        };
        emit_json(&summary)
    } else {
        let stdout = io::stdout();
        let lock = stdout.lock();
        if let Err(err) = write_export(format, &session, lock) {
            return emit_error(CliErrorCode::Export, err);
        }
        ExitCode::SUCCESS
    }
}

fn write_export<W: Write>(
    format: ExportFormat,
    session: &Session,
    writer: W,
) -> Result<(), String> {
    match format {
        ExportFormat::Csv => export_csv(session, writer).map_err(|e| e.to_string()),
        ExportFormat::Json => export_json(session, writer).map_err(|e| e.to_string()),
        ExportFormat::Mf4 => export_mdf4_to_writer(session, writer).map_err(|e| e.to_string()),
    }
}

fn run_analyze(input: &Path) -> ExitCode {
    let session = match load_session(input) {
        Ok(s) => s,
        Err((code, msg)) => return emit_error(code, msg),
    };
    let analysis = analyze_session(&session);
    emit_json(&analysis)
}

fn run_validate(session_path: &Path, report_path: &Path) -> ExitCode {
    let session = match load_session(session_path) {
        Ok(s) => s,
        Err((code, msg)) => return emit_error(code, msg),
    };
    let report_json = match fs::read_to_string(report_path) {
        Ok(s) => s,
        Err(err) => {
            return emit_error(
                CliErrorCode::Io,
                format!("failed to read {}: {err}", report_path.display()),
            );
        }
    };

    let result = validate_report_json(&session, &report_json, ValidationOptions::new());
    let _ = emit_json(&result);
    if result.valid {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
