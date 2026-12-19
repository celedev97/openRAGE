use slint::Model;

use super::*;
use crate::util::test_support::*;

fn journal(scratch: &Scratch) -> openrage_app::journal::Journal {
    openrage_app::journal::Journal::new(&game_path(scratch).join("mods"))
}

#[test]
fn without_a_game_there_is_no_journal() {
    install_app(None);
    assert!(journal_entries().is_empty());
}

#[test]
fn the_journal_lists_the_newest_change_first() {
    let s = game_folder();
    install_app(Some(&game_path(&s)));
    assert!(journal_entries().is_empty());
    journal(&s).record_created("a.rpf", "Created a.rpf").unwrap();
    journal(&s).record_created("b.rpf", "Created b.rpf").unwrap();
    let names: Vec<_> = journal_entries().into_iter().map(|e| e.description).collect();
    assert_eq!(names, ["Created b.rpf", "Created a.rpf"]);
}

#[test]
fn the_history_page_lists_every_change_with_where_it_went() {
    let s = game_folder();
    install_app(Some(&game_path(&s)));
    journal(&s).grouped(Some("Pack")).record_created("sub/new.rpf", "Created new.rpf").unwrap();
    journal(&s).write_file(true, "notes.txt", b"hi", "Wrote notes.txt").unwrap();
    journal(&s).write_file(false, "data/x.txt", b"hi", "Wrote x.txt").unwrap();
    let ui = headless();
    show_history(&ui, true);
    let view = with_app(|a| {
        a.listing
            .as_ref()
            .unwrap()
            .items
            .iter()
            .map(|i| (i.name.clone(), i.kind, i.info.clone(), i.vpath.clone().unwrap(), i.detail.clone().unwrap()))
            .collect::<Vec<_>>()
    });
    let want = |n: &str, k, g: &str, v: &str, d: &str| (n.to_owned(), k, g.to_owned(), v.to_owned(), d.to_owned());
    assert_eq!(
        view,
        [
            want("Wrote x.txt", ItemKind::File, "", "data/x.txt", "mods/data/x.txt"),
            want("Wrote notes.txt", ItemKind::File, "", "notes.txt", "game folder: notes.txt"),
            want("Created new.rpf", ItemKind::Archive, "Pack", "sub/new.rpf", "mods/sub/new.rpf"),
        ]
    );
}

#[test]
fn the_history_page_counts_its_entries_and_shows_them_in_the_list() {
    let s = game_folder();
    install_app(Some(&game_path(&s)));
    journal(&s).record_created("a.rpf", "Created a.rpf").unwrap();
    let ui = headless();
    ui.set_filter("x".into());
    show_history(&ui, true);
    assert_eq!(ui.get_search_summary(), "1 recorded changes");
    assert_eq!((ui.get_address(), ui.get_filter()), ("!history".into(), "".into()));
    assert!(ui.get_search_mode() && !ui.get_show_language() && ui.get_history_mode());
    assert_eq!(ui.get_files().row_count(), 1);
    assert_eq!(ui.get_files().row_data(0).unwrap().kind, "mods/a.rpf");
}

#[test]
fn the_history_page_is_recorded_only_when_asked() {
    let s = game_folder();
    install_app(Some(&game_path(&s)));
    let ui = headless();
    show_history(&ui, false);
    assert!(!with_app(|a| a.history.can_back()));
    show_history_in_list(&ui);
    show_history(&ui, true);
    assert!(with_app(|a| a.listing.as_ref().map(|l| l.vpath.clone())).as_deref() == Some("!history"));
}

#[test]
fn installing_without_a_package_does_nothing() {
    let s = game_folder();
    install_app(Some(&game_path(&s)));
    let ui = headless();
    install_package(&ui);
    assert_eq!(ui.get_status(), "");
    assert!(oiv_install_ui::window().is_none());
}

#[test]
fn uninstalling_needs_a_selected_group() {
    let s = game_folder();
    install_app(Some(&game_path(&s)));
    let ui = headless();
    uninstall_selected_group(&ui);
    assert!(!ui.get_busy());
    assert_eq!(ui.get_status(), "");
}

#[test]
fn opening_a_package_without_a_game_does_nothing() {
    install_app(None);
    let ui = headless();
    open_package(&ui, PathBuf::from("pack.oiv"));
    assert_eq!(ui.get_status(), "");
}

#[test]
fn the_changes_of_a_package_are_counted_by_its_group() {
    let s = game_folder();
    let game = game_path(&s);
    assert_eq!(recorded(&game, "Pack 1.0"), 0);
    journal(&s).grouped(Some("Pack 1.0")).record_created("a.rpf", "Created a.rpf").unwrap();
    journal(&s).grouped(Some("Pack 1.0")).record_created("b.rpf", "Created b.rpf").unwrap();
    journal(&s).grouped(Some("Other")).record_created("c.rpf", "Created c.rpf").unwrap();
    assert_eq!((recorded(&game, "Pack 1.0"), recorded(&game, "Other")), (2, 1));
}
