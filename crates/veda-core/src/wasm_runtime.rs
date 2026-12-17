#![forbid(unsafe_code)]

//! Pure-Rust Tier-2 WebAssembly sandbox runtime powered by `wasmi`.
//!
//! Uses standard WASI Preview 1 `stdin` -> `stdout` JSON via `_start` so plugin
//! authors in Rust, Go, C#, Swift, TypeScript, Zig, or Python can write 100%
//! memory-safe plugins with zero `unsafe` code.
//!
//! Security and resource guardrails:
//! - Ephemeral per-call `wasmi::Store`: dropped immediately after each hook
//!   call for 0 MB idle RAM regardless of installed plugin count.
//! - Hard linear memory cap via [`wasmi::ResourceLimiter`] tracking exact
//!   `peak_memory_bytes`.
//! - Hard CPU fuel budget trapping infinite loops cleanly.
//! - Default-deny WASI imports: no filesystem, no environment variables, no
//!   raw sockets.

use std::fmt;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use wasmi::{
    Caller, Config, Engine, Linker, Module, ResourceLimiter, Store, StoreLimits, StoreLimitsBuilder,
};

use crate::plugin::DEFAULT_WASM_MAX_MEM_MB;

/// Default CPU fuel budget per plugin invocation, roughly 5 million WASM instructions.
pub const DEFAULT_WASM_FUEL_BUDGET: u64 = 5_000_000;
/// Maximum accepted `.wasm` binary upload size in bytes, equal to 8 MiB.
pub const MAX_WASM_BINARY_BYTES: usize = 8 * 1024 * 1024;
/// Maximum stdout JSON output accepted from a plugin call, equal to 256 KiB.
pub const MAX_WASM_STDOUT_BYTES: usize = 256 * 1024;
/// Maximum stderr diagnostic output captured from a plugin call, equal to 8 KiB.
const MAX_WASM_STDERR_BYTES: usize = 8 * 1024;

const WASI_ESUCCESS: i32 = 0;
const WASI_EBADF: i32 = 8;
const WASI_EFAULT: i32 = 21;
const WASI_EINVAL: i32 = 28;
const WASI_ENOTSUP: i32 = 58;

/// Resource limits for one ephemeral WASM plugin invocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WasmLimits {
    /// Maximum allowed linear memory in bytes.
    pub max_memory_bytes: usize,
    /// Maximum allowed CPU fuel instructions.
    pub fuel_budget: u64,
}

impl Default for WasmLimits {
    fn default() -> Self {
        Self {
            max_memory_bytes: usize::from(DEFAULT_WASM_MAX_MEM_MB) * 1024 * 1024,
            fuel_budget: DEFAULT_WASM_FUEL_BUDGET,
        }
    }
}

impl WasmLimits {
    /// Constructs limits from a megabyte cap and optional custom fuel budget.
    #[must_use]
    pub const fn from_mb(max_memory_mb: u16, fuel_budget: u64) -> Self {
        Self {
            max_memory_bytes: (max_memory_mb as usize) * 1024 * 1024,
            fuel_budget,
        }
    }
}

/// Machine-readable execution outcome for Aspire `OTel` spans and `veda plugin bench`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WasmStatus {
    /// Completed cleanly and emitted valid JSON on `stdout`.
    Ok,
    /// Trapped after hitting the configured linear memory cap.
    OomTrapped,
    /// Trapped after exhausting the CPU fuel budget.
    FuelExhausted,
    /// Exited with a non-zero WASI exit status.
    NonZeroExit,
    /// Emitted malformed or non-JSON `stdout`.
    InvalidOutput,
    /// Failed WASM module validation or instantiation.
    ValidationError,
}

impl WasmStatus {
    /// Canonical wire string for telemetry attributes.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::OomTrapped => "oom_trapped",
            Self::FuelExhausted => "fuel_exhausted",
            Self::NonZeroExit => "non_zero_exit",
            Self::InvalidOutput => "invalid_output",
            Self::ValidationError => "validation_error",
        }
    }
}

/// Metrics and parsed JSON output from one ephemeral WASM plugin invocation.
#[derive(Debug, Clone, Serialize)]
pub struct WasmExecutionReport {
    /// Outcome status such as `ok`, `oom_trapped`, or `fuel_exhausted`.
    pub status: WasmStatus,
    /// Parsed JSON payload written to `stdout` when `status == WasmStatus::Ok`.
    pub output: Option<serde_json::Value>,
    /// Exact peak linear memory allocated during the call in bytes.
    pub peak_memory_bytes: usize,
    /// Configured memory ceiling for the call in bytes.
    pub limit_memory_bytes: usize,
    /// Exact CPU fuel instructions consumed.
    pub fuel_consumed: u64,
    /// Wall-clock execution duration in milliseconds.
    pub duration_ms: u64,
    /// Whether `peak_memory_bytes` fits inside the default 8 MiB 64 MB-container budget.
    pub fits_default_cap: bool,
    /// Optional error message on failure.
    pub error: Option<String>,
    /// Captured UTF-8 `stderr` output from the guest plugin when non-empty.
    pub stderr: Option<String>,
}

/// Request envelope written to the plugin's in-memory `stdin`.
#[derive(Debug, Serialize)]
struct HookEnvelope<'a> {
    hook: &'a str,
    input: &'a serde_json::Value,
}

#[derive(Debug)]
struct WasiPipeState {
    stdin: Vec<u8>,
    stdin_pos: usize,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    exit_code: Option<i32>,
    oom_hit: bool,
    peak_memory_bytes: usize,
    limits: StoreLimits,
}

/// Maximum number of WASI iovec entries accepted in a single `fd_read` or `fd_write` call.
pub const MAX_WASI_IOVS: usize = 1_024;

/// Maximum number of elements allowed in any WASM table.
pub const MAX_WASM_TABLE_ELEMENTS: u32 = 65_536;

impl WasiPipeState {
    fn new(stdin: Vec<u8>, max_memory_bytes: usize) -> Self {
        let limits = StoreLimitsBuilder::new()
            .memory_size(max_memory_bytes)
            .memories(1)
            .table_elements(MAX_WASM_TABLE_ELEMENTS)
            .tables(8)
            .instances(4)
            .build();
        Self {
            stdin,
            stdin_pos: 0,
            stdout: Vec::new(),
            stderr: Vec::new(),
            exit_code: None,
            oom_hit: false,
            peak_memory_bytes: 0,
            limits,
        }
    }
}

impl ResourceLimiter for WasiPipeState {
    fn memory_growing(
        &mut self,
        current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> Result<bool, wasmi::errors::MemoryError> {
        self.peak_memory_bytes = self.peak_memory_bytes.max(current);
        let allowed = self.limits.memory_growing(current, desired, maximum)?;
        if allowed {
            self.peak_memory_bytes = self.peak_memory_bytes.max(desired);
        } else {
            self.oom_hit = true;
        }
        Ok(allowed)
    }

    fn table_growing(
        &mut self,
        current: u32,
        desired: u32,
        maximum: Option<u32>,
    ) -> Result<bool, wasmi::errors::TableError> {
        let allowed = self.limits.table_growing(current, desired, maximum)?;
        if !allowed {
            self.oom_hit = true;
        }
        Ok(allowed)
    }

    fn instances(&self) -> usize {
        self.limits.instances()
    }

    fn tables(&self) -> usize {
        self.limits.tables()
    }

    fn memories(&self) -> usize {
        self.limits.memories()
    }
}

#[derive(Debug)]
struct CleanProcExit(i32);

impl fmt::Display for CleanProcExit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "wasi proc_exit({})", self.0)
    }
}

impl std::error::Error for CleanProcExit {}
impl wasmi::core::HostError for CleanProcExit {}

/// Custom WASM section name carrying an embedded `veda-plugin.toml` manifest.
pub const WASM_MANIFEST_SECTION_NAME: &str = "veda_manifest";

fn push_uleb128(out: &mut Vec<u8>, mut val: usize) {
    loop {
        let mut byte = u8::try_from(val & 0x7f).unwrap_or(0);
        val >>= 7;
        if val != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if val == 0 {
            break;
        }
    }
}

fn read_uleb128(bytes: &[u8], pos: &mut usize) -> Option<usize> {
    let mut result: usize = 0;
    let mut shift: u32 = 0;
    loop {
        let b = *bytes.get(*pos)?;
        *pos += 1;
        let low = usize::from(b & 0x7f);
        result |= low.checked_shl(shift)?;
        if b & 0x80 == 0 {
            return Some(result);
        }
        shift += 7;
        if shift >= usize::BITS {
            return None;
        }
    }
}

/// Extracts an embedded UTF-8 `veda-plugin.toml` manifest from a WASM binary.
///
/// Looks for a WASM Custom Section named `"veda_manifest"` and returns `Ok(None)`
/// if no such section is present.
///
/// # Errors
///
/// Returns an error if the WASM header/sections are truncated or the embedded
/// manifest is not valid UTF-8.
pub fn extract_manifest_from_wasm(wasm_bytes: &[u8]) -> Result<Option<String>, String> {
    if wasm_bytes.len() < 8 || &wasm_bytes[..4] != b"\0asm" {
        return Err("Input is not a valid WebAssembly binary.".to_owned());
    }
    let mut pos = 8usize;
    let mut found: Option<String> = None;
    while pos < wasm_bytes.len() {
        let section_id = wasm_bytes[pos];
        pos += 1;
        let section_len = read_uleb128(wasm_bytes, &mut pos)
            .ok_or_else(|| "Truncated WASM section.".to_owned())?;
        let end = pos
            .checked_add(section_len)
            .filter(|&e| e <= wasm_bytes.len())
            .ok_or_else(|| "Truncated WASM section payload.".to_owned())?;
        if section_id == 0 {
            let mut sec_pos = pos;
            if let Some(name_len) = read_uleb128(wasm_bytes, &mut sec_pos)
                && let Some(name_end) = sec_pos.checked_add(name_len)
                && name_end <= end
                && &wasm_bytes[sec_pos..name_end] == WASM_MANIFEST_SECTION_NAME.as_bytes()
            {
                if found.is_some() {
                    return Err(
                        "WASM binary contains duplicate veda_manifest custom sections.".to_owned(),
                    );
                }
                let text = std::str::from_utf8(&wasm_bytes[name_end..end]).map_err(|_| {
                    "Embedded veda_manifest custom section is not valid UTF-8.".to_owned()
                })?;
                found = Some(text.to_owned());
            }
        }
        pos = end;
    }
    Ok(found)
}

fn strip_manifest_sections(wasm_bytes: &[u8]) -> Result<Vec<u8>, String> {
    if wasm_bytes.len() < 8 || &wasm_bytes[..4] != b"\0asm" {
        return Err("Input is not a valid WebAssembly binary.".to_owned());
    }
    let mut out = Vec::with_capacity(wasm_bytes.len());
    out.extend_from_slice(&wasm_bytes[..8]);
    let mut pos = 8usize;
    while pos < wasm_bytes.len() {
        let sec_start = pos;
        let section_id = wasm_bytes[pos];
        pos += 1;
        let section_len = read_uleb128(wasm_bytes, &mut pos)
            .ok_or_else(|| "Truncated WASM section.".to_owned())?;
        let end = pos
            .checked_add(section_len)
            .filter(|&e| e <= wasm_bytes.len())
            .ok_or_else(|| "Truncated WASM section payload.".to_owned())?;
        let mut is_manifest = false;
        if section_id == 0 {
            let mut sec_pos = pos;
            if let Some(name_len) = read_uleb128(wasm_bytes, &mut sec_pos)
                && let Some(name_end) = sec_pos.checked_add(name_len)
                && name_end <= end
                && &wasm_bytes[sec_pos..name_end] == WASM_MANIFEST_SECTION_NAME.as_bytes()
            {
                is_manifest = true;
            }
        }
        if !is_manifest {
            out.extend_from_slice(&wasm_bytes[sec_start..end]);
        }
        pos = end;
    }
    Ok(out)
}

/// Embeds a validated `veda-plugin.toml` manifest inside a `.wasm` binary.
///
/// Writes a standard WASM Custom Section named `"veda_manifest"` and replaces
/// any previously embedded `"veda_manifest"` section.
///
/// # Errors
///
/// Returns an error if the manifest or WASM binary is invalid.
pub fn embed_manifest_in_wasm(wasm_bytes: &[u8], manifest_toml: &str) -> Result<Vec<u8>, String> {
    let manifest = crate::plugin::parse_manifest_toml(manifest_toml)?;
    if manifest.tier != crate::plugin::PluginTier::Wasm {
        return Err("Only tier = \"wasm\" manifests can be packed into a .wasm file.".to_owned());
    }
    validate_wasm_binary(wasm_bytes)?;
    let cleaned = strip_manifest_sections(wasm_bytes)?;

    let name_bytes = WASM_MANIFEST_SECTION_NAME.as_bytes();
    let payload_bytes = manifest_toml.as_bytes();
    let mut section_body = Vec::with_capacity(name_bytes.len() + payload_bytes.len() + 8);
    push_uleb128(&mut section_body, name_bytes.len());
    section_body.extend_from_slice(name_bytes);
    section_body.extend_from_slice(payload_bytes);

    let mut out = Vec::with_capacity(cleaned.len() + section_body.len() + 8);
    out.extend_from_slice(&cleaned);
    out.push(0x00); // Custom section ID
    push_uleb128(&mut out, section_body.len());
    out.extend_from_slice(&section_body);

    validate_wasm_binary(&out)?;
    Ok(out)
}

/// Validates that `wasm_bytes` is a structurally valid WebAssembly module.
///
/// Enforces the [`MAX_WASM_BINARY_BYTES`] size limit and `wasmi` validation rules.
///
/// # Errors
///
/// Returns a human-readable error if size limits or WASM validation fail.
pub fn validate_wasm_binary(wasm_bytes: &[u8]) -> Result<(), String> {
    if wasm_bytes.is_empty() || wasm_bytes.len() > MAX_WASM_BINARY_BYTES {
        return Err(format!(
            "WASM binary must be between 1 byte and {} MiB.",
            MAX_WASM_BINARY_BYTES / (1024 * 1024)
        ));
    }
    let mut cfg = Config::default();
    cfg.wasm_multi_memory(false);
    let engine = Engine::new(&cfg);
    Module::validate(&engine, wasm_bytes).map_err(|e| format!("Invalid WebAssembly module: {e}"))
}

fn read_u32_le(mem: &[u8], offset: usize) -> Option<u32> {
    let slice = mem.get(offset..offset.checked_add(4)?)?;
    let arr: [u8; 4] = slice.try_into().ok()?;
    Some(u32::from_le_bytes(arr))
}

fn write_u32_le(mem: &mut [u8], offset: usize, val: u32) -> bool {
    let Some(end) = offset.checked_add(4) else {
        return false;
    };
    let Some(slice) = mem.get_mut(offset..end) else {
        return false;
    };
    slice.copy_from_slice(&val.to_le_bytes());
    true
}

#[expect(
    clippy::too_many_lines,
    reason = "registers minimal default-deny WASI preview1 stdio host imports in one cohesive table"
)]
fn register_wasi_stdio(linker: &mut Linker<WasiPipeState>) -> Result<(), wasmi::Error> {
    linker.func_wrap(
        "wasi_snapshot_preview1",
        "fd_read",
        |mut caller: Caller<'_, WasiPipeState>,
         fd: i32,
         iovs_ptr: i32,
         iovs_len: i32,
         nread_ptr: i32|
         -> i32 {
            if fd != 0 {
                return WASI_EBADF;
            }
            let Ok(iovs_base) = usize::try_from(iovs_ptr) else {
                return WASI_EINVAL;
            };
            let Ok(iovs_cnt) = usize::try_from(iovs_len) else {
                return WASI_EINVAL;
            };
            if iovs_cnt > MAX_WASI_IOVS {
                return WASI_EINVAL;
            }
            let Ok(nread_off) = usize::try_from(nread_ptr) else {
                return WASI_EINVAL;
            };
            let Some(mem) = caller
                .get_export("memory")
                .and_then(wasmi::Extern::into_memory)
            else {
                return WASI_EFAULT;
            };
            let (mem_data, state) = mem.data_and_store_mut(&mut caller);
            let mut total_read: u32 = 0;
            for idx in 0..iovs_cnt {
                if state.stdin_pos >= state.stdin.len() {
                    break;
                }
                let Some(entry_off) = idx.checked_mul(8).and_then(|o| iovs_base.checked_add(o))
                else {
                    return WASI_EFAULT;
                };
                let (Some(buf_ptr), Some(buf_len)) = (
                    read_u32_le(mem_data, entry_off),
                    read_u32_le(mem_data, entry_off + 4),
                ) else {
                    return WASI_EFAULT;
                };
                let remaining = state.stdin.len().saturating_sub(state.stdin_pos);
                let to_copy = remaining.min(buf_len as usize);
                if to_copy == 0 {
                    continue;
                }
                let start = buf_ptr as usize;
                let Some(end) = start.checked_add(to_copy) else {
                    return WASI_EFAULT;
                };
                let Some(dst) = mem_data.get_mut(start..end) else {
                    return WASI_EFAULT;
                };
                dst.copy_from_slice(&state.stdin[state.stdin_pos..state.stdin_pos + to_copy]);
                state.stdin_pos += to_copy;
                total_read = total_read.saturating_add(u32::try_from(to_copy).unwrap_or(u32::MAX));
            }
            if !write_u32_le(mem_data, nread_off, total_read) {
                return WASI_EFAULT;
            }
            WASI_ESUCCESS
        },
    )?;

    linker.func_wrap(
        "wasi_snapshot_preview1",
        "fd_write",
        |mut caller: Caller<'_, WasiPipeState>,
         fd: i32,
         iovs_ptr: i32,
         iovs_len: i32,
         nwritten_ptr: i32|
         -> i32 {
            if fd != 1 && fd != 2 {
                return WASI_EBADF;
            }
            let Ok(iovs_base) = usize::try_from(iovs_ptr) else {
                return WASI_EINVAL;
            };
            let Ok(iovs_cnt) = usize::try_from(iovs_len) else {
                return WASI_EINVAL;
            };
            if iovs_cnt > MAX_WASI_IOVS {
                return WASI_EINVAL;
            }
            let Ok(nwritten_off) = usize::try_from(nwritten_ptr) else {
                return WASI_EINVAL;
            };
            let Some(mem) = caller
                .get_export("memory")
                .and_then(wasmi::Extern::into_memory)
            else {
                return WASI_EFAULT;
            };
            let (mem_data, state) = mem.data_and_store_mut(&mut caller);
            let mut total_written: u32 = 0;
            for idx in 0..iovs_cnt {
                let (target_len, cap) = if fd == 1 {
                    (state.stdout.len(), MAX_WASM_STDOUT_BYTES)
                } else {
                    (state.stderr.len(), MAX_WASM_STDERR_BYTES)
                };
                if target_len >= cap {
                    break;
                }
                let Some(entry_off) = idx.checked_mul(8).and_then(|o| iovs_base.checked_add(o))
                else {
                    return WASI_EFAULT;
                };
                let (Some(buf_ptr), Some(buf_len)) = (
                    read_u32_le(mem_data, entry_off),
                    read_u32_le(mem_data, entry_off + 4),
                ) else {
                    return WASI_EFAULT;
                };
                let start = buf_ptr as usize;
                let Some(end) = start.checked_add(buf_len as usize) else {
                    return WASI_EFAULT;
                };
                let Some(src) = mem_data.get(start..end) else {
                    return WASI_EFAULT;
                };
                let (target, cap) = if fd == 1 {
                    (&mut state.stdout, MAX_WASM_STDOUT_BYTES)
                } else {
                    (&mut state.stderr, MAX_WASM_STDERR_BYTES)
                };
                let avail = cap.saturating_sub(target.len());
                let take = avail.min(src.len());
                target.extend_from_slice(&src[..take]);
                total_written =
                    total_written.saturating_add(u32::try_from(src.len()).unwrap_or(u32::MAX));
            }
            if !write_u32_le(mem_data, nwritten_off, total_written) {
                return WASI_EFAULT;
            }
            WASI_ESUCCESS
        },
    )?;

    linker.func_wrap(
        "wasi_snapshot_preview1",
        "proc_exit",
        |mut caller: Caller<'_, WasiPipeState>, code: i32| -> Result<(), wasmi::Error> {
            caller.data_mut().exit_code = Some(code);
            Err(wasmi::Error::host(CleanProcExit(code)))
        },
    )?;

    // Default-deny environment and argument getters: return 0 items cleanly.
    linker.func_wrap(
        "wasi_snapshot_preview1",
        "environ_sizes_get",
        |mut caller: Caller<'_, WasiPipeState>, count_ptr: i32, buf_size_ptr: i32| -> i32 {
            let (Ok(c_off), Ok(b_off)) =
                (usize::try_from(count_ptr), usize::try_from(buf_size_ptr))
            else {
                return WASI_EINVAL;
            };
            let Some(mem) = caller
                .get_export("memory")
                .and_then(wasmi::Extern::into_memory)
            else {
                return WASI_EFAULT;
            };
            let mem_data = mem.data_mut(&mut caller);
            if !write_u32_le(mem_data, c_off, 0) || !write_u32_le(mem_data, b_off, 0) {
                return WASI_EFAULT;
            }
            WASI_ESUCCESS
        },
    )?;

    linker.func_wrap(
        "wasi_snapshot_preview1",
        "environ_get",
        |_caller: Caller<'_, WasiPipeState>, _environ: i32, _environ_buf: i32| -> i32 {
            WASI_ESUCCESS
        },
    )?;

    linker.func_wrap(
        "wasi_snapshot_preview1",
        "args_sizes_get",
        |mut caller: Caller<'_, WasiPipeState>, count_ptr: i32, buf_size_ptr: i32| -> i32 {
            let (Ok(c_off), Ok(b_off)) =
                (usize::try_from(count_ptr), usize::try_from(buf_size_ptr))
            else {
                return WASI_EINVAL;
            };
            let Some(mem) = caller
                .get_export("memory")
                .and_then(wasmi::Extern::into_memory)
            else {
                return WASI_EFAULT;
            };
            let mem_data = mem.data_mut(&mut caller);
            if !write_u32_le(mem_data, c_off, 0) || !write_u32_le(mem_data, b_off, 0) {
                return WASI_EFAULT;
            }
            WASI_ESUCCESS
        },
    )?;

    linker.func_wrap(
        "wasi_snapshot_preview1",
        "args_get",
        |_caller: Caller<'_, WasiPipeState>, _argv: i32, _argv_buf: i32| -> i32 { WASI_ESUCCESS },
    )?;

    linker.func_wrap(
        "wasi_snapshot_preview1",
        "fd_close",
        |_caller: Caller<'_, WasiPipeState>, _fd: i32| -> i32 { WASI_ESUCCESS },
    )?;

    linker.func_wrap(
        "wasi_snapshot_preview1",
        "fd_prestat_get",
        |_caller: Caller<'_, WasiPipeState>, _fd: i32, _buf: i32| -> i32 { WASI_EBADF },
    )?;

    linker.func_wrap(
        "wasi_snapshot_preview1",
        "fd_fdstat_get",
        |_caller: Caller<'_, WasiPipeState>, fd: i32, _buf: i32| -> i32 {
            if (0..=2).contains(&fd) {
                WASI_ESUCCESS
            } else {
                WASI_EBADF
            }
        },
    )?;

    linker.func_wrap(
        "wasi_snapshot_preview1",
        "clock_time_get",
        |mut caller: Caller<'_, WasiPipeState>, _id: i32, _precision: i64, out_ptr: i32| -> i32 {
            let Ok(out_off) = usize::try_from(out_ptr) else {
                return WASI_EINVAL;
            };
            let Some(mem) = caller
                .get_export("memory")
                .and_then(wasmi::Extern::into_memory)
            else {
                return WASI_EFAULT;
            };
            let mem_data = mem.data_mut(&mut caller);
            let Some(end) = out_off.checked_add(8) else {
                return WASI_EFAULT;
            };
            let Some(dst) = mem_data.get_mut(out_off..end) else {
                return WASI_EFAULT;
            };
            dst.copy_from_slice(&0u64.to_le_bytes());
            WASI_ESUCCESS
        },
    )?;

    linker.func_wrap(
        "wasi_snapshot_preview1",
        "random_get",
        |mut caller: Caller<'_, WasiPipeState>, buf_ptr: i32, buf_len: i32| -> i32 {
            let (Ok(start), Ok(len)) = (usize::try_from(buf_ptr), usize::try_from(buf_len)) else {
                return WASI_EINVAL;
            };
            if len > 4_096 {
                return WASI_EINVAL;
            }
            let Some(mem) = caller
                .get_export("memory")
                .and_then(wasmi::Extern::into_memory)
            else {
                return WASI_EFAULT;
            };
            let mem_data = mem.data_mut(&mut caller);
            let Some(end) = start.checked_add(len) else {
                return WASI_EFAULT;
            };
            let Some(dst) = mem_data.get_mut(start..end) else {
                return WASI_EFAULT;
            };
            // Deterministic xorshift64* PRNG so guest stdlib HashMap and polyglot
            // runtimes initialize cleanly without leaking host entropy.
            let mut x: u64 = 0x5645_4441_706c_7567u64 ^ (len as u64);
            for byte in dst.iter_mut() {
                x ^= x >> 12;
                x ^= x << 25;
                x ^= x >> 27;
                let mixed = x.wrapping_mul(0x2545_f491_4f6c_dd1du64);
                *byte = u8::try_from(mixed & 0xff).unwrap_or(0);
            }
            WASI_ESUCCESS
        },
    )?;

    linker.func_wrap(
        "wasi_snapshot_preview1",
        "fd_prestat_dir_name",
        |_caller: Caller<'_, WasiPipeState>, _fd: i32, _path: i32, _path_len: i32| -> i32 {
            WASI_EBADF
        },
    )?;

    linker.func_wrap(
        "wasi_snapshot_preview1",
        "fd_seek",
        |_caller: Caller<'_, WasiPipeState>,
         _fd: i32,
         _offset: i64,
         _whence: i32,
         _newoffset: i32|
         -> i32 { WASI_EBADF },
    )?;

    linker.func_wrap(
        "wasi_snapshot_preview1",
        "sched_yield",
        |_caller: Caller<'_, WasiPipeState>| -> i32 { WASI_ESUCCESS },
    )?;

    linker.func_wrap(
        "wasi_snapshot_preview1",
        "poll_oneoff",
        |_caller: Caller<'_, WasiPipeState>,
         _in_ptr: i32,
         _out_ptr: i32,
         _nsubscriptions: i32,
         _nevents: i32|
         -> i32 { WASI_ENOTSUP },
    )?;

    Ok(())
}

/// Executes a WASI `stdin` -> `stdout` JSON plugin inside an ephemeral sandbox.
///
/// Returns the parsed plugin output alongside exact peak memory, CPU fuel, and
/// wall-clock timing metrics.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "cohesive ephemeral sandbox setup, invocation, trap classification, and metric capture"
)]
pub fn invoke_wasm_plugin(
    wasm_bytes: &[u8],
    hook: &str,
    input: &serde_json::Value,
    limits: WasmLimits,
) -> WasmExecutionReport {
    let started = Instant::now();
    let default_cap_bytes = usize::from(DEFAULT_WASM_MAX_MEM_MB) * 1024 * 1024;
    let fail_with_stderr =
        |status: WasmStatus, peak: usize, fuel: u64, msg: String, stderr: Option<String>| {
            WasmExecutionReport {
                status,
                output: None,
                peak_memory_bytes: peak,
                limit_memory_bytes: limits.max_memory_bytes,
                fuel_consumed: fuel,
                duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                fits_default_cap: peak <= default_cap_bytes,
                error: Some(msg),
                stderr,
            }
        };
    let fail = |status: WasmStatus, peak: usize, fuel: u64, msg: String| {
        fail_with_stderr(status, peak, fuel, msg, None)
    };

    if wasm_bytes.is_empty() || wasm_bytes.len() > MAX_WASM_BINARY_BYTES {
        return fail(
            WasmStatus::ValidationError,
            0,
            0,
            "WASM binary exceeds maximum size limit.".to_owned(),
        );
    }

    let Ok(stdin_bytes) = serde_json::to_vec(&HookEnvelope { hook, input }) else {
        return fail(
            WasmStatus::ValidationError,
            0,
            0,
            "Failed to serialize hook input JSON.".to_owned(),
        );
    };

    let mut cfg = Config::default();
    cfg.consume_fuel(true);
    cfg.wasm_multi_memory(false);
    let engine = Engine::new(&cfg);
    let module = match Module::new(&engine, wasm_bytes) {
        Ok(m) => m,
        Err(e) => {
            return fail(
                WasmStatus::ValidationError,
                0,
                0,
                format!("Invalid WASM module: {e}"),
            );
        }
    };

    let mut store = Store::new(
        &engine,
        WasiPipeState::new(stdin_bytes, limits.max_memory_bytes),
    );
    store.limiter(|state| state);
    if let Err(e) = store.set_fuel(limits.fuel_budget) {
        return fail(
            WasmStatus::ValidationError,
            0,
            0,
            format!("Failed to set fuel budget: {e}"),
        );
    }

    let mut linker = <Linker<WasiPipeState>>::new(&engine);
    if let Err(e) = register_wasi_stdio(&mut linker) {
        return fail(
            WasmStatus::ValidationError,
            0,
            0,
            format!("Failed to register WASI stdio imports: {e}"),
        );
    }

    let instance = match linker
        .instantiate(&mut store, &module)
        .and_then(|pre| pre.start(&mut store))
    {
        Ok(inst) => inst,
        Err(e) => {
            let peak = store.data().peak_memory_bytes;
            let oom = store.data().oom_hit;
            let fuel = limits
                .fuel_budget
                .saturating_sub(store.get_fuel().unwrap_or(0));
            return fail(
                if oom {
                    WasmStatus::OomTrapped
                } else {
                    WasmStatus::ValidationError
                },
                peak,
                fuel,
                format!("WASM instantiation failed: {e}"),
            );
        }
    };

    // Record initial linear memory size even if the plugin never calls memory.grow.
    if let Some(mem) = instance
        .get_export(&store, "memory")
        .and_then(wasmi::Extern::into_memory)
    {
        let initial_bytes = mem.data(&store).len();
        let state = store.data_mut();
        state.peak_memory_bytes = state.peak_memory_bytes.max(initial_bytes);
    }

    let Ok(entry) = instance.get_typed_func::<(), ()>(&store, "_start") else {
        let peak = store.data().peak_memory_bytes;
        return fail(
            WasmStatus::ValidationError,
            peak,
            0,
            "WASM plugin must export a WASI `_start` function.".to_owned(),
        );
    };

    let call_res = entry.call(&mut store, ());
    let fuel_consumed = limits
        .fuel_budget
        .saturating_sub(store.get_fuel().unwrap_or(0));
    let peak = store.data().peak_memory_bytes;
    let oom_hit = store.data().oom_hit;

    let captured_stderr = {
        let raw = &store.data().stderr;
        if raw.is_empty() {
            None
        } else {
            Some(String::from_utf8_lossy(raw).into_owned())
        }
    };

    if let Err(err) = call_res {
        if let Some(exit) = err.downcast_ref::<CleanProcExit>() {
            if exit.0 != 0 {
                return fail_with_stderr(
                    WasmStatus::NonZeroExit,
                    peak,
                    fuel_consumed,
                    format!("Plugin exited with code {}.", exit.0),
                    captured_stderr,
                );
            }
        } else if matches!(err.as_trap_code(), Some(wasmi::core::TrapCode::OutOfFuel)) {
            return fail_with_stderr(
                WasmStatus::FuelExhausted,
                peak,
                fuel_consumed,
                format!(
                    "Plugin exceeded CPU fuel budget ({} instructions).",
                    limits.fuel_budget
                ),
                captured_stderr,
            );
        } else if oom_hit {
            return fail_with_stderr(
                WasmStatus::OomTrapped,
                peak,
                fuel_consumed,
                format!(
                    "Plugin exceeded memory limit ({} bytes).",
                    limits.max_memory_bytes
                ),
                captured_stderr,
            );
        } else {
            return fail_with_stderr(
                WasmStatus::NonZeroExit,
                peak,
                fuel_consumed,
                format!("Plugin trapped during execution: {err}"),
                captured_stderr,
            );
        }
    }

    let stdout = &store.data().stdout;
    if stdout.is_empty() {
        return WasmExecutionReport {
            status: WasmStatus::Ok,
            output: Some(serde_json::Value::Null),
            peak_memory_bytes: peak,
            limit_memory_bytes: limits.max_memory_bytes,
            fuel_consumed,
            duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            fits_default_cap: peak <= default_cap_bytes,
            error: None,
            stderr: captured_stderr,
        };
    }

    match serde_json::from_slice::<serde_json::Value>(stdout) {
        Ok(val) => WasmExecutionReport {
            status: WasmStatus::Ok,
            output: Some(val),
            peak_memory_bytes: peak,
            limit_memory_bytes: limits.max_memory_bytes,
            fuel_consumed,
            duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            fits_default_cap: peak <= default_cap_bytes,
            error: None,
            stderr: captured_stderr,
        },
        Err(e) => fail_with_stderr(
            WasmStatus::InvalidOutput,
            peak,
            fuel_consumed,
            format!("Plugin stdout was not valid JSON: {e}"),
            captured_stderr,
        ),
    }
}
