# CI and CD pipeline

All local development and CI runs execute inside the same single multi-stage Docker and `mise` environment defined by [Dockerfile](../Dockerfile) and [mise.toml](../mise.toml). Nothing depends on host-installed toolchains.

## Layered Dockerfile stages

The Dockerfile defines four stages in order: `base`, `dev`, `build`, and `prod`.

- **`base`**: Shared runtime libraries (`ca-certificates`, `libssl3`, and `libsqlite3-0`) and a non-root `dev` user. Never shipped directly.
- **`dev`**: Extends `base` with `mise`, minimal Rust (`1.90.0` with `clippy` and `rustfmt`, no `rust-docs`), prebuilt `cargo-audit`, and `gitleaks`. Source is bind-mounted at `/workspace`.
- **`build`**: Extends `dev` to compile workspace release binaries. Never shipped.
- **`prod`**: Extends `base` only. Copies compiled binaries from `build` and carries zero SDK or development tools.

Build or shell into any layer independently through [Makefile](../Makefile):

- `make build-base` and `make shell-base` (`ghcr.io/nickspaghetti/veda:local-base`)
- `make build-dev` and `make shell-dev` (`make shell`, `ghcr.io/nickspaghetti/veda:local-dev`)
- `make build-stage` and `make shell-build` (`ghcr.io/nickspaghetti/veda:local-build`)
- `make build` and `make shell-prod` (`ghcr.io/nickspaghetti/veda:local`)

## Local parity (`make ci`)

Run `make ci` before you open a PR or ask to commit. It executes the same checks CI enforces:

1. `make no-regex`: Fails if `regex`, `fancy-regex`, or `pcre2` appears in any workspace `Cargo.toml` or under `crates/`.
2. `make fmt-check`: Runs `cargo fmt --all -- --check`.
3. `make lint`: Runs `cargo clippy --workspace --all-targets -- -D warnings`.
4. `make test`: Runs `cargo test --workspace` (unit, integration, `tear-pbt` property/concurrency, golden fixture, and guardrail tests — see [Testing.md](Testing.md)).
5. `make audit`: Runs `cargo audit --db /tmp/advisory-db` and fails on known RustSec advisories.
6. `make scan`: Runs a digest-pinned Trivy filesystem scan for `HIGH` and `CRITICAL` vulnerabilities, misconfigurations, and secrets.

## GitHub Actions pipeline

### `ci.yml` (push and PR to `main`)

- Builds the `dev` image using GitHub Actions Docker layer caching.
- Runs `no-regex`, `fmt-check`, `clippy -D warnings`, and `cargo test --workspace`.
- Verifies all committed files under `fixtures/` pass `veda sanitize --check` (zero real dongle serials or VINs) and all golden reports pass `veda validate`.

### `security.yml` (PRs and weekly schedule)

- Runs `cargo audit` on `Cargo.lock`.
- Runs Trivy pinned by SHA-256 digest (not through `trivy-action`) with `--scanners vuln,misconfig,secret --severity HIGH,CRITICAL --exit-code 1`.

### `release.yml` (signed tags matching `v*`)

- Builds release binaries for `veda-cli` on Linux (`x86_64` and `aarch64`), macOS, and Windows and publishes checksums to GitHub Releases.
- Builds and tags the `veda-web` production container image with SQLite support for single-command self-hosting.

## Supply-chain hygiene

- Pin toolchains in [mise.toml](../mise.toml) and commit `Cargo.lock`.
- Pin third-party container images (such as Trivy) by immutable `@sha256:...` digest.
- Never commit unsanitized vehicle logs, `.env` secrets, or local SQLite `.db` files.
