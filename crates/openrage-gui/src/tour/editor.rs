//! The guided tour of the text editor: read-only until unlocked, saving, how the text is shown, the path.
//! The metadata window (`XmlWindow`) has none of its own: it only shows a file, and "Edit as text" opens
//! it in the editor, where this tour runs.

use super::{SETTLE, all_off, done, due};
use crate::*;

/// The tour of the text editor.
pub(crate) const EDITOR: &str = "editor";

/// Hands an editor's tour to the main window's settings, and starts it if it is due.
pub(crate) fn wire(ui: &AppWindow, win: &EditorWindow) {
    let w = ui.as_weak();
    win.on_tour_done(move |id| with_ui(&w, |ui| done(ui, &id)));
    let w = ui.as_weak();
    win.on_tour_all_off(move || with_ui(&w, all_off));
    if !with_app(|a| due(&a.cfg, EDITOR)) {
        return;
    }
    let e = win.as_weak();
    slint::Timer::single_shot(SETTLE, move || {
        // Another editor opened at the same time may have shown it already.
        if let Some(win) = e.upgrade()
            && win.get_tour().is_empty()
            && with_app(|a| due(&a.cfg, EDITOR))
            && !crate::editor::touring()
        {
            win.invoke_start_tour();
        }
    });
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};

    use super::*;
    use crate::test_env::main_window;
    use crate::tour::{FILES, VIEWER, wire as wire_main};

    /// An editor window on the testing backend, wired to the main window's tours, after the tour's delay.
    fn editor(ui: &AppWindow) -> EditorWindow {
        let win = EditorWindow::new().expect("the editor builds");
        win.set_path("common/data/handling.meta".into());
        wire(ui, &win);
        win.show().expect("the testing backend shows the editor");
        mock_elapsed_time(Duration::from_millis(900));
        win
    }

    fn press(win: &EditorWindow, label: &str) {
        ElementHandle::find_by_accessible_label(win, label)
            .next()
            .unwrap_or_else(|| panic!("no element labelled {label:?}"))
            .invoke_accessible_default_action();
        slint::platform::update_timers_and_animations();
    }

    #[test]
    fn the_editor_tour_starts_once_on_its_own() {
        let ui = main_window();
        wire_main(&ui);
        let win = editor(&ui);
        assert_eq!(win.get_tour(), EDITOR);
        assert_eq!(win.get_tour_index(), 0);
        for _ in 0..4 {
            press(&win, "Next");
        }
        assert_eq!(win.get_tour_index(), 4);
        press(&win, "Done");
        assert_eq!(win.get_tour(), "");
        assert!(with_app(|a| !due(&a.cfg, EDITOR) && due(&a.cfg, FILES) && due(&a.cfg, VIEWER)));
        assert!(ui.get_tours_auto(), "the other tours still start");
        assert_eq!(editor(&ui).get_tour(), "", "a seen tour does not start again on its own");
        win.invoke_start_tour();
        assert_eq!(win.get_tour(), EDITOR, "the right-click menu starts it again");
        assert_eq!(win.get_tour_index(), 0);
    }

    #[test]
    fn skipping_the_editor_tour_marks_only_it_seen() {
        let ui = main_window();
        wire_main(&ui);
        let win = editor(&ui);
        press(&win, "Skip this tour (Esc)");
        assert_eq!(win.get_tour(), "");
        assert!(with_app(|a| !due(&a.cfg, EDITOR) && due(&a.cfg, FILES)));
        assert!(ui.get_tours_auto());
    }

    #[test]
    fn show_no_more_tours_in_the_editor_reaches_the_settings() {
        let ui = main_window();
        wire_main(&ui);
        let win = editor(&ui);
        press(&win, "Show no more tours");
        assert_eq!(win.get_tour(), "");
        assert!(!ui.get_tours_auto(), "the settings show the tours switched off");
        assert!(with_app(|a| a.cfg.tours_off == Some(true) && !due(&a.cfg, FILES)));
        assert_eq!(editor(&ui).get_tour(), "", "no tour starts on its own any more");
    }

    /// What the tour promises: Ctrl+S saves (only with something to save), and the window's own actions are there.
    #[test]
    fn ctrl_s_saves_as_the_tour_says() {
        use slint::platform::{Key, WindowEvent};
        let _ui = main_window();
        let win = EditorWindow::new().expect("the editor builds");
        let saves = std::rc::Rc::new(std::cell::Cell::new(0));
        let s = std::rc::Rc::clone(&saves);
        win.on_save(move || s.set(s.get() + 1));
        win.show().expect("the testing backend shows the editor");
        let ctrl_s = |win: &EditorWindow| {
            for e in [
                WindowEvent::KeyPressed { text: Key::Control.into() },
                WindowEvent::KeyPressed { text: "s".into() },
                WindowEvent::KeyReleased { text: "s".into() },
                WindowEvent::KeyReleased { text: Key::Control.into() },
            ] {
                win.window().dispatch_event(e);
            }
        };
        ctrl_s(&win);
        assert_eq!(saves.get(), 0, "nothing changed and not unlocked: nothing to save");
        win.set_editable(true);
        win.set_modified(true);
        ctrl_s(&win);
        assert_eq!(saves.get(), 1);
    }

    /// "Wrap lines" turns wrapping on and, clicked again, off.
    #[test]
    fn the_wrap_button_turns_wrapping_on_and_off() {
        let _ui = main_window();
        let win = EditorWindow::new().expect("the editor builds");
        win.show().expect("the testing backend shows the editor");
        assert!(!win.get_wrap());
        press(&win, "Wrap lines");
        assert!(win.get_wrap());
        press(&win, "Wrap lines");
        assert!(!win.get_wrap());
    }

    #[test]
    fn the_settings_list_the_editor_tour_without_a_start_button() {
        assert!(crate::tour::TOURS.iter().any(|t| t.id == EDITOR && !t.can_start));
    }

    #[test]
    fn the_editor_tour_does_not_start_while_tours_are_off() {
        let ui = main_window();
        wire_main(&ui);
        ui.invoke_tours_auto_changed(false);
        assert_eq!(editor(&ui).get_tour(), "");
    }
}
