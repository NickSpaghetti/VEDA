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
use veda_core::ReadingRegister;
use veda_web::public_id;
use veda_web::routes::{api_v1, env_keys, web};
use veda_web::settings::{MapDisplayMode, SettingKey, WindowMode};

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
            env_keys::VEDA_BLOB_DIR,
            shared_test_blob_dir().to_string_lossy().as_ref(),
        )
        .create()
}

#[laravel::test(app = test_app)]
async fn health_and_empty_session_library_render_html(app: Application) {
    app.get(web::HEALTH).await.assert_ok().assert_see("ok");
    app.get(web::HOME)
        .await
        .assert_ok()
        .assert_see("Diagnostic Sessions")
        .assert_see("No diagnostic recordings uploaded yet");
}

#[laravel::test(app = test_app)]
async fn vehicle_creation_uses_redirect_after_post_and_persists(app: Application) {
    app.post(web::VEHICLES)
        .form([
            ("name", "Track Car"),
            ("year", "2020"),
            ("make", "Mazda"),
            ("model", "Miata"),
            ("protocol", "obd2"),
        ])
        .await
        .assert_redirect_to(web::VEHICLES);

    app.get(web::VEHICLES)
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
    first_upload.assert_redirect();
    let first_url = first_upload.header("location").unwrap_or("").to_owned();
    let first_id = first_url.trim_start_matches("/sessions/");
    assert!(public_id::is_valid(first_id));

    app.get(&first_url)
        .await
        .assert_ok()
        .assert_see("Sanitized LSX9 Pull")
        .assert_see("sample_lsx9.tc")
        .assert_see("Blob Provenance");

    // Re-uploading the identical .TC bytes must deduplicate both raw and normalized blobs.
    let dup_upload = app
        .post("/sessions")
        .attach(
            "recording",
            Attachment::from_data(tc_bytes, "sample_lsx9.tc"),
        )
        .form([("title", "Duplicate LSX9 Pull")])
        .await;
    dup_upload.assert_redirect();
    let dup_id = dup_upload
        .header("location")
        .unwrap_or("")
        .trim_start_matches("/sessions/");
    assert!(public_id::is_valid(dup_id));

    let blob_count = db::table("telemetry_blobs").count().await?;
    assert_eq!(blob_count, 3);

    // Upload OBD-II CSV fixture as well.
    let csv_bytes = fs::read(fixtures_dir().join("sample_obd2.csv"))?;
    let csv_upload = app
        .post("/sessions")
        .attach(
            "recording",
            Attachment::from_data(csv_bytes, "sample_obd2.csv"),
        )
        .form([("title", "OBD2 CSV Sample")])
        .await;
    csv_upload.assert_redirect();
    let csv_url = csv_upload.header("location").unwrap_or("").to_owned();
    assert!(public_id::is_valid(
        csv_url.trim_start_matches("/sessions/")
    ));

    app.get(&csv_url)
        .await
        .assert_ok()
        .assert_see("OBD2 CSV Sample")
        .assert_see("CSV");

    // Open-standard exports (CSV, JSON, ASAM MDF4) all work from blob storage.
    app.get(web::session_export_url(first_id, "csv"))
        .await
        .assert_ok()
        .assert_download(&format!("veda-session-{first_id}.csv"));
    app.get(web::session_export_url(first_id, "json"))
        .await
        .assert_ok()
        .assert_download(&format!("veda-session-{first_id}.json"));
    app.get(web::session_export_url(first_id, "mf4"))
        .await
        .assert_ok()
        .assert_download(&format!("veda-session-{first_id}.mf4"));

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

    let session_id = created.json()["id"].as_str().unwrap_or("").to_owned();
    assert!(public_id::is_valid(&session_id));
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
    let session_id = created.json()["id"].as_str().unwrap_or("").to_owned();
    assert!(public_id::is_valid(&session_id));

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
    assert_eq!(body["presets"].as_array().map(Vec::len), Some(10));
    assert!(body["induction"]["classification"].is_string());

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

    app.get(format!(
        "/sessions/{session_id}/sidebar?tab=report&register=plain"
    ))
    .await
    .assert_ok()
    .assert_see("First-Look Health");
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

#[laravel::test(app = test_app)]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end guardrail, persistence, share link, HTMX register toggle, and broadcast verification"
)]
async fn validated_reports_share_links_register_toggle_and_live_broadcast(
    app: Application,
) -> laravel::Result<()> {
    use veda_core::{
        AggregateMetric, DiagnosticReport, DualRegisterText, EvidenceAnchor, Finding,
        FindingCategory, REPORT_SCHEMA_VERSION, Urgency, parse_tc, report_to_json,
    };

    let tc_bytes = fs::read(fixtures_dir().join("sample_lsx9.tc"))?;
    let session = parse_tc(&tc_bytes)?;
    let created = app
        .post("/api/v1/sessions")
        .attach(
            "recording",
            Attachment::from_data(tc_bytes, "sample_lsx9.tc"),
        )
        .form([("title", "Validated Report Fixture")])
        .await;
    created.assert_created();
    let session_id = created.json()["id"].as_str().unwrap_or("").to_owned();
    assert!(public_id::is_valid(&session_id));

    // Find a real numeric channel and its first finite sample from the fixture so our valid report passes guardrails.
    let mut anchor_channel = String::new();
    let mut anchor_frame = 0usize;
    let mut anchor_val = 0.0_f64;
    let mut anchor_unit = String::new();
    'outer: for ch in session.channels() {
        if let veda_core::ChannelValues::Numeric(vals) = ch.values() {
            for (idx, opt) in vals.iter().enumerate() {
                if let Some(v) = opt
                    && v.is_finite()
                {
                    anchor_channel = ch.label().to_owned();
                    anchor_frame = idx;
                    anchor_val = f64::from(*v);
                    anchor_unit = ch.unit().to_string();
                    break 'outer;
                }
            }
        }
    }
    assert!(
        !anchor_channel.is_empty(),
        "expected a finite numeric channel"
    );

    // 1. Hallucinated report is strictly rejected at the persistence boundary (422) and never stored.
    let bad_report = DiagnosticReport {
        schema_version: REPORT_SCHEMA_VERSION.into(),
        session_id: format!("session_{session_id}").into(),
        urgency: Urgency::ServiceSoon,
        overview: DualRegisterText::new(
            "Plain English summary with wrong number.",
            "Shop Tech summary with wrong number.",
        ),
        findings: vec![Finding {
            id: "f_bad".into(),
            category: FindingCategory::Observed,
            title: DualRegisterText::new("Bad reading", "Hallucinated spike"),
            detail: DualRegisterText::new("Wrong value.", "Wrong value."),
            evidence: vec![EvidenceAnchor::FrameRange {
                channel: anchor_channel.clone().into(),
                start_frame: anchor_frame,
                end_frame: anchor_frame,
                metric: AggregateMetric::Mean,
                value: anchor_val + 999.0,
                unit: anchor_unit.clone().into(),
            }],
        }],
    };
    let bad_json = report_to_json(&bad_report)?;
    app.post(format!("/api/v1/sessions/{session_id}/reports"))
        .body(bad_json)
        .header("content-type", "application/json")
        .await
        .assert_unprocessable()
        .assert_json_path("valid", false);
    assert_eq!(db::table("diagnostic_reports").count().await?, 0);

    // 2. Valid evidence-backed report passes guardrails, persists, and emits live WebSocket broadcast.
    let mut ws_rx = veda_web::realtime::subscribe_report_updates();
    let good_report = DiagnosticReport {
        schema_version: REPORT_SCHEMA_VERSION.into(),
        session_id: format!("session_{session_id}").into(),
        urgency: Urgency::ServiceSoon,
        overview: DualRegisterText::new(
            "Your engine air and fuel sensors were checked with no hidden guesswork.",
            "Verified baseline sample on frame zero within guardrail tolerance.",
        ),
        findings: vec![Finding {
            id: "f_verified".into(),
            category: FindingCategory::Observed,
            title: DualRegisterText::new(
                "Engine sensor checked at idle",
                "Verified baseline sensor anchor",
            ),
            detail: DualRegisterText::new(
                "The measured value matches the recorded drive log.",
                "Frame zero mean matches raw telemetry channel within tolerance.",
            ),
            evidence: vec![EvidenceAnchor::FrameRange {
                channel: anchor_channel.into(),
                start_frame: anchor_frame,
                end_frame: anchor_frame,
                metric: AggregateMetric::Mean,
                value: anchor_val,
                unit: anchor_unit.into(),
            }],
        }],
    };
    let good_json = report_to_json(&good_report)?;
    let published = app
        .post(format!("/api/v1/sessions/{session_id}/reports"))
        .body(good_json)
        .header("content-type", "application/json")
        .await;
    published
        .assert_created()
        .assert_json_path("urgency", "service_soon")
        .assert_json_path("finding_count", 1);

    let pub_body = published.json();
    let share_token = pub_body["share_token"].as_str().unwrap_or("");
    assert_ne!(share_token, "");

    // Live broadcast event was emitted for WebSocket subscribers.
    let event = ws_rx.try_recv().ok();
    assert!(
        event
            .as_ref()
            .is_some_and(|e| e.session_id == session_id && e.share_token == share_token),
        "expected live report broadcast event"
    );

    // 3. Read-only share link defaults to Shop Tech and shows Guardrails pass + Copy link.
    app.get(format!("/reports/{share_token}"))
        .await
        .assert_ok()
        .assert_see("Guardrails pass")
        .assert_see("Service soon")
        .assert_see("Copy link")
        .assert_see("Verified baseline sensor anchor");

    // 4. HTMX register toggle swaps cleanly to Plain English and back to Shop Tech.
    app.get(format!(
        "/reports/{share_token}/sidebar?tab=report&register=plain"
    ))
    .await
    .assert_ok()
    .assert_see("Engine sensor checked at idle")
    .assert_see("Your engine air and fuel sensors were checked");

    app.get(format!(
        "/reports/{share_token}/sidebar?tab=report&register=technical"
    ))
    .await
    .assert_ok()
    .assert_see("Verified baseline sensor anchor");

    // 5. Unknown share token returns 404.
    app.get("/reports/nonexistent-token-0000")
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test(app = test_app)]
async fn binary_inspector_playground_and_session_inspection_work(
    app: Application,
) -> laravel::Result<()> {
    // 1. Standalone /inspector renders the matte Floating Islands playground.
    app.get("/inspector")
        .await
        .assert_ok()
        .assert_see("Binary Inspector")
        .assert_see("Live Validator")
        .assert_see("Structured Builder");

    // 2. Built-in presets return valid JSON payloads with diagnostics/quick-fixes.
    let corrupt = app.get("/inspector/preset/corrupt").await;
    corrupt.assert_ok();
    let corrupt_json = corrupt.json();
    assert_eq!(corrupt_json["report"]["valid"].as_bool(), Some(false));
    assert!(
        corrupt_json["report"]["diagnostics"]
            .as_array()
            .is_some_and(|arr| !arr.is_empty())
    );

    // 3. Structured Builder builds a downloadable .tc and .mf4 file cleanly.
    let spec = veda_core::inspect::TcDraftSpec::starter_valid();
    let built = app
        .post("/inspector/build")
        .json(serde_json::json!({ "draft": spec, "format": "tc", "download": false }))
        .await;
    built.assert_ok();
    assert_eq!(built.json()["report"]["valid"].as_bool(), Some(true));

    let dl_mf4 = app
        .post("/inspector/build")
        .json(serde_json::json!({ "draft": spec, "format": "mf4", "download": true }))
        .await;
    dl_mf4.assert_ok().assert_download("veda_draft.mf4");

    // 4. Per-session inspector works for both raw .TC and exported .MF4 + windowed slicing.
    let tc_bytes = fs::read(fixtures_dir().join("sample_lsx9.tc"))?;
    let created = app
        .post("/api/v1/sessions")
        .attach(
            "recording",
            Attachment::from_data(tc_bytes, "sample_lsx9.tc"),
        )
        .form([("title", "Inspector Session")])
        .await;
    created.assert_created();
    let session_id = created.json()["id"].as_str().unwrap_or("").to_owned();
    assert!(public_id::is_valid(&session_id));

    app.get(format!("/sessions/{session_id}/inspector"))
        .await
        .assert_ok()
        .assert_see("sample_lsx9.tc")
        .assert_see("Parsed Structure");

    app.get(format!("/sessions/{session_id}/inspector?format=mf4"))
        .await
        .assert_ok()
        .assert_see("ASAM MDF4");

    let slice = app
        .get(format!(
            "/sessions/{session_id}/inspector/slice?offset=0&len=64"
        ))
        .await;
    slice.assert_ok();
    assert_eq!(slice.json()["bytes"].as_array().map(Vec::len), Some(64));

    Ok(())
}

#[laravel::test(app = test_app)]
async fn settings_page_persists_and_vin_auto_creates_and_matches_vehicle(
    app: Application,
) -> laravel::Result<()> {
    // 1. Settings page renders and saves preferences via redirect-after-POST.
    app.get(web::SETTINGS)
        .await
        .assert_ok()
        .assert_see("Plugins Dashboard")
        .assert_see("NHTSA vPIC VIN Enricher");

    app.post(web::SETTINGS)
        .form([
            (SettingKey::AutoVehicleFromVin.as_str(), "1"),
            (
                SettingKey::DefaultRegister.as_str(),
                ReadingRegister::Plain.as_str(),
            ),
            (
                SettingKey::DefaultWindowMode.as_str(),
                WindowMode::Wash.as_str(),
            ),
            (SettingKey::DefaultSpecBands.as_str(), "1"),
            (
                SettingKey::DefaultMapMode.as_str(),
                MapDisplayMode::Gauge.as_str(),
            ),
        ])
        .await
        .assert_redirect();

    // 2. Uploading a .TC containing a valid VIN auto-creates a 2017 Ford vehicle offline.
    let tc_with_vin =
        veda_core::inspect::build_tc_draft(&veda_core::inspect::TcDraftSpec::starter_pii_demo());
    app.post(api_v1::SESSIONS)
        .attach(
            "recording",
            Attachment::from_data(tc_with_vin.clone(), "with_vin_1.tc"),
        )
        .form([("title", "VIN Auto Create 1")])
        .await
        .assert_created();

    app.get(web::VEHICLES)
        .await
        .assert_ok()
        .assert_see("2017 Ford");

    // 3. Uploading a second recording with the same VIN reuses the existing vehicle (no duplicate).
    app.post(api_v1::SESSIONS)
        .attach(
            "recording",
            Attachment::from_data(tc_with_vin, "with_vin_2.tc"),
        )
        .form([("title", "VIN Auto Match 2")])
        .await
        .assert_created();

    let vehicles_html = app.get(web::VEHICLES).await.assert_ok().text();
    assert_eq!(
        vehicles_html.matches("<strong>2017 Ford</strong>").count(),
        1
    );

    Ok(())
}

#[laravel::test(app = test_app)]
async fn dtc_filter_and_synthetic_fault_workbench_flow(app: Application) -> laravel::Result<()> {
    // 1. Synthesize a P0171 lean idle fault draft via /inspector/fault/P0171.
    let synth: serde_json::Value = app.get("/inspector/fault/P0171").await.assert_ok().json();
    let draft = synth.get("draft").cloned();
    assert!(draft.is_some());

    // 2. Open the draft directly in the Waveform Workbench via /inspector/open-in-workbench.
    let opened: serde_json::Value = app
        .post(web::INSPECTOR_OPEN_WORKBENCH)
        .json(serde_json::json!({
            "draft": draft,
            "dtc_code": "P0171",
        }))
        .await
        .assert_created()
        .json();
    let session_id = opened
        .get("session_id")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    assert!(public_id::is_valid(session_id));
    let redirect_url = opened
        .get("redirect_url")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    assert_eq!(redirect_url, format!("/sessions/{session_id}?dtc=P0171"));

    // 3. Evaluate P0171 against the ingested synthetic session -> causal window matched.
    let eval: serde_json::Value = app
        .get(format!("{}?code=P0171", web::session_dtc_url(session_id)))
        .await
        .assert_ok()
        .json();
    assert_eq!(
        eval.pointer("/parsed/canonical")
            .and_then(serde_json::Value::as_str),
        Some("P0171")
    );
    assert!(
        eval.get("windows")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|w| !w.is_empty()),
        "expected P0171 causal window on synthetic lean draft"
    );

    // 4. OEM-specific code P1128 returns subsystem channels + context note without guessing.
    let oem: serde_json::Value = app
        .get(format!("{}?code=P1128", web::session_dtc_url(session_id)))
        .await
        .assert_ok()
        .json();
    assert!(
        oem.get("oem_context_note")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|s| s.contains("manufacturer-specific"))
    );
    assert!(
        oem.get("matched_channel_ids")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|c| !c.is_empty())
    );

    // 5. Autocomplete catalog endpoint returns matching codes by symptom keyword.
    let suggest: serde_json::Value = app
        .get(format!("{}?q=lean", web::DTC_SUGGEST))
        .await
        .assert_ok()
        .json();
    assert!(
        suggest
            .get("items")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|items| items
                .iter()
                .any(|item| item.get("code").and_then(serde_json::Value::as_str) == Some("P0171")))
    );

    // 6. Combined multi-DTC evaluation via ?codes=P0171,P0300 returns both evaluations
    //    and deduplicated union of matched channels.
    let multi: serde_json::Value = app
        .get(format!(
            "{}?codes=P0171,P0300",
            web::session_dtc_url(session_id)
        ))
        .await
        .assert_ok()
        .json();
    assert_eq!(
        multi
            .get("evaluations")
            .and_then(serde_json::Value::as_array)
            .map(Vec::len),
        Some(2)
    );
    assert!(
        multi
            .get("matched_channel_ids")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|c| !c.is_empty())
    );

    // 5. Invalid code returns 400 Bad Request with actionable message.
    app.get(format!(
        "{}?code=NOTACODE",
        web::session_dtc_url(session_id)
    ))
    .await
    .assert_status(400);

    Ok(())
}

#[laravel::test(app = test_app)]
async fn diagnostic_guide_and_sensor_glossary_lookup_work(app: Application) -> laravel::Result<()> {
    let guide_html = app.get(web::GUIDES).await.assert_ok().text();
    assert!(guide_html.contains("Diagnostic Guides"));
    assert!(guide_html.contains("Tutorials"));
    assert!(guide_html.contains("Reference"));
    assert!(guide_html.contains("Explanation"));
    assert!(guide_html.contains("Identify a vacuum leak"));
    assert!(guide_html.contains("Universal standard"));
    assert!(guide_html.contains("Build-dependent"));

    // Legacy singular /guide alias also renders cleanly.
    app.get(web::GUIDE).await.assert_ok();

    let sensor_json: serde_json::Value = app
        .get(format!("{}?channel=Long+Term+Fuel+Trim", web::GUIDE_SENSOR))
        .await
        .assert_ok()
        .json();
    assert_eq!(
        sensor_json
            .pointer("/entry/id")
            .and_then(serde_json::Value::as_str),
        Some("ltft")
    );

    app.get(format!("{}?channel=UnknownWidgetXYZ", web::GUIDE_SENSOR))
        .await
        .assert_status(404);

    Ok(())
}

#[laravel::test(app = test_app)]
async fn vehicle_build_profile_scd2_and_baseline_comparison_flow(
    app: Application,
) -> laravel::Result<()> {
    // 1. Create a vehicle and extract its public_id from /vehicles.
    app.post(web::VEHICLES)
        .form([
            ("name", "Track Turbo"),
            ("year", "2020"),
            ("make", "Subaru"),
            ("model", "WRX"),
            ("protocol", "obd2"),
        ])
        .await
        .assert_redirect();

    let list_html = app.get(web::VEHICLES).await.assert_ok().text();
    let vehicle_id = list_html
        .split("/vehicles/")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .unwrap_or("");
    assert!(public_id::is_valid(vehicle_id));

    // 2. Visit GET /vehicles/{id} and apply a one-click Archetype Preset.
    let show_url = format!("/vehicles/{vehicle_id}");
    app.get(&show_url)
        .await
        .assert_ok()
        .assert_see("One-Click Build Presets")
        .assert_see("Modified Turbo E85 Ethanol");

    let profile_url = format!("/vehicles/{vehicle_id}/profile");
    app.post(&profile_url)
        .form([("preset_key", "archetype/stock-turbo-gdi")])
        .await
        .assert_redirect();

    // 3. Save a second custom SCD Type 2 revision; verify both Active and Superseded appear.
    app.post(&profile_url)
        .form([
            ("label", "Stage 2 E85"),
            ("fuel_type", "e85"),
            ("induction_type", "turbo"),
            ("fueling_architecture", "pfi"),
            ("target_boost_gauge_kpa", "160"),
            ("target_wot_lambda", "0.78"),
            ("target_frp_idle_kpa", "300"),
            ("thermostat_open_c", "82"),
            ("redline_rpm", "7200"),
        ])
        .await
        .assert_redirect();

    let after_html = app.get(&show_url).await.assert_ok().text();
    assert!(after_html.contains("Stage 2 E85"));
    assert!(after_html.contains("Active"));
    assert!(after_html.contains("Superseded"));

    // 4. Upload two recordings assigned to this vehicle via /sessions.
    let csv_base = "Time (s),Fuel System Status,Engine RPM (rpm),Intake MAP (kPa),Short Term Fuel Trim (%),Long Term Fuel Trim (%),Engine Coolant Temp (C),Control Module Voltage (V)\n\
0,CL,1800,45,0.5,0.5,90,14.1\n\
5,CL,1800,45,0.5,0.5,90,14.1\n\
10,CL,1800,45,0.5,0.5,90,14.1\n\
15,CL,1800,45,0.5,0.5,90,14.1\n";
    let resp1 = app
        .post(web::SESSIONS)
        .attach(
            "recording",
            Attachment::from_data(csv_base.as_bytes().to_vec(), "healthy.csv"),
        )
        .form([("title", "Healthy Baseline"), ("vehicle_id", vehicle_id)])
        .await;
    resp1.assert_redirect();
    let loc1 = resp1.header("location").unwrap_or("");
    let base_sid = loc1.trim_start_matches("/sessions/");
    assert!(public_id::is_valid(base_sid));

    let csv_drift = "Time (s),Fuel System Status,Engine RPM (rpm),Intake MAP (kPa),Short Term Fuel Trim (%),Long Term Fuel Trim (%),Engine Coolant Temp (C),Control Module Voltage (V)\n\
0,CL,1800,45,4.0,7.0,98,13.2\n\
5,CL,1800,45,4.0,7.0,98,13.2\n\
10,CL,1800,45,4.0,7.0,98,13.2\n\
15,CL,1800,45,4.0,7.0,98,13.2\n";
    let resp2 = app
        .post(web::SESSIONS)
        .attach(
            "recording",
            Attachment::from_data(csv_drift.as_bytes().to_vec(), "drifted.csv"),
        )
        .form([("title", "Drifted Pull"), ("vehicle_id", vehicle_id)])
        .await;
    resp2.assert_redirect();
    let loc2 = resp2.header("location").unwrap_or("");
    let cur_sid = loc2.trim_start_matches("/sessions/");
    assert!(public_id::is_valid(cur_sid));

    // 5. Pin the healthy recording as the vehicle's Known-Good Baseline.
    app.post(format!("/sessions/{base_sid}/baseline"))
        .form([("override_reason", "")])
        .await
        .assert_redirect();

    // 6. Compare the drifted recording against the pinned Known-Good Baseline.
    app.get(format!(
        "/sessions/{cur_sid}/compare-baseline?register=plain"
    ))
    .await
    .assert_ok()
    .assert_see("Compare to Known-Good Baseline")
    .assert_see("Healthy Baseline")
    .assert_see("Closed-loop fuel balance");

    Ok(())
}

#[laravel::test(app = test_app)]
async fn settings_plugins_dashboard_encrypts_api_keys_at_rest_and_gates_enable(
    app: Application,
) -> laravel::Result<()> {
    // 1. /settings renders Plugins Dashboard with Zero-Key and API Key Required badges.
    app.get(web::SETTINGS)
        .await
        .assert_ok()
        .assert_see("Plugins Dashboard")
        .assert_see("Zero-Key")
        .assert_see("API Key Required");

    // 2. Enabling a key-required plugin without a key is rejected (422).
    app.post("/settings/plugins/auto-dev-vin/toggle")
        .await
        .assert_status(422);

    // 3. Save an API key -> stored AEAD encrypted at rest, never echoed in HTML.
    let secret = "demo-plugin-token-9988";
    app.post("/settings/plugins/auto-dev-vin/secret")
        .form([("config_key", "api_key"), ("secret_value", secret)])
        .await
        .assert_redirect();

    let html = app.get(web::SETTINGS).await.assert_ok().text();
    assert!(html.contains("Key Saved (••••9988)"));
    assert!(
        !html.contains(secret),
        "plaintext API key must never appear in rendered HTML"
    );

    // Verify decryption round-trip via vault helper.
    let decrypted =
        veda_web::plugins::load_decrypted_plugin_secret("auto-dev-vin", "api_key").await?;
    assert_eq!(decrypted.as_deref(), Some(secret));

    // 4. Now enabling auto-dev-vin succeeds.
    app.post("/settings/plugins/auto-dev-vin/toggle")
        .await
        .assert_redirect();

    // 5. Clearing the key removes the secret and disables the plugin.
    app.post("/settings/plugins/auto-dev-vin/secret/clear")
        .form([("config_key", "api_key")])
        .await
        .assert_redirect();

    let cleared =
        veda_web::plugins::load_decrypted_plugin_secret("auto-dev-vin", "api_key").await?;
    assert_eq!(cleared, None);
    app.get(web::SETTINGS)
        .await
        .assert_ok()
        .assert_see("API Key Required");

    Ok(())
}

#[laravel::test(app = test_app)]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end BYOP Tier-1 Data Pack upload, SHA-256 check, vehicle spec apply, OEM DTC suggest, and uninstall"
)]
async fn tier1_byop_data_pack_install_vehicle_spec_and_oem_dtc_flow(
    app: Application,
) -> laravel::Result<()> {
    let pack_toml = r#"
[manifest]
id = "community-gdi-pack"
name = "Community Turbo GDI Pack"
version = "1.1.0"
tier = "data_pack"
targets = ["web", "cli", "tui", "mcp"]
description = "Verified factory specs and OEM DTCs."

[[vehicle_specs]]
key = "rs-23-gdi"
name = "2.3L Turbo GDI Factory Spec"
summary = "Peak 160 kPa gauge boost, 6800 RPM redline."
fuel_type = "gasoline"
induction_type = "turbo"
fueling_architecture = "gdi"
target_boost_gauge_kpa = 160.0
target_cruise_lambda = 1.00
target_wot_lambda = 0.81
target_frp_idle_kpa = 4500.0
redline_rpm = 6800
thermostat_open_c = 90.0

[[oem_dtcs]]
code = "P1450"
make = "Example"
title_plain = "Fuel tank vacuum cannot bleed down"
title_technical = "Unable to Bleed Up Fuel Tank Vacuum"
summary_plain = "Check fuel vapor purge valve."
summary_technical = "Inspect EVAP purge solenoid."
"#;
    let valid_sha = veda_core::data_pack::data_pack_sha256(pack_toml.as_bytes());

    // 1. Wrong SHA-256 checksum is rejected (422).
    app.post(web::SETTINGS_PLUGIN_INSTALL_PACK)
        .attach(
            "pack_file",
            Attachment::from_data(pack_toml.as_bytes().to_vec(), "pack.toml"),
        )
        .form([(
            "expected_sha256",
            "0000000000000000000000000000000000000000000000000000000000000000",
        )])
        .await
        .assert_status(422);

    // 2. Valid upload + matching SHA-256 installs and enables the pack.
    app.post(web::SETTINGS_PLUGIN_INSTALL_PACK)
        .attach(
            "pack_file",
            Attachment::from_data(pack_toml.as_bytes().to_vec(), "pack.toml"),
        )
        .form([("expected_sha256", valid_sha.as_str())])
        .await
        .assert_redirect();

    app.get(web::SETTINGS)
        .await
        .assert_ok()
        .assert_see("Community Turbo GDI Pack")
        .assert_see("Vehicle specs: 1")
        .assert_see("OEM codes: 1");

    // 3. Vehicle spec appears on /vehicles/{id} and applies in one click.
    app.post(web::VEHICLES)
        .form([("name", "Pack Test Car"), ("protocol", "obd2")])
        .await
        .assert_redirect();
    let list_html = app.get(web::VEHICLES).await.assert_ok().text();
    let vehicle_id = list_html
        .split("/vehicles/")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .unwrap_or("");
    assert!(public_id::is_valid(vehicle_id));

    let show_url = format!("/vehicles/{vehicle_id}");
    app.get(&show_url)
        .await
        .assert_ok()
        .assert_see("Installed Data Pack Specs")
        .assert_see("2.3L Turbo GDI Factory Spec");

    app.post(format!("/vehicles/{vehicle_id}/profile"))
        .form([("preset_key", "community-gdi-pack/rs-23-gdi")])
        .await
        .assert_redirect();

    app.get(&show_url)
        .await
        .assert_ok()
        .assert_see("2.3L Turbo GDI Factory Spec")
        .assert_see("6800");

    // 4. OEM DTC P1450 merges into /dtc/suggest autocomplete.
    let suggest: serde_json::Value = app
        .get(format!("{}?q=P1450", web::DTC_SUGGEST))
        .await
        .assert_ok()
        .json();
    assert!(
        suggest
            .get("items")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|items| items
                .iter()
                .any(|item| item.get("code").and_then(serde_json::Value::as_str) == Some("P1450")))
    );

    // 5. Uninstalling removes the BYOP pack cleanly.
    app.post("/settings/plugins/community-gdi-pack/uninstall")
        .await
        .assert_redirect();
    let after_html = app.get(web::SETTINGS).await.assert_ok().text();
    assert!(!after_html.contains("Community Turbo GDI Pack"));

    Ok(())
}

#[laravel::test(app = test_app)]
async fn tier2_byop_wasm_plugin_install_and_live_vin_enrich_flow(
    app: Application,
) -> laravel::Result<()> {
    let wasm_bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("examples")
            .join("wasm-plugins")
            .join("foobar-vin-enricher")
            .join("foobar-vin-enricher.wasm"),
    )?;
    let valid_sha = veda_core::data_pack::data_pack_sha256(&wasm_bytes);

    // 1. Upload single self-contained .wasm binary with embedded veda_manifest custom section.
    app.post(web::SETTINGS_PLUGIN_INSTALL_WASM)
        .attach(
            "wasm_file",
            Attachment::from_data(wasm_bytes, "foobar-vin-enricher.wasm"),
        )
        .form([("expected_sha256", valid_sha.as_str())])
        .await
        .assert_redirect();

    app.get(web::SETTINGS)
        .await
        .assert_ok()
        .assert_see("FooBar Motors WASM VIN Enricher")
        .assert_see("Allow 3rd-Party WASM Plugins to Exceed Default Memory Cap");

    // 2. Invoke the installed WASM plugin live through the host vin_enrich hook.
    let decoded = veda_core::vin::decode_vin("WP0AF2A99KS165242");
    assert!(decoded.is_some());
    if let Some(d) = decoded {
        let enriched = veda_web::plugins::invoke_enabled_wasm_vin_enrichers(&d, false).await?;
        assert_eq!(
            enriched.as_ref().and_then(|e| e.model.as_deref()),
            Some("Baz 2.0T")
        );
    }

    // 3. Uninstall removes the WASM plugin cleanly.
    app.post("/settings/plugins/foobar-vin-enricher/uninstall")
        .await
        .assert_redirect();
    let after = app.get(web::SETTINGS).await.assert_ok().text();
    assert!(!after.contains("FooBar Motors WASM VIN Enricher"));

    Ok(())
}

#[laravel::test(app = test_app)]
async fn unified_sidebar_shell_and_right_tool_rail_endpoints(
    app: Application,
) -> laravel::Result<()> {
    app.get(web::HOME)
        .await
        .assert_ok()
        .assert_see("veda-shell")
        .assert_see("veda-left-nav")
        .assert_see("veda-tool-rail")
        .assert_see("veda-cmdk")
        .assert_see("/favicon.svg");

    app.get(web::FAVICON_SVG)
        .await
        .assert_ok()
        .assert_see("shape-rendering=\"crispEdges\"");
    app.get(web::FAVICON_PNG).await.assert_ok();

    app.get("/tools/dtc-lookup?q=P0171")
        .await
        .assert_ok()
        .assert_see("P0171");

    app.get(web::TOOLS_CALCULATORS)
        .await
        .assert_ok()
        .assert_see("Lambda and Air-Fuel Ratio")
        .assert_see("Manifold Pressure");

    app.get("/tools/quick-jump?q=Vehicles")
        .await
        .assert_ok()
        .assert_see("/vehicles")
        .assert_see("Vehicles");

    // Both sidebar tools are dogfooded Built-in plugins: enabled by default and toggleable in Settings.
    app.get(web::TOOLS_RAIL)
        .await
        .assert_ok()
        .assert_see("DTC Lookup")
        .assert_see("Unit Calculators");

    app.get(web::SETTINGS)
        .await
        .assert_ok()
        .assert_see("DTC Lookup Sidebar Tool")
        .assert_see("Automotive Unit Calculators");

    app.post("/settings/plugins/unit-calculators/toggle")
        .await
        .assert_redirect();

    let rail_after_disable = app.get(web::TOOLS_RAIL).await.assert_ok().text();
    assert!(rail_after_disable.contains("DTC Lookup"));
    assert!(!rail_after_disable.contains("Unit Calculators"));

    app.post("/settings/plugins/unit-calculators/toggle")
        .await
        .assert_redirect();
    app.get(web::TOOLS_RAIL)
        .await
        .assert_ok()
        .assert_see("Unit Calculators");

    Ok(())
}

#[laravel::test(app = test_app)]
async fn tier2_wasm_ui_plugin_sidebar_panel_action_and_full_page_flow(
    app: Application,
) -> laravel::Result<()> {
    let wasm_bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("examples")
            .join("wasm-plugins")
            .join("foobar-e85-blend")
            .join("foobar-e85-blend.wasm"),
    )?;
    let valid_sha = veda_core::data_pack::data_pack_sha256(&wasm_bytes);

    app.post(web::SETTINGS_PLUGIN_INSTALL_WASM)
        .attach(
            "wasm_file",
            Attachment::from_data(wasm_bytes, "foobar-e85-blend.wasm"),
        )
        .form([("expected_sha256", valid_sha.as_str())])
        .await
        .assert_redirect();

    app.get(web::TOOLS_RAIL)
        .await
        .assert_ok()
        .assert_see("E85 Blend")
        .assert_see("/plugins/foobar-e85-blend/panels/e85-blend");

    app.get(web::TOOLS_NAV_PLUGINS)
        .await
        .assert_ok()
        .assert_see("E85 Blend Sheet")
        .assert_see("/p/foobar-e85-blend/blend-sheet");

    app.get("/plugins/foobar-e85-blend/panels/e85-blend")
        .await
        .assert_ok()
        .assert_see("E50")
        .assert_see("Recalculate Mix");

    app.post("/plugins/foobar-e85-blend/panels/e85-blend/action")
        .form([
            ("__action_id", "recalculate"),
            ("target_e", "60"),
            ("tank_gal", "15"),
            ("pump_gas", "e10"),
        ])
        .await
        .assert_ok()
        .assert_see("E60")
        .assert_see("10.00")
        .assert_see("5.00");

    app.get("/p/foobar-e85-blend/blend-sheet")
        .await
        .assert_ok()
        .assert_see("veda-shell")
        .assert_see("FooBar E85 Blend Advisor")
        .assert_see("E85 Blend Advisor");

    app.post("/settings/plugins/foobar-e85-blend/uninstall")
        .await
        .assert_redirect();

    let rail_after = app.get(web::TOOLS_RAIL).await.assert_ok().text();
    assert!(!rail_after.contains("E85 Blend"));
    let nav_after = app.get(web::TOOLS_NAV_PLUGINS).await.assert_ok().text();
    assert!(!nav_after.contains("E85 Blend Sheet"));

    Ok(())
}
