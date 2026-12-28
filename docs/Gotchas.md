# Known gotchas and domain pitfalls

Hard-won lessons from reverse-engineering real scanner logs and working with automotive hardware. Read this page before you modify parsers, ADB sync, or diagnostic rules.

## 1. ThinkCar and Launch `.TC` (`LSX8` and `LSX9`) format

- **One-based string table**: String indices in frame rows start at `1`. Index `0` means empty or unset, which happens often in the first 20 frames while PIDs initialize one by one. Never treat `0` as an error.
- **No per-frame timestamps**: `.TC` files store one recording start timestamp in the header, not individual timestamps per frame. Use `Time Since Engine Start` when present, or fall back to frame index and inferred sample interval when plotting.
- **Variable PID counts and block offsets**: Never hardcode block offsets (such as `0x318`) or assume 30 or 32 PIDs. Follow the block header's `next` pointer from the PID-definition block (`type = 5`) to the frame block (`type = 4`), then compute `n_pids = count5 / 4` and `n_frames = bsize4 / row_bytes`.
- **String-typed values**: Every sample is stored as a string in the string table (such as `"28.125"`, `"CL"`, `"OL-Drive"`, or `"--"`). Parsers must separate numeric channels from categorical status channels cleanly.
- **Dongle serial in header and filename**: Header offset `0x24` holds the 12-byte ASCII hardware serial in a null-padded slot, and the filename embeds it too. Always scrub both with `veda sanitize` before you share or commit fixtures.

## 2. Android and ADB extraction

- **`/sdcard` is a symlink**: `adb shell find /sdcard` does not traverse the directory unless you include a trailing slash (`/sdcard/`).
- **Stale ADB daemon on Linux**: Plugging in an Android phone in MTP and ADB mode can leave `adb devices` empty until you run `adb kill-server && adb start-server`. `veda pull` must detect and recover from this state.
- **Android 11 and later scoped storage**: Neither a native mobile app nor a PWA can silently read `/sdcard/Android/data/com.kingbolen.ediag/` on-device. Mobile users pick or share `.TC` files through Android's document picker or share sheet, while desktop users pull over ADB.

## 3. Automotive diagnostic pitfalls

- **Speed-density and MAF engines**: Many turbocharged engines are speed-density and have no MAF sensor. They rely on MAP, TMAP, IAT, Baro, and throttle-body airflow modeling. Never assume a `MAF` channel exists in a log.
- **Pre-O2 exhaust leaks**: A leak before the upstream wideband O2 sensor produces the same fuel-trim-to-load curve as an intake vacuum leak (high positive trim at idle, near 0% under boost). Diagnostic rules must surface both possibilities until a physical check separates them.
- **Missing STFT**: Some logs record `LTFT` without `STFT`. Guardrails must record missing `STFT` under `limitations` and never compute a combined fuel trim without stating whether `STFT` was present.
- **Decel fuel cut-off (`OL-Drive`)**: Upstream wideband Lambda pegging at `2.000` during coasting (`OL-Drive`) is normal decel fuel cut-off, not a lean fault. Filter fuel-trim and Lambda analysis to Closed Loop (`CL`) frames unless you are inspecting open-loop or wide-open-throttle behavior.

## 4. Hardware dongles and pre-OBD-II

- **Kingbolen KingPro / Launch EasyDiag 4 dongles (Layer 1 vs. Layer 2)**:
  - These adapters connect over Classic Bluetooth SPP **RFCOMM channel 1** (Just Works pairing, no SDP records) and gate raw CAN (`27 01 63`) behind a **Layer 1** static unlock (`21 18 02` auth token + `21 17 00` software load) plus pin-mux initialization (`27 01 60 01`).
  - **Layer 2** dynamic challenge-response (`27 01 60 28`) only gates Launch's obfuscated diagnostic wrappers (`27 01 62` / `27 01 64`) and is **not** required for direct raw CAN or software ISO-TP.
  - **Firmware auto-update caveat**: After extracting your adapter's own `DiagnoseLog` unlock frames and completing setup in VEDA, **unpair the dongle from your phone** and do not reconnect it to the eDiag app. eDiag automatically updates dongle firmware on connect, which can break compatibility with the verified `V1.33.001 / V33.02` baseline.
  - **CAN-only scope**: Direct `KingPro` raw-CAN mode covers CAN-based vehicles (HS-CAN 500 kbps on pins 6/14 and MS-CAN 125 kbps on pins 3/11). Pre-2008 non-CAN vehicles (K-Line, ISO-9141, KWP2000, J1850) require an ELM327/STN transport backend rather than raw CAN.
- **WiCAN PRO compared to WiCAN OBD**: Vehicles that use secondary CAN buses (such as MS-CAN alongside HS-CAN) require **WiCAN PRO**, which adds multi-bus CAN, STN commands, and microSD logging with an RTC.
- **Pre-OBD-II vehicles**: Stock OBD-I ECUs often expose no digital live-data stream on the diagnostic connector, only blink codes and analog sensor signals. `Session` must support fault-only and manual point-measurement sessions without requiring time-series PIDs.

## 5. Crate and toolchain pitfalls

- **`mdf4-rs` MSRV**: Newer git revisions of `mdf4-rs` raise MSRV aggressively. Pin a version in `Cargo.toml` and `Cargo.lock` compatible with [mise.toml](../mise.toml), keep it behind one adapter module in `veda-core`, and verify output files in CI.
- **Stdout pollution in MCP mode**: `veda mcp` reserves stdout exclusively for JSON-RPC. Redirect all `docker build` and `cargo` logs triggered by `make mcp` to stderr (`1>&2`).
