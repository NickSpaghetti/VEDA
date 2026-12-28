# Workspace architecture and data flow

VEDA is a single pure-Rust Cargo workspace following Microsoft's `M-CRATES-FLAT-FOLDER` guideline. Both the OpenTUI terminal interface (`opentui` Rust crate) and the Laravel Rust web application live as sibling crates under `crates/`.

## Current repository layout

Run `git ls-files` or `find . -maxdepth 3 -not -path './.git*'` to verify the current tree.

```text
veda/
├── Cargo.toml             # Single Rust workspace root (edition 2024)
├── mise.toml              # Pinned toolchains (minimal Rust, gitleaks, cargo-audit)
├── Dockerfile             # Layered multi-stage container (base, dev, build, prod)
├── Makefile               # Build, test, lint, audit, and layer shell targets
├── .githooks/             # Tracked pre-commit and pre-push hooks
├── crates/
│   ├── veda-plugin-sdk/   # Zero-unsafe fluent UI builder SDK for Tier-2 WASM plugins
│   ├── veda-core/         # Pure Rust domain library
│   ├── veda-obd/          # Sans-I/O live OBD-II, ISO-TP, and raw-CAN VCI transports
│   ├── veda-cli/          # Single-binary CLI and stdio/HTTP MCP server
│   ├── veda-tui/          # OpenTUI terminal interface built in pure Rust
│   └── veda-web/          # Laravel Rust web application (SQLite / PostgreSQL)
├── examples/              # Reference Tier-1 Data Packs and Tier-2 WASM plugins
├── schemas/               # Compiler-derived JSON Schema 2020-12 and OpenAPI 3.1 contracts
├── fixtures/              # Sanitized sample logs and golden test cases
└── docs/                  # Architecture, database, style, performance, CI, gotchas
```

## Crate responsibilities

### `crates/veda-core`

Pure domain library with `#![forbid(unsafe_code)]`, no regex, and zero web, database, or hardware dependencies.

- **Domain model (`Session`)**:
  - `metadata`: optional vehicle details, source tool and format, capture start time, protocol, and sanitized flag.
  - `channels`: named columnar time-series vectors with canonical units and typed samples (numeric or categorical states such as `CL` and `OL-Drive`).
  - `faults`: unified fault records supporting standard OBD-II DTCs and OBD-I blink codes.
  - `point_measurements`: discrete non-time-series readings such as KOEO checks or manual vacuum, compression, timing, and voltage checks.
- **Ingest adapters**:
  - ThinkCar and Launch `.TC` (`LSX8` and `LSX9` binary containers).
  - Generic OBD-II CSV.
  - Planned in v2: TunerStudio `.msl` and `.mlg`, WiCAN AutoPID and microSD logs, and ESP32 or RP2040 blink-code and analog captures.
- **Sanitizer**: In-place `.TC` binary scrubbing that replaces fixed-width dongle serials and VINs without shifting offsets, plus `Session`-level redaction.
- **Exporters**:
  - Datazap and MegaLogViewer compatible **CSV**.
  - Structured **JSON**.
  - **ASAM MDF4** (`.mf4`) isolated behind one internal adapter module wrapping `mdf4-rs`.
- **Deterministic analysis engine**:
  - KOEO sensor parity checks (`MAP` against `Baro`, `IAT` against `Ambient`).
  - Combined fuel trim (`STFT + LTFT`) binned by `MAP`, `RPM`, and airflow proxy (`RPM * MAP`).
  - Boost and fuel rail pressure checks.
  - EVAP purge correlation against vapor pressure and fuel trim.
- **Agent report guardrails (`validate`)**:
  - Validates agent-produced `DiagnosticReport` JSON against `schemas/report.schema.json`.
  - Confirms every cited channel and frame range exists in the `Session`.
  - Recomputes every cited aggregate directly from the `Session` and rejects mismatches beyond tolerance.
  - Returns structured validation errors so an agent can fix its report in a closed loop.

### `crates/veda-cli`

Single binary exposing `veda-core` to humans, scripts, and AI agents:

- `veda pull`: Incrementally pulls `.TC` files from a USB-connected Android device over ADB.
- `veda sanitize <in.tc> -o <out.tc>`: Scrubs sensitive identifiers.
- `veda convert <in> --to csv|json|mf4`: Exports to open standards.
- `veda analyze <in>`: Prints deterministic analysis summaries as structured JSON.
- `veda validate <log> <report.json>`: Runs deterministic guardrails on a diagnostic report.
- `veda mcp`: Runs an MCP server (stdio and Streamable HTTP) exposing `analyze`, `query`, and `validate`. In stdio mode, stdout carries only MCP JSON-RPC messages and logs go to stderr.

### `crates/veda-tui` (planned, v1)

Terminal UI built in pure Rust using the `opentui` crate with no JavaScript runtime:

- Imports `veda-core` directly in-process with zero subprocess overhead.
- Provides a compact, keyboard-first terminal explorer for browsing logs, viewing binned diagnostic tables and sparklines, and toggling between plain English and shop technician views.

### `crates/veda-web` (planned, v1)

Full-stack Laravel Rust web application importing `veda-core` directly:

- Stores vehicles, log libraries, and validated diagnostic reports in SQLite (default local and homelab setup) or PostgreSQL.
- Renders synced multi-channel `uPlot` canvas charts with shaded evidence callout bands and diagnostic scatter or bin views.
- Provides a **Plain English** and **Shop Tech** toggle on every report.
- Generates read-only shareable shop links (`/reports/{token}`) requiring zero login or software install for a technician.
- Pushes real-time updates over WebSockets when an agent validates and publishes a report.

### `crates/veda-obd`

Sans-I/O live OBD-II, ISO 15765-2 (ISO-TP), and raw-CAN VCI transport library (`#![forbid(unsafe_code)]`, zero regex):

- **Transport traits (`transport.rs`)**: `ByteStream`, `CanTransport`, and `ObdTransport` with deterministic `MockByteStream` and `MockCanTransport` implementations for CI testing.
- **Software ISO-TP (`isotp.rs`)**: Pure-Rust ISO 15765-2 Single Frame, First Frame, Flow Control (`30 00 00`), and Consecutive Frame (`0x21..0x2F`) reassembly shared across raw-CAN backends.
- **OBD-II and UDS probe layer (`obd.rs`)**: SAE J1979 Mode `01` decoders, Mode `09` PID `02` multi-frame VIN (always redacted by default via `RedactedVin`), and ISO 14229-1 UDS Mode `22` (`ReadDataByIdentifier`).
- **KingBolen KingPro / Launch EasyDiag 4 VCI (`kingpro/`)**:
  - `frame.rs`: `55 AA | DIR | LEN | PAYLOAD | CS` codec with XOR checksum validation, garbage resync, and NACK detection.
  - `diagnoselog.rs`: Streaming, early-stop, zero-regex `DiagnoseLog` extractor matching by service prefix (`21 18 02` and `21 17 00`) with outer checksum validation and generous payload size bounds.
  - `session.rs`: Sans-I/O cold-start state machine (identity `21 03`, firmware `21 05` compatibility check, Layer 1 unlock, post-unlock rolling `SEQ` starting at `0x10`, pin-mux `27 01 60 01`, raw CAN `27 01 63 01/05/04/03/02`).
  - `rfcomm.rs`: Cross-platform byte streams — native Linux BlueZ `AF_BLUETOOTH` RFCOMM channel 1 via `bluer` (default on Linux, zero `dbus`, zero `sudo rfcomm bind`, with `EBUSY` retry and `BT_CONNECTED` gate) plus safe `DeviceByteStream` for `/dev/rfcommN`, macOS `/dev/cu.*`, and Windows `\\.\COMx`.
- **Extensible for future backends**: Downstream ELM327/STN (including pre-2008 K-Line, ISO-9141, KWP2000, and J1850) and SocketCAN transports plug into `ObdTransport` and `CanTransport` without refactoring callers.

### Live capture and Tier-2 wizard secret boundary

```mermaid
flowchart LR
    user["User DiagnoseLog upload or veda pull --diagnoselog"] --> scanner["veda-obd DiagnoseLogScanner (streaming, early-stop)"]
    scanner -->|"21 18 02 + 21 17 00"| aead["veda-web ChaCha20-Poly1305 (plugin_config_values is_secret=1)"]
    scanner -->|"Safe metadata only (byte lengths, pack name)"| status["host_status JSON"]
    aead -->|"Server-side decrypt in spawn_blocking"| obd["veda-obd KingProSession -> IsoTpChannel -> Vehicle CAN"]
    obd -->|"Safe readings (RPM, V, masked VIN, fw badge)"| status
    status -->|"Read-only PanelRequest.state"| wasm["Tier-2 WASM kingpro-setup-wizard (no secrets ever enter WASM)"]
```

## Data flow

```mermaid
flowchart TD
    ingest["Inputs: .TC, CSV (v2: WiCAN, .msl, manual)"]
    core["veda-core: parse, Session, sanitize, export, analyze"]
    cli["veda-cli: JSON output and MCP server"]
    agent["AI agent"]
    report["report.json"]
    validate["veda validate: deterministic guardrails"]
    tui["crates/veda-tui: OpenTUI Rust"]
    web["crates/veda-web: Laravel Rust and uPlot"]
    share["Read-only shareable shop link"]

    ingest --> core
    core --> cli
    core --> tui
    core --> web
    cli --> agent
    agent --> report
    report --> validate
    validate -->|"rejected: structured errors"| agent
    validate -->|"passed"| tui
    validate -->|"passed"| web
    web --> share
```

## API design

VEDA separates human-facing browser routes from machine-facing data endpoints following Carson Gross's essay *Hypermedia APIs vs. Data APIs* (https://htmx.org/essays/hypermedia-apis-vs-data-apis/).

- **Hypermedia API (`crates/veda-web` browser UI)**: Driven by UI needs, returns HTML and HTMX fragments through Laravel Rust Jinja templates, uses redirect-after-POST, and stays unversioned because HTML is self-describing. Do not build a general-purpose JSON CRUD API to power the browser UI. The only narrow non-HTML endpoint for the web UI is the read-only LTTB numeric series feed consumed by `uPlot`.
- **Data API (agents, scripts, and hardware)**: Strictly versioned, stable, and enforced by open data contracts (`make contracts-check`). Covers the MCP server (`veda mcp` over stdio and Streamable HTTP), open-standard file exports (CSV, JSON, and MDF4), and versioned HTTP ingestion endpoints (`/api/v1/ingest/...` in v2).

## Observability and telemetry

Application telemetry (structured logs, traces, and metrics) follows `M-LOG-NOT-PRINT`. `veda-core` emits `tracing` events and spans only. Application binaries (`veda-web`, `veda-cli`, and `veda-tui`) wire `tracing` to OpenTelemetry (`opentelemetry-otlp`) when `OTEL_EXPORTER_OTLP_ENDPOINT` is set, and stay silent when it is unset.

- **Local UI and collector**: Run the standalone **Aspire Dashboard** container (`mcr.microsoft.com/dotnet/aspire-dashboard`, UI on `:18888`, OTLP gRPC on `:4317`) via `docker-compose.yml` (`make aspire-up` and `make aspire-down`).
- **Why standalone instead of an Aspire AppHost**: Keeps the VEDA dev container pure Rust without adding a .NET or TypeScript AppHost layer, while remaining compatible with any OTLP collector in production.
- **Agent diagnostics**: Coding agents can inspect live runtime telemetry directly against the standalone dashboard using `aspire otel logs`, `aspire otel traces`, and `aspire otel spans` with `--dashboard-url http://localhost:18888 --format Json`.
