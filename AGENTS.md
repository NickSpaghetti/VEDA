# AGENTS.md

Instructions for agents working on **VEDA** (Vehicle Evidence and Diagnostic Analyzer). Read the documents under [docs](docs/) before you change architecture, schemas, or coding conventions.

## Non-negotiable rules

1. **Never commit or push** unless the user explicitly asks you to.
2. **Run all development in Docker via `make`.** Never run `cargo`, `rustc`, or `mise` directly on the host. Tool versions are pinned in [mise.toml](mise.toml) and baked into [Dockerfile](Dockerfile).
3. **Never write `unsafe` code.** Every Rust crate enforces `#![forbid(unsafe_code)]`. There are no exceptions.
4. **Never use regex in VEDA code or direct dependencies.** Parse binary formats with byte slices (`from_le_bytes`), structured data with `serde`, and tokens with explicit byte and character scanning. `make no-regex` enforces this rule inside `make ci`.
5. **Follow Microsoft's Pragmatic Rust Guidelines.** Read [Coding style and Rust guidelines](docs/CodingStyle.md) for the exact rules enforced in this repo.
6. **Enforce deterministic guardrails.** Every agent-generated diagnostic report must pass `veda validate` against the raw telemetry before it is saved or shown. Anchor every claim to verified channels, frame ranges, and recomputed metrics.
7. **Keep zero warnings.** `make ci` (`no-regex`, `fmt-check`, `lint`, `test`, and `audit`) must pass cleanly with zero warnings.
8. **Keep docs current.** Update affected files in [docs](docs/) in the same change as any architectural, schema, or workflow change. Use Mermaid (` ```mermaid `) for all flow and sequence diagrams.
9. **Never put issue-tracker IDs or external ticket references in code, comments, or docs.** Keep all repository files self-contained and tracker-agnostic.

## Documentation map

| Document | Covers |
|---|---|
| [Engineering and diagnostic principles](docs/Principles.md) | Core values: evidence only, no speculation, dual-audience clarity, and deterministic guardrails. |
| [Design principles](docs/DesignPrinciples.md) | Visual and interaction philosophy: floating matte islands, zero borders or gradients, neutral-at-rest color discipline, and beginner-first clarity. |
| [Workspace architecture and data flow](docs/Architecture.md) | Flat Cargo workspace (`veda-core`, `veda-cli`, `veda-tui`, `veda-web`, and `veda-obd`), data flow, and boundaries. |
| [Database schema and blob storage](docs/Database.md) | SQLite and PostgreSQL schema for `veda-web` (Laravel Rust), telemetry storage, and migrations. |
| [Coding style and Rust guidelines](docs/CodingStyle.md) | `#![forbid(unsafe_code)]`, no regex, Microsoft Pragmatic Rust Guidelines (`M-*`), strong types, error handling, and workspace lints. |
| [UI and UX design contract](DESIGN.md) | Open design standards (WCAG 2.2 AA, Okabe-Ito palette, semantic HTML5, `@media print`), OpenDesign Docker prototyping, web report layout, and OpenTUI Neovim keybindings. |
| [Performance and resource budgets](docs/Performance.md) | Low-RAM and low-CPU design rules (columnar storage, LTTB, `uPlot`), resource budgets, `dhat-rs` and container CI gates, and RustRover profiling. |
| [CI and CD pipeline](docs/CiCd.md) | Layered Docker and `mise` pipeline, GitHub Actions jobs, `cargo-audit`, Trivy scanning, and release checks. |
| [Known gotchas and domain pitfalls](docs/Gotchas.md) | Pitfalls in `.TC` (`LSX8` and `LSX9`), MDF4, ADB and Android scoped storage, OBD-II and pre-OBD-II, Laravel Rust, and OpenTUI. |

## Workflow

Follow these steps during development:

- Run `make build-dev` if [Dockerfile](Dockerfile) or [mise.toml](mise.toml) changes.
- Run `make compile`, `make test`, `make lint`, and `make ci` for all verification.
- Never commit unsanitized `.TC` logs or real dongle serials or VINs into `fixtures/`. Always run `veda sanitize` and verify scrubbed headers before you add any real-vehicle fixture.
- Prove changes work by running the real binary and tests inside Docker and reading the actual output.
