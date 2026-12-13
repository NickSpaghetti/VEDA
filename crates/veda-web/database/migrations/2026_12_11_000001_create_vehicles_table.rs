//! Creates the `vehicles` table with prefixed `NanoID` `public_id` and 3NF VIN columns.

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
            table.string("public_id").unique();
            table.string("name");
            table.string("make").nullable();
            table.string("model").nullable();
            table.integer("year").nullable();
            table.string("protocol");
            table.text("notes").nullable();
            table.string("vin_fingerprint").nullable().unique();
            table.string("vin_prefix").nullable();
            table.string("vin_wmi").nullable();
            table.string("trim").nullable();
            table.string("aspiration").nullable();
            table.string("fuel_type").nullable();
            table.string("vin_decode_source").nullable();
            table.timestamps();
        })
        .await
}
