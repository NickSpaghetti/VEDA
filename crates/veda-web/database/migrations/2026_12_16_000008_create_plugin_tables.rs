//! Creates the 3NF `installed_plugins` and `plugin_config_values` tables with
//! database-enforced separation between plain config values and AEAD-encrypted
//! secret credentials.

use laravel::db::{Driver, Transaction};

/// Runs the forward-only migration creating `installed_plugins` and
/// `plugin_config_values`.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if any DDL statement fails.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    let is_pg = matches!(tx.driver(), Driver::Postgres);

    let create_plugins_sql = if is_pg {
        "CREATE TABLE installed_plugins (
            id                  BIGSERIAL PRIMARY KEY,
            public_id           TEXT NOT NULL UNIQUE,
            plugin_id           TEXT NOT NULL UNIQUE,
            name                TEXT NOT NULL,
            version             TEXT NOT NULL,
            tier                TEXT NOT NULL,
            source_type         TEXT NOT NULL,
            source_url          TEXT,
            sha256              TEXT,
            max_memory_mb       INTEGER NOT NULL,
            enabled             INTEGER NOT NULL DEFAULT 0,
            consent_accepted_at TEXT,
            created_at          TEXT NOT NULL,
            updated_at          TEXT NOT NULL,
            CONSTRAINT chk_ip_tier CHECK (tier IN ('builtin', 'data_pack', 'wasm')),
            CONSTRAINT chk_ip_source_type CHECK (source_type IN ('builtin', 'local', 'url')),
            CONSTRAINT chk_ip_max_mem CHECK (max_memory_mb BETWEEN 1 AND 512),
            CONSTRAINT chk_ip_enabled CHECK (enabled IN (0, 1))
        )"
    } else {
        "CREATE TABLE installed_plugins (
            id                  INTEGER PRIMARY KEY AUTOINCREMENT,
            public_id           TEXT NOT NULL UNIQUE,
            plugin_id           TEXT NOT NULL UNIQUE,
            name                TEXT NOT NULL,
            version             TEXT NOT NULL,
            tier                TEXT NOT NULL,
            source_type         TEXT NOT NULL,
            source_url          TEXT,
            sha256              TEXT,
            max_memory_mb       INTEGER NOT NULL,
            enabled             INTEGER NOT NULL DEFAULT 0,
            consent_accepted_at TEXT,
            created_at          TEXT NOT NULL,
            updated_at          TEXT NOT NULL,
            CONSTRAINT chk_ip_tier CHECK (tier IN ('builtin', 'data_pack', 'wasm')),
            CONSTRAINT chk_ip_source_type CHECK (source_type IN ('builtin', 'local', 'url')),
            CONSTRAINT chk_ip_max_mem CHECK (max_memory_mb BETWEEN 1 AND 512),
            CONSTRAINT chk_ip_enabled CHECK (enabled IN (0, 1))
        )"
    };
    tx.query(create_plugins_sql).statement().await?;

    let create_configs_sql = if is_pg {
        "CREATE TABLE plugin_config_values (
            id                  BIGSERIAL PRIMARY KEY,
            installed_plugin_id BIGINT NOT NULL REFERENCES installed_plugins (id) ON DELETE CASCADE,
            config_key          TEXT NOT NULL,
            is_secret           INTEGER NOT NULL,
            plain_value         TEXT,
            ciphertext_hex      TEXT,
            nonce_hex           TEXT,
            key_hint            TEXT,
            created_at          TEXT NOT NULL,
            updated_at          TEXT NOT NULL,
            CONSTRAINT uq_pcv_plugin_key UNIQUE (installed_plugin_id, config_key),
            CONSTRAINT chk_pcv_is_secret CHECK (is_secret IN (0, 1)),
            CONSTRAINT chk_pcv_secret_isolation CHECK (
                (is_secret = 1 AND plain_value IS NULL AND ciphertext_hex IS NOT NULL AND nonce_hex IS NOT NULL)
                OR (is_secret = 0 AND ciphertext_hex IS NULL AND nonce_hex IS NULL)
            )
        )"
    } else {
        "CREATE TABLE plugin_config_values (
            id                  INTEGER PRIMARY KEY AUTOINCREMENT,
            installed_plugin_id BIGINT NOT NULL REFERENCES installed_plugins (id) ON DELETE CASCADE,
            config_key          TEXT NOT NULL,
            is_secret           INTEGER NOT NULL,
            plain_value         TEXT,
            ciphertext_hex      TEXT,
            nonce_hex           TEXT,
            key_hint            TEXT,
            created_at          TEXT NOT NULL,
            updated_at          TEXT NOT NULL,
            CONSTRAINT uq_pcv_plugin_key UNIQUE (installed_plugin_id, config_key),
            CONSTRAINT chk_pcv_is_secret CHECK (is_secret IN (0, 1)),
            CONSTRAINT chk_pcv_secret_isolation CHECK (
                (is_secret = 1 AND plain_value IS NULL AND ciphertext_hex IS NOT NULL AND nonce_hex IS NOT NULL)
                OR (is_secret = 0 AND ciphertext_hex IS NULL AND nonce_hex IS NULL)
            )
        )"
    };
    tx.query(create_configs_sql).statement().await?;

    tx.query(
        "CREATE INDEX idx_pcv_plugin_id ON plugin_config_values (installed_plugin_id)",
    )
    .statement()
    .await?;

    Ok(())
}
