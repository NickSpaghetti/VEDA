# Testing Guide

Every test in VEDA runs inside the same containerized `dev` toolchain (`make test`, `make ci`) with `#![forbid(unsafe_code)]`, zero `regex`, and pedantic Clippy enforced across all test targets (including no `.unwrap()` or `.expect()`).

## Test pyramid

| Layer | Location | What it verifies |
| --- | --- | --- |
| Core parsers, math & guardrails | `crates/veda-core/tests/` | `.TC` (`LSX8`/`LSX9`) and `.CSV` parsing, in-place PII sanitization, CSV/JSON/MDF4 export round-trips, ISO 3779 VIN decoding, SAE J2012/UDS DTC parsing & multi-code correlation, deterministic analysis, LTTB downsampling, `dhat` heap budget, and evidence-backed report guardrails |
| CLI & MCP server | `crates/veda-cli/tests/` | Subcommand exit codes and structured JSON errors (`analyze`, `convert`, `sanitize`, `validate`, `pull`), plus pinned MCP stdio and Streamable HTTP tool contracts |
| Terminal UI | `crates/veda-tui/tests/` | In-process OpenTUI workflows, bash-style launcher autocomplete, Neovim navigation, responsive layout tiers, and validated report evidence jumps |
| Web app | `crates/veda-web/tests/` | Laravel Rust HTTP, HTMX fragment, WebSocket broadcast, Binary Inspector, `/api/v1` OpenAPI conformance, PlanetScale NanoID routing, and SQLite concurrency safety |
| Browser E2E | `e2e/tests/workbench.spec.ts` | Live Chromium flows against the production container (upload, Workbench waveforms, DTC filtering, report publishing) |

## Property-based & concurrency testing (`anomalyco/tear`)

VEDA uses SHA-pinned `tear-pbt` (strictly in `[dev-dependencies]`, never linked into production binaries) to hunt parser, math, and invariant bugs with automatic choice-tape shrinking and deterministic replay tokens (`tpbt2_...`).

- **Where they live**: `crates/veda-core/tests/tear_properties.rs` and `crates/veda-web/tests/tear_properties.rs`.
- **CI runs**: Executed automatically on every PR inside `make test` (`runs = 100`, completing in under 0.1s).
- **Deep local hunts**: Override the run count inside the dev container:
  ```bash
  docker run --rm --user $(id -u):$(id -g) \
    -v "$(pwd)":/workspace \
    -v veda-cargo-registry:/opt/cargo/registry \
    -v veda-cargo-git:/opt/cargo/git \
    -e HOME=/tmp -e PBT_RUNS=2000 \
    ghcr.io/nickspaghetti/veda:local-dev \
    bash -c 'mise exec -- cargo test --test tear_properties'
  ```
- **Replaying failures**: When a property fails, `tear-pbt` shrinks the input to the minimal failing case, prints a `tpbt2_...` replay token, and saves it under git-ignored `.tear-failures/`.
- **Concurrency probes**: Check-then-act SQL and blob storage paths (such as `upsert_blob_record`, VIN auto-matching, and `app_settings` writes) must be tested under concurrent `tokio::join!` calls to catch `UNIQUE` constraint races and duplicate rows.

## Contract & schema drift checks

Checked-in JSON Schemas and OpenAPI specs under `schemas/` are generated directly from Rust types:

- `make contracts-check` verifies zero drift (enforced in `make ci`).
- `make contracts-generate` regenerates `schemas/openapi.json` and the core JSON Schemas whenever contract types change.

## End-to-end, performance & accessibility gates

- **`make e2e`**: Runs Playwright against the built `prod` container.
- **`make perf-gate`**: Boots the `prod` container under strict resource caps (`64m` RAM, `0.5` CPU) and verifies cold-start health, upload throughput, and response latency (`scripts/perf-gate.sh`).
- **`make lighthouse`**: Runs Lighthouse CI against the live app for Performance, Accessibility, Best Practices, and SEO.

## Fixture & PII hygiene

- Never commit real vehicle recordings, personal VINs, real dongle serial numbers, or personal timestamps.
- Every `.TC` file under `fixtures/` must pass `veda sanitize --check` (enforced in CI).
- Synthetic diagnostic recordings should be generated via `veda_core::inspect::build_tc_draft` or `veda_core::dtc::synthesize_fault_draft`.

## Test suite hygiene & auditing

Periodically audit unit and integration tests and remove tests that are unnecessary, redundant, or outdated:

- **Remove redundant example tests** once a `tear-pbt` property strictly subsumes them. Keep example-based tests for pinned golden regressions, real-world bug reproductions, and explicit public contract shapes.
- **Avoid coupling to implementation internals**: prefer asserting observable behavior, API contracts, and domain invariants over private helper details or brittle markup strings.
- **Delete obsolete tests during refactors**: when a behavior or schema intentionally changes, remove tests that no longer guard a real invariant instead of patching them into no-ops.
- **Protect suite speed**: if a test is slow without catching a failure mode that faster tests miss, tighten it or remove it.
