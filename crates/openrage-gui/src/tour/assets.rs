//! The tour of the asset lists (vehicles, weapons, peds, props): one tour for all four. Its overlay lies over the
//! page only; the main window's `tour-done` and `tour-all-off` handle it like the File Explorer's.

use super::{SETTLE, due};
use crate::*;

pub(crate) const ASSETS: &str = "assets";

/// The first section of the asset lists (`Sections.vehicles`); weapons, peds and props follow it.
const FIRST_SECTION: i32 = 10;

/// Starts the tour once an asset list has been laid out, if it is due and the page is still on show.
pub(crate) fn offer(ui: &AppWindow) {
    if !with_app(|a| due(&a.cfg, ASSETS)) {
        return;
    }
    let w = ui.as_weak();
    slint::Timer::single_shot(SETTLE, move || {
        with_ui(&w, |ui| {
            if ui.get_tour().is_empty() && ui.get_section() >= FIRST_SECTION && with_app(|a| due(&a.cfg, ASSETS)) {
                ui.set_tour_index(0);
                ui.set_tour(ASSETS.into());
            }
        })
    });
}

/// Starts the tour from the settings: opens the vehicles unless an asset list is already on show.
pub(crate) fn start(ui: &AppWindow) {
    if ui.get_section() < FIRST_SECTION {
        ui.set_section(FIRST_SECTION);
        ui.invoke_section_chosen(FIRST_SECTION);
    }
    ui.set_tour_index(0);
    ui.set_tour(ASSETS.into());
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};

    use super::*;
    use crate::test_env::main_window;

    fn press(ui: &AppWindow, label: &str) {
        ElementHandle::find_by_accessible_label(ui, label)
            .next()
            .unwrap_or_else(|| panic!("no element labelled {label:?}"))
            .invoke_accessible_default_action();
        slint::platform::update_timers_and_animations();
    }

    /// A main window with the tours wired, showing the vehicles page.
    fn on_vehicles() -> AppWindow {
        let ui = main_window();
        crate::tour::wire(&ui);
        ui.set_section(FIRST_SECTION);
        ui.show().expect("the testing backend shows the window");
        slint::platform::update_timers_and_animations();
        ui
    }

    #[test]
    fn the_assets_tour_starts_once_on_an_asset_page() {
        let ui = on_vehicles();
        offer(&ui);
        mock_elapsed_time(Duration::from_millis(900));
        assert_eq!(ui.get_tour(), ASSETS);
        for _ in 0..3 {
            press(&ui, "Next");
        }
        press(&ui, "Done");
        assert_eq!(ui.get_tour(), "");
        assert!(with_app(|a| !due(&a.cfg, ASSETS) && due(&a.cfg, super::super::FILES)));
        offer(&ui);
        mock_elapsed_time(Duration::from_millis(900));
        assert_eq!(ui.get_tour(), "", "a seen tour does not start again on its own");
    }

    #[test]
    fn the_assets_tour_waits_for_its_page() {
        let ui = on_vehicles();
        offer(&ui);
        ui.set_section(0);
        mock_elapsed_time(Duration::from_millis(900));
        assert_eq!(ui.get_tour(), "", "the user left the asset page before it started");
    }

    #[test]
    fn show_no_more_tours_on_an_asset_page_turns_them_off() {
        let ui = on_vehicles();
        ui.set_tour(ASSETS.into());
        slint::platform::update_timers_and_animations();
        press(&ui, "Show no more tours");
        assert_eq!(ui.get_tour(), "");
        assert!(!ui.get_tours_auto());
        assert!(with_app(|a| !due(&a.cfg, ASSETS)));
    }

    #[test]
    fn the_settings_start_the_assets_tour_on_the_vehicles() {
        let ui = main_window();
        crate::tour::wire(&ui);
        ui.invoke_tour_start(ASSETS.into());
        assert_eq!((ui.get_section(), ui.get_tour().as_str()), (FIRST_SECTION, ASSETS));
    }
}
