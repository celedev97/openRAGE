use openrage_app::detect::GTA6_EXE;
use slint::Model;

use super::*;
use crate::test_env::{Scratch, main_window};

fn config(games: &[&Path]) -> Config {
    Config { games: games.iter().map(|g| g.to_path_buf()).collect(), ..Config::default() }
}

fn gta5(dir: &Scratch, name: &str) -> PathBuf {
    dir.write(&format!("{name}/GTA5.exe"), b"MZ");
    dir.path().join(name)
}

fn rows(ui: &AppWindow) -> Vec<(String, String, bool, bool)> {
    let games = ui.get_games();
    (0..games.row_count())
        .filter_map(|i| games.row_data(i))
        .map(|g| (g.name.to_string(), g.path.to_string(), g.is_default, g.is_current))
        .collect()
}

#[test]
fn only_games_that_are_still_installed_are_listed() {
    let dir = Scratch::new("setup-installed");
    let (a, b) = (gta5(&dir, "a"), gta5(&dir, "b"));
    let gone = dir.path().join("gone");
    let cfg = Config { game_dir: Some(b.clone()), ..config(&[&a, &gone, &b]) };
    assert_eq!(installed_games(&cfg), vec![b, a]);
    assert!(installed_games(&Config::default()).is_empty());
}

#[test]
fn the_switcher_lists_the_games_with_their_default_and_current_marks() {
    let dir = Scratch::new("setup-switcher");
    let (a, b) = (gta5(&dir, "a"), gta5(&dir, "b"));
    let ui = main_window();
    with_app(|app| {
        app.cfg = config(&[&a, &b]);
        app.cfg.default_game = Some(b.clone());
        app.game_dir = Some(a.clone());
    });
    refresh_games(&ui);
    assert_eq!(
        rows(&ui),
        vec![
            ("GTA V".to_owned(), a.display().to_string(), false, true),
            ("GTA V".to_owned(), b.display().to_string(), true, false),
        ]
    );
    assert!(!ui.get_ask_game());
    assert!(!ui.get_games().row_data(0).expect("a row").has_icon);
}

#[test]
fn without_a_default_game_the_start_asks() {
    let dir = Scratch::new("setup-ask");
    let a = gta5(&dir, "a");
    let ui = main_window();
    with_app(|app| app.cfg = config(&[&a]));
    refresh_games(&ui);
    assert!(ui.get_ask_game());
}

#[test]
fn an_empty_game_folder_field_has_no_hint() {
    let ui = main_window();
    ui.set_setup_game_dir("   ".into());
    show_folder_hint(&ui);
    assert_eq!(ui.get_setup_log(), "");
}

#[test]
fn the_hint_names_a_game_that_was_found() {
    let dir = Scratch::new("setup-hint-found");
    let game = gta5(&dir, "game");
    let ui = main_window();
    ui.set_setup_game_dir(format!(" {} ", game.display()).into());
    show_folder_hint(&ui);
    assert_eq!(ui.get_setup_log(), "Found GTA V. Press Open to continue.");
}

#[test]
fn the_hint_of_a_folder_without_a_game_names_what_it_must_hold() {
    let dir = Scratch::new("setup-hint-empty");
    let ui = main_window();
    ui.set_setup_game_dir(dir.path().display().to_string().into());
    show_folder_hint(&ui);
    assert_eq!(ui.get_setup_log(), format!("No supported game in {}. {NO_GAME}", dir.path().display()));
}

#[test]
fn the_hint_of_a_folder_that_does_not_exist_says_so() {
    let dir = Scratch::new("setup-hint-missing");
    let missing = dir.path().join("nope");
    let ui = main_window();
    ui.set_setup_game_dir(missing.display().to_string().into());
    show_folder_hint(&ui);
    assert_eq!(ui.get_setup_log(), format!("{} does not exist.", missing.display()));
}

#[test]
fn the_hint_says_how_gta6_archives_open() {
    let dir = Scratch::new("setup-hint-gta6");
    dir.write(&format!("six/{GTA6_EXE}"), b"MZ");
    let ui = main_window();
    ui.set_setup_game_dir(dir.path().join("six").display().to_string().into());
    show_folder_hint(&ui);
    let hint = ui.get_setup_log().to_string();
    assert!(hint.starts_with("Found GTA VI. Its archives open read-only, with their folders and names"), "{hint}");
    assert!(hint.ends_with("Press Open to continue."));
}

#[test]
fn a_detected_install_is_selected_in_the_list_when_the_folder_matches() {
    let dir = Scratch::new("setup-hint-detected");
    let (a, b) = (gta5(&dir, "a"), gta5(&dir, "b"));
    let ui = main_window();
    let entries: Vec<SharedString> = [&a, &b].iter().map(|p| p.display().to_string().into()).collect();
    ui.set_setup_detected(ModelRc::new(VecModel::from(entries)));
    ui.set_setup_game_dir(b.display().to_string().into());
    show_folder_hint(&ui);
    assert_eq!(ui.get_setup_detected_value(), b.display().to_string());
    ui.set_setup_game_dir(dir.path().display().to_string().into());
    show_folder_hint(&ui);
    assert_eq!(ui.get_setup_detected_value(), "");
}

#[test]
fn running_the_setup_on_a_folder_without_a_game_explains_what_is_missing() {
    let dir = Scratch::new("setup-run-empty");
    let ui = main_window();
    ui.set_setup_game_dir(dir.path().display().to_string().into());
    run_setup(&ui);
    assert_eq!(ui.get_setup_log(), format!("No supported game in {}. {NO_GAME}", dir.path().display()));
    assert!(!ui.get_setup_running());
}

#[test]
fn leaving_the_setup_returns_to_the_game_chooser_when_games_are_set_up() {
    let dir = Scratch::new("setup-leave");
    let a = gta5(&dir, "a");
    let ui = main_window();
    with_app(|app| app.cfg = config(&[&a]));
    ui.set_setup_visible(true);
    leave_setup(&ui);
    assert!(!ui.get_setup_visible());
}

#[test]
fn opening_a_game_that_is_not_in_the_list_does_nothing() {
    let ui = main_window();
    open_game(&ui, 3, true);
    assert!(with_app(|a| a.game_dir.is_none() && a.cfg.default_game.is_none()));
}

#[test]
fn a_game_that_cannot_register_its_keys_counts_as_not_ready() {
    let dir = Scratch::new("setup-formats");
    let game = gta5(&dir, "a");
    assert!(!crate::register_game_formats(Some(&game)));
    assert!(!crate::register_game_formats(None));
    dir.write(&format!("six/{GTA6_EXE}"), b"MZ");
    assert!(crate::register_game_formats(Some(&dir.path().join("six"))));
}
