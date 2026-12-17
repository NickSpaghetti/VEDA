#![forbid(unsafe_code)]

//! Headless `opentui::testing::TestApp` integration tests for `veda-tui`
//! covering launcher, Neovim keybindings, sparklines, bins, and validated reports.

use std::fs;
use std::path::{Path, PathBuf};

use opentui::testing::TestApp;
use veda_tui::{
    ActivePane, BinView, LayoutTier, Register, Screen, TuiError, TuiState, build_tui,
    format_elapsed_ms, help_entries, load_session_in_process, load_validated_report,
    nice_axis_bounds, sanitize_for_terminal, scroll_window,
};

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
}

fn fixture(name: &str) -> PathBuf {
    fixtures_dir().join(name)
}

#[test]
fn opens_tc_and_csv_in_process_and_handles_neovim_navigation_and_bins()
-> Result<(), Box<dyn std::error::Error>> {
    let (name, session) = load_session_in_process(&fixture("sample_lsx9.tc"))?;
    let app = TestApp::new(110, 32);
    let state = build_tui(&app, TuiState::new(name, session));

    let frame = app.render();
    assert!(frame.row(0).contains("VEDA TUI"));
    assert!(frame.row(0).contains("sample_lsx9.tc"));
    assert!(frame.row(0).contains("[TECH]"));

    // Default selects Intake MAP (index 1); j/G/gg navigate cleanly.
    assert_eq!(state.borrow().selected_channel, 1);
    app.press("j");
    assert_eq!(state.borrow().selected_channel, 2);
    app.press("shift+g");
    assert_eq!(state.borrow().selected_channel, 3);
    app.press("g");
    app.press("g");
    assert_eq!(state.borrow().selected_channel, 0);
    // Wrap-around: pressing k at top wraps to bottom, pressing j at bottom wraps to top.
    app.press("k");
    assert_eq!(state.borrow().selected_channel, 3);
    app.press("j");
    assert_eq!(state.borrow().selected_channel, 0);

    // No middle-dot separators anywhere on screen.
    let all_rows: String = (0..32).map(|r| frame.row(r)).collect::<Vec<_>>().join("\n");
    assert!(!all_rows.contains('·'));

    // l / h frame scrubbing
    app.press("l");
    app.press("l");
    assert_eq!(state.borrow().cursor_frame, 2);
    app.press("h");
    assert_eq!(state.borrow().cursor_frame, 1);

    // b cycles deterministic diagnostic bin view
    assert_eq!(state.borrow().bin_view, BinView::Airflow);
    app.press("b");
    assert_eq!(state.borrow().bin_view, BinView::Map);
    app.press("b");
    assert_eq!(state.borrow().bin_view, BinView::Rpm);

    // Tab switches active pane; r toggles register
    app.press("tab");
    assert_eq!(state.borrow().active_pane, ActivePane::Bins);
    app.press("tab");
    assert_eq!(state.borrow().active_pane, ActivePane::Findings);
    app.press("r");
    assert_eq!(state.borrow().register, Register::Plain);

    // CSV also loads cleanly in-process.
    let (_csv_name, csv_session) = load_session_in_process(&fixture("sample_obd2.csv"))?;
    assert_eq!(csv_session.frame_count(), 4);
    Ok(())
}

#[test]
fn help_overlay_and_filter_work_consistently() -> Result<(), Box<dyn std::error::Error>> {
    let (name, session) = load_session_in_process(&fixture("sample_lsx9.tc"))?;
    let app = TestApp::new(110, 32);
    let state = build_tui(&app, TuiState::new(name, session));

    app.press("?");
    assert!(state.borrow().show_help);
    let rendered = app.render();
    let full_text: String = (0..32)
        .map(|r| rendered.row(r))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(full_text.contains("Keybindings"));
    assert!(full_text.contains("ACTIVE PANE: [1] CHANNELS"));
    assert!(full_text.contains("GRAPH & ZOOM"));

    app.press("escape");
    assert!(!state.borrow().show_help);

    // Pressing `i` opens the inline Sensor Guide overlay for the selected channel.
    app.press("i");
    assert!(state.borrow().show_sensor_info);
    let info_text = app.render().text();
    assert!(info_text.contains("Sensor Guide"));
    assert!(info_text.contains("Normal context"));
    app.press("escape");
    assert!(!state.borrow().show_sensor_info);

    app.press(":");
    app.type_text("help");
    app.press("return");
    assert!(state.borrow().show_help);
    app.press("escape");

    app.press("/");
    app.type_text("map");
    app.press("return");
    assert_eq!(state.borrow().filtered_channel_indices().len(), 1);

    // <Space>o opens the interactive launcher from the workbench, Esc returns.
    app.press("space");
    app.press("o");
    assert_eq!(state.borrow().screen, Screen::Launcher);
    app.press("escape");
    assert_eq!(state.borrow().screen, Screen::Workbench);

    app.press("q");
    assert!(state.borrow().should_quit);
    Ok(())
}

#[test]
fn validated_report_toggles_register_jumps_to_evidence_and_refuses_invalid()
-> Result<(), Box<dyn std::error::Error>> {
    let (name, session) = load_session_in_process(&fixture("sample_lsx9.tc"))?;
    let tmp_dir = std::env::temp_dir().join("veda_tui_report_test");
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir)?;

    let valid_path = tmp_dir.join("valid_report.json");
    fs::write(
        &valid_path,
        r#"{
            "schema_version": "1.0.0",
            "session_id": "sample_lsx9",
            "urgency": "monitor",
            "overview": {"plain_english": "Owner summary text.", "technical": "Tech summary text."},
            "findings": [{
                "id": "obs_boost",
                "category": "observed",
                "title": {"plain_english": "Healthy boost", "technical": "Peak MAP 175 kPa"},
                "detail": {"plain_english": "Looks good.", "technical": "Max MAP 175.0 kPa F2-F4."},
                "evidence": [{
                    "kind": "frame_range",
                    "channel": "Intake MAP",
                    "start_frame": 2,
                    "end_frame": 4,
                    "metric": "max",
                    "value": 175.0,
                    "unit": "kPa"
                }]
            }]
        }"#,
    )?;

    let bad_path = tmp_dir.join("bad_report.json");
    fs::write(
        &bad_path,
        r#"{
            "schema_version": "1.0.0",
            "session_id": "sample_lsx9",
            "urgency": "service_soon",
            "overview": {"plain_english": "Bad", "technical": "Bad"},
            "findings": [{
                "id": "obs_fake",
                "category": "observed",
                "title": {"plain_english": "Fake", "technical": "Fake"},
                "detail": {"plain_english": "Wrong", "technical": "Wrong"},
                "evidence": [{
                    "kind": "frame_range",
                    "channel": "Intake MAP",
                    "start_frame": 1,
                    "end_frame": 4,
                    "metric": "max",
                    "value": 999.0,
                    "unit": "kPa"
                }]
            }]
        }"#,
    )?;

    // Refuses unvalidated report.
    assert!(load_validated_report(&session, &bad_path).is_err());

    // Loads validated report and mounts TUI.
    let report = load_validated_report(&session, &valid_path)?;
    let app = TestApp::new(110, 32);
    let state = build_tui(
        &app,
        TuiState::new(name, session).with_validated_report(report),
    );

    let tech_frame = app.render();
    let tech_text: String = (0..32)
        .map(|r| tech_frame.row(r))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(tech_text.contains("Peak MAP 175 kPa"));

    // Toggle to Plain English with `r`.
    app.press("r");
    let plain_frame = app.render();
    let plain_text: String = (0..32)
        .map(|r| plain_frame.row(r))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(plain_text.contains("Healthy boost"));

    // Focus Findings pane and press Enter -> jumps cursor straight to F2!
    app.press("tab");
    app.press("tab");
    assert_eq!(state.borrow().active_pane, ActivePane::Findings);
    app.press("return");
    assert_eq!(state.borrow().cursor_frame, 2);
    assert_eq!(state.borrow().evidence_window, Some((2, 4)));

    let _ = fs::remove_dir_all(&tmp_dir);
    Ok(())
}

#[test]
fn launcher_supports_bash_tab_autocomplete_and_opens_fixture() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let app = TestApp::new(110, 32);
    let state = build_tui(&app, TuiState::launcher(repo_root));

    assert_eq!(state.borrow().screen, Screen::Launcher);

    // Type `fix` + Tab -> completes `fixtures/`!
    app.press("/");
    app.type_text("fix");
    app.press("tab");
    assert_eq!(state.borrow().filter_query, "fixtures/");

    // Type `sample_l` + Tab -> completes common prefix `fixtures/sample_lsx`!
    app.type_text("sample_l");
    app.press("tab");
    assert_eq!(state.borrow().filter_query, "fixtures/sample_lsx");

    // Type `9` + Tab -> completes `fixtures/sample_lsx9.tc`, Enter opens Workbench!
    app.type_text("9");
    app.press("tab");
    assert_eq!(state.borrow().filter_query, "fixtures/sample_lsx9.tc");
    app.press("return");

    assert_eq!(state.borrow().screen, Screen::Workbench);
    assert_eq!(state.borrow().session_name, "sample_lsx9.tc");
}

#[test]
fn responsive_tiers_column_headers_and_selected_label_scroll()
-> Result<(), Box<dyn std::error::Error>> {
    // Pure marquee helper: short labels stay unchanged, long labels pause then scroll.
    assert_eq!(scroll_window("Engine RPM", 16, 5), "Engine RPM");
    let long_lbl = "Absolute Throttle Position Sensor B";
    assert_eq!(scroll_window(long_lbl, 12, 0), "Absolute Thr");
    assert_eq!(scroll_window(long_lbl, 12, 4), "bsolute Thro");

    // Nice rounded Y-axis bounds and readable elapsed time formatting.
    assert_eq!(nice_axis_bounds(20.0, 171.0), (0.0, 200.0));
    assert_eq!(format_elapsed_ms(167_000), "2:47");
    assert_eq!(format_elapsed_ms(334_000), "5:34");

    // Tall terminal shows column headers (CHANNEL / VALUE in Tech, SENSOR / NOW in Plain).
    let (name, session) = load_session_in_process(&fixture("sample_lsx9.tc"))?;
    let tall_app = TestApp::new(110, 32);
    let tall_state = build_tui(&tall_app, TuiState::new(name.clone(), session));
    assert_eq!(tall_state.borrow().layout_tier, LayoutTier::Tall);
    let tall_frame = tall_app.render();
    let tall_text: String = (0..32)
        .map(|r| tall_frame.row(r))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(tall_text.contains("CHANNEL") && tall_text.contains("VALUE"));

    tall_app.press("r");
    let plain_frame = tall_app.render();
    let plain_text: String = (0..32)
        .map(|r| plain_frame.row(r))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(plain_text.contains("SENSOR") && plain_text.contains("NOW"));
    assert!(plain_frame.row(0).contains("Time "));
    assert!(plain_text.contains("0:00"));
    assert!(!plain_text.contains("F0 ("));
    // Braille waveform or vertical crosshair rendered in chart.
    assert!(
        plain_text
            .chars()
            .any(|c| ('\u{2800}'..='\u{28ff}').contains(&c))
    );

    // Peak jump `p` moves cursor to Intake MAP's peak (frame 4 in sample_lsx9.tc).
    tall_app.press("p");
    assert_eq!(tall_state.borrow().cursor_frame, 4);

    // Compact tiled terminal (80x12) switches to tabbed single-pane mode with 1-4 shortcuts.
    let (_name2, session2) = load_session_in_process(&fixture("sample_lsx9.tc"))?;
    let compact_app = TestApp::new(80, 12);
    let compact_state = build_tui(&compact_app, TuiState::new(name, session2));
    assert_eq!(compact_state.borrow().layout_tier, LayoutTier::Compact);
    let compact_frame = compact_app.render();
    assert!(compact_frame.row(1).contains("[1] Channels"));
    assert!(compact_frame.row(1).contains("[2] Graph"));

    compact_app.press("2");
    assert_eq!(compact_state.borrow().active_pane, ActivePane::Chart);
    compact_app.press("3");
    assert_eq!(compact_state.borrow().active_pane, ActivePane::Bins);
    compact_app.press("4");
    assert_eq!(compact_state.borrow().active_pane, ActivePane::Findings);
    compact_app.press("1");
    assert_eq!(compact_state.borrow().active_pane, ActivePane::Channels);

    // Security & robustness checks: control/bidi stripping, non-regular file rejection,
    // and valid help groups.
    let dirty = "hello\x1b]0;title\x07\nworld\t\u{202E}evil";
    let clean = sanitize_for_terminal(dirty);
    assert!(!clean.contains('\x1b'));
    assert!(!clean.contains('\n'));
    assert!(!clean.contains('\t'));
    assert!(!clean.contains('\u{202E}'));

    assert!(matches!(
        load_session_in_process(Path::new("/dev/zero")),
        Err(TuiError::NonRegularFile { .. })
    ));

    for entry in help_entries() {
        assert!(matches!(
            entry.group,
            "Navigate" | "Graph & Zoom" | "Files & Reports"
        ));
    }

    // Tiny 20x8 terminal renders without panicking.
    let (_n3, s3) = load_session_in_process(&fixture("sample_lsx9.tc"))?;
    let tiny_app = TestApp::new(20, 8);
    let _tiny_state = build_tui(&tiny_app, TuiState::new("tiny.tc".to_owned(), s3));
    let _ = tiny_app.render();

    // Categorical values with carriage returns/newlines never inject extra rows in [2].
    let mut dirty_session = veda_core::Session::new(
        veda_core::SessionMetadata::new(
            veda_core::SourceFormat::Csv,
            veda_core::VehicleProtocol::Obd2,
        ),
        vec![0],
    );
    let mut cat = veda_core::CategoricalColumn::new();
    cat.push(Some("OK\rFAKE\nLINE"))?;
    dirty_session.add_channel(veda_core::Channel::categorical(
        veda_core::ChannelId::new("status")?,
        "Status",
        cat,
    ))?;
    let chart = veda_tui::build_channel_chart(
        &dirty_session,
        Some(0),
        0,
        None,
        None,
        None,
        Register::Tech,
        7,
        60,
    );
    assert!(!chart.body.contains('\r'));
    assert!(!chart.body.contains('\n'));

    Ok(())
}

#[test]
fn pinning_multiple_channels_and_regions_track_navigation() -> Result<(), Box<dyn std::error::Error>>
{
    let (name, session) = load_session_in_process(&fixture("sample_lsx9.tc"))?;
    let app = TestApp::new(110, 32);
    let state = build_tui(&app, TuiState::new(name, session));

    // Driving-phase REGIONS track is computed and rendered above the Braille chart.
    assert_ne!(state.borrow().driving_regions.len(), 0);
    let initial_text = app.render().text();
    assert!(initial_text.contains("REGIONS"));

    // Press Space in [1] CHANNELS to pin 3 channels into synchronized stacked lanes.
    assert_eq!(state.borrow().active_pane, ActivePane::Channels);
    app.press("space");
    assert_eq!(state.borrow().pinned_channels.len(), 1);
    app.press("j");
    app.press("space");
    assert_eq!(state.borrow().pinned_channels.len(), 2);
    app.press("j");
    app.press("space");
    assert_eq!(state.borrow().pinned_channels.len(), 3);

    // A 4th pin is cleanly rejected while keeping the 3 pinned lanes intact.
    app.press("j");
    app.press("space");
    assert_eq!(state.borrow().pinned_channels.len(), 3);
    assert!(
        state
            .borrow()
            .status_message
            .as_deref()
            .is_some_and(|m| m.contains("Max 3"))
    );

    let stacked_text = app.render().text();
    assert!(stacked_text.contains("PINNED (3/3)"));
    assert!(stacked_text.contains("[P2]"));
    assert!(stacked_text.contains("[P3]"));

    // Synchronized scrub and zoom keep all pinned lanes aligned.
    app.press("L");
    let scrubbed = state.borrow().cursor_frame;
    assert!(scrubbed > 0);

    // Region jump `]r` and `[r` move the cursor between detected driving phases.
    let region_count = state.borrow().driving_regions.len();
    if region_count >= 2 {
        app.press("]");
        app.press("r");
        let after_next = state.borrow().cursor_frame;
        assert!(
            state
                .borrow()
                .driving_regions
                .iter()
                .any(|r| r.start_frame.as_usize() == after_next)
        );
        app.press("[");
        app.press("r");
        let after_prev = state.borrow().cursor_frame;
        assert!(
            state
                .borrow()
                .driving_regions
                .iter()
                .any(|r| r.start_frame.as_usize() == after_prev)
        );
    }

    // Pressing Space on an already-pinned channel unpins it.
    app.press("k");
    app.press("space");
    assert_eq!(state.borrow().pinned_channels.len(), 2);

    Ok(())
}

#[test]
fn side_by_side_recording_comparison_shows_deltas_in_both_registers()
-> Result<(), Box<dyn std::error::Error>> {
    let bytes_a = veda_core::inspect::build_tc_draft(&veda_core::dtc::synthesize_fault_draft(
        veda_core::dtc::SyntheticFaultKind::P0171LeanIdle,
    ));
    let bytes_b = veda_core::inspect::build_tc_draft(&veda_core::dtc::synthesize_fault_draft(
        veda_core::dtc::SyntheticFaultKind::P0172RichMixture,
    ));
    let session_a = veda_core::parse_tc(&bytes_a)?;
    let session_b = veda_core::parse_tc(&bytes_b)?;

    let app = TestApp::new(110, 32);
    let state = build_tui(
        &app,
        TuiState::new("drive_a.tc".to_owned(), session_a)
            .with_comparison_session("drive_b.tc".to_owned(), session_b),
    );

    // Shop Tech register shows `vs` in top bar, stacked [A:] / [B:] waveforms,
    // DELTA (B-A) in [3], and COMPARISON SUMMARY in [4].
    let tech_text = app.render().text();
    assert!(tech_text.contains("drive_a.tc vs drive_b.tc"));
    assert!(tech_text.contains("[A:drive_a.tc]"));
    assert!(tech_text.contains("[B:drive_b.tc]"));
    assert!(tech_text.contains("[COMPARE]"));
    assert!(tech_text.contains("DELTA (B-A)"));
    assert!(tech_text.contains("COMPARISON SUMMARY"));

    // Toggle to Plain English (`r`) -> zero abbreviations, CHANGE column and Plain summary.
    app.press("r");
    let plain_text = app.render().text();
    assert!(plain_text.contains("DRIVE A"));
    assert!(plain_text.contains("CHANGE"));
    assert!(plain_text.contains("Drive A (drive_a.tc) vs Drive B (drive_b.tc)"));

    // Pressing `c` opens the interactive launcher in COMPARE LAUNCHER mode.
    app.press("c");
    assert_eq!(state.borrow().screen, Screen::Launcher);
    assert!(state.borrow().launcher_compare_mode);
    let launcher_text = app.render().text();
    assert!(launcher_text.contains("COMPARE LAUNCHER"));
    app.press("escape");
    assert_eq!(state.borrow().screen, Screen::Workbench);
    assert!(!state.borrow().launcher_compare_mode);

    // `:uncompare` exits comparison mode cleanly.
    app.press(":");
    app.type_text("uncompare");
    app.press("return");
    assert!(state.borrow().compare_session.is_none());
    let single_text = app.render().text();
    assert!(!single_text.contains("COMPARISON SUMMARY"));

    Ok(())
}

#[test]
fn toml_theme_config_supports_presets_named_themes_overrides_and_malformed_hex_fallbacks() {
    use opentui::prelude::Color;
    use veda_tui::{Palette, ThemeConfig, parse_hex_color};

    // Valid & malformed hex parsing (zero regex).
    assert_eq!(
        parse_hex_color("#1a1b26"),
        Some(Color::rgb(0x1a, 0x1b, 0x26))
    );
    assert_eq!(
        parse_hex_color("c0caf5"),
        Some(Color::rgb(0xc0, 0xca, 0xf5))
    );
    assert_eq!(parse_hex_color("#zzzzzz"), None);
    assert_eq!(parse_hex_color("#123"), None);
    assert_eq!(parse_hex_color(""), None);

    // Missing/empty config falls back cleanly to apple-dark.
    let empty = ThemeConfig::parse_toml("");
    assert_eq!(Palette::resolve(&empty, None, None), Palette::apple_dark());
    assert_eq!(
        Palette::resolve(&empty, Some("apple-light"), None),
        Palette::apple_light()
    );

    // Named user theme + partial overrides (both hyphenated and underscored keys)
    // + malformed hex safely ignored.
    let raw = r##"
theme = "tokyo-night"
surface-1 = "#24283b"

[colors]
trace_0 = "#e0af68"
trace-1 = "#nothex"

[themes.tokyo-night]
background = "#1a1b26"
foreground = "#c0caf5"
trace-2 = "#9ece6a"
"##;
    let cfg = ThemeConfig::parse_toml(raw);
    let resolved = Palette::resolve(&cfg, None, None);
    assert_eq!(resolved.bg, Color::rgb(0x1a, 0x1b, 0x26));
    assert_eq!(resolved.text, Color::rgb(0xc0, 0xca, 0xf5));
    assert_eq!(resolved.surface_1, Color::rgb(0x24, 0x28, 0x3b));
    assert_eq!(resolved.c_trim, Color::rgb(0xe0, 0xaf, 0x68));
    assert_eq!(resolved.c_lam, Color::rgb(0x9e, 0xce, 0x6a));
    // Malformed `trace-1 = "#nothex"` falls back cleanly to apple-dark's c_map.
    assert_eq!(resolved.c_map, Palette::apple_dark().c_map);

    // Precedence: --theme > VEDA_THEME > config.theme (empty/whitespace ignored per tier).
    let via_empty_env = Palette::resolve(&cfg, None, Some("   "));
    assert_eq!(via_empty_env, resolved);
    let via_empty_cli = Palette::resolve(&cfg, Some(""), None);
    assert_eq!(via_empty_cli, resolved);
    let via_env = Palette::resolve(&cfg, None, Some("apple-light"));
    assert_eq!(via_env.bg, Palette::apple_light().bg);
    let via_cli = Palette::resolve(&cfg, Some("apple-dark"), Some("apple-light"));
    assert_eq!(via_cli.bg, Palette::apple_dark().bg);

    // Case-insensitive named theme lookup & explicit `base = "apple-light"` without
    // false positives on names like "moonlight".
    let mixed = ThemeConfig::parse_toml(
        r##"
[themes.Moonlight]
background = "#101018"

[themes.Paper]
base = "apple-light"
accent = "#ff5500"
"##,
    );
    let moon = Palette::resolve(&mixed, Some("moonlight"), None);
    assert_eq!(moon.bg, Color::rgb(0x10, 0x10, 0x18));
    assert_eq!(moon.text, Palette::apple_dark().text);
    let paper = Palette::resolve(&mixed, Some("PAPER"), None);
    assert_eq!(paper.bg, Palette::apple_light().bg);
    assert_eq!(paper.accent, Color::rgb(0xff, 0x55, 0x00));

    // File loader security bounds: missing file, directory, non-UTF-8, and oversized file.
    let tmp = std::env::temp_dir().join(format!("veda_tui_cfg_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let _ = std::fs::create_dir_all(&tmp);

    assert_eq!(
        veda_tui::load_palette_with_env(None, None, Some(&tmp.join("missing.toml"))),
        Palette::apple_dark()
    );
    assert_eq!(
        veda_tui::load_palette_with_env(None, None, Some(&tmp)),
        Palette::apple_dark()
    );
    let bad_utf8 = tmp.join("bad_utf8.toml");
    let _ = std::fs::write(&bad_utf8, [0xffu8, 0xfe, 0xfd]);
    assert_eq!(
        veda_tui::load_palette_with_env(None, None, Some(&bad_utf8)),
        Palette::apple_dark()
    );
    let oversized = tmp.join("oversized.toml");
    let big = format!(
        "theme = \"apple-light\"\n# {}\n",
        "a".repeat(usize::try_from(veda_tui::MAX_CONFIG_BYTES).unwrap_or(65_536) + 16)
    );
    let _ = std::fs::write(&oversized, big);
    assert_eq!(
        veda_tui::load_palette_with_env(None, None, Some(&oversized)),
        Palette::apple_dark()
    );
    let _ = std::fs::remove_dir_all(&tmp);

    // Syntax-broken TOML falls back safely to apple-dark without panicking.
    let broken = ThemeConfig::parse_toml("theme = [unterminated");
    assert_eq!(Palette::resolve(&broken, None, None), Palette::apple_dark());
}

#[test]
fn tui_ex_commands_verify_and_preview_wasm_plugins() -> Result<(), Box<dyn std::error::Error>> {
    let (_name, session) = load_session_in_process(&fixture("sample_lsx9.tc"))?;
    let app = TestApp::new(120, 40);
    let state = build_tui(&app, TuiState::new("sample_lsx9.tc".to_owned(), session));
    let _ = app.render();

    let e85_wasm = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("examples")
        .join("wasm-plugins")
        .join("foobar-e85-blend")
        .join("foobar-e85-blend.wasm");

    // 1. `:plugin-verify <path.wasm>` validates the packed WASM binary and opens the overlay.
    app.press(":");
    app.type_text(&format!("plugin-verify {}", e85_wasm.display()));
    app.press("return");
    assert!(state.borrow().plugin_overlay.is_some());
    let verify_screen = app.render().text();
    assert!(verify_screen.contains("foobar-e85-blend"));
    assert!(verify_screen.contains("Valid WASM Plugin"));

    app.press("escape");
    assert!(state.borrow().plugin_overlay.is_none());

    // 2. `:plugin <path.wasm>` runs render_panel in wasmi and previews plain text in the TUI.
    app.press(":");
    app.type_text(&format!("plugin {}", e85_wasm.display()));
    app.press("return");
    assert!(state.borrow().plugin_overlay.is_some());
    let plugin_screen = app.render().text();
    assert!(plugin_screen.contains("E85 Blend Advisor"));
    assert!(plugin_screen.contains("Target Mix: E50"));

    app.press("escape");
    assert!(state.borrow().plugin_overlay.is_none());

    Ok(())
}
