//! Creates the 3NF `app_settings` key-value table for persisted user and plugin preferences.

use laravel::db::Transaction;

/// Runs the forward-only migration creating the `app_settings` table.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if the DDL statement fails.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("app_settings", |table| {
            table.id();
            table.string("key").unique();
            table.string("value");
            table.timestamps();
        })
        .await
}
