//! The rows of the file list and the modes the window takes from the kind of list on show.

use crate::*;

/// The listing's items in the order shown: search results and history keep their order, the rest is sorted by
/// the chosen column. Only items whose name contains `needle` are kept.
fn visible_order(listing: &Listing, needle: &str, sort_column: i32, sort_descending: bool) -> Vec<usize> {
    let order = if matches!(listing.location, Location::Search { .. } | Location::History) {
        (0..listing.items.len()).collect() // keep relevance order
    } else {
        browser::sort_order(&listing.items, sort_column, sort_descending, |i| badges::type_name(&i.name, i.kind))
    };
    order.into_iter().filter(|&i| needle.is_empty() || listing.items[i].name.to_lowercase().contains(needle)).collect()
}

/// One row per visible item, with what its context menu offers.
fn rows(listing: &Listing, visible: &[usize], dup: duplicate_ui::DupGame) -> Vec<FileRow> {
    let opening = loading::Opening::now();
    visible
        .iter()
        .map(|&i| {
            let item = &listing.items[i];
            FileRow {
                can_duplicate: duplicate_ui::offered(dup, listing, item),
                opening: opening.has_item(listing, item),
                ..listed_row(listing, item)
            }
        })
        .collect()
}

/// The row of an item of `listing` with what its context menu offers there (all but duplicating). "Export to"
/// converts what a folder or archive holds; a file has its own exports instead.
pub(crate) fn listed_row(listing: &Listing, item: &Item) -> FileRow {
    let container = item.kind.is_container();
    let (as_textures, as_xml) = marks::offers(listing, item);
    FileRow {
        as_textures: container && as_textures,
        as_xml: container && as_xml,
        as_models: container && marks::offers_models(listing, item),
        as_audio: container && marks::offers_audio(listing, item),
        as_openformats: container && marks::offers_openformats(listing, item),
        on_disk: trash_ui::on_disk(listing),
        can_reveal: reveal_offered(listing, item),
        exports: exports::actions(listing, item),
        ..file_row(item)
    }
}

/// Whether "Show in File Explorer" is offered for an item: one on disk or inside an archive on disk; not a file
/// a mod removed, a package of the history, or an item only the explorer makes up (a texture pool's pages).
fn reveal_offered(listing: &Listing, item: &Item) -> bool {
    let place = match &listing.location {
        Location::History => false,
        Location::Search { .. } | Location::Changes { .. } => item.vpath.is_some(),
        _ => !listing.vpath.starts_with('?') && !listing.vpath.starts_with('!'),
    };
    place && item.mark != Some(Mark::Removed)
}

/// Filters and sorts the listing, selects the item named `select`, and returns the rows, the number of items and
/// the row of the selected item.
pub(super) fn list(
    a: &mut App,
    select: Option<&str>,
    dup: duplicate_ui::DupGame,
) -> (Vec<FileRow>, usize, Option<usize>) {
    let Some(listing) = &a.listing else { return (Vec::new(), 0, None) };
    let needle = a.filter.to_lowercase();
    let order = visible_order(listing, &needle, a.sort_column, a.sort_descending);
    // Search results and the history keep their order, so they are not grouped.
    let by = if matches!(listing.location, Location::Search { .. } | Location::History) {
        groups::GroupBy::None
    } else {
        a.group_by
    };
    let reverse = a.sort_column == 1 && a.sort_descending;
    (a.visible, a.groups) = groups::arrange(&listing.items, order, by, &a.folded_groups, reverse);
    if let Some(name) = select {
        a.selected = listing.items.iter().position(|i| i.name.eq_ignore_ascii_case(name));
    }
    let rows = rows(listing, &a.visible, dup);
    let selected_row = a.selected.and_then(|s| a.visible.iter().position(|&v| v == s));
    (rows, listing.items.len(), selected_row)
}

/// Where the list on show is, if any.
fn location(a: &App) -> Option<&Location> {
    a.listing.as_ref().map(|l| &l.location)
}

/// The game whose texture names a texture list shows, for its label.
fn textures_game(a: &App) -> &'static str {
    let textures = matches!(location(a), Some(Location::Textures { .. }));
    let game = a.game_dir.as_deref().filter(|_| textures).and_then(|d| detect::game_of(d, &["rdr2", "gta4"]));
    match game {
        Some(Game::Rdr2) => "Red Dead Redemption 2",
        Some(Game::Gta4) => "GTA IV",
        _ => "",
    }
}

/// What can be done when a texture dictionary is open, and whether anything can be extracted.
pub(super) fn show_texture_mode(ui: &AppWindow, selected_row: Option<usize>) {
    ui.set_can_extract(with_app(|a| {
        matches!(location(a), Some(Location::Archive(..) | Location::Textures { .. })) || a.selected.is_some()
    }));
    let texture_mode = with_app(|a| matches!(location(a), Some(Location::Textures { .. })));
    ui.set_texture_mode(texture_mode);
    ui.set_textures_locked(with_app(|a| matches!(location(a), Some(Location::Textures { read_only: true, .. }))));
    ui.set_textures_loose(with_app(|a| a.listing.as_ref().is_some_and(browser::is_loose_textures)));
    ui.set_textures_game(with_app(|a| textures_game(a)).into());
    ui.set_texture_selected(texture_mode && selected_row.is_some());
}

/// The history list and the search on show.
pub(super) fn show_history_mode(ui: &AppWindow) {
    let history_mode = with_app(|a| matches!(location(a), Some(Location::History)));
    ui.set_history_mode(history_mode);
    ui.set_search_shown(shown_search_query().into());
    if !history_mode {
        ui.set_history_group(SharedString::new());
    }
}

/// Whether the list on show is in a modded copy rather than the game's own files.
fn in_mods(a: &App) -> bool {
    // RDR2: a game archive with replaced files in lml/replace is still the
    // game's own; only a nested archive copied there is a copy.
    a.listing.as_ref().is_some_and(|l| match l.location {
        Location::Rpf8(..) => l.origin == Origin::Mods,
        _ => l.origin != Origin::Base,
    })
}

/// What can be done inside an archive and in an audio folder.
pub(super) fn show_archive_mode(ui: &AppWindow, selected_row: Option<usize>) {
    let archive_mode =
        with_app(|a| matches!(location(a), Some(Location::Archive(..) | Location::Gta4(..) | Location::Rpf8(..))));
    ui.set_audio_mode_folder(with_app(|a| matches!(location(a), Some(Location::Audio { .. }))));
    ui.set_audio_locked(audio_replace_ui::Locked::code(with_app(|a| audio_replace_ui::open_locked(a))));
    ui.set_in_mods(with_app(|a| in_mods(a)));
    ui.set_archive_mode(archive_mode);
    ui.set_entry_selected(archive_mode && selected_row.is_some());
    disk_edit::show_selection(ui);
}

/// What the context menu of the list's empty part offers beyond the edit actions, which follow the modes above.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct FolderMenu {
    /// Listing the place again.
    pub(super) refresh: bool,
    /// A folder on disk (not a texture pool file): new folders and imports go there.
    pub(super) on_disk: bool,
    /// Showing it in the system's file manager: a folder on disk, or the file on disk it is inside.
    pub(super) reveal: bool,
}

pub(super) fn folder_menu(listing: Option<&Listing>) -> FolderMenu {
    let Some(l) = listing else { return FolderMenu::default() };
    let elsewhere = matches!(l.location, Location::Search { .. } | Location::Changes { .. } | Location::History);
    FolderMenu { refresh: true, on_disk: trash_ui::on_disk(l), reveal: !elsewhere }
}

pub(super) fn show_folder_menu(ui: &AppWindow) {
    let menu = with_app(|a| folder_menu(a.listing.as_ref()));
    ui.set_folder_can_refresh(menu.refresh);
    ui.set_folder_on_disk(menu.on_disk);
    ui.set_folder_can_reveal(menu.reveal);
}

/// The info column: the mark, the item's own info, or both.
pub(super) fn row_info(item: &Item) -> String {
    match (item.mark, item.info.is_empty()) {
        (Some(m), true) => m.label().to_owned(),
        (Some(m), false) if item.vpath.is_none() => format!("{} · {}", m.label(), item.info),
        _ => item.info.clone(),
    }
}

/// The OpenFormats kind of a resource that is still there (not removed by a mod).
pub(super) fn openformats_kind(item: &Item) -> Option<openrage_app::openformats::Kind> {
    if item.kind != ItemKind::Resource || item.mark == Some(Mark::Removed) {
        return None;
    }
    openrage_app::openformats::Kind::of_game_file(&item.name)
}

/// The type column: the hit's details or its folder for search hits, the file type otherwise.
pub(super) fn row_kind(item: &Item, type_name: String) -> SharedString {
    match &item.vpath {
        Some(_) if item.detail.is_some() => item.detail.clone().unwrap_or_default().into(),
        Some(vpath) => browser::short_location(&browser::parent(vpath).unwrap_or_default(), 40).into(),
        None => type_name.into(),
    }
}

/// The size column; empty for folders and archives whose size is not known.
pub(super) fn row_size(item: &Item) -> SharedString {
    if item.kind.is_container() && item.size == 0 { SharedString::new() } else { human_size(item.size).into() }
}
