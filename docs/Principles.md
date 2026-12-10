# Engineering and diagnostic principles

Core values that govern every feature, schema, and report in **VEDA** (Vehicle Evidence and Diagnostic Analyzer).

## 1. Evidence only, no speculation, no blame

- Speak strictly in terms of observed data, what the data rules out, and what physical check separates the remaining possibilities.
- Never blame a shop, driver, tuner, or part without direct measurements.
- Link every finding and every `ruled_out` claim to at least one verified evidence anchor (a frame range, point measurement, or filtered aggregate in the underlying log).
- State missing signals explicitly under `limitations` instead of guessing when a required signal was not recorded (such as missing STFT, no KOEO window, or no boost frames).

## 2. Dual-audience clarity

Every diagnostic report must serve both a car owner learning what is happening and a master technician in a shop. Every overview and finding carries two views backed by the same evidence anchors:

- **Plain English (`plain_english`)**: Clear, jargon-free explanation of what is happening, when it happens, and how urgent it is.
- **Shop technician (`technical`)**: Concise, quantitative engineering language with exact PIDs, kPa, Lambda, trim percentages, load and airflow bins, and targeted physical tests.

## 3. Deterministic guardrails over LLM trust

AI agents synthesize hypotheses and explain patterns well. They are not trusted to parse binary formats or do mental arithmetic on raw logs.

- Keep all parsing, unit handling, filtering, binning, and summary math in deterministic Rust code (`crates/veda-core`).
- Require every agent-produced report to pass `veda validate` before saving or displaying it:
  1. Check the JSON against `schemas/report.schema.json`.
  2. Confirm every referenced channel and frame index exists in the log.
  3. Recompute every cited numeric statistic from the raw log and reject mismatches beyond tolerance.
  4. Reject `ruled_out` claims that depend on channels missing from the log.

## 4. Protocol-agnostic core (`Session`)

Vehicles vary widely: modern CAN and OBD-II platforms, proprietary scanner exports (`.TC`), open-source WiCAN adapters, standalone ECUs (`.msl` and `.mlg`), and pre-OBD-II vehicles that expose blink codes, analog sensor taps, and manual gauge readings.

- Model every source through one unified `Session` type (`channels`, `faults`, `point_measurements`, and `metadata`).
- Keep input formats and hardware transports as thin adapters at the boundary so analysis, guardrails, exports, TUI, and web views work identically across all of them.

## 5. Open standards and user privacy

- Convert proprietary scanner files (`.TC`) into open formats: **CSV** (Datazap and MegaLogViewer compatible), **JSON**, and **ASAM MDF4** (`.mf4`).
- Scrub hardware dongle serials, VINs, and optional timestamps with `veda sanitize` before sharing logs on forums, with shops, or in open-source issue reports.

## 6. Boundary discipline and simplicity

- Validate untrusted input (binary files, ADB paths, JSON reports, and HTTP requests) at the boundary and parse into strong domain types immediately.
- Keep `veda-core` free of web framework, database, TUI, and hardware-transport dependencies.
- Prefer concrete types and small, composable modules over premature abstractions.
