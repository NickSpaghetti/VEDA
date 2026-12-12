//! Adds privacy-safe 3NF VIN fingerprint and decoded specification columns to `vehicles`.

use laravel::db::Transaction;

/// Runs the forward-only migration extending `vehicles` with 3NF VIN columns.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if any DDL statement fails.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("vehicles", |table| {
            table.string("vin_fingerprint").nullable();
            table.string("vin_prefix").nullable();
            table.string("vin_wmi").nullable();
            table.string("trim").nullable();
            table.string("aspiration").nullable();
            table.string("fuel_type").nullable();
            table.string("vin_decode_source").nullable();
        })
        .await
}
