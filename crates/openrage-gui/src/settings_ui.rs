//! The settings in their own window. The main window keeps the settings; this window shows them and hands every
//! change to the main window's own handlers, then shows what came of it.

use std::cell::RefCell;
use std::time::Duration;

use slint::{ComponentHandle, Weak};

use crate::{AppWindow, SettingsWindow, Theme, accent};

thread_local! {
    /// The window, and the timer that keeps it up to date while work in the background changes a setting's
    /// state (the update check, the download of a name list).
    static WINDOW: RefCell<Option<(SettingsWindow, slint::Timer)>> = const { RefCell::new(None) };
}

/// The settings window, if it was opened.
pub(crate) fn window() -> Option<SettingsWindow> {
    WINDOW.with(|w| w.borrow().as_ref().map(|(win, _)| win.clone_strong()))
}

/// Shows the settings window on a tab (0 appearance, 1 game, 2 behaviour, 3 plugins).
pub(crate) fn open(ui: &AppWindow, tab: i32) {
    let Some(win) = window().or_else(|| create(ui)) else { return };
    sync(ui, &win);
    win.set_settings_tab(tab);
    win.set_accent_hex(accent::hex_string(win.global::<Theme>().get_accent()));
    let _ = win.show();
}

fn create(ui: &AppWindow) -> Option<SettingsWindow> {
    let win = SettingsWindow::new().ok()?;
    wire(ui, &win);
    crate::tour::settings::wire(ui, &win);
    let timer = slint::Timer::default();
    let (main, own) = (ui.as_weak(), win.as_weak());
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(400), move || {
        if let (Some(ui), Some(win)) = (main.upgrade(), own.upgrade())
            && win.window().is_visible()
        {
            sync(&ui, &win);
        }
    });
    WINDOW.with(|w| *w.borrow_mut() = Some((win.clone_strong(), timer)));
    Some(win)
}

/// Shows the main window's settings in the settings window.
fn sync(ui: &AppWindow, win: &SettingsWindow) {
    win.set_ui_language_index(ui.get_ui_language_index());
    win.set_theme_mode(ui.get_theme_mode());
    accent::apply(win);
    win.set_ask_game(ui.get_ask_game());
    win.set_games(ui.get_games());
    win.set_group_by(ui.get_group_by());
    win.set_gta6_names_busy(ui.get_gta6_names_busy());
    win.set_gta6_names_notice(ui.get_gta6_names_notice());
    win.set_gta6_names_set(ui.get_gta6_names_set());
    win.set_gta6_names_text(ui.get_gta6_names_text());
    win.set_history_in_window(ui.get_history_in_window());
    win.set_keep_originals(ui.get_keep_originals());
    win.set_write_in_game(ui.get_write_in_game());
    win.set_can_write_in_game(ui.get_can_write_in_game());
    win.set_overlay_folder(ui.get_overlay_folder());
    win.set_own_windows(ui.get_own_windows());
    win.set_log_levels(ui.get_log_levels());
    win.set_log_level_index(ui.get_log_level_index());
    win.set_mods_available(ui.get_mods_available());
    win.set_mods_overlay(ui.get_mods_overlay());
    win.set_plugin_folder(ui.get_plugin_folder());
    win.set_plugins(ui.get_plugins());
    win.set_settings_game(ui.get_settings_game());
    win.set_settings_game_dir(ui.get_settings_game_dir());
    win.set_tours_auto(ui.get_tours_auto());
    win.set_tour_rows(ui.get_tour_rows());
    win.set_update_check(ui.get_update_check());
    win.set_update_prereleases(ui.get_update_prereleases());
    win.set_update_status(ui.get_update_status());
    win.set_update_version(ui.get_update_version());
    win.set_view_mode(ui.get_view_mode());
    win.set_x11_for_drops(ui.get_x11_for_drops());
    win.set_x11_offered(ui.get_x11_offered());
}

/// Runs a change on the main window, then shows its settings anew.
fn change(main: &Weak<AppWindow>, own: &Weak<SettingsWindow>, f: impl FnOnce(&AppWindow)) {
    let Some(ui) = main.upgrade() else { return };
    f(&ui);
    if let Some(win) = own.upgrade() {
        sync(&ui, &win);
    }
}

/// Hides the settings and runs something on the main window that shows a dialog there.
fn leave(main: &Weak<AppWindow>, own: &Weak<SettingsWindow>, f: impl FnOnce(&AppWindow)) {
    if let Some(win) = own.upgrade() {
        let _ = win.hide();
    }
    if let Some(ui) = main.upgrade() {
        f(&ui);
        let _ = ui.show();
    }
}

/// Hands a callback of the settings window to the main window's callback of the same name.
macro_rules! hand_on {
    ($ui:expr, $win:expr, $on:ident => $invoke:ident($($arg:ident),*)) => {{
        let (main, own) = ($ui.as_weak(), $win.as_weak());
        $win.$on(move |$($arg),*| change(&main, &own, |ui| ui.$invoke($($arg),*)));
    }};
}

fn wire(ui: &AppWindow, win: &SettingsWindow) {
    win.on_color_hex(accent::hex_string);
    win.on_parse_hex(|s| accent::parse_hex(&s).unwrap_or(slint::Color::from_argb_u8(0, 0, 0, 0)));
    let own = win.as_weak();
    win.on_close_window(move || {
        if let Some(win) = own.upgrade() {
            let _ = win.hide();
        }
    });
    let (main, own) = (ui.as_weak(), win.as_weak());
    win.on_open_game_chooser(move |can_cancel| leave(&main, &own, |ui| ui.invoke_open_game_chooser(can_cancel)));
    let (main, own) = (ui.as_weak(), win.as_weak());
    win.on_open_setup(move || leave(&main, &own, |ui| ui.invoke_open_setup()));
    hand_on!(ui, win, on_ui_language_changed => invoke_ui_language_changed(index));
    hand_on!(ui, win, on_set_theme => invoke_set_theme(mode));
    hand_on!(ui, win, on_set_view => invoke_set_view(mode));
    hand_on!(ui, win, on_accent_chosen => invoke_accent_chosen(mode, color));
    hand_on!(ui, win, on_text_scale_chosen => invoke_text_scale_chosen(scale));
    hand_on!(ui, win, on_icon_style_chosen => invoke_icon_style_chosen(colourful));
    hand_on!(ui, win, on_reduce_motion_changed => invoke_reduce_motion_changed(on));
    hand_on!(ui, win, on_group_by_chosen => invoke_group_by_chosen(by));
    hand_on!(ui, win, on_ask_game_changed => invoke_ask_game_changed(on));
    hand_on!(ui, win, on_overlay_toggled => invoke_overlay_toggled(on));
    hand_on!(ui, win, on_history_window_changed => invoke_history_window_changed(on));
    hand_on!(ui, win, on_keep_originals_changed => invoke_keep_originals_changed(on));
    hand_on!(ui, win, on_write_target_changed => invoke_write_target_changed(on));
    hand_on!(ui, win, on_own_windows_changed => invoke_own_windows_changed(on));
    hand_on!(ui, win, on_x11_for_drops_changed => invoke_x11_for_drops_changed(on));
    hand_on!(ui, win, on_tours_auto_changed => invoke_tours_auto_changed(on));
    hand_on!(ui, win, on_tours_reset => invoke_tours_reset());
    hand_on!(ui, win, on_tour_reset => invoke_tour_reset(id));
    let (main, own) = (ui.as_weak(), win.as_weak());
    win.on_tour_start(move |id| {
        // The settings' own tour runs here; any other shows its view in the main window.
        match own.upgrade() {
            Some(win) if id == crate::tour::settings::ID => win.invoke_start_tour(),
            _ => leave(&main, &own, |ui| ui.invoke_tour_start(id)),
        }
    });
    hand_on!(ui, win, on_update_check_changed => invoke_update_check_changed(on));
    hand_on!(ui, win, on_update_prereleases_changed => invoke_update_prereleases_changed(on));
    hand_on!(ui, win, on_update_check_now => invoke_update_check_now());
    let (main, own) = (ui.as_weak(), win.as_weak());
    win.on_log_level_changed(move |index| {
        change(&main, &own, |ui| {
            ui.set_log_level_index(index);
            ui.invoke_log_level_changed(index);
        });
    });
    hand_on!(ui, win, on_open_log => invoke_open_log());
    hand_on!(ui, win, on_gta6_names_choose => invoke_gta6_names_choose());
    hand_on!(ui, win, on_gta6_names_download => invoke_gta6_names_download());
    hand_on!(ui, win, on_gta6_names_remove => invoke_gta6_names_remove());
    hand_on!(ui, win, on_plugin_toggled => invoke_plugin_toggled(id, on));
    hand_on!(ui, win, on_uninstall_plugin => invoke_uninstall_plugin(id));
    hand_on!(ui, win, on_open_plugin_folder => invoke_open_plugin_folder());
    hand_on!(ui, win, on_reload_plugins => invoke_reload_plugins());
    hand_on!(ui, win, on_pick_plugin_package => invoke_pick_plugin_package());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::test_support::*;

    #[test]
    fn the_settings_window_shows_the_main_windows_settings_and_hands_changes_to_it() {
        install_app(None);
        let ui = headless();
        crate::callbacks::wire_callbacks(&ui);
        ui.set_view_mode(2);
        ui.set_update_status("checking".into());
        open(&ui, 3);
        let win = window().expect("the settings window");
        assert_eq!((win.get_settings_tab(), win.get_view_mode()), (3, 2));
        assert_eq!(win.get_update_status(), "checking");
        assert!(win.get_accent_hex().starts_with('#'));

        // A change in the window reaches the main window and comes back.
        win.invoke_set_view(1);
        assert_eq!((ui.get_view_mode(), win.get_view_mode()), (1, 1));
        win.invoke_group_by_chosen(2);
        assert_eq!((ui.get_group_by(), win.get_group_by()), (2, 2));
        win.invoke_set_theme(2);
        assert_eq!((ui.get_theme_mode(), win.get_theme_mode()), (2, 2));
        assert_eq!(win.invoke_color_hex(win.invoke_parse_hex("#102030".into())), "#102030");

        // Opening it again uses the same window, on the tab asked for.
        open(&ui, 0);
        assert_eq!(window().expect("still there").get_settings_tab(), 0);
    }
}
