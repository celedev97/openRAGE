//! Persisted user settings shared by CLI and GUI
//! (`<config dir>/openrage/settings.conf`, `key=value` lines).

use std::fmt::Display;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

#[derive(Default, Clone)]
pub struct Config {
    /// The game opened last.
    pub game_dir: Option<PathBuf>,
    /// Every game set up so far (GTA V, RDR2, …), to switch between them.
    pub games: Vec<PathBuf>,
    /// The game to open at start without asking (`None`: ask when there are several).
    pub default_game: Option<PathBuf>,
    /// Key blob used during setup, remembered so keys can be re-derived after game updates.
    pub magic_path: Option<PathBuf>,
    /// GUI color scheme: `system`, `light` or `dark`.
    pub theme: Option<String>,
    /// GUI language: `en`, `de`, `es`, or unset for the system language.
    pub ui_language: Option<String>,
    /// GUI accent color: `system`, `orange` or `#rrggbb`.
    pub accent: Option<String>,
    /// Show the change history in its own window (default) instead of the file list.
    pub history_window: Option<bool>,
    /// Texture dictionaries and audio containers open in a window of their own (unset: yes)
    /// instead of only in the preview and the file list.
    pub own_windows: Option<bool>,
    /// The audio player's options: play the first track when a container opens (unset: yes),
    /// go on with the next track (unset: no), and show the tracks' name hashes (unset: no).
    pub track_autoplay: Option<bool>,
    pub track_next: Option<bool>,
    pub track_hash: Option<bool>,
    /// The info and preview pane beside the file list is shown (unset: yes).
    pub preview_pane: Option<bool>,
    /// Whether the 3D viewer shows the floor grid and the axes (default: yes).
    pub viewer_grid: Option<bool>,
    /// The 3D viewer's shading (0 standard, 1 studio, 2 unlit, 3 clay, 4 normals, 5 UV) and
    /// background (0 studio, 1 dark, 2 light, 3 sky, 4 checkerboard).
    pub viewer_shading: Option<u32>,
    pub viewer_background: Option<u32>,
    /// Whether the 3D viewer shows its details panel (F2) (default: no).
    pub viewer_details: Option<bool>,
    /// GUI text size in percent (100 = normal).
    pub text_size: Option<u32>,
    /// GUI file list view: `list`, `icons` or `large-icons`.
    pub file_view: Option<String>,
    /// GUI file icons: `colour` (default) or `line`.
    pub icon_style: Option<String>,
    /// GUI: no animations (pages, panels and dialogs appear at once; default: animated).
    pub reduce_motion: Option<bool>,
    /// GUI file list groups: `type` (default), `category` or `none`.
    pub group_by: Option<String>,
    /// The places the user saved (see `crate::favourites`).
    pub favourites: Vec<crate::favourites::Favourite>,
    /// Enabled plugins with the permissions the user granted them:
    /// `(id, "perm+perm")` (see `crate::plugins`).
    pub plugins: Vec<(String, String)>,
    /// Games whose changes are written into the game folder itself instead of
    /// the overlay folder (see `crate::install::WriteTarget`).
    pub write_in_game: Vec<PathBuf>,
    /// Whether a game file is copied once before it is changed in place (default: yes). The copy
    /// can be as large as the archive; without it only the journal's undo restores the file.
    pub keep_originals: Option<bool>,
    /// Linux: open the window on X11 in a Wayland session, where files dropped from other
    /// applications arrive (default: no, the window is opened on Wayland).
    pub x11_for_drops: Option<bool>,
    /// Whether the hint that Wayland takes no file drops was dismissed.
    pub drop_hint_off: Option<bool>,
    /// Whether the navigation bar on the left is folded to its icons (default: no).
    pub nav_collapsed: Option<bool>,
    /// Games whose hint "ASI mods will not load under Proton" was dismissed.
    pub asi_hint_off: Vec<PathBuf>,
    /// Games whose hint about a mods folder that is not loaded was dismissed.
    pub mod_loader_hint_off: Vec<PathBuf>,
    /// A list of paths for naming GTA VI's archive entries (see `crate::gta6::names`).
    pub gta6_names: Option<PathBuf>,
    /// Whether the user was asked to download a GTA VI name list (asked once).
    pub gta6_names_asked: Option<bool>,
    /// Ask GitHub for a new version at start, at most once a day (default: yes).
    pub update_check: Option<bool>,
    /// Offer pre-releases (betas, release candidates) as updates too (default: no).
    pub update_prereleases: Option<bool>,
    /// The release whose notice the user closed: not shown again at start (`v0.8.0`).
    pub update_skip: Option<String>,
    /// How much the explorer writes to its log: `off`, `error`, `warn`, `info` (the default),
    /// `debug` or `trace`.
    pub log_level: Option<String>,
    /// The guided tours (one per view) already shown or skipped, by their id, e.g. `files`.
    pub tours_seen: Vec<String>,
    /// No tour starts on its own any more (default: no); Help still starts them.
    pub tours_off: Option<bool>,
    /// Whether the asset explorer may download the preview picture pack of a
    /// game (`gta5`): asked once per game; with yes, newer packs come by themselves.
    pub thumb_packs: Vec<(String, bool)>,
}

fn dir() -> Option<PathBuf> {
    crate::paths::config_dir()
}

impl Config {
    /// What the user said about downloading the picture pack of `game`, if asked.
    pub fn thumb_pack(&self, game: &str) -> Option<bool> {
        self.thumb_packs.iter().find(|(g, _)| g == game).map(|(_, on)| *on)
    }

    /// Remembers whether the picture pack of `game` may be downloaded.
    pub fn set_thumb_pack(&mut self, game: &str, on: bool) {
        match self.thumb_packs.iter_mut().find(|(g, _)| g == game) {
            Some(entry) => entry.1 = on,
            None => self.thumb_packs.push((game.to_owned(), on)),
        }
    }

    pub fn load() -> Self {
        let Some(dir) = dir() else { return Self::default() };
        // `cli.conf` is the pre-GUI name of this file.
        let text = fs::read_to_string(dir.join("settings.conf"))
            .or_else(|_| fs::read_to_string(dir.join("cli.conf")))
            .unwrap_or_default();
        Self::parse(&text)
    }

    /// Settings from the text of `settings.conf`.
    fn parse(text: &str) -> Self {
        let mut cfg = Self::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            // Unknown keys are skipped; a key that holds a list (`game`, `plugin`, …) adds to it.
            if let Some((_, set)) = KEYS.iter().find(|(key, _)| *key == k.trim()) {
                set(&mut cfg, v.trim());
            }
        }
        // Older settings knew a game only as `game_dir`: keep it in the list,
        // or opening another game would forget it.
        if let Some(dir) = cfg.game_dir.clone() {
            cfg.remember_game(&dir);
        }
        cfg
    }

    pub fn save(&self) -> Result<()> {
        let dir = dir().context("no per-user config directory available")?;
        fs::create_dir_all(&dir)?;
        let text = self.to_text();
        let path = dir.join("settings.conf");
        fs::write(&path, text).with_context(|| format!("writing {}", path.display()))
    }

    /// The text of `settings.conf`: one `key=value` line per setting, in a fixed order.
    fn to_text(&self) -> String {
        let mut text = String::new();
        opt_line(&mut text, "game_dir", self.game_dir.as_deref().map(Path::display));
        path_lines(&mut text, "game", &self.games);
        opt_line(&mut text, "default_game", self.default_game.as_deref().map(Path::display));
        opt_line(&mut text, "magic_path", self.magic_path.as_deref().map(Path::display));
        opt_line(&mut text, "theme", self.theme.as_deref());
        opt_line(&mut text, "ui_language", self.ui_language.as_deref());
        opt_line(&mut text, "accent", self.accent.as_deref());
        opt_line(&mut text, "history_window", self.history_window);
        opt_line(&mut text, "own_windows", self.own_windows);
        opt_line(&mut text, "track_autoplay", self.track_autoplay);
        opt_line(&mut text, "track_next", self.track_next);
        opt_line(&mut text, "track_hash", self.track_hash);
        opt_line(&mut text, "preview_pane", self.preview_pane);
        opt_line(&mut text, "viewer_grid", self.viewer_grid);
        opt_line(&mut text, "viewer_shading", self.viewer_shading);
        opt_line(&mut text, "viewer_background", self.viewer_background);
        opt_line(&mut text, "viewer_details", self.viewer_details);
        opt_line(&mut text, "text_size", self.text_size);
        opt_line(&mut text, "file_view", self.file_view.as_deref());
        opt_line(&mut text, "icon_style", self.icon_style.as_deref());
        opt_line(&mut text, "reduce_motion", self.reduce_motion);
        opt_line(&mut text, "group_by", self.group_by.as_deref());
        opt_line(&mut text, "keep_originals", self.keep_originals);
        opt_line(&mut text, "x11_for_drops", self.x11_for_drops);
        opt_line(&mut text, "drop_hint_off", self.drop_hint_off);
        opt_line(&mut text, "nav_collapsed", self.nav_collapsed);
        opt_line(&mut text, "gta6_names", self.gta6_names.as_deref().map(Path::display));
        opt_line(&mut text, "gta6_names_asked", self.gta6_names_asked);
        path_lines(&mut text, "write_in_game", &self.write_in_game);
        path_lines(&mut text, "asi_hint_off", &self.asi_hint_off);
        path_lines(&mut text, "mod_loader_hint_off", &self.mod_loader_hint_off);
        opt_line(&mut text, "update_check", self.update_check);
        opt_line(&mut text, "update_prereleases", self.update_prereleases);
        opt_line(&mut text, "update_skip", self.update_skip.as_deref());
        opt_line(&mut text, "log_level", self.log_level.as_deref());
        opt_line(&mut text, "tours_off", self.tours_off);
        for id in &self.tours_seen {
            text.push_str(&format!("tour_seen={id}\n"));
        }
        for favourite in &self.favourites {
            text.push_str(&format!("favourite={}\n", favourite.to_value()));
        }
        for (id, grants) in &self.plugins {
            text.push_str(&format!("plugin={id}:{grants}\n"));
        }
        for (game, on) in &self.thumb_packs {
            text.push_str(&format!("thumb_pack={game}:{}\n", if *on { "on" } else { "off" }));
        }
        text
    }
}

/// How the value of a key in `settings.conf` (trimmed) is taken into the settings.
type Setter = fn(&mut Config, &str);

/// The keys of `settings.conf`. Flags are on only when the value is `true`.
const KEYS: &[(&str, Setter)] = &[
    ("game_dir", |c, v| c.game_dir = Some(PathBuf::from(v))),
    ("game", |c, v| c.games.push(PathBuf::from(v))),
    ("default_game", |c, v| c.default_game = Some(PathBuf::from(v))),
    ("magic_path", |c, v| c.magic_path = Some(PathBuf::from(v))),
    ("theme", |c, v| c.theme = Some(v.to_owned())),
    ("ui_language", |c, v| c.ui_language = Some(v.to_owned())),
    ("accent", |c, v| c.accent = Some(v.to_owned())),
    ("history_window", |c, v| c.history_window = Some(v == "true")),
    ("own_windows", |c, v| c.own_windows = Some(v == "true")),
    ("track_autoplay", |c, v| c.track_autoplay = Some(v == "true")),
    ("track_next", |c, v| c.track_next = Some(v == "true")),
    ("track_hash", |c, v| c.track_hash = Some(v == "true")),
    ("preview_pane", |c, v| c.preview_pane = Some(v == "true")),
    ("viewer_grid", |c, v| c.viewer_grid = Some(v == "true")),
    ("viewer_shading", |c, v| c.viewer_shading = v.parse().ok()),
    ("viewer_background", |c, v| c.viewer_background = v.parse().ok()),
    ("viewer_details", |c, v| c.viewer_details = Some(v == "true")),
    ("text_size", |c, v| c.text_size = v.parse().ok()),
    ("file_view", |c, v| c.file_view = Some(v.to_owned())),
    ("icon_style", |c, v| c.icon_style = Some(v.to_owned())),
    ("reduce_motion", |c, v| c.reduce_motion = Some(v == "true")),
    ("group_by", |c, v| c.group_by = Some(v.to_owned())),
    ("write_in_game", |c, v| c.write_in_game.push(PathBuf::from(v))),
    ("keep_originals", |c, v| c.keep_originals = Some(v == "true")),
    ("x11_for_drops", |c, v| c.x11_for_drops = Some(v == "true")),
    ("drop_hint_off", |c, v| c.drop_hint_off = Some(v == "true")),
    ("nav_collapsed", |c, v| c.nav_collapsed = Some(v == "true")),
    ("asi_hint_off", |c, v| c.asi_hint_off.push(PathBuf::from(v))),
    ("mod_loader_hint_off", |c, v| c.mod_loader_hint_off.push(PathBuf::from(v))),
    ("gta6_names", |c, v| c.gta6_names = Some(PathBuf::from(v))),
    ("gta6_names_asked", |c, v| c.gta6_names_asked = Some(v == "true")),
    ("update_check", |c, v| c.update_check = Some(v == "true")),
    ("update_prereleases", |c, v| c.update_prereleases = Some(v == "true")),
    ("update_skip", |c, v| c.update_skip = Some(v.to_owned())),
    ("log_level", |c, v| c.log_level = Some(v.to_owned())),
    ("tours_off", |c, v| c.tours_off = Some(v == "true")),
    ("tour_seen", |c, v| c.tours_seen.push(v.to_owned())),
    ("favourite", |c, v| c.favourites.extend(crate::favourites::Favourite::parse(v))),
    ("thumb_pack", |c, v| {
        let (game, on) = v.split_once(':').unwrap_or((v, ""));
        c.set_thumb_pack(game, on == "on");
    }),
    ("plugin", |c, v| {
        let (id, grants) = v.split_once(':').unwrap_or((v, ""));
        c.plugins.push((id.trim().to_owned(), grants.trim().to_owned()));
    }),
];

/// Appends `key=value` when the setting is set.
fn opt_line(text: &mut String, key: &str, value: Option<impl Display>) {
    if let Some(v) = value {
        text.push_str(&format!("{key}={v}\n"));
    }
}

/// Appends one `key=path` line per path.
fn path_lines(text: &mut String, key: &str, paths: &[PathBuf]) {
    for p in paths {
        text.push_str(&format!("{key}={}\n", p.display()));
    }
}

impl Config {
    /// Adds a game to the list of games set up (once).
    pub fn remember_game(&mut self, dir: &std::path::Path) {
        if !self.games.iter().any(|g| g == dir) {
            self.games.push(dir.to_path_buf());
        }
    }

    /// The games set up so far, including the one opened last (older settings
    /// only had that), without duplicates.
    pub fn known_games(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = Vec::new();
        for g in self.game_dir.iter().chain(&self.games) {
            if !out.contains(g) {
                out.push(g.clone());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_settings_keep_their_game() {
        // Before the game list, the open game was only `game_dir`.
        let cfg = Config::parse("game_dir=/games/GTA V\ngame=/games/RDR2\n");
        assert_eq!(cfg.games, vec![PathBuf::from("/games/RDR2"), PathBuf::from("/games/GTA V")]);
        let mut switched = cfg.clone();
        switched.game_dir = Some(PathBuf::from("/games/RDR2"));
        assert!(switched.known_games().contains(&PathBuf::from("/games/GTA V")), "switching keeps GTA V");
    }

    #[test]
    fn every_setting_is_read() {
        let cfg = Config::parse(
            "game_dir=/g/one\ngame=/g/two\ndefault_game=/g/two\nmagic_path=/k/magic.dat\ntheme=dark\nui_language=de\naccent=#ff8800\n\
             history_window=true\nown_windows=false\ntrack_autoplay=false\ntrack_next=true\ntrack_hash=true\npreview_pane=false\ntext_size=125\nfile_view=icons\nicon_style=line\nreduce_motion=true\ngroup_by=category\nwrite_in_game=/g/one\nasi_hint_off=/g/two\nmod_loader_hint_off=/g/one\nkeep_originals=false\nviewer_grid=false\nviewer_shading=3\nviewer_background=2\nviewer_details=true\nx11_for_drops=true\ndrop_hint_off=true\ngta6_names=/n/list.txt\ngta6_names_asked=true\n\
             update_check=false\nupdate_prereleases=true\nupdate_skip=v0.8.0\nlog_level=debug\n\
             plugin=strings:read-game+write-mods\nplugin=bare\nthumb_pack=gta5:on\nthumb_pack=rdr2:off\nunknown=1\nno equals sign\n",
        );
        assert_eq!(cfg.game_dir.as_deref(), Some(std::path::Path::new("/g/one")));
        assert_eq!(cfg.games, [PathBuf::from("/g/two"), PathBuf::from("/g/one")]);
        assert_eq!(cfg.default_game.as_deref(), Some(std::path::Path::new("/g/two")));
        assert_eq!(cfg.magic_path.as_deref(), Some(std::path::Path::new("/k/magic.dat")));
        assert_eq!((cfg.theme.as_deref(), cfg.accent.as_deref()), (Some("dark"), Some("#ff8800")));
        assert_eq!(
            (cfg.history_window, cfg.text_size, cfg.file_view.as_deref()),
            (Some(true), Some(125), Some("icons"))
        );
        assert_eq!(cfg.ui_language.as_deref(), Some("de"));
        assert_eq!(cfg.preview_pane, Some(false));
        assert_eq!(cfg.own_windows, Some(false));
        assert_eq!((cfg.track_autoplay, cfg.track_next, cfg.track_hash), (Some(false), Some(true), Some(true)));
        assert_eq!(cfg.icon_style.as_deref(), Some("line"));
        assert_eq!(cfg.reduce_motion, Some(true));
        assert_eq!(cfg.group_by.as_deref(), Some("category"));
        assert_eq!(cfg.write_in_game, [PathBuf::from("/g/one")]);
        assert_eq!(cfg.keep_originals, Some(false));
        assert_eq!(cfg.viewer_grid, Some(false));
        assert_eq!((cfg.viewer_shading, cfg.viewer_background), (Some(3), Some(2)));
        assert_eq!(cfg.viewer_details, Some(true));
        assert_eq!(cfg.x11_for_drops, Some(true));
        assert_eq!(cfg.drop_hint_off, Some(true));
        assert_eq!(cfg.asi_hint_off, [PathBuf::from("/g/two")]);
        assert_eq!(cfg.mod_loader_hint_off, [PathBuf::from("/g/one")]);
        assert_eq!(cfg.gta6_names.as_deref(), Some(std::path::Path::new("/n/list.txt")));
        assert_eq!(cfg.gta6_names_asked, Some(true));
        assert_eq!((cfg.update_check, cfg.update_prereleases), (Some(false), Some(true)));
        assert_eq!(cfg.update_skip.as_deref(), Some("v0.8.0"));
        assert_eq!(cfg.log_level.as_deref(), Some("debug"));
        assert_eq!(
            cfg.plugins,
            [("strings".to_owned(), "read-game+write-mods".to_owned()), ("bare".to_owned(), String::new())]
        );
        assert_eq!(
            (cfg.thumb_pack("gta5"), cfg.thumb_pack("rdr2"), cfg.thumb_pack("gta4")),
            (Some(true), Some(false), None)
        );
    }

    #[test]
    fn a_picture_pack_answer_replaces_the_one_before() {
        let mut cfg = Config::parse("thumb_pack=gta5:off\nthumb_pack=gta5:on\n");
        assert_eq!(cfg.thumb_packs, [("gta5".to_owned(), true)]);
        cfg.set_thumb_pack("gta5", false);
        cfg.set_thumb_pack("rdr2", true);
        assert_eq!(cfg.to_text(), "thumb_pack=gta5:off\nthumb_pack=rdr2:on\n");
    }

    #[test]
    fn values_are_trimmed_and_bad_numbers_are_ignored() {
        let cfg = Config::parse("  theme  =  light  \ntext_size=big\nhistory_window=yes\nplugin= a : b \n");
        assert_eq!(cfg.theme.as_deref(), Some("light"));
        assert_eq!(cfg.text_size, None);
        assert_eq!(cfg.history_window, Some(false), "only `true` is true");
        assert_eq!(cfg.plugins, [("a".to_owned(), "b".to_owned())]);
    }

    #[test]
    fn settings_are_written_in_a_fixed_order_and_read_back() {
        let text = "game_dir=/g/one\ngame=/g/two\ngame=/g/one\ndefault_game=/g/two\nmagic_path=/k/magic.dat\n\
                    theme=dark\nui_language=de\naccent=#ff8800\nhistory_window=true\nown_windows=false\ntrack_autoplay=false\ntrack_next=true\n\
                    track_hash=true\npreview_pane=false\nviewer_grid=false\ntext_size=125\n\
                    file_view=icons\nicon_style=line\nreduce_motion=true\ngroup_by=category\nkeep_originals=false\nx11_for_drops=true\ndrop_hint_off=true\ngta6_names=/n/list.txt\ngta6_names_asked=true\nwrite_in_game=/g/one\n\
                    write_in_game=/g/two\nasi_hint_off=/g/two\nmod_loader_hint_off=/g/one\nupdate_check=false\n\
                    update_prereleases=true\nupdate_skip=v0.8.0\nlog_level=debug\nfavourite=/g/one\tCars\tVehicles\tx64e.rpf/levels\nfavourite=/g/one\t\tGTA V\n\
                    plugin=strings:read-game+write-mods\nplugin=bare:\nthumb_pack=gta5:on\nthumb_pack=rdr2:off\n";
        assert_eq!(Config::parse(text).to_text(), text);
        let favourites = Config::parse(text).favourites;
        assert_eq!((favourites.len(), favourites[0].name.as_str(), favourites[1].path.as_str()), (2, "Vehicles", ""));
        assert_eq!(Config::default().to_text(), "");
    }

    #[test]
    fn the_tours_seen_and_turned_off_are_kept() {
        let text = "tours_off=true\ntour_seen=files\ntour_seen=viewer\n";
        let cfg = Config::parse(text);
        assert_eq!(cfg.tours_off, Some(true));
        assert_eq!(cfg.tours_seen, ["files", "viewer"]);
        assert_eq!(cfg.to_text(), text);
    }

    #[test]
    fn empty_settings_are_the_defaults() {
        let cfg = Config::parse("");
        assert!(cfg.game_dir.is_none() && cfg.games.is_empty() && cfg.plugins.is_empty());
        assert!(cfg.known_games().is_empty());
    }

    #[test]
    fn a_game_is_remembered_once() {
        let mut cfg = Config::default();
        cfg.remember_game(std::path::Path::new("/g/a"));
        cfg.remember_game(std::path::Path::new("/g/b"));
        cfg.remember_game(std::path::Path::new("/g/a"));
        assert_eq!(cfg.games, [PathBuf::from("/g/a"), PathBuf::from("/g/b")]);
    }

    #[test]
    fn the_open_game_comes_first_in_the_known_games_without_duplicates() {
        let cfg = Config {
            game_dir: Some(PathBuf::from("/g/b")),
            games: vec![PathBuf::from("/g/a"), PathBuf::from("/g/b"), PathBuf::from("/g/c")],
            ..Config::default()
        };
        assert_eq!(cfg.known_games(), [PathBuf::from("/g/b"), PathBuf::from("/g/a"), PathBuf::from("/g/c")]);
    }
}
