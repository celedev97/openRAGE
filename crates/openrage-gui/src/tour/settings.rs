//! The tour of the settings window: the tabs and what each is for. It never starts on its own, only from its row
//! in Settings → Behaviour → Tours.

use super::*;

/// The tour of the settings window.
pub(crate) const ID: &str = "settings";

/// Hands the window's tour to the main window's settings; "Show no more tours" shows in the window at once.
pub(crate) fn wire(ui: &AppWindow, win: &SettingsWindow) {
    let w = ui.as_weak();
    win.on_tour_done(move |id| with_ui(&w, |ui| done(ui, &id)));
    let (w, own) = (ui.as_weak(), win.as_weak());
    win.on_tour_all_off(move || {
        with_ui(&w, all_off);
        if let Some(win) = own.upgrade() {
            win.set_tours_auto(false);
        }
    });
}

/// Opens the settings window (on the tab it shows, else on Behaviour with the list of tours) and starts the tour.
pub(crate) fn start(ui: &AppWindow) {
    let tab = crate::settings_ui::window().map_or(2, |win| win.get_settings_tab());
    crate::settings_ui::open(ui, tab);
    if let Some(win) = crate::settings_ui::window() {
        win.invoke_start_tour();
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};

    use super::*;
    use crate::settings_ui;
    use crate::test_env::main_window;

    fn press(win: &SettingsWindow, label: &str) {
        ElementHandle::find_by_accessible_label(win, label)
            .next()
            .unwrap_or_else(|| panic!("no element labelled {label:?}"))
            .invoke_accessible_default_action();
        slint::platform::update_timers_and_animations();
    }

    /// The main window with its tours wired, and the settings window opened on a tab and left alone a while.
    fn opened(tab: i32) -> (AppWindow, SettingsWindow) {
        let ui = main_window();
        crate::callbacks::wire_callbacks(&ui);
        settings_ui::open(&ui, tab);
        mock_elapsed_time(Duration::from_millis(900));
        (ui, settings_ui::window().expect("the settings window"))
    }

    #[test]
    fn the_tour_starts_only_from_its_row_shows_each_tab_and_ends_on_the_tab_it_began_on() {
        let (_ui, win) = opened(2);
        assert_eq!(win.get_tour(), "", "the settings tour never starts on its own");
        // Start in its row of Settings → Behaviour → Tours.
        assert!(slint::Model::iter(&win.get_tour_rows()).any(|r| r.id == ID && r.can_start));
        win.invoke_tour_start(ID.into());
        assert!(win.window().is_visible(), "the window stays open for its own tour");
        assert_eq!(win.get_tour(), ID);
        let mut tabs = vec![win.get_settings_tab()];
        for _ in 0..5 {
            press(&win, "Next");
            tabs.push(win.get_settings_tab());
        }
        assert_eq!(tabs, [0, 0, 1, 2, 3, 2], "each step shows its tab");
        press(&win, "Done");
        assert_eq!(win.get_tour(), "");
        assert_eq!(win.get_settings_tab(), 2, "the tab from before the tour");
        assert!(with_app(|a| !due(&a.cfg, ID) && due(&a.cfg, FILES)));
    }

    #[test]
    fn starting_from_the_main_window_opens_the_settings_on_the_tours() {
        let ui = main_window();
        crate::callbacks::wire_callbacks(&ui);
        ui.invoke_tour_start(ID.into());
        let win = settings_ui::window().expect("the settings window");
        assert_eq!(win.get_tour(), ID);
        press(&win, "Skip this tour (Esc)");
        assert_eq!(win.get_settings_tab(), 2, "back on the list of tours");
    }

    #[test]
    fn skipping_marks_only_this_tour_seen() {
        let (_ui, win) = opened(0);
        win.invoke_start_tour();
        press(&win, "Skip this tour (Esc)");
        assert_eq!(win.get_tour(), "");
        assert!(with_app(|a| !due(&a.cfg, ID) && due(&a.cfg, VIEWER)));
    }

    #[test]
    fn show_no_more_tours_unticks_the_tours_setting_in_the_window() {
        let (ui, win) = opened(0);
        win.invoke_start_tour();
        assert!(win.get_tours_auto());
        press(&win, "Show no more tours");
        assert_eq!(win.get_tour(), "");
        assert!(!win.get_tours_auto() && !ui.get_tours_auto());
        assert!(with_app(|a| a.cfg.tours_off == Some(true) && !due(&a.cfg, FILES)));
    }
}
