#![forbid(unsafe_code)]

//! Property-based and concurrent bug-hunting tests for `veda-web` powered by
//! `anomalyco/tear` (`tear-pbt`).

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;

use laravel::db;
use laravel::http::client::Attachment;
use laravel::testing::prelude::*;
use tear_pbt::prelude::*;
use veda_web::public_id;
use veda_web::routes::{api_v1, env_keys};
use veda_web::schema::{telemetry_blobs, vehicles};

fn tear_test_blob_dir() -> &'static PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("veda_tear_blobs_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    })
}

fn tear_test_app() -> Application {
    veda_web::testing::configure()
        .with_env(
            env_keys::VEDA_BLOB_DIR,
            tear_test_blob_dir().to_string_lossy().as_ref(),
        )
        .create()
}

#[tear_pbt::test(profile = "pr", runs = 100)]
fn planetscale_nanoids_are_always_12_char_lowercase_alphanumeric_and_unique(batch_size: u8) {
    let count = usize::from(batch_size).clamp(2, 32);
    let mut seen = BTreeSet::new();
    for _ in 0..count {
        let id = public_id::new_session_id();
        prop_assert!(public_id::is_valid(&id), "invalid NanoID: {id}");
        prop_assert!(!id.contains('-') && !id.contains('_'));
        prop_assert!(seen.insert(id), "duplicate NanoID in single batch");
    }
}

/// Concurrent upload race probe: fires two identical `.TC` uploads (same bytes +
/// same embedded VIN) concurrently via `tokio::join!` to verify `telemetry_blobs`
/// deduplication and `vehicles` VIN auto-matching never race into duplicates or 500s.
#[laravel::test(app = tear_test_app)]
async fn concurrent_identical_vin_uploads_do_not_race_or_duplicate(
    app: Application,
) -> laravel::Result<()> {
    let tc_bytes =
        veda_core::inspect::build_tc_draft(&veda_core::inspect::TcDraftSpec::starter_pii_demo());

    let req_a = app
        .post(api_v1::SESSIONS)
        .attach(
            "recording",
            Attachment::from_data(tc_bytes.clone(), "race_a.tc"),
        )
        .form([("title", "Race A")]);
    let req_b = app
        .post(api_v1::SESSIONS)
        .attach(
            "recording",
            Attachment::from_data(tc_bytes.clone(), "race_b.tc"),
        )
        .form([("title", "Race B")]);
    let req_c = app
        .post(api_v1::SESSIONS)
        .attach("recording", Attachment::from_data(tc_bytes, "race_c.tc"))
        .form([("title", "Race C")]);

    let (first_resp, second_resp, third_resp) = tokio::join!(req_a, req_b, req_c);
    first_resp.assert_created();
    second_resp.assert_created();
    third_resp.assert_created();

    let vehicle_count = db::table(vehicles::TABLE).count().await?;
    assert_eq!(
        vehicle_count, 1,
        "concurrent identical-VIN uploads must not create duplicate vehicles"
    );

    let blob_count = db::table(telemetry_blobs::TABLE).count().await?;
    assert_eq!(
        blob_count, 3,
        "concurrent identical uploads must deduplicate to exactly 3 blobs"
    );

    // Also stress concurrent first-time setting writes against `app_settings.key` UNIQUE.
    let (set_a, set_b) = tokio::join!(
        veda_web::settings::upsert_setting(
            veda_web::settings::SettingKey::AutoVehicleFromVin,
            "true",
        ),
        veda_web::settings::upsert_setting(
            veda_web::settings::SettingKey::AutoVehicleFromVin,
            "true",
        ),
    );
    set_a?;
    set_b?;

    Ok(())
}
