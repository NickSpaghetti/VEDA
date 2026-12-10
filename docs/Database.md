# Database principles

`crates/veda-web` (Laravel Rust) uses **SQLite** by default for zero-config local and homelab deployments, and supports **PostgreSQL** for hosted multi-user deployments through Laravel Rust's compile-time typed models and migrations.

## Storage principles

- **Keep raw high-rate samples out of SQL rows.** Do not store time-series telemetry as one SQL row per sample. Store raw and normalized telemetry as immutable content-addressed blobs on disk or object storage, and store only structured metadata, indexes, and hashes in SQL.
- **Keep data contracts in machine-validated schema files.** Do not hand-maintain duplicate column tables in Markdown. Define open data contracts (such as the diagnostic report contract and normalized session contract) as versioned schema files under `schemas/` and derive or validate storage models against them.
- **Validate at the boundary before persistence.** Reject any agent-authored report that fails `veda_core::validate`. Never persist unvalidated reports.

## Migration and integrity rules

- Apply every schema change through a versioned, append-only Laravel Rust migration.
- Enforce foreign keys (`PRAGMA foreign_keys = ON` on SQLite).
- Verify migrations apply cleanly from scratch on an empty SQLite database in CI.
- Design the concrete relational schema when Milestone 1.5 (`crates/veda-web`) begins, anchored to the finalized `veda-core` domain model and open data contracts.
