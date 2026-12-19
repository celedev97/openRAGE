//! Reading the links from a game's files: GTA V through its search index,
//! RDR2 from its ped list, clip sets and animation archives.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use rage_core::game::Game;
use rage_crypto::GtaVKeys;
use rage_index::Index;
use rayon::prelude::*;

use super::{
    ClipSets, Link, Linked, PedFields, Roof, archetype_link, model_name, name_hash, parse_peds, parse_vehicles,
    ped_links, pick_copy, roof_link,
};

/// The model to look up: its file and, for an RDR2 ped, the ped's name.
#[derive(Debug, Clone, Copy)]
pub struct ModelRef<'a> {
    pub vpath: &'a str,
    pub ped: Option<&'a str>,
}

/// The animations the game in `game_dir` links to a model (slow the first
/// time for each game: run it off the UI thread).
pub fn lookup(game_dir: &Path, keys: Option<Arc<GtaVKeys>>, model: ModelRef) -> Linked {
    // A folder with the programs of several games takes RDR2 first, then GTA IV, then GTA V
    // (what `game_of` does); one of no known game is read as GTA V.
    match crate::batch::game_of(game_dir) {
        Game::Rdr2 => rdr2(game_dir, model),
        Game::Gta4 | Game::Gta6 => note("OpenRAGE does not read which animations this game links to its models yet."),
        Game::Gta5(_) => gta5(game_dir, keys, model.vpath),
    }
}

fn note(text: &str) -> Linked {
    Linked { links: Vec::new(), note: text.to_owned() }
}

/// The file name of a virtual path.
fn file_name(vpath: &str) -> &str {
    vpath.rsplit('/').next().unwrap_or(vpath)
}

/// Caches what was read from each game, by its folder.
fn cached<T: Send + Sync + 'static>(
    cache: &'static OnceLock<Mutex<HashMap<PathBuf, Arc<T>>>>,
    game_dir: &Path,
    build: impl FnOnce() -> T,
) -> Arc<T> {
    let map = cache.get_or_init(Default::default);
    if let Some(found) = map.lock().ok().and_then(|m| m.get(game_dir).cloned()) {
        return found;
    }
    let built = Arc::new(build());
    if let Ok(mut m) = map.lock() {
        m.insert(game_dir.to_owned(), built.clone());
    }
    built
}

/// What GTA V's metadata files say about peds, vehicles and clip sets.
#[derive(Default)]
struct Gta5Data {
    /// Ped name → file it is defined in and its fields.
    peds: HashMap<String, (String, PedFields)>,
    /// Vehicle model → file it is defined in and its roof.
    vehicles: HashMap<String, (String, Roof)>,
    sets: ClipSets,
}

const NO_INDEX: &str =
    "The search index is needed to find the animations the game links to this model; it may still be building.";

fn gta5(game_dir: &Path, keys: Option<Arc<GtaVKeys>>, vpath: &str) -> Linked {
    let Some(index) = crate::index_path(game_dir).filter(|p| p.exists()).and_then(|p| Index::open(&p).ok()) else {
        return note(NO_INDEX);
    };
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Arc<Gta5Data>>>> = OnceLock::new();
    let data = cached(&CACHE, game_dir, || gta5_data(game_dir, keys.clone(), &index));
    let name = model_name(vpath);
    let mut linked = if let Some((file, fields)) = data.peds.get(&name) {
        ped(fields, &data.sets, file)
    } else if let Some((file, roof)) = data.vehicles.get(&name) {
        vehicle(roof, file)
    } else {
        prop(game_dir, keys, &index, vpath, &name)
    };
    locate(&index, &mut linked, vpath);
    linked
}

/// The links of a ped and a note on what is missing.
fn ped(fields: &PedFields, sets: &ClipSets, file: &str) -> Linked {
    let (links, unknown) = ped_links(fields, sets, file);
    let mut note = if links.is_empty() { format!("{file} links no animations to this ped.") } else { String::new() };
    if !unknown.is_empty() {
        note = format!("{note} Clip sets not found: {}.", unknown.join(", ")).trim().to_owned();
    }
    Linked { links, note }
}

fn vehicle(roof: &Roof, file: &str) -> Linked {
    match roof_link(roof, file) {
        Some(link) => Linked { links: vec![link], note: String::new() },
        None => note(&format!(
            "{file} links no animation to this vehicle: the game moves its doors, wheels and other parts itself (the clips of vehiclelayouts.meta move the peds getting in)."
        )),
    }
}

/// A prop: the archetype of the `.ytyp` files beside it.
fn prop(game_dir: &Path, keys: Option<Arc<GtaVKeys>>, index: &Index, vpath: &str, name: &str) -> Linked {
    let folder = vpath.rsplit_once('/').map_or("", |(d, _)| d);
    let archive = folder.rsplit('/').find(|p| p.to_ascii_lowercase().ends_with(".rpf")).unwrap_or(folder);
    let ytyps: Vec<String> = search(index, &format!("ext:ytyp in:{archive}"), 200)
        .into_iter()
        .filter(|v| v.rsplit_once('/').is_some_and(|(d, _)| d.eq_ignore_ascii_case(folder)))
        .collect();
    for ytyp in &ytyps {
        let Ok(xml) = crate::metadata::load(game_dir, keys.clone(), ytyp) else { continue };
        if let Some(link) = archetype_link(&xml.text, name, file_name(ytyp)) {
            return Linked { links: vec![link], note: String::new() };
        }
    }
    note(if ytyps.is_empty() {
        "No ped, vehicle or object definition names this model, so the game links no animation to it."
    } else {
        "The object definitions (.ytyp) beside this model give it no clip dictionary."
    })
}

/// Virtual paths of the index's hits for `query`.
fn search(index: &Index, query: &str, limit: usize) -> Vec<String> {
    index.search(query, limit, None).map(|r| r.hits.into_iter().map(|h| h.vpath).collect()).unwrap_or_default()
}

/// Files named like `accept` wants, in the order the game reads them: the
/// base game first, updates and their packs last (their entries win).
fn files(index: &Index, query: &str, accept: impl Fn(&str) -> bool) -> Vec<String> {
    let mut out: Vec<String> = search(index, &format!("{query} only:name"), 1000)
        .into_iter()
        .filter(|v| accept(&file_name(v).to_ascii_lowercase()))
        .collect();
    out.sort_by_key(|v| (v.to_ascii_lowercase().starts_with("update/"), v.to_ascii_lowercase()));
    out.dedup();
    out
}

/// The XML of each file, in order (files that cannot be read are left out).
fn read_all(game_dir: &Path, keys: Option<Arc<GtaVKeys>>, vpaths: &[String]) -> Vec<(String, String)> {
    vpaths
        .par_iter()
        .filter_map(|v| Some((v.clone(), crate::metadata::load(game_dir, keys.clone(), v).ok()?.text)))
        .collect()
}

fn gta5_data(game_dir: &Path, keys: Option<Arc<GtaVKeys>>, index: &Index) -> Gta5Data {
    let mut data = Gta5Data::default();
    let mut ped_files = files(index, "peds.ymt", |f| f == "peds.ymt");
    ped_files.extend(files(index, "peds.meta", |f| f.ends_with("peds.meta")));
    for (vpath, xml) in read_all(game_dir, keys.clone(), &ped_files) {
        let file = file_name(&vpath).to_owned();
        data.peds.extend(parse_peds(&xml).into_iter().map(|(name, fields)| (name, (file.clone(), fields))));
    }
    let vehicle_files = files(index, "vehicles.meta", |f| f == "vehicles.meta");
    for (vpath, xml) in read_all(game_dir, keys.clone(), &vehicle_files) {
        let file = file_name(&vpath).to_owned();
        data.vehicles.extend(parse_vehicles(&xml).into_iter().map(|(name, roof)| (name, (file.clone(), roof))));
    }
    let mut set_files = files(index, "clip_sets.ymt", |f| f == "clip_sets.ymt");
    set_files.extend(files(index, "clip_sets.xml", |f| f == "clip_sets.xml"));
    for (_, xml) in read_all(game_dir, keys, &set_files) {
        data.sets.add_xml(&xml);
    }
    data
}

/// The name of a file without its extension.
fn stem(vpath: &str) -> &str {
    let file = file_name(vpath);
    file.rsplit_once('.').map_or(file, |(s, _)| s)
}

/// Finds each link's dictionary in the game's files, by the hash of its name
/// (the data may give only the hash); the file then names it.
fn locate(index: &Index, linked: &mut Linked, model: &str) {
    for link in &mut linked.links {
        let hash = name_hash(&link.dictionary);
        let copies: Vec<String> = search(index, &format!("0x{hash:08X} ext:ycd"), 100)
            .into_iter()
            .filter(|v| rage_core::hash::joaat(stem(v)) == hash)
            .collect();
        link.vpath = pick_copy(&copies, model).cloned();
        name_from_file(link);
    }
}

/// A dictionary the data names by hash takes the name of its file, if that has one.
fn name_from_file(link: &mut Link) {
    let Some(vpath) = &link.vpath else { return };
    let name = stem(vpath);
    if link.dictionary.starts_with("hash_") && !vpath.contains("/hash/") {
        link.dictionary = name.to_owned();
    }
}

/// RDR2's ped list and clip sets.
const RDR2_CLIP_SETS: &str = "data_0.rpf/data/anim/clip_sets/clip_sets.ymt";
/// Where RDR2 keeps the clip dictionaries of the game (not of cutscenes and scenes).
const RDR2_CLIPS: [&str; 2] = ["anim_0.rpf/anim/ingame", "anim_0.rpf/anim/megadictionaries"];

#[derive(Default)]
struct Rdr2Data {
    peds: HashMap<String, PedFields>,
    sets: ClipSets,
    /// Clip dictionaries by the hash of their name → virtual path.
    dictionaries: HashMap<u32, String>,
}

fn rdr2(game_dir: &Path, model: ModelRef) -> Linked {
    let name = model.ped.map(str::to_ascii_lowercase).unwrap_or_else(|| model_name(model.vpath));
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Arc<Rdr2Data>>>> = OnceLock::new();
    let data = cached(&CACHE, game_dir, || rdr2_data(game_dir));
    let Some(fields) = data.peds.get(&name) else {
        return note("RDR2: only people and animals of metapeds.ymt are linked to their animations so far.");
    };
    let mut linked = ped(fields, &data.sets, "metapeds.ymt");
    for link in &mut linked.links {
        link.vpath = data.dictionaries.get(&name_hash(&link.dictionary)).cloned();
        name_from_file(link);
    }
    linked
}

fn rdr2_data(game_dir: &Path) -> Rdr2Data {
    let xml = |vpath: &str| crate::metadata::load(game_dir, None, vpath).map(|x| x.text).unwrap_or_default();
    let mut sets = ClipSets::default();
    sets.add_xml(&xml(RDR2_CLIP_SETS));
    Rdr2Data {
        peds: parse_peds(&xml(crate::rdr2::metaped::PED_LIST)),
        sets,
        dictionaries: RDR2_CLIPS.iter().flat_map(|root| rdr2_dictionaries(game_dir, root)).collect(),
    }
}

/// The clip dictionaries of the archives in the folder `root`, by the hash their entries carry.
fn rdr2_dictionaries(game_dir: &Path, root: &str) -> HashMap<u32, String> {
    let Ok((rage_rpf::vfs::Node::Rpf8Dir(rpf, dir), _)) = rage_mods::resolve(game_dir, root, None) else {
        return HashMap::new();
    };
    let Some(entries) = rpf.entries() else { return HashMap::new() };
    let top = root.split('/').next().unwrap_or_default();
    rpf.list_dir(&dir)
        .1
        .par_iter()
        .filter_map(|&i| Some((rpf.entry_name(i), rpf.open_child(entries.get(i)?).ok()?)))
        .flat_map_iter(|(archive, child)| {
            let count = child.entries().map_or(0, <[_]>::len);
            (0..count)
                .filter_map(|j| {
                    let name = child.entry_name(j);
                    let hash = child.entries()?.get(j)?.hash;
                    name.to_ascii_lowercase().ends_with(".ycd").then(|| (hash, format!("{top}/{archive}/{name}")))
                })
                .collect::<Vec<_>>()
        })
        .collect()
}
