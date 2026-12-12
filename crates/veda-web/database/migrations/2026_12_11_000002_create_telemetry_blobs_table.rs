//! Creates the content-addressed `telemetry_blobs` table.

use laravel::db::Transaction;

/// Runs the forward-only migration creating the `telemetry_blobs` table.
///
/// Raw `.TC`/`.CSV` recordings and normalized columnar JSON payloads are stored
/// as SHA-256 content-addressed blobs on disk rather than one-row-per-sample SQL.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if the DDL statement fails.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("telemetry_blobs", |table| {
            table.id();
            table.string("sha256").unique();
            table.string("kind");
            table.big_integer("byte_size");
            table.string("storage_path");
            table.timestamps();
        })
        .await
}
