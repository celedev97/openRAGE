//! GTA VI: the parts a gun is put together from.
//!
//! `weapon_metadata.rpf` says per weapon which assembly it usually has. An
//! assembly has slots; each lists *elements* (a part with its model) with the
//! condition under which it is the one in that slot: mostly that an item is
//! fitted. What is fitted is in the *builds* of the weapon's inventory item.
//! The first one is the gun as it comes.
//!
//! Where a part goes is in the models: the first bone of a part is called
//! `AAP_Barrel` and sits on the bone `WAP_Barrel` of another part.
//!
//! An element also names the set of materials its model is painted with
//! (see [`super::surfaces`]).

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use rage_formats::drawable::{Drawable, Skeleton};
use rage_formats::math::{self, Mat4};
use rayon::prelude::*;
use roxmltree::{Document, Node as Xml};

use crate::assets::gta6::weapons::{
    ASSEMBLY, ELEMENT, ELEMENT_MODEL, METADATA, OPTION_ELEMENT, SLOT_OPTIONS, SLOTS, USUAL_ASSEMBLY, WEAPON, item_hash,
    models,
};
use crate::assets::gta6::{Folder, Models, child, child_hash, items_of, list, name_hash};

/// An inventory item that is a weapon, with the weapon's name; a build, with
/// the item it is of and what is fitted.
const ITEM: u32 = 0xBC92_474A;
const ITEM_WEAPON: &str = "hash_A99C100B";
const BUILD: u32 = 0x8D69_0CCF;
const BUILD_ITEM: &str = "hash_BA466B50";
const BUILD_FITTED: &str = "hash_8BE4F909";
/// What a slot is for; the one for what moves inside a magazine: cartridges
/// and the follower under them.
const SLOT_KIND: &str = "hash_4B621302";
const INSIDE: u32 = 0xDE48_2D34;

/// An option's condition, and its types: an item is fitted, any or all of
/// some conditions are met, one is not met.
const CONDITION: &str = "hash_86C3D806";
const FITTED: u32 = 0x38D9_AD3A;
const FITTED_ITEM: &str = "hash_285CCECA";
const ANY: u32 = 0xFED5_F24B;
const ALL: u32 = 0xE6B9_CF20;
const CONDITIONS: &str = "hash_D566F590";
const NOT: u32 = 0x53EB_52D6;
/// An element's set of materials.
const MATERIALS: &str = "hash_72F5E33E";

#[derive(Debug, Clone, PartialEq)]
enum Condition {
    Always,
    Fitted(u32),
    Any(Vec<Condition>),
    All(Vec<Condition>),
    Not(Box<Condition>),
    /// Of a kind that is not known: never met.
    Unknown,
}

impl Condition {
    fn read(node: Option<Xml>) -> Condition {
        let Some((node, kind)) = node.and_then(|n| Some((n, name_hash(n.attribute("type")?)))) else {
            return Condition::Always;
        };
        let all = || list(node, CONDITIONS).into_iter().map(|c| Condition::read(Some(c))).collect();
        match kind {
            FITTED => child_hash(node, FITTED_ITEM).map_or(Condition::Unknown, Condition::Fitted),
            ANY => Condition::Any(all()),
            ALL => Condition::All(all()),
            NOT => Condition::Not(Box::new(Condition::read(child(node, CONDITION)))),
            _ => Condition::Unknown,
        }
    }

    fn met(&self, fitted: &HashSet<u32>) -> bool {
        match self {
            Condition::Always => true,
            Condition::Fitted(item) => fitted.contains(item),
            Condition::Any(of) => of.iter().any(|c| c.met(fitted)),
            Condition::All(of) => of.iter().all(|c| c.met(fitted)),
            Condition::Not(of) => **of != Condition::Unknown && !of.met(fitted),
            Condition::Unknown => false,
        }
    }
}

/// A slot's options: the element and when it is the one.
type Slot = Vec<(u32, Condition)>;

/// A model (the hash of its name) and its set of materials.
type Part = (u32, Option<u32>);

struct Weapon {
    name: u32,
    elements: Vec<u32>,
    assembly: Option<u32>,
}

/// What the files define.
#[derive(Default)]
struct Found {
    weapons: Vec<Weapon>,
    /// The model of each element.
    elements: HashMap<u32, u32>,
    /// The set of materials of each element.
    materials: HashMap<u32, u32>,
    assemblies: HashMap<u32, Vec<Slot>>,
    /// An item's name, its weapon and its own assembly.
    items: Vec<(u32, u32, Option<u32>)>,
    /// The item of a build, and what is fitted.
    builds: Vec<(u32, HashSet<u32>)>,
}

fn parse(xml: &str) -> Found {
    let Ok(doc) = Document::parse(xml) else { return Found::default() };
    Found {
        weapons: items_of(&doc, WEAPON).filter_map(weapon).collect(),
        elements: items_of(&doc, ELEMENT).filter_map(element_model).collect(),
        materials: items_of(&doc, ELEMENT).filter_map(element_materials).collect(),
        assemblies: items_of(&doc, ASSEMBLY).filter_map(assembly).collect(),
        items: items_of(&doc, ITEM).filter_map(item).collect(),
        builds: items_of(&doc, BUILD).filter_map(build).collect(),
    }
}

fn hashes(node: Xml, name: &str) -> Vec<u32> {
    list(node, name).into_iter().filter_map(item_hash).collect()
}

fn weapon(item: Xml) -> Option<Weapon> {
    let elements = hashes(item, "Elements");
    Some(Weapon { name: child_hash(item, "Name")?, elements, assembly: child_hash(item, USUAL_ASSEMBLY) })
}

fn element_model(item: Xml) -> Option<(u32, u32)> {
    Some((child_hash(item, "Name")?, child_hash(item, ELEMENT_MODEL)?))
}

fn element_materials(item: Xml) -> Option<(u32, u32)> {
    Some((child_hash(item, "Name")?, child_hash(item, MATERIALS)?))
}

fn assembly(item: Xml) -> Option<(u32, Vec<Slot>)> {
    let slots = list(item, SLOTS).into_iter().filter(|slot| child_hash(*slot, SLOT_KIND) != Some(INSIDE));
    Some((child_hash(item, "Name")?, slots.map(slot).collect()))
}

fn item(item: Xml) -> Option<(u32, u32, Option<u32>)> {
    Some((child_hash(item, "Name")?, child_hash(item, ITEM_WEAPON)?, child_hash(item, USUAL_ASSEMBLY)))
}

fn build(item: Xml) -> Option<(u32, HashSet<u32>)> {
    Some((child_hash(item, BUILD_ITEM)?, hashes(item, BUILD_FITTED).into_iter().collect()))
}

fn slot(item: Xml) -> Slot {
    let option = |o: Xml| Some((child_hash(o, OPTION_ELEMENT)?, Condition::read(child(o, CONDITION))));
    list(item, SLOT_OPTIONS).into_iter().filter_map(option).collect()
}

impl Found {
    fn add(&mut self, other: Found) {
        self.weapons.extend(other.weapons);
        self.elements.extend(other.elements);
        self.materials.extend(other.materials);
        self.assemblies.extend(other.assemblies);
        self.items.extend(other.items);
        self.builds.extend(other.builds);
    }

    /// The models of a weapon as it comes, each with its set of materials:
    /// the piece the others are fixed to, then the others.
    fn parts(&self, weapon: &Weapon) -> Option<(Part, Vec<Part>)> {
        let (own, fitted) = self.usual_build(weapon);
        let slots = self.assemblies.get(&own.or(weapon.assembly)?)?;
        let base =
            weapon.elements.first().and_then(|e| self.model(e)).or_else(|| self.model(&slots.first()?.first()?.0))?;
        let mut parts: Vec<Part> = Vec::new();
        for slot in slots {
            let part = slot.iter().find(|(_, when)| when.met(&fitted)).and_then(|(element, _)| self.model(element));
            if let Some(part) = part.filter(|part| part.0 != base.0 && parts.iter().all(|known| known.0 != part.0)) {
                parts.push(part);
            }
        }
        Some((base, parts))
    }

    /// The model of an element and its set of materials.
    fn model(&self, element: &u32) -> Option<Part> {
        Some((*self.elements.get(element)?, self.materials.get(element).copied()))
    }

    /// The assembly of the first item of a weapon that has a build, if it
    /// is known, and what that build fits.
    fn usual_build(&self, weapon: &Weapon) -> (Option<u32>, HashSet<u32>) {
        let build = |(name, _, own): &(u32, u32, Option<u32>)| {
            let (_, fitted) = self.builds.iter().find(|(item, fitted)| item == name && !fitted.is_empty())?;
            Some((own.filter(|own| self.assemblies.contains_key(own)), fitted.clone()))
        };
        self.items.iter().filter(|(_, of, _)| *of == weapon.name).find_map(build).unwrap_or_default()
    }
}

/// The parts of each gun with their sets of materials, by the path of the
/// model the others are fixed to; the set of materials of that model; and
/// a set an element gives any model, by its path.
#[derive(Default)]
pub(crate) struct Guns {
    by_base: HashMap<String, Vec<(String, Option<u32>)>>,
    bases: HashMap<String, u32>,
    models: HashMap<String, u32>,
}

impl Guns {
    fn read(game: &Path) -> Guns {
        let Some(metadata) = Folder::open(game, METADATA) else { return Guns::default() };
        let files: Vec<Found> =
            metadata.files().par_iter().filter_map(|file| Some(parse(&metadata.xml(file)?))).collect();
        let mut found = Found::default();
        files.into_iter().for_each(|file| found.add(file));
        Guns::of(&found, &models(game))
    }

    /// Of weapons with the same model the one with the most parts counts.
    fn of(found: &Found, models: &Models) -> Guns {
        let mut guns = Guns::default();
        for (base, parts) in found.weapons.iter().filter_map(|weapon| found.parts(weapon)) {
            let Some(path) = models.0.get(&base.0).map(|path| path.to_ascii_lowercase()) else { continue };
            let parts: Vec<_> =
                parts.iter().filter_map(|(part, set)| Some((models.0.get(part)?.clone(), *set))).collect();
            let known = guns.by_base.entry(path.clone()).or_default();
            if parts.len() > known.len() || known.is_empty() && !guns.bases.contains_key(&path) {
                *known = parts;
                guns.bases.remove(&path);
                guns.bases.extend(base.1.map(|set| (path, set)));
            }
        }
        // A model that is in no gun as it comes, or a part of one: the set of
        // its element; of several, the one whose name has the lowest hash.
        let mut elements: Vec<(&u32, &u32)> = found.elements.iter().collect();
        elements.sort_unstable();
        for (element, model) in elements {
            if let (Some(set), Some(path)) = (found.materials.get(element), models.0.get(model)) {
                guns.models.entry(path.to_ascii_lowercase()).or_insert(*set);
            }
        }
        guns
    }

    /// The paths of the parts that belong on the model at `vpath` (which may
    /// start at the game folder or be a full one), each with its set of
    /// materials; none if it is no gun.
    pub fn parts(&self, vpath: &str) -> &[(String, Option<u32>)] {
        found_by_path(&self.by_base, vpath).map(Vec::as_slice).unwrap_or_default()
    }

    /// The set of materials of the model at `vpath`: the one of the gun it is
    /// the base of, else the first one an element gives it.
    pub fn materials(&self, vpath: &str) -> Option<u32> {
        found_by_path(&self.bases, vpath).or_else(|| found_by_path(&self.models, vpath)).copied()
    }
}

/// What `by_path` has for `vpath`, which may start at the game folder or be a full path.
fn found_by_path<'a, T>(by_path: &'a HashMap<String, T>, vpath: &str) -> Option<&'a T> {
    let lower = vpath.to_ascii_lowercase();
    let starts = std::iter::once(0).chain(lower.match_indices('/').map(|(i, _)| i + 1));
    starts.filter_map(|at| by_path.get(&lower[at..])).next()
}

/// The guns of a game; read on first use and kept.
pub(crate) fn guns(game: &Path) -> Arc<Guns> {
    static KNOWN: super::cache::PerGame<Guns> = super::cache::PerGame::new();
    KNOWN.get(game, || rage_rpf::in_own_threads(|| Guns::read(game)), |guns| !guns.by_base.is_empty())
}

/// A part in its place on the gun.
pub(crate) struct Placed {
    pub name: String,
    pub drawable: Drawable,
    pub transform: Mat4,
    /// The bone of the gun's own skeleton it follows.
    pub bone: usize,
}

/// How the first bone of a part and the bone it sits on start.
const PART: &str = "AAP_";
const PLACE: &str = "WAP_";

/// The places for parts by their names: where they are, and the bone of the
/// gun's own skeleton they move with.
type Places = HashMap<String, (Mat4, usize)>;

/// Adds the places a piece at `at` has. It moves with `bone`; the gun itself
/// (`None`) with each of its bones.
fn offer(places: &mut Places, skeleton: &Skeleton, at: &Mat4, bone: Option<usize>) {
    for (i, (b, world)) in skeleton.bones.iter().zip(skeleton.world_transforms()).enumerate() {
        if let Some(place) = b.name.strip_prefix(PLACE) {
            places.entry(place.to_ascii_lowercase()).or_insert((math::mul(at, &world), bone.unwrap_or(i)));
        }
    }
}

/// Puts parts where they belong on a gun with the skeleton `base`. A part may
/// sit on one that comes later. Those without a place are left out.
pub(crate) fn place(base: &Skeleton, mut parts: Vec<(String, Drawable)>) -> Vec<Placed> {
    let mut known = HashMap::new();
    offer(&mut known, base, &math::IDENTITY, None);
    let mut placed = Vec::new();
    loop {
        let fits = parts.iter().enumerate().find_map(|(i, (_, part))| {
            let skeleton = part.skeleton.as_ref()?;
            let (at, bone) = *known.get(&skeleton.bones.first()?.name.strip_prefix(PART)?.to_ascii_lowercase())?;
            let transform = math::mul(&at, &math::inverse_affine(skeleton.world_transforms().first()?));
            Some((i, transform, bone))
        });
        let Some((i, transform, bone)) = fits else { return placed };
        let (name, mut drawable) = parts.remove(i);
        if let Some(skeleton) = &drawable.skeleton {
            offer(&mut known, skeleton, &transform, Some(bone));
        }
        // It moves as a whole: the bones its meshes name are its own.
        for mesh in &mut drawable.meshes {
            mesh.bone_indices.clear();
            mesh.bone_weights.clear();
            mesh.bone_hashes.clear();
        }
        placed.push(Placed { name, drawable, transform, bone });
    }
}

#[cfg(test)]
mod tests;
