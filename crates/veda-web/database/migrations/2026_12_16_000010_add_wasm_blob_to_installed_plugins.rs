//! Adds `wasm_blob_id` to `installed_plugins` so Tier-2 sandboxed `.wasm`
//! binaries are stored deduplicated by SHA-256 in `telemetry_blobs`.

use laravel::db::Transaction;

/// Runs the forward-only migration adding `wasm_blob_id` to `installed_plugins`.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if the DDL statement fails.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query(
        "ALTER TABLE installed_plugins \
         ADD COLUMN wasm_blob_id BIGINT REFERENCES telemetry_blobs (id) ON DELETE RESTRICT",
    )
    .statement()
    .await?;
    Ok(())
}
