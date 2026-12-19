//! Textures that many texture dictionaries share: a dictionary names the one
//! above it (GTA V: `gtxd.ymt`, `gtxd.meta`), which holds what it lacks.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use rage_crypto::GtaVKeys;
use rage_formats::ytd::TextureDictionary;
use rage_rpf::vfs::Node;

use super::{child, parse_doc, text};
use crate::models::LoadedModel;

/// How many dictionaries above one another are followed at most.
const DEEPEST: usize = 8;

/// A metadata file as XML: converted, or as it is when it is XML already.
pub(super) fn as_xml(data: &[u8]) -> Result<String> {
    if data.trim_ascii_start().starts_with(b"<") {
        return Ok(String::from_utf8_lossy(data).into_owned());
    }
    Ok(crate::metadata::from_bytes(data)?.text)
}

/// The dictionaries a file of relationships (as XML) names, each with the one above it.
pub(super) fn parents(xml: &str) -> Vec<(String, String)> {
    let Some(doc) = parse_doc(xml) else { return Vec::new() };
    let Some(list) = child(doc.root_element(), "txdRelationships") else { return Vec::new() };
    list.children().filter_map(|item| Some((text(item, "child")?, text(item, "parent")?))).collect()
}

/// The dictionary at this path of the game.
pub(super) fn read(game_dir: &Path, keys: Option<Arc<GtaVKeys>>, tpath: &str) -> Option<TextureDictionary> {
    let (Node::ArchiveFile(rpf, id), _) = rage_mods::resolve(game_dir, tpath, keys).ok()? else { return None };
    rage_formats::ytd::parse(&rpf.read_resource(id).ok()?).ok()
}

/// Gives `model` its `own` dictionary and, while it still lacks textures, the ones above it.
/// `read` gives a dictionary with the name the files know it by, which may be
/// written otherwise (`hash_…`, another case) where it is named.
pub(super) fn add_textures(
    model: &mut LoadedModel,
    own: Option<&str>,
    parents: &HashMap<String, String>,
    read: &dyn Fn(&str) -> Option<(String, TextureDictionary)>,
) {
    let mut next = own.map(str::to_owned);
    for depth in 0..DEEPEST {
        let Some(txd) = next.take() else { return };
        if depth > 0 && !model.lacks_textures() {
            return;
        }
        let name = match read(&txd) {
            Some((name, dict)) => {
                let file = format!("{name}.ytd");
                if !model.external.iter().any(|(n, _)| n.eq_ignore_ascii_case(&file)) {
                    model.add_textures(file, dict);
                }
                name
            }
            None => txd,
        };
        next = super::find_named(parents, &name).map(|(_, parent)| parent.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relationships_name_the_dictionary_above_in_lowercase() {
        let xml = "<CMapParentTxds><txdRelationships>\
            <item><parent>GlobalRoads</parent><child>dt1_rd1</child></item>\
            <item><parent>x</parent></item></txdRelationships></CMapParentTxds>";
        assert_eq!(parents(xml), [("dt1_rd1".to_owned(), "globalroads".to_owned())]);
        assert!(parents("<other/>").is_empty() && parents("no xml").is_empty());
    }

    #[test]
    fn xml_stays_as_it_is() {
        assert_eq!(as_xml(b"  <a/>").unwrap(), "  <a/>");
    }

    #[test]
    fn a_model_that_lacks_nothing_does_not_read_the_dictionaries_above() {
        let mut model = LoadedModel::from_drawables(Vec::new());
        let parents = HashMap::from([("a".to_owned(), "b".to_owned()), ("b".to_owned(), "a".to_owned())]);
        let asked = std::cell::RefCell::new(Vec::new());
        let read = |txd: &str| {
            asked.borrow_mut().push(txd.to_owned());
            None
        };
        add_textures(&mut model, Some("a"), &parents, &read);
        assert_eq!(*asked.borrow(), ["a"]);
    }

    fn lacking(name: &str) -> LoadedModel {
        use rage_formats::drawable::{Drawable, Shader, param};
        let mut shader = Shader::default();
        shader.samplers.push((param::DIFFUSE_SAMPLER, name.to_owned()));
        shader.textures.push(name.to_owned());
        let drawable = Drawable { name: "d".into(), shaders: vec![shader], ..Drawable::default() };
        LoadedModel::from_drawables(vec![("d".into(), drawable)])
    }

    #[test]
    fn the_dictionary_above_is_found_when_the_archetype_names_its_own_by_hash() {
        let mut model = lacking("wall");
        let parents = HashMap::from([("cs1_01".to_owned(), "cs1_shared".to_owned())]);
        let asked = std::cell::RefCell::new(Vec::new());
        let read = |txd: &str| {
            asked.borrow_mut().push(txd.to_owned());
            let hash = rage_core::hash::joaat("cs1_01");
            (txd == format!("hash_{hash:08X}")).then(|| ("cs1_01".to_owned(), empty()))
        };
        let own = format!("hash_{:08X}", rage_core::hash::joaat("cs1_01"));
        add_textures(&mut model, Some(&own), &parents, &read);
        assert_eq!(asked.borrow()[1], "cs1_shared", "followed under the name the files know");
        assert_eq!(model.external.len(), 1);
    }

    #[test]
    fn a_parent_named_in_another_case_is_followed() {
        let mut model = lacking("wall");
        let parents = HashMap::from([("hash_0a0b0c0d".to_owned(), "shared".to_owned())]);
        let asked = std::cell::RefCell::new(Vec::new());
        let read = |txd: &str| {
            asked.borrow_mut().push(txd.to_owned());
            None
        };
        add_textures(&mut model, Some("HASH_0A0B0C0D"), &parents, &read);
        assert_eq!(*asked.borrow(), ["HASH_0A0B0C0D", "shared"]);
    }

    fn empty() -> TextureDictionary {
        let layout = rage_formats::ytd::Layout::Rdr2;
        TextureDictionary {
            textures: Vec::new(),
            errors: Vec::new(),
            layout,
            version: 0,
            root: Vec::new(),
            stored: Vec::new(),
        }
    }
}
