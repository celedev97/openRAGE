//! The models of a detail level: which meshes share one, the fields a model
//! keeps about them, and the masks and bounds the drawable keeps about its
//! levels. The same in Legacy and Enhanced (measured on the games' files):
//!
//! * model: `0x28` number of bones it moves with, `0x29` 1 when skinned,
//!   `0x2B` the bone a fixed one is attached to, `0x2C` render mask (u8),
//!   `0x2D` 1 when skinned, `0x2E` number of geometries again (u16);
//! * drawable: `0x80..0x90` per level which draw buckets its shaders are in
//!   (one bit each, low byte) and the render masks of its models together
//!   (second byte); a bucket that is missing there is not drawn.

use rage_resource::builder::BlockId;
use rage_resource::{Resource, ResourceError};

use super::{NewMesh, TemplateGeometry, legacy, put_u16};

/// The model of its detail level a mesh belongs to ([`NewMesh::model`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MeshModel {
    /// Meshes of a level with the same number are written as one model.
    pub index: u16,
    /// Skinned: the vertices move with bones ([`NewMesh::blend`]).
    pub skinned: bool,
    /// The bone a fixed model is attached to; its meshes are in the space of
    /// that bone (bone 0: in model space).
    pub bone: u8,
    /// How many bones a skinned model moves with, as the file says.
    pub bone_count: u8,
    /// `None`: that of the template's model of this number.
    pub render_mask: Option<u8>,
}

/// A model that was written: its block, and what the drawable keeps of it.
pub(super) struct WrittenModel {
    pub(super) block: BlockId,
    pub(super) mask: u32,
    /// The bone its meshes are in the space of (0: model space).
    pub(super) bone: u8,
}

/// The meshes of a level by model, in the order of their numbers; those
/// without a model are one of their own.
pub(super) fn by_model(meshes: &[NewMesh]) -> Vec<Vec<usize>> {
    let mut groups: Vec<(Option<u16>, Vec<usize>)> = Vec::new();
    for (i, m) in meshes.iter().enumerate() {
        let key = m.model.map(|k| k.index);
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, g)) => g.push(i),
            None => groups.push((key, vec![i])),
        }
    }
    groups.sort_by_key(|(k, _)| *k);
    groups.into_iter().map(|(_, g)| g).collect()
}

/// Writes what a model says about its meshes into its structure.
pub(super) fn put_model(model: &mut [u8], count: usize, key: Option<MeshModel>) {
    for at in [0x10, 0x12, 0x2E] {
        put_u16(model, at, count as u16);
    }
    if let Some(key) = key {
        model[0x28] = key.bone_count;
        model[0x29] = u8::from(key.skinned);
        model[0x2B] = if key.skinned { 0 } else { key.bone };
        model[0x2C] = key.render_mask.unwrap_or(model[0x2C]);
        model[0x2D] = u8::from(key.skinned);
    }
}

/// The draw bucket bits of the shaders `sources` of the list at `list`, for
/// the low byte of a level's mask.
pub(super) fn bucket_bits(res: &Resource, list: u64, sources: impl Iterator<Item = u16>) -> Result<u32, ResourceError> {
    let at = if legacy::is_legacy(res) { 0x11 } else { 0x39 };
    let mut bits = 0;
    for s in sources {
        let bucket = res.u8(res.u64(list + u64::from(s) * 8)? + at)?;
        bits |= 1u32.checked_shl(u32::from(bucket)).unwrap_or(0) & 0xFF;
    }
    Ok(bits)
}

/// The geometry of `geometries` a mesh drawn with shader `source` is copied
/// from: of the asked kind (skinned or fixed), the one whose vertices have
/// the components the mesh brings, else the first.
pub(super) fn choose_geometry<'a>(
    geometries: &'a [(u16, TemplateGeometry)],
    m: &NewMesh,
    source: u16,
    skinned: bool,
) -> Option<&'a TemplateGeometry> {
    let mut candidates =
        geometries.iter().filter(|(s, t)| *s == source && t.bones.is_some() == skinned).map(|(_, t)| t);
    let first = candidates.clone().next()?;
    if m.components.is_empty() {
        return Some(first);
    }
    let has_all = |t: &&TemplateGeometry| {
        // Position is always there, the blend slots go with being skinned.
        let mut slots = t.layout.slots.iter().map(|s| s.0).filter(|s| !matches!(s, 0 | 16 | 20));
        slots.clone().count() == m.components.len() && slots.all(|s| m.components.iter().any(|(c, _)| *c == s))
    };
    Some(candidates.find(has_all).unwrap_or(first))
}
