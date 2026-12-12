//! OpenRAGE graphical explorer.

#![cfg_attr(windows, windows_subsystem = "windows")]
#![forbid(unsafe_code)]

mod about;
mod accent;
mod archive_ops;
mod asi_ui;
mod assets_ui;
mod audio;
mod audio_replace_ui;
mod audiodata_ui;
mod backend;
mod badges;
mod batch_ui;
mod browser;
mod callbacks;
mod container_window;
mod copy_notice;
mod debug;
mod disk_edit;
mod dlc_pack_ui;
mod docs;
mod drop_ui;
mod duplicate_ui;
mod editor;
mod exports;
mod extract_ui;
mod favourites_ui;
mod file_manager;
mod fly;
mod gpu;
mod grid;
mod groups;
mod history;
mod i18n;
mod legend;
mod loading;
mod logging;
mod marks;
mod mod_loader_ui;
mod model_textures;
mod model_ui;
mod mods_ui;
mod names_ui;
mod navigate;
mod new_archive_ui;
mod oiv_create_ui;
mod oiv_install_ui;
mod openformats_ui;
mod os_events;
mod particles_ui;
mod player;
mod plugins;
mod plugins_ui;
mod preview;
mod program_icons;
mod scene;
mod search;
mod search_ui;
mod settings_ui;
mod setup_ui;
mod sound_ui;
mod sound_window;
#[cfg(test)]
mod startup_tests;
mod stream;
#[cfg(test)]
mod test_env;
mod texture_window;
mod thumb_shadow;
mod tools_ui;
mod tour;
mod trash_ui;
mod update_ui;
mod util;
mod video_ui;
mod viewer;
mod xmlview;

use std::cell::{Cell, RefCell};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use openrage_app::config::Config;
use openrage_app::detect;
use openrage_app::extract::{extract_entry, human_size};
use openrage_app::install::{self, Op};
use openrage_app::setup::{self, KeyBlobRequired, KeySource};
use openrage_app::{game_language_from_locale, index_path, load_keys, suggest};
use rage_core::game::Game;
use rage_crypto::GtaVKeys;
use rage_index::{EntryTag, HitReason, Index, LANGUAGES};
use rage_rpf::vfs::{self, Node};
use rage_rpf::{EntryId, EntryKind, Rpf7, RpfError};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel, Weak};

use browser::{History, Item, ItemKind, Listing, Location, Mark, Tree};
use rage_mods::{ChangeKind, CompareMode, Origin};

use about::*;
use archive_ops::*;
use asi_ui::*;
use callbacks::*;
#[cfg(debug_assertions)]
use debug::*;
use docs::*;
use extract_ui::*;
use model_ui::*;
use mods_ui::*;
use navigate::*;
use plugins_ui::*;
use preview::*;
use search::*;
use setup_ui::*;
use sound_ui::*;
use tools_ui::*;
use util::*;
use video_ui::start_video_preview;

// The windows, compiled in a crate of their own.
pub(crate) use openrage_ui::*;

/// UI-thread state. Lives in a thread-local so that closures posted back from
/// worker threads (which must be `Send`) can reach it.
struct App {
    cfg: Config,
    game_dir: Option<PathBuf>,
    keys: Option<Arc<GtaVKeys>>,
    listing: Option<Listing>,
    /// Indices into `listing.items` in display order (sorted + filtered).
    visible: Vec<usize>,
    selected: Option<usize>,
    /// Rows selected together with Ctrl or Shift.
    marks: marks::Marks,
    sort_column: i32,
    sort_descending: bool,
    filter: String,
    /// What the file list is grouped by, the groups on show and the headings folded away.
    group_by: groups::GroupBy,
    groups: Vec<groups::Group>,
    folded_groups: std::collections::HashSet<String>,
    tree: Tree,
    history: History,
    preview_generation: Arc<AtomicU64>,
    /// Bumped by each navigation; a folder listed in the background is shown
    /// only if no newer navigation started meanwhile.
    navigate_generation: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
    busy: bool,
    /// Text language for search hits in localized files (None = all).
    language: Option<String>,
    search_generation: Arc<AtomicU64>,
    /// Show the game as it sees itself with the OpenIV `mods` folder applied.
    overlay: bool,
    diff_generation: Arc<AtomicU64>,
    /// What the open text prompt is for.
    prompt: Option<Prompt>,
    /// Package shown in the install dialog.
    package: Option<Arc<openrage_app::oiv::Package>>,
    /// Model shown in the preview, with its camera.
    model: Option<Arc<ModelPreview>>,
    model_view: openrage_app::render::View,
    /// Open a viewer window as soon as the current preview has loaded.
    pending_viewer: bool,
    /// The selected GTA IV model whose own textures the Textures button opens.
    model_textures_path: Option<String>,
    /// The selected sound, decoded, and the audio output playing it.
    sound: Option<Arc<rage_formats::awc::Pcm>>,
    output: Option<audio::Output>,
    /// Where playback starts (seconds), set by seeking while stopped.
    sound_start: f32,
    /// Play the selected sound as soon as it is decoded (double-click).
    play_when_ready: bool,
    audio_timer: slint::Timer,
    /// The selected video; `sound` holds its sound.
    video: Option<video_ui::Video>,
    /// The list in the preview area: models suggested for a clip dictionary
    /// (`suggest_ycd` set), or the sounds of an audio container (`suggest_awc`).
    suggestions: Vec<String>,
    suggest_ycd: String,
    suggest_awc: String,
    /// The audio data file (`.rel`) whose entries the preview lists.
    audio_data: Option<audiodata_ui::View>,
    /// Models for `suggest_ycd` are still being looked for.
    suggest_pending: bool,
    /// The double-clicked clip dictionary whose models are still being looked for: it opens with the first one,
    /// whatever is selected by then.
    clip_opening: Option<model_ui::ClipOpening>,
    /// The double-clicked file that opens once its preview has loaded.
    preview_opening: Option<preview::PreviewOpening>,
    /// The game whose index is being updated, and how to stop that.
    index_running: Option<(PathBuf, Arc<AtomicBool>)>,
    /// Plugin package shown in the install dialog.
    plugin_package: Option<Arc<openrage_plugins::package::Package>>,
    /// Dropped files waiting for the answer of the drop dialog.
    pending_drop: Option<drop_ui::Pending>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> R {
    APP.with(|a| f(a.borrow_mut().as_mut().expect("app initialized")))
}

/// The game in the open folder; for a folder with the programs of several
/// games the first in the order of `keys` (see [`detect::game_of`]).
fn current_game(keys: &[&str]) -> Option<Game> {
    with_app(|a| a.game_dir.as_deref().and_then(|d| detect::game_of(d, keys)))
}

fn main() -> anyhow::Result<()> {
    logging::init(Config::load().log_level.as_deref());
    let result = run();
    if let Err(e) = &result {
        log::error!("OpenRAGE ends with an error: {e:#}");
    }
    result
}

fn run() -> anyhow::Result<()> {
    // Only to choose the `--thumbs` mode (making preview pictures), no security decision.
    // nosemgrep: rust.lang.security.args-os.args-os
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    if args.first().is_some_and(|a| a == "--thumbs") {
        return assets_ui::thumbs_command(&args[1..]);
    }
    backend::prefer_file_drops(Config::load().x11_for_drops.unwrap_or(false));
    let ui = AppWindow::new()?;
    // Wayland shows a window's icon only through its app id and the desktop
    // entry of the same name (`openrage.desktop`, icon `openrage`); X11 uses
    // it as WM_CLASS. Must be set before the first window is shown. In the
    // Flatpak the desktop entry is named after the Flatpak's id.
    let app_id = std::env::var("FLATPAK_ID").unwrap_or_else(|_| "openrage".to_owned());
    if let Err(e) = slint::set_xdg_app_id(&app_id) {
        log::warn!("app id: {e}");
    }
    let cfg = Config::load();
    plugins::reload(&cfg);
    show_indexing_progress(&ui);
    openrage_app::gta6::names::use_configured_list(&cfg);
    let keys = load_keys().unwrap_or(None);
    let (ask, game_dir) = pick_game_dir(&cfg);
    let rdr2_ready = register_game_formats(game_dir.as_deref());
    log_start(game_dir.as_deref(), keys.is_some());

    APP.with(|a| *a.borrow_mut() = Some(initial_app(cfg, game_dir, keys)));

    apply_settings(&ui);
    wire_callbacks(&ui);
    os_events::watch(&ui);

    let progress_timer = start_progress_timer(&ui);
    refresh_games(&ui);
    let ready = with_app(|app| app.game_dir.is_some() && (app.keys.is_some() || rdr2_ready));
    if !launch(&ui, ask, ready) {
        return Ok(());
    }
    update_ui::check_at_start(&ui);
    #[cfg(debug_assertions)]
    debug_snapshot(&ui);
    // The start window (if any) closes once the explorer's event loop runs.
    slint::Timer::single_shot(Duration::from_millis(300), close_launcher);
    let result = ui.run();
    gpu::shutdown();
    result?;
    drop(progress_timer);
    Ok(())
}

/// Notes what a problem report needs to say about the start: the game and whether its keys are there.
fn log_start(game_dir: Option<&Path>, gta5_keys: bool) {
    match game_dir {
        Some(dir) => log::info!(
            "Game folder: {} ({}), GTA V keys {}",
            dir.display(),
            detect::game_name(dir).unwrap_or("unknown game"),
            if gta5_keys { "loaded" } else { "not loaded" }
        ),
        None => log::info!("No game folder chosen yet"),
    }
}

/// The game to open at start-up, and whether to ask first.
fn pick_game_dir(cfg: &Config) -> (bool, Option<PathBuf>) {
    // Several games set up and none chosen as default: ask (after the window is up).
    let known = installed_games(cfg);
    let default = cfg.default_game.clone().filter(|d| known.contains(d));
    let ask = default.is_none() && known.len() > 1;
    let game_dir = if ask {
        None
    } else {
        default.or_else(|| cfg.game_dir.clone().filter(|d| known.contains(d))).or_else(|| known.first().cloned())
    };
    (ask, game_dir)
}

/// Registers the games that need it; true when the game can be browsed without the GTA V keys.
fn register_game_formats(game_dir: Option<&Path>) -> bool {
    game_dir.is_some_and(|d| {
        (detect::game_of(d, &["rdr2"]) == Some(Game::Rdr2) && register_rdr2(d))
            || (detect::game_of(d, &["gta4"]) == Some(Game::Gta4) && openrage_app::gta4::register(d).is_ok())
            || detect::game_of(d, &["gta6"]) == Some(Game::Gta6)
    })
}

/// GTA VI archives are read through once to find their files: show how far that is.
fn show_indexing_progress(ui: &AppWindow) {
    let status = ui.as_weak();
    openrage_app::rpf9::register(std::sync::Arc::new(move |step| {
        static SHOWN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(u64::MAX);
        let text = match step {
            Some((name, done, total)) => {
                let percent = done * 100 / total.max(1);
                if SHOWN.swap(percent, Ordering::Relaxed) == percent {
                    return;
                }
                format!("Indexing {name} (read once, then remembered)… {percent} %")
            }
            None => {
                SHOWN.store(u64::MAX, Ordering::Relaxed);
                String::new()
            }
        };
        let _ = status.upgrade_in_event_loop(move |ui| ui.set_status(text.into()));
    }));
}

fn initial_app(cfg: Config, game_dir: Option<PathBuf>, keys: Option<Arc<GtaVKeys>>) -> App {
    App {
        cfg,
        game_dir,
        keys,
        listing: None,
        visible: Vec::new(),
        selected: None,
        marks: marks::Marks::default(),
        sort_column: 0,
        sort_descending: false,
        filter: String::new(),
        group_by: groups::GroupBy::None,
        groups: Vec::new(),
        folded_groups: std::collections::HashSet::new(),
        tree: Tree::default(),
        history: History::default(),
        preview_generation: Arc::new(AtomicU64::new(0)),
        navigate_generation: Arc::new(AtomicU64::new(0)),
        cancel: Arc::new(AtomicBool::new(false)),
        busy: false,
        language: game_language_from_locale().map(str::to_owned),
        search_generation: Arc::new(AtomicU64::new(0)),
        overlay: false,
        diff_generation: Arc::new(AtomicU64::new(0)),
        prompt: None,
        package: None,
        model: None,
        model_view: openrage_app::render::View::default(),
        pending_viewer: false,
        model_textures_path: None,
        sound: None,
        output: None,
        sound_start: 0.0,
        play_when_ready: false,
        audio_timer: slint::Timer::default(),
        video: None,
        suggestions: Vec::new(),
        suggest_ycd: String::new(),
        suggest_awc: String::new(),
        audio_data: None,
        suggest_pending: false,
        clip_opening: None,
        preview_opening: None,
        index_running: None,
        plugin_package: None,
        pending_drop: None,
    }
}

/// Applies the saved settings to the main window.
fn apply_settings(ui: &AppWindow) {
    i18n::apply(ui, with_app(|a| a.cfg.ui_language.clone()).as_deref());
    ui.set_mono_font(mono_font().into());
    ui.set_theme_mode(with_app(|a| theme_mode(a.cfg.theme.as_deref())));
    let (mode, color) = with_app(|a| accent::from_setting(a.cfg.accent.as_deref()));
    accent::set(mode, color);
    accent::set_text_scale(with_app(|a| a.cfg.text_size.unwrap_or(100)) as f32 / 100.0);
    accent::set_colour_icons(with_app(|a| accent::colour_icons(a.cfg.icon_style.as_deref())));
    accent::set_reduce_motion(with_app(|a| a.cfg.reduce_motion.unwrap_or(false)));
    accent::apply(ui);
    ui.set_view_mode(with_app(|a| view_mode(a.cfg.file_view.as_deref())));
    with_app(|a| a.group_by = groups::GroupBy::from_setting(a.cfg.group_by.as_deref()));
    ui.set_group_by(with_app(|a| a.group_by.index()));
    ui.set_history_in_window(with_app(|a| a.cfg.history_window.unwrap_or(true)));
    let own_windows = with_app(|a| a.cfg.own_windows.unwrap_or(true));
    container_window::set_enabled(own_windows);
    ui.set_own_windows(own_windows);
    ui.set_preview_visible(with_app(|a| a.cfg.preview_pane.unwrap_or(true)));
    ui.set_keep_originals(with_app(|a| a.cfg.keep_originals.unwrap_or(true)));
    ui.set_x11_offered(backend::offers_x11());
    ui.set_x11_for_drops(with_app(|a| a.cfg.x11_for_drops.unwrap_or(false)));
    ui.set_drop_hint(with_app(|a| {
        !a.cfg.drop_hint_off.unwrap_or(false) && backend::drops_missing(a.cfg.x11_for_drops.unwrap_or(false))
    }));
    let languages: Vec<SharedString> =
        std::iter::once("All languages".into()).chain(LANGUAGES.iter().map(|l| capitalize(l).into())).collect();
    ui.set_languages(ModelRc::new(VecModel::from(languages)));
    ui.set_language_index(with_app(|a| {
        a.language.as_deref().and_then(|l| LANGUAGES.iter().position(|x| *x == l)).map_or(0, |i| i as i32 + 1)
    }));
}

/// Shows the progress of background loads (e.g. "Loading textures 5/13").
fn start_progress_timer(ui: &AppWindow) -> slint::Timer {
    let progress_timer = slint::Timer::default();
    let w = ui.as_weak();
    progress_timer.start(slint::TimerMode::Repeated, Duration::from_millis(150), move || {
        let Some(ui) = w.upgrade() else { return };
        if !ui.get_preview_loading() {
            return;
        }
        match openrage_app::progress::get() {
            Some((label, done, total)) if total > 0 => {
                ui.set_preview_progress(done as f32 / total as f32);
                let step = (done + 1).min(total);
                ui.set_preview_progress_text(
                    format!("{label} {step}/{total} · {} %", done.min(total) * 100 / total).into(),
                );
            }
            Some((label, _, _)) => {
                ui.set_preview_progress(-1.0);
                ui.set_preview_progress_text(format!("{label}…").into());
            }
            None => {
                ui.set_preview_progress(-1.0);
                ui.set_preview_progress_text(SharedString::new());
            }
        }
    });
    progress_timer
}

/// Several games and no default: a small start window asks first, then the
/// explorer starts with the game chosen there. Returns false when the user quit the start window.
fn launch(ui: &AppWindow, ask: bool, ready: bool) -> bool {
    if ask {
        match run_launcher(ui) {
            Ok(Some(LaunchChoice::Game(i, remember))) => open_game(ui, i, remember),
            Ok(Some(LaunchChoice::AddGame)) => show_setup(ui, false),
            Ok(None) => return false,
            Err(e) => {
                log::error!("start window: {e}");
                ui.invoke_open_game_chooser(false);
            }
        }
    } else if ready {
        start_browsing(ui);
    } else {
        show_setup(ui, false);
    }
    true
}

fn with_ui(w: &Weak<AppWindow>, f: impl FnOnce(&AppWindow)) {
    if let Some(ui) = w.upgrade() {
        f(&ui);
    }
}
