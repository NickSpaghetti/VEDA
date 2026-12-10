# Coding style and Rust guidelines

VEDA forbids `unsafe` code and regex across the workspace and follows **Microsoft's Pragmatic Rust Guidelines** (https://microsoft.github.io/rust-guidelines/).

## 1. Zero `unsafe` code and no regex

- **No `unsafe`**: Every Rust crate root (`lib.rs` and `main.rs`) must declare `#![forbid(unsafe_code)]`, and `[workspace.lints.rust]` enforces `unsafe_code = "forbid"`. There are no exceptions.
- **No regex**: Do not add `regex`, `fancy-regex`, or `pcre2` as direct dependencies or use them in `crates/`. Parse binary files with byte slices, structured payloads with `serde`, and text, DTCs, and hex with explicit byte and character scanning (`strip_prefix`, `split_once`, `is_ascii_hexdigit`). `make no-regex` enforces this rule inside `make ci` with no allowlist.
- **Isolated adapters**: Isolate third-party binary format crates (such as `mdf4-rs`) behind one internal adapter module and prefer crates that declare `#![forbid(unsafe_code)]`.

## 2. Microsoft Pragmatic Rust Guidelines (`M-*`)

### Project and lints

- **`M-CRATES-FLAT-FOLDER`**: Place all Rust crates as siblings under `crates/` in one workspace `Cargo.toml`. Never nest crates inside other crates.
- **`M-LATEST-EDITION`**: Use `edition = "2024"` across the workspace.
- **`M-STATIC-VERIFICATION`**: Keep `make ci` green (`no-regex`, `fmt-check`, `clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `cargo audit`).
- **`M-LINT-OVERRIDE-EXPECT`**: Never use `#[allow(...)]` in hand-written code. Use `#[expect(..., reason = "...")]` so stale overrides trigger compiler warnings.
- **`M-NO-GLOB-REEXPORTS`**: Never use `pub use foo::*;`. Export every item explicitly.

### Types and invariants

- **`M-STRONG-TYPES` and `M-STRONG-TYPES-GUARD`**: Wrap domain values in newtypes that enforce invariants at construction instead of passing raw `usize`, `f64`, or `String` values (such as `FrameIndex`, `ChannelId`, `PressureKpa`, `FuelTrimPct`, and `DongleSerial`).
- **`M-PUBLIC-DEBUG` and `M-PUBLIC-DISPLAY`**: Implement `Debug` on every public type. Implement `Display` on types meant for human or report output.
- **`M-UPSTREAM-GUIDELINES`**: Derive standard traits (`Clone`, `Copy`, `Eq`, `PartialEq`, `Ord`, `PartialOrd`, `Hash`, `Default`, and `Debug`) whenever sensible. Expose constructors as inherent static methods (`Foo::new(...)`), even when `Default` is implemented.
- **`M-BOX-DST`**: Prefer `Box<[T]>` and `Box<str>` for immutable owned sequences where appropriate.

### APIs and abstractions

- **`M-SIMPLE-ABSTRACTIONS`**: Keep abstractions shallow and obvious. Avoid nested generic towers.
- **`M-AVOID-WRAPPERS`**: Do not expose `Rc<T>`, `Arc<T>`, `Box<T>`, or `RefCell<T>` in public library APIs unless the wrapper is fundamental to the API.
- **`M-DI-HIERARCHY`**: Prefer concrete types over generics, and generics over `dyn Trait`. Use explicit enums or pure functions for testable sans-I/O boundaries (`M-MOCKABLE-SYSCALLS`).
- **`M-WEASEL-WORDS` and `M-SHORT-NAMES`**: Keep names short and specific to the domain. Avoid filler suffixes such as `Manager`, `Helper`, `Service`, or `Processor`.
- **`M-AVOID-STATICS`**: Avoid global mutable or lazy static state. Pass state explicitly.

### Errors and panics

- **`M-ERRORS-CANONICAL-STRUCTS` and `M-FROM-ERROR`**: Expose typed error structs or enums in `veda-core` and convert with `From` instead of ad-hoc `map_err` strings.
- **`M-APP-ERROR`**: Application binaries (`veda-cli`, `veda-tui`, and `veda-web`) may use `anyhow` or a structured application error at the top level.
- **`M-PANIC-IS-STOP` and `M-PANIC-ON-BUG`**: Never panic on untrusted input (corrupt `.TC` files, bad CSVs, or invalid agent JSON). Return `Result`. Reserve panics strictly for violated internal invariants, always with a clear message (`M-PANIC-MESSAGE`). Never use `.unwrap()` in non-test code.

### Documentation

- **`M-FIRST-DOC-SENTENCE`**: Keep the first sentence of every doc comment on one line (about 15 words or fewer) so module summaries stay skimmable.
- **`M-MODULE-DOCS`**: Give every public library module comprehensive `//!` documentation explaining what it contains, its invariants, and when to use it.
- **`M-CANONICAL-DOCS`**: Use Rust's canonical doc sections (`# Examples`, `# Errors`, `# Panics`, `# Safety`, `# Abort`) rather than parameter tables. Write runnable `# Examples` doctests using `?` instead of `.unwrap()`.
- **`M-DOC-INLINE`**: Annotate internal `pub use` re-exports with `#[doc(inline)]` so rustdoc renders them organically alongside sibling items. Never inline `std` or third-party re-exports.

### Logging and testing

- **`M-LOG-NOT-PRINT`**: Production library code never calls `println!` or `eprintln!`. Emit structured events with `tracing`. In `veda-cli`, stdout carries machine-readable output (JSON or MCP JSON-RPC), and human logs go to stderr.
- **`M-INTEGRATION-TESTS`**: Place public-API integration tests under `tests/` in each crate using sanitized fixtures from `fixtures/`.
- **`M-TEST-UTIL`**: Feature-gate test helpers behind `test-util` so they stay out of production builds.

## 3. Workspace lint configuration

Every crate inherits these workspace lints in [Cargo.toml](../Cargo.toml):

```toml
[workspace.lints.rust]
unsafe_code = "forbid"
missing_debug_implementations = "warn"
missing_docs = "warn"

[workspace.lints.clippy]
pedantic = { level = "warn", priority = -1 }
unwrap_used = "deny"
expect_used = "deny"
panic = "deny"
todo = "deny"
dbg_macro = "deny"
```

## 4. OpenTUI crate (`crates/veda-tui`)

- Follow the same `#![forbid(unsafe_code)]`, no-regex, and Microsoft Pragmatic Rust Guidelines rules as the rest of the workspace.
- Keep `veda-tui` as a presentation layer only. Import `veda-core` directly for parsing, analysis, and report validation instead of duplicating diagnostic math in widgets.
- Design for terminal density without browser-style gaps or wasted padding.
