//! The shapes of things that move: entries of a `.wbd` that are no area
//! with a hierarchy, and the parts of a fragment (`.wft`: vehicles, things
//! that break).
//!
//! A shape is a `phBoundGeometry` (type 4, 0xE0 bytes): like the bounds of
//! map areas, without a hierarchy but with a second list of vertices at
//! `0x84`: moved inwards until every polygon lies the margin (`0x70`) deeper.
//! The margin is 0.04 and halved where the shape is too thin for it; the box
//! is the vertices' grown by 0.041 whatever the margin. Several shapes are
//! the children of a composite (type 12).
//!
//! Inertia (`0x60`, per unit of mass) and volume (`0x6C`) are unset (-f32::MAX)
//! in a `.wbd`. In a fragment they are those of the closed shape, and stored
//! again, times the part's mass, in the fragment: a part keeps them, together
//! with its centre of gravity, when its shape is replaced.

use super::surface::{Triangle, polygons};
use super::*;

const SHAPE_SIZE: usize = 0xE0;
/// How much larger than its vertices a shape's box is.
const GROWN: f32 = 0.041;
const MARGIN: f32 = 0.04;
/// How often the margin is halved at most (the game goes down to 0.0002).
const HALVINGS: i32 = 8;
/// The game's largest shape has 544 polygons, of at most four corners.
pub const MAX_SHAPE_TRIANGLES: usize = 1088;
/// The first two words of a type 4 bound, the same in all of the game's.
const GEOMETRY_WORDS: [u32; 2] = [0x0069_AAF4, 0x0001_0104];

/// A part of a fragment's collision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FragmentPart {
    /// The skeleton bone it moves with.
    pub bone: usize,
    /// Whether [`replace_fragment_parts`] can replace it (not: wheels, missing ones).
    pub replaceable: bool,
}

fn is_shape(kind: u8) -> bool {
    matches!(kind, kind::SPHERE | kind::CAPSULE | kind::BOX | kind::GEOMETRY)
}

/// A child of a composite: its bound (0: none) and where its matrix is.
#[derive(Clone, Copy)]
pub(super) struct Child {
    pub(super) bound: u64,
    matrix: u64,
}

impl Child {
    /// From the child's space into the composite's.
    fn out(self, res: &Resource, p: [f32; 3]) -> Result<[f32; 3], ResourceError> {
        let rows = self.rows(res)?;
        Ok(std::array::from_fn(|k| rows[3][k] + (0..3).map(|r| p[r] * rows[r][k]).sum::<f32>()))
    }

    /// From the composite's space into the child's (the matrices only turn and move).
    fn into(self, res: &Resource, p: [f32; 3]) -> Result<[f32; 3], ResourceError> {
        let rows = self.rows(res)?;
        let d = sub(p, rows[3]);
        Ok(std::array::from_fn(|r| (0..3).map(|k| d[k] * rows[r][k]).sum()))
    }

    fn rows(self, res: &Resource) -> Result<[[f32; 3]; 4], ResourceError> {
        let m = self.matrix;
        Ok([vec3(res, m)?, vec3(res, m + 16)?, vec3(res, m + 32)?, vec3(res, m + 48)?])
    }
}

/// The children of a composite.
fn children(res: &Resource, composite: u64) -> Result<Vec<Child>, ResourceError> {
    let (list, matrices) = (ptr(res, composite + 0x80)?, ptr(res, composite + 0x84)?);
    (0..u64::from(res.u16(composite + 0x90)?))
        .map(|i| Ok(Child { bound: ptr(res, list + i * 4)?, matrix: matrices + i * 64 }))
        .collect()
}

/// The shapes entry `entry` of a `.wbd` consists of (`None`: it is one, not a composite).
fn entry_shapes(res: &Resource, entry: usize) -> Result<(u64, Option<Vec<Child>>), ResourceError> {
    let at = bound_at(res, Which::Entry(entry))?;
    let kind = res.u8(at + 0x04)?;
    if is_shape(kind) {
        return Ok((at, None));
    }
    if kind == kind::COMPOSITE {
        let children = children(res, at)?;
        let shape = |c: &Child| c.bound != 0 && res.u8(c.bound + 0x04).is_ok_and(is_shape);
        if !children.is_empty() && children.iter().all(shape) {
            return Ok((at, Some(children)));
        }
    }
    Err(bad("this collision has parts that cannot be written yet"))
}

/// Whether [`replace_shapes`] can replace the entry of a `.wbd`.
pub fn has_shapes(res: &Resource, entry: usize) -> bool {
    entry_shapes(res, entry).is_ok_and(|_| Header::find(res, &all_bounds(res)).is_ok())
}

/// Every bound of a file, those inside composites too.
fn all_bounds(res: &Resource) -> Vec<u64> {
    let tops = match fragment(res) {
        Ok(f) => vec![f.composite],
        Err(_) => {
            let count = res.u16(Resource::ROOT + 0x1C).unwrap_or(0) as usize;
            (0..count).filter_map(|i| bound_at(res, Which::Entry(i)).ok()).collect()
        }
    };
    let mut all = Vec::new();
    for at in tops {
        all.push(at);
        if res.u8(at + 0x04).is_ok_and(|k| k == kind::COMPOSITE) {
            all.extend(children(res, at).unwrap_or_default().iter().map(|c| c.bound).filter(|&b| b != 0));
        }
    }
    all
}

/// The bytes new shapes are copies of.
pub(super) struct Header(Vec<u8>);

impl Header {
    /// Those of the first type 4 bound, else of a box made into one.
    fn find(res: &Resource, bounds: &[u64]) -> Result<Self, ResourceError> {
        let first = |kind: u8| bounds.iter().copied().find(|&b| res.u8(b + 0x04).is_ok_and(|k| k == kind));
        if let Some(at) = first(kind::GEOMETRY) {
            return Self::read(res, at);
        }
        let at = first(kind::BOX)
            .ok_or_else(|| bad("the file has no shape with polygons that a new one could take its structure from"))?;
        let mut header = res.bytes(at, SHAPE_SIZE)?.to_vec();
        // A box has its size where the others have their materials.
        header[0xD0..0xE0].fill(0);
        put_u32(&mut header, 0x00, GEOMETRY_WORDS[0]);
        put_u32(&mut header, 0x04, GEOMETRY_WORDS[1]);
        Ok(Self(header))
    }

    fn read(res: &Resource, at: u64) -> Result<Self, ResourceError> {
        let header = res.bytes(at, SHAPE_SIZE)?.to_vec();
        // Pointers this writer does not know: none in the game's files.
        if [0x80, 0x88, 0xB4, 0xC0, 0xC4, 0xD4, 0xDC].iter().any(|&o| header[o..o + 4] != [0; 4]) {
            return Err(bad("the collision has parts that are not known"));
        }
        Ok(Self(header))
    }
}

/// The triangles of shapes, in the space of what holds them. Round ones have none.
fn triangles(res: &Resource, at: u64, child: Option<Child>) -> Result<Vec<Triangle>, ResourceError> {
    if !matches!(res.u8(at + 0x04)?, kind::BOX | kind::GEOMETRY) {
        return Ok(Vec::new());
    }
    let mut all = polygons(res, at)?;
    if let Some(child) = child {
        for t in &mut all {
            for c in &mut t.corners {
                *c = child.out(res, *c)?;
            }
        }
    }
    Ok(all)
}

fn entry_triangles(res: &Resource, entry: usize) -> Result<Vec<Triangle>, ResourceError> {
    let (at, children) = entry_shapes(res, entry)?;
    let Some(children) = children else { return triangles(res, at, None) };
    let mut all = Vec::new();
    for c in children {
        all.extend(triangles(res, c.bound, Some(c))?);
    }
    Ok(all)
}

/// A `.wbd` with an entry of a thing that moves replaced by `shapes`, one
/// bound each. Materials as in [`replace_collision`].
pub fn replace_shapes(
    template: &Resource,
    flags: u32,
    entry: usize,
    shapes: &[CollisionMesh],
) -> Result<Vec<u8>, ResourceError> {
    let (at, _) = entry_shapes(template, entry)?;
    let originals = entry_triangles(template, entry)?;
    let bounds = all_bounds(template);
    let header = Header::find(template, &bounds)?;
    let mut e = Rsc5Editor::new(template, flags)?;
    let slot = At::Kept(slot(template, Which::Entry(entry))?);
    let written: Vec<Shape> =
        shapes.iter().map(|m| write_shape(&mut e, &header.0, &originals, m, false)).collect::<Result<_, _>>()?;
    match written.as_slice() {
        [] => return Err(bad("the collision has no triangle")),
        [one] => e.point(slot, one.bound.0),
        _ => {
            let is_composite = |b: u64| template.u8(b + 0x04).is_ok_and(|k| k == kind::COMPOSITE);
            let like = if is_composite(at) { Some(at) } else { bounds.iter().copied().find(|&b| is_composite(b)) };
            let like = like.ok_or_else(|| {
                bad("no collision in this file has several parts: the new one has to be a single part as well")
            })?;
            let parts: Vec<Written> = written.iter().map(|s| s.bound).collect();
            let composite =
                write_composite(&mut e, template.bytes(like, COMPOSITE_SIZE)?.to_vec(), &parts, gravity(&written));
            e.point(slot, composite);
        }
    }
    e.build()
}

/// The centre of gravity of several shapes, by the volume of their boxes as in the game's files.
fn gravity(shapes: &[Shape]) -> [f32; 3] {
    let volume = |s: &Shape| (0..3).map(|k| f64::from(s.bound.2[k] - s.bound.1[k])).product::<f64>();
    let all: f64 = shapes.iter().map(volume).sum();
    std::array::from_fn(|k| (shapes.iter().map(|s| volume(s) * f64::from(s.gravity[k])).sum::<f64>() / all) as f32)
}

struct Fragment {
    composite: u64,
    /// Per part its bound and the fragment's child it belongs to.
    parts: Vec<(Child, u64)>,
}

fn fragment(res: &Resource) -> Result<Fragment, ResourceError> {
    let root = Resource::ROOT;
    if res.version != crate::wdr::TYPE_FRAGMENT {
        return Err(bad("not a fragment"));
    }
    let composite = crate::wdr::fragment_bound(res).ok_or_else(|| bad("the fragment has no collision"))?;
    if res.u8(composite + 0x04)? != kind::COMPOSITE {
        return Err(unsupported());
    }
    let bounds = children(res, composite)?;
    if bounds.len() != usize::from(res.u8(root + 0x1F3)?) {
        return Err(bad("the fragment's collision does not match its parts"));
    }
    let list = ptr(res, root + 0xD4)?;
    let parts = (0..).zip(bounds).map(|(i, b)| Ok((b, ptr(res, list + i * 4)?))).collect::<Result<_, ResourceError>>();
    Ok(Fragment { composite, parts: parts? })
}

/// The parts of a fragment's collision, in order.
pub fn fragment_parts(res: &Resource) -> Result<Vec<FragmentPart>, ResourceError> {
    let part = |(c, child): (Child, u64)| {
        let replaceable = c.bound != 0 && is_shape(res.u8(c.bound + 0x04)?);
        Ok(FragmentPart { bone: usize::from(res.u16(child + 0x0E)?), replaceable })
    };
    fragment(res)?.parts.into_iter().map(part).collect()
}

/// A fragment with the shapes of some of its parts replaced (in the model's
/// space, like its meshes). The other parts, and how heavy each one is and
/// where its centre of gravity lies, stay.
pub fn replace_fragment_parts(
    template: &Resource,
    flags: u32,
    shapes: &[(usize, CollisionMesh)],
) -> Result<Vec<u8>, ResourceError> {
    let f = fragment(template)?;
    let mut e = Rsc5Editor::new(template, flags)?;
    let (list, boxes) = (ptr(template, f.composite + 0x80)?, ptr(template, f.composite + 0x8C)?);
    for (i, mesh) in shapes {
        let Some(&(old, child)) = f.parts.get(*i) else { return Err(bad(format!("the fragment has no part {i}"))) };
        if old.bound == 0 || !is_shape(template.u8(old.bound + 0x04)?) {
            return Err(bad(format!("part {i} is a wheel or has no collision: it cannot be written yet")));
        }
        let mut header = if template.u8(old.bound + 0x04)? == kind::GEOMETRY {
            Header::read(template, old.bound)?
        } else {
            Header::find(template, &all_bounds(template))?
        };
        // Centre of gravity, inertia and volume.
        header.0[0x50..0x70].copy_from_slice(template.bytes(old.bound + 0x50, 0x20)?);
        let mut mesh = mesh.clone();
        for p in &mut mesh.positions {
            *p = old.into(template, *p)?;
        }
        let shape = write_shape(&mut e, &header.0, &triangles(template, old.bound, None)?, &mesh, true)?;
        let i = *i as u64;
        e.point(At::Kept(list + i * 4), shape.bound.0);
        // The part's drawable points at the bound as well.
        let drawable = ptr(template, child + 0x90)?;
        if drawable != 0 && ptr(template, drawable + 0xC0)? == old.bound {
            e.point(At::Kept(drawable + 0xC0), shape.bound.0);
        }
        let place = e.resource.bytes_mut(boxes + i * 32, 32)?;
        put_vec3(place, 0x00, shape.bound.1);
        put_vec3(place, 0x10, shape.bound.2);
    }
    // Some fragments have a collision without any part.
    if f.parts.iter().all(|(c, _)| c.bound == 0) {
        return e.build();
    }
    let (mut min, mut max) = ([f32::MAX; 3], [f32::MIN; 3]);
    for (i, (c, _)) in (0..).zip(&f.parts).filter(|(_, (c, _))| c.bound != 0) {
        let (low, high) = (vec3(&e.resource, boxes + i * 32)?, vec3(&e.resource, boxes + i * 32 + 16)?);
        for corner in 0..8 {
            let p = c.out(template, std::array::from_fn(|k| if corner >> k & 1 == 0 { low[k] } else { high[k] }))?;
            min = std::array::from_fn(|k| min[k].min(p[k]));
            max = std::array::from_fn(|k| max[k].max(p[k]));
        }
    }
    let centre: [f32; 3] = std::array::from_fn(|k| (min[k] + max[k]) / 2.0);
    let composite = e.resource.bytes_mut(f.composite, COMPOSITE_SIZE)?;
    put_u32(composite, 0x08, length(sub(max, centre)).to_bits());
    put_vec3(composite, 0x10, max);
    put_vec3(composite, 0x20, min);
    put_vec3(composite, 0x30, centre);
    e.build()
}

/// A written shape.
struct Shape {
    bound: Written,
    gravity: [f32; 3],
}

/// Writes a shape. `keep_mass`: the header has its centre of gravity already.
fn write_shape(
    e: &mut Rsc5Editor,
    header: &[u8],
    originals: &[Triangle],
    mesh: &CollisionMesh,
    keep_mass: bool,
) -> Result<Shape, ResourceError> {
    check_mesh(mesh)?;
    let count = mesh.indices.len() / 3;
    if count > MAX_SHAPE_TRIANGLES {
        return Err(bad(format!(
            "a part of the collision has {count} triangles; parts that move can have {MAX_SHAPE_TRIANGLES}"
        )));
    }
    let (mesh, entries) = with_materials(originals, mesh)?;
    let g = build_geometry(&mesh, 0)?;
    let mut header = header.to_vec();
    let kept: Vec<u8> = header[0x50..0x70].to_vec();
    let body = write_polyhedron(e, &mut header, &g, &entries, [GROWN; 3]);
    let gravity = if keep_mass {
        header[0x50..0x70].copy_from_slice(&kept);
        [0.0; 3]
    } else {
        body.gravity
    };
    let (margin, shrunk) = shrink(&g);
    put_vec3(&mut header, 0x70, [margin; 3]);
    let shrunk = e.add_system(shrunk.iter().flatten().flat_map(|v| v.to_le_bytes()).collect());
    let bound = e.add_system(header);
    body.point_from(e, bound);
    e.point(At::In(bound, 0x84), shrunk);
    Ok(Shape { bound: (bound, body.min, body.max), gravity })
}

/// The margin and the vertices moved inwards by it. Where the shape is so
/// thin that a polygon would turn over, the margin is halved.
fn shrink(g: &Built) -> (f32, Vec<[i16; 3]>) {
    let place = |v: &[i16; 3]| -> [f32; 3] { std::array::from_fn(|k| f32::from(v[k]) * g.quantum[k] + g.centre[k]) };
    let places: Vec<[f32; 3]> = g.vertices.iter().map(place).collect();
    let mut planes: Vec<Vec<[f32; 3]>> = vec![Vec::new(); places.len()];
    let mut normals = Vec::with_capacity(g.polygons.len());
    for (corners, ..) in &g.polygons {
        let n = normal_and_area(corners.map(|c| places[c as usize])).map(|n| n.0);
        normals.push(n);
        let Some(n) = n else { continue };
        for &c in corners {
            let around = &mut planes[c as usize];
            // Polygons of one plane count once.
            if around.iter().all(|o| dot(*o, n) < 0.999) {
                around.push(n);
            }
        }
    }
    // Moving by `inwards` × the margin puts a vertex the margin behind its planes.
    let inwards: Vec<[f32; 3]> = planes.iter().map(|p| inwards(p)).collect();
    let moved = |margin: f32| -> Vec<[f32; 3]> {
        places.iter().zip(&inwards).map(|(p, d)| std::array::from_fn(|k| p[k] + d[k] * margin)).collect()
    };
    let turns_over = |moved: &[[f32; 3]]| {
        g.polygons.iter().zip(&normals).any(|((corners, ..), n)| {
            let now = normal_and_area(corners.map(|c| moved[c as usize]));
            n.is_some_and(|n| now.is_none_or(|now| dot(now.0, n) <= 0.0))
        })
    };
    let margins = (0..=HALVINGS).map(|i| MARGIN / 2f32.powi(i));
    let margin = margins.clone().find(|&m| !turns_over(&moved(m))).unwrap_or(MARGIN / 2f32.powi(HALVINGS));
    let quantized = |p: [f32; 3]| -> [i16; 3] {
        std::array::from_fn(|k| ((p[k] - g.centre[k]) / g.quantum[k]).round().clamp(-32767.0, 32767.0) as i16)
    };
    (margin, moved(margin).into_iter().map(quantized).collect())
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// The shortest way that leads a length of 1 behind all planes with these
/// normals, as nearly as there is one (least squares); at most 2 long.
fn inwards(normals: &[[f32; 3]]) -> [f32; 3] {
    // (NᵀN + ε) d = -Nᵀ1
    let mut m = [[0f64; 3]; 3];
    let mut b = [0f64; 3];
    for n in normals {
        let n = n.map(f64::from);
        for r in 0..3 {
            b[r] -= n[r];
            (0..3).for_each(|c| m[r][c] += n[r] * n[c]);
        }
    }
    (0..3).for_each(|k| m[k][k] += 1e-6);
    let det = |m: &[[f64; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let all = det(&m);
    let d: [f32; 3] = std::array::from_fn(|k| {
        let mut with = m;
        (0..3).for_each(|r| with[r][k] = b[r]);
        (det(&with) / all) as f32
    });
    let long = length(d);
    if !long.is_finite() {
        return [0.0; 3];
    }
    d.map(|v| v * (2.0 / long).min(1.0))
}

/// A bound and its triangles.
pub(super) type OwnShape = (u64, Vec<Triangle>);

/// The shapes with polygons a check can compare: those of an entry of a
/// `.wbd`, or of a part of a fragment. `None`: some are round.
pub(super) fn own_shapes(res: &Resource, which: Which) -> Result<Option<Vec<OwnShape>>, ResourceError> {
    let list: Vec<(u64, Option<Child>)> = match which {
        Which::Entry(i) => match entry_shapes(res, i)? {
            (at, None) => vec![(at, None)],
            (_, Some(children)) => children.into_iter().map(|c| (c.bound, Some(c))).collect(),
        },
        Which::File => return Err(unsupported()),
        Which::Part(i) => {
            let (c, _) = *fragment(res)?.parts.get(i).ok_or_else(|| bad(format!("the fragment has no part {i}")))?;
            vec![(c.bound, Some(c))]
        }
    };
    let mut out = Vec::new();
    for (at, child) in list {
        if at == 0 || !matches!(res.u8(at + 0x04)?, kind::BOX | kind::GEOMETRY) {
            return Ok(None);
        }
        out.push((at, triangles(res, at, child)?));
    }
    Ok(Some(out))
}
