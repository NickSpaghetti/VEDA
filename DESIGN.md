# VEDA design contract

VEDA grounds both `crates/veda-web` and `crates/veda-tui` in open accessibility and visualization standards. Every view serves three users from one source of truth: a car owner checking urgency on a phone, a shop technician reading numbers on a tablet or printout, and an engineer scrubbing channels on desktop or in a terminal.

## Open standards

- **W3C WCAG 2.2 AA**: Enforce at least 4.5:1 contrast for body text and 3:1 contrast for UI controls and chart lines in both dark and light themes. Keep mobile tap targets at least 44 by 44 pixels. Support full keyboard navigation with visible `:focus-visible` outlines.
- **Desaturated Okabe-Ito colorblind-safe palette**: Derive multi-channel `uPlot` traces and OpenTUI sparklines from the Okabe-Ito palette, tuned for low eye strain on dark and light studio surfaces so traces remain distinguishable under common color vision deficiencies.
- **Semantic HTML5 and WAI-ARIA Authoring Practices**: Pair HTMX hypermedia views with native elements (`<form>`, `<table>`, `<button>`, `<details>`) and `aria-live="polite"` regions for live WebSocket report updates.
- **CSS custom properties and `@media print`**: Define theme colors with plain CSS custom properties (`:root`) in `crates/veda-web` and a small `Palette` struct in `crates/veda-tui`, with no token compiler. Ship a black-on-white `@media print` stylesheet so any shared report prints or saves to PDF cleanly for a shop service desk.

## Visual rules

- **Tonal borderless instrument chrome**: Separate panels, active tabs, and selected findings through subtle luminance shifts instead of thin borders around controls. Avoid floating cards and pill badges. Keep sidebar text and table values neutral except for the single flagged anomaly value and status dot.
- **Monospace alignment**: Use monospace `tabular-nums` for every numeric reading, frame index, timestamp, and unit so values align vertically and never jitter while scrubbing.
- **Ghostty Apple System Colors (Dark default and Light mode)** shared across `crates/veda-web` (`:root` CSS custom properties) and `crates/veda-tui` (`Palette` struct):
  - **Apple Dark (default)**: `--bg: #1e1e1e`, `--surface-1: #252526`, `--surface-2: #2f2f31`, `--surface-active: #3f638b`, `--hairline: rgba(255, 255, 255, 0.08)`, `--text: #ffffff`, `--text-2: #98989d`, `--text-3: #6e6e73`, `--accent: #0a84ff`. Calm traces: `--c-trim: #cdac08`, `--c-map: #479ec2`, `--c-lam: #26a439`, `--c-frp: #9647bf`.
  - **Apple Light (daylight and print)**: `--bg: #feffff`, `--surface-1: #f5f5f7`, `--surface-2: #eaeaee`, `--surface-active: #abd8ff`, `--hairline: rgba(0, 0, 0, 0.08)`, `--text: #1a1a1a`, `--text-2: #5c5c60`, `--text-3: #8e8e93`, `--accent: #0869cb`. High-contrast traces: `--c-trim: #b58900`, `--c-map: #0869cb`, `--c-lam: #26a439`, `--c-frp: #9647bf`.
- **Never encode meaning with color alone**: Always pair urgency indicators (`Info`, `Monitor`, `Service Soon`, `Stop Driving`) with explicit text labels, and distinguish overlapping chart traces with line styles or markers in addition to color.

## Web layout (`crates/veda-web`)

The shared report view (`/reports/{token}`) is the primary interface. Prototype web screens locally in Docker using OpenDesign (`make design-up` at `http://127.0.0.1:7456`) with this `DESIGN.md` as the brand contract, then port the resulting HTML and CSS into Laravel Rust Jinja templates and HTMX fragments.

- **Borderless toolbar**: Shows the wordmark, session filename, frame and channel counts, sanitization and guardrail status, a quiet urgency dot with text label, a tonal **Plain English** and **Shop Tech** segmented control (HTMX fragment swap), a ghost **Export** control (CSV, JSON, MDF4, and Print), and one primary **Copy link** action. Shop share links default to **Shop Tech** while keeping the toggle available.
- **Left findings and summary sidebar**: Uses a tonal segmented switch (**Report**, **Channels**, **Scatter**), a borderless tonal summary block, selectable verified findings with frame references, and a compact neutral airflow bin table.
- **Dedicated `REGIONS` marker track**: Places named drive regions (such as KOEO, boost, and idle windows) in a dedicated horizontal strip directly below the time ruler so labels never collide with waveforms or lane headers.
- **Single-unit synchronized `uPlot` lanes**: Gives each physical unit its own stacked lane with one continuous vertical cursor line across every lane. Each lane has a dedicated header row showing channel name, live cursor value, and min and max range above a clean plot canvas so washes and traces never bleed into text.
- **Physical reference baselines and honest null gaps**: Draws dashed reference baselines directly on each lane (such as ideal zero trim, barometric pressure, and stoichiometry). Never connects lines across missing or uninitialized samples.
- **Selected-window neutral wash**: Highlights only the currently selected finding window with an ultra-subtle neutral wash strictly inside the waveform plot area instead of loud full-height colored curtains.
- **Bottom timeline minimap scrubber**: Anchors a full-drive overview strip along the bottom edge with cursor frame metadata on the left and the active window brush on the right.
- **Binary File Inspector and Playground (`/inspector` and `/sessions/{id}/inspector`)**: Uses the matte, zero-border, zero-gradient Floating Islands layout defined in `docs/DesignPrinciples.md` (`#111214` dark / `#e6e7ec` light canvas) with a left Files & Regions island, a primary center island switching between `Hex + ASCII`, `Structured Builder`, and `Sanitizer Diff`, a docked `Live Validator` drawer with clickable byte-offset diagnostics and one-click quick-fixes, and a right `Parsed Structure` + language-agnostic `Data Inspector` island (`LE | BE`, `Dec | Hex`, bit breakdown, `Copy Hex` / `Copy Bytes`).
- **Mobile ergonomics**: Keep the urgency strip and register toggle sticky at the top, stack the summary and findings cleanly above full-width touch-pannable single-unit charts, and avoid horizontal page overflow.

## Terminal layout (`crates/veda-tui`)

- **Terminal density**: Use compact split panes with zero browser-style margins or card gaps, sharing the Studio Dark palette from above.
- **Consistent layout**: Keep a one-line top status bar showing the active session, frame cursor, active register (`[PLAIN]` or `[TECH]`), urgency text, and the `?` help hint. Pair a left channel or findings list with right-hand sparklines and binned tables.
- **Consistent Neovim-style keybindings across all screens**:
  - Navigation: `h`, `j`, `k`, `l`, `gg`, `G`, `Ctrl-d`, `Ctrl-u`, and `Tab` or `Shift-Tab` to switch panes.
  - Actions: `/` to filter, `r` to toggle Plain English and Shop Tech, `Enter` to jump to a finding's evidence window, `?` or `:help` to open the keybinding help overlay, and `q` to quit.
- **Multi-OS support**: Verify terminal rendering and key handling across Linux, macOS, and Windows.
