<img src="assets/logo/veda-logo.svg" alt="VEDA Logo" width="96" height="96">

# VEDA

An open source Vehicle Evidence and Diagnostic Analyzer written in Rust.

VEDA extracts proprietary scanner recordings, converts them into open standards, and turns raw vehicle logs into evidence-backed diagnostic reports. Humans, coding agents, and mechanics read the same underlying data. Every report renders in plain English for car owners and in technical language for shop technicians, without speculation or blame.

## Why this exists

Diagnostic dongles such as ThinkCar, ThinkDiag, and Kingbolen eDiag lock live OBD-II recordings inside proprietary `.TC` (`LSX8` and `LSX9`) binary files on your phone. Those files are hard to inspect on a tiny screen and impossible to hand directly to a shop or an AI agent.

VEDA fixes that workflow. It pulls `.TC` files from Android over ADB, scrubs hardware serials and VINs, exports to CSV, JSON, and ASAM MDF4 (`.mf4`), and runs deterministic math on the raw samples. AI agents query VEDA instead of doing mental arithmetic on raw rows. Every agent-authored finding passes `veda validate`, which checks the schema, confirms every cited channel and frame exists, and recomputes every reported number from the log before anyone sees it.

## Stack

VEDA is a single pure-Rust workspace.

- **Core (`crates/veda-core`)**: Pure Rust (`#![forbid(unsafe_code)]`, no regex). Handles `.TC` and CSV parsing, sanitization, CSV, JSON, and MDF4 export, deterministic analysis, and report validation.
- **CLI and MCP (`crates/veda-cli`)**: Single binary for ADB pull, conversion, sanitization, deterministic analysis, report validation, and a stdio MCP server.
- **Terminal UI (`crates/veda-tui`, planned)**: Pure Rust terminal interface built with the `opentui` crate.
- **Web app (`crates/veda-web`, planned)**: Laravel Rust application with SQLite or PostgreSQL, synced `uPlot` charts, a plain English and shop technician toggle, and read-only shareable shop links.
- **Live capture (`crates/veda-obd`, v2)**: Direct ELM327, STN, SocketCAN, and MeatPi WiCAN and WiCAN PRO capture. Includes pre-OBD-II support for TunerStudio `.msl` and `.mlg` logs, blink-code and analog capture, and manual point measurements.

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

The [Dockerfile](Dockerfile) has four stages (`base`, `dev`, `build`, and `prod`). Build or shell into any layer independently:

| Layer | Build | Shell |
|---|---|---|
| `base` | `make build-base` | `make shell-base` |
| `dev` | `make build-dev` | `make shell-dev` |
| `build` | `make build-stage` | `make shell-build` |
| `prod` | `make build` | `make shell-prod` |

## Documentation

Read these guides for project rules, architecture, and planned milestones:

- [Engineering and diagnostic principles](docs/Principles.md)
- [Workspace architecture and data flow](docs/Architecture.md)
- [Database schema and blob storage](docs/Database.md)
- [Coding style and Rust guidelines](docs/CodingStyle.md)
- [UI and UX design contract](DESIGN.md)
- [Performance and resource budgets](docs/Performance.md)
- [CI and CD pipeline](docs/CiCd.md)
- [Known gotchas and domain pitfalls](docs/Gotchas.md)

## License

MIT. See [LICENSE](LICENSE).
