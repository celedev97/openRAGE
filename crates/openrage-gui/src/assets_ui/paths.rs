//! The files of an asset in its details: the file name, below it where it
//! lies, shortened in the middle; the whole path in a tooltip and to copy.

use super::*;

/// Keys of the detail rows that name a file (`Asset::ids`).
const FILE_KEYS: [&str; 3] = ["model", "body", "meta"];

/// The longest place line, in characters, before its middle is left out.
const PLACE_CHARS: usize = 28;

/// The rows of `ids` that are no file.
pub(super) fn plain_rows(ids: Vec<(String, String)>) -> Vec<(String, String)> {
    ids.into_iter().filter(|(k, _)| !FILE_KEYS.contains(&k.as_str())).collect()
}

/// The asset's files: the model (or the body it shares), the file that defines it.
pub(super) fn file_rows(v: &Asset) -> Vec<AssetFile> {
    v.ids
        .iter()
        .filter(|(k, path)| FILE_KEYS.contains(&k.as_str()) && !path.is_empty())
        .map(|(k, path)| {
            let (place, name) = path.rsplit_once('/').unwrap_or(("", path));
            AssetFile {
                key: k.as_str().into(),
                name: name.into(),
                place: elide_middle(place, PLACE_CHARS).into(),
                path: path.as_str().into(),
            }
        })
        .collect()
}

/// `path` at most `max` characters long where it can be: its first folder,
/// `…` and as many of its last folders as fit; without the first folder when
/// that leaves no room. The last folder is always shown whole.
pub(crate) fn elide_middle(path: &str, max: usize) -> String {
    if path.chars().count() <= max || !path.contains('/') {
        return path.to_owned();
    }
    let parts: Vec<&str> = path.split('/').collect();
    let (head, rest) = parts.split_first().unwrap_or((&"", &[]));
    let with_head = last_folders(rest, max.saturating_sub(head.chars().count() + 3));
    if with_head.len() > 1 || with_head.first().is_some_and(|f| f.chars().count() + head.chars().count() + 3 <= max) {
        return format!("{head}/…/{}", with_head.join("/"));
    }
    format!("…/{}", last_folders(&parts, max.saturating_sub(2)).join("/"))
}

/// The last folders of `parts` that fit into `room` characters with their
/// slashes, at least the last one.
fn last_folders<'a>(parts: &[&'a str], room: usize) -> Vec<&'a str> {
    let mut out: Vec<&str> = Vec::new();
    let mut used = 0;
    for part in parts.iter().rev() {
        let len = part.chars().count() + usize::from(!out.is_empty());
        if !out.is_empty() && used + len > room {
            break;
        }
        used += len;
        out.push(part);
    }
    out.reverse();
    out
}

fn show_path(ui: &AppWindow, path: &str) {
    ui.set_section(SECTION_FILES);
    show_in_folder(ui, path);
}

pub(super) fn wire_paths(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.on_asset_show_path(move |p| with_ui(&w, |ui| show_path(ui, &p)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_places_keep_their_ends() {
        assert_eq!(elide_middle("x64/levels", 28), "x64/levels");
        let long = "update/x64/dlcpacks/mpvalentines2/dlc.rpf/x64/levels/gta5/vehicles";
        assert_eq!(elide_middle(long, 28), "update/…/gta5/vehicles");
        // The last folder stays whole, even when it alone is too long.
        let archive = "update/x64/dlcpacks/mpvalentines2/dlc.rpf/mpvalentines2vehicles.rpf";
        assert_eq!(elide_middle(archive, 28), "…/mpvalentines2vehicles.rpf");
        assert_eq!(elide_middle("averyveryverylongfoldername", 10), "averyveryverylongfoldername");
    }

    #[test]
    fn files_are_split_into_name_and_place() {
        let v = Asset {
            ids: vec![
                ("handling".into(), "ADDER".into()),
                ("model".into(), "x64/vehicles.rpf/adder.yft".into()),
                ("meta".into(), "update/update.rpf/common/data/levels/gta5/vehicles.meta".into()),
            ],
            ..Asset::default()
        };
        let files = file_rows(&v);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].name, "adder.yft");
        assert_eq!(files[0].place, "x64/vehicles.rpf");
        assert_eq!(files[1].path, "update/update.rpf/common/data/levels/gta5/vehicles.meta");
        assert_eq!(plain_rows(v.ids.clone()), vec![("handling".to_owned(), "ADDER".to_owned())]);
    }
}
