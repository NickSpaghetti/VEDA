#![forbid(unsafe_code)]

//! Vehicle Build Profile (3NF SCD Type 2) and Known-Good Baseline pinning,
//! readiness verification, and baseline drift comparison handlers.

use laravel::axum::extract::{Path as RoutePath, Query};
use laravel::db::{self, FromRow, Values, col};
use laravel::http::{IntoResponse, Redirect, Request, Response, StatusCode};
use laravel::view::{View, data, view};
use serde::{Deserialize, Serialize};
use veda_core::build_profile::{
    BaselineReadiness, FuelType, FuelingArchitecture, InductionType, ProfileSource,
    VehicleBuildProfile, archetype_presets, compare_to_baseline, evaluate_baseline_readiness,
    find_archetype_preset,
};

use crate::handlers::{current_timestamp_string, load_session_and_analysis};
use crate::public_id;
use crate::routes::views;
use crate::schema::{diagnostic_sessions, vehicle_baselines, vehicle_build_profiles, vehicles};

#[derive(Debug, Clone, FromRow)]
struct VehicleDetailRow {
    id: i64,
    public_id: String,
    name: String,
    make: Option<String>,
    model: Option<String>,
    year: Option<i64>,
    trim: Option<String>,
    aspiration: Option<String>,
    fuel_type: Option<String>,
    vin_prefix: Option<String>,
    protocol: String,
    notes: Option<String>,
}

#[derive(Debug, Clone, FromRow)]
struct BuildProfileDbRow {
    id: i64,
    public_id: String,
    label: String,
    fuel_type: String,
    fuel_octane_aki: Option<i64>,
    ethanol_content_pct: Option<f64>,
    induction_type: String,
    fueling_architecture: String,
    profile_source: String,
    preset_key: Option<String>,
    preset_version: Option<String>,
    target_boost_gauge_kpa: Option<f64>,
    target_cruise_lambda: Option<f64>,
    target_wot_lambda: Option<f64>,
    target_frp_idle_kpa: Option<f64>,
    target_frp_wot_kpa: Option<f64>,
    idle_rpm_target: Option<i64>,
    redline_rpm: Option<i64>,
    thermostat_open_c: Option<f64>,
    max_iat_c: Option<f64>,
    notes: Option<String>,
    effective_from: String,
    effective_to: Option<String>,
}

impl BuildProfileDbRow {
    fn to_domain(&self) -> VehicleBuildProfile {
        VehicleBuildProfile {
            label: self.label.clone(),
            fuel_type: FuelType::parse_str(&self.fuel_type).unwrap_or_default(),
            fuel_octane_aki: self.fuel_octane_aki.and_then(|v| i32::try_from(v).ok()),
            ethanol_content_pct: self.ethanol_content_pct,
            induction_type: InductionType::parse_str(&self.induction_type).unwrap_or_default(),
            fueling_architecture: FuelingArchitecture::parse_str(&self.fueling_architecture)
                .unwrap_or_default(),
            profile_source: ProfileSource::parse_str(&self.profile_source).unwrap_or_default(),
            preset_key: self.preset_key.clone(),
            preset_version: self.preset_version.clone(),
            target_boost_gauge_kpa: self.target_boost_gauge_kpa,
            target_cruise_lambda: self.target_cruise_lambda,
            target_wot_lambda: self.target_wot_lambda,
            target_frp_idle_kpa: self.target_frp_idle_kpa,
            target_frp_wot_kpa: self.target_frp_wot_kpa,
            idle_rpm_target: self.idle_rpm_target.and_then(|v| i32::try_from(v).ok()),
            redline_rpm: self.redline_rpm.and_then(|v| i32::try_from(v).ok()),
            thermostat_open_c: self.thermostat_open_c,
            max_iat_c: self.max_iat_c,
            notes: self.notes.clone(),
        }
    }
}

/// Summary row for a vehicle's active Known-Good Baseline.
#[derive(Debug, Clone, Serialize)]
pub struct ActiveBaselineSummary {
    /// Baseline row `public_id`.
    pub baseline_public_id: String,
    /// Pinned session internal primary key.
    pub session_id: i64,
    /// Pinned session `public_id` (used for `/sessions/{id}` links).
    pub session_public_id: String,
    /// Pinned session title.
    pub session_title: String,
    /// Readiness status (`ready`, `marginal`, `overridden`).
    pub readiness_status: String,
    /// Readiness score (`0..=100`).
    pub readiness_score: i64,
    /// Optional override explanation.
    pub override_reason: Option<String>,
    /// Timestamp when pinned.
    pub pinned_at: String,
}

#[derive(Debug, Clone, FromRow)]
struct ActiveBaselineJoinRow {
    public_id: String,
    session_id: i64,
    readiness_status: String,
    readiness_score: i64,
    override_reason: Option<String>,
    pinned_at: String,
}

#[derive(Debug, Clone, FromRow)]
struct SessionBriefRow {
    id: i64,
    public_id: String,
    title: String,
    created_at: String,
}

#[derive(Debug, Clone, Serialize)]
struct SessionBriefView {
    public_id: String,
    title: String,
    created_at: String,
    is_baseline: bool,
}

#[derive(Debug, Clone, Serialize)]
struct BuildProfileHistoryView {
    public_id: String,
    label: String,
    fuel_label: String,
    induction_label: String,
    fueling_label: String,
    source: String,
    effective_from: String,
    effective_to: Option<String>,
    is_active: bool,
}

#[derive(Debug, Clone, Serialize)]
struct VehiclePageView {
    public_id: String,
    name: String,
    summary: String,
    protocol: String,
    vin_prefix: Option<String>,
    factory_aspiration: Option<String>,
    factory_fuel_type: Option<String>,
    notes: Option<String>,
}

#[laravel::input]
#[derive(Debug)]
struct BuildProfileFormInput {
    preset_key: Option<String>,
    label: Option<String>,
    fuel_type: Option<String>,
    fuel_octane_aki: Option<String>,
    ethanol_content_pct: Option<String>,
    induction_type: Option<String>,
    fueling_architecture: Option<String>,
    target_boost_gauge_kpa: Option<String>,
    target_cruise_lambda: Option<String>,
    target_wot_lambda: Option<String>,
    target_frp_idle_kpa: Option<String>,
    target_frp_wot_kpa: Option<String>,
    idle_rpm_target: Option<String>,
    redline_rpm: Option<String>,
    thermostat_open_c: Option<String>,
    max_iat_c: Option<String>,
    notes: Option<String>,
}

#[laravel::input]
#[derive(Debug)]
struct PinBaselineFormInput {
    override_reason: Option<String>,
}

/// Query string for register selection on the baseline comparison view.
#[derive(Debug, Default, Deserialize)]
pub struct RegisterQuery {
    /// Reading register (`plain` or `technical`).
    pub register: Option<String>,
}

const PROFILE_COLS: [&str; 23] = [
    vehicle_build_profiles::ID,
    vehicle_build_profiles::PUBLIC_ID,
    vehicle_build_profiles::LABEL,
    vehicle_build_profiles::FUEL_TYPE,
    vehicle_build_profiles::FUEL_OCTANE_AKI,
    vehicle_build_profiles::ETHANOL_CONTENT_PCT,
    vehicle_build_profiles::INDUCTION_TYPE,
    vehicle_build_profiles::FUELING_ARCHITECTURE,
    vehicle_build_profiles::PROFILE_SOURCE,
    vehicle_build_profiles::PRESET_KEY,
    vehicle_build_profiles::PRESET_VERSION,
    vehicle_build_profiles::TARGET_BOOST_GAUGE_KPA,
    vehicle_build_profiles::TARGET_CRUISE_LAMBDA,
    vehicle_build_profiles::TARGET_WOT_LAMBDA,
    vehicle_build_profiles::TARGET_FRP_IDLE_KPA,
    vehicle_build_profiles::TARGET_FRP_WOT_KPA,
    vehicle_build_profiles::IDLE_RPM_TARGET,
    vehicle_build_profiles::REDLINE_RPM,
    vehicle_build_profiles::THERMOSTAT_OPEN_C,
    vehicle_build_profiles::MAX_IAT_C,
    vehicle_build_profiles::NOTES,
    vehicle_build_profiles::EFFECTIVE_FROM,
    vehicle_build_profiles::EFFECTIVE_TO,
];

fn parse_opt_f64(raw: Option<&str>) -> Option<f64> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| s.parse::<f64>().ok())
}

fn parse_opt_i32(raw: Option<&str>) -> Option<i32> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| s.parse::<i32>().ok())
}

fn trim_opt(raw: Option<String>) -> Option<String> {
    raw.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

/// Loads the currently active (`effective_to IS NULL`) build profile for `vehicle_id`.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if querying `vehicle_build_profiles` fails.
pub async fn load_active_build_profile(
    vehicle_id: i64,
) -> laravel::Result<Option<(i64, VehicleBuildProfile)>> {
    let row = db::table(vehicle_build_profiles::TABLE)
        .select(PROFILE_COLS)
        .filter(col(vehicle_build_profiles::VEHICLE_ID).eq(vehicle_id))
        .filter(col(vehicle_build_profiles::EFFECTIVE_TO).is_null())
        .first::<BuildProfileDbRow>()
        .await?;
    Ok(row.map(|r| (r.id, r.to_domain())))
}

/// Loads a specific build profile revision by primary key.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if querying `vehicle_build_profiles` fails.
pub async fn load_build_profile_by_id(id: i64) -> laravel::Result<Option<VehicleBuildProfile>> {
    let row = db::table(vehicle_build_profiles::TABLE)
        .select(PROFILE_COLS)
        .filter(col(vehicle_build_profiles::ID).eq(id))
        .first::<BuildProfileDbRow>()
        .await?;
    Ok(row.map(|r| r.to_domain()))
}

/// Loads the currently active Known-Good Baseline summary for `vehicle_id`.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if querying `vehicle_baselines` fails.
pub async fn load_active_baseline(
    vehicle_id: i64,
) -> laravel::Result<Option<ActiveBaselineSummary>> {
    let row = db::table(vehicle_baselines::TABLE)
        .select([
            vehicle_baselines::PUBLIC_ID,
            vehicle_baselines::SESSION_ID,
            vehicle_baselines::READINESS_STATUS,
            vehicle_baselines::READINESS_SCORE,
            vehicle_baselines::OVERRIDE_REASON,
            vehicle_baselines::PINNED_AT,
        ])
        .filter(col(vehicle_baselines::VEHICLE_ID).eq(vehicle_id))
        .filter(col(vehicle_baselines::SUPERSEDED_AT).is_null())
        .first::<ActiveBaselineJoinRow>()
        .await?;
    let Some(base) = row else {
        return Ok(None);
    };
    let sess = db::table(diagnostic_sessions::TABLE)
        .select([
            diagnostic_sessions::ID,
            diagnostic_sessions::PUBLIC_ID,
            diagnostic_sessions::TITLE,
            diagnostic_sessions::CREATED_AT,
        ])
        .filter(col(diagnostic_sessions::ID).eq(base.session_id))
        .first::<SessionBriefRow>()
        .await?;
    let Some(s) = sess else {
        return Ok(None);
    };
    Ok(Some(ActiveBaselineSummary {
        baseline_public_id: base.public_id,
        session_id: base.session_id,
        session_public_id: s.public_id,
        session_title: s.title,
        readiness_status: base.readiness_status,
        readiness_score: base.readiness_score,
        override_reason: base.override_reason,
        pinned_at: base.pinned_at,
    }))
}

/// Atomically closes any active build profile for `vehicle_id` and inserts a
/// new SCD Type 2 revision.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if the database transaction fails.
pub async fn save_new_build_profile(
    vehicle_id: i64,
    profile: &VehicleBuildProfile,
) -> laravel::Result<i64> {
    let now = current_timestamp_string();
    let profile_owned = profile.clone();
    db::transaction(async move |_tx| {
        let close_vals = Values::new()
            .set(vehicle_build_profiles::EFFECTIVE_TO, now.clone())
            .set(vehicle_build_profiles::UPDATED_AT, now.clone());
        db::table(vehicle_build_profiles::TABLE)
            .filter(col(vehicle_build_profiles::VEHICLE_ID).eq(vehicle_id))
            .filter(col(vehicle_build_profiles::EFFECTIVE_TO).is_null())
            .update(close_vals)
            .await?;

        let values = Values::new()
            .set(
                vehicle_build_profiles::PUBLIC_ID,
                public_id::new_build_profile_id(),
            )
            .set(vehicle_build_profiles::VEHICLE_ID, vehicle_id)
            .set(vehicle_build_profiles::LABEL, profile_owned.label)
            .set(
                vehicle_build_profiles::FUEL_TYPE,
                profile_owned.fuel_type.as_str(),
            )
            .set(
                vehicle_build_profiles::FUEL_OCTANE_AKI,
                profile_owned.fuel_octane_aki.map(i64::from),
            )
            .set(
                vehicle_build_profiles::ETHANOL_CONTENT_PCT,
                profile_owned.ethanol_content_pct,
            )
            .set(
                vehicle_build_profiles::INDUCTION_TYPE,
                profile_owned.induction_type.as_str(),
            )
            .set(
                vehicle_build_profiles::FUELING_ARCHITECTURE,
                profile_owned.fueling_architecture.as_str(),
            )
            .set(
                vehicle_build_profiles::PROFILE_SOURCE,
                profile_owned.profile_source.as_str(),
            )
            .set(vehicle_build_profiles::PRESET_KEY, profile_owned.preset_key)
            .set(
                vehicle_build_profiles::PRESET_VERSION,
                profile_owned.preset_version,
            )
            .set(
                vehicle_build_profiles::TARGET_BOOST_GAUGE_KPA,
                profile_owned.target_boost_gauge_kpa,
            )
            .set(
                vehicle_build_profiles::TARGET_CRUISE_LAMBDA,
                profile_owned.target_cruise_lambda,
            )
            .set(
                vehicle_build_profiles::TARGET_WOT_LAMBDA,
                profile_owned.target_wot_lambda,
            )
            .set(
                vehicle_build_profiles::TARGET_FRP_IDLE_KPA,
                profile_owned.target_frp_idle_kpa,
            )
            .set(
                vehicle_build_profiles::TARGET_FRP_WOT_KPA,
                profile_owned.target_frp_wot_kpa,
            )
            .set(
                vehicle_build_profiles::IDLE_RPM_TARGET,
                profile_owned.idle_rpm_target.map(i64::from),
            )
            .set(
                vehicle_build_profiles::REDLINE_RPM,
                profile_owned.redline_rpm.map(i64::from),
            )
            .set(
                vehicle_build_profiles::THERMOSTAT_OPEN_C,
                profile_owned.thermostat_open_c,
            )
            .set(vehicle_build_profiles::MAX_IAT_C, profile_owned.max_iat_c)
            .set(vehicle_build_profiles::NOTES, profile_owned.notes)
            .set(vehicle_build_profiles::EFFECTIVE_FROM, now.clone())
            .set(vehicle_build_profiles::EFFECTIVE_TO, Option::<String>::None)
            .set(vehicle_build_profiles::CREATED_AT, now.clone())
            .set(vehicle_build_profiles::UPDATED_AT, now);

        db::table(vehicle_build_profiles::TABLE)
            .insert_get_id(values, vehicle_build_profiles::ID)
            .await
    })
    .await
}

/// Atomically supersedes any prior active baseline for `vehicle_id` and pins
/// `session_id` as the new Known-Good Baseline with its readiness snapshot.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if the database transaction fails.
pub async fn pin_vehicle_baseline(
    vehicle_id: i64,
    session_id: i64,
    build_profile_id: Option<i64>,
    readiness: &BaselineReadiness,
    override_reason: Option<String>,
) -> laravel::Result<i64> {
    let now = current_timestamp_string();
    let status_str = readiness.status.as_str().to_owned();
    let score = i64::from(readiness.score);
    let idle_ms = readiness.warm_idle_duration_ms;
    let cruise_ms = readiness.cruise_duration_ms;
    let wot_ms = readiness.wot_duration_ms;
    let attn_cnt = i64::from(readiness.attention_check_count);
    let watch_cnt = i64::from(readiness.watch_check_count);
    let dtc_cnt = i64::from(readiness.active_dtc_count);
    let clean_reason = if readiness.requires_override {
        override_reason
    } else {
        None
    };

    db::transaction(async move |_tx| {
        let close_vals = Values::new()
            .set(vehicle_baselines::SUPERSEDED_AT, now.clone())
            .set(vehicle_baselines::UPDATED_AT, now.clone());
        db::table(vehicle_baselines::TABLE)
            .filter(col(vehicle_baselines::VEHICLE_ID).eq(vehicle_id))
            .filter(col(vehicle_baselines::SUPERSEDED_AT).is_null())
            .update(close_vals)
            .await?;

        let values = Values::new()
            .set(vehicle_baselines::PUBLIC_ID, public_id::new_baseline_id())
            .set(vehicle_baselines::VEHICLE_ID, vehicle_id)
            .set(vehicle_baselines::SESSION_ID, session_id)
            .set(vehicle_baselines::BUILD_PROFILE_ID, build_profile_id)
            .set(vehicle_baselines::READINESS_STATUS, status_str)
            .set(vehicle_baselines::READINESS_SCORE, score)
            .set(vehicle_baselines::WARM_IDLE_DURATION_MS, idle_ms)
            .set(vehicle_baselines::CRUISE_DURATION_MS, cruise_ms)
            .set(vehicle_baselines::WOT_DURATION_MS, wot_ms)
            .set(vehicle_baselines::ATTENTION_CHECK_COUNT, attn_cnt)
            .set(vehicle_baselines::WATCH_CHECK_COUNT, watch_cnt)
            .set(vehicle_baselines::ACTIVE_DTC_COUNT, dtc_cnt)
            .set(vehicle_baselines::OVERRIDE_REASON, clean_reason)
            .set(vehicle_baselines::PINNED_AT, now.clone())
            .set(vehicle_baselines::SUPERSEDED_AT, Option::<String>::None)
            .set(vehicle_baselines::CREATED_AT, now.clone())
            .set(vehicle_baselines::UPDATED_AT, now);

        db::table(vehicle_baselines::TABLE)
            .insert_get_id(values, vehicle_baselines::ID)
            .await
    })
    .await
}

async fn load_vehicle_detail(public_id_str: &str) -> laravel::Result<Option<VehicleDetailRow>> {
    db::table(vehicles::TABLE)
        .select([
            vehicles::ID,
            vehicles::PUBLIC_ID,
            vehicles::NAME,
            vehicles::MAKE,
            vehicles::MODEL,
            vehicles::YEAR,
            vehicles::TRIM,
            vehicles::ASPIRATION,
            vehicles::FUEL_TYPE,
            vehicles::VIN_PREFIX,
            vehicles::PROTOCOL,
            vehicles::NOTES,
        ])
        .filter(col(vehicles::PUBLIC_ID).eq(public_id_str))
        .first::<VehicleDetailRow>()
        .await
}

async fn render_vehicle_show(
    vehicle: &VehicleDetailRow,
    error: Option<String>,
) -> laravel::Result<View> {
    let active_profile = load_active_build_profile(vehicle.id).await?.map(|(_, p)| p);
    let history_rows = db::table(vehicle_build_profiles::TABLE)
        .select(PROFILE_COLS)
        .filter(col(vehicle_build_profiles::VEHICLE_ID).eq(vehicle.id))
        .order_by(col(vehicle_build_profiles::ID).desc())
        .get::<BuildProfileDbRow>()
        .await?;
    let history: Vec<BuildProfileHistoryView> = history_rows
        .iter()
        .map(|r| {
            let d = r.to_domain();
            BuildProfileHistoryView {
                public_id: r.public_id.clone(),
                label: r.label.clone(),
                fuel_label: d.fuel_type.label().to_owned(),
                induction_label: d.induction_type.label().to_owned(),
                fueling_label: d.fueling_architecture.label().to_owned(),
                source: r.profile_source.clone(),
                effective_from: r.effective_from.clone(),
                effective_to: r.effective_to.clone(),
                is_active: r.effective_to.is_none(),
            }
        })
        .collect();

    let baseline = load_active_baseline(vehicle.id).await?;
    let baseline_session_pk = baseline.as_ref().map(|b| b.session_id);
    let session_rows = db::table(diagnostic_sessions::TABLE)
        .select([
            diagnostic_sessions::ID,
            diagnostic_sessions::PUBLIC_ID,
            diagnostic_sessions::TITLE,
            diagnostic_sessions::CREATED_AT,
        ])
        .filter(col(diagnostic_sessions::VEHICLE_ID).eq(vehicle.id))
        .order_by(col(diagnostic_sessions::ID).desc())
        .get::<SessionBriefRow>()
        .await?;
    let sessions: Vec<SessionBriefView> = session_rows
        .into_iter()
        .map(|s| SessionBriefView {
            is_baseline: baseline_session_pk == Some(s.id),
            public_id: s.public_id,
            title: s.title,
            created_at: s.created_at,
        })
        .collect();

    let mut parts = Vec::new();
    if let Some(y) = vehicle.year {
        parts.push(y.to_string());
    }
    if let Some(ref m) = vehicle.make {
        parts.push(m.clone());
    }
    if let Some(ref m) = vehicle.model {
        parts.push(m.clone());
    }
    if let Some(ref t) = vehicle.trim {
        parts.push(t.clone());
    }
    let summary = if parts.is_empty() {
        "Unspecified chassis".to_owned()
    } else {
        parts.join(" ")
    };

    let v_view = VehiclePageView {
        public_id: vehicle.public_id.clone(),
        name: vehicle.name.clone(),
        summary,
        protocol: vehicle.protocol.clone(),
        vin_prefix: vehicle.vin_prefix.clone(),
        factory_aspiration: vehicle.aspiration.clone(),
        factory_fuel_type: vehicle.fuel_type.clone(),
        notes: vehicle.notes.clone(),
    };
    let presets = archetype_presets();
    let data_pack_specs = crate::plugins::load_enabled_data_pack_vehicle_specs().await?;

    Ok(view(
        views::VEHICLES_SHOW,
        data! {
            vehicle => v_view,
            active_profile => active_profile,
            history => history,
            baseline => baseline,
            sessions => sessions,
            presets => presets,
            data_pack_specs => data_pack_specs,
            error => error,
        },
    ))
}

/// Renders a single vehicle's Build Profile and Known-Good Baseline page.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if database queries fail.
pub async fn vehicle_show(RoutePath(id): RoutePath<String>) -> laravel::Result<Response> {
    let Some(vehicle) = load_vehicle_detail(&id).await? else {
        return Ok((StatusCode::NOT_FOUND, "Vehicle not found").into_response());
    };
    let rendered = render_vehicle_show(&vehicle, None).await?;
    Ok(rendered.into_response())
}

/// Saves a new SCD Type 2 Build Profile revision for a vehicle (`POST /vehicles/{id}/profile`).
///
/// # Errors
///
/// Returns a [`laravel::Error`] if parsing or database write fails.
pub async fn vehicle_profile_store(
    RoutePath(id): RoutePath<String>,
    request: Request,
) -> laravel::Result<Response> {
    let Some(vehicle) = load_vehicle_detail(&id).await? else {
        return Ok((StatusCode::NOT_FOUND, "Vehicle not found").into_response());
    };
    let form = request.parse::<BuildProfileFormInput>()?;

    let preset_key = trim_opt(form.preset_key);
    let data_pack_match = if let Some(ref key) = preset_key
        && form.label.as_deref().is_none_or(|s| s.trim().is_empty())
    {
        crate::plugins::find_data_pack_vehicle_spec(key).await?
    } else {
        None
    };
    let profile = if let Some(dp) = data_pack_match {
        dp
    } else if let Some(ref key) = preset_key
        && let Some(preset) = find_archetype_preset(key)
        && form.label.as_deref().is_none_or(|s| s.trim().is_empty())
    {
        preset.profile
    } else {
        let fuel_type = form
            .fuel_type
            .as_deref()
            .and_then(FuelType::parse_str)
            .unwrap_or_default();
        let induction_type = form
            .induction_type
            .as_deref()
            .and_then(InductionType::parse_str)
            .unwrap_or_default();
        let fueling_architecture = form
            .fueling_architecture
            .as_deref()
            .and_then(FuelingArchitecture::parse_str)
            .unwrap_or_default();
        let (profile_source, p_key, p_ver) = if let Some(key) = preset_key {
            (
                ProfileSource::ArchetypePreset,
                Some(key),
                Some("1.0.0".to_owned()),
            )
        } else {
            (ProfileSource::Manual, None, None)
        };
        let target_boost = if induction_type.is_forced_induction() {
            parse_opt_f64(form.target_boost_gauge_kpa.as_deref())
        } else {
            None
        };
        VehicleBuildProfile {
            label: trim_opt(form.label).unwrap_or_else(|| "Custom Build".to_owned()),
            fuel_type,
            fuel_octane_aki: parse_opt_i32(form.fuel_octane_aki.as_deref()),
            ethanol_content_pct: parse_opt_f64(form.ethanol_content_pct.as_deref()),
            induction_type,
            fueling_architecture,
            profile_source,
            preset_key: p_key,
            preset_version: p_ver,
            target_boost_gauge_kpa: target_boost,
            target_cruise_lambda: parse_opt_f64(form.target_cruise_lambda.as_deref()),
            target_wot_lambda: parse_opt_f64(form.target_wot_lambda.as_deref()),
            target_frp_idle_kpa: parse_opt_f64(form.target_frp_idle_kpa.as_deref()),
            target_frp_wot_kpa: parse_opt_f64(form.target_frp_wot_kpa.as_deref()),
            idle_rpm_target: parse_opt_i32(form.idle_rpm_target.as_deref()),
            redline_rpm: parse_opt_i32(form.redline_rpm.as_deref()),
            thermostat_open_c: parse_opt_f64(form.thermostat_open_c.as_deref()),
            max_iat_c: parse_opt_f64(form.max_iat_c.as_deref()),
            notes: trim_opt(form.notes),
        }
    };

    if let Err(msg) = profile.validate() {
        let rendered = render_vehicle_show(&vehicle, Some(msg)).await?;
        return Ok((StatusCode::UNPROCESSABLE_ENTITY, rendered).into_response());
    }

    let _profile_pk = save_new_build_profile(vehicle.id, &profile).await?;
    Ok(Redirect::to(format!("/vehicles/{}", vehicle.public_id)).into_response())
}

/// Pins a session as its vehicle's Known-Good Baseline (`POST /sessions/{id}/baseline`)
/// after running the deterministic Baseline Readiness Check.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if database lookup or write fails.
pub async fn session_pin_baseline(
    RoutePath(id): RoutePath<String>,
    request: Request,
) -> laravel::Result<Response> {
    let (row, session, analysis) = load_session_and_analysis(&id).await?;
    let Some(vehicle_id) = row.vehicle_id else {
        return Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            "Assign this recording to a vehicle before pinning a Known-Good Baseline.",
        )
            .into_response());
    };

    let form = request.parse::<PinBaselineFormInput>()?;
    let override_reason = trim_opt(form.override_reason);

    let profile = if let Some(pid) = row.build_profile_id {
        load_build_profile_by_id(pid).await?
    } else {
        load_active_build_profile(vehicle_id).await?.map(|(_, p)| p)
    };
    let readiness = evaluate_baseline_readiness(&session, &analysis, profile.as_ref());

    if readiness.requires_override && override_reason.is_none() {
        return Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            "This recording has active anomalies or trouble codes. Provide an override note to pin it as a baseline.",
        )
            .into_response());
    }

    let _baseline_id = pin_vehicle_baseline(
        vehicle_id,
        row.id,
        row.build_profile_id,
        &readiness,
        override_reason,
    )
    .await?;

    Ok(Redirect::to(format!("/sessions/{}", row.public_id)).into_response())
}

/// Renders the Known-Good Baseline drift comparison view (`GET /sessions/{id}/compare-baseline`).
///
/// # Errors
///
/// Returns a [`laravel::Error`] if loading either recording fails.
pub async fn session_compare_baseline(
    RoutePath(id): RoutePath<String>,
    Query(query): Query<RegisterQuery>,
) -> laravel::Result<Response> {
    let (current_row, current_session, current_analysis) = load_session_and_analysis(&id).await?;
    let Some(vehicle_id) = current_row.vehicle_id else {
        return Ok((
            StatusCode::NOT_FOUND,
            "This recording is not assigned to a vehicle with a Known-Good Baseline.",
        )
            .into_response());
    };
    let Some(baseline_meta) = load_active_baseline(vehicle_id).await? else {
        return Ok((
            StatusCode::NOT_FOUND,
            "No Known-Good Baseline is pinned for this vehicle yet.",
        )
            .into_response());
    };
    let (_base_row, base_session, base_analysis) =
        load_session_and_analysis(&baseline_meta.session_public_id).await?;

    let register = if query.register.as_deref() == Some("technical") {
        "technical"
    } else {
        "plain"
    };

    let comparison = compare_to_baseline(
        &current_session,
        &current_analysis,
        &base_session,
        &base_analysis,
    );

    let rendered = view(
        views::SESSIONS_COMPARE_BASELINE,
        data! {
            current_public_id => current_row.public_id,
            current_title => current_row.title,
            baseline => baseline_meta,
            comparison => comparison,
            register => register,
        },
    );
    Ok(rendered.into_response())
}
