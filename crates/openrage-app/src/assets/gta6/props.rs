//! Props of GTA VI: the models of the prop archives, with their archetypes
//! from the `.#typ` files beside them (size, detail distance). Every model
//! there has one. Low-detail stand-ins are left out.

use std::collections::HashMap;
use std::path::Path;

use rayon::prelude::*;

use super::super::props::{name_hash, parse_ytyp, stats};
use super::super::vehicles::Fields;
use super::super::{Asset, Category};
use super::{File, Folder, Names, bare_hash64, field, model_name};

pub(super) const PROPS: &str = "levels.rpf/levels/americas/props";

/// The folder there with nothing but stand-ins.
const STAND_INS: &str = "batchslod";

/// An archetype's field with the 64-bit hash of its model's name.
const ASSET: &str = "hash_8BFB6095";

/// An archetype: the file that defines it, and its fields.
type Archetype = (String, Fields);

/// The archetypes by the hash of their name, and those hashes by the 64-bit
/// hash of their model's name.
#[derive(Default)]
struct Archetypes {
    by_name: HashMap<u32, Archetype>,
    by_asset: HashMap<u64, u32>,
}

impl Archetypes {
    fn add(&mut self, path: &str, xml: &str) {
        for (hash, fields) in parse_ytyp(xml) {
            if let Some(asset) = field(&fields, ASSET).and_then(bare_hash64) {
                self.by_asset.insert(asset, hash);
            }
            self.by_name.insert(hash, (path.to_owned(), fields));
        }
    }
}

pub(super) fn catalogue(game_dir: &Path) -> Vec<Asset> {
    let archives = Folder::open(game_dir, PROPS).map(|f| f.archives(|_| true)).unwrap_or_default();
    let files: Vec<(&Folder, File)> =
        archives.iter().flat_map(|a| a.files().into_iter().map(move |f| (a, f))).collect();
    let definitions: Vec<(&str, String)> = files
        .par_iter()
        .filter(|(_, f)| f.name().ends_with(".#typ"))
        .filter_map(|(archive, f)| Some((f.path.as_str(), archive.xml(f)?)))
        .collect();
    let mut archetypes = Archetypes::default();
    for (path, xml) in &definitions {
        archetypes.add(path, xml);
    }
    let mut names = Names::new();
    files.iter().filter_map(|(_, f)| model_name(f.name())).for_each(|(stem, _)| names.add(stem));
    files.par_iter().filter_map(|(_, f)| prop(&f.path, &archetypes, &names)).collect()
}

/// A prop from its model file, if it is one.
fn prop(path: &str, archetypes: &Archetypes, names: &Names) -> Option<Asset> {
    let (stem, fragment) = model_name(path.rsplit('/').next()?)?;
    // An entry without a name is called by its place and the hash of its name.
    let unnamed = path.contains("/entries/").then(|| unnamed_hash(stem)).flatten();
    let hash = match unnamed {
        Some(asset) => archetypes.by_asset.get(&asset).copied(),
        None => Some(name_hash(stem)),
    };
    let name = match (unnamed, hash) {
        (None, _) => stem.to_owned(),
        (Some(_), Some(hash)) => names.of(hash),
        (Some(asset), None) => format!("hash_{asset:016X}"),
    };
    let (class, set) = place(path);
    if class == STAND_INS || is_stand_in(&name) {
        return None;
    }
    let (meta_path, fields) = hash.and_then(|h| archetypes.by_name.get(&h)).cloned().unwrap_or_default();
    Some(Asset {
        category: Category::Props,
        title: set,
        class,
        info: if fragment { "fragment" } else { "drawable" }.to_owned(),
        ids: super::super::file_rows(Some(&path.to_owned()), &meta_path),
        stats: stats(&fields),
        fields: names.named(fields),
        model_path: Some(path.to_owned()),
        meta_path,
        name,
        ..Asset::default()
    })
}

/// The hash in the name of an unnamed entry: `000031_3548f8bdfc5925bd`.
fn unnamed_hash(stem: &str) -> Option<u64> {
    let (_, hash) = stem.split_once('_')?;
    (hash.len() == 16).then(|| u64::from_str_radix(hash, 16).ok())?
}

/// A coarse version for the distance (`…_lod`, `…_batchlod`, `batch_slod_…`)
/// or a finer one (`…_hi`).
fn is_stand_in(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.ends_with("lod") || name.ends_with("_hi") || name.starts_with("slod_") || name.contains("_slod")
}

/// The folder a prop lies in, and its archive: (`level design`, `am_ld_icons`).
fn place(path: &str) -> (String, String) {
    let mut parts = path.strip_prefix(PROPS).unwrap_or(path).split('/').filter(|p| !p.is_empty());
    let folder = parts.next().unwrap_or_default().replace('_', " ");
    let archive = parts.next().unwrap_or_default();
    (folder, archive.strip_suffix(".rpf").unwrap_or(archive).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<CMapTypes><archetypes>
        <Item type="CBaseArchetypeDef"><hash_8BFB6095>hash_3548F8BDFC5925BD</hash_8BFB6095>
         <lodDist value="60" /><bbMin x="-1" y="-1" z="0" /><bbMax x="1" y="1" z="3" /><name>hash_00C0FFE1</name></Item>
        <Item type="CBaseArchetypeDef"><lodDist value="20" /><name>zz_chair</name></Item>
        </archetypes></CMapTypes>"#;

    fn read(file: &str) -> Option<Asset> {
        let mut archetypes = Archetypes::default();
        archetypes.add("levels.rpf/a_metadata.rpf/a.#typ", XML);
        prop(&format!("{PROPS}/level_design/am_set.rpf/{file}"), &archetypes, &Names::default())
    }

    #[test]
    fn a_prop_has_the_numbers_of_its_archetype() {
        let chair = read("Zz_Chair.#ft").unwrap();
        assert_eq!((chair.name.as_str(), chair.title.as_str()), ("Zz_Chair", "am_set"));
        assert_eq!((chair.class.as_str(), chair.info.as_str()), ("level design", "fragment"));
        assert_eq!(chair.stats, [("lod", "20".to_owned(), "m")]);
        assert_eq!(chair.meta_path, "levels.rpf/a_metadata.rpf/a.#typ");
    }

    #[test]
    fn an_unnamed_file_is_matched_by_the_hash_of_its_model() {
        let found = read("entries/000031_3548f8bdfc5925bd.#dr").unwrap();
        assert_eq!(found.name, "hash_00C0FFE1");
        assert_eq!(found.stats[0], ("size", "2.0 × 2.0 × 3.0".to_owned(), "m"));
        let unknown = read("entries/000032_00000000000000ff.#dr").unwrap();
        assert_eq!((unknown.name.as_str(), unknown.meta_path.as_str()), ("hash_00000000000000FF", ""));
    }

    #[test]
    fn stand_ins_and_other_files_are_no_props() {
        for file in ["a_slod.#dr", "a_batchlod.#dr", "batch_slod_a.#dr", "A_LOD.#dr", "a_hi.#ft", "a.#bdr", "a.#typ"] {
            assert_eq!(read(file), None, "{file}");
        }
        assert!(read("a_hinge.#dr").is_some());
    }
}
