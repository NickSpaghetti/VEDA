//! Creates the 3NF `vehicle_build_profiles` (SCD Type 2) and `vehicle_baselines`
//! tables with full domain `CHECK` constraints, composite same-vehicle FK, and
//! `diagnostic_sessions.build_profile_id` for Star Schema (`analytics.*`) readiness.

use laravel::db::{Driver, Transaction};

/// Runs the forward-only migration adding 3NF vehicle build profiles and
/// Known-Good Baseline pinning tables.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if any DDL statement fails.
#[expect(
    clippy::too_many_lines,
    reason = "single atomic 3NF DDL migration creating vehicle_build_profiles, vehicle_baselines, and session linkage"
)]
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    let is_pg = matches!(tx.driver(), Driver::Postgres);

    let create_profiles_sql = if is_pg {
        "CREATE TABLE vehicle_build_profiles (
            id                      BIGSERIAL PRIMARY KEY,
            public_id               TEXT NOT NULL UNIQUE,
            vehicle_id              BIGINT NOT NULL REFERENCES vehicles (id) ON DELETE CASCADE,
            label                   TEXT NOT NULL,
            fuel_type               TEXT NOT NULL,
            fuel_octane_aki         INTEGER,
            ethanol_content_pct     DOUBLE PRECISION,
            induction_type          TEXT NOT NULL,
            fueling_architecture    TEXT NOT NULL,
            profile_source          TEXT NOT NULL,
            preset_key              TEXT,
            preset_version          TEXT,
            target_boost_gauge_kpa  DOUBLE PRECISION,
            target_cruise_lambda    DOUBLE PRECISION,
            target_wot_lambda       DOUBLE PRECISION,
            target_frp_idle_kpa     DOUBLE PRECISION,
            target_frp_wot_kpa      DOUBLE PRECISION,
            idle_rpm_target         INTEGER,
            redline_rpm             INTEGER,
            thermostat_open_c       DOUBLE PRECISION,
            max_iat_c               DOUBLE PRECISION,
            notes                   TEXT,
            effective_from          TEXT NOT NULL,
            effective_to            TEXT,
            created_at              TEXT NOT NULL,
            updated_at              TEXT NOT NULL,
            CONSTRAINT chk_vbp_fuel_type CHECK (
                fuel_type IN ('gasoline', 'e85', 'flex_fuel', 'diesel', 'race_gas', 'methanol', 'cng', 'lpg')
            ),
            CONSTRAINT chk_vbp_induction_type CHECK (
                induction_type IN ('na', 'turbo', 'twin_turbo', 'supercharged', 'twincharged')
            ),
            CONSTRAINT chk_vbp_fueling_arch CHECK (
                fueling_architecture IN ('pfi', 'gdi', 'dual_pfi_gdi', 'diesel_crdi', 'tbi', 'carbureted')
            ),
            CONSTRAINT chk_vbp_profile_source CHECK (
                profile_source IN ('manual', 'archetype_preset', 'vin_hint', 'data_pack')
            ),
            CONSTRAINT chk_vbp_preset_key_source CHECK (
                (profile_source IN ('archetype_preset', 'data_pack') AND preset_key IS NOT NULL AND length(trim(preset_key)) > 0)
                OR (profile_source IN ('manual', 'vin_hint') AND preset_key IS NULL AND preset_version IS NULL)
            ),
            CONSTRAINT chk_vbp_octane CHECK (fuel_octane_aki IS NULL OR (fuel_octane_aki BETWEEN 80 AND 120)),
            CONSTRAINT chk_vbp_ethanol CHECK (ethanol_content_pct IS NULL OR (ethanol_content_pct >= 0.0 AND ethanol_content_pct <= 100.0)),
            CONSTRAINT chk_vbp_boost_domain CHECK (target_boost_gauge_kpa IS NULL OR (target_boost_gauge_kpa >= 0.0 AND target_boost_gauge_kpa <= 600.0)),
            CONSTRAINT chk_vbp_na_no_boost CHECK (induction_type != 'na' OR target_boost_gauge_kpa IS NULL),
            CONSTRAINT chk_vbp_cruise_lambda CHECK (target_cruise_lambda IS NULL OR (target_cruise_lambda >= 0.70 AND target_cruise_lambda <= 1.50)),
            CONSTRAINT chk_vbp_wot_lambda CHECK (target_wot_lambda IS NULL OR (target_wot_lambda >= 0.55 AND target_wot_lambda <= 1.25)),
            CONSTRAINT chk_vbp_lambda_order CHECK (target_cruise_lambda IS NULL OR target_wot_lambda IS NULL OR target_wot_lambda <= target_cruise_lambda),
            CONSTRAINT chk_vbp_frp_idle CHECK (target_frp_idle_kpa IS NULL OR (target_frp_idle_kpa > 0.0 AND target_frp_idle_kpa <= 300000.0)),
            CONSTRAINT chk_vbp_frp_wot CHECK (target_frp_wot_kpa IS NULL OR (target_frp_wot_kpa > 0.0 AND target_frp_wot_kpa <= 300000.0)),
            CONSTRAINT chk_vbp_frp_order CHECK (target_frp_idle_kpa IS NULL OR target_frp_wot_kpa IS NULL OR target_frp_wot_kpa >= target_frp_idle_kpa),
            CONSTRAINT chk_vbp_idle_rpm CHECK (idle_rpm_target IS NULL OR (idle_rpm_target BETWEEN 300 AND 2500)),
            CONSTRAINT chk_vbp_redline_rpm CHECK (redline_rpm IS NULL OR (redline_rpm BETWEEN 2000 AND 20000)),
            CONSTRAINT chk_vbp_rpm_order CHECK (idle_rpm_target IS NULL OR redline_rpm IS NULL OR redline_rpm > idle_rpm_target),
            CONSTRAINT chk_vbp_thermostat CHECK (thermostat_open_c IS NULL OR (thermostat_open_c >= 50.0 AND thermostat_open_c <= 120.0)),
            CONSTRAINT chk_vbp_max_iat CHECK (max_iat_c IS NULL OR (max_iat_c >= 20.0 AND max_iat_c <= 150.0)),
            CONSTRAINT chk_vbp_effective_window CHECK (effective_to IS NULL OR effective_to >= effective_from)
        )"
    } else {
        "CREATE TABLE vehicle_build_profiles (
            id                      INTEGER PRIMARY KEY AUTOINCREMENT,
            public_id               TEXT NOT NULL UNIQUE,
            vehicle_id              BIGINT NOT NULL REFERENCES vehicles (id) ON DELETE CASCADE,
            label                   TEXT NOT NULL,
            fuel_type               TEXT NOT NULL,
            fuel_octane_aki         INTEGER,
            ethanol_content_pct     DOUBLE PRECISION,
            induction_type          TEXT NOT NULL,
            fueling_architecture    TEXT NOT NULL,
            profile_source          TEXT NOT NULL,
            preset_key              TEXT,
            preset_version          TEXT,
            target_boost_gauge_kpa  DOUBLE PRECISION,
            target_cruise_lambda    DOUBLE PRECISION,
            target_wot_lambda       DOUBLE PRECISION,
            target_frp_idle_kpa     DOUBLE PRECISION,
            target_frp_wot_kpa      DOUBLE PRECISION,
            idle_rpm_target         INTEGER,
            redline_rpm             INTEGER,
            thermostat_open_c       DOUBLE PRECISION,
            max_iat_c               DOUBLE PRECISION,
            notes                   TEXT,
            effective_from          TEXT NOT NULL,
            effective_to            TEXT,
            created_at              TEXT NOT NULL,
            updated_at              TEXT NOT NULL,
            CONSTRAINT chk_vbp_fuel_type CHECK (
                fuel_type IN ('gasoline', 'e85', 'flex_fuel', 'diesel', 'race_gas', 'methanol', 'cng', 'lpg')
            ),
            CONSTRAINT chk_vbp_induction_type CHECK (
                induction_type IN ('na', 'turbo', 'twin_turbo', 'supercharged', 'twincharged')
            ),
            CONSTRAINT chk_vbp_fueling_arch CHECK (
                fueling_architecture IN ('pfi', 'gdi', 'dual_pfi_gdi', 'diesel_crdi', 'tbi', 'carbureted')
            ),
            CONSTRAINT chk_vbp_profile_source CHECK (
                profile_source IN ('manual', 'archetype_preset', 'vin_hint', 'data_pack')
            ),
            CONSTRAINT chk_vbp_preset_key_source CHECK (
                (profile_source IN ('archetype_preset', 'data_pack') AND preset_key IS NOT NULL AND length(trim(preset_key)) > 0)
                OR (profile_source IN ('manual', 'vin_hint') AND preset_key IS NULL AND preset_version IS NULL)
            ),
            CONSTRAINT chk_vbp_octane CHECK (fuel_octane_aki IS NULL OR (fuel_octane_aki BETWEEN 80 AND 120)),
            CONSTRAINT chk_vbp_ethanol CHECK (ethanol_content_pct IS NULL OR (ethanol_content_pct >= 0.0 AND ethanol_content_pct <= 100.0)),
            CONSTRAINT chk_vbp_boost_domain CHECK (target_boost_gauge_kpa IS NULL OR (target_boost_gauge_kpa >= 0.0 AND target_boost_gauge_kpa <= 600.0)),
            CONSTRAINT chk_vbp_na_no_boost CHECK (induction_type != 'na' OR target_boost_gauge_kpa IS NULL),
            CONSTRAINT chk_vbp_cruise_lambda CHECK (target_cruise_lambda IS NULL OR (target_cruise_lambda >= 0.70 AND target_cruise_lambda <= 1.50)),
            CONSTRAINT chk_vbp_wot_lambda CHECK (target_wot_lambda IS NULL OR (target_wot_lambda >= 0.55 AND target_wot_lambda <= 1.25)),
            CONSTRAINT chk_vbp_lambda_order CHECK (target_cruise_lambda IS NULL OR target_wot_lambda IS NULL OR target_wot_lambda <= target_cruise_lambda),
            CONSTRAINT chk_vbp_frp_idle CHECK (target_frp_idle_kpa IS NULL OR (target_frp_idle_kpa > 0.0 AND target_frp_idle_kpa <= 300000.0)),
            CONSTRAINT chk_vbp_frp_wot CHECK (target_frp_wot_kpa IS NULL OR (target_frp_wot_kpa > 0.0 AND target_frp_wot_kpa <= 300000.0)),
            CONSTRAINT chk_vbp_frp_order CHECK (target_frp_idle_kpa IS NULL OR target_frp_wot_kpa IS NULL OR target_frp_wot_kpa >= target_frp_idle_kpa),
            CONSTRAINT chk_vbp_idle_rpm CHECK (idle_rpm_target IS NULL OR (idle_rpm_target BETWEEN 300 AND 2500)),
            CONSTRAINT chk_vbp_redline_rpm CHECK (redline_rpm IS NULL OR (redline_rpm BETWEEN 2000 AND 20000)),
            CONSTRAINT chk_vbp_rpm_order CHECK (idle_rpm_target IS NULL OR redline_rpm IS NULL OR redline_rpm > idle_rpm_target),
            CONSTRAINT chk_vbp_thermostat CHECK (thermostat_open_c IS NULL OR (thermostat_open_c >= 50.0 AND thermostat_open_c <= 120.0)),
            CONSTRAINT chk_vbp_max_iat CHECK (max_iat_c IS NULL OR (max_iat_c >= 20.0 AND max_iat_c <= 150.0)),
            CONSTRAINT chk_vbp_effective_window CHECK (effective_to IS NULL OR effective_to >= effective_from)
        )"
    };
    tx.query(create_profiles_sql).statement().await?;

    tx.query(
        "CREATE UNIQUE INDEX uq_vbp_one_active_per_vehicle \
         ON vehicle_build_profiles (vehicle_id) \
         WHERE effective_to IS NULL",
    )
    .statement()
    .await?;

    tx.query(
        "CREATE INDEX idx_vbp_vehicle_effective \
         ON vehicle_build_profiles (vehicle_id, effective_from)",
    )
    .statement()
    .await?;

    tx.query(
        "CREATE INDEX idx_vbp_preset_key \
         ON vehicle_build_profiles (preset_key) \
         WHERE preset_key IS NOT NULL",
    )
    .statement()
    .await?;

    tx.query(
        "ALTER TABLE diagnostic_sessions \
         ADD COLUMN build_profile_id BIGINT REFERENCES vehicle_build_profiles (id) ON DELETE SET NULL",
    )
    .statement()
    .await?;

    tx.query(
        "CREATE INDEX idx_diagnostic_sessions_build_profile \
         ON diagnostic_sessions (build_profile_id) \
         WHERE build_profile_id IS NOT NULL",
    )
    .statement()
    .await?;

    if is_pg {
        tx.query(
            "ALTER TABLE diagnostic_sessions \
             ADD CONSTRAINT uq_diagnostic_sessions_id_vehicle UNIQUE (id, vehicle_id)",
        )
        .statement()
        .await?;
    } else {
        tx.query(
            "CREATE UNIQUE INDEX uq_diagnostic_sessions_id_vehicle \
             ON diagnostic_sessions (id, vehicle_id)",
        )
        .statement()
        .await?;
    }

    let create_baselines_sql = if is_pg {
        "CREATE TABLE vehicle_baselines (
            id                      BIGSERIAL PRIMARY KEY,
            public_id               TEXT NOT NULL UNIQUE,
            vehicle_id              BIGINT NOT NULL REFERENCES vehicles (id) ON DELETE CASCADE,
            session_id              BIGINT NOT NULL,
            build_profile_id        BIGINT REFERENCES vehicle_build_profiles (id) ON DELETE SET NULL,
            readiness_status        TEXT NOT NULL,
            readiness_score         INTEGER NOT NULL,
            warm_idle_duration_ms   BIGINT NOT NULL,
            cruise_duration_ms      BIGINT NOT NULL,
            wot_duration_ms         BIGINT NOT NULL,
            attention_check_count   INTEGER NOT NULL,
            watch_check_count       INTEGER NOT NULL,
            active_dtc_count        INTEGER NOT NULL,
            override_reason         TEXT,
            pinned_at               TEXT NOT NULL,
            superseded_at           TEXT,
            created_at              TEXT NOT NULL,
            updated_at              TEXT NOT NULL,
            CONSTRAINT fk_vb_session_same_vehicle
                FOREIGN KEY (session_id, vehicle_id)
                REFERENCES diagnostic_sessions (id, vehicle_id)
                ON DELETE CASCADE
                ON UPDATE RESTRICT,
            CONSTRAINT chk_vb_readiness_status CHECK (readiness_status IN ('ready', 'marginal', 'overridden')),
            CONSTRAINT chk_vb_readiness_score CHECK (readiness_score BETWEEN 0 AND 100),
            CONSTRAINT chk_vb_durations_nonneg CHECK (warm_idle_duration_ms >= 0 AND cruise_duration_ms >= 0 AND wot_duration_ms >= 0),
            CONSTRAINT chk_vb_check_counts_nonneg CHECK (attention_check_count >= 0 AND watch_check_count >= 0 AND active_dtc_count >= 0),
            CONSTRAINT chk_vb_override_reason CHECK (
                (readiness_status = 'overridden' AND override_reason IS NOT NULL AND length(trim(override_reason)) > 0)
                OR (readiness_status != 'overridden' AND override_reason IS NULL)
            ),
            CONSTRAINT chk_vb_window CHECK (superseded_at IS NULL OR superseded_at >= pinned_at)
        )"
    } else {
        "CREATE TABLE vehicle_baselines (
            id                      INTEGER PRIMARY KEY AUTOINCREMENT,
            public_id               TEXT NOT NULL UNIQUE,
            vehicle_id              BIGINT NOT NULL REFERENCES vehicles (id) ON DELETE CASCADE,
            session_id              BIGINT NOT NULL,
            build_profile_id        BIGINT REFERENCES vehicle_build_profiles (id) ON DELETE SET NULL,
            readiness_status        TEXT NOT NULL,
            readiness_score         INTEGER NOT NULL,
            warm_idle_duration_ms   BIGINT NOT NULL,
            cruise_duration_ms      BIGINT NOT NULL,
            wot_duration_ms         BIGINT NOT NULL,
            attention_check_count   INTEGER NOT NULL,
            watch_check_count       INTEGER NOT NULL,
            active_dtc_count        INTEGER NOT NULL,
            override_reason         TEXT,
            pinned_at               TEXT NOT NULL,
            superseded_at           TEXT,
            created_at              TEXT NOT NULL,
            updated_at              TEXT NOT NULL,
            CONSTRAINT fk_vb_session_same_vehicle
                FOREIGN KEY (session_id, vehicle_id)
                REFERENCES diagnostic_sessions (id, vehicle_id)
                ON DELETE CASCADE
                ON UPDATE RESTRICT,
            CONSTRAINT chk_vb_readiness_status CHECK (readiness_status IN ('ready', 'marginal', 'overridden')),
            CONSTRAINT chk_vb_readiness_score CHECK (readiness_score BETWEEN 0 AND 100),
            CONSTRAINT chk_vb_durations_nonneg CHECK (warm_idle_duration_ms >= 0 AND cruise_duration_ms >= 0 AND wot_duration_ms >= 0),
            CONSTRAINT chk_vb_check_counts_nonneg CHECK (attention_check_count >= 0 AND watch_check_count >= 0 AND active_dtc_count >= 0),
            CONSTRAINT chk_vb_override_reason CHECK (
                (readiness_status = 'overridden' AND override_reason IS NOT NULL AND length(trim(override_reason)) > 0)
                OR (readiness_status != 'overridden' AND override_reason IS NULL)
            ),
            CONSTRAINT chk_vb_window CHECK (superseded_at IS NULL OR superseded_at >= pinned_at)
        )"
    };
    tx.query(create_baselines_sql).statement().await?;

    tx.query(
        "CREATE UNIQUE INDEX uq_vb_one_active_per_vehicle \
         ON vehicle_baselines (vehicle_id) \
         WHERE superseded_at IS NULL",
    )
    .statement()
    .await?;

    tx.query(
        "CREATE INDEX idx_vb_vehicle_pinned \
         ON vehicle_baselines (vehicle_id, pinned_at)",
    )
    .statement()
    .await?;

    tx.query(
        "CREATE INDEX idx_vb_session_id \
         ON vehicle_baselines (session_id)",
    )
    .statement()
    .await?;

    Ok(())
}
