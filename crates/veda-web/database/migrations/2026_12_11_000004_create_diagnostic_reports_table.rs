//! Creates the `diagnostic_reports` table storing validated report metadata,
//! prefixed `NanoID` `public_id`, and opaque share tokens.

use laravel::db::Transaction;

/// Runs the forward-only migration creating the `diagnostic_reports` table.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if the DDL statement fails.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("diagnostic_reports", |table| {
            table.id();
            table.string("public_id").unique();
            table
                .foreign_id("session_id")
                .references("diagnostic_sessions")
                .cascade_on_delete();
            table
                .foreign_id("report_blob_id")
                .references("telemetry_blobs")
                .restrict_on_delete();
            table.string("share_token").unique();
            table.string("schema_version");
            table.string("urgency");
            table.integer("finding_count");
            table.string("default_register");
            table.timestamps();

            table.index(["session_id", "created_at"]);
        })
        .await
}
