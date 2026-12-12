# Design principles

Visual and interaction rules for **VEDA** (Vehicle Evidence and Diagnostic Analyzer). These principles apply to every screen in `crates/veda-web` and `crates/veda-tui`.

The primary test for any screen is simple. Someone opening VEDA for the first time, with no manual and no background in automotive telemetry or binary formats, should understand what is on the screen within seconds. At the same time, a shop technician or systems engineer should have every exact number, frame index, and byte offset one click away.

## 1. Floating matte islands on a recessed canvas

Think of a physical workbench. Tools sit on a darker mat as separate, solid objects. You do not draw thin chalk boxes around every wrench to tell them apart.

- Place primary workspaces on matte, elevated islands (`12px` border radius, `10px` gutters) over a deeper recessed canvas (`#111214` in dark mode, `#e6e7ec` in light mode).
- Separate panels, active tabs, inset controls, and selected rows using tonal luminance shifts alone.
- Keep the top header and bottom status bar transparent over the canvas so the window chrome stays light and the islands hold the visual weight.
- Never wrap islands, cards, badges, table rows, or chart lanes in 1px hairline borders. Thin borders add visual clutter without adding hierarchy.

## 2. Zero gradients, zero glow, zero decoration

Decorative effects compete with real data. Area-fill gradients under charts, glowing status badges, and rainbow washes make a diagnostic screen look busy and hide the one signal that matters.

- Use flat, matte fills for every surface, button, meter, and chart background.
- Draw waveforms as crisp, unshaded lines over a plain matte plot area.
- Keep normal operating ranges as subtle neutral bands, not colored blocks.
- Keep finding window markers configurable (`Brackets`, `Subtle Wash`, or `Off`) and default to clean vertical brackets so traces stay unobstructed.

## 3. Neutral at rest, color strictly for signal

If everything on the screen is bright green, blue, and amber, nothing stands out. When a screen stays calm and neutral at rest, the single flagged reading pulls the eye immediately.

- Render healthy phases, in-spec meters, normal findings, and table values in neutral text and surface tones.
- Reserve semantic color strictly for active anomalies, status dots, and distinct waveform trace lines.
- Never encode meaning with color alone. Always pair every status color with a plain text label (`Info`, `Monitor`, `Service Soon`, `Stop Driving`, `Running Lean`, `In Spec`).

## 4. Self-explanatory on first glance

A beginner should never have to guess whether a number is good or bad, or memorize domain jargon to read a screen.

- **Tell the story before the waveforms.** Show a plain-language summary (`What VEDA Found`) and a clickable `Drive Story` phase strip (`Key On`, `Idle`, `City Cruise`, `Highway Pull`) above the charts so the user sees what happened across the drive before zooming into individual channels.
- **Show normal next to actual.** Every headline meter pairs the live cursor reading with a quiet inline spec bar showing the normal operating range and where the current value sits. Anyone can see `+14.2%` sitting outside `-5% to +5%` without memorizing fuel trim targets.
- **Show reference ranges directly on charts.** Include clear Y-axis tick values and toggleable neutral spec bands (`Spec Bands: ON`) so the chart explains itself without hovering.
- **Use plain, universal labels.** In the binary inspector, label columns `OFFSET`, `RAW BYTES (HEX)`, and `TEXT (ASCII)` instead of cryptic abbreviations. Label decoded values with language-agnostic types (`Unsigned 32-bit Integer`, `32-bit Float`, `ASCII Text`) instead of Rust-specific names (`u32`, `f32`).
- **Avoid abbreviations in Plain English.** Spell out terms in full (`Short-Term Fuel Trim`, `Intake Manifold Pressure`) whenever the Plain English register is active.
- **Never use middle-dot (`·`) separators.** Use clean spacing, columns, or explicit labels instead.

## 5. One instrument across every mode

Switching from charts to raw binary inspection should feel like turning a dial on the same tool, not opening a different application.

- Share the same transparent top bar across every workspace: brand mark, inset file pill with keyboard command hint, centered mode switcher (`Charts | Inspector`), status pill, register toggle (`Plain English | Shop Tech`), theme toggle, and primary action.
- Keep the left island as a quiet, structured navigator (findings, channels, files, playground drafts, or binary regions with status dots) and the right island as the primary working surface.
- Dock secondary verification tools (such as the live binary validator or data inspector) inside the workspace with clickable diagnostics that jump straight to the exact frame or byte offset and offer plain explanations plus one-click fixes where safe.
- Provide direct cross-links between views, such as `Inspect Raw Bytes` from a waveform frame straight into the corresponding byte span in the binary inspector.

## 6. High precision without clutter

Making the interface clear for beginners never means hiding precision from technicians or engineers.

- Use monospace `tabular-nums` for every numeric reading, timestamp, frame index, hex byte, and offset so columns stay aligned and never jitter while scrubbing.
- Keep dual-register views (`Plain English` and `Shop Tech`) one click apart on the same verified evidence anchors.
- Keep full keyboard navigation, visible `:focus-visible` outlines, WCAG 2.2 AA contrast in both dark and light modes, and a clean black-on-white `@media print` stylesheet for shop service desks.
