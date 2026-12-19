use slint::Model;

use super::*;
use crate::util::test_support::*;

fn items() -> Vec<Item> {
    vec![
        item("b.ydr", ItemKind::Resource),
        item("x64", ItemKind::Dir),
        item("a.ytd", ItemKind::Resource),
        item("common.rpf", ItemKind::Archive),
        Item { size: 1024, ..item("a.ydr", ItemKind::Resource) },
        Item { size: 2048, ..item("notes.txt", ItemKind::File) },
    ]
}

fn titles(groups: &[Group]) -> Vec<(&str, usize, usize, usize)> {
    groups.iter().map(|g| (g.title.as_str(), g.count, g.start, g.shown)).collect()
}

#[test]
fn the_setting_is_grouped_by_type_unless_it_says_otherwise() {
    assert_eq!(GroupBy::from_setting(None), GroupBy::Type);
    assert_eq!(GroupBy::from_setting(Some("type")), GroupBy::Type);
    assert_eq!(GroupBy::from_setting(Some("category")), GroupBy::Category);
    assert_eq!(GroupBy::from_setting(Some("none")), GroupBy::None);
    for by in [GroupBy::None, GroupBy::Type, GroupBy::Category] {
        assert_eq!(GroupBy::from_setting(Some(by.setting())), by);
        assert_eq!(GroupBy::from_index(by.index()), by);
    }
    assert_eq!(GroupBy::from_index(9), GroupBy::None);
}

#[test]
fn without_grouping_the_order_stays_and_there_are_no_groups() {
    let (visible, groups) = arrange(&items(), vec![3, 1, 0], GroupBy::None, &HashSet::new(), false);
    assert_eq!(visible, [3, 1, 0]);
    assert!(groups.is_empty());
}

#[test]
fn groups_by_type_put_folders_first_archives_second_and_the_rest_by_name() {
    let (visible, groups) = arrange(&items(), vec![4, 2, 0, 3, 5, 1], GroupBy::Type, &HashSet::new(), false);
    assert_eq!(
        titles(&groups),
        [
            ("Folder", 1, 0, 1),
            ("Archive", 1, 1, 1),
            ("Drawable", 2, 2, 2),
            ("Text", 1, 4, 1),
            ("Texture dictionary", 1, 5, 1)
        ]
    );
    assert_eq!(visible, [1, 3, 4, 0, 5, 2], "the order inside a group is the given one");
}

#[test]
fn reversing_turns_the_groups_around_but_keeps_folders_and_archives_first() {
    let (_, groups) = arrange(&items(), (0..6).collect(), GroupBy::Type, &HashSet::new(), true);
    let names: Vec<&str> = groups.iter().map(|g| g.title.as_str()).collect();
    assert_eq!(names, ["Folder", "Archive", "Texture dictionary", "Text", "Drawable"]);
}

#[test]
fn a_folded_group_keeps_its_heading_and_count_but_shows_no_rows() {
    let folded = HashSet::from(["Drawable".to_owned()]);
    let (visible, groups) = arrange(&items(), (0..6).collect(), GroupBy::Type, &folded, false);
    assert_eq!(visible, [1, 3, 5, 2]);
    assert_eq!(titles(&groups)[2], ("Drawable", 2, 2, 0));
    assert!(groups[2].folded() && !groups[3].folded());
    assert_eq!(titles(&groups)[3], ("Text", 1, 2, 1));
}

#[test]
fn groups_by_category_use_the_names_of_the_icons() {
    let (_, groups) = arrange(&items(), (0..6).collect(), GroupBy::Category, &HashSet::new(), false);
    let names: Vec<&str> = groups.iter().map(|g| g.title.as_str()).collect();
    assert_eq!(names, ["Folder", "Archive", "Model", "Text", "Texture"]);
    assert_eq!(legend::category("models", ItemKind::Dir), "Folder");
    assert_eq!(legend::category("mystery.zzz", ItemKind::File), "Other file");
}

fn two_groups() -> Vec<Group> {
    vec![
        Group { title: "A".into(), count: 3, start: 0, shown: 3 },
        Group { title: "B".into(), count: 4, start: 3, shown: 0 },
        Group { title: "C".into(), count: 2, start: 3, shown: 2 },
    ]
}

#[test]
fn the_list_has_a_line_per_heading_and_per_row() {
    let lines: Vec<(i32, i32)> = list_lines(&two_groups(), 5).iter().map(|l| (l.header, l.row)).collect();
    assert_eq!(lines, [(0, -1), (-1, 0), (-1, 1), (-1, 2), (1, -1), (2, -1), (-1, 3), (-1, 4)]);
    assert_eq!(list_line_of(&two_groups(), 0), 1);
    assert_eq!(list_line_of(&two_groups(), 2), 3);
    assert_eq!(list_line_of(&two_groups(), 3), 6);
    let plain: Vec<(i32, i32)> = list_lines(&[], 2).iter().map(|l| (l.header, l.row)).collect();
    assert_eq!(plain, [(-1, 0), (-1, 1)]);
    assert_eq!(list_line_of(&[], 7), 7);
}

#[test]
fn the_icon_view_breaks_its_lines_at_every_group() {
    let lines: Vec<(i32, i32, i32)> =
        tile_lines(&two_groups(), 5, 2).iter().map(|l| (l.header, l.start, l.count)).collect();
    assert_eq!(lines, [(0, -1, 0), (-1, 0, 2), (-1, 2, 1), (1, -1, 0), (2, -1, 0), (-1, 3, 2)]);
    assert_eq!(tile_line_of(&two_groups(), 0, 2), 1);
    assert_eq!(tile_line_of(&two_groups(), 2, 2), 2);
    assert_eq!(tile_line_of(&two_groups(), 4, 2), 5);
    let plain: Vec<(i32, i32)> = tile_lines(&[], 5, 2).iter().map(|l| (l.start, l.count)).collect();
    assert_eq!(plain, [(0, 2), (2, 2), (4, 1)]);
    assert_eq!(tile_line_of(&[], 4, 2), 2);
    assert_eq!(tile_lines(&[], 2, 0).len(), 2, "a width of no tiles counts as one");
}

fn shown(ui: &AppWindow) -> Vec<String> {
    ui.get_list_lines()
        .iter()
        .map(|l| match l.header {
            -1 => ui.get_files().row_data(l.row as usize).unwrap().name.to_string(),
            g => {
                let group = ui.get_file_groups().row_data(g as usize).unwrap();
                format!("[{} {}{}]", group.title, group.count, if group.collapsed { " folded" } else { "" })
            }
        })
        .collect()
}

#[test]
fn the_window_shows_the_groups_folds_them_and_tells_the_selection() {
    install_app(None);
    let ui = headless();
    show_items("", Location::Disk(std::path::PathBuf::from("/game")), items());
    with_app(|a| a.group_by = GroupBy::Type);
    refresh_files(&ui, None);
    assert_eq!(
        shown(&ui),
        [
            "[Folder 1]",
            "x64",
            "[Archive 1]",
            "common.rpf",
            "[Drawable 2]",
            "a.ydr",
            "b.ydr",
            "[Text 1]",
            "notes.txt",
            "[Texture dictionary 1]",
            "a.ytd"
        ]
    );
    assert_eq!(ui.get_group_by(), 1);
    assert_eq!(ui.get_selection_summary(), "");

    toggle(&ui, 2);
    assert_eq!(shown(&ui)[4..6], ["[Drawable 2 folded]", "[Text 1]"]);
    toggle(&ui, 9); // no such group
    fold_all(&ui, true);
    assert_eq!(ui.get_files().row_count(), 0);
    assert_eq!(ui.get_list_lines().row_count(), 5);
    fold_all(&ui, false);
    assert_eq!(ui.get_files().row_count(), 6);

    select_row(&ui, 4); // notes.txt
    assert_eq!(ui.get_selection_summary(), format!("Selected: 1, {}", openrage_app::extract::human_size(2048)));
    marks::mark_row(&ui, 2, false); // a.ydr as well
    assert_eq!(ui.get_selection_summary(), format!("Selected: 2, {}", openrage_app::extract::human_size(3072)));
    select_row(&ui, 0); // a folder has no size
    assert_eq!(ui.get_selection_summary(), "Selected: 1");

    with_app(|a| a.group_by = GroupBy::None);
    refresh_files(&ui, None);
    assert!(ui.get_file_groups().row_count() == 0 && ui.get_list_lines().row_count() == 6);
    lay_out_tiles(&ui, 4);
    assert_eq!(ui.get_tile_lines().row_count(), 2);
}
