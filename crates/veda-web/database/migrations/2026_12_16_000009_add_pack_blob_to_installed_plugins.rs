//! Links `installed_plugins` to content-addressed `telemetry_blobs` so Tier-1
//! TOML Data Packs are stored deduplicated by SHA-256 with zero blob duplication.

use laravel::db::Transaction;

/// Runs the forward-only migration adding `pack_blob_id` to `installed_plugins`.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if the DDL statement fails.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query(
        "ALTER TABLE installed_plugins \
         ADD COLUMN pack_blob_id BIGINT REFERENCES telemetry_blobs (id) ON DELETE RESTRICT",
    )
    .statement()
    .await?;
    Ok(())
}
