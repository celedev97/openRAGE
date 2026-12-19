//! Checking the writer against the game's files.

use rage_resource::{Resource, ResourceError};

use super::source::{COLOUR, INDICES, LAST_UV, NORMAL, Original, POSITION, TANGENT, UV};
use super::{Part, bad, drawable_at, originals_at, replace_parts};
use crate::ydr_write::{Blend, NewMesh, Place};

/// Where the graphics memory of a resource starts.
const GRAPHICS: u64 = 0x6000_0000;

/// What [`check_place`] compared.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Checked {
    pub meshes: usize,
    pub vertices: usize,
    /// Vertices written from the mesh alone, in another order, whose colour,
    /// further texture coordinates or tangent came out different from the
    /// original's (several at one place that differ in nothing else).
    pub guessed: usize,
}

impl std::ops::AddAssign for Checked {
    fn add_assign(&mut self, o: Self) {
        self.meshes += o.meshes;
        self.vertices += o.vertices;
        self.guessed += o.guessed;
    }
}

/// The meshes of the template as new ones, level after level.
fn own_meshes(all: &[Original]) -> Vec<Vec<NewMesh>> {
    let levels = all.iter().map(|o| o.level + 1).max().unwrap_or(0);
    (0..levels).map(|level| all.iter().filter(|o| o.level == level).map(own_mesh).collect()).collect()
}

fn own_mesh(o: &Original) -> NewMesh {
    let blend = |i| o.blend(i).map(|(bones, w)| Blend { bones, weights: w.map(|w| f32::from(w) / 255.0) });
    let count = o.positions.len();
    NewMesh {
        shader: o.shader,
        positions: o.placed(),
        normals: o.placed_normals(),
        uvs: (0..count).filter_map(|i| o.layout.floats(o.vertex(i), UV)).collect(),
        indices: o.indices.iter().map(|&i| i.into()).collect(),
        bones: if o.bones.is_none() { vec![o.site.bone as u16; count] } else { Vec::new() },
        blend: (0..count).filter_map(blend).collect(),
        ..Default::default()
    }
}

/// The mesh with its vertices in the opposite order.
fn reversed(mut m: NewMesh) -> NewMesh {
    let last = m.positions.len() as u32 - 1;
    m.positions.reverse();
    m.normals.reverse();
    m.uvs.reverse();
    m.blend.reverse();
    m.bones.reverse();
    m.indices.iter_mut().for_each(|i| *i = last - *i);
    m
}

/// Writes the model at `place` with its own meshes and compares what is read
/// back: first as they are (every byte of every vertex, the triangles, bones,
/// bounds and masks must be the same), then with the vertices in another
/// order, as an import has them (what a mesh says must be the same; the rest
/// is counted).
pub fn check_place(template: &Resource, flags: u32, place: Place) -> Result<Checked, ResourceError> {
    let root = drawable_at(template, place)?;
    let before = originals_at(template, place)?;
    if before.is_empty() {
        return Ok(Checked::default());
    }
    let own = own_meshes(&before);
    let back = written(template, flags, place, &own)?;
    let after = originals_at(&back, place)?;
    same_frame(template, &back, root)?;
    if before.len() != after.len() {
        return Err(bad(format!("{} meshes became {}", before.len(), after.len())));
    }
    let mut checked = Checked { meshes: before.len(), ..Default::default() };
    for (i, (a, b)) in before.iter().zip(&after).enumerate() {
        checked.vertices += a.positions.len();
        let same = a.shader == b.shader && a.indices == b.indices && a.layout == b.layout && a.sphere == b.sphere;
        let same = same && a.site.number == b.site.number;
        if !same || (0..a.positions.len()).any(|k| !same_vertex(a, k, b, k)) {
            return Err(bad(format!("mesh {i} differs after writing")));
        }
    }
    let turned: Vec<Vec<NewMesh>> = own.into_iter().map(|l| l.into_iter().map(reversed).collect()).collect();
    let after = originals_at(&written(template, flags, place, &turned)?, place)?;
    for (i, (a, b)) in before.iter().zip(&after).enumerate() {
        checked.guessed += compare_turned(a, b).ok_or_else(|| bad(format!("mesh {i} differs in another order")))?;
    }
    Ok(checked)
}

fn written(template: &Resource, flags: u32, place: Place, levels: &[Vec<NewMesh>]) -> Result<Resource, ResourceError> {
    let lods: Vec<&[NewMesh]> = levels.iter().map(Vec::as_slice).collect();
    let file = replace_parts(template, flags, &[Part { place, lods: &lods, materials: None }])?.file;
    check_pages(&file, place)?;
    Resource::from_rsc5(&file)
}

/// No buffer of a written model may cross a page of its resource.
fn check_pages(file: &[u8], place: Place) -> Result<(), ResourceError> {
    let (_, flags) = rage_resource::rsc5_header(file).ok_or_else(|| bad("not a resource"))?;
    let pages = rage_resource::rsc5::Pages::graphics(flags);
    let res = Resource::from_rsc5(file)?;
    for o in originals_at(&res, place)? {
        for (buffer, size) in [(o.vertex_buffer, o.vertices.len()), (o.index_buffer, o.indices.len() * 2)] {
            let at = u64::from(res.u32(buffer + 0x08)?).saturating_sub(GRAPHICS) as usize;
            if !pages.contain(at..at + size) {
                return Err(bad("a buffer crosses a page"));
            }
        }
    }
    Ok(())
}

/// Everything of the drawable but its meshes: bounds, distances, masks, shaders.
fn same_frame(a: &Resource, b: &Resource, root: u64) -> Result<(), ResourceError> {
    for range in [0x00..0x40, 0x50..0x80] {
        let (at, len) = (root + range.start, (range.end - range.start) as usize);
        if a.bytes(at, len)? != b.bytes(at, len)? {
            return Err(bad(format!("the drawable's fields from {:#x} differ after writing", range.start)));
        }
    }
    Ok(())
}

/// Whether two vertices are the same, bytes for bytes, their bones by what they stand for.
fn same_vertex(a: &Original, i: usize, b: &Original, k: usize) -> bool {
    let (mut x, mut y) = (a.vertex(i).to_vec(), b.vertex(k).to_vec());
    a.layout.put_bytes(&mut x, INDICES, [0; 4]);
    b.layout.put_bytes(&mut y, INDICES, [0; 4]);
    x == y && moving(a, i) == moving(b, k)
}

/// The bones of a vertex with a weight.
fn moving(o: &Original, i: usize) -> Vec<(u16, u8)> {
    let (bones, weights) = o.blend(i).unwrap_or_default();
    bones.into_iter().zip(weights).filter(|(_, w)| *w > 0).collect()
}

/// Compares a mesh with one written in the opposite order: the number of
/// vertices with guessed components that differ; `None` when anything else does.
fn compare_turned(a: &Original, b: &Original) -> Option<usize> {
    let count = a.positions.len();
    if count != b.positions.len()
        || a.site.number != b.site.number
        || a.shader != b.shader
        || a.indices.len() != b.indices.len()
    {
        return None;
    }
    let mut guessed = 0;
    for i in 0..count {
        let k = count - 1 - i;
        let (x, y) = (a.vertex(i), b.vertex(k));
        let given = [POSITION, NORMAL].iter().all(|&c| a.layout.floats::<3>(x, c) == b.layout.floats::<3>(y, c))
            && a.layout.floats::<2>(x, UV) == b.layout.floats::<2>(y, UV)
            && moving(a, i) == moving(b, k);
        if !given {
            return None;
        }
        let rest = a.layout.bytes(x, COLOUR) == b.layout.bytes(y, COLOUR)
            && (UV..=LAST_UV).all(|c| a.layout.floats::<2>(x, c) == b.layout.floats::<2>(y, c))
            && a.layout.floats::<4>(x, TANGENT) == b.layout.floats::<4>(y, TANGENT);
        guessed += usize::from(!rest);
    }
    Some(guessed)
}
