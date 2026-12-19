//! The asset explorer's catalogues for GTA VI: vehicles, weapons, peds and
//! props from the game's own metadata (`.#mt`, `.#typ`).
//!
//! The files name most things by hash only. A name is shown when the game has
//! it as text somewhere the reader looks (its file names, the lists of its
//! metadata) or it is one of [`words::WORDS`]; else the hash stands in its
//! place (`hash_0E0E822D`), never a guess.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context as _, Result};
use rage_core::hash::{jenkins_bytes, joaat};
use rage_crypto::GtaVKeys;
use rage_rpf::Rpf9;
use rage_rpf::vfs::Node;
use rayon::prelude::*;
use roxmltree::{Document, Node as Xml};

use super::game::Source;
use super::vehicles::{Fields, item_fields};
use super::{Asset, Category};
use crate::models::LoadedModel;

pub mod peds;
pub mod props;
pub mod vehicles;
pub mod weapons;
mod words;

#[cfg(test)]
mod tests;

/// The texts of the game's interface, in American English.
const TEXTS: &str = "data.rpf/data/lang/american_final.rpf/GLOBAL.#ldbmt";

pub struct Gta6;

impl Source for Gta6 {
    fn key(&self) -> &'static str {
        "gta6"
    }

    fn name(&self) -> &'static str {
        "GTA VI"
    }

    fn open(&self, _game_dir: &Path) -> Result<Option<Arc<GtaVKeys>>> {
        crate::rpf9::register(Arc::new(|_| {}));
        Ok(None)
    }

    fn catalogue(&self, category: Category, game_dir: &Path, _keys: Option<Arc<GtaVKeys>>) -> Vec<Asset> {
        catalogue(category, game_dir)
    }

    fn load(&self, game_dir: &Path, _keys: Option<Arc<GtaVKeys>>, asset: &Asset) -> Result<LoadedModel> {
        let path = asset.model_path.as_ref().with_context(|| format!("{} has no model", asset.name))?;
        crate::models::load(game_dir, None, path)
    }

    /// Its content packs bring no assets of the four categories.
    fn dlc<'a>(&self, _path: &'a str) -> Option<&'a str> {
        None
    }

    /// No mods folder is loaded by the game yet.
    fn mods(&self) -> bool {
        false
    }
}

/// The `category` assets of the GTA VI game in `game_dir`, sorted by name.
/// What cannot be read is left out.
pub fn catalogue(category: Category, game_dir: &Path) -> Vec<Asset> {
    let (label, read): (_, fn(&Path) -> Vec<Asset>) = match category {
        Category::Vehicles => ("Reading the vehicles", vehicles::catalogue),
        Category::Weapons => ("Reading the weapons", weapons::catalogue),
        Category::Peds => ("Reading the peds", peds::catalogue),
        Category::Props => ("Reading the props", props::catalogue),
    };
    crate::progress::set(label, 0, 0);
    let mut assets = rage_rpf::in_own_threads(|| read(game_dir));
    crate::progress::clear();
    assets.sort_by_cached_key(|a| a.name.to_ascii_lowercase());
    assets
}

/// The number in `hash_0E0E822D` or `0x0E0E822D`: a hash the XML has no name for.
fn bare_hash(text: &str) -> Option<u32> {
    let digits = text.strip_prefix("hash_").or_else(|| text.strip_prefix("0x"))?;
    (digits.len() == 8).then(|| u32::from_str_radix(digits, 16).ok())?
}

/// The number in `0x64C136F030398043` or `hash_64C136F030398043`.
pub(crate) fn bare_hash64(text: &str) -> Option<u64> {
    let digits = text.strip_prefix("hash_").or_else(|| text.strip_prefix("0x"))?;
    (digits.len() == 16).then(|| u64::from_str_radix(digits, 16).ok())?
}

/// The hash of a value that names something (a model, a label): 0 for none.
pub(crate) fn value_hash(text: &str) -> u32 {
    bare_hash(text).unwrap_or_else(|| if text.is_empty() { 0 } else { joaat(text) })
}

/// The hash of a field, type or enum name; these are hashed as they are spelled.
pub(crate) fn name_hash(name: &str) -> u32 {
    bare_hash(name).unwrap_or_else(|| jenkins_bytes(name.as_bytes()))
}

/// The child element with this name, whether the XML spells it or its hash.
pub(crate) fn child<'a, 'i>(node: Xml<'a, 'i>, name: &str) -> Option<Xml<'a, 'i>> {
    let hash = name_hash(name);
    node.children().find(|c| c.is_element() && name_hash(c.tag_name().name()) == hash)
}

/// The hash in the child element with this name; `None` if it is absent or 0.
pub(crate) fn child_hash(node: Xml, name: &str) -> Option<u32> {
    let text = super::vehicles::simple_value(child(node, name)?)?;
    Some(value_hash(&text)).filter(|h| *h != 0)
}

/// The elements in the list named `name`.
pub(crate) fn list<'a, 'i>(node: Xml<'a, 'i>, name: &str) -> Vec<Xml<'a, 'i>> {
    child(node, name).map(|l| l.children().filter(|c| c.is_element()).collect()).unwrap_or_default()
}

/// The items of the type with this hash, anywhere in a file.
pub(crate) fn items_of<'a, 'i>(doc: &'a Document<'i>, kind: u32) -> impl Iterator<Item = Xml<'a, 'i>> {
    doc.descendants().filter(move |n| n.attribute("type").is_some_and(|t| name_hash(t) == kind))
}

/// The value of the field `name`, whether the XML spelled it or its hash.
fn field<'a>(fields: &'a Fields, name: &str) -> Option<&'a str> {
    let hash = name_hash(name);
    fields.iter().find(|(k, _)| name_hash(k) == hash).map(|(_, v)| v.as_str()).filter(|v| !v.is_empty())
}

/// An enum value or name without its prefix (`VC_SUPER` → `super`);
/// `None` when only its hash is known.
fn label(value: &str, prefix: &str) -> Option<String> {
    (!value.is_empty() && bare_hash(value).is_none()).then(|| super::enum_label(value, prefix))
}

/// Names by their hash.
#[derive(Default)]
struct Names(HashMap<u32, String>);

impl Names {
    /// The words every catalogue may need.
    fn new() -> Self {
        let mut names = Self::default();
        for word in words::WORDS {
            names.0.insert(jenkins_bytes(word.as_bytes()), (*word).to_owned());
            names.add(word);
        }
        names
    }

    fn add(&mut self, name: &str) {
        self.0.entry(joaat(name)).or_insert_with(|| name.to_owned());
    }

    /// Takes the texts in the lists of a file whose root is of the type `root`
    /// (an index file like `weaponcontent.#mt`).
    fn add_listed(&mut self, xml: &str, root: u32) {
        let Ok(doc) = Document::parse(xml) else { return };
        if name_hash(doc.root_element().tag_name().name()) != root {
            return;
        }
        let items = doc.descendants().filter(|n| n.has_tag_name("Item") && n.attribute("value").is_none());
        items
            .filter_map(|n| n.text())
            .map(str::trim)
            .filter(|t| !t.is_empty() && bare_hash(t).is_none())
            .for_each(|t| self.add(t));
    }

    fn of(&self, hash: u32) -> String {
        self.0.get(&hash).cloned().unwrap_or_else(|| rage_formats::names::value(hash))
    }

    /// A value of a file with its name, if it is a hash with a known one.
    /// The hash 0 is no name at all.
    fn show(&self, text: &str) -> String {
        match bare_hash(text) {
            Some(hash) => self.of(hash),
            None if bare_hash64(text) == Some(0) => String::new(),
            None => text.to_owned(),
        }
    }

    /// The simple fields of an item that have a value, with the names known
    /// here.
    fn fields(&self, item: Xml) -> Fields {
        self.named(item_fields(item))
    }

    fn named(&self, fields: Fields) -> Fields {
        fields.into_iter().map(|(k, v)| (self.show(&k), self.show(&v))).filter(|(_, v)| !v.is_empty()).collect()
    }
}

/// The texts of the game's interface by the hash of their label.
#[derive(Default)]
struct Texts(HashMap<u32, String>);

impl Texts {
    fn read(game_dir: &Path) -> Self {
        crate::metadata::load(game_dir, None, TEXTS).map(|xml| Self::parse(&xml.text)).unwrap_or_default()
    }

    fn parse(xml: &str) -> Self {
        let Ok(doc) = Document::parse(xml) else { return Self::default() };
        let texts = doc.descendants().filter_map(|item| {
            let key = item.attribute("key")?;
            let text = item.descendants().find(|n| n.has_tag_name("Text"))?.text()?.trim();
            // Labels without a text of their own are `_`.
            (!text.is_empty() && text != "_").then(|| (value_hash(key), text.to_owned()))
        });
        Self(texts.collect())
    }

    /// The text a field of a file stands for.
    fn of(&self, value: Option<&str>) -> Option<&str> {
        self.0.get(&value_hash(value?)).map(String::as_str)
    }
}

/// A folder of an archive, or a whole archive.
pub(crate) struct Folder {
    pub(crate) rpf: Arc<Rpf9>,
    /// Its path in that archive.
    dir: String,
    /// Its virtual path.
    pub(crate) path: String,
}

/// A file of a folder: its index in the archive, its size unpacked and its
/// virtual path.
pub(crate) struct File {
    pub(crate) index: usize,
    size: u64,
    pub(crate) path: String,
}

impl File {
    /// Its name without folders (`adder.#ft`).
    pub(crate) fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
}

impl Folder {
    /// The folder or archive at a virtual path (mods included).
    pub(crate) fn open(game_dir: &Path, path: &str) -> Option<Self> {
        match rage_mods::resolve(game_dir, path, None).ok()?.0 {
            Node::Rpf9Dir(rpf, dir) => Some(Self { rpf, dir, path: path.to_owned() }),
            _ => None,
        }
    }

    /// Everything below the folder, without what is in archives there.
    pub(crate) fn files(&self) -> Vec<File> {
        let Ok(entries) = self.rpf.entries() else { return Vec::new() };
        let inside = |name: &str| {
            let start = name.get(..self.dir.len()).filter(|s| s.eq_ignore_ascii_case(&self.dir))?;
            let rest = &name[start.len()..];
            if self.dir.is_empty() { Some(rest.to_owned()) } else { rest.strip_prefix('/').map(str::to_owned) }
        };
        let named = entries.iter().enumerate().filter_map(|(index, e)| Some((index, inside(&self.rpf.entry_name(e))?)));
        named
            .map(|(index, name)| File { index, size: entries[index].size, path: format!("{}/{name}", self.path) })
            .collect()
    }

    /// The archives below the folder whose name is wanted (not those inside them).
    pub(crate) fn archives(&self, wanted: fn(&str) -> bool) -> Vec<Folder> {
        let Ok(entries) = self.rpf.entries() else { return Vec::new() };
        self.files()
            .into_par_iter()
            .filter(|f| wanted(f.name()) && self.rpf.is_archive(&entries[f.index]))
            .filter_map(|f| {
                let rpf = Arc::new(self.rpf.open_child(&entries[f.index]).ok()?);
                Some(Folder { rpf, dir: String::new(), path: f.path })
            })
            .collect()
    }

    pub(crate) fn xml(&self, file: &File) -> Option<String> {
        crate::metadata::from_rpf9(&self.rpf, file.index).ok().map(|xml| xml.text)
    }

    /// Whether a file mentions this hash: cheaper than converting it.
    fn mentions(&self, file: &File, hash: u32) -> bool {
        let found = |data: Vec<u8>| data.as_chunks::<4>().0.contains(&hash.to_le_bytes());
        self.rpf.read_at(file.index).is_ok_and(found)
    }
}

/// Model files by the hash of their name.
#[derive(Default)]
pub(crate) struct Models(pub(crate) HashMap<u32, String>);

impl Models {
    fn of(folders: &[Folder]) -> Self {
        let mut models = Self::default();
        for file in folders.iter().flat_map(Folder::files) {
            models.add(&file);
        }
        models
    }

    fn add(&mut self, file: &File) {
        if let Some((stem, _)) = model_name(file.name()) {
            self.0.entry(joaat(stem)).or_insert_with(|| file.path.clone());
        }
    }

    /// The models' names.
    fn stems(&self) -> impl Iterator<Item = &str> {
        self.0.values().filter_map(|p| Some(model_name(p.rsplit('/').next()?)?.0))
    }
}

/// A model file's name and whether it is a fragment (`.#ft`) and not a
/// drawable (`.#dr`).
fn model_name(file: &str) -> Option<(&str, bool)> {
    let (stem, ext) = file.rsplit_once('.')?;
    match ext.to_ascii_lowercase().as_str() {
        "#dr" => Some((stem, false)),
        "#ft" => Some((stem, true)),
        _ => None,
    }
}
