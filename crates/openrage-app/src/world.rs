//! The game world for showing places: where every map placement file
//! (`.ymap`) lies, what every archetype (`.ytyp`) looks like (its texture
//! dictionary, and for interiors the objects inside), and the objects near a
//! point.
//!
//! Reading all of this takes a few seconds, so it is cached
//! (`<cache dir>/openrage/world-<game>.tsv`) and rebuilt when the search
//! index changes.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use rage_core::game::Game;
use rage_crypto::GtaVKeys;
use rage_rpf::Rpf7;
use rage_rpf::vfs;
use rayon::prelude::*;

use rage_formats::math::{self, Mat4};

use crate::detect::collect_rpfs;

mod archetype_textures;
mod field;
pub mod lakes;
pub mod sea;
pub use archetype_textures::add_archetype_textures;
mod shared;
pub use field::{CELL, Field, Levels, NearField, Seen, Sight, Switches, densest};

const CACHE_VERSION: &str = "openrage-world 8";

/// An object inside an interior, relative to the interior.
#[derive(Debug, Clone)]
pub struct InteriorObject {
    pub archetype: String,
    pub position: [f32; 3],
    pub rotation: [f32; 4],
}

#[derive(Debug, Clone, Default)]
pub struct Archetype {
    /// Texture dictionary name (without `.ytd`), if any.
    pub textures: Option<String>,
    /// The drawable dictionary (without `.ydd`) its model is kept in, if
    /// it has no file of its own (most of GTA V's low-detail stand-ins).
    pub drawables: Option<String>,
    /// A shadow proxy: a plain closed hull around a tunnel or room (or a strip over a gap in its walls)
    /// that only keeps the light out. The game draws it into shadow maps, never into view.
    pub shadow_proxy: bool,
    /// For interiors (`CMloArchetypeDef`): the objects inside.
    pub interior: Vec<InteriorObject>,
}

#[derive(Debug, Clone, Default)]
pub struct World {
    /// Map placement files with their streaming extents.
    pub maps: Vec<(String, [f32; 3], [f32; 3])>,
    /// Archetypes by lowercase name.
    pub archetypes: HashMap<String, Archetype>,
    /// Texture dictionaries (lowercase, without `.ytd`) with the one that
    /// holds what they lack: textures many of them share.
    pub parents: HashMap<String, String>,
    /// The map files that place an interior.
    pub with_interiors: Vec<String>,
}

/// A placed object: its archetype and where it stands in the world.
#[derive(Debug, Clone)]
pub struct Placed {
    pub archetype: String,
    pub transform: Mat4,
}

fn cache_path(game_dir: &Path) -> Option<PathBuf> {
    let index = crate::index_path(game_dir)?;
    let name = index.file_name()?.to_string_lossy().replace("index-", "world-").replace(".sqlite", ".tsv");
    Some(index.with_file_name(name))
}

fn vec3(n: roxmltree::Node) -> Option<[f32; 3]> {
    Some([n.attribute("x")?.parse().ok()?, n.attribute("y")?.parse().ok()?, n.attribute("z")?.parse().ok()?])
}

fn quat(n: roxmltree::Node) -> Option<[f32; 4]> {
    let [x, y, z] = vec3(n)?;
    Some([x, y, z, n.attribute("w")?.parse().ok()?])
}

fn child<'a, 'i>(n: roxmltree::Node<'a, 'i>, name: &str) -> Option<roxmltree::Node<'a, 'i>> {
    n.children().find(|c| c.has_tag_name(name))
}

fn text(n: roxmltree::Node, name: &str) -> Option<String> {
    child(n, name).and_then(|c| c.text()).map(|t| t.trim().to_ascii_lowercase()).filter(|t| !t.is_empty())
}

fn parse_doc(xml: &str) -> Option<roxmltree::Document<'_>> {
    roxmltree::Document::parse_with_options(
        xml,
        roxmltree::ParsingOptions { allow_dtd: false, nodes_limit: u32::MAX, ..Default::default() },
    )
    .ok()
}

/// The `flags` of an entity or archetype (written as a signed or an unsigned number).
fn flags(item: roxmltree::Node) -> u32 {
    child(item, "flags").and_then(|f| f.attribute("value")?.parse::<i64>().ok()).unwrap_or(0) as u32
}

/// The flag of an archetype that is a [shadow proxy](Archetype::shadow_proxy).
const SHADOW_PROXY: u32 = 1 << 11;

/// Whether the game never draws this entity (an `Item` of a map file or an
/// interior) as itself: a copy of a tunnel or room made only to be seen in
/// reflections, in water or in a mirror, or only to cast its shadow. Such a
/// copy lies over the walls it stands for, mostly without textures.
fn never_in_view(e: roxmltree::Node) -> bool {
    /// Only for shadows, only for reflections, only for those in water.
    const ELSEWHERE_ONLY: u32 = 1 << 23 | 1 << 25 | 1 << 27;
    const NOT_IN_REFLECTIONS: u32 = 1 << 24;
    const MIRROR: u32 = 1 << 29;
    let flags = flags(e);
    // Rooms with a mirror give `MIRROR` to what is seen in the mirror as well as in the room (a barber's
    // walls), always along with `NOT_IN_REFLECTIONS`; what is there for the mirror only has it alone.
    flags & ELSEWHERE_ONLY != 0 || flags & (MIRROR | NOT_IN_REFLECTIONS) == MIRROR
}

/// Archetypes of one `.ytyp`.
///
/// The hulls that only cast shadows are known by their archetype alone: most of their entities have
/// the flags of any other object.
fn read_ytyp(xml: &str) -> Vec<(String, Archetype)> {
    let Some(doc) = parse_doc(xml) else { return Vec::new() };
    let Some(list) = child(doc.root_element(), "archetypes") else { return Vec::new() };
    let mut out = Vec::new();
    for item in list.children().filter(|c| c.has_tag_name("Item")) {
        let Some(name) = text(item, "name") else { continue };
        let mut a = Archetype {
            textures: text(item, "textureDictionary"),
            drawables: text(item, "drawableDictionary"),
            shadow_proxy: flags(item) & SHADOW_PROXY != 0,
            interior: Vec::new(),
        };
        if item.attribute("type") == Some("CMloArchetypeDef") {
            // The interior's own objects, and those of its entity sets (rooms
            // and furnishings that can be switched on; often the walls too).
            let mut lists: Vec<roxmltree::Node> = child(item, "entities").into_iter().collect();
            if let Some(sets) = child(item, "entitySets") {
                for set in sets.children().filter(|c| c.has_tag_name("Item")) {
                    lists.extend(child(set, "entities"));
                }
            }
            for e in lists.iter().flat_map(|l| l.children()).filter(|c| c.has_tag_name("Item")) {
                let (Some(arch), Some(p), Some(r)) = (
                    text(e, "archetypeName"),
                    child(e, "position").and_then(vec3),
                    child(e, "rotation").and_then(quat),
                ) else {
                    continue;
                };
                if never_in_view(e) {
                    continue;
                }
                a.interior.push(InteriorObject { archetype: arch, position: p, rotation: r });
            }
        }
        out.push((name, a));
    }
    out
}

/// A `.ymap`'s streaming extents.
fn ymap_extents(xml: &str) -> Option<([f32; 3], [f32; 3])> {
    let doc = parse_doc(xml)?;
    let root = doc.root_element();
    Some((child(root, "streamingExtentsMin").and_then(vec3)?, child(root, "streamingExtentsMax").and_then(vec3)?))
}

/// Reads every map placement and archetype file of the game.
pub fn build(game_dir: &Path, keys: Option<Arc<GtaVKeys>>) -> Result<World> {
    let mut rpfs = Vec::new();
    collect_rpfs(game_dir, &mut rpfs);
    let parts: Vec<World> = rpfs
        .par_iter()
        .filter_map(|p| {
            let rel = p.strip_prefix(game_dir).unwrap_or(p).to_string_lossy().replace('\\', "/");
            let rpf = Rpf7::open(p, keys.clone()).ok()?;
            let mut part = World::default();
            vfs::walk(
                &rpf,
                Rpf7::ROOT,
                &rel,
                true,
                &mut |a, id, path| {
                    let name = a.entry(id).name.to_ascii_lowercase();
                    let is_map = name.ends_with(".ymap");
                    let is_parents = name.ends_with("gtxd.ymt") || name == "gtxd.meta";
                    if !is_map && !is_parents && !name.ends_with(".ytyp") {
                        return;
                    }
                    let Ok(xml) = a.read(id).map_err(anyhow::Error::from).and_then(|d| shared::as_xml(&d)) else {
                        return;
                    };
                    if is_parents {
                        part.parents.extend(shared::parents(&xml));
                    } else if is_map {
                        part.add_map(path, &xml);
                    } else {
                        part.archetypes.extend(read_ytyp(&xml));
                    }
                },
                &mut |_| {},
            );
            Some(part)
        })
        .collect();
    Ok(merged(parts))
}

/// Reads every map placement and archetype file the search index lists: for
/// a game whose archives are not walked here (RDR2).
fn build_listed(game_dir: &Path) -> Result<World> {
    let index = crate::index_path(game_dir).filter(|p| p.exists()).context("the search index is not built yet")?;
    let list = rage_index::Index::open(&index)?.files_with_extensions(&[".ymap", ".ytyp"])?;
    let (done, total) = (std::sync::atomic::AtomicU64::new(0), list.len() as u64);
    let parts = list
        .par_iter()
        .fold(World::default, |mut part, (name, vpath)| {
            let at = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            crate::progress::set("Reading map files", at, total);
            read_listed(game_dir, name, vpath, &mut part);
            part
        })
        .collect();
    Ok(merged(parts))
}

/// Adds what one listed map or archetype file holds.
fn read_listed(game_dir: &Path, name: &str, vpath: &str, part: &mut World) {
    let Ok(xml) = crate::progress::quietly(|| crate::metadata::load(game_dir, None, vpath)) else { return };
    if !name.ends_with(".ymap") {
        part.archetypes.extend(read_ytyp(&xml.text));
    } else {
        part.add_map(vpath, &xml.text);
    }
}

impl World {
    /// Adds the map file at `vpath` (as XML): where it reaches, and whether it places an interior.
    fn add_map(&mut self, vpath: &str, xml: &str) {
        let Some((lo, hi)) = ymap_extents(xml) else { return };
        self.maps.push((vpath.to_owned(), lo, hi));
        if xml.contains("CMloInstanceDef") {
            self.with_interiors.push(vpath.to_owned());
        }
    }
}

/// The parts read side by side as one world.
fn merged(parts: Vec<World>) -> World {
    let mut world = World::default();
    for p in parts {
        world.maps.extend(p.maps);
        world.archetypes.extend(p.archetypes);
        world.parents.extend(p.parents);
        world.with_interiors.extend(p.with_interiors);
    }
    // The same map file in several places (base game, updates, DLC): the update or DLC wins.
    let mut by_name: HashMap<String, usize> = HashMap::new();
    let mut maps = Vec::new();
    for m in world.maps {
        let name = m.0.rsplit('/').next().unwrap_or(&m.0).to_owned();
        match by_name.get(&name) {
            Some(_) if !m.0.starts_with("update") => {}
            Some(&i) => maps[i] = m,
            None => {
                by_name.insert(name, maps.len());
                maps.push(m);
            }
        }
    }
    world.maps = maps;
    world
}

/// The first line of the cache: its format and the index state it was built from.
fn cache_header(index_changed: Option<i64>) -> String {
    format!("{CACHE_VERSION}\t{}", index_changed.unwrap_or(0))
}

fn save(world: &World, path: &Path, index_changed: Option<i64>) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, cache_text(world, index_changed))?;
    Ok(())
}

/// The cache file's text for `world`.
fn cache_text(world: &World, index_changed: Option<i64>) -> String {
    let mut s = cache_header(index_changed);
    s.push('\n');
    for (p, lo, hi) in &world.maps {
        s.push_str(&format!("Y\t{p}\t{} {} {}\t{} {} {}\n", lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]));
    }
    for (name, a) in &world.archetypes {
        let (txd, ydd) = (a.textures.as_deref().unwrap_or(""), a.drawables.as_deref().unwrap_or(""));
        s.push_str(&format!("A\t{name}\t{txd}\t{ydd}\n"));
        if a.shadow_proxy {
            s.push_str(&format!("S\t{name}\n"));
        }
        for o in &a.interior {
            let (p, r) = (o.position, o.rotation);
            s.push_str(&format!(
                "M\t{name}\t{}\t{} {} {}\t{} {} {} {}\n",
                o.archetype, p[0], p[1], p[2], r[0], r[1], r[2], r[3]
            ));
        }
    }
    for vpath in &world.with_interiors {
        s.push_str(&format!("I\t{vpath}\n"));
    }
    for (child, parent) in &world.parents {
        s.push_str(&format!("P\t{child}\t{parent}\n"));
    }
    s
}

fn floats<const N: usize>(s: &str) -> Option<[f32; N]> {
    let v: Vec<f32> = s.split(' ').filter_map(|x| x.parse().ok()).collect();
    v.try_into().ok()
}

/// The cached world; `index_changed`: only if it is that of the archives as
/// they are now (`None`: as old as it may be).
fn load_cache(path: &Path, index_changed: Option<Option<i64>>) -> Option<World> {
    read_cache(&std::fs::read_to_string(path).ok()?, index_changed)
}

/// The world in a cache file's text; as [`load_cache`].
fn read_cache(text: &str, index_changed: Option<Option<i64>>) -> Option<World> {
    let mut lines = text.lines();
    let header = lines.next()?;
    if index_changed.is_some_and(|changed| header != cache_header(changed)) {
        return None;
    }
    let mut w = World::default();
    for line in lines {
        read_cache_line(&mut w, line)?;
    }
    Some(w)
}

/// Adds one line of the cache to `w`; `None` if it is damaged.
fn read_cache_line(w: &mut World, line: &str) -> Option<()> {
    let f: Vec<&str> = line.split('\t').collect();
    match f.as_slice() {
        ["Y", p, lo, hi] => w.maps.push(((*p).to_owned(), floats(lo)?, floats(hi)?)),
        ["A", name, txd, ydd] => {
            let a = w.archetypes.entry((*name).to_owned()).or_default();
            a.textures = (!txd.is_empty()).then(|| (*txd).to_owned());
            a.drawables = (!ydd.is_empty()).then(|| (*ydd).to_owned());
        }
        ["S", name] => w.archetypes.entry((*name).to_owned()).or_default().shadow_proxy = true,
        ["I", vpath] => w.with_interiors.push((*vpath).to_owned()),
        ["P", child, parent] => {
            w.parents.insert((*child).to_owned(), (*parent).to_owned());
        }
        ["M", name, arch, p, r] => {
            let o = InteriorObject { archetype: (*arch).to_owned(), position: floats(p)?, rotation: floats(r)? };
            w.archetypes.entry((*name).to_owned()).or_default().interior.push(o);
        }
        _ => {}
    }
    Some(())
}

/// The world, from the cache or read from the game (and cached). The cache is
/// rebuilt when the indexed archives changed.
pub fn load(game_dir: &Path, keys: Option<Arc<GtaVKeys>>) -> Result<World> {
    // The index as it was before reading: one that is built meanwhile does
    // not give the world read with fewer names its stamp.
    let before = index_state(game_dir);
    if let Some(w) = from_cache(game_dir) {
        return Ok(w);
    }
    let path = cache_path(game_dir).context("no cache directory")?;
    let world = if crate::detect::game_of(game_dir, &["rdr2"]) == Some(Game::Rdr2) {
        build_listed(game_dir)?
    } else {
        build(game_dir, keys)?
    };
    if let Some(changed) = before.stamp_until(index_state(game_dir)) {
        let _ = save(&world, &path, changed);
    }
    Ok(world)
}

/// The world as read before, if its cache is still that of the game's archives.
fn from_cache(game_dir: &Path) -> Option<World> {
    register_names(game_dir);
    load_cache(&cache_path(game_dir)?, Some(index_state(game_dir).cache_stamp()?))
}

/// The world as read last, however old: for what changes seldom, like which
/// texture dictionary an archetype has.
fn last_read(game_dir: &Path) -> Option<World> {
    register_names(game_dir);
    load_cache(&cache_path(game_dir)?, None)
}

/// How far the search index is, as far as the world's cache is concerned.
#[derive(Debug, Clone, Copy, PartialEq)]
enum IndexState {
    /// There is none.
    Missing,
    /// Its first update has not run to its end: it knows only some names.
    Building,
    /// Built; when the game's archives last changed as it saw them.
    Built(Option<i64>),
}

impl IndexState {
    /// What a cache made now is stamped with; `None`: none is made or used,
    /// for the names the world was read with grow until the index is built.
    /// Without an index the stamp is that of none, which a built one replaces.
    fn cache_stamp(self) -> Option<Option<i64>> {
        match self {
            IndexState::Missing => Some(None),
            IndexState::Building => None,
            IndexState::Built(changed) => Some(changed),
        }
    }

    /// The stamp of a world read from when the index was in this state until
    /// it was in state `after`: none if it changed meanwhile.
    fn stamp_until(self, after: IndexState) -> Option<Option<i64>> {
        if self == after { self.cache_stamp() } else { None }
    }
}

fn index_state(game_dir: &Path) -> IndexState {
    let index = crate::index_path(game_dir).filter(|p| p.exists());
    match index.map(|p| rage_index::Index::open(&p)) {
        Some(Ok(index)) => index_state_of(&index),
        _ => IndexState::Missing,
    }
}

fn index_state_of(index: &rage_index::Index) -> IndexState {
    // When the archives last changed, not each time the index merely checked
    // them: building reads every map file.
    match index.is_complete() {
        Ok(true) => IndexState::Built(index.changed_at().ok().flatten()),
        _ => IndexState::Building,
    }
}

/// The index and its state when its names were last made known.
static NAMES_FROM: std::sync::Mutex<Option<(PathBuf, IndexState)>> = std::sync::Mutex::new(None);

fn register_names(game_dir: &Path) {
    // Archetype names are hashes in the files; the index knows the names.
    if let Some(Ok(index)) = crate::index_path(game_dir).filter(|p| p.exists()).map(|p| rage_index::Index::open(&p)) {
        register_names_from(&index);
    }
}

/// Makes the names `index` knows known, unless they are already: from this
/// index as it is now. Names made known otherwise do not count, and an index
/// still being built gains names, so they are read from it each time.
fn register_names_from(index: &rage_index::Index) {
    let now = (index.path().to_owned(), index_state_of(index));
    let mut from = NAMES_FROM.lock().unwrap_or_else(|e| e.into_inner());
    if now.1 != IndexState::Building && from.as_ref() == Some(&now) {
        return;
    }
    if let Ok(names) = index.known_names() {
        rage_formats::names::register(names);
        *from = Some(now);
    }
}

/// Entities placed within `radius` of `center` (high-detail ones; interiors
/// expanded into the objects inside them), in world coordinates.
pub fn objects_near(
    world: &World,
    game_dir: &Path,
    keys: Option<Arc<GtaVKeys>>,
    center: [f32; 3],
    radius: f32,
) -> Vec<Placed> {
    let within = |p: [f32; 3], r: f32| (0..3).map(|k| (p[k] - center[k]).powi(2)).sum::<f32>() <= r * r;
    let nearby: Vec<&String> = world
        .maps
        .iter()
        .filter(|(_, lo, hi)| (0..3).all(|k| center[k] + radius >= lo[k] && center[k] - radius <= hi[k]))
        .map(|(vpath, ..)| vpath)
        .collect();
    // Each map file is read and converted on its own; in parallel, in the
    // order of the world's list.
    nearby
        .par_iter()
        .map(|vpath| {
            let Some(xml) = read_map(game_dir, keys.clone(), vpath) else { return Vec::new() };
            map_entities(world, &xml)
                .into_iter()
                .filter(|e| {
                    let t = e.placed.transform;
                    e.high_detail && within([t[12], t[13], t[14]], field::reach(e, radius))
                })
                .map(|e| e.placed)
                .collect()
        })
        .collect::<Vec<Vec<Placed>>>()
        .into_iter()
        .flatten()
        .collect()
}

/// An entity of a map file.
#[derive(Debug, Clone)]
pub struct MapEntity {
    pub placed: Placed,
    /// A high-detail entity (`LODTYPES_DEPTH_HD` / `ORPHANHD`), not a
    /// lower-detail stand-in for distant views.
    pub high_detail: bool,
    /// Placed inside an interior (relative to the interior instance).
    pub in_interior: bool,
    /// How far from the camera the game draws it (metres), and how far
    /// the objects it stands in for are drawn instead: a low-detail
    /// stand-in is seen between the two.
    pub lod_dist: f32,
    pub child_lod_dist: f32,
    /// A stand-in for detailed objects (`LODTYPES_DEPTH_LOD`), not for other stand-ins.
    pub stands_in_for_detail: bool,
    /// Has a coarser stand-in that takes over beyond its distance.
    pub has_parent: bool,
    /// Its place among the entities of its file (what others name as their parent).
    pub index: usize,
}

/// How a map file's entities stand in for each other: by their place in it.
#[derive(Debug, Clone, Default)]
pub struct LodLinks {
    /// The map file the coarser stand-ins may lie in (its name, without `.ymap`).
    pub parent: Option<String>,
    pub entities: Vec<LodLink>,
}

/// An entity as a link in the chain of stand-ins.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LodLink {
    /// 0 detailed, 1 a stand-in for detailed objects, 2 to 5 coarser ones (`SLOD1` to `SLOD4`).
    pub level: u8,
    pub position: [f32; 3],
    /// How far away it hands over to the finer ones that it stands in for.
    pub child_lod_dist: f32,
    /// The coarser one standing in for it: its place in this file or in the parent file.
    pub parent: Option<usize>,
}

impl LodLinks {
    /// The coarser stand-in of `link`: in this file when the place there holds one of the
    /// next level (a file may hold several levels), else in the `parent` file.
    pub fn parent_of<'a>(&'a self, link: &LodLink, parent: Option<&'a LodLinks>) -> Option<&'a LodLink> {
        let (in_parent, at) = self.parent_place(link, parent)?;
        if in_parent { parent?.entities.get(at) } else { self.entities.get(at) }
    }

    /// Where the coarser stand-in of `link` is ([`Self::parent_of`]): whether
    /// in the `parent` file, and its place among the entities there.
    pub fn parent_place(&self, link: &LodLink, parent: Option<&LodLinks>) -> Option<(bool, usize)> {
        let at = link.parent?;
        let next = |l: &LodLink| l.level == link.level + 1;
        if self.entities.get(at).is_some_and(next) {
            return Some((false, at));
        }
        parent?.entities.get(at).is_some_and(next).then_some((true, at))
    }
}

/// The level of a `lodLevel` (lower case).
fn lod_level(lod: &str) -> u8 {
    match lod.rsplit('_').next().unwrap_or_default() {
        "lod" => 1,
        "slod1" => 2,
        "slod2" => 3,
        "slod3" => 4,
        "slod4" => 5,
        _ => 0,
    }
}

/// Reads a map file (`.ymap`) as XML.
pub fn read_map(game_dir: &Path, keys: Option<Arc<GtaVKeys>>, vpath: &str) -> Option<String> {
    crate::metadata::load(game_dir, keys, vpath).ok().map(|x| x.text)
}

/// Every entity of a map file (as XML) in world coordinates; interiors are
/// expanded into the objects inside them.
pub fn map_entities(world: &World, xml: &str) -> Vec<MapEntity> {
    map_file(world, xml).0
}

/// The entities of a map file, and how they stand in for each other.
pub fn map_file(world: &World, xml: &str) -> (Vec<MapEntity>, LodLinks) {
    let mut out = Vec::new();
    let mut links = LodLinks::default();
    let Some(doc) = parse_doc(xml) else { return (out, links) };
    links.parent = text(doc.root_element(), "parent");
    let entities = child(doc.root_element(), "entities");
    for (index, e) in entities.iter().flat_map(|e| e.children()).filter(|c| c.has_tag_name("Item")).enumerate() {
        let (link, lod) = lod_of(e, index);
        links.entities.push(link);
        push_entity(world, e, &lod, &mut out);
    }
    let lists = child(doc.root_element(), "instancedData").and_then(|d| child(d, "PropInstanceList"));
    for list in lists.iter().flat_map(|l| l.children()).filter(|c| c.has_tag_name("Item")) {
        push_instances(list, &mut out);
    }
    (out, links)
}

/// The objects of a list of instances (`rage__fwPropInstanceListDef`; RDR2's
/// trees and rocks): one model at many places. Each is a detailed object
/// that nothing stands in for.
fn push_instances(list: roxmltree::Node, out: &mut Vec<MapEntity>) {
    let (Some(archetype), Some(instances)) = (text(list, "archetypeName"), child(list, "InstanceList")) else {
        return;
    };
    let lod_dist = child(list, "lodDist").and_then(|n| n.attribute("value")?.parse::<f32>().ok());
    let lod_dist = lod_dist.filter(|d| *d > 0.0).unwrap_or(f32::MAX);
    for instance in instances.children().filter(|c| c.has_tag_name("Item")) {
        let Some(transform) = child(instance, "InstMat").and_then(|m| rows_matrix(m.text()?)) else { continue };
        out.push(MapEntity {
            placed: Placed { archetype: archetype.clone(), transform },
            high_detail: true,
            in_interior: false,
            lod_dist,
            child_lod_dist: 0.0,
            stands_in_for_detail: false,
            has_parent: false,
            // Not among the entities that others name as their parent.
            index: usize::MAX,
        });
    }
}

/// The place of an instance from its three rows of four numbers: each row
/// is one of the model's axes (with its scale), then one coordinate.
fn rows_matrix(rows: &str) -> Option<Mat4> {
    let mut r = [0.0f32; 12];
    let mut numbers = rows.split([',', '\n']).map(str::trim).filter(|n| !n.is_empty());
    for slot in &mut r {
        *slot = numbers.next()?.parse().ok()?;
    }
    Some([r[0], r[1], r[2], 0.0, r[4], r[5], r[6], 0.0, r[8], r[9], r[10], 0.0, r[3], r[7], r[11], 1.0])
}

/// What an entity's objects share of its place among the stand-ins.
struct EntityLod {
    high_detail: bool,
    stands_in_for_detail: bool,
    lod_dist: f32,
    child_lod_dist: f32,
    has_parent: bool,
    index: usize,
}

impl EntityLod {
    fn entity(&self, placed: Placed, in_interior: bool) -> MapEntity {
        MapEntity {
            placed,
            high_detail: self.high_detail,
            in_interior,
            lod_dist: self.lod_dist,
            child_lod_dist: self.child_lod_dist,
            stands_in_for_detail: self.stands_in_for_detail,
            has_parent: self.has_parent,
            index: self.index,
        }
    }
}

/// An entity (the `Item` at `index` of a map file) as a link in the chain of stand-ins.
fn lod_of(e: roxmltree::Node, index: usize) -> (LodLink, EntityLod) {
    let lod = text(e, "lodLevel").unwrap_or_default();
    let number = |name| child(e, name).and_then(|n| n.attribute("value")?.parse::<f32>().ok());
    let child_lod_dist = number("childLodDist").unwrap_or(0.0);
    let parent = number("parentIndex").filter(|p| *p >= 0.0).map(|p| p as usize);
    let link = LodLink {
        level: lod_level(&lod),
        position: child(e, "position").and_then(vec3).unwrap_or_default(),
        child_lod_dist,
        parent,
    };
    let entity = EntityLod {
        high_detail: lod.ends_with("_hd") || lod.ends_with("orphanhd"),
        stands_in_for_detail: lod.ends_with("_lod"),
        // Without a distance of its own the game takes its model's; drawn at every distance here.
        lod_dist: number("lodDist").filter(|d| *d > 0.0).unwrap_or(f32::MAX),
        child_lod_dist,
        has_parent: parent.is_some(),
        index,
    };
    (link, entity)
}

/// The objects of an entity: itself, or for an interior the objects inside it, placed relative to it.
fn push_entity(world: &World, e: roxmltree::Node, lod: &EntityLod, out: &mut Vec<MapEntity>) {
    let (Some(arch), Some(p), Some(r)) =
        (text(e, "archetypeName"), child(e, "position").and_then(vec3), child(e, "rotation").and_then(quat))
    else {
        return;
    };
    if never_in_view(e) {
        return;
    }
    let shadow_proxy = |name: &str| find_named(&world.archetypes, name).is_some_and(|(_, a)| a.shadow_proxy);
    if shadow_proxy(&arch) {
        return;
    }
    let interior = find_named(&world.archetypes, &arch).map(|(_, a)| a.interior.as_slice()).unwrap_or_default();
    let instance = e.attribute("type") == Some("CMloInstanceDef");
    if instance || !interior.is_empty() {
        // Unlike every other entity, the instance of an interior has its rotation stored as it is
        // (GTA V and RDR2), while the objects inside have theirs inverted.
        let place = math::from_trs(p, if instance { r } else { conjugate(r) }, [1.0; 3]);
        out.extend(interior.iter().filter(|o| !shadow_proxy(&o.archetype)).map(|o| {
            let local = math::from_trs(o.position, conjugate(o.rotation), [1.0; 3]);
            lod.entity(Placed { archetype: o.archetype.clone(), transform: math::mul(&place, &local) }, true)
        }));
        return;
    }
    let scale = |name| child(e, name).and_then(|n| n.attribute("value")?.parse().ok()).unwrap_or(1.0);
    let (scale_xy, scale_z) = (scale("scaleXY"), scale("scaleZ"));
    let transform = math::from_trs(p, conjugate(r), [scale_xy, scale_xy, scale_z]);
    out.push(lod.entity(Placed { archetype: arch, transform }, false));
}

/// A map file put together: its models with their placements.
pub struct MapScene {
    pub models: Vec<(String, crate::models::LoadedModel, Vec<Mat4>)>,
    /// Objects placed in the file (interiors expanded).
    pub objects: usize,
    /// Archetypes whose model was not found, with how often they are placed.
    pub missing: Vec<(String, usize)>,
}

/// The entities of a map file that a scene of it shows: its high-detail
/// objects, or, in a file that only holds low-detail stand-ins (`…_lod`),
/// those.
pub fn scene_entities(world: &World, xml: &str) -> Vec<Placed> {
    let all = map_entities(world, xml);
    let detailed = all.iter().any(|e| e.high_detail);
    all.into_iter()
        .filter(|e| {
            if detailed {
                e.high_detail && shown_in_scenes(&e.placed.archetype)
            } else {
                !e.placed.archetype.starts_with("hash_")
            }
        })
        .map(|e| e.placed)
        .collect()
}

/// Loads every object of a map file with its textures (in parallel).
pub fn load_map(
    world: &World,
    files: &Files,
    game_dir: &Path,
    keys: Option<Arc<GtaVKeys>>,
    vpath: &str,
    progress: &(dyn Fn(usize, usize) + Sync),
) -> Result<MapScene> {
    let xml = read_map(game_dir, keys.clone(), vpath).with_context(|| format!("cannot read {vpath}"))?;
    let placed = scene_entities(world, &xml);
    let mut missing: HashMap<String, usize> = HashMap::new();
    for p in &placed {
        if !files.models.contains_key(&p.archetype) {
            *missing.entry(p.archetype.clone()).or_default() += 1;
        }
    }
    let objects = placed.len();
    let models = load_placed(world, files, (game_dir, keys, 0), &placed, progress);
    let mut missing: Vec<(String, usize)> = missing.into_iter().collect();
    missing.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    Ok(MapScene { models, objects, missing })
}

/// Whether a map object is shown in scenes: proxies, low-detail stand-ins and
/// unnamed archetypes are left out.
pub fn shown_in_scenes(archetype: &str) -> bool {
    !(archetype.contains("proxy") || archetype.contains("_lod") || archetype.starts_with("hash_"))
}

/// Model and texture files by name (from the search index): updates and DLC win.
#[derive(Debug, Clone, Default)]
pub struct Files {
    /// `name` (without extension) → path of its `.ydr`, `.yft` or `.ydd`.
    pub models: HashMap<String, String>,
    /// `name` (without extension) → path of its `.ytd`.
    pub textures: HashMap<String, String>,
    /// The names of `textures` by their hash, made when first asked for.
    texture_hashes: std::sync::OnceLock<HashMap<u32, String>>,
}

impl Files {
    /// The texture dictionary `txd` as the files name it, and its path:
    /// found whether written in another case or by its hash (`hash_…`),
    /// as archetypes often name theirs.
    pub fn texture_file(&self, txd: &str) -> Option<(&str, &str)> {
        if let Some((name, path)) = find_named(&self.textures, txd) {
            return Some((name, path));
        }
        let hash = hash_of(&txd.to_ascii_lowercase())?;
        let hashes = self.texture_hashes.get_or_init(|| {
            self.textures.keys().map(|n| (rage_core::hash::joaat(&n.to_ascii_lowercase()), n.clone())).collect()
        });
        let (name, path) = self.textures.get_key_value(hashes.get(&hash)?)?;
        Some((name, path))
    }
}

/// The hash a name written as `hash_…` stands for.
fn hash_of(name: &str) -> Option<u32> {
    let hex = name.get(..5).filter(|p| p.eq_ignore_ascii_case("hash_")).and(name.get(5..))?;
    u32::from_str_radix(hex, 16).ok()
}

/// The ways the game's files write a name: as it is, in lower case, and by
/// its hash (`hash_…`, the digits in either case). A name known only by its
/// hash is written so in some files and in other cases in others.
fn spellings(name: &str) -> [String; 4] {
    let lower = name.to_ascii_lowercase();
    let hash = hash_of(&lower).unwrap_or_else(|| rage_core::hash::joaat(&lower));
    [name.to_owned(), lower, format!("hash_{hash:08x}"), format!("hash_{hash:08X}")]
}

/// The entry of `map` for `name` in any of its [`spellings`].
pub(crate) fn find_named<'a, V>(map: &'a HashMap<String, V>, name: &str) -> Option<(&'a String, &'a V)> {
    spellings(name).iter().find_map(|n| map.get_key_value(n))
}

/// The name map files call a file by: one whose name is not known (RDR2:
/// listed by its hash in a folder `hash`) goes by `hash_…` there.
fn named(stem: &str, vpath: &str) -> String {
    let unnamed = vpath.rsplit('/').nth(1) == Some("hash") && stem.len() == 8;
    if unnamed { format!("hash_{stem}") } else { stem.to_owned() }
}

pub fn files(game_dir: &Path) -> Result<Files> {
    let index = crate::index_path(game_dir).filter(|p| p.exists()).context("the search index is not built yet")?;
    let list = rage_index::Index::open(&index)?.files_with_extensions(&[".ydr", ".yft", ".ydd", ".ytd"])?;
    let mut out = Files::default();
    for (name, vpath) in list {
        let Some((stem, ext)) = name.rsplit_once('.') else { continue };
        let stem = &named(stem, &vpath);
        let map = if ext == "ytd" { &mut out.textures } else { &mut out.models };
        // `_hi` models are the high-detail copies of vehicles; the plain name is used.
        let keep = map.get(stem).is_none_or(|old: &String| !old.starts_with("update") || vpath.starts_with("update"));
        if keep {
            map.insert(stem.clone(), vpath);
        }
    }
    Ok(out)
}

/// Loads every archetype of `placed` once, with its texture dictionary, and
/// returns the models with all placements of each. Proxies and low-detail
/// stand-ins are left out.
pub fn load_models(
    world: &World,
    files: &Files,
    game_dir: &Path,
    keys: Option<Arc<GtaVKeys>>,
    placed: &[Placed],
    progress: &(dyn Fn(usize, usize) + Sync),
) -> Vec<(String, crate::models::LoadedModel, Vec<Mat4>)> {
    let shown: Vec<Placed> = placed.iter().filter(|p| shown_in_scenes(&p.archetype)).cloned().collect();
    load_placed(world, files, (game_dir, keys, 0), &shown, progress)
}

/// The models wanted from one file: their names, their members in a dictionary, and where they stand.
type Wanted<'a> = Vec<(&'a str, Option<u32>, Vec<Mat4>)>;

/// The archetypes of `placed` by the file each model is read from: its own, or the drawable dictionary it is
/// kept in (read once for all of its members).
fn wanted_by_file<'a>(world: &World, files: &'a Files, placed: &'a [Placed]) -> Vec<(&'a str, Wanted<'a>)> {
    let mut by_archetype: HashMap<&str, Vec<Mat4>> = HashMap::new();
    for p in placed {
        by_archetype.entry(p.archetype.as_str()).or_default().push(p.transform);
    }
    let mut by_file: HashMap<&str, Wanted> = HashMap::new();
    for (name, transforms) in by_archetype {
        let Some((vpath, member)) = model_file(world, files, name) else { continue };
        by_file.entry(vpath).or_default().push((name, member, transforms));
    }
    by_file.into_iter().collect()
}

/// Loads every archetype of `placed` once, with its texture dictionary and,
/// for what that lacks, the ones above it. `side`: how wide and high the
/// textures of the dictionaries are kept at most (0: as they are).
fn load_placed(
    world: &World,
    files: &Files,
    game: (&Path, Option<Arc<GtaVKeys>>, u32),
    placed: &[Placed],
    progress: &(dyn Fn(usize, usize) + Sync),
) -> Vec<(String, crate::models::LoadedModel, Vec<Mat4>)> {
    let (game_dir, keys, side) = game;
    let list = wanted_by_file(world, files, placed);
    let (total, done) = (list.len(), std::sync::atomic::AtomicUsize::new(0));
    progress(0, total);
    let read = |txd: &str| {
        let (name, tpath) = files.texture_file(txd)?;
        let dictionary = crate::models::dictionary_at(tpath, side, || shared::read(game_dir, keys.clone(), tpath))?;
        Some((name.to_owned(), dictionary))
    };
    list.into_par_iter()
        .flat_map_iter(|(vpath, wanted)| {
            let finished = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            progress(finished, total);
            let load = || crate::progress::quietly(|| crate::models::load(game_dir, keys.clone(), vpath)).ok();
            let members = wanted.iter().any(|(_, member, _)| member.is_some());
            // A dictionary is kept a while: its members are often asked for a few at a time.
            let dictionary = if members { dictionary(vpath, load) } else { None };
            let mut file = if members { None } else { load() };
            let mut out = Vec::new();
            for (name, member, transforms) in wanted {
                let model = match member {
                    Some(hash) => dictionary.as_ref().and_then(|f| f.member(hash)),
                    None => file.take().or_else(|| dictionary.as_deref().cloned()),
                };
                let Some(mut model) = model else { continue };
                let own = archetype_textures::archetype_dictionary(world, name);
                shared::add_textures(&mut model, own, &world.parents, &read);
                out.push((name.to_owned(), model, transforms));
            }
            out
        })
        .collect()
}

/// A drawable dictionary, read again only when it has not been asked for lately.
fn dictionary(
    vpath: &str,
    load: impl FnOnce() -> Option<crate::models::LoadedModel>,
) -> Option<Arc<crate::models::LoadedModel>> {
    type Kept = std::sync::Mutex<std::collections::VecDeque<(String, Arc<crate::models::LoadedModel>)>>;
    static KEPT: std::sync::OnceLock<Kept> = std::sync::OnceLock::new();
    /// How many are kept: those of a few areas.
    const MOST: usize = 24;
    let kept = KEPT.get_or_init(Default::default);
    if let Some((_, d)) = kept.lock().ok()?.iter().find(|(p, _)| p == vpath) {
        return Some(d.clone());
    }
    let d = Arc::new(load()?);
    let mut kept = kept.lock().ok()?;
    kept.push_front((vpath.to_owned(), d.clone()));
    kept.truncate(MOST);
    Some(d)
}

/// The file an archetype's model is read from, and the hash of its name
/// there when it is one drawable of a dictionary.
fn model_file<'a>(world: &World, files: &'a Files, name: &str) -> Option<(&'a str, Option<u32>)> {
    if let Some((_, vpath)) = find_named(&files.models, name) {
        return Some((vpath, None));
    }
    let dictionary = find_named(&world.archetypes, name)?.1.drawables.as_deref()?;
    let (_, vpath) = find_named(&files.models, dictionary)?;
    let lower = name.to_ascii_lowercase();
    let hash = hash_of(&lower).unwrap_or_else(|| rage_core::hash::joaat(&lower));
    Some((vpath, Some(hash)))
}

/// The box around a scene's placed models (their shown parts).
pub fn scene_bounds(
    items: &[(&crate::models::LoadedModel, &crate::models::Look, &[Mat4])],
) -> Option<([f32; 3], [f32; 3])> {
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for (model, look, placements) in items {
        let Some((a, b)) = crate::render::bounds(model, &look.parts) else { continue };
        for t in placements.iter() {
            for corner in 0..8 {
                let c = [
                    if corner & 1 == 0 { a[0] } else { b[0] },
                    if corner & 2 == 0 { a[1] } else { b[1] },
                    if corner & 4 == 0 { a[2] } else { b[2] },
                ];
                let p = math::transform_point(t, c);
                for k in 0..3 {
                    lo[k] = lo[k].min(p[k]);
                    hi[k] = hi[k].max(p[k]);
                }
            }
        }
    }
    (lo[0] <= hi[0]).then_some((lo, hi))
}

/// Map files store entity rotations inverted (but not those of interior instances, see [`push_entity`]).
fn conjugate(q: [f32; 4]) -> [f32; 4] {
    [-q[0], -q[1], -q[2], q[3]]
}

#[cfg(test)]
mod more_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_scenes_show_high_detail_objects() {
        let mut world = World::default();
        let int = Archetype {
            textures: None,
            drawables: None,
            shadow_proxy: false,
            interior: vec![InteriorObject {
                archetype: "wall_01".into(),
                position: [1.0, 0.0, 0.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            }],
        };
        world.archetypes.insert("int_room".into(), int);
        let item = |kind: &str, name: &str, lod: &str, x: f32| {
            format!(
                r#"<Item type="{kind}"><archetypeName>{name}</archetypeName><lodLevel>{lod}</lodLevel><position x="{x}" y="0" z="0" /><rotation x="0" y="0" z="0" w="1" /></Item>"#
            )
        };
        let xml = format!(
            "<CMapData><entities>{}{}{}{}</entities></CMapData>",
            item("CEntityDef", "dt1_build", "LODTYPES_DEPTH_HD", 10.0),
            item("CEntityDef", "dt1_build_lod", "LODTYPES_DEPTH_LOD", 10.0),
            item("CEntityDef", "dt1_proxy", "LODTYPES_DEPTH_ORPHANHD", 0.0),
            item("CMloInstanceDef", "int_room", "LODTYPES_DEPTH_HD", 100.0),
        );
        let all = map_entities(&world, &xml);
        assert_eq!(all.len(), 4);
        assert!(
            all.iter().any(|e| e.in_interior && e.placed.archetype == "wall_01" && e.placed.transform[12] == 101.0)
        );
        let shown: Vec<String> = scene_entities(&world, &xml).into_iter().map(|p| p.archetype).collect();
        assert_eq!(shown, vec!["dt1_build", "wall_01"], "high detail only, no proxies");
        // A file of stand-ins only shows them.
        let lod_only = format!(
            "<CMapData><entities>{}</entities></CMapData>",
            item("CEntityDef", "dt1_build_lod", "LODTYPES_DEPTH_LOD", 0.0)
        );
        assert_eq!(scene_entities(&world, &lod_only).len(), 1);
    }

    #[test]
    fn reads_archetypes_and_interiors() {
        let xml = r#"<CMapTypes><archetypes>
  <Item type="CBaseArchetypeDef"><name>Prop_A</name><textureDictionary>tx_a</textureDictionary></Item>
  <Item type="CMloArchetypeDef"><name>int_room</name><textureDictionary />
   <entities><Item type="CEntityDef"><archetypeName>wall_01</archetypeName>
    <position x="1" y="2" z="3" /><rotation x="0" y="0" z="0" w="1" /></Item></entities></Item>
</archetypes></CMapTypes>"#;
        let a = read_ytyp(xml);
        assert_eq!(a[0].0, "prop_a");
        assert_eq!(a[0].1.textures.as_deref(), Some("tx_a"));
        assert_eq!(a[1].1.interior.len(), 1);
        assert_eq!(a[1].1.interior[0].archetype, "wall_01");
        let ext = ymap_extents(
            r#"<CMapData><streamingExtentsMin x="-1" y="-2" z="-3" /><streamingExtentsMax x="1" y="2" z="3" /></CMapData>"#,
        );
        assert_eq!(ext, Some(([-1.0, -2.0, -3.0], [1.0, 2.0, 3.0])));
    }
}
