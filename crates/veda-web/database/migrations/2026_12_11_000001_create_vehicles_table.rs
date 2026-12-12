//! Creates the `vehicles` table for organizing diagnostic sessions by vehicle.

use laravel::db::Transaction;

/// Runs the forward-only migration creating the `vehicles` table.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if the DDL statement fails.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("vehicles", |table| {
            table.id();
            table.string("name");
            table.string("make").nullable();
            table.string("model").nullable();
            table.integer("year").nullable();
            table.string("protocol");
            table.text("notes").nullable();
            table.timestamps();
        })
        .await
}
