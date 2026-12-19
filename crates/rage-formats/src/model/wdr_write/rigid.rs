//! Meshes of models made of rigid pieces ([`crate::model::wdr::pieces`]): each
//! triangle goes to the piece on its bone, in that bone's space.

use std::collections::HashMap;

use rage_resource::ResourceError;

use super::bad;
use super::source::{NORMAL, Original};
use crate::math::{self, Mat4};
use crate::ydr_write::NewMesh;

/// A piece of the template.
#[derive(Debug, Clone, Copy)]
pub(super) struct Site {
    /// What its model has as its bone.
    pub(super) number: u8,
    /// The skeleton bone it sits on.
    pub(super) bone: usize,
    /// From its space to the drawable's, where they differ.
    pub(super) place: Option<Mat4>,
}

/// The pieces the template's meshes are on at a detail level, in the file's
/// order, then those only other levels have. (A vehicle's wheel has another
/// number on every level.)
pub(super) fn sites(all: &[Original], level: usize) -> Vec<Site> {
    let mut out: Vec<Site> = Vec::new();
    let (here, others): (Vec<&Original>, Vec<&Original>) = all.iter().partition(|o| o.level == level);
    for o in here.into_iter().chain(others) {
        if !out.iter().any(|s| s.bone == o.site.bone) {
            out.push(o.site);
        }
    }
    out
}

/// The parts of `m` on each piece, in that piece's space. A mesh that says
/// nothing about bones goes to the first one, and so does one of a skinned
/// template: its bones are those of the skin, no pieces.
pub(super) fn split(m: &NewMesh, all: &[Original], level: usize) -> Result<Vec<(Site, NewMesh)>, ResourceError> {
    let sites = sites(all, level);
    if sites.len() == 1 || m.bones.is_empty() || all.first().is_some_and(|o| o.bones.is_some()) {
        return Ok(vec![(sites[0], to_site(m.clone(), &sites[0], all))]);
    }
    let mut triangles: Vec<(usize, Vec<u32>)> = Vec::new();
    for t in m.indices.as_chunks::<3>().0 {
        let bone = m.bones[t[0] as usize];
        let k = sites
            .iter()
            .position(|s| s.bone == usize::from(bone))
            .ok_or_else(|| bad(format!("is on bone {bone}, where the model has no piece")))?;
        match triangles.iter_mut().find(|(site, _)| *site == k) {
            Some((_, list)) => list.extend(t),
            None => triangles.push((k, t.to_vec())),
        }
    }
    if let [(k, _)] = triangles[..] {
        return Ok(vec![(sites[k], to_site(m.clone(), &sites[k], all))]);
    }
    Ok(triangles.into_iter().map(|(k, t)| (sites[k], to_site(pick(m, &t), &sites[k], all))).collect())
}

/// The vertices of some of the triangles, in their order.
fn pick(m: &NewMesh, indices: &[u32]) -> NewMesh {
    let mut used: Vec<u32> = indices.to_vec();
    used.sort_unstable();
    used.dedup();
    fn of<T: Copy>(list: &[T], used: &[u32]) -> Vec<T> {
        if list.is_empty() { Vec::new() } else { used.iter().map(|&i| list[i as usize]).collect() }
    }
    NewMesh {
        shader: m.shader,
        positions: of(&m.positions, &used),
        normals: of(&m.normals, &used),
        uvs: of(&m.uvs, &used),
        colors: of(&m.colors, &used),
        bones: of(&m.bones, &used),
        blend: of(&m.blend, &used),
        components: m.components.iter().map(|(slot, values)| (*slot, of(values, &used))).collect(),
        model: m.model,
        indices: indices.iter().filter_map(|i| used.binary_search(i).ok()).map(|i| i as u32).collect(),
    }
}

type Bits = [u32; 3];

fn bits(v: [f32; 3]) -> Bits {
    v.map(f32::to_bits)
}

/// Moves a mesh into the space of its piece. A vertex that is exactly where
/// one of the original is gets that one's numbers: the way there and back
/// would change their last digits.
fn to_site(mut m: NewMesh, site: &Site, all: &[Original]) -> NewMesh {
    let Some(place) = site.place else { return m };
    let here = || all.iter().filter(|o| o.site.number == site.number);
    let same = |o: &&Original| {
        let mut both = o.positions.iter().zip(&m.positions);
        o.positions.len() == m.positions.len() && both.all(|(a, b)| bits(math::transform_point(&place, *a)) == bits(*b))
    };
    if let Some(o) = here().find(same) {
        m.positions.clone_from(&o.positions);
        for (i, n) in m.normals.iter_mut().enumerate() {
            let old = o.layout.floats::<3>(o.vertex(i), NORMAL);
            let kept = old.filter(|old| bits(math::transform_dir(&place, *old)) == bits(*n));
            *n = kept.unwrap_or_else(|| math::transform_dir(&math::inverse_affine(&place), *n));
        }
        return m;
    }
    let mut points: HashMap<Bits, [f32; 3]> = HashMap::new();
    let mut directions: HashMap<(Bits, Bits), [f32; 3]> = HashMap::new();
    for o in here() {
        for (i, p) in o.positions.iter().enumerate() {
            let at = bits(math::transform_point(&place, *p));
            points.insert(at, *p);
            if let Some(n) = o.layout.floats::<3>(o.vertex(i), NORMAL) {
                directions.insert((at, bits(math::transform_dir(&place, n))), n);
            }
        }
    }
    let back = math::inverse_affine(&place);
    let placed = m.positions.clone();
    for (n, p) in m.normals.iter_mut().zip(&placed) {
        *n = directions.get(&(bits(*p), bits(*n))).copied().unwrap_or_else(|| math::transform_dir(&back, *n));
    }
    for p in &mut m.positions {
        *p = points.get(&bits(*p)).copied().unwrap_or_else(|| math::transform_point(&back, *p));
    }
    m
}
