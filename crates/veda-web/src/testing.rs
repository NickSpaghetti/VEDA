//! Test application factory for `veda-web` integration tests.

use laravel::Application;
use laravel::foundation::ApplicationBuilder;

/// Creates an isolated test [`Application`] with SQLite and fresh migrations.
#[must_use]
pub fn create() -> Application {
    configure().create()
}

/// Configures an isolated test [`ApplicationBuilder`] with in-memory SQLite.
pub fn configure() -> ApplicationBuilder {
    crate::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            (
                crate::routes::env_keys::APP_ENV,
                crate::routes::env_keys::APP_ENV_TESTING,
            ),
            ("APP_DEBUG", "true"),
            ("DB_CONNECTION", "sqlite"),
            ("DATABASE_URL", "sqlite::memory:"),
            ("CACHE_STORE", "memory"),
            ("SESSION_DRIVER", "memory"),
            ("QUEUE_CONNECTION", "sync"),
        ])
        .refresh_database()
}
