use super::*;
use crate::util::test_support::{Scratch, headless, install_app};

#[test]
fn work_runs_until_every_load_ended() {
    let mut l = Loads::default();
    assert!(!l.working());
    let a = l.begin(Kind::Work);
    let b = l.begin(Kind::Work);
    assert!(l.working());
    assert!(l.end(a));
    assert!(l.working(), "one load still runs");
    assert!(l.end(b));
    assert!(!l.working());
}

#[test]
fn ending_twice_changes_nothing() {
    let mut l = Loads::default();
    let a = l.begin(Kind::Work);
    assert!(l.end(a));
    assert!(!l.end(a));
    assert!(!l.end(999));
}

#[test]
fn only_the_last_place_asked_for_is_opening() {
    let mut l = Loads::default();
    let old = l.begin(Kind::Place("a.rpf".into()));
    assert_eq!(l.opening(), Some("a.rpf"));
    let new = l.begin(Kind::Place("b.rpf".into()));
    assert_eq!(l.opening(), Some("b.rpf"));
    // The newer one is shown first: the older one, still running, is no longer waited for.
    assert!(l.end(new));
    assert_eq!(l.opening(), None);
    assert!(l.end(old));
    assert_eq!(l.opening(), None);
}

#[test]
fn opening_a_place_is_not_work() {
    let mut l = Loads::default();
    let p = l.begin(Kind::Place(String::new()));
    assert!(!l.working());
    assert_eq!(l.opening(), Some(""), "the game folder itself");
    let w = l.begin(Kind::Work);
    assert!(l.working());
    l.end(p);
    assert_eq!(l.opening(), None);
    assert!(l.working());
    l.end(w);
}

#[test]
fn the_file_asked_for_last_is_the_one_opening() {
    let mut l = Loads::default();
    let a = l.begin(Kind::File("a.ycd".into()));
    let b = l.begin(Kind::File("b.ycd".into()));
    assert!(l.working() && l.opening().is_none());
    assert_eq!(l.files().collect::<Vec<_>>(), ["b.ycd", "a.ycd"]);
    l.end(b);
    assert_eq!(l.files().collect::<Vec<_>>(), ["a.ycd"]);
    l.end(a);
    assert_eq!(l.files().next(), None);
    assert!(!l.working());
}

#[test]
fn the_window_follows_the_loads() {
    let ui = headless();
    let place = begin(&ui, Kind::Place("x64a.rpf/levels".into()));
    assert!(ui.get_opening());
    assert_eq!(ui.get_opening_place(), "x64a.rpf/levels");
    assert!(!ui.get_loading());
    let job = work(&ui);
    assert!(ui.get_loading());
    finish(&ui, place.id);
    assert!(!ui.get_opening());
    assert!(ui.get_loading());
    finish(&ui, job.id);
    assert!(!ui.get_loading());
    // Dropping them later (their end already seen) changes nothing.
    drop((place, job));
    assert!(!ui.get_loading() && !ui.get_opening());
}

/// The names of the rows with a spinner, in the list and in the tree.
fn spinning(ui: &AppWindow) -> (Vec<String>, Vec<String>) {
    let files = ui.get_files().iter().filter(|r| r.opening).map(|r| r.name.to_string()).collect();
    (files, ui.get_tree().iter().filter(|r| r.opening).map(|r| r.name.to_string()).collect())
}

/// A window on a folder with three files and a folder.
fn window() -> (AppWindow, Scratch) {
    let s = Scratch::new("spinning");
    for name in ["data/a.txt", "data/b.txt", "data/c.txt", "data/sub/deep/d.txt"] {
        s.write(name, b"x");
    }
    install_app(Some(s.path()));
    let ui = headless();
    crate::rebuild_tree(&ui);
    crate::navigate::navigate_now(&ui, "data", false);
    (ui, s)
}

#[test]
fn the_row_being_opened_spins_however_the_list_is_sorted_and_whatever_is_selected() {
    let (ui, _s) = window();
    let load = file(&ui, "data/B.txt");
    assert_eq!(spinning(&ui).0, ["b.txt"]);
    assert_eq!(ui.get_opening_file(), "", "its row says it");
    crate::select_row(&ui, 1);
    assert_eq!(spinning(&ui).0, ["b.txt"]);
    crate::with_app(|a| a.sort_descending = true);
    crate::refresh_files(&ui, None);
    assert_eq!(spinning(&ui).0, ["b.txt"]);
    crate::with_app(|a| a.filter = "b".into());
    crate::refresh_files(&ui, None);
    assert_eq!(spinning(&ui).0, ["b.txt"]);
    finish(&ui, load.id);
    assert_eq!(spinning(&ui).0, Vec::<String>::new());
}

#[test]
fn a_file_without_a_row_is_named_over_the_list() {
    let (ui, _s) = window();
    let _load = file(&ui, "other/x.yft");
    assert_eq!(ui.get_opening_file(), "x.yft");
    assert!(spinning(&ui).0.is_empty());
}

#[test]
fn a_folder_being_opened_spins_in_the_list_or_tree_and_covers_the_list_only_without_a_row() {
    let (ui, _s) = window();
    let sub = begin(&ui, Kind::Place("data/sub".into()));
    assert_eq!(spinning(&ui), (vec!["sub".to_owned()], Vec::new()));
    assert!(!ui.get_opening());
    let data = begin(&ui, Kind::Place("data".into()));
    assert_eq!(spinning(&ui), (Vec::new(), vec!["data".to_owned()]), "only the last place asked for");
    assert!(!ui.get_opening());
    let deep = begin(&ui, Kind::Place("data/sub/deep".into()));
    assert!(ui.get_opening());
    assert_eq!(ui.get_opening_place(), "data/sub/deep");
    for load in [&sub, &data, &deep] {
        finish(&ui, load.id);
    }
    assert!(!ui.get_opening());
}
