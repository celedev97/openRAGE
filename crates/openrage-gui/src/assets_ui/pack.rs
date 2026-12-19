//! The game's picture pack (see `openrage_app::assets::packs`): offered once
//! in the asset explorer, downloaded when the user agrees and then kept up to
//! date by itself, at most one check per run. Nothing is asked of GitHub
//! before the user said yes. Each game has its own pack and its own state here;
//! games without published packs (`Source::picture_pack`) are never offered one.

use openrage_app::assets::packs;

use super::*;

/// `asset-pack-state` in main.slint.
const PACK_NONE: i32 = 0;
const PACK_OFFERED: i32 = 1;
const PACK_LOADING: i32 = 2;
const PACK_FAILED: i32 = 3;

/// Where the pack of one game stands in this run.
#[derive(Default, Clone)]
struct Pack {
    /// This run already looked for a newer pack.
    checked: bool,
    /// The user closed the banner for this run.
    dismissed: bool,
    /// What its page shows (`PACK_NONE` …), with the percentage or the error.
    state: i32,
    percent: i32,
    error: String,
}

thread_local! {
    static PACKS: RefCell<HashMap<Game, Pack>> = RefCell::default();
}

/// Changes what is known about the pack of `game`; the banner follows when
/// that game is the open one.
fn change(ui: &AppWindow, game: Game, f: impl FnOnce(&mut Pack)) {
    let pack = PACKS.with_borrow_mut(|packs| {
        let pack = packs.entry(game).or_default();
        f(pack);
        pack.clone()
    });
    if with_state(|s| s.game) == Some(game) {
        show(ui, &pack);
    }
}

fn show(ui: &AppWindow, pack: &Pack) {
    ui.set_asset_pack_percent(pack.percent);
    ui.set_asset_pack_error(pack.error.as_str().into());
    ui.set_asset_pack_state(pack.state);
}

fn known(game: Game) -> Pack {
    PACKS.with_borrow(|packs| packs.get(&game).cloned()).unwrap_or_default()
}

/// Another game was opened: the banner of the one before goes.
pub(super) fn game_opened(ui: &AppWindow, game: Option<Game>) {
    show(ui, &game.map(known).unwrap_or_default());
}

pub(super) fn wire_pack(ui: &AppWindow) {
    ui.set_asset_pack_source(packs::REPOSITORY.into());
    let w = ui.as_weak();
    ui.on_asset_pack_download(move || with_ui(&w, |ui| answer(ui, true)));
    let w = ui.as_weak();
    ui.on_asset_pack_decline(move || with_ui(&w, |ui| answer(ui, false)));
    let w = ui.as_weak();
    ui.on_asset_pack_dismiss(move || {
        let Some(game) = with_state(|s| s.game) else { return };
        with_ui(&w, |ui| {
            change(ui, game, |p| {
                p.dismissed = true;
                p.state = PACK_NONE;
            })
        });
    });
}

/// The asset explorer came on screen for `game`.
pub(super) fn shown(ui: &AppWindow, game: Game) {
    let pack = known(game);
    if !assets::source(game).is_some_and(|s| s.picture_pack()) || pack.state == PACK_LOADING {
        return;
    }
    match with_app(|a| a.cfg.thumb_pack(game.key())) {
        None if !pack.dismissed => change(ui, game, |p| p.state = PACK_OFFERED),
        Some(true) if !pack.checked => fetch(ui, game, false),
        _ => {}
    }
}

/// The user's answer to the offer (or "Try again" after a failed download).
fn answer(ui: &AppWindow, yes: bool) {
    let Some(game) = with_state(|s| s.game) else { return };
    if let Err(e) = with_app(|a| {
        a.cfg.set_thumb_pack(game.key(), yes);
        a.cfg.save()
    }) {
        log::warn!("Saving the settings: {e:#}");
    }
    if yes {
        fetch(ui, game, true);
    } else {
        change(ui, game, |p| p.state = PACK_NONE);
    }
}

/// Looks for the newest pack and downloads it when it is newer than the one
/// here. `asked`: the user just clicked, so a missing pack or an error is
/// shown; the check by itself at start says nothing unless there is no pack yet.
fn fetch(ui: &AppWindow, game: Game, asked: bool) {
    change(ui, game, |p| {
        p.checked = true;
        if asked {
            (p.percent, p.state) = (0, PACK_LOADING);
        }
    });
    let w = ui.as_weak();
    std::thread::spawn(move || {
        let result = download(&w, game);
        let _ = w.upgrade_in_event_loop(move |ui| match result {
            Ok(changed) => {
                change(&ui, game, |p| p.state = PACK_NONE);
                if changed {
                    refresh_cards(&ui);
                }
            }
            Err(e) => {
                log::warn!("Picture pack of {}: {e:#}", game.key());
                let show = asked || packs::installed_tag(game.key()).is_none();
                change(&ui, game, |p| {
                    p.error = format!("{e:#}");
                    p.state = if show { PACK_FAILED } else { PACK_NONE };
                });
            }
        });
    });
}

/// Downloads the newest pack if it is new here; whether the pictures changed.
fn download(w: &slint::Weak<AppWindow>, game: Game) -> anyhow::Result<bool> {
    let key = game.key();
    let offer = packs::latest(key)?.context("no picture pack has been published for this game yet")?;
    if !packs::is_new(key, &offer) {
        return Ok(false);
    }
    let _ = w.upgrade_in_event_loop(move |ui| {
        change(&ui, game, |p| (p.percent, p.state) = (0, PACK_LOADING));
    });
    let mut last = -1;
    let count = packs::install(key, &offer, &mut |done, total| {
        let total = total.unwrap_or(offer.size).max(1);
        let percent = (done.saturating_mul(100) / total).min(100) as i32;
        if percent != last {
            last = percent;
            let _ = w.upgrade_in_event_loop(move |ui| change(&ui, game, |p| p.percent = percent));
        }
    })?;
    log::info!("Picture pack {} of {key}: {count} pictures", offer.tag);
    Ok(true)
}
