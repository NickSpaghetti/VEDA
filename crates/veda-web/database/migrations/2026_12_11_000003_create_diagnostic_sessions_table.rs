//! Creates the `diagnostic_sessions` table referencing vehicles and telemetry blobs.

use laravel::db::Transaction;

/// Runs the forward-only migration creating the `diagnostic_sessions` table.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if the DDL statement fails.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("diagnostic_sessions", |table| {
            table.id();
            table
                .foreign_id("vehicle_id")
                .nullable()
                .constrained()
                .null_on_delete();
            table.string("title");
            table.string("original_filename");
            table.string("source_format");
            table.string("protocol");
            table.integer("frame_count");
            table.integer("channel_count");
            table.big_integer("duration_ms");
            table
                .foreign_id("raw_blob_id")
                .references("telemetry_blobs")
                .restrict_on_delete();
            table
                .foreign_id("normalized_blob_id")
                .references("telemetry_blobs")
                .restrict_on_delete();
            table
                .foreign_id("analysis_blob_id")
                .references("telemetry_blobs")
                .restrict_on_delete();
            table.timestamps();

            table.index(["vehicle_id", "created_at"]);
        })
        .await
}
