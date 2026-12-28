#![forbid(unsafe_code)]

//! Headless Laravel Rust integration tests for `veda-web`.
//!
//! Covers SQLite migrations with `PRAGMA foreign_keys = ON`, hypermedia vehicle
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

    let event = ws_rx.try_recv().ok();
    assert!(
        event
            .as_ref()
            .is_some_and(|e| e.session_id == session_id && e.share_token == share_token),
        "expected live report broadcast event"
    );

    app.get(format!("/reports/{share_token}"))
        .await
        .assert_ok()
        .assert_see("Guardrails pass")
        .assert_see("Service soon")
        .assert_see("Copy link")
        .assert_see("Verified baseline sensor anchor");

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

    app.get("/reports/nonexistent-token-0000")
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test(app = test_app)]
async fn binary_inspector_playground_and_session_inspection_work(
    app: Application,
) -> laravel::Result<()> {
    app.get("/inspector")
        .await
        .assert_ok()
        .assert_see("Binary Inspector")
        .assert_see("Live Validator")
        .assert_see("Structured Builder");

    let corrupt = app.get("/inspector/preset/corrupt").await;
    corrupt.assert_ok();
    let corrupt_json = corrupt.json();
    assert_eq!(corrupt_json["report"]["valid"].as_bool(), Some(false));
    assert!(
        corrupt_json["report"]["diagnostics"]
            .as_array()
            .is_some_and(|arr| !arr.is_empty())
    );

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
    let synth: serde_json::Value = app.get("/inspector/fault/P0171").await.assert_ok().json();
    let draft = synth.get("draft").cloned();
    assert!(draft.is_some());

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

    app.post(format!("/sessions/{base_sid}/baseline"))
        .form([("override_reason", "")])
        .await
        .assert_redirect();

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
    app.get(web::SETTINGS)
        .await
        .assert_ok()
        .assert_see("Plugins")
        .assert_see("Key Required");

    app.post("/settings/plugins/auto-dev-vin/toggle")
        .await
        .assert_status(422);

    let secret = "demo-plugin-token-9988";
    app.post("/settings/plugins/auto-dev-vin/secret")
        .form([("config_key", "api_key"), ("secret_value", secret)])
        .await
        .assert_redirect();

    let html = app
        .get("/settings/plugins/auto-dev-vin/panel?surface=settings")
        .await
        .assert_ok()
        .text();
    assert!(html.contains("••••9988"));
    assert!(
        !html.contains(secret),
        "plaintext API key must never appear in rendered HTML"
    );

    let decrypted =
        veda_web::plugins::load_decrypted_plugin_secret("auto-dev-vin", "api_key").await?;
    assert_eq!(decrypted.as_deref(), Some(secret));

    app.post("/settings/plugins/auto-dev-vin/toggle")
        .await
        .assert_redirect();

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
        .assert_see("Key Required");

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
        .assert_see("Community Turbo GDI Pack");

    app.get("/settings/plugins/community-gdi-pack/panel?surface=settings")
        .await
        .assert_ok()
        .assert_see("Vehicle specs: 1")
        .assert_see("OEM codes: 1");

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

    let decoded = veda_core::vin::decode_vin("WP0AF2A99KS165242");
    assert!(decoded.is_some());
    if let Some(d) = decoded {
        let enriched = veda_web::plugins::invoke_enabled_wasm_vin_enrichers(&d, false).await?;
        assert_eq!(
            enriched.as_ref().and_then(|e| e.model.as_deref()),
            Some("Baz 2.0T")
        );
    }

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

#[laravel::test(app = test_app)]
async fn builtin_engine_locator_plugin_toggle_workbench_and_session_rail_flow(
    app: Application,
) -> laravel::Result<()> {
    app.get("/p/engine-locator/workbench")
        .await
        .assert_status(403);
    app.get(web::TOOLS_ENGINE_LOCATOR_PANEL)
        .await
        .assert_status(403);
    app.get("/api/v1/plugins/engine-locator/archetypes/inline4-na")
        .await
        .assert_status(403);
    app.get(web::API_LOCATOR_PLAN).await.assert_status(403);

    app.get("/assets/locator/main.js")
        .await
        .assert_ok()
        .assert_see("LocatorApiBroker")
        .assert_see("LocatorOrchestrationService");
    app.get("/assets/locator/brokers/scene-broker.js")
        .await
        .assert_ok()
        .assert_see("SceneBroker");
    app.get("/assets/locator/does-not-exist.js")
        .await
        .assert_status(404);

    app.get(web::SETTINGS)
        .await
        .assert_ok()
        .assert_see("Engine and Wiring Locator");

    app.post("/settings/plugins/engine-locator/toggle")
        .await
        .assert_redirect();

    app.get(web::TOOLS_NAV_PLUGINS)
        .await
        .assert_ok()
        .assert_see("Engine Locator")
        .assert_see("/p/engine-locator/workbench");

    let global_rail = app.get(web::TOOLS_RAIL).await.assert_ok().text();
    assert!(!global_rail.contains("/tools/engine-locator/panel"));

    let session_rail = app
        .get("/tools/rail?session=ses_demo_123")
        .await
        .assert_ok()
        .text();
    assert!(session_rail.contains("Engine Locator"));
    assert!(session_rail.contains("/tools/engine-locator/panel?session=ses_demo_123"));

    app.get("/api/v1/plugins/engine-locator/archetypes/inline4-turbo")
        .await
        .assert_ok()
        .assert_see("intercooler")
        .assert_see("smoke_profiles");

    app.get("/api/v1/plugins/engine-locator/plan?archetype=inline4-na")
        .await
        .assert_ok()
        .assert_see("intake-boot")
        .assert_see("fault_models")
        .assert_see("\"attached\":false");

    app.get(web::API_LOCATOR_SCHEMATICS)
        .await
        .assert_ok()
        .assert_see("o2-narrowband")
        .assert_see("power-ground-tree");

    app.get("/api/v1/plugins/engine-locator/schematics/o2-narrowband")
        .await
        .assert_ok()
        .assert_see("svg_plain")
        .assert_see("wiring-svg");

    app.get(web::ASSET_THREE_JS).await.assert_ok();

    app.get("/p/engine-locator/workbench")
        .await
        .assert_ok()
        .assert_see("veda-shell")
        .assert_see("/assets/locator/main.js");

    app.get("/tools/engine-locator/panel")
        .await
        .assert_ok()
        .assert_see("Open 3D Workbench")
        .assert_see("Locate in 3D");

    Ok(())
}

#[laravel::test(app = test_app)]
async fn builtin_engine_locator_directives_and_chat_guardrails(
    app: Application,
) -> laravel::Result<()> {
    app.post(web::API_LOCATOR_DIRECTIVES)
        .json(serde_json::json!({
            "directives": [{ "op": "focus_node", "node_id": "intake-boot" }]
        }))
        .await
        .assert_status(403);

    app.post("/settings/plugins/engine-locator/toggle")
        .await
        .assert_redirect();

    app.post(web::API_LOCATOR_DIRECTIVES)
        .json(serde_json::json!({
            "archetype": "inline4-na",
            "directives": [
                { "op": "focus_node", "node_id": "intake-boot", "zoom": 1.4 }
            ],
            "note": "Focused intake boot"
        }))
        .await
        .assert_ok()
        .assert_see("\"accepted\":true");

    app.post(web::API_LOCATOR_DIRECTIVES)
        .json(serde_json::json!({
            "archetype": "inline4-na",
            "directives": [
                { "op": "focus_node", "node_id": "flux-capacitor", "zoom": 1.4 }
            ]
        }))
        .await
        .assert_status(422);

    app.get(web::TOOLS_DIAGNOSTIC_CHAT).await.assert_status(403);

    app.post("/settings/plugins/diagnostic-chat/toggle")
        .await
        .assert_redirect();

    app.get(web::TOOLS_RAIL)
        .await
        .assert_ok()
        .assert_see("Diagnostic Agent")
        .assert_see("/tools/diagnostic-chat")
        .assert_see("data-plugin-id=\"diagnostic-chat\"")
        .assert_see("data-plugin-configurable=\"true\"");

    app.get("/tools/diagnostic-chat?page=engine-locator&archetype=inline4-turbo")
        .await
        .assert_ok()
        .assert_see("Engine Locator: Inline-4 Turbo GDI Reference")
        .assert_see("toggleDrawerSettings()");

    app.post(web::TOOLS_DIAGNOSTIC_CHAT_SEND)
        .json(serde_json::json!({
            "page": "engine-locator",
            "archetype": "inline4-na",
            "message": "Where should I check first?",
            "register": "plain"
        }))
        .await
        .assert_ok()
        .assert_see("verified_badges")
        .assert_see("focus_node")
        .assert_see("unconfigured");

    Ok(())
}

#[laravel::test(app = test_app)]
async fn unified_runelite_plugin_settings_and_model_discovery(
    app: Application,
) -> laravel::Result<()> {
    app.post("/settings/plugins/diagnostic-chat/toggle")
        .await
        .assert_redirect();

    app.post("/settings/plugins/diagnostic-chat/config")
        .form([
            ("openai_base_url", "http://127.0.0.1:11434/v1"),
            ("openai_model", "qwen2.5:7b"),
        ])
        .await
        .assert_redirect();

    app.get(web::SETTINGS)
        .await
        .assert_ok()
        .assert_see("+ Install Plugin")
        .assert_see("/settings/plugins/diagnostic-chat/panel?surface=settings");

    app.get("/settings/plugins/diagnostic-chat/panel?surface=settings")
        .await
        .assert_ok()
        .assert_see("Back to Plugins")
        .assert_see("http://127.0.0.1:11434/v1")
        .assert_see("qwen2.5:7b")
        .assert_see("Detect Local")
        .assert_see("Fetch Models");

    app.get("/settings/plugins/diagnostic-chat/panel?surface=drawer")
        .await
        .assert_ok()
        .assert_see("Open All Plugins in Settings")
        .assert_see("http://127.0.0.1:11434/v1")
        .assert_see("qwen2.5:7b");

    app.post(web::TOOLS_DIAGNOSTIC_CHAT_SEND)
        .json(serde_json::json!({
            "page": "engine-locator",
            "archetype": "inline4-na",
            "message": "Where should I check first?",
            "register": "plain"
        }))
        .await
        .assert_ok()
        .assert_see("fallback_deterministic");

    app.get("/tools/diagnostic-chat/models?base_url=http://127.0.0.1:11434/v1")
        .await
        .assert_ok()
        .assert_see("http://127.0.0.1:11434/v1")
        .assert_see("models");

    app.get(web::TOOLS_DIAGNOSTIC_CHAT_DETECT_LOCAL)
        .await
        .assert_ok()
        .assert_see("harnesses");

    Ok(())
}

#[laravel::test(app = test_app)]
async fn data_pack_locator_overlay_and_provenance_badge_flow(
    app: Application,
) -> laravel::Result<()> {
    let example_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("examples")
        .join("data-packs")
        .join("inline4-turbo-gdi-reference.toml");
    let pack_bytes = std::fs::read(example_path)?;
    let sha = veda_core::data_pack::data_pack_sha256(&pack_bytes);

    app.post(web::SETTINGS_PLUGIN_INSTALL_PACK)
        .attach(
            "pack_file",
            Attachment::from_data(pack_bytes, "inline4-turbo-gdi-reference.toml"),
        )
        .form([("expected_sha256", sha.as_str())])
        .await
        .assert_redirect();

    app.get("/settings/plugins/inline4-turbo-gdi-reference/panel?surface=settings")
        .await
        .assert_ok()
        .assert_see("Locations: 2")
        .assert_see("Pinouts: 2")
        .assert_see("Smoke profiles: 1");

    app.post("/settings/plugins/engine-locator/toggle")
        .await
        .assert_redirect();

    app.get("/p/engine-locator/workbench?archetype=inline4-turbo&pack=inline4-turbo-gdi-reference")
        .await
        .assert_ok()
        .assert_see("pack-select")
        .assert_see("Pack: Inline-4 Turbo GDI Reference Pack v1.0.0");

    app.get(
        "/api/v1/plugins/engine-locator/plan?archetype=inline4-turbo&pack=inline4-turbo-gdi-reference",
    )
    .await
    .assert_ok()
    .assert_see("\"connector_id\":\"C134\"")
    .assert_see("C134-1")
    .assert_see("4.8 Ohms cold")
    .assert_see("\"pressure_psi\":14.0");

    app.get("/api/v1/plugins/engine-locator/plan?archetype=inline4-turbo&pack=does-not-exist")
        .await
        .assert_status(400);

    Ok(())
}

#[allow(clippy::too_many_lines)]
#[laravel::test(app = test_app)]
async fn kingpro_tier2_wasm_setup_wizard_and_secret_boundary_flow(
    app: Application,
) -> laravel::Result<()> {
    let wasm_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("examples")
        .join("wasm-plugins")
        .join("kingpro-setup-wizard")
        .join("kingpro-setup-wizard.wasm");
    let wasm_bytes = std::fs::read(wasm_path)?;
    let sha = veda_core::data_pack::data_pack_sha256(&wasm_bytes);

    app.post(web::SETTINGS_PLUGIN_INSTALL_WASM)
        .attach(
            "wasm_file",
            Attachment::from_data(wasm_bytes, "kingpro-setup-wizard.wasm"),
        )
        .form([("expected_sha256", sha.as_str())])
        .await
        .assert_redirect();

    // Step 1: Overview & firmware warning + signed state token.
    let step1 = app.get("/p/kingpro-setup-wizard/wizard").await;
    step1
        .assert_ok()
        .assert_see("Step 1 of 5: Overview")
        .assert_see("Important Firmware Warning")
        .assert_dont_see("Pull from Connected Android Phone");
    let state1 = extract_hidden_state(&step1.text());

    // Step 1 -> Step 2
    let step2 = app
        .post("/p/kingpro-setup-wizard/wizard/action")
        .form([("__action_id", "next_step"), ("__state", state1.as_str())])
        .await;
    step2
        .assert_ok()
        .assert_see("Step 2 of 5: Capture DiagnoseLog")
        .assert_see("veda pull --diagnoselog")
        .assert_see("btn btn-ghost")
        .assert_dont_see("Pull from Connected Android Phone");
    let state2 = extract_hidden_state(&step2.text());

    // Step 2 -> Step 3 (before import: upload & ADB pull card is visible ONLY on Step 3)
    let step3_before = app
        .post("/p/kingpro-setup-wizard/wizard/action")
        .form([("__action_id", "next_step"), ("__state", state2.as_str())])
        .await;
    step3_before
        .assert_ok()
        .assert_see("Step 3 of 5: Import DiagnoseLog")
        .assert_see("Unlock Blobs Not Imported Yet")
        .assert_see("Pull from Connected Android Phone (USB / ADB)")
        .assert_see("/plugins/kingpro-setup-wizard/pull-diagnoselog-adb");
    let state3 = extract_hidden_state(&step3_before.text());

    // Step 3 -> Step 4 (unpair phone copy)
    let step4 = app
        .post("/p/kingpro-setup-wizard/wizard/action")
        .form([("__action_id", "next_step"), ("__state", state3.as_str())])
        .await;
    step4
        .assert_ok()
        .assert_see("Step 4 of 5: Unpair Phone")
        .assert_see("Unpair From Your Phone First")
        .assert_see("value=\"\" placeholder=\"AA:BB:CC:DD:EE:FF or /dev/rfcomm0\"");
    let state4 = extract_hidden_state(&step4.text());

    // Step 4 -> Step 5 (missing-blob error state before import)
    let step5_missing = app
        .post("/p/kingpro-setup-wizard/wizard/action")
        .form([("__action_id", "next_step"), ("__state", state4.as_str())])
        .await;
    step5_missing
        .assert_ok()
        .assert_see("Step 5 of 5: Live Car Sanity Check")
        .assert_see("Missing Unlock Blobs");
    let state5 = extract_hidden_state(&step5_missing.text());

    // Back navigation Step 5 -> Step 4
    let back_to_4 = app
        .post("/p/kingpro-setup-wizard/wizard/action")
        .form([("__action_id", "prev_step"), ("__state", state5.as_str())])
        .await;
    back_to_4
        .assert_ok()
        .assert_see("Step 4 of 5: Unpair Phone");
    let state4_back = extract_hidden_state(&back_to_4.text());

    let log_text = build_synthetic_diagnoselog();

    let import_resp = app
        .post(web::KINGPRO_IMPORT_DIAGNOSELOG)
        .header("accept", "application/json")
        .attach(
            "file",
            Attachment::from_data(log_text.into_bytes(), "DiagnoseLog.txt"),
        )
        .await;
    import_resp
        .assert_ok()
        .assert_see("\"imported\":true")
        .assert_see("\"auth_token_bytes\":64")
        .assert_see("\"sw_load_bytes\":48")
        .assert_see("EOBD2V10.28");

    let import_body = import_resp.text().to_ascii_lowercase();
    assert!(
        !import_body.contains("deadbeefcafebabe"),
        "raw unlock blob secret must never appear in import JSON response"
    );

    // Navigate back to Step 3 and verify encrypted status metadata without leaking raw hex.
    let step3_after = app
        .post("/p/kingpro-setup-wizard/wizard/action")
        .form([
            ("__action_id", "prev_step"),
            ("__state", state4_back.as_str()),
        ])
        .await;
    step3_after
        .assert_ok()
        .assert_see("Unlock Blobs Stored Encrypted")
        .assert_see("64 bytes (verified)")
        .assert_see("48 bytes (verified)")
        .assert_see("EOBD2V10.28");
    let step3_html = step3_after.text().to_ascii_lowercase();
    assert!(
        !step3_html.contains("deadbeefcafebabe"),
        "raw unlock blob secret must never appear in wizard HTML"
    );

    // Jump to Step 5 and verify CAN bus selector is now unlocked.
    let step5_ready = app
        .post("/p/kingpro-setup-wizard/wizard/action")
        .form([
            ("__action_id", "goto_step_5"),
            ("__state", state4_back.as_str()),
        ])
        .await;
    step5_ready
        .assert_ok()
        .assert_see("Run Live Car Sanity Check")
        .assert_see("HS-CAN (500 kbps, pins 6 and 14)")
        .assert_see("MS-CAN (125 kbps, pins 3 and 11, Ford)");
    let step5_html = step5_ready.text().to_ascii_lowercase();
    assert!(!step5_html.contains("deadbeefcafebabe"));

    Ok(())
}

fn build_synthetic_diagnoselog() -> String {
    let mut auth_payload = vec![
        0x00_u8, 0x21, 0x18, 0x02, 0xDE, 0xAD, 0xBE, 0xEF, 0xCA, 0xFE, 0xBA, 0xBE,
    ];
    auth_payload.resize(64, 0x42);
    let mut sw_payload = vec![
        0x01_u8, 0x21, 0x17, 0x00, 0xDE, 0xAD, 0xBE, 0xEF, 0xCA, 0xFE, 0xBA, 0xBE,
    ];
    sw_payload.resize(48, 0x24);

    let auth_wire = veda_obd::kingpro::KingProFrame::tx(auth_payload)
        .encode()
        .unwrap_or_default();
    let sw_wire = veda_obd::kingpro::KingProFrame::tx(sw_payload)
        .encode()
        .unwrap_or_default();
    let spaced = |bytes: &[u8]| {
        bytes
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    format!(
        "2026-01-01 Pack=EOBD2V10.28\nTX: {}\nTX: {}\n",
        spaced(&auth_wire),
        spaced(&sw_wire),
    )
}

#[laravel::test(app = test_app)]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end live dashboard, scan, probe, replay, and stop integration flow"
)]
async fn live_dashboard_replay_start_status_and_stop_saves_session(
    app: Application,
) -> laravel::Result<()> {
    // Upload a fixture session so /live can replay it deterministically without hardware.
    let tc_bytes = fs::read(fixtures_dir().join("sample_lsx9.tc"))?;
    let uploaded = app
        .post(api_v1::SESSIONS)
        .attach(
            "recording",
            Attachment::from_data(tc_bytes, "sample_lsx9.tc"),
        )
        .await;
    uploaded.assert_status(201);
    let upload_doc: serde_json::Value = serde_json::from_str(&uploaded.text())?;
    let src_id = upload_doc["id"].as_str().unwrap_or("").to_owned();
    assert_eq!(src_id.len(), public_id::LENGTH);

    app.get(web::LIVE)
        .await
        .assert_ok()
        .assert_see("Live Telemetry")
        .assert_see("/live/events")
        .assert_see("/live/scan")
        .assert_see("Scan DTCs")
        .assert_see("Fuel Trim / Lean-Rich")
        .assert_see("Advanced: customize channels")
        .assert_see("live-filter-bar")
        .assert_see("live-event-track")
        .assert_see("live-btn-prev-event")
        .assert_see("live-raw-inspector")
        .assert_see("live-dtc-modal")
        .assert_see("live-save-modal")
        .assert_see("/live/probe")
        .assert_see("/live/save")
        .assert_see("/live/download")
        .assert_see("X-XSRF-TOKEN")
        .assert_see("DOMContentLoaded")
        .assert_see(&src_id);

    let all_series = app
        .get(format!(
            "/sessions/{src_id}/series?channels=all&max_points=200"
        ))
        .await;
    all_series.assert_ok();
    let all_series_doc: serde_json::Value = serde_json::from_str(&all_series.text())?;
    assert!(
        all_series_doc["lanes"]
            .as_array()
            .is_some_and(|lanes| !lanes.is_empty() && lanes[0]["subsystem"].is_string()),
        "expected channels=all to return numeric lanes with subsystem slugs"
    );
    assert!(all_series_doc["events"].is_array());
    assert!(all_series_doc["flagged_channel_ids"].is_array());

    let scan_resp = app
        .post(web::LIVE_SCAN)
        .json(serde_json::json!({
            "adapter": "replay",
            "target": "",
            "bus": "hs-can"
        }))
        .await;
    scan_resp.assert_ok().assert_see("recommended_presets");

    // Verify POST /live/probe rejects invalid hex and non-hardware replay cleanly with 400.
    app.post(web::LIVE_PROBE)
        .json(serde_json::json!({
            "adapter": "kingpro",
            "target": "",
            "bus": "hs-can",
            "mode": "01",
            "code": "ZZZZ"
        }))
        .await
        .assert_status(400);
    app.post(web::LIVE_PROBE)
        .json(serde_json::json!({
            "adapter": "replay",
            "target": "",
            "bus": "hs-can",
            "mode": "01",
            "code": "0C"
        }))
        .await
        .assert_status(400);

    let start_resp = app
        .post(web::LIVE_START)
        .json(serde_json::json!({
            "adapter": "replay",
            "target": src_id,
            "speed": 0.0,
            "max_frames": 3
        }))
        .await;
    start_resp.assert_ok().assert_see("\"started\"");

    // Poll GET /live/status until the instant replay worker finishes naturally (flake-free in CI).
    let mut status_doc = serde_json::Value::Null;
    for _ in 0..40 {
        let status_resp = app.get(web::LIVE_STATUS).await;
        status_resp.assert_ok();
        status_doc = serde_json::from_str(&status_resp.text())?;
        if status_doc["running"] == false {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert_eq!(status_doc["running"], false);
    assert_eq!(status_doc["frames_written"], 3);
    let saved_id = status_doc["last_session_id"].as_str().unwrap_or("");
    assert_eq!(saved_id.len(), public_id::LENGTH);

    // Calling POST /live/stop afterwards remains idempotent and returns the same saved session.
    let stop_resp = app.post(web::LIVE_STOP).await;
    stop_resp.assert_ok();
    let stop_doc: serde_json::Value = serde_json::from_str(&stop_resp.text())?;
    assert_eq!(stop_doc["status"], "stopped");
    assert_eq!(stop_doc["frames_written"], 3);
    assert_eq!(stop_doc["session_id"].as_str(), Some(saved_id));

    app.get(web::session_url(saved_id))
        .await
        .assert_ok()
        .assert_see("Live Capture (replay)");

    Ok(())
}

fn extract_hidden_state(html: &str) -> String {
    let marker = "name=\"__state\" value=\"";
    let Some(start) = html.find(marker).map(|i| i + marker.len()) else {
        return String::new();
    };
    let rest = &html[start..];
    let Some(end) = rest.find('"') else {
        return String::new();
    };
    rest[..end].replace("&quot;", "\"")
}
