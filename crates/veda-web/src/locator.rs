#![forbid(unsafe_code)]

//! Handlers and plugin API endpoints for the built-in Engine and Wiring Locator.
//!
//! Serves deterministic suspect plans, declarative 3D archetype specifications,
//! modular ES-module frontend assets, the compact zero-WebGL session drawer,
//! and the full-page matte Floating Islands workbench.

use std::convert::Infallible;
use std::time::Duration;

use axum::Json;
use axum::response::sse::{Event, KeepAlive, Sse};
use laravel::axum::extract::{Path as RoutePath, Query};
use laravel::axum::http::{HeaderValue, header};
use laravel::http::{IntoResponse, Response, StatusCode};
use laravel::view::{data, view};
use serde::{Deserialize, Serialize};
use veda_core::dtc::parse_dtc;
use veda_core::health::evaluate_first_look_health;
use veda_core::locator::{
    EngineArchetype, FaultModelSpec, LocatorDirective, PinoutRowSpec, RankedLocatorPlan,
    archetype_scene_spec, infer_archetype, rank_suspects, select_and_apply_data_pack,
    validate_directive,
};
use veda_core::schematics::{
    SchematicDiagram, find_schematic, render_svg, schematic_for_node, schematic_summaries,
};

use crate::handlers::load_session_and_analysis;
use crate::plugins::{is_plugin_enabled, load_enabled_data_packs};
use crate::realtime::{
    LocatorDirectiveEvent, publish_locator_directives, subscribe_locator_directives,
};
use crate::routes::views;

const THREE_JS_GZ: &[u8] = include_bytes!("../resources/assets/vendor/three.module.min.js.gz");

const MOD_MODELS: &str = include_str!("../resources/assets/locator/models/locator-models.js");
const MOD_API_BROKER: &str =
    include_str!("../resources/assets/locator/brokers/locator-api-broker.js");
const MOD_REALTIME_BROKER: &str =
    include_str!("../resources/assets/locator/brokers/realtime-stream-broker.js");
const MOD_SCENE_BROKER: &str = include_str!("../resources/assets/locator/brokers/scene-broker.js");
const MOD_SCHEMATIC_BROKER: &str =
    include_str!("../resources/assets/locator/brokers/schematic-dom-broker.js");
const MOD_CAMERA_SVC: &str =
    include_str!("../resources/assets/locator/services/foundations/camera-focus-service.js");
const MOD_SMOKE_SVC: &str =
    include_str!("../resources/assets/locator/services/foundations/smoke-test-service.js");
const MOD_FAULT_SVC: &str =
    include_str!("../resources/assets/locator/services/foundations/fault-sim-service.js");
const MOD_ORCHESTRATION_SVC: &str = include_str!(
    "../resources/assets/locator/services/orchestrations/locator-orchestration-service.js"
);
const MOD_VIEW_EXPOSER: &str =
    include_str!("../resources/assets/locator/exposers/workbench-view-exposer.js");
const MOD_MAIN: &str = include_str!("../resources/assets/locator/main.js");

/// Query parameters accepted by `GET /p/engine-locator/workbench` and the plan API.
#[derive(Debug, Default, Deserialize)]
pub struct LocatorWorkbenchQuery {
    /// Optional session public ID used to rank suspects from live telemetry.
    #[serde(default)]
    pub session: Option<String>,
    /// Optional engine archetype slug override.
    #[serde(default)]
    pub archetype: Option<String>,
    /// Optional initial component node ID to focus.
    #[serde(default)]
    pub focus: Option<String>,
    /// Optional Tier-1 Data Pack plugin slug override (`"none"` disables auto-match).
    #[serde(default)]
    pub pack: Option<String>,
    /// Optional initial wizard step (`1..=5`) for multi-step plugin pages.
    #[serde(default)]
    pub step: Option<u64>,
}

/// Query parameters accepted by `GET /tools/engine-locator/panel`.
#[derive(Debug, Default, Deserialize)]
pub struct LocatorPanelQuery {
    /// Optional session public ID for the compact Right Tool Rail drawer.
    #[serde(default)]
    pub session: Option<String>,
}

/// Serves the vendored pre-compressed Three.js ES module asset.
pub async fn asset_three_js() -> laravel::axum::response::Response {
    let mut response =
        laravel::axum::response::Response::new(laravel::axum::body::Body::from(THREE_JS_GZ));
    let _ = response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/javascript; charset=utf-8"),
    );
    let _ = response
        .headers_mut()
        .insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    let _ = response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=31536000, immutable"),
    );
    response
}

#[derive(Serialize)]
struct SchematicApiPayload {
    diagram: SchematicDiagram,
    svg_plain: String,
    svg_technical: String,
    pinouts: Vec<PinoutRowSpec>,
    fault_models: Vec<FaultModelSpec>,
}

/// Lists all clean-room 2D schematic summaries for the locator dropdown.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if checking plugin state fails.
pub async fn api_locator_schematics() -> laravel::Result<laravel::axum::response::Response> {
    if !is_plugin_enabled("engine-locator").await? {
        let mut resp = laravel::axum::response::Response::new(laravel::axum::body::Body::from(
            r#"{"error":"engine-locator plugin is disabled"}"#,
        ));
        *resp.status_mut() = laravel::axum::http::StatusCode::FORBIDDEN;
        let _ = resp.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json; charset=utf-8"),
        );
        return Ok(resp);
    }

    let body = serde_json::to_string(&schematic_summaries()).unwrap_or_else(|_| "[]".to_owned());
    let mut resp = laravel::axum::response::Response::new(laravel::axum::body::Body::from(body));
    let _ = resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    let _ = resp
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    Ok(resp)
}

/// Returns one pure-Rust rendered 2D schematic with pinouts and fault models.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if checking plugin state fails.
pub async fn api_locator_schematic(
    RoutePath(slug): RoutePath<String>,
) -> laravel::Result<laravel::axum::response::Response> {
    if !is_plugin_enabled("engine-locator").await? {
        let mut resp = laravel::axum::response::Response::new(laravel::axum::body::Body::from(
            r#"{"error":"engine-locator plugin is disabled"}"#,
        ));
        *resp.status_mut() = laravel::axum::http::StatusCode::FORBIDDEN;
        let _ = resp.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json; charset=utf-8"),
        );
        return Ok(resp);
    }

    let diagram = find_schematic(&slug).unwrap_or_else(|| schematic_for_node(&slug));
    let svg_plain = render_svg(&diagram, false);
    let svg_technical = render_svg(&diagram, true);

    let pinouts: Vec<PinoutRowSpec> = diagram
        .pins
        .iter()
        .map(|pin| {
            let wire = diagram.wires.iter().find(|w| w.id == pin.wire_id);
            let (wire_color, swatch_color) = wire.map_or_else(
                || ("Slate".to_owned(), "#8b909d".to_owned()),
                |w| (w.wire_color.clone(), w.role.hex_color().to_owned()),
            );
            PinoutRowSpec {
                wire_id: pin.wire_id.clone(),
                pin_number: pin.number.clone(),
                circuit_plain: pin.label_plain.clone(),
                circuit_technical: pin.label_technical.clone(),
                wire_color,
                swatch_color,
                live_label: pin.koer_expected.clone(),
                node_id: None,
                connector_id: None,
                notes: None,
            }
        })
        .collect();

    let fault_models: Vec<FaultModelSpec> = diagram
        .fault_outcomes
        .iter()
        .map(|f| FaultModelSpec {
            key: f.key.clone(),
            label_plain: f.label_plain.clone(),
            label_technical: f.label_technical.clone(),
            status_label: f.status_label.clone(),
            status_code: f.status_code.clone(),
            badge: f.badge.clone(),
            guidance_plain: f.guidance_plain.clone(),
            guidance_technical: f.guidance_technical.clone(),
            highlighted_wire_id: f.highlighted_wire_id.clone(),
            scope_mode: f.scope_mode.clone(),
        })
        .collect();

    let payload = SchematicApiPayload {
        diagram,
        svg_plain,
        svg_technical,
        pinouts,
        fault_models,
    };
    let body = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_owned());

    let mut resp = laravel::axum::response::Response::new(laravel::axum::body::Body::from(body));
    let _ = resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    let _ = resp
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    Ok(resp)
}

/// Serves one embedded ES module file under `/assets/locator/{*path}`.
pub async fn asset_locator_module(
    RoutePath(rel_path): RoutePath<String>,
) -> laravel::axum::response::Response {
    let normalized = rel_path.trim_start_matches('/');
    let content = match normalized {
        "models/locator-models.js" => Some(MOD_MODELS),
        "brokers/locator-api-broker.js" => Some(MOD_API_BROKER),
        "brokers/realtime-stream-broker.js" => Some(MOD_REALTIME_BROKER),
        "brokers/scene-broker.js" => Some(MOD_SCENE_BROKER),
        "brokers/schematic-dom-broker.js" => Some(MOD_SCHEMATIC_BROKER),
        "services/foundations/camera-focus-service.js" => Some(MOD_CAMERA_SVC),
        "services/foundations/smoke-test-service.js" => Some(MOD_SMOKE_SVC),
        "services/foundations/fault-sim-service.js" => Some(MOD_FAULT_SVC),
        "services/orchestrations/locator-orchestration-service.js" => Some(MOD_ORCHESTRATION_SVC),
        "exposers/workbench-view-exposer.js" => Some(MOD_VIEW_EXPOSER),
        "main.js" => Some(MOD_MAIN),
        _ => None,
    };

    let Some(js) = content else {
        let mut resp = laravel::axum::response::Response::new(laravel::axum::body::Body::from(
            "Locator module not found.",
        ));
        *resp.status_mut() = laravel::axum::http::StatusCode::NOT_FOUND;
        return resp;
    };

    let mut response = laravel::axum::response::Response::new(laravel::axum::body::Body::from(js));
    let _ = response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/javascript; charset=utf-8"),
    );
    let _ = response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=31536000, immutable"),
    );
    response
}

struct ResolvedLocator {
    plan: RankedLocatorPlan,
    session_id: Option<String>,
    session_title: Option<String>,
    available_packs: Vec<(String, String)>,
}

async fn resolve_plan(
    session_public_id: Option<&str>,
    archetype_slug: Option<&str>,
    pack_id: Option<&str>,
) -> laravel::Result<Result<ResolvedLocator, String>> {
    let packs = load_enabled_data_packs().await?;
    let available_packs: Vec<(String, String)> = packs
        .iter()
        .filter(|p| p.has_locator_data())
        .map(|p| (p.manifest.id.clone(), p.manifest.name.clone()))
        .collect();

    if let Some(pid) = session_public_id.map(str::trim).filter(|s| !s.is_empty())
        && let Ok((row, session, analysis)) = load_session_and_analysis(pid).await
    {
        let inferred = infer_archetype(None, Some(&row.title));
        let archetype = archetype_slug
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or(inferred, EngineArchetype::from_slug);
        let health = evaluate_first_look_health(&session, &analysis);
        let dtcs: Vec<_> = session
            .faults()
            .iter()
            .filter_map(|f| parse_dtc(f.code()))
            .collect();
        let mut plan = rank_suspects(archetype, Some(&analysis), &health, &dtcs);
        plan.metrics.session_label = Some(row.title.clone());
        if let Err(err) = select_and_apply_data_pack(&mut plan, &packs, pack_id, Some(&row.title)) {
            return Ok(Err(err));
        }
        return Ok(Ok(ResolvedLocator {
            plan,
            session_id: Some(row.public_id),
            session_title: Some(row.title),
            available_packs,
        }));
    }

    let archetype = archetype_slug
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or(EngineArchetype::Inline4Na, EngineArchetype::from_slug);
    let mut plan = rank_suspects(archetype, None, &[], &[]);
    if let Err(err) = select_and_apply_data_pack(&mut plan, &packs, pack_id, None) {
        return Ok(Err(err));
    }
    Ok(Ok(ResolvedLocator {
        plan,
        session_id: None,
        session_title: None,
        available_packs,
    }))
}

/// Returns the declarative 3D scene specification JSON for one engine archetype.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if checking plugin state fails.
pub async fn api_locator_archetype(
    RoutePath(slug): RoutePath<String>,
) -> laravel::Result<laravel::axum::response::Response> {
    if !is_plugin_enabled("engine-locator").await? {
        let mut resp = laravel::axum::response::Response::new(laravel::axum::body::Body::from(
            r#"{"error":"engine-locator plugin is disabled"}"#,
        ));
        *resp.status_mut() = laravel::axum::http::StatusCode::FORBIDDEN;
        let _ = resp.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json; charset=utf-8"),
        );
        return Ok(resp);
    }

    let archetype = EngineArchetype::from_slug(&slug);
    let spec = archetype_scene_spec(archetype);
    let body = serde_json::to_string(&spec).unwrap_or_else(|_| "{}".to_owned());

    let mut resp = laravel::axum::response::Response::new(laravel::axum::body::Body::from(body));
    let _ = resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    let _ = resp
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    Ok(resp)
}

/// Returns the deterministic [`RankedLocatorPlan`] JSON for an optional session and archetype.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if checking plugin state or loading session data fails.
pub async fn api_locator_plan(
    Query(query): Query<LocatorWorkbenchQuery>,
) -> laravel::Result<laravel::axum::response::Response> {
    if !is_plugin_enabled("engine-locator").await? {
        let mut resp = laravel::axum::response::Response::new(laravel::axum::body::Body::from(
            r#"{"error":"engine-locator plugin is disabled"}"#,
        ));
        *resp.status_mut() = laravel::axum::http::StatusCode::FORBIDDEN;
        let _ = resp.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json; charset=utf-8"),
        );
        return Ok(resp);
    }

    let resolved = match resolve_plan(
        query.session.as_deref(),
        query.archetype.as_deref(),
        query.pack.as_deref(),
    )
    .await?
    {
        Ok(r) => r,
        Err(err) => {
            let body = serde_json::json!({ "error": err }).to_string();
            return Ok(json_response(
                laravel::axum::http::StatusCode::BAD_REQUEST,
                &body,
            ));
        }
    };
    let body = serde_json::to_string(&resolved.plan).unwrap_or_else(|_| "{}".to_owned());

    let mut resp = laravel::axum::response::Response::new(laravel::axum::body::Body::from(body));
    let _ = resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    let _ = resp
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(resp)
}

/// Renders the full-page Engine and Wiring Locator workbench.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if checking plugin state or loading session data fails.
pub async fn locator_workbench_page(query: LocatorWorkbenchQuery) -> laravel::Result<Response> {
    if !is_plugin_enabled("engine-locator").await? {
        return Ok((
            StatusCode::FORBIDDEN,
            "Engine and Wiring Locator is disabled. Enable it in Settings -> Plugins.",
        )
            .into_response());
    }

    let resolved = match resolve_plan(
        query.session.as_deref(),
        query.archetype.as_deref(),
        query.pack.as_deref(),
    )
    .await?
    {
        Ok(r) => r,
        Err(err) => return Ok((StatusCode::BAD_REQUEST, err).into_response()),
    };
    let ResolvedLocator {
        plan,
        session_id,
        session_title,
        available_packs,
    } = resolved;
    let active_pack_id = if query.pack.as_deref().map(str::trim) == Some("none") {
        "none".to_owned()
    } else {
        plan.active_pack
            .as_ref()
            .map(|p| p.id.clone())
            .unwrap_or_default()
    };

    let initial_focus = query
        .focus
        .filter(|f| plan.nodes.iter().any(|n| n.id == *f))
        .or_else(|| plan.suspects.first().map(|s| s.node_id.clone()))
        .unwrap_or_else(|| "intake-boot".to_owned());

    let archetypes: Vec<(&'static str, &'static str, &'static str)> = EngineArchetype::all()
        .into_iter()
        .map(|a| (a.slug(), a.label_plain(), a.label_technical()))
        .collect();

    Ok(view(
        views::LOCATOR_WORKBENCH,
        data! {
            plan => plan,
            initial_focus => initial_focus,
            session_id => session_id.unwrap_or_default(),
            session_title => session_title.unwrap_or_default(),
            archetypes => archetypes,
            active_archetype => plan.archetype.slug(),
            available_packs => available_packs,
            active_pack_id => active_pack_id
        },
    )
    .into_response())
}

/// Renders the compact zero-WebGL Right Tool Rail drawer for a session.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if checking plugin state or loading session data fails.
pub async fn tools_engine_locator_panel(
    Query(query): Query<LocatorPanelQuery>,
) -> laravel::Result<Response> {
    if !is_plugin_enabled("engine-locator").await? {
        return Ok((
            StatusCode::FORBIDDEN,
            "Engine and Wiring Locator is disabled. Enable it in Settings -> Plugins.",
        )
            .into_response());
    }

    let Ok(resolved) = resolve_plan(query.session.as_deref(), None, None).await? else {
        return Ok((StatusCode::BAD_REQUEST, "Invalid Data Pack selection.").into_response());
    };
    let ResolvedLocator {
        plan,
        session_id,
        session_title,
        ..
    } = resolved;
    let top_suspects: Vec<_> = plan.suspects.iter().take(3).cloned().collect();
    let workbench_href = if let Some(pid) = session_id.as_deref() {
        format!("/p/engine-locator/workbench?session={pid}")
    } else {
        "/p/engine-locator/workbench".to_owned()
    };

    Ok(view(
        views::TOOLS_ENGINE_LOCATOR_PANEL,
        data! {
            plan => plan,
            top_suspects => top_suspects,
            session_id => session_id.unwrap_or_default(),
            session_title => session_title.unwrap_or_default(),
            workbench_href => workbench_href
        },
    )
    .into_response())
}

/// Incoming validated directive batch payload for `POST /api/v1/plugins/engine-locator/directives`.
#[derive(Debug, Deserialize)]
pub struct LocatorDirectivesInput {
    /// Optional target session public ID.
    #[serde(default)]
    pub session_id: Option<String>,
    /// Optional archetype slug used for validation.
    #[serde(default)]
    pub archetype: Option<String>,
    /// Ordered list of UI directives to validate and broadcast.
    pub directives: Vec<LocatorDirective>,
    /// Optional short agent note shown in the workbench pill.
    #[serde(default)]
    pub note: Option<String>,
    /// Optional origin label such as `mcp` or `chat`.
    #[serde(default)]
    pub source: Option<String>,
}

/// Streams live validated locator directives to connected browser clients over SSE.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if checking plugin state fails.
pub async fn api_locator_events(
    Query(query): Query<LocatorPanelQuery>,
) -> laravel::Result<laravel::axum::response::Response> {
    if !is_plugin_enabled("engine-locator").await? {
        let mut resp = laravel::axum::response::Response::new(laravel::axum::body::Body::from(
            r#"{"error":"engine-locator plugin is disabled"}"#,
        ));
        *resp.status_mut() = laravel::axum::http::StatusCode::FORBIDDEN;
        let _ = resp.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json; charset=utf-8"),
        );
        return Ok(resp);
    }

    let filter_session = query
        .session
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let mut rx = subscribe_locator_directives();

    let stream = async_stream::stream! {
        while let Ok(evt) = rx.recv().await {
            let matches = match (&filter_session, &evt.session_id) {
                (Some(wanted), Some(target)) => wanted == target,
                (_, None) | (None, Some(_)) => true,
            };
            if !matches {
                continue;
            }
            if let Ok(payload) = serde_json::to_string(&evt) {
                yield Ok::<Event, Infallible>(Event::default().event("directive").data(payload));
            }
        }
    };

    let sse = Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keep-alive"),
    );
    Ok(axum::response::IntoResponse::into_response(sse))
}

/// Validates and broadcasts a batch of [`LocatorDirective`] commands to SSE clients.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if checking plugin state fails.
pub async fn api_locator_directives(
    Json(input): Json<LocatorDirectivesInput>,
) -> laravel::Result<laravel::axum::response::Response> {
    if !is_plugin_enabled("engine-locator").await? {
        return Ok(json_response(
            laravel::axum::http::StatusCode::FORBIDDEN,
            r#"{"error":"engine-locator plugin is disabled"}"#,
        ));
    }
    if input.directives.is_empty() {
        return Ok(json_response(
            laravel::axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            r#"{"error":"directives array must not be empty"}"#,
        ));
    }

    let archetype = input
        .archetype
        .as_deref()
        .map_or(EngineArchetype::Inline4Na, EngineArchetype::from_slug);
    let plan = rank_suspects(archetype, None, &[], &[]);
    for d in &input.directives {
        if let Err(err) = validate_directive(d, &plan) {
            let body = serde_json::json!({ "error": err }).to_string();
            return Ok(json_response(
                laravel::axum::http::StatusCode::UNPROCESSABLE_ENTITY,
                &body,
            ));
        }
    }

    let directive_count = input.directives.len();
    let delivered_count = publish_locator_directives(LocatorDirectiveEvent {
        session_id: input
            .session_id
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty()),
        directives: input.directives,
        note: input.note,
        source: input.source.unwrap_or_else(|| "mcp".to_owned()),
    });

    let body = serde_json::json!({
        "accepted": true,
        "directive_count": directive_count,
        "delivered_count": delivered_count
    })
    .to_string();
    Ok(json_response(laravel::axum::http::StatusCode::OK, &body))
}

fn json_response(
    status: laravel::axum::http::StatusCode,
    body: &str,
) -> laravel::axum::response::Response {
    let mut resp =
        laravel::axum::response::Response::new(laravel::axum::body::Body::from(body.to_owned()));
    *resp.status_mut() = status;
    let _ = resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    resp
}
