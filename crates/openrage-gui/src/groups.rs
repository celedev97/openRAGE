//! Groups of the file list (View → Group by): the files of one type or one category stand together under a
//! heading that folds them away. The list and the icon view are drawn from lines, a heading or files each, so
//! the rows keep their numbers whatever is shown between them.

use std::collections::HashSet;

use crate::*;

/// What the file list is grouped by; saved as `group_by`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum GroupBy {
    #[default]
    None,
    /// The type column: folders, archives, drawables, …
    Type,
    /// The icon's category: models, textures, data, …
    Category,
}

impl GroupBy {
    /// The setting's value; grouped by type unless it says otherwise.
    pub(crate) fn from_setting(value: Option<&str>) -> Self {
        match value {
            Some("none") => Self::None,
            Some("category") => Self::Category,
            _ => Self::Type,
        }
    }

    pub(crate) fn setting(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Type => "type",
            Self::Category => "category",
        }
    }

    /// The number the window knows it by: 0 none, 1 type, 2 category.
    pub(crate) fn from_index(index: i32) -> Self {
        match index {
            1 => Self::Type,
            2 => Self::Category,
            _ => Self::None,
        }
    }

    pub(crate) fn index(self) -> i32 {
        match self {
            Self::None => 0,
            Self::Type => 1,
            Self::Category => 2,
        }
    }

    /// The heading an item stands under.
    fn title(self, item: &Item) -> String {
        match self {
            Self::Category => legend::category(&item.name, item.kind).to_owned(),
            _ => badges::type_name(&item.name, item.kind),
        }
    }
}

/// One group: its heading, how many items it has, and the rows it shows (none when folded).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Group {
    pub title: String,
    pub count: usize,
    /// The first of its rows.
    pub start: usize,
    /// How many rows it shows: `count`, or 0 when folded.
    pub shown: usize,
}

impl Group {
    pub(crate) fn folded(&self) -> bool {
        self.shown == 0
    }
}

/// Folders come first and archives second, the other groups by name.
fn rank(kind: ItemKind) -> u8 {
    match kind {
        ItemKind::Dir => 0,
        ItemKind::Archive => 1,
        _ => 2,
    }
}

/// Puts the items of `order` into groups, keeping their order inside each, and leaves out those of the groups
/// in `folded`. `reverse` turns the order of the groups around (the list sorted by type, descending).
pub(crate) fn arrange(
    items: &[Item],
    order: Vec<usize>,
    by: GroupBy,
    folded: &HashSet<String>,
    reverse: bool,
) -> (Vec<usize>, Vec<Group>) {
    if by == GroupBy::None {
        return (order, Vec::new());
    }
    let mut members: Vec<((u8, String), String, Vec<usize>)> = Vec::new();
    for i in order {
        let title = by.title(&items[i]);
        match members.iter_mut().find(|m| m.1 == title) {
            Some(group) => group.2.push(i),
            None => members.push(((rank(items[i].kind), title.to_lowercase()), title, vec![i])),
        }
    }
    members.sort_by(|a, b| {
        let by_name = a.0.1.cmp(&b.0.1);
        a.0.0.cmp(&b.0.0).then(if reverse { by_name.reverse() } else { by_name })
    });
    let mut visible = Vec::new();
    let mut groups = Vec::new();
    for (_, title, rows) in members {
        let shown = if folded.contains(&title) { 0 } else { rows.len() };
        groups.push(Group { title, count: rows.len(), start: visible.len(), shown });
        visible.extend(rows.into_iter().take(shown));
    }
    (visible, groups)
}

/// The lines of the list: a heading per group and a line per row (just the rows without groups).
pub(crate) fn list_lines(groups: &[Group], rows: usize) -> Vec<ListLine> {
    if groups.is_empty() {
        return (0..rows as i32).map(|row| ListLine { header: -1, row }).collect();
    }
    let mut lines = Vec::with_capacity(rows + groups.len());
    for (g, group) in groups.iter().enumerate() {
        lines.push(ListLine { header: g as i32, row: -1 });
        lines.extend((group.start..group.start + group.shown).map(|row| ListLine { header: -1, row: row as i32 }));
    }
    lines
}

/// The line of the list that shows `row`.
pub(crate) fn list_line_of(groups: &[Group], row: usize) -> usize {
    row + groups.iter().filter(|g| g.start <= row).count()
}

/// The lines of the icon view, `per_line` tiles wide: a heading per group, then its tiles.
pub(crate) fn tile_lines(groups: &[Group], rows: usize, per_line: usize) -> Vec<TileLine> {
    let per_line = per_line.max(1);
    let mut lines = Vec::new();
    let tiles = |lines: &mut Vec<TileLine>, start: usize, shown: usize| {
        for first in (start..start + shown).step_by(per_line) {
            let count = per_line.min(start + shown - first);
            lines.push(TileLine { header: -1, start: first as i32, count: count as i32 });
        }
    };
    if groups.is_empty() {
        tiles(&mut lines, 0, rows);
        return lines;
    }
    for (g, group) in groups.iter().enumerate() {
        lines.push(TileLine { header: g as i32, start: -1, count: 0 });
        tiles(&mut lines, group.start, group.shown);
    }
    lines
}

/// The line of the icon view that shows `row`.
pub(crate) fn tile_line_of(groups: &[Group], row: usize, per_line: usize) -> usize {
    let per_line = per_line.max(1);
    let mut line = 0;
    for group in groups {
        if row < group.start + group.shown {
            return line + 1 + row.saturating_sub(group.start) / per_line;
        }
        line += 1 + group.shown.div_ceil(per_line);
    }
    if groups.is_empty() { row / per_line } else { line.saturating_sub(1) }
}

/// What the status bar says about the selection: how many items and how large they are together.
pub(crate) fn selection_summary(a: &App) -> String {
    let Some(listing) = &a.listing else { return String::new() };
    let picked = marks::picked(a);
    if picked.is_empty() {
        return String::new();
    }
    let size: u64 = picked.iter().filter_map(|&i| listing.items.get(i)).map(|item| item.size).sum();
    if size == 0 {
        format!("Selected: {}", picked.len())
    } else {
        format!("Selected: {}, {}", picked.len(), openrage_app::extract::human_size(size))
    }
}

/// Shows the selection's summary in the status bar.
pub(crate) fn show_selection(ui: &AppWindow) {
    ui.set_selection_summary(with_app(|a| selection_summary(a)).into());
}

/// Hands the window the groups and the lines of both views.
pub(crate) fn show(ui: &AppWindow) {
    let per_line = ui.get_per_line().max(1) as usize;
    let (groups, list, tiles, by) = with_app(|a| {
        let rows = a.visible.len();
        let groups: Vec<FileGroup> = a
            .groups
            .iter()
            .map(|g| FileGroup { title: g.title.as_str().into(), count: g.count as i32, collapsed: g.folded() })
            .collect();
        (groups, list_lines(&a.groups, rows), tile_lines(&a.groups, rows, per_line), a.group_by)
    });
    ui.set_file_groups(ModelRc::new(VecModel::from(groups)));
    ui.set_list_lines(ModelRc::new(VecModel::from(list)));
    ui.set_tile_lines(ModelRc::new(VecModel::from(tiles)));
    ui.set_group_by(by.index());
}

/// The icon view got wider or narrower: its lines are laid out anew.
pub(crate) fn lay_out_tiles(ui: &AppWindow, per_line: i32) {
    let tiles = with_app(|a| tile_lines(&a.groups, a.visible.len(), per_line.max(1) as usize));
    ui.set_tile_lines(ModelRc::new(VecModel::from(tiles)));
}

/// Folds a group away or shows it again.
pub(crate) fn toggle(ui: &AppWindow, group: i32) {
    let known = with_app(|a| {
        let Some(title) = a.groups.get(group as usize).map(|g| g.title.clone()) else { return false };
        if !a.folded_groups.remove(&title) {
            a.folded_groups.insert(title);
        }
        true
    });
    if known {
        refresh_files(ui, None);
    }
}

/// Takes the group of the file `name` of the open folder off the folded ones; whether it was folded.
pub(crate) fn unfold(a: &mut App, name: &str) -> bool {
    let item = a.listing.as_ref().and_then(|l| l.items.iter().find(|i| i.name.eq_ignore_ascii_case(name)));
    let Some(title) = item.map(|i| a.group_by.title(i)) else { return false };
    a.folded_groups.remove(&title)
}

/// Folds every group away (`true`) or shows them all.
pub(crate) fn fold_all(ui: &AppWindow, fold: bool) {
    with_app(|a| {
        a.folded_groups = if fold { a.groups.iter().map(|g| g.title.clone()).collect() } else { HashSet::new() };
    });
    refresh_files(ui, None);
}

/// View → Group by.
pub(crate) fn choose(ui: &AppWindow, index: i32) {
    with_app(|a| {
        a.group_by = GroupBy::from_index(index);
        a.cfg.group_by = Some(a.group_by.setting().to_owned());
    });
    save_settings(ui);
    refresh_files(ui, None);
}

#[cfg(test)]
mod tests;
