//! GTA VI models.
//!
//! A model is stored as its system part and then its graphics part. The
//! archive's table says how long they are. In the recovery view both are cut into zlib streams of 64 KiB. Without the table of contents nothing
//! says where one part ends: the recovery view lists a resource as its first
//! entry (which starts the system part) and what follows it. So the parts
//! are found by trying: every cut between two streams is a possible end of
//! the system part, and the reader says whether the graphics part reaches
//! far enough.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use rage_formats::drawable::param::DIFFUSE_TEX;
use rage_formats::drawable::{Bone, Drawable, Shader, Skeleton};
use rage_formats::drawable6::{self, ModelError};
use rage_formats::math;
use rage_formats::texture::Texture;
use rage_rpf::Rpf9;
use rage_rpf::rpf9::Entry;

use super::skins::Skin;

/// Streams unpack to this many bytes, the last one of a part to fewer.
const STREAM: usize = 0x10000;
/// A system part is at most this long.
const MAX_SYSTEM: usize = 32 << 20;
/// A resource is at most this long, and spread over at most this many entries.
const MAX_RESOURCE: usize = 256 << 20;
const MAX_ENTRIES: usize = 4096;

/// Reads the model that starts at entry `index`: its drawables with their names.
pub fn load(rpf: &Rpf9, index: usize) -> Result<Vec<(String, Drawable)>> {
    let entries = rpf.entries()?;
    let first = entries.get(index).context("no such entry")?;
    let data = rpf.read(first)?;
    if drawable6::root(&data).is_none() {
        bail!("this resource is not a model");
    }
    if let Some((system, _)) = rpf.resource_parts(first) {
        let (system, graphics) = data.split_at_checked(system as usize).context("the resource is cut off")?;
        return Ok(named(drawable6::parse(system, graphics)?));
    }
    find_parts(rpf, &entries, index, data)
}

/// Finds the end of the system part by trying every cut between streams,
/// reading the following entries while the graphics part goes on in them.
fn find_parts(rpf: &Rpf9, entries: &[Entry], index: usize, mut data: Vec<u8>) -> Result<Vec<(String, Drawable)>> {
    // Where streams end: the possible ends of the system part.
    let mut cuts: Vec<usize> = stream_ends(0, data.len()).collect();
    let mut last = index;
    loop {
        let (needs_more, failure) = match try_cuts(&data, &cuts) {
            Ok(drawables) => return Ok(named(drawables)),
            Err(tried) => tried,
        };
        // The graphics part goes on in the next entry.
        if !needs_more || !Rpf9::follows(entries, last) || last - index >= MAX_ENTRIES || data.len() >= MAX_RESOURCE {
            return Err(not_found(needs_more, failure));
        }
        last += 1;
        let more = rpf.read(&entries[last])?;
        let start = data.len();
        data.extend_from_slice(&more);
        cuts.extend(stream_ends(start, more.len()));
    }
}

/// The ends of the streams of `len` bytes that start at `start`.
fn stream_ends(start: usize, len: usize) -> impl Iterator<Item = usize> {
    (1..=len.div_ceil(STREAM)).map(move |i| start + (i * STREAM).min(len))
}

/// The model of the first cut that reads; else whether a cut lacked graphics
/// data, and the first other error.
fn try_cuts(data: &[u8], cuts: &[usize]) -> Result<Vec<Drawable>, (bool, Option<ModelError>)> {
    let mut needs_more = false;
    let mut failure = None;
    for cut in cuts.iter().copied().take_while(|c| *c <= MAX_SYSTEM) {
        match drawable6::parse(&data[..cut], &data[cut..]) {
            Ok(drawables) => return Ok(drawables),
            Err(ModelError::Graphics(_)) => needs_more = true,
            Err(e) => failure = failure.or(Some(e)),
        }
    }
    Err((needs_more, failure))
}

/// The error when no cut gave a model.
fn not_found(needs_more: bool, failure: Option<ModelError>) -> anyhow::Error {
    match failure {
        Some(e) if !needs_more => anyhow::anyhow!(e),
        _ => anyhow::anyhow!("the model's vertex and index data was not found after it"),
    }
}

fn named(drawables: Vec<Drawable>) -> Vec<(String, Drawable)> {
    drawables
        .into_iter()
        .enumerate()
        .map(|(i, d)| (if d.name.is_empty() { format!("drawable {i}") } else { d.name.clone() }, d))
        .collect()
}

/// The archive with the skeletons people and animals are put together on.
const BASE_SKELETONS: &str = "packs.rpf/packs/base/models/metaped_fragments.rpf";
/// Its canonical female body skeleton identifies this archive when its nested name is unavailable.
const BASE_SKELETON_MARKER: &str = "ambient_femalebody.#ft";

/// A vertex with less weight than this on known bones moves with the nearest.
const MIN_WEIGHT: f32 = 0.3;

type Skeletons = Arc<Vec<(String, Skeleton)>>;
type Cache = Mutex<Option<(PathBuf, Skeletons)>>;

/// The base skeletons of the game with their file names (read once).
fn base_skeletons(game: &Path) -> Skeletons {
    static CACHE: Cache = Mutex::new(None);
    remembered(&CACHE, game, || rage_rpf::in_own_threads(|| read_base_skeletons(game)))
}

/// The skeletons of `game` from `cache`, else from `read`. A failed read is
/// not kept, so the next call tries again. The lock is held while reading:
/// everyone who waits for it needs the same skeletons, and reading them
/// twice at once would open every archive inside `packs.rpf` twice.
fn remembered(cache: &Cache, game: &Path, read: impl FnOnce() -> Result<Vec<(String, Skeleton)>>) -> Skeletons {
    let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((of, found)) = &*cache
        && of == game
    {
        return Arc::clone(found);
    }
    let Ok(found) = read() else { return Skeletons::default() };
    let found = Arc::new(found);
    *cache = Some((game.to_path_buf(), Arc::clone(&found)));
    found
}

/// The base skeletons; none (and no error) when `packs.rpf` was searched and
/// has no archive of them, which reading again would not change.
fn read_base_skeletons(game: &Path) -> Result<Vec<(String, Skeleton)>> {
    use rayon::prelude::*;
    let rpf = match rage_mods::resolve(game, BASE_SKELETONS, None) {
        Ok((rage_rpf::vfs::Node::Rpf9Dir(rpf, _), _)) => rpf,
        Err(rage_rpf::RpfError::NotFound(_)) => match recovered_base_archive(game)? {
            Some(rpf) => rpf,
            None => return Ok(Vec::new()),
        },
        Ok(_) => bail!("{BASE_SKELETONS} is not an archive"),
        Err(e) => return Err(e.into()),
    };
    let entries = rpf.entries()?;
    let mut found: Vec<(String, Skeleton)> = (0..entries.len())
        .into_par_iter()
        .filter_map(|i| {
            let name = rpf.entry_name(&entries[i]).to_ascii_lowercase();
            let (system, graphics) = crate::rpf9::resource(&rpf, i).ok()?;
            let skeleton = drawable6::parse(&system, &graphics).ok()?.into_iter().next()?.skeleton?;
            Some((name.rsplit('/').next().unwrap_or(&name).to_owned(), skeleton))
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(found)
}

/// Finds the base archive by content when its TOC is readable but its nested
/// path is unknown; `packs.rpf` comes from the mods folder if it has one, as
/// on the normal path. If several archives match, the first in the table
/// wins: their names, which would tell the base copy from an update's, are
/// what is unknown here. `None` if no archive in `packs.rpf` has the skeleton.
fn recovered_base_archive(game: &Path) -> Result<Option<Arc<Rpf9>>> {
    use rayon::prelude::*;

    let (rage_rpf::vfs::Node::Rpf9Dir(packs, _), _) = rage_mods::resolve(game, "packs.rpf", None)? else {
        bail!("no packs archive");
    };
    // Without its own table no archive inside it can be opened.
    if !packs.is_native() {
        bail!("the table of packs.rpf cannot be read");
    }
    let found = packs.entries()?.par_iter().filter(|entry| packs.is_archive(entry)).find_map_first(|entry| {
        let child = packs.open_child(entry).ok()?;
        let entries = child.entries().ok()?;
        let has_body = entries.iter().any(|entry| {
            let path = child.entry_name(entry);
            path.rsplit('/').next().is_some_and(|name| name.eq_ignore_ascii_case(BASE_SKELETON_MARKER))
        });
        has_body.then(|| Arc::new(child))
    });
    Ok(found)
}

/// Most models offered for a clip dictionary.
const MAX_ANIMATION_MODELS: usize = 24;
/// Models shown of one animal.
const MAX_ANIMAL_PARTS: usize = 3;

/// The models a GTA VI clip dictionary (`file`) can be played on. The game
/// puts people and animals together from parts that share a base skeleton,
/// and that skeleton's own file has no body: these are parts with one, of
/// the skeletons that have bones the animations move, the skeleton with the
/// most of them first. An animal's are its body and head, a person's the
/// clothes for the whole body. Their paths; the skeletons' own files if no
/// part is found, none if no skeleton has such a bone.
pub fn animation_models(game: &Path, file: &str, dict: &rage_formats::clip::ClipDictionary) -> Vec<String> {
    let skeletons = animation_skeletons(game, file, dict);
    let index = crate::index_path(game).filter(|p| p.exists()).and_then(|p| rage_index::Index::open(&p).ok());
    let mut out: Vec<String> = Vec::new();
    for name in &skeletons {
        if out.len() >= MAX_ANIMATION_MODELS {
            break;
        }
        let (query, keep) = part_query(name);
        let Some(hits) = index.as_ref().and_then(|i| i.search(&query, 400, None).ok()) else { continue };
        let hits = hits.hits.iter().map(|h| (h.name.as_str(), h.vpath.as_str()));
        let parts = pick_parts(hits, name, keep);
        // The whole person or animal, which opening its skeleton puts together.
        let whole = (!parts.is_empty() && has_body(name)).then(|| format!("{BASE_SKELETONS}/{name}"));
        for path in whole.into_iter().chain(parts) {
            if !out.contains(&path) {
                out.push(path);
            }
        }
    }
    out.truncate(MAX_ANIMATION_MODELS);
    if !out.is_empty() {
        return out;
    }
    skeletons
        .iter()
        .take(MAX_ANIMATION_MODELS)
        .filter_map(|name| {
            let direct = format!("{BASE_SKELETONS}/{name}");
            let found = rage_mods::resolve(game, &direct, None).is_ok();
            if found { Some(direct) } else { crate::cutscene::find_file(game, name) }
        })
        .collect()
}

/// The base skeletons that have bones the animations move, the one with the
/// most of them first: their file names.
fn animation_skeletons(game: &Path, file: &str, dict: &rage_formats::clip::ClipDictionary) -> Vec<String> {
    let moved: HashSet<u32> =
        dict.animations.iter().flat_map(|a| &a.tracks).map(|t| t.bone_hash).filter(|h| *h != 0).collect();
    // Of skeletons with as many bones: a whole body before its parts, and a
    // woman's first only if the file says so (`…@female_generic@…`).
    let female = file.to_ascii_lowercase().contains("female");
    let whole = if female { "ambient_femalebody.#ft" } else { "ambient_malebody.#ft" };
    let mut rated: Vec<((usize, bool, bool), &str)> = Vec::new();
    let bases = base_skeletons(game);
    for (name, skeleton) in bases.iter() {
        let has = skeleton.bones.iter().filter(|b| moved.contains(&rage_core::hash::joaat(&b.name))).count();
        if has > 0 {
            rated.push(((has, name == whole, name.ends_with("body.#ft")), name));
        }
    }
    rated.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
    rated.into_iter().map(|(_, name)| name.to_owned()).collect()
}

/// What to look for in the search index to find the parts of a base
/// skeleton, and how many of them to show. A person's skeleton
/// (`ambient_malebody.#ft`) has the clothes for the whole body, an animal's
/// (`crm_coyote_m_00.#ft`) the files named after it.
fn part_query(skeleton: &str) -> (String, usize) {
    let stem = skeleton.strip_suffix(".#ft").unwrap_or(skeleton);
    if stem.starts_with("ambient_") {
        ("fullbody".to_owned(), MAX_ANIMATION_MODELS)
    } else {
        (format!("{stem}_"), MAX_ANIMAL_PARTS)
    }
}

/// Of the files found (name and path), the parts of the skeleton to show,
/// at most `keep`: no finer copies (`+hi`), no fur. An animal's body comes
/// first, then its head; a person's are the clothes of their sex
/// (`…_mr1_…` a man's, `…_fr1_…` a woman's), whole ones (`…_full`).
fn pick_parts<'a>(hits: impl Iterator<Item = (&'a str, &'a str)>, skeleton: &str, keep: usize) -> Vec<String> {
    let stem = skeleton.strip_suffix(".#ft").unwrap_or(skeleton).to_ascii_lowercase();
    let person = stem.starts_with("ambient_");
    let sex = if stem.contains("female") { "_fr1_" } else { "_mr1_" };
    let mut parts: Vec<(usize, String, &str)> = hits
        .filter_map(|(name, path)| {
            let lower = name.to_ascii_lowercase();
            let fits = if person { is_whole_garment(&lower, sex) } else { is_animal_part(&lower, &stem) };
            let rank = [lower.contains("_body_"), lower.contains("_head_")].iter().position(|is| *is).unwrap_or(2);
            fits.then_some((rank, lower, path))
        })
        .collect();
    parts.sort();
    parts.dedup_by(|a, b| a.1 == b.1);
    parts.into_iter().take(keep).map(|(_, _, path)| path.to_owned()).collect()
}

/// `fullbodyoveralls_mr1_001_regular_ws00_full.#dd`: clothes for the whole
/// body of that sex, not cut for what is worn over them.
fn is_whole_garment(lower: &str, sex: &str) -> bool {
    lower.starts_with("fullbody") && lower.contains(sex) && lower.ends_with("_full.#dd")
}

/// `crm_coyote_m_00_body_00.#dd`: a part of the animal with that skeleton,
/// not its finer copy (`+hi`) or its fur.
fn is_animal_part(lower: &str, stem: &str) -> bool {
    let named = lower.strip_prefix(stem).is_some_and(|rest| rest.starts_with('_'));
    named && lower.ends_with(".#dd") && !lower.contains("_fur_") && !lower.contains("+hi")
}

/// Whether opening this base skeleton shows a body put together from parts
/// ([`assemble`]): a man's, a woman's or an animal's. Not the skeletons of
/// parts of people (`ambient_malebody_upper.#ft`), children and builds.
fn has_body(skeleton: &str) -> bool {
    let lower = skeleton.to_ascii_lowercase();
    matches!(lower.as_str(), "ambient_malebody.#ft" | "ambient_femalebody.#ft") || !lower.starts_with("ambient_")
}

/// What an animal wears or is in another state, not its body.
const NOT_THE_BODY: [&str; 6] = ["_fur_", "harness", "collar", "hat", "corpse", "+hi"];

/// The names of the files a person's body is put together from: head, eyes
/// and teeth, arms and legs, and clothes over them. `sex` is `mr1` or `fr1`.
fn person_parts(sex: &str) -> [String; 6] {
    [
        format!("head_{sex}_cau_000_m_full.#dd"),
        format!("head_{sex}_cau_000_m_eyes_full.#dd"),
        format!("teeth_{sex}_000_straight.#dd"),
        format!("hand_{sex}_000_nude_cull.#dd"),
        format!("feet_{sex}_000_nude_cull.#dd"),
        format!("fullbodysport_{sex}_000_slim_ws00_full.#dd"),
    ]
}

/// Whether a file is a part of the animal's body as it is by default:
/// `crm_coyote_m_00_body_00.#dd`, `…_head_00.#dd`, `…_upper_tail_00.#dd`.
fn is_default_animal_part(lower: &str, stem: &str) -> bool {
    let rest = lower.strip_prefix(stem).and_then(|rest| rest.strip_suffix("_00.#dd"));
    rest.is_some_and(|rest| rest.starts_with('_')) && !NOT_THE_BODY.iter().any(|word| lower.contains(word))
}

/// The paths of the files the body of a base skeleton is put together from;
/// none if it has none ([`has_body`]) or they are not found.
fn body_parts(game: &Path, skeleton: &str) -> Vec<String> {
    let lower = skeleton.to_ascii_lowercase();
    if !has_body(&lower) {
        return Vec::new();
    }
    let stem = lower.strip_suffix(".#ft").unwrap_or(&lower);
    if stem.starts_with("ambient_") {
        let sex = if stem.contains("female") { "fr1" } else { "mr1" };
        return person_parts(sex).iter().filter_map(|name| crate::cutscene::find_file(game, name)).collect();
    }
    let index = crate::index_path(game).filter(|p| p.exists()).and_then(|p| rage_index::Index::open(&p).ok());
    let Some(hits) = index.and_then(|i| i.search(&format!("{stem}_"), 400, None).ok()) else { return Vec::new() };
    let mut parts: Vec<(String, String)> = hits
        .hits
        .into_iter()
        .map(|h| (h.name.to_ascii_lowercase(), h.vpath))
        .filter(|(name, _)| is_default_animal_part(name, stem))
        .collect();
    parts.sort();
    parts.dedup_by(|a, b| a.0 == b.0);
    parts.into_iter().map(|(_, path)| path).collect()
}

/// Puts a person or an animal together from its parts. A kit gives the ped
/// it belongs to in its first outfit, an animal's skeleton that animal; the
/// skeletons people share give a body with plain clothes. `Ok(None)` for
/// other files, and for a skeleton without a body. `kit` is the hash of the
/// name of the file's entry, as its archive has it.
pub(crate) fn assemble(game: &Path, vpath: &str, kit: Option<u64>) -> Result<Option<Assembled>> {
    let Some((dir, file)) = vpath.rsplit_once('/') else { return Ok(None) };
    let is_kit = file.to_ascii_lowercase().ends_with(".#kit");
    // The path may start at the game folder or be a full one.
    if !is_kit && !dir.to_ascii_lowercase().ends_with(BASE_SKELETONS) {
        return Ok(None);
    }
    let wardrobe = super::kits::wardrobe(game);
    let dressed = match wardrobe.dressed(file, kit) {
        Some(dressed) => dressed.and_then(|dressed| dress(game, &wardrobe, &dressed)).map(Some),
        None if is_kit => Err(anyhow::anyhow!("no ped of the game uses this kit")),
        None => Ok(None),
    };
    match dressed {
        Ok(Some(whole)) => Ok(Some(whole)),
        Err(error) if is_kit => Err(error),
        _ => Ok(assemble_body(game, file)),
    }
}

/// A drawable of fewer triangles is a placeholder: hair, lashes and fur are
/// strands the game grows from other files.
const MIN_TRIANGLES: usize = 2;

/// Drawables with their names.
type Named = Vec<(String, Drawable)>;

/// Loads what somebody wears and puts it on their skeleton.
fn dress(game: &Path, wardrobe: &super::kits::Wardrobe, dressed: &super::kits::Dressed) -> Result<Assembled> {
    let catalog = crate::gta6_textures::catalog(game);
    // Many models name a mask or a black picture as their colours.
    let known = RefCell::new(HashMap::new());
    let coloured =
        |name: &str| *known.borrow_mut().entry(name.to_owned()).or_insert_with(|| has_colours(&catalog, name));
    let skin = skin_of(game);
    let mut drawables = Vec::new();
    let mut plain: Vec<Texture> = Vec::new();
    for piece in &dressed.pieces {
        let Some((mut parts, used)) = wear_piece(wardrobe, piece, &catalog, &coloured, &skin) else { continue };
        for texture in used {
            if plain.iter().all(|known| known.name != texture.name) {
                plain.push(texture);
            }
        }
        drawables.append(&mut parts);
    }
    if drawables.is_empty() {
        bail!("none of the models of this ped was found");
    }
    let mut skeleton = own_skeleton(game, dressed.skeleton).context("the ped's skeleton was not found")?;
    bind_to(&mut skeleton, &mut drawables);
    Ok(Assembled { drawables, skeleton, stand_ins: plain })
}

/// Whether the picture of this key has colours, not a mask or black.
fn has_colours(catalog: &crate::gta6_textures::Catalog, name: &str) -> bool {
    let texture = u64::from_str_radix(name, 16).ok().and_then(|key| catalog.texture(key));
    texture.is_some_and(|texture| super::kits::has_colours(&texture))
}

/// The base skeleton whose name hashes to `key`.
fn own_skeleton(game: &Path, key: u64) -> Option<Skeleton> {
    let own = |name: &str| {
        let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
        rage_rpf::rpf9::names::hash64(stem.as_bytes()) == key
    };
    base_skeletons(game).iter().find(|(name, _)| own(name)).map(|(_, skeleton)| skeleton.clone())
}

/// The models of one piece somebody wears, coloured, and the pictures of
/// colour that were made for them. None if the piece's file is not found.
fn wear_piece(
    wardrobe: &super::kits::Wardrobe,
    piece: &super::kits::Piece,
    catalog: &crate::gta6_textures::Catalog,
    coloured: &dyn Fn(&str) -> bool,
    skin: &dyn Fn(&str) -> Option<Skin>,
) -> Option<(Named, Vec<Texture>)> {
    let (stem, rpf, index) = wardrobe.file(piece)?;
    let picture = |key: u64| catalog.texture(key);
    let read = load(&rpf, index).unwrap_or_default();
    let mut parts: Named = read
        .into_iter()
        .filter(|(_, d)| d.meshes.iter().map(|mesh| mesh.indices.len() / 3).sum::<usize>() >= MIN_TRIANGLES)
        .map(|(name, drawable)| (format!("{stem} {name}"), drawable))
        .collect();
    let used = match super::kits::colouring(piece, &picture) {
        Some(super::kits::Colouring { texture: colour, picture }) => {
            let painted = parts.iter_mut().fold(false, |any, (_, drawable)| {
                // The kit's picture is for the one the model names, if it names one.
                let variant = picture && colour_names(drawable).len() == 1;
                let keep = |name: &str| !variant && coloured(name);
                paint(drawable, &colour.name, &keep) || any
            });
            if painted && !colour.data.is_empty() { vec![colour] } else { Vec::new() }
        }
        None => colour_in(&mut parts, coloured, skin),
    };
    Some((parts, used))
}

/// The shader of the rough copy of a whole gun that the piece its parts are
/// fixed to shows: for seeing it from far.
const FAR_COPY: u32 = 0xBCF0_3FC1;

/// A gun's parts in their places.
#[derive(Default)]
pub(crate) struct GunParts {
    pub parts: Vec<super::guns::Placed>,
    /// Whether the parts take the place of the model they are fixed to.
    pub instead: bool,
    /// The pictures of their colours.
    pub colours: Vec<Texture>,
}

/// The parts of a gun; `vpath` is the model they are fixed to, `drawables`
/// what is in it. None for any other model. The game mixes the colours of
/// the parts from materials that are not read: they get the plain colour the
/// rough copy of the gun has.
pub(crate) fn gun_parts(game: &Path, vpath: &str, drawables: &[(String, Drawable)]) -> GunParts {
    // The weapons that are props have none.
    let Some(base) = drawables.iter().find_map(|(_, d)| d.skeleton.as_ref()) else { return GunParts::default() };
    if !vpath.to_ascii_lowercase().contains("weapons.rpf/") {
        return GunParts::default();
    }
    let (mut parts, mut colours, plain) = load_gun_parts(game, vpath);
    if parts.is_empty() {
        return GunParts::default();
    }
    let far = far_colour(drawables);
    let catalog = crate::gta6_textures::catalog(game);
    let texture = far.as_ref().and_then(|name| catalog.texture(u64::from_str_radix(name, 16).ok()?));
    if let Some(colour) = texture.as_ref().and_then(super::kits::average).filter(|_| !plain.is_empty()) {
        let stored = in_pools(game);
        for i in plain {
            paint(&mut parts[i].1, &colour.name, &stored);
        }
        colours.push(colour);
    }
    let parts = super::guns::place(base, parts);
    GunParts { instead: !parts.is_empty() && far.is_some(), parts, colours }
}

/// The parts of the gun whose base is `vpath`, the pictures of the colours
/// of their materials, and which of them have no materials of their own.
fn load_gun_parts(game: &Path, vpath: &str) -> (Named, Vec<Texture>, Vec<usize>) {
    let mut parts = Vec::new();
    let mut colours = Vec::new();
    let mut plain = Vec::new();
    for (path, set) in super::guns::guns(game).parts(vpath) {
        let Ok((rage_rpf::vfs::Node::Rpf9File(rpf, i), _)) = rage_mods::resolve(game, path, None) else { continue };
        let mut read = load(&rpf, i).unwrap_or_default();
        let made = set.map(|set| super::surfaces::wear(game, set, &mut read)).unwrap_or_default();
        if made.is_empty() {
            plain.extend(parts.len()..parts.len() + read.len());
        }
        colours.extend(made);
        parts.extend(read);
    }
    (parts, colours, plain)
}

/// The colour picture of the rough copy of a gun: of the mesh with the most
/// triangles. `None` if the model is not one.
fn far_colour(drawables: &[(String, Drawable)]) -> Option<String> {
    let meshes = drawables.iter().flat_map(|(_, d)| d.meshes.iter().map(move |mesh| (d, mesh)));
    let copies = meshes.filter_map(|(d, mesh)| {
        let shader = d.shaders.get(usize::from(mesh.shader)).filter(|shader| shader.name_hash == FAR_COPY)?;
        Some((mesh.indices.len(), shader.samplers.iter().find(|(p, _)| *p == DIFFUSE_TEX)?.1.clone()))
    });
    copies.max_by_key(|(triangles, _)| *triangles).map(|(_, name)| name)
}

/// The names of the colour pictures a drawable's shaders have.
fn colour_names(drawable: &Drawable) -> HashSet<&str> {
    let names = drawable.shaders.iter().flat_map(|shader| &shader.samplers);
    names.filter(|(parameter, _)| *parameter == DIFFUSE_TEX).map(|(_, name)| name.as_str()).collect()
}

/// Puts the body of a base skeleton (`file`) together from parts found by
/// their names. `None` without a body, and if no part can be read.
fn assemble_body(game: &Path, file: &str) -> Option<Assembled> {
    let mut drawables = Vec::new();
    for part in body_parts(game, file) {
        let Ok((rage_rpf::vfs::Node::Rpf9File(rpf, i), _)) = rage_mods::resolve(game, &part, None) else { continue };
        let name = part.rsplit('/').next().unwrap_or(&part);
        let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
        // A dictionary's drawables are named by number: say whose they are.
        let read = load(&rpf, i).unwrap_or_default();
        drawables.extend(read.into_iter().map(|(n, d)| (format!("{stem} {n}"), d)));
    }
    if drawables.is_empty() {
        return None;
    }
    let bases = base_skeletons(game);
    let mut skeleton = bases.iter().find(|(name, _)| name.eq_ignore_ascii_case(file))?.1.clone();
    bind_to(&mut skeleton, &mut drawables);
    let stand_ins = colour_in(&mut drawables, &in_pools(game), &skin_of(game));
    Some(Assembled { drawables, skeleton, stand_ins })
}

/// A person or an animal put together from its parts.
pub(crate) struct Assembled {
    pub drawables: Vec<(String, Drawable)>,
    pub skeleton: Skeleton,
    /// Plain colours for the parts that have no picture of their colour.
    pub stand_ins: Vec<Texture>,
}

/// The colours that stand in for skin and for cloth.
const STAND_INS: [(&str, [u8; 3]); 2] = [("skin (stand-in)", [196, 152, 124]), ("cloth (stand-in)", [72, 88, 112])];
/// The parts of a person that are skin.
const SKIN_PARTS: [&str; 3] = ["head_", "hand_", "feet_"];

/// The game has no picture of the colour of most clothes: it makes it for
/// each person from palettes that are not read. And a model does not name
/// the picture of its skin: the character kits do (`skin` gives it for a
/// part's name). Shaders without a colour texture that is stored (`stored`
/// says so for a texture's name) get the skin of their part, else a plain
/// colour to stand in: one for skin, one for cloth. The textures of the
/// plain colours used.
fn colour_in(
    drawables: &mut [(String, Drawable)],
    stored: &dyn Fn(&str) -> bool,
    skin: &dyn Fn(&str) -> Option<Skin>,
) -> Vec<Texture> {
    let mut plain = Vec::new();
    for (name, drawable) in drawables.iter_mut() {
        let lower = name.to_ascii_lowercase();
        let part = lower.split(' ').next().unwrap_or(&lower);
        let is_skin = SKIN_PARTS.iter().any(|skin| part.starts_with(skin));
        let stand_in = STAND_INS[usize::from(!is_skin)];
        // A kit's picture for clothes is not their colour.
        let known = is_skin.then(|| skin(part)).flatten();
        let colour = known.map_or_else(|| plain_texture(stand_in.0, stand_in.1), skin_texture);
        let new = !colour.data.is_empty() && plain.iter().all(|known: &Texture| known.name != colour.name);
        if paint(drawable, &colour.name, stored) && new {
            plain.push(colour);
        }
    }
    plain
}

/// The texture a skin is shown with: one of the pools by its name alone
/// (without data), or a plain one of its average colour.
fn skin_texture(skin: Skin) -> Texture {
    match skin {
        Skin::Texture(key) => Texture { data: Vec::new(), ..plain_texture(&drawable6::texture_name(key), [0; 3]) },
        Skin::Colour(key, colour) => {
            plain_texture(&format!("{} (average colour)", drawable6::texture_name(key)), colour)
        }
    }
}

/// Gives the shaders without a stored colour texture the texture `name`;
/// whether there was one.
fn paint(drawable: &mut Drawable, name: &str, stored: &dyn Fn(&str) -> bool) -> bool {
    let mut painted = false;
    for shader in &mut drawable.shaders {
        if shader.textures.iter().any(|texture| stored(texture)) {
            continue;
        }
        put_colours(shader, name);
        painted = true;
    }
    painted
}

/// Makes the texture `name` a shader's colours.
pub(super) fn put_colours(shader: &mut Shader, name: &str) {
    shader.samplers.retain(|(parameter, _)| *parameter != DIFFUSE_TEX);
    shader.samplers.insert(0, (DIFFUSE_TEX, name.to_owned()));
    shader.textures = vec![name.to_owned()];
}

/// Whether the pools of `game` have the texture with this name.
fn in_pools(game: &Path) -> impl Fn(&str) -> bool {
    let catalog = crate::gta6_textures::catalog(game);
    move |name: &str| u64::from_str_radix(name, 16).is_ok_and(|key| catalog.texture(key).is_some())
}

/// The skin of the model `name` (without extension), from the kits.
fn skin_of(game: &Path) -> impl Fn(&str) -> Option<Skin> {
    let (skins, catalog) = (super::skins::skins(game), crate::gta6_textures::catalog(game));
    move |name: &str| skins.of(name, &|key| catalog.texture(key).is_some())
}

/// Gives a part of a person opened on its own (`file`: a head, a hand) the
/// skin the kits have for it. The textures of plain colours used; nothing
/// changes for a model no kit knows.
pub(crate) fn wear_skin(game: &Path, file: &str, drawables: &mut [(String, Drawable)]) -> Vec<Texture> {
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem).to_ascii_lowercase();
    // Only people are put together from parts with kits.
    if !SKIN_PARTS.iter().any(|part| stem.starts_with(part) || stem.contains(&format!("_{part}"))) {
        return Vec::new();
    }
    let Some(colour) = skin_of(game)(&stem).map(skin_texture) else { return Vec::new() };
    let stored = in_pools(game);
    let painted = drawables.iter_mut().fold(false, |any, (_, drawable)| paint(drawable, &colour.name, &stored) || any);
    if painted && !colour.data.is_empty() { vec![colour] } else { Vec::new() }
}

/// A small texture of one colour.
pub(super) fn plain_texture(name: &str, [r, g, b]: [u8; 3]) -> Texture {
    Texture {
        name: name.to_owned(),
        width: 4,
        height: 4,
        depth: 1,
        levels: 1,
        format: rage_formats::texture::Format::R8G8B8A8_UNORM,
        dimension: rage_formats::texture::Dimension::Texture2D,
        usage: 0,
        data: [r, g, b, 255].repeat(16),
    }
}

/// Binds meshes that name bones of another skeleton (parts of people and
/// animals) to it, and gives that skeleton. `None` if there are none, or the
/// game has no skeleton for them.
pub(crate) fn bind(game: &Path, file: &str, drawables: &mut [(String, Drawable)]) -> Option<Skeleton> {
    let wanted: HashSet<u32> =
        drawables.iter().flat_map(|(_, d)| &d.meshes).flat_map(|m| &m.bone_hashes).copied().collect();
    if wanted.is_empty() {
        return None;
    }
    let bases = base_skeletons(game);
    let mut skeleton = best_base(&bases, file, &wanted)?.clone();
    bind_to(&mut skeleton, drawables);
    Some(skeleton)
}

/// The skeleton with the most of the bones; of several with as many, the one
/// whose name is most like the file's. `None` if none has any of them, and
/// the file's name does not tell either.
fn best_base<'a>(bases: &'a [(String, Skeleton)], file: &str, wanted: &HashSet<u32>) -> Option<&'a Skeleton> {
    let file = file.to_ascii_lowercase();
    let words: Vec<&str> = file.split(['_', '.', '+']).collect();
    // `fr1`, `mo1`, …: a woman's or a man's part, of one of the builds.
    let sex = words.iter().find_map(|w| match w.as_bytes() {
        [b'f', b'a'..=b'z', b'0'..=b'9'] => Some("ambient_femalebody.#ft"),
        [b'm', b'a'..=b'z', b'0'..=b'9'] => Some("ambient_malebody.#ft"),
        _ => None,
    });
    let rated = bases.iter().filter_map(|(name, skeleton)| {
        let own: HashSet<u32> = skeleton.bones.iter().map(|b| rage_core::hash::joaat(&b.name)).collect();
        let has = wanted.iter().filter(|h| own.contains(h)).count();
        let alike = words.iter().filter(|w| w.len() > 2 && name.contains(**w)).count();
        (has > 0 || sex == Some(name)).then_some(((has, sex == Some(name), alike), skeleton))
    });
    // The first one of the best.
    rated.reduce(|best, next| if next.0 > best.0 { next } else { best }).map(|(_, s)| s)
}

/// Binds the meshes to the skeleton, which gets the bones it lacks from the
/// drawables' own (hair, garments).
fn bind_to(skeleton: &mut Skeleton, drawables: &mut [(String, Drawable)]) {
    let places =
        |s: &Skeleton| -> Vec<[f32; 3]> { s.world_transforms().iter().map(|m| [m[12], m[13], m[14]]).collect() };
    // The main bones of the body, with their places.
    let body: Vec<(usize, [f32; 3])> = places(skeleton)
        .into_iter()
        .enumerate()
        .filter(|(i, _)| skeleton.bones[*i].name.starts_with("SKEL_"))
        .collect();
    let nearest = |at: &[f32; 3]| -> Option<usize> {
        let far = |p: &[f32; 3]| (0..3).map(|k| (p[k] - at[k]).powi(2)).sum::<f32>();
        body.iter().min_by(|a, b| far(&a.1).total_cmp(&far(&b.1))).map(|(i, _)| *i)
    };
    let garment = garment_bones(skeleton);
    // Where the bones of each drawable's own skeleton are.
    let mut of_own: Vec<Vec<i16>> = Vec::new();
    for (_, d) in drawables.iter() {
        let Some(own) = &d.skeleton else {
            of_own.push(Vec::new());
            continue;
        };
        let at = places(own);
        let mut placed: Vec<i16> = Vec::with_capacity(own.bones.len());
        for (i, b) in own.bones.iter().enumerate() {
            if let Some(there) = skeleton.find_hash(rage_core::hash::joaat(&b.name)) {
                placed.push(there as i16);
                continue;
            }
            let mut bone = b.clone();
            let hangs = usize::try_from(b.parent).ok().and_then(|p| placed.get(p)).copied();
            // A garment's bone is placed from the body's bone it is named after.
            let named = || garment.get(&rage_core::hash::joaat(&b.name)).map(|&p| p as i16);
            bone.parent = match hangs.or_else(named) {
                Some(p) => p,
                // Loose: it hangs from the nearest bone of the body.
                None => {
                    let Some(nearest) = nearest(&at[i]) else {
                        placed.push(0);
                        continue;
                    };
                    attach(&mut bone, skeleton, nearest);
                    nearest as i16
                }
            };
            placed.push(skeleton.bones.len() as i16);
            skeleton.bones.push(bone);
        }
        of_own.push(placed);
    }
    for (k, (_, d)) in drawables.iter_mut().enumerate() {
        for mesh in &mut d.meshes {
            if mesh.bone_hashes.is_empty() {
                // Bound to the drawable's own skeleton.
                let own = &of_own[k];
                let there = |b: u16| own.get(usize::from(b)).map_or(b, |&b| b as u16);
                mesh.bone_indices.iter_mut().flatten().for_each(|b| *b = there(*b));
                continue;
            }
            // A garment's bone that no file has moves with the body's bone it hangs from.
            let find = |h: u32| skeleton.find_hash(h).or_else(|| garment.get(&h).copied());
            let map: Vec<Option<u16>> = mesh.bone_hashes.iter().map(|&h| find(h).map(|b| b as u16)).collect();
            mesh.bone_hashes.clear();
            let vertices = mesh.positions.iter().zip(mesh.bone_indices.iter_mut().zip(&mut mesh.bone_weights));
            for (position, (bones, weights)) in vertices {
                // Bones of yet another skeleton do not count.
                for (b, w) in bones.iter_mut().zip(weights.iter_mut()) {
                    match map.get(usize::from(*b)).copied().flatten() {
                        Some(there) => *b = there,
                        None => (*b, *w) = (0, 0.0),
                    }
                }
                let total: f32 = weights.iter().sum();
                if total > MIN_WEIGHT {
                    weights.iter_mut().for_each(|w| *w /= total);
                } else {
                    *bones = [nearest(position).unwrap_or(0) as u16, 0, 0, 0];
                    *weights = [1.0, 0.0, 0.0, 0.0];
                }
            }
        }
    }
}

/// The layers clothes are worn in: under and lower ones, the surface, and
/// what is cut away under other clothes.
const GARMENT_LAYERS: [&str; 10] = ["CULL", "SRFL", "L00", "L01", "L02", "L03", "U00", "U01", "U02", "U03"];
/// Where around the body a garment's bone is: centre, left, right, back,
/// front, inside, outside; or nowhere in particular.
const GARMENT_SIDES: [&str; 14] =
    ["", "_B", "_CB", "_CF", "_CM", "_F", "_I", "_L", "_LB", "_LF", "_O", "_R", "_RB", "_RF"];
/// The limbs with rings of garment bones along them (`Calf01`, `Calf02`).
const GARMENT_LIMBS: [&str; 7] = ["Clavicle", "UpperArm", "Forearm", "Hand", "Thigh", "Calf", "Foot"];
/// Garment bones named after another place than the bone they hang from.
const GARMENT_PLACES: [(&str, &str); 5] =
    [("Trap", "Clavicle"), ("Armpit", "UpperArm"), ("Delt", "UpperArm"), ("Knee", "Calf"), ("ThighButt", "Thigh")];

/// Clothes have bones of their own around the body (`GM_L01_L_Calf02_CB`:
/// lower layer 1, left calf, second ring, back), which hang from the body's
/// bone there (`SKEL_L_Calf`). A file has few of them or none, and names the
/// others by hash only: the bone each name the scheme allows hangs from, by
/// the hash of that name.
fn garment_bones(skeleton: &Skeleton) -> HashMap<u32, usize> {
    let mut places: Vec<(String, usize)> = Vec::new();
    let mut place = |part: String, bone: &str| {
        if let Some(i) = skeleton.find_name(bone) {
            places.push((part, i));
        }
    };
    place("C_Pelvis".to_owned(), "SKEL_Pelvis");
    place("C_Trap".to_owned(), "SKEL_Spine6");
    for n in 0..8 {
        place(format!("C_Spine{n}"), &format!("SKEL_Spine{n}"));
        place(format!("C_Neck{n}"), &format!("SKEL_Neck{n}"));
        // Between the thighs.
        place(format!("C_Thigh{n:02}"), "SKEL_Pelvis");
    }
    for side in ["L", "R"] {
        for (part, limb) in GARMENT_PLACES {
            place(format!("{side}_{part}"), &format!("SKEL_{side}_{limb}"));
        }
        for (limb, ring) in GARMENT_LIMBS.iter().flat_map(|limb| (0..8).map(move |ring| (limb, ring))) {
            place(format!("{side}_{limb}{ring:02}"), &format!("SKEL_{side}_{limb}"));
        }
    }
    let mut out = HashMap::new();
    for (part, bone) in &places {
        for (layer, side) in GARMENT_LAYERS.iter().flat_map(|layer| GARMENT_SIDES.iter().map(move |side| (layer, side)))
        {
            out.insert(rage_core::hash::joaat(&format!("GM_{layer}_{part}{side}")), *bone);
        }
    }
    out
}

/// Moves a bone without a parent under one of the skeleton's, where it stays.
fn attach(bone: &mut Bone, skeleton: &Skeleton, parent: usize) {
    let inverse = math::inverse_affine(&skeleton.world_transforms()[parent]);
    bone.translation = math::transform_point(&inverse, bone.translation);
    let (mut turn, mut at) = ([0.0, 0.0, 0.0, 1.0], Some(parent));
    while let Some(b) = at.and_then(|i| skeleton.bones.get(i)) {
        turn = turned(b.rotation, turn);
        at = usize::try_from(b.parent).ok();
    }
    let back = [-turn[0], -turn[1], -turn[2], turn[3]];
    bone.rotation = turned(back, bone.rotation);
}

/// The rotation `b`, then `a`.
fn turned(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let ([ax, ay, az, aw], [bx, by, bz, bw]) = (a, b);
    [
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    ]
}

#[cfg(test)]
mod more_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use rage_core::hash::joaat;
    use rage_formats::drawable::Mesh;

    fn bone(name: &str, parent: i16, translation: [f32; 3], rotation: [f32; 4]) -> Bone {
        Bone { name: name.into(), tag: 0, parent, translation, rotation, scale: [1.0; 3] }
    }

    fn body() -> Skeleton {
        let half = std::f32::consts::FRAC_1_SQRT_2;
        Skeleton {
            bones: vec![
                bone("SKEL_ROOT", -1, [0.0, 0.0, 1.0], [0.0, 0.0, half, half]),
                bone("SKEL_Head", 0, [0.0, 0.0, 0.7], [half, 0.0, 0.0, half]),
            ],
        }
    }

    #[test]
    fn parts_find_their_bones_by_name() {
        let mesh = Mesh {
            positions: vec![[0.0; 3], [0.0, 0.0, 1.8]],
            bone_indices: vec![[0, 1, 2, 9], [2, 0, 0, 0]],
            bone_weights: vec![[0.25, 0.25, 0.5, 0.0], [1.0, 0.0, 0.0, 0.0]],
            bone_hashes: vec![joaat("GM_Collar"), joaat("SKEL_ROOT"), joaat("unknown")],
            ..Default::default()
        };
        let own = Skeleton { bones: vec![bone("GM_Collar", -1, [0.1, 0.2, 1.6], [0.0, 0.0, 0.0, 1.0])] };
        let mut drawables =
            vec![("part".into(), Drawable { meshes: vec![mesh], skeleton: Some(own), ..Default::default() })];
        let mut skeleton = body();
        bind_to(&mut skeleton, &mut drawables);
        // Unknown bones do not count; what has no others moves with the nearest.
        let mesh = &drawables[0].1.meshes[0];
        assert_eq!(mesh.bone_indices, [[2, 0, 0, 0], [1, 0, 0, 0]]);
        assert_eq!(mesh.bone_weights, [[0.5, 0.5, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0]]);
        // The garment's bone stays where it was.
        assert_eq!(skeleton.bones[2].parent, 1);
        let world = skeleton.world_transforms()[2];
        let expected = math::from_trs([0.1, 0.2, 1.6], [0.0, 0.0, 0.0, 1.0], [1.0; 3]);
        assert!(world.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-5), "{world:?}");
    }

    #[test]
    fn the_skeleton_is_the_one_with_the_bones() {
        let dog = Skeleton { bones: vec![bone("SKEL_Tail", -1, [0.0; 3], [0.0, 0.0, 0.0, 1.0])] };
        let bases = [
            ("ambient_femalebody.#ft".to_owned(), body()),
            ("ambient_malebody.#ft".to_owned(), body()),
            ("crm_dog_00.#ft".to_owned(), dog),
        ];
        let pick = |file: &str, bones: &[&str]| {
            let found = best_base(&bases, file, &bones.iter().map(|b| joaat(b)).collect());
            found.and_then(|s| bases.iter().position(|(_, b)| std::ptr::eq(b, s)))
        };
        assert_eq!(pick("shirt_mr1_000.#dd", &["SKEL_Head"]), Some(1));
        assert_eq!(pick("shirt_fr1_000.#dd", &["SKEL_Head"]), Some(0));
        assert_eq!(pick("fur.#dd", &["SKEL_Tail"]), Some(2));
        assert_eq!(pick("fur.#dd", &["a", "b", "SKEL_Tail"]), Some(2));
        assert_eq!(pick("fur.#dd", &["a"]), None);
        assert_eq!(pick("belt_fr1_000.#dd", &["a"]), Some(0));
    }
}
