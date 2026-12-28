//! Incremental Android `.TC` log extractor over ADB for `veda pull`.
//!
//! Discovers `ThinkDiag`, `Kingbolen`, and Launch `.TC` recordings under
//! `/sdcard/`, using a mandatory trailing slash so Android's symlink resolves,
//! recovers automatically from stale Linux ADB daemon state via
//! `adb kill-server` and `adb start-server`, skips files already present
//! locally, and optionally scrubs identifying metadata in place on pull.

use core::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;
use veda_core::{SanitizeOptions, TcParseError, sanitize_tc_in_place};

/// Options controlling `veda pull`.
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)]
pub struct PullOptions {
    /// Local directory where pulled `.TC` files are saved.
    pub output_dir: PathBuf,
    /// When `true`, sanitize pulled `.TC` files in place immediately after pull.
    pub sanitize: bool,
    /// When `true` alongside `sanitize`, also scrub recording timestamps.
    pub scrub_timestamps: bool,
    /// When `true`, report discovered files without pulling them.
    pub dry_run: bool,
    /// When `true`, pull `DiagnoseLog` files instead of `.TC` recordings.
    pub diagnoselog: bool,
}

/// Summary of a completed `veda pull` invocation.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct PullSummary {
    /// Serial of the Android device used.
    pub device_serial: String,
    /// Whether the ADB daemon had to be restarted to detect the device.
    pub recovered_daemon: bool,
    /// Total `.TC` files discovered under `/sdcard/`.
    pub discovered: usize,
    /// Files newly pulled from the device.
    pub pulled: usize,
    /// Files skipped because they already existed locally.
    pub skipped: usize,
    /// Pulled files scrubbed in place with `--sanitize`.
    pub sanitized: usize,
}

/// Captured stdout, stderr, and exit status from an ADB invocation.
#[derive(Debug, Clone)]
pub struct AdbOutput {
    /// `true` when the command exited with status `0`.
    pub success: bool,
    /// Captured UTF-8 standard output.
    pub stdout: String,
    /// Captured UTF-8 standard error.
    pub stderr: String,
}

/// Mockable ADB command execution boundary per `M-MOCKABLE-SYSCALLS`.
pub trait AdbRunner {
    /// Executes `adb` with the given argument list.
    ///
    /// # Errors
    ///
    /// Returns [`io::Error`] if spawning `adb` fails, such as when `adb`
    /// is not installed on `PATH`.
    fn run(&self, args: &[&str]) -> io::Result<AdbOutput>;
}

/// Production [`AdbRunner`] invoking the `adb` binary on `PATH`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemAdb;

impl AdbRunner for SystemAdb {
    fn run(&self, args: &[&str]) -> io::Result<AdbOutput> {
        let output = Command::new("adb").args(args).output()?;
        Ok(AdbOutput {
            success: output.status.success(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

/// Errors returned by [`pull_tc_files`].
#[derive(Debug)]
pub enum PullError {
    /// Local filesystem or `adb` process spawn failure.
    Io(io::Error),
    /// No authorized Android device was detected even after ADB daemon recovery.
    NoDeviceFound,
    /// An `adb` subcommand exited with a non-zero status.
    AdbCommandFailed {
        /// Human-readable step description.
        step: &'static str,
        /// Captured stderr or stdout message from `adb`.
        detail: String,
    },
    /// In-place sanitization failed on a pulled `.TC` file.
    Sanitize {
        /// Path of the pulled file.
        path: PathBuf,
        /// Underlying `.TC` sanitizer error.
        source: TcParseError,
    },
}

impl From<io::Error> for PullError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

impl fmt::Display for PullError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "I/O error: {err}"),
            Self::NoDeviceFound => write!(
                f,
                "no authorized Android device detected over ADB (check USB debugging)"
            ),
            Self::AdbCommandFailed { step, detail } => {
                write!(f, "adb {step} failed: {detail}")
            }
            Self::Sanitize { path, source } => {
                write!(f, "failed to sanitize {}: {source}", path.display())
            }
        }
    }
}

impl std::error::Error for PullError {}

/// Discovers and incrementally pulls `.TC` recordings from a connected Android device.
///
/// # Errors
///
/// Returns [`PullError`] if `adb` cannot be executed, no authorized device is
/// available after daemon recovery, pulling fails, or `--sanitize` fails.
pub fn pull_tc_files<A: AdbRunner>(
    adb: &A,
    options: &PullOptions,
) -> Result<PullSummary, PullError> {
    let (device_serial, recovered_daemon) = detect_device_with_recovery(adb)?;
    let remote_files = if options.diagnoselog {
        discover_remote_diagnoselog_files(adb, &device_serial)?
    } else {
        discover_remote_tc_files(adb, &device_serial)?
    };

    if !options.dry_run {
        fs::create_dir_all(&options.output_dir)?;
    }

    let mut summary = PullSummary {
        device_serial: device_serial.clone(),
        recovered_daemon,
        discovered: remote_files.len(),
        pulled: 0,
        skipped: 0,
        sanitized: 0,
    };

    let sanitize_opts = SanitizeOptions {
        scrub_timestamps: options.scrub_timestamps,
    };

    for remote in &remote_files {
        let Some(filename) = safe_local_filename(remote) else {
            continue;
        };
        let local_path = options.output_dir.join(filename);
        if local_path.exists() {
            summary.skipped += 1;
            continue;
        }
        if options.dry_run {
            summary.pulled += 1;
            continue;
        }

        let local_str = local_path.to_string_lossy().into_owned();
        let pull_out = adb.run(&["-s", &device_serial, "pull", remote, &local_str])?;
        if !pull_out.success {
            return Err(PullError::AdbCommandFailed {
                step: "pull",
                detail: first_non_empty(&pull_out.stderr, &pull_out.stdout),
            });
        }
        summary.pulled += 1;

        if options.sanitize && !options.diagnoselog {
            sanitize_local_file(&local_path, sanitize_opts)?;
            summary.sanitized += 1;
        }
    }

    Ok(summary)
}

fn detect_device_with_recovery<A: AdbRunner>(adb: &A) -> Result<(String, bool), PullError> {
    if let Ok(out) = adb.run(&["devices"])
        && out.success
        && let Some(serial) = parse_first_ready_device(&out.stdout)
    {
        return Ok((serial, false));
    }

    // Recover from stale Linux ADB daemon state and retry once.
    let _ = adb.run(&["kill-server"]);
    let start = adb.run(&["start-server"])?;
    if !start.success {
        return Err(PullError::AdbCommandFailed {
            step: "start-server",
            detail: first_non_empty(&start.stderr, &start.stdout),
        });
    }

    let retry = adb.run(&["devices"])?;
    if !retry.success {
        return Err(PullError::AdbCommandFailed {
            step: "devices",
            detail: first_non_empty(&retry.stderr, &retry.stdout),
        });
    }
    let serial = parse_first_ready_device(&retry.stdout).ok_or(PullError::NoDeviceFound)?;
    Ok((serial, true))
}

fn discover_remote_tc_files<A: AdbRunner>(
    adb: &A,
    device_serial: &str,
) -> Result<Vec<String>, PullError> {
    // Trailing slash on `/sdcard/` is mandatory on Android because `/sdcard` is a symlink.
    // Use `-maxdepth 10` so recordings inside `/sdcard/Android/data/<pkg>/files/ThinkCar/ThinkDiag/images/` are discovered.
    let out = adb.run(&[
        "-s",
        device_serial,
        "shell",
        "find /sdcard/ -maxdepth 10 -type f \\( -name '*.TC' -o -name '*.tc' \\) 2>/dev/null",
    ])?;
    if !out.success && out.stdout.trim().is_empty() {
        return Err(PullError::AdbCommandFailed {
            step: "shell find",
            detail: first_non_empty(&out.stderr, &out.stdout),
        });
    }

    let mut paths: Vec<String> = out
        .stdout
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("/sdcard/") && has_tc_extension(line))
        .map(ToOwned::to_owned)
        .collect();
    paths.sort();
    paths.dedup();
    Ok(paths)
}

fn discover_remote_diagnoselog_files<A: AdbRunner>(
    adb: &A,
    device_serial: &str,
) -> Result<Vec<String>, PullError> {
    let out = adb.run(&[
        "-s",
        device_serial,
        "shell",
        "find /sdcard/ -maxdepth 10 -type f -path '*/DiagnoseLog/*' ! -name '*.dat' ! -name '*.tmp' 2>/dev/null",
    ])?;
    if !out.success && out.stdout.trim().is_empty() {
        return Err(PullError::AdbCommandFailed {
            step: "shell find diagnoselog",
            detail: first_non_empty(&out.stderr, &out.stdout),
        });
    }

    let mut paths: Vec<String> = out
        .stdout
        .lines()
        .map(str::trim)
        .filter(|line| {
            line.starts_with("/sdcard/") && line.to_ascii_lowercase().contains("diagnoselog")
        })
        .map(ToOwned::to_owned)
        .collect();
    paths.sort();
    paths.dedup();
    Ok(paths)
}

fn parse_first_ready_device(stdout: &str) -> Option<String> {
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("List of devices") || trimmed.starts_with('*')
        {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let serial = parts.next()?;
        let state = parts.next()?;
        if state == "device" {
            return Some(serial.to_owned());
        }
    }
    None
}

fn has_tc_extension(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("tc"))
}

fn safe_local_filename(remote_path: &str) -> Option<String> {
    let base: String = remote_path
        .rsplit('/')
        .next()?
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    let trimmed = base.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." || trimmed.contains('\\') {
        return None;
    }
    Some(trimmed.to_owned())
}

fn sanitize_local_file(path: &Path, options: SanitizeOptions) -> Result<(), PullError> {
    let mut bytes = fs::read(path)?;
    let _audit =
        sanitize_tc_in_place(&mut bytes, options).map_err(|source| PullError::Sanitize {
            path: path.to_path_buf(),
            source,
        })?;
    fs::write(path, &bytes)?;
    Ok(())
}

fn first_non_empty(primary: &str, fallback: &str) -> String {
    let p = primary.trim();
    if !p.is_empty() {
        return p.to_owned();
    }
    fallback.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use veda_core::{SanitizeOptions, check_tc_sanitized};

    use super::{AdbOutput, AdbRunner, PullError, PullOptions, pull_tc_files};

    struct MockAdb {
        calls: RefCell<Vec<Vec<String>>>,
        devices_responses: RefCell<Vec<AdbOutput>>,
        find_stdout: String,
        pull_payload: Vec<u8>,
    }

    impl AdbRunner for MockAdb {
        fn run(&self, args: &[&str]) -> std::io::Result<AdbOutput> {
            self.calls
                .borrow_mut()
                .push(args.iter().map(|s| (*s).to_owned()).collect());

            if args == ["devices"] {
                let mut responses = self.devices_responses.borrow_mut();
                if !responses.is_empty() {
                    return Ok(responses.remove(0));
                }
                return Ok(AdbOutput {
                    success: true,
                    stdout: "List of devices attached\n".into(),
                    stderr: String::new(),
                });
            }
            if args == ["kill-server"] || args == ["start-server"] {
                return Ok(AdbOutput {
                    success: true,
                    stdout: String::new(),
                    stderr: String::new(),
                });
            }
            if args.get(2) == Some(&"shell") {
                return Ok(AdbOutput {
                    success: true,
                    stdout: self.find_stdout.clone(),
                    stderr: String::new(),
                });
            }
            if args.get(2) == Some(&"pull")
                && let Some(dest) = args.get(4)
            {
                std::fs::write(dest, &self.pull_payload)?;
                return Ok(AdbOutput {
                    success: true,
                    stdout: "1 file pulled.".into(),
                    stderr: String::new(),
                });
            }

            Ok(AdbOutput {
                success: false,
                stdout: String::new(),
                stderr: "unexpected mock call".into(),
            })
        }
    }

    #[test]
    fn recovers_stale_daemon_skips_existing_and_sanitizes_pulled_files()
    -> Result<(), Box<dyn std::error::Error>> {
        let fixture_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("fixtures")
            .join("sample_lsx9.tc");
        let mut dirty_tc = std::fs::read(fixture_path)?;
        dirty_tc[0x24..0x30].copy_from_slice(b"9X9Z20269999");

        let out_dir = std::env::temp_dir().join("veda_pull_unit_test");
        let _ = std::fs::remove_dir_all(&out_dir);
        std::fs::create_dir_all(&out_dir)?;
        std::fs::write(out_dir.join("existing.TC"), b"already here")?;

        let mock = MockAdb {
            calls: RefCell::new(Vec::new()),
            devices_responses: RefCell::new(vec![
                AdbOutput {
                    success: true,
                    stdout: "List of devices attached\n".into(),
                    stderr: String::new(),
                },
                AdbOutput {
                    success: true,
                    stdout: "List of devices attached\nMOCKSERIAL01\tdevice\n".into(),
                    stderr: String::new(),
                },
            ]),
            find_stdout: "/sdcard/ThinkDiag/existing.TC\n/sdcard/Kingbolen/drive_01.TC\n".into(),
            pull_payload: dirty_tc,
        };

        let opts = PullOptions {
            output_dir: out_dir.clone(),
            sanitize: true,
            scrub_timestamps: true,
            dry_run: false,
            diagnoselog: false,
        };

        let summary = pull_tc_files(&mock, &opts)?;
        assert!(summary.recovered_daemon);
        assert_eq!(summary.device_serial, "MOCKSERIAL01");
        assert_eq!(summary.discovered, 2);
        assert_eq!(summary.skipped, 1);
        assert_eq!(summary.pulled, 1);
        assert_eq!(summary.sanitized, 1);

        let pulled_bytes = std::fs::read(out_dir.join("drive_01.TC"))?;
        let audit = check_tc_sanitized(&pulled_bytes, SanitizeOptions::strict())?;
        assert!(audit.is_clean());

        let _ = std::fs::remove_dir_all(&out_dir);
        Ok(())
    }

    #[test]
    fn returns_no_device_found_after_recovery_retry() {
        let mock = MockAdb {
            calls: RefCell::new(Vec::new()),
            devices_responses: RefCell::new(Vec::new()),
            find_stdout: String::new(),
            pull_payload: Vec::new(),
        };
        let opts = PullOptions {
            output_dir: std::env::temp_dir().join("veda_pull_none"),
            sanitize: false,
            scrub_timestamps: false,
            dry_run: true,
            diagnoselog: false,
        };
        assert!(matches!(
            pull_tc_files(&mock, &opts),
            Err(PullError::NoDeviceFound)
        ));
    }
}
