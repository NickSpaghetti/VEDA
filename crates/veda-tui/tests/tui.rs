#![forbid(unsafe_code)]

//! Headless `opentui::testing::TestApp` integration tests for `veda-tui`.

use std::path::{Path, PathBuf};

use opentui::testing::TestApp;
use veda_tui::{ActivePane, Register, TuiState, build_tui, load_session_in_process};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
        .join(name)
}

#[test]
fn opens_tc_and_csv_in_process_and_handles_neovim_navigation()
-> Result<(), Box<dyn std::error::Error>> {
    let (name, session) = load_session_in_process(&fixture("sample_lsx9.tc"))?;
    let app = TestApp::new(100, 30);
    let state = build_tui(&app, TuiState::new(name, session));

    let frame = app.render();
    assert!(frame.row(0).contains("VEDA TUI"));
    assert!(frame.row(0).contains("sample_lsx9.tc"));
    assert!(frame.row(0).contains("[TECH]"));

    // j / k / G / gg navigation
    app.press("j");
    assert_eq!(state.borrow().selected_channel, 1);
    app.press("shift+g");
    assert_eq!(state.borrow().selected_channel, 3);
    app.press("g");
    app.press("g");
    assert_eq!(state.borrow().selected_channel, 0);

    // l / h frame scrubbing
    app.press("l");
    app.press("l");
    assert_eq!(state.borrow().cursor_frame, 2);
    app.press("h");
    assert_eq!(state.borrow().cursor_frame, 1);

    // Tab switches active pane; r toggles register
    app.press("tab");
    assert_eq!(state.borrow().active_pane, ActivePane::Details);
    app.press("r");
    assert_eq!(state.borrow().register, Register::Plain);

    // CSV also loads cleanly in-process.
    let (_csv_name, csv_session) = load_session_in_process(&fixture("sample_obd2.csv"))?;
    assert_eq!(csv_session.frame_count(), 4);
    Ok(())
}

#[test]
fn help_overlay_opens_via_question_mark_and_colon_help_and_filter_narrows_channels()
-> Result<(), Box<dyn std::error::Error>> {
    let (name, session) = load_session_in_process(&fixture("sample_lsx9.tc"))?;
    let app = TestApp::new(100, 30);
    let state = build_tui(&app, TuiState::new(name, session));

    // `?` toggles help overlay on, Esc closes it.
    app.press("?");
    assert!(state.borrow().show_help);
    let rendered = app.render();
    let full_text: String = (0..30)
        .map(|r| rendered.row(r))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(full_text.contains("Keybindings"));

    app.press("escape");
    assert!(!state.borrow().show_help);

    // `:help` opens help overlay.
    app.press(":");
    app.type_text("help");
    app.press("return");
    assert!(state.borrow().show_help);
    app.press("escape");
    assert!(!state.borrow().show_help);

    // `/` filter narrows visible channels to Intake MAP.
    app.press("/");
    app.type_text("map");
    app.press("return");
    assert_eq!(state.borrow().filtered_channel_indices().len(), 1);

    // `q` sets quit flag.
    app.press("q");
    assert!(state.borrow().should_quit);
    Ok(())
}
