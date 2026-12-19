//! Guided tours: a bubble per view that points at its main controls. A view's tour starts on its own the
//! first time the view is shown (unless tours were turned off), afterwards only from Help → Tour of this view.
//! The tours seen and the switch are kept in the settings (`tour_seen`, `tours_off`).

use std::time::Duration;

use crate::*;

pub(crate) mod editor;
pub(crate) mod map;

/// The tour of the File Explorer.
pub(crate) const FILES: &str = "files";
/// The tour of the 3D viewer.
pub(crate) const VIEWER: &str = "viewer";
/// How long a view has to lay itself out before its tour points at its elements.
pub(super) const SETTLE: Duration = Duration::from_millis(800);

/// A tour as Settings → Behaviour → Tours lists it: whether it can start from there (some need something open
/// first, such as a model) or only starts again by itself once reset.
pub(crate) struct Tour {
    pub(crate) id: &'static str,
    pub(crate) can_start: bool,
}

/// Every tour, in the order of the settings' list. A new tour adds itself here, its name to `TourNames` in
/// `tour.slint` and, if it can start from the settings, its start to [`start`].
pub(crate) const TOURS: &[Tour] = &[
    Tour { id: FILES, can_start: true },
    Tour { id: assets::ASSETS, can_start: true },
    Tour { id: VIEWER, can_start: false },
    Tour { id: map::MAP, can_start: true },
    Tour { id: editor::EDITOR, can_start: false },
    Tour { id: settings::ID, can_start: true },
];

/// Whether the tour `id` is to start on its own.
pub(crate) fn due(cfg: &Config, id: &str) -> bool {
    !cfg.tours_off.unwrap_or(false) && !cfg.tours_seen.iter().any(|seen| seen == id)
}

/// Notes the tour `id` as seen, once.
fn mark_seen(cfg: &mut Config, id: &str) {
    if !cfg.tours_seen.iter().any(|seen| seen == id) {
        cfg.tours_seen.push(id.to_owned());
    }
}

/// Forgets the tours seen and lets them start on their own again.
fn reset(cfg: &mut Config) {
    cfg.tours_seen.clear();
    cfg.tours_off = None;
}

/// Forgets that the tour `id` was seen, so it starts by itself the next time its view opens.
fn reset_one(cfg: &mut Config, id: &str) {
    cfg.tours_seen.retain(|seen| seen != id);
}

/// The settings' list of tours.
fn rows(cfg: &Config) -> Vec<TourRow> {
    TOURS
        .iter()
        .map(|t| TourRow {
            id: t.id.into(),
            seen: cfg.tours_seen.iter().any(|seen| seen == t.id),
            can_start: t.can_start,
        })
        .collect()
}

fn show_rows(ui: &AppWindow) {
    let rows = with_app(|a| rows(&a.cfg));
    ui.set_tour_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
}

/// Starts the tour `id` from the settings: shows its view and the tour from its first step.
fn start(ui: &AppWindow, id: &str) {
    if id == FILES {
        ui.set_section(0);
        ui.set_tour_index(0);
        ui.set_tour(FILES.into());
    } else if id == settings::ID {
        settings::start(ui);
    } else if id == map::MAP {
        map::start(ui);
    } else if id == assets::ASSETS {
        assets::start(ui);
    }
}

/// A tour was read to its end or skipped (in any window).
pub(super) fn done(ui: &AppWindow, id: &str) {
    with_app(|a| mark_seen(&mut a.cfg, id));
    show_rows(ui);
    save_settings(ui);
}

/// "Show no more tours" (in any window); the settings show it too.
pub(super) fn all_off(ui: &AppWindow) {
    with_app(|a| a.cfg.tours_off = Some(true));
    ui.set_tours_auto(false);
    save_settings(ui);
}

pub(crate) fn wire(ui: &AppWindow) {
    ui.set_tours_auto(with_app(|a| !a.cfg.tours_off.unwrap_or(false)));
    show_rows(ui);
    let w = ui.as_weak();
    ui.on_tour_done(move |id| with_ui(&w, |ui| done(ui, &id)));
    let w = ui.as_weak();
    ui.on_tour_start(move |id| with_ui(&w, |ui| start(ui, &id)));
    let w = ui.as_weak();
    ui.on_tour_reset(move |id| {
        with_app(|a| reset_one(&mut a.cfg, &id));
        with_ui(&w, |ui| {
            show_rows(ui);
            save_settings(ui);
        });
    });
    let w = ui.as_weak();
    ui.on_tour_all_off(move || with_ui(&w, all_off));
    let w = ui.as_weak();
    ui.on_tours_auto_changed(move |on| {
        with_app(|a| a.cfg.tours_off = (!on).then_some(true));
        with_ui(&w, save_settings);
    });
    let w = ui.as_weak();
    ui.on_tours_reset(move || {
        with_app(|a| reset(&mut a.cfg));
        with_ui(&w, |ui| {
            ui.set_tours_auto(true);
            show_rows(ui);
            save_settings(ui);
        });
    });
}

/// Starts the File Explorer's tour if it is due, once the window has been laid out (the bubble points at
/// elements by their place) and only while the File Explorer is on show and no other tour runs.
pub(crate) fn offer_files(ui: &AppWindow) {
    if !with_app(|a| due(&a.cfg, FILES)) {
        return;
    }
    let w = ui.as_weak();
    slint::Timer::single_shot(SETTLE, move || {
        with_ui(&w, |ui| {
            if ui.get_tour().is_empty() && ui.get_section() == 0 && with_app(|a| due(&a.cfg, FILES)) {
                ui.set_tour_index(0);
                ui.set_tour(FILES.into());
            }
        })
    });
}

/// Hands a viewer's tour to the main window's settings, and starts it if it is due and the viewer shows a model.
pub(crate) fn wire_viewer(ui: &AppWindow, win: &ViewerWindow) {
    let w = ui.as_weak();
    win.on_tour_done(move |id| with_ui(&w, |ui| done(ui, &id)));
    let w = ui.as_weak();
    win.on_tour_all_off(move || with_ui(&w, all_off));
    if !win.get_model_mode() || !with_app(|a| due(&a.cfg, VIEWER)) {
        return;
    }
    let v = win.as_weak();
    slint::Timer::single_shot(SETTLE, move || {
        // Another viewer opened at the same time may have shown it already.
        if let Some(win) = v.upgrade()
            && win.get_tour().is_empty()
            && with_app(|a| due(&a.cfg, VIEWER))
            && !crate::viewer::touring()
        {
            win.invoke_start_tour();
        }
    });
}

pub(crate) mod assets;
pub(crate) mod settings;

#[cfg(test)]
mod tests;
