#![forbid(unsafe_code)]

//! Headless Laravel Rust integration tests for `veda-web`.
//!
//! Covers SQLite migrations (`PRAGMA foreign_keys = ON`), hypermedia vehicle
//! management, `.TC` and `.CSV` upload + content-addressed blob deduplication,
//! deterministic analysis rendering, and open-standard exports.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use laravel::db;
use laravel::http::client::Attachment;
use laravel::testing::prelude::*;

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
}

fn shared_test_blob_dir() -> &'static PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("veda_web_test_blobs_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    })
}

fn test_app() -> Application {
    veda_web::testing::configure()
        .with_env(
            "VEDA_BLOB_DIR",
            shared_test_blob_dir().to_string_lossy().as_ref(),
        )
        .create()
}

#[laravel::test(app = test_app)]
async fn health_and_empty_session_library_render_html(app: Application) {
    app.get("/health").await.assert_ok().assert_see("ok");
    app.get("/")
        .await
        .assert_ok()
        .assert_see("Diagnostic Sessions")
        .assert_see("No diagnostic recordings uploaded yet");
}

#[laravel::test(app = test_app)]
async fn vehicle_creation_uses_redirect_after_post_and_persists(app: Application) {
    app.post("/vehicles")
        .form([
            ("name", "Track Car"),
            ("year", "2020"),
            ("make", "Mazda"),
            ("model", "Miata"),
            ("protocol", "obd2"),
        ])
        .await
        .assert_redirect_to("/vehicles");

    app.get("/vehicles")
        .await
        .assert_ok()
        .assert_see("Track Car")
        .assert_see("2020 Mazda Miata")
        .assert_see("OBD2");
}

#[laravel::test(app = test_app)]
async fn tc_and_csv_uploads_deduplicate_blobs_and_export_open_standards(
    app: Application,
) -> laravel::Result<()> {
    let tc_bytes = fs::read(fixtures_dir().join("sample_lsx9.tc"))?;
    let first_upload = app
        .post("/sessions")
        .attach(
            "recording",
            Attachment::from_data(tc_bytes.clone(), "sample_lsx9.tc"),
        )
        .form([("title", "Sanitized LSX9 Pull")])
        .await;
    first_upload.assert_redirect_to("/sessions/1");

    app.get("/sessions/1")
        .await
        .assert_ok()
        .assert_see("Sanitized LSX9 Pull")
        .assert_see("sample_lsx9.tc")
        .assert_see("Blob Provenance");

    // Re-uploading the identical .TC bytes must deduplicate both raw and normalized blobs.
    app.post("/sessions")
        .attach(
            "recording",
            Attachment::from_data(tc_bytes, "sample_lsx9.tc"),
        )
        .form([("title", "Duplicate LSX9 Pull")])
        .await
        .assert_redirect_to("/sessions/2");

    let blob_count = db::table("telemetry_blobs").count().await?;
    assert_eq!(blob_count, 3);

    // Upload OBD-II CSV fixture as well.
    let csv_bytes = fs::read(fixtures_dir().join("sample_obd2.csv"))?;
    app.post("/sessions")
        .attach(
            "recording",
            Attachment::from_data(csv_bytes, "sample_obd2.csv"),
        )
        .form([("title", "OBD2 CSV Sample")])
        .await
        .assert_redirect_to("/sessions/3");

    app.get("/sessions/3")
        .await
        .assert_ok()
        .assert_see("OBD2 CSV Sample")
        .assert_see("CSV");

    // Open-standard exports (CSV, JSON, ASAM MDF4) all work from blob storage.
    app.get("/sessions/1/export/csv")
        .await
        .assert_ok()
        .assert_download("veda-session-1.csv");
    app.get("/sessions/1/export/json")
        .await
        .assert_ok()
        .assert_download("veda-session-1.json");
    app.get("/sessions/1/export/mf4")
        .await
        .assert_ok()
        .assert_download("veda-session-1.mf4");

    // Corrupt upload returns 422 hypermedia error without crashing.
    app.post("/sessions")
        .attach(
            "recording",
            Attachment::from_data(b"not a valid tc file".to_vec(), "broken.tc"),
        )
        .await
        .assert_unprocessable()
        .assert_see("Could not parse .TC recording");

    Ok(())
}

#[laravel::test(app = test_app)]
async fn data_api_v1_endpoints_honor_openapi_contract(app: Application) -> laravel::Result<()> {
    app.get("/api/v1/health")
        .await
        .assert_ok()
        .assert_json_path("status", "ok");

    let tc_bytes = fs::read(fixtures_dir().join("sample_lsx9.tc"))?;
    let created = app
        .post("/api/v1/sessions")
        .attach(
            "recording",
            Attachment::from_data(tc_bytes, "sample_lsx9.tc"),
        )
        .form([("title", "API Ingested LSX9")])
        .await;
    created
        .assert_created()
        .assert_json_path("title", "API Ingested LSX9")
        .assert_json_path("source_format", "tc")
        .assert_json_path("frame_count", 5);

    let session_id = created.json()["id"].as_i64().unwrap_or(1);
    app.get(format!("/api/v1/sessions/{session_id}/analysis"))
        .await
        .assert_ok()
        .assert_json_path("frame_count", 5);

    app.get(format!("/api/v1/sessions/{session_id}/export/json"))
        .await
        .assert_ok()
        .assert_download(&format!("veda-session-{session_id}.json"));

    Ok(())
}

#[laravel::test(app = test_app)]
async fn uplot_series_and_htmx_workbench_fragments(app: Application) -> laravel::Result<()> {
    // Embedded uPlot and HTMX assets are served cleanly offline.
    app.get("/assets/uplot.min.js").await.assert_ok();
    app.get("/assets/uplot.min.css").await.assert_ok();
    app.get("/assets/htmx.min.js").await.assert_ok();

    let tc_bytes = fs::read(fixtures_dir().join("sample_lsx9.tc"))?;
    let created = app
        .post("/api/v1/sessions")
        .attach(
            "recording",
            Attachment::from_data(tc_bytes, "sample_lsx9.tc"),
        )
        .form([("title", "Workbench Chart Test")])
        .await;
    created.assert_created();
    let session_id = created.json()["id"].as_i64().unwrap_or(1);

    // Read-only viewport LTTB series endpoint returns numeric lanes, minimap, and regions.
    let series = app
        .get(format!(
            "/sessions/{session_id}/series?start=0&end=4&max_points=128"
        ))
        .await;
    series
        .assert_ok()
        .assert_json_path("total_frames", 5)
        .assert_json_path("view_start_frame", 0)
        .assert_json_path("view_end_frame", 4);
    let body = series.json();
    assert!(
        !body["lanes"].as_array().is_none_or(Vec::is_empty),
        "expected at least one uPlot lane"
    );
    assert_eq!(body["timestamps_s"].as_array().map(Vec::len), Some(5));

    // HTMX Hypermedia fragment endpoints for diagnostic bins and sidebar tabs.
    app.get(format!("/sessions/{session_id}/bins?by=airflow"))
        .await
        .assert_ok()
        .assert_see("Airflow bins");
    app.get(format!("/sessions/{session_id}/bins?by=map"))
        .await
        .assert_ok()
        .assert_see("MAP bins");
    app.get(format!("/sessions/{session_id}/bins?by=rpm"))
        .await
        .assert_ok()
        .assert_see("RPM bins");

    app.get(format!("/sessions/{session_id}/sidebar?tab=channels"))
        .await
        .assert_ok()
        .assert_see("Filter channels");
    app.get(format!("/sessions/{session_id}/sidebar?tab=scatter"))
        .await
        .assert_ok()
        .assert_see("Diagnostic Scatter");

    Ok(())
}
