<img src="assets/logo/veda-logo.svg" alt="VEDA Logo" width="96" height="96">

# VEDA

An open source Vehicle Evidence and Diagnostic Analyzer written in Rust.

VEDA captures live OBD-II and UDS telemetry, extracts proprietary scanner recordings into open standards, and turns raw vehicle logs into evidence-backed diagnostic reports. Humans, coding agents, and mechanics read the same underlying data. Every report renders in plain English for car owners and in technical language for shop technicians, without speculation or blame.

## Why this exists

Diagnostic dongles such as ThinkCar, ThinkDiag, and Kingbolen eDiag lock live OBD-II recordings inside proprietary `.TC` `LSX8` and `LSX9` binary files on your phone. Those files are hard to inspect on a tiny screen and impossible to hand directly to a shop or an AI agent.

VEDA fixes that workflow. It streams live OBD-II and UDS data directly from adapters, pulls `.TC` files from Android over ADB, scrubs hardware serials and VINs, exports to CSV, JSON, and ASAM MDF4 `.mf4`, and runs deterministic math on the raw samples. AI agents query VEDA instead of doing mental arithmetic on raw rows. Every agent-authored finding passes `veda validate`, which checks the schema, confirms every cited channel and frame exists, and recomputes every reported number from the log before anyone sees it.

## Stack

VEDA is a single pure-Rust workspace with `#![forbid(unsafe_code)]` and no regex.

- **Core** `crates/veda-core`: `.TC` `LSX8`/`LSX9` and CSV parsing, in-place sanitization, CSV/JSON/MDF4 export, deterministic analysis for KOEO parity, closed-loop fuel trim bins, boost and FRP peaks, EVAP correlation, and First-Look health checks, plus OBDb signal-pack import and report validation.
- **Live OBD-II and UDS** `crates/veda-obd`: Sans-I/O ISO-TP, 58 standard SAE J1979 Mode `01` PIDs from `0x00` to `0x63`, Mode `03`/`07`/`0A` and UDS `0x19` DTC scanning, UDS `0x22` OEM DID polling, 7 guided capture presets with 5-second KOEO parity start, `KingPro` raw-CAN and `ELM327`/`STN` Wi-Fi TCP, Bluetooth, and Serial transports, `ReplaySource`, and a redacted TX/RX frame tap via `TapObdTransport`. Planned: SocketCAN, MeatPi WiCAN and WiCAN PRO, and pre-OBD-II TunerStudio, blink-code, and analog capture.
- **CLI and MCP** `crates/veda-cli`: Single `veda` binary for `pull`, `convert`, `sanitize`, `analyze`, `validate`, `live --guided`, `obd bench-rate`, `plugin` commands `import-obdb`, `init`, and `verify`, and both stdio and Streamable HTTP MCP servers.
- **Terminal UI** `crates/veda-tui`: Pure-Rust OpenTUI workbench with Neovim navigation, side-by-side recording comparison, wiring locator, WASM plugin ex-commands, and `veda-tui --live --guided --data-pack`.
- **Web app** `crates/veda-web`: Laravel Rust application within a `64m` RAM and `0.5 CPU` budget with SQLite or PostgreSQL, Session Workbench with synced `uPlot` charts, plain-English and technician register toggle, read-only shareable shop links, 3D Engine Locator, `/live` telemetry with 240Hz ECG sparkline strips, smart channel filtering and pinning, timeline event track, Poll vs. Plot rail, redacted Raw CAN/OBD Frame Inspector, auto-DTC preset prompt, and VIN-matched Save modal, plus a 3-tier BYOP plugin system.
- **Plugin SDK** `crates/veda-plugin-sdk`: Rust SDK and wire contract for sandboxed `wasmi` Tier-2 UI and enrichment plugins alongside Tier-1 TOML Data Packs.

## Quick start

Run the web app with Docker Compose:

```bash
docker compose up -d                      # web app on http://127.0.0.1:8000
docker compose --profile hardware up -d   # enable host Bluetooth/ADB for live capture
```

Common CLI commands:

```bash
veda analyze recording.tc --json
veda convert recording.tc --to mf4 -o recording.mf4
veda live --adapter elm327 --target 192.168.0.10:35000 --guided
veda obd bench-rate --adapter kingpro --target AA:BB:CC:DD:EE:FF
veda plugin import-obdb signals.json -o my-pack.toml
veda-tui recording.tc
```

## Development

All builds, tests, lints, and security checks run inside Docker using pinned toolchains from [mise.toml](mise.toml). The only host requirements are Docker and `make`.

```bash
make help           # list all targets
make install-hooks  # enable tracked .githooks including gitleaks, fmt, lint, and ci
make build-dev      # build the dev container stage
make shell          # open a shell in the dev container
make ci             # run no-regex, fmt-check, clippy, test, and cargo-audit
make scan           # run Trivy vulnerability and secret scan
make clean          # remove Rust build artifacts inside the dev container
```

The [Dockerfile](Dockerfile) has four stages: `base`, `dev`, `build`, and `prod`. Build or shell into any layer independently:

| Layer | Build | Shell |
|---|---|---|
| `base` | `make build-base` | `make shell-base` |
| `dev` | `make build-dev` | `make shell-dev` |
| `build` | `make build-stage` | `make shell-build` |
| `prod` | `make build` | `make shell-prod` |

## Documentation

Read these guides for project rules, architecture, and design contracts:

- [Engineering and diagnostic principles](docs/Principles.md)
- [Workspace architecture and data flow](docs/Architecture.md)
- [Database schema and blob storage](docs/Database.md)
- [Coding style and Rust guidelines](docs/CodingStyle.md)
- [UI and UX design contract](DESIGN.md)
- [Visual design principles](docs/DesignPrinciples.md)
- [Performance and resource budgets](docs/Performance.md)
- [Testing guide](docs/Testing.md)
- [CI and CD pipeline](docs/CiCd.md)
- [Known gotchas and domain pitfalls](docs/Gotchas.md)

## License

MIT. See [LICENSE](LICENSE).
