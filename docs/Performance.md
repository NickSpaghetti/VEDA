# Performance and resource budgets

VEDA targets laptops, desktops, budget phones, Raspberry Pis, single-board computers, and low-RAM servers. Low memory and CPU usage are enforced by architecture first and verified by automated CI gates.

## 1. Architectural rules for low footprint

- **Columnar storage (`Struct-of-Arrays`) in `veda-core`**: Store each telemetry channel as a flat contiguous `Vec<f32>` or `Vec<Option<f32>>` (or interned categorical IDs) instead of `Vec<HashMap<String, String>>`. A 50,000-frame drive with 40 PIDs stays under 10 MB instead of 200 MB.
- **Server-side LTTB downsampling**: Downsample large time-series to viewport density (about 1,500 points) with Largest-Triangle-Three-Buckets before sending series to a browser or phone.
- **Streaming exports**: Stream CSV, JSON, and MDF4 output instead of buffering duplicate copies of the full dataset in RAM.
- **Featherweight frontend charting**: Use `uPlot` (about 45 KB Canvas) for synced multi-channel charts so budget phones render at 60 FPS with minimal JavaScript.
- **Lean release builds**: Configure `[profile.release]` in [Cargo.toml](../Cargo.toml) with `lto = "thin"`, `codegen-units = 1`, and `strip = "symbols"`.
- **Zero idle polling**: Avoid busy-wait loops in `veda-web`, `veda-tui`, and `veda-cli`. Idle CPU must stay near 0%.

## 2. Target resource budgets

| Gate | Target budget | Measurement method |
|---|---|---|
| Core heap and allocations (`veda-core`) | Bounded peak heap and allocation count on a 50,000-frame, 40-PID fixture | `dhat-rs` assertions inside `cargo test` |
| Prod container peak RAM (`veda-web`) | `VmHWM` and cgroup `memory.peak` at or below 48 MB under worst-case load | `prod` container capped at `--memory=64m --cpus=0.5` |
| Prod container idle CPU | Near 0% when idle | cgroup `cpu.stat` sampled over an idle window |
| HTTP p95 latency (`veda-web`) | Under 50 ms p95 on report and chart slice endpoints under `--cpus=0.5` | `oha` load check against the `prod` container |
| Web report mobile performance | Lighthouse Performance at least 95, CLS of 0, minimal JS bundle | Lighthouse CI with mobile preset and CPU throttling |
| Web UI regression and leaks | Zero console errors, clean pan, zoom, and toggle on mobile and desktop | Playwright E2E suite |
| Prod container image size | Within stage budget (130 MB on `bookworm-slim`, revisit distroless when `veda-web` lands) | CI image-size check |

## 3. Local profiling workflow

- **Interactive CPU hotspots**: Use RustRover's built-in CPU Profiler (Linux `perf` flame graph and call tree with jump to source) or `cargo flamegraph --release`.
- **Interactive memory and leak checks**: Use RustRover's Valgrind Memcheck integration or `dhat-rs` heap profiles.
- **Microbenchmarks**: Use `divan` or `criterion` for hot paths (`parse_tc`, `analyze`, `validate`, `downsample_lttb`, and `export_mf4`). Add `iai-callgrind` when deterministic instruction-count tracking in CI is needed.

## 4. Measured live OBD-II transport poll-rate budgets

Live presets cap total channels (Mode `01` + OEM Mode `22` Data Pack enrichment) per transport so sample rates stay high instead of stalling behind slow Bluetooth or ASCII round-trips. Measure any adapter directly with:

```bash
veda obd bench-rate --adapter <kingpro|elm327|replay> --target <target> --bus hs-can --frames 5
```

### KingPro / EasyDiag 4 VCI (raw CAN over Bluetooth SPP, HS-CAN 500 kbps)

Measured on live vehicle hardware (200 / 200 PIDs succeeded):

| Channels | PIDs OK | Avg frame time | Frames / sec (Hz) | PIDs / sec |
|---:|---:|---:|---:|---:|
| 4 | 20 / 20 | 265 ms | 3.78 Hz | 15.1 PIDs/s |
| 8 | 40 / 40 | 644 ms | 1.55 Hz | 12.4 PIDs/s |
| 12 | 60 / 60 | 1,044 ms | 0.96 Hz | 11.5 PIDs/s |
| 16 | 80 / 80 | 2,145 ms | 0.47 Hz | 7.5 PIDs/s |

Configured budget in `veda-obd` (`TransportProfile`):

| Transport profile | Max channels | Recommended Hz | MS-CAN support | Status |
|---|---:|---:|---|---|
| `KingProRawCan` | 10 | 1.5 Hz | Yes | Measured (HS-CAN) |
| `Elm327Ascii` | 8 | 2.0 Hz | No (falls back to HS-CAN Mode 01) | Baseline estimate |
| `StnAscii` | 12 | 3.0 Hz | Yes (`STP33` / `STP53`) | Baseline estimate |
| `WicanRawCan` | 16 | 5.0 Hz | Yes | Pending live hardware run |
