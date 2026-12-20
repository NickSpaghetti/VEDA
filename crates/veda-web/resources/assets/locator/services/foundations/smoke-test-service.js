/**
 * @fileoverview Pure foundation service for 2-stage pressurized smoke particle
 * simulation driven strictly by `SmokeProfileSpec` data from the API.
 * Zero DOM, Canvas, or network access.
 */

import { LAYER_IDS, SMOKE_PARTICLE_KINDS } from "../../models/locator-models.js";

/**
 * @typedef {import("../../models/locator-models.js").ArchetypeSceneSpec} ArchetypeSceneSpec
 * @typedef {import("../../models/locator-models.js").SmokeProfileSpec} SmokeProfileSpec
 * @typedef {import("../../models/locator-models.js").SmokeParticle} SmokeParticle
 */

/**
 * Foundation service simulating internal pressurized tract pulses and
 * directional outward leak jets with exponential air drag and zero upward drift.
 * @class
 */
export class SmokeTestService {
    /**
     * Resolves a smoke profile from an `ArchetypeSceneSpec`.
     *
     * @param {ArchetypeSceneSpec | null | undefined} sceneSpec
     * @param {string} smokeMode
     * @returns {SmokeProfileSpec | null}
     */
    resolveProfile(sceneSpec, smokeMode) {
        const profiles = sceneSpec?.smoke_profiles;
        if (!profiles || typeof profiles !== "object") {
            return null;
        }
        if (smokeMode && profiles[smokeMode]) {
            return profiles[smokeMode];
        }
        const keys = Object.keys(profiles);
        return keys.length > 0 ? profiles[keys[0]] : null;
    }

    /**
     * Resolves the layer index associated with internal tract paths in a profile.
     *
     * @param {SmokeProfileSpec} profile
     * @returns {number}
     */
    resolveTractLayer(profile) {
        if (
            Array.isArray(profile.leak_jets) &&
            profile.leak_jets.length > 0 &&
            profile.leak_jets[0].layer
        ) {
            return profile.leak_jets[0].layer;
        }
        if (
            Array.isArray(profile.equipment) &&
            profile.equipment.length > 0 &&
            profile.equipment[0].layer
        ) {
            return profile.equipment[0].layer;
        }
        return LAYER_IDS.INTAKE;
    }

    /**
     * Advances the 2-stage pressurized smoke particle simulation by `dt` seconds.
     *
     * @param {Array<SmokeParticle>} particles
     * @param {number} dt
     * @param {boolean} smokeActive
     * @param {SmokeProfileSpec | null} profile
     * @param {(layer: number) => [number, number, number]} layerOffsetFn
     * @returns {Array<SmokeParticle>}
     */
    stepParticles(particles, dt, smokeActive, profile, layerOffsetFn) {
        if (!smokeActive || !profile) {
            particles.length = 0;
            return particles;
        }

        const tractLayer = this.resolveTractLayer(profile);
        const [tox, toy, toz] = layerOffsetFn(tractLayer);
        const tractPaths = Array.isArray(profile.tract_paths) ? profile.tract_paths : [];
        const leakJets = Array.isArray(profile.leak_jets) ? profile.leak_jets : [];
        const tractSpeed = profile.is_danger ? 0.34 : 0.56;

        // Stage 1: Internal pressurized smoke pulses traveling through tract_paths
        for (const rawPath of tractPaths) {
            if (!Array.isArray(rawPath) || rawPath.length < 2) {
                continue;
            }
            if (Math.random() < 0.72) {
                /** @type {Array<[number, number, number]>} */
                const offsetPath = rawPath.map((p) => [p[0] + tox, p[1] + toy, p[2] + toz]);
                particles.push({
                    kind: SMOKE_PARTICLE_KINDS.TRACT,
                    path: offsetPath,
                    t: 0,
                    speed: tractSpeed,
                    x: offsetPath[0][0],
                    y: offsetPath[0][1],
                    z: offsetPath[0][2],
                    life: 0,
                    maxLife: 1.9,
                    size: 4.5 + Math.random() * 2.5,
                });
            }
        }

        // Stage 2: Outward directional leak jets with air drag and zero upward drift
        for (const jet of leakJets) {
            if (!jet || !Array.isArray(jet.origin) || !Array.isArray(jet.normal)) {
                continue;
            }
            const rate = Number.isFinite(jet.rate) ? jet.rate : 1.0;
            if (Math.random() < 0.45 * rate) {
                const [jox, joy, joz] = layerOffsetFn(jet.layer || tractLayer);
                const spread = 0.28;
                const dx = jet.normal[0] + (Math.random() - 0.5) * spread;
                const dy = jet.normal[1] + (Math.random() - 0.5) * spread;
                const dz = jet.normal[2] + (Math.random() - 0.5) * spread;
                const spd =
                    (Number.isFinite(jet.speed) ? jet.speed : 48) * (0.8 + Math.random() * 0.4);
                particles.push({
                    kind: SMOKE_PARTICLE_KINDS.LEAK,
                    x: jet.origin[0] + jox + (Math.random() - 0.5) * 3,
                    y: jet.origin[1] + joy + (Math.random() - 0.5) * 3,
                    z: jet.origin[2] + joz + (Math.random() - 0.5) * 3,
                    vx: dx * spd,
                    vy: dy * spd,
                    vz: dz * spd,
                    life: 0,
                    maxLife: 1.15 + Math.random() * 0.65,
                    size: 2.8 + Math.random() * 2.2,
                });
            }
        }

        for (let i = particles.length - 1; i >= 0; i--) {
            const p = particles[i];
            p.life += dt;
            if (p.kind === SMOKE_PARTICLE_KINDS.TRACT) {
                p.t = (p.t || 0) + (p.speed || tractSpeed) * dt;
                if (p.t >= 1 || p.life >= p.maxLife || !p.path || p.path.length < 2) {
                    particles.splice(i, 1);
                    continue;
                }
                const segs = p.path.length - 1;
                const scaled = p.t * segs;
                const idx = Math.min(segs - 1, Math.floor(scaled));
                const frac = scaled - idx;
                const a = p.path[idx];
                const b = p.path[idx + 1];
                p.x = a[0] + (b[0] - a[0]) * frac;
                p.y = a[1] + (b[1] - a[1]) * frac;
                p.z = a[2] + (b[2] - a[2]) * frac;
                p.size = 4.2 + Math.sin(p.t * Math.PI) * 2.2;
            } else {
                if (p.life >= p.maxLife) {
                    particles.splice(i, 1);
                    continue;
                }
                const drag = Math.exp(-2.8 * dt);
                p.vx = (p.vx || 0) * drag;
                p.vy = (p.vy || 0) * drag;
                p.vz = (p.vz || 0) * drag;
                p.x += p.vx * dt;
                p.y += p.vy * dt;
                p.z += p.vz * dt;
                p.size += 9.5 * dt;
            }
        }

        return particles;
    }
}
