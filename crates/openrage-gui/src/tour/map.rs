//! The tour of a map (a scene window showing a map, not a cutscene): the beta note, the camera, the View
//! panel's sections and the export. It starts on its own once the first map has loaded.

use super::*;

/// The tour of a map.
pub(crate) const MAP: &str = "map";

thread_local! {
    /// The tour was started from the settings: it shows with the next map that loads, seen or not.
    static WANTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Starts the tour from the settings: opens the game's whole map, and the tour once it has loaded.
pub(super) fn start(ui: &AppWindow) {
    if ui.get_has_world_map() {
        WANTED.set(true);
        crate::scene::open_map(ui, String::new());
    }
}

/// Hands a map window's tour to the main window's settings.
pub(crate) fn wire(ui: &AppWindow, win: &SceneWindow) {
    let w = ui.as_weak();
    win.on_tour_done(move |id| with_ui(&w, |ui| done(ui, &id)));
    let w = ui.as_weak();
    win.on_tour_all_off(move || with_ui(&w, all_off));
}

/// Starts the tour of a map that has just loaded, if it is due or was started from the settings, once the
/// window has laid out its panel.
pub(crate) fn offer(win: &SceneWindow) {
    let wanted = WANTED.take();
    if !win.get_can_fly() || !(wanted || with_app(|a| due(&a.cfg, MAP))) {
        return;
    }
    let w = win.as_weak();
    slint::Timer::single_shot(SETTLE, move || {
        // Another map opened at the same time may show it already.
        if let Some(win) = w.upgrade()
            && win.get_tour().is_empty()
            && (wanted || with_app(|a| due(&a.cfg, MAP)))
            && !crate::scene::touring()
        {
            win.invoke_start_tour();
        }
    });
}

#[cfg(test)]
mod tests {
    use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};

    use super::*;
    use crate::test_env::main_window;

    /// A scene window on the testing backend, wired to the main window's tours; `map` once a map has loaded.
    fn scene(ui: &AppWindow, map: bool) -> SceneWindow {
        let win = SceneWindow::new().expect("the scene window builds");
        win.set_timeline(!map);
        win.set_loading(false);
        win.set_can_fly(map);
        wire(ui, &win);
        win.show().expect("the testing backend shows the window");
        offer(&win);
        mock_elapsed_time(Duration::from_millis(900));
        win
    }

    fn press(win: &SceneWindow, label: &str) {
        ElementHandle::find_by_accessible_label(win, label)
            .next()
            .unwrap_or_else(|| panic!("no element labelled {label:?}"))
            .invoke_accessible_default_action();
        slint::platform::update_timers_and_animations();
    }

    #[test]
    fn the_map_tour_starts_once_for_a_map_with_its_panel_shown() {
        let ui = main_window();
        crate::tour::wire(&ui);
        let cut = scene(&ui, false);
        assert_eq!(cut.get_tour(), "", "a cutscene has no tour");
        let width = cut.window().size().to_logical(cut.window().scale_factor()).width;
        assert_eq!(cut.get_area_width(), width, "the hidden panel takes no room");
        let win = scene(&ui, true);
        assert_eq!(win.get_tour(), MAP);
        assert!(win.get_show_panel(), "the tour points at the View panel");
        for _ in 0..5 {
            press(&win, "Next");
        }
        assert_eq!(win.get_tour_index(), 5);
        press(&win, "Done");
        assert_eq!(win.get_tour(), "");
        assert!(with_app(|a| !due(&a.cfg, MAP) && due(&a.cfg, FILES)));
        assert_eq!(scene(&ui, true).get_tour(), "", "a seen tour does not start again on its own");
        press(&win, "Tour of this view");
        assert_eq!((win.get_tour().as_str(), win.get_tour_index()), (MAP, 0), "the toolbar shows it again");
    }

    #[test]
    fn the_settings_start_the_map_tour_with_the_next_map_even_when_seen() {
        let ui = main_window();
        crate::tour::wire(&ui);
        with_app(|a| mark_seen(&mut a.cfg, MAP));
        assert_eq!(scene(&ui, true).get_tour(), "");
        WANTED.set(true);
        assert_eq!(scene(&ui, false).get_tour(), "", "a cutscene does not take it");
        WANTED.set(true);
        assert_eq!(scene(&ui, true).get_tour(), MAP);
    }

    #[test]
    fn skipping_the_map_tour_marks_it_seen() {
        let ui = main_window();
        crate::tour::wire(&ui);
        let win = scene(&ui, true);
        press(&win, "Skip this tour (Esc)");
        assert_eq!(win.get_tour(), "");
        assert!(with_app(|a| !due(&a.cfg, MAP) && due(&a.cfg, VIEWER)));
        assert!(ui.get_tours_auto(), "the other tours still start");
    }

    #[test]
    fn show_no_more_tours_on_a_map_reaches_the_settings() {
        let ui = main_window();
        crate::tour::wire(&ui);
        let win = scene(&ui, true);
        press(&win, "Show no more tours");
        assert_eq!(win.get_tour(), "");
        assert!(!ui.get_tours_auto());
        assert!(with_app(|a| a.cfg.tours_off == Some(true)));
    }
}
