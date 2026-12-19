//! Peds of GTA VI, from `metapeds.#mt`. Each names the skeleton it is built
//! on and its kit: what it is put together from ([`crate::gta6::kits`]). The
//! kit is given as its model, which the model loading turns into the ped in
//! its first outfit. Of people the skeleton they share is named, too.

use std::collections::HashMap;
use std::path::Path;

use rage_rpf::rpf9::names::hash64;
use roxmltree::Document;

use super::super::vehicles::Fields;
use super::super::{Asset, Category};
use super::{Folder, Names, Texts, bare_hash64, field, label, model_name};

const METAPEDS: &str = "packs.rpf/packs/base/data/metapeds.#mt";
const SKELETONS: &str = "packs.rpf/packs/base/models/metaped_fragments.rpf";
/// One kit per ped, with its name.
const KITS: &str = "packs.rpf/packs/base/data/character_kits_streamed.rpf";

/// The list of peds; a ped's skeleton, its kit, the label of its name for the player,
/// and what kind of ped it is.
const PEDS: &str = "hash_5A24736F";
const SKELETON: &str = "hash_93124EBD";
const KIT: &str = "hash_E91FA78E";
const LABEL: &str = "hash_72595C32";
const KIND: &str = "hash_588BE64B";
/// How the names of the skeletons start that people share.
const SHARED: &str = "ambient_";

pub(super) fn catalogue(game_dir: &Path) -> Vec<Asset> {
    let Ok(xml) = crate::metadata::load(game_dir, None, METAPEDS) else { return Vec::new() };
    let files = |path| Folder::open(game_dir, path).map(|f| f.files()).unwrap_or_default();
    let mut names = Names::new();
    let mut kits = HashMap::new();
    if let Some(folder) = Folder::open(game_dir, KITS) {
        let entries = folder.rpf.entries().unwrap_or_default();
        for kit in folder.files() {
            let Some(name) = kit.name().strip_suffix(".#kit") else { continue };
            names.add(name);
            if let Some(hash) = entries.get(kit.index).and_then(|entry| folder.rpf.name_hash64(entry)) {
                kits.insert(hash, kit.path);
            }
        }
    }
    let mut skeletons = HashMap::new();
    for file in files(SKELETONS) {
        if let Some((stem, true)) = model_name(file.name()) {
            names.add(stem);
            skeletons.insert(hash64(stem.as_bytes()), file.path.clone());
        }
    }
    let texts = Texts::read(game_dir);
    parse(&xml.text, &names).into_iter().filter_map(|f| ped(f, &skeletons, &kits, &texts)).collect()
}

/// The peds' simple fields.
fn parse(xml: &str, names: &Names) -> Vec<Fields> {
    let Ok(doc) = Document::parse(xml) else { return Vec::new() };
    super::list(doc.root_element(), PEDS).into_iter().map(|item| names.fields(item)).collect()
}

/// Files by the hashes of their names.
type Files = HashMap<u64, String>;

fn ped(fields: Fields, skeletons: &Files, kits: &Files, texts: &Texts) -> Option<Asset> {
    let name = field(&fields, "Name")?.to_owned();
    let file = |name, files: &Files| files.get(&field(&fields, name).and_then(bare_hash64)?).cloned();
    let skeleton = file(SKELETON, skeletons);
    let shared =
        |path: &&String| path.rsplit('/').next().is_some_and(|file| file.to_ascii_lowercase().starts_with(SHARED));
    let body = skeleton.as_ref().filter(shared);
    // Without its kit an animal is put together from files found by their
    // names. A person would look like everybody else.
    let model_path = file(KIT, kits).or_else(|| skeleton.clone().filter(|s| !shared(&s)));
    let mut ids = super::super::file_rows(model_path.as_ref(), METAPEDS);
    if let Some(body) = body {
        ids.insert(0, ("body".to_owned(), body.clone()));
    }
    Some(Asset {
        category: Category::Peds,
        title: texts.of(field(&fields, LABEL)).unwrap_or_default().to_owned(),
        class: field(&fields, "RelationshipGroup").and_then(|g| label(g, "REL_")).unwrap_or_else(|| "other".to_owned()),
        info: field(&fields, KIND).and_then(|k| label(k, "")).filter(|k| k != "none").unwrap_or_default(),
        ids,
        model_path,
        meta_path: METAPEDS.to_owned(),
        fields,
        name,
        ..Asset::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rage_core::hash::joaat;

    /// A ped with the kit `kit_<name>`, which the game has if `with_kit`.
    fn peds(skeleton: &str, name: &str, with_kit: bool) -> Asset {
        let hash = |name: &str| hash64(name.as_bytes());
        let kit = format!("kit_{name}");
        let xml = format!(
            r#"<R><hash_5A24736F><Item><hash_E91FA78E value="0x{:016X}" /><Name value="{name}" />
             <hash_93124EBD value="0x{:016X}" />
             <hash_72595C32 value="0x{:08X}" /><RelationshipGroup value="REL_WILD_ANIMAL" />
             <hash_588BE64B value="Bird" /></Item></hash_5A24736F></R>"#,
            hash(&kit),
            hash(skeleton),
            joaat("toad"),
        );
        let path = |stem: &str| (hash(stem), format!("f.rpf/{stem}.#ft"));
        let skeletons = HashMap::from([path("cra_toad"), path("Ambient_MaleBody")]);
        let kits = with_kit.then(|| (hash(&kit), "k.rpf/a.#kit".to_owned())).into_iter().collect();
        let texts = Texts(HashMap::from([(joaat("toad"), "Toad".to_owned())]));
        ped(parse(&xml, &Names::new()).remove(0), &skeletons, &kits, &texts).unwrap()
    }

    #[test]
    fn a_ped_has_its_kit_as_model() {
        let asset = peds("ambient_malebody", "0x00C0FFE1", true);
        assert_eq!(asset.name, "hash_00C0FFE1");
        assert_eq!(asset.model_path.as_deref(), Some("k.rpf/a.#kit"));
        assert_eq!(asset.ids[0], ("body".to_owned(), "f.rpf/Ambient_MaleBody.#ft".to_owned()));

        let asset = peds("cra_toad", "cra_toad", true);
        assert_eq!(asset.model_path.as_deref(), Some("k.rpf/a.#kit"));
        assert_eq!((asset.title.as_str(), asset.class.as_str(), asset.info.as_str()), ("Toad", "wild animal", "bird"));
        assert!(asset.ids.iter().all(|(k, _)| k != "body"));
    }

    #[test]
    fn without_a_kit_only_an_animal_has_a_model() {
        assert_eq!(peds("cra_toad", "cra_toad", false).model_path.as_deref(), Some("f.rpf/cra_toad.#ft"));
        assert_eq!(peds("ambient_malebody", "somebody", false).model_path, None);
    }
}
