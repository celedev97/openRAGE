use std::time::Duration;

use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};

use super::*;
use crate::test_env::main_window;

fn shown(ui: &AppWindow) {
    ui.show().expect("the testing backend shows the window");
    slint::platform::update_timers_and_animations();
}

fn press(ui: &AppWindow, label: &str) {
    ElementHandle::find_by_accessible_label(ui, label)
        .next()
        .unwrap_or_else(|| panic!("no element labelled {label:?}"))
        .invoke_accessible_default_action();
}

fn present(ui: &AppWindow, label: &str) -> bool {
    ElementHandle::find_by_accessible_label(ui, label).next().is_some()
}

/// A main window with the tours wired, showing the File Explorer's tour.
fn touring() -> AppWindow {
    let ui = main_window();
    wire(&ui);
    ui.set_tour(FILES.into());
    shown(&ui);
    ui
}

#[test]
fn a_tour_is_due_until_seen_or_turned_off() {
    let mut cfg = Config::default();
    assert!(due(&cfg, FILES));
    mark_seen(&mut cfg, FILES);
    mark_seen(&mut cfg, FILES);
    assert_eq!(cfg.tours_seen, [FILES], "a tour is noted once");
    assert!(!due(&cfg, FILES));
    assert!(due(&cfg, "viewer"), "other tours are still due");
    cfg.tours_off = Some(true);
    assert!(!due(&cfg, "viewer"));
    reset(&mut cfg);
    assert!(due(&cfg, FILES) && due(&cfg, "viewer"));
}

#[test]
fn reading_the_tour_to_its_end_marks_it_seen() {
    let ui = touring();
    assert!(present(&ui, "Skip this tour (Esc)"));
    assert!(!present(&ui, "Back"), "no way back from the first step");
    for _ in 0..6 {
        press(&ui, "Next");
        shown(&ui);
    }
    assert_eq!(ui.get_tour_index(), 6);
    press(&ui, "Back");
    shown(&ui);
    assert_eq!(ui.get_tour_index(), 5);
    press(&ui, "Next");
    shown(&ui);
    press(&ui, "Done");
    shown(&ui);
    assert_eq!(ui.get_tour(), "");
    assert!(!present(&ui, "Skip this tour (Esc)"));
    assert!(with_app(|a| !due(&a.cfg, FILES)));
    assert!(ui.get_tours_auto(), "the other tours still start");
}

#[test]
fn skipping_a_tour_marks_only_that_tour_seen() {
    let ui = touring();
    press(&ui, "Skip this tour (Esc)");
    assert_eq!(ui.get_tour(), "");
    assert!(with_app(|a| !due(&a.cfg, FILES) && due(&a.cfg, "viewer")));
}

#[test]
fn show_no_more_tours_turns_them_all_off_and_settings_bring_them_back() {
    let ui = touring();
    press(&ui, "Show no more tours");
    assert_eq!(ui.get_tour(), "");
    assert!(!ui.get_tours_auto());
    assert!(with_app(|a| a.cfg.tours_off == Some(true) && !due(&a.cfg, "viewer")));
    ui.invoke_tours_auto_changed(true);
    assert!(with_app(|a| a.cfg.tours_off.is_none() && due(&a.cfg, "viewer")));
    ui.invoke_tour_done(FILES.into());
    ui.invoke_tours_auto_changed(false);
    ui.invoke_tours_reset();
    assert!(ui.get_tours_auto());
    assert!(with_app(|a| a.cfg.tours_seen.is_empty() && due(&a.cfg, FILES)));
}

#[test]
fn the_files_tour_starts_on_its_own_only_while_due() {
    let ui = main_window();
    wire(&ui);
    shown(&ui);
    offer_files(&ui);
    mock_elapsed_time(Duration::from_millis(900));
    assert_eq!(ui.get_tour(), FILES);
    ui.invoke_tour_done(FILES.into());
    ui.set_tour("".into());
    offer_files(&ui);
    mock_elapsed_time(Duration::from_millis(900));
    assert_eq!(ui.get_tour(), "", "a seen tour does not start again on its own");
}

#[test]
fn the_settings_list_starts_and_resets_a_single_tour() {
    let ui = main_window();
    wire(&ui);
    let row = |ui: &AppWindow| {
        use slint::Model;
        ui.get_tour_rows().iter().find(|r| r.id == FILES).expect("the File Explorer's row")
    };
    assert!(!row(&ui).seen && row(&ui).can_start);
    ui.invoke_tour_done(FILES.into());
    assert!(row(&ui).seen);
    ui.set_section(10);
    ui.invoke_tour_start(FILES.into());
    assert_eq!((ui.get_section(), ui.get_tour().as_str()), (0, FILES), "it shows its view and starts");
    ui.invoke_tour_reset(FILES.into());
    assert!(!row(&ui).seen);
    assert!(with_app(|a| due(&a.cfg, FILES)));
}

/// A viewer window on the testing backend, wired to the main window's tours.
fn viewer(ui: &AppWindow, model: bool) -> ViewerWindow {
    let win = ViewerWindow::new().expect("the viewer builds");
    win.set_model_mode(model);
    wire_viewer(ui, &win);
    win.show().expect("the testing backend shows the viewer");
    mock_elapsed_time(Duration::from_millis(900));
    win
}

#[test]
fn the_viewer_tour_starts_once_for_a_model_and_shows_its_panel_for_its_step() {
    let ui = main_window();
    wire(&ui);
    let image = viewer(&ui, false);
    assert_eq!(image.get_tour(), "", "an image has no tour");
    let win = viewer(&ui, true);
    win.set_show_info(false);
    assert_eq!(win.get_tour(), VIEWER);
    win.invoke_start_tour();
    let step = |win: &ViewerWindow| {
        press_in(win, "Next");
        slint::platform::update_timers_and_animations();
        win.get_show_info()
    };
    assert!(!win.get_show_info(), "the details panel stays hidden until its step");
    assert_eq!(
        [step(&win), step(&win), step(&win), step(&win)],
        [false, false, true, false],
        "shown for its step only"
    );
    press_in(&win, "Next");
    press_in(&win, "Done");
    assert_eq!(win.get_tour(), "");
    assert!(!win.get_show_info(), "hidden again after the tour");
    assert!(with_app(|a| !due(&a.cfg, VIEWER) && due(&a.cfg, FILES)));
    assert_eq!(viewer(&ui, true).get_tour(), "", "a seen tour does not start again on its own");
}

#[test]
fn show_no_more_tours_in_the_viewer_reaches_the_settings() {
    let ui = main_window();
    wire(&ui);
    let win = viewer(&ui, true);
    press_in(&win, "Show no more tours");
    assert_eq!(win.get_tour(), "");
    assert!(!ui.get_tours_auto());
    assert!(with_app(|a| a.cfg.tours_off == Some(true)));
}

fn press_in(win: &ViewerWindow, label: &str) {
    ElementHandle::find_by_accessible_label(win, label)
        .next()
        .unwrap_or_else(|| panic!("no element labelled {label:?}"))
        .invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();
}
