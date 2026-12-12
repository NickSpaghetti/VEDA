# Database principles

`crates/veda-web` (Laravel Rust) uses **SQLite** by default for zero-config local and homelab deployments, and supports **PostgreSQL** for hosted multi-user deployments through Laravel Rust's compile-time typed models and migrations.

## Storage principles

- **Keep raw high-rate samples out of SQL rows.** Do not store time-series telemetry as one SQL row per sample. Store raw and normalized telemetry as immutable content-addressed blobs on disk or object storage, and store only structured metadata, indexes, and hashes in SQL.
- **Keep data contracts in machine-validated schema files.** Do not hand-maintain duplicate column tables in Markdown. Define open data contracts (such as the diagnostic report contract and normalized session contract) as versioned schema files under `schemas/` and derive or validate storage models against them.
- **Validate at the boundary before persistence.** Reject any agent-authored report that fails `veda_core::validate`. Never persist unvalidated reports.

## Normalization (3NF)

- **Keep all relational tables in Third Normal Form (3NF).** Every non-key column must be atomic (1NF), depend on the full primary key (2NF), and depend only on a candidate key with no transitive dependencies through non-key columns (3NF).
- **Do not store JSON payloads in SQL columns.** Raw recordings, normalized columnar telemetry, and deterministic `SessionAnalysis` outputs all live in immutable content-addressed blobs (`telemetry_blobs`), referenced by explicit foreign keys (`raw_blob_id`, `normalized_blob_id`, `analysis_blob_id`) on `diagnostic_sessions`.
- **Do not duplicate referenced attributes across tables.** `diagnostic_sessions` references `vehicles(id)` and `telemetry_blobs(id)` by foreign key only, and `telemetry_blobs` stores only physical blob identity (`sha256`, `byte_size`, `storage_path`) without a role/kind column.

## Migration and integrity rules

- Apply every schema change through a versioned, append-only Laravel Rust migration.
- Enforce foreign keys (`PRAGMA foreign_keys = ON` on SQLite).
- Verify migrations apply cleanly from scratch on an empty SQLite database in CI.
- Anchor new tables and columns to `veda-core` domain types and versioned schema contracts under `schemas/`.
