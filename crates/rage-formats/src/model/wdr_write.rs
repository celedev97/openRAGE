//! Writing GTA IV models (`.wdr`, `.wdd`, `.wft`) with new meshes, on top of
//! an existing model as the template.
//!
//! As with GTA V's ([`crate::ydr_write`]), nothing about shaders is invented:
//! the template's memory stays as it is, at the same addresses, and the new
//! buffers and structures are added behind it ([`rage_resource::rsc5`]). Each
//! new geometry is copied from one of the template with the same shader, and
//! so has its vertex layout. The old geometry stays in the file unused.
//!
//! Layout used here (counted on all 22,603 `.wdr`, 2,433 `.wdd` with 17,787
//! drawables, and 1,828 `.wft` of the Complete Edition; see also
//! [`crate::wdr`] and [`source`]):
//! * drawable: `0x10` centre, `0x20`/`0x30` box (`w` kept), `0x40..0x50`
//!   detail levels, `0x60..0x70` render masks (one bit per shader bucket in
//!   use), `0x70` radius around the centre;
//! * model (0x1C): `0x17` the bone of a rigid piece ([`rigid`]), `0x04` geometries (pointer, count, capacity), `0x0C`
//!   bounding spheres (one per geometry, after one around all of them when
//!   there are several; none when skinned), `0x10` shader index per geometry,
//!   `0x1A` number of geometries;
//! * geometry (0x50): `0x0C` vertex buffer, `0x1C` index buffer, `0x2C` index
//!   count, `0x30` triangle count, `0x34` vertex count (u16), `0x38` bone
//!   table (at most 48 bones), `0x3C` stride, `0x3E` bone count (u16);
//! * vertex buffer (0x40): `0x04` count (u16), `0x08` and `0x18` data, `0x0C`
//!   stride, `0x10` declaration; index buffer (0x30): `0x04` count, `0x08`
//!   data. Every buffer and declaration belongs to one geometry only, so each
//!   new one gets its own;
//! * shader (0x60): `0x09` bucket, `0x14` a block with all its parameters
//!   (size at `0x20`), copied whole for a material with a texture of its own;
//! * shader group: `0x40` and `0x48` further lists with a number per shader;
//! * texture: `0x0A` the number of its users (the dictionary and shaders);
//! * fragment: `0x10` centre and `0x1C` radius around all of its pieces.
//!
//! A `.wdr` keeps textures of its own inside, so new ones go there
//! ([`crate::wtd_write`]). No `.wdd` or `.wft` of the game has any: their
//! shaders name the texture, and [`Written::outside`] lists those the model's
//! texture dictionary (`.wtd`) needs.

use rage_resource::rsc5::{At, Block, Rsc5Editor};
use rage_resource::{Resource, ResourceError};

use crate::drawable::{Drawable, Skeleton};
use crate::math::{self, Mat4};
use crate::model::wdr::pieces::{Pieces, is_skinned};
use crate::model::wdr::{TYPE_FRAGMENT, pointer_list, ptr, read_drawable_on, read_skeleton, valid};
use crate::texture::Texture;
use crate::ydr_write::{ChildModel, MAX_VERTICES, NewMaterial, NewMesh, Place, ShaderInfo, bounds};
use crate::ytd_write::Edit;

mod check;
mod nearest;
mod rigid;
mod shaders;
mod source;
mod vertices;

pub use check::{Checked, check_place};
use shaders::{Bind, Group, colour_texture};
use source::{Original, level_count, originals};
use vertices::{Piece, pieces};

/// Most bones one geometry moves with (the largest table of the game's files).
const MAX_BONES: usize = 48;
const MODEL_SIZE: usize = 0x1C;
const GEOMETRY_SIZE: usize = 0x50;
const VERTEX_BUFFER_SIZE: usize = 0x40;
const INDEX_BUFFER_SIZE: usize = 0x30;
const DECLARATION_SIZE: usize = 0x10;
/// The render mask of a detail level that is not there.
const NO_LEVEL: u32 = u32::MAX;
/// Bits of a render mask that stand for shader buckets.
const BUCKETS: u32 = 0x0FFF_FFFF;

fn bad(msg: impl Into<String>) -> ResourceError {
    ResourceError::Format(msg.into())
}

fn put_u16(d: &mut [u8], at: usize, v: u16) {
    d[at..at + 2].copy_from_slice(&v.to_le_bytes());
}

fn put_u32(d: &mut [u8], at: usize, v: u32) {
    d[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

/// New meshes for one place of the template.
#[derive(Debug, Clone, Copy)]
pub struct Part<'a> {
    pub place: Place,
    /// One or more detail levels, the closest first, at most as many as the
    /// template has there. Further levels of the template get the last one.
    pub lods: &'a [&'a [NewMesh]],
    /// With materials, every mesh's `shader` is an index into them; without,
    /// a template shader index. A material without a texture uses the
    /// template's shader, one with a texture a copy that shows it.
    pub materials: Option<&'a [NewMaterial]>,
}

/// A written model.
#[derive(Debug, Clone)]
pub struct Written {
    /// The RSC5 file.
    pub file: Vec<u8>,
    /// `.wdd`, `.wft`: textures the new materials name, which the model's
    /// texture dictionary has to contain.
    pub outside: Vec<Texture>,
}

/// The drawable at `place`: [`Place::Entry`] for a `.wdd`, else a `.wdr`'s or `.wft`'s.
fn drawable_at(res: &Resource, place: Place) -> Result<u64, ResourceError> {
    match place {
        Place::Main if res.version == TYPE_FRAGMENT => {
            let main = ptr(res, Resource::ROOT + 0xB4)?;
            valid(res, main).then_some(main).ok_or_else(|| bad("the fragment has no drawable"))
        }
        Place::Main => Ok(Resource::ROOT),
        Place::Child(i) => {
            children(res)?.get(i).map(|c| c.drawable).ok_or_else(|| bad(format!("the fragment has no child model {i}")))
        }
        Place::Entry(i) => {
            entries(res)?.get(i).map(|(_, d)| *d).ok_or_else(|| bad(format!("the dictionary has no drawable {i}")))
        }
    }
}

/// (name hash, drawable) of a `.wdd`.
fn entries(res: &Resource) -> Result<Vec<(u32, u64)>, ResourceError> {
    let hashes = ptr(res, Resource::ROOT + 0x10)?;
    let drawables = pointer_list(res, Resource::ROOT + 0x18)?;
    if hashes == 0 || drawables.contains(&0) {
        return Err(bad("not a drawable dictionary"));
    }
    (0..).zip(drawables).map(|(i, d)| Ok((res.u32(hashes + i * 4)?, d))).collect()
}

/// A drawable of a fragment's child.
struct Child {
    drawable: u64,
    /// The child's bone.
    bone: u16,
    /// Shown once the child is damaged.
    damaged: bool,
}

/// The drawables with meshes of a `.wft`'s children: what they look like
/// whole, then what those few look like that have a model for being damaged.
fn children(res: &Resource) -> Result<Vec<Child>, ResourceError> {
    let list = ptr(res, Resource::ROOT + 0xD4)?;
    if res.version != TYPE_FRAGMENT || !valid(res, list) {
        return Ok(Vec::new());
    }
    let mut out: Vec<Child> = Vec::new();
    for (field, damaged) in [(0x90, false), (0x94, true)] {
        for i in 0..u64::from(res.u8(Resource::ROOT + 0x1F3)?) {
            let child = ptr(res, list + i * 4)?;
            let drawable = if valid(res, child) { ptr(res, child + field)? } else { 0 };
            let new = valid(res, drawable) && !out.iter().any(|c| c.drawable == drawable);
            if new && level_count(res, drawable)? > 0 {
                out.push(Child { drawable, bone: res.u16(child + 0x0E)?, damaged });
            }
        }
    }
    Ok(out)
}

/// How the rigid pieces of the drawable at `place` are placed.
fn pieces_at(res: &Resource, place: Place) -> Result<Pieces, ResourceError> {
    let root = drawable_at(res, place)?;
    let owner = group_owner(res, place).unwrap_or(root);
    let child = match place {
        Place::Child(i) => children(res)?.get(i).map(|c| usize::from(c.bone)),
        _ => None,
    };
    let named = !is_skinned(res, owner)?;
    let skeleton = [root, owner].into_iter().find_map(|d| {
        let at = ptr(res, d + 0x0C).ok().filter(|&at| valid(res, at))?;
        read_skeleton(res, at).ok()
    });
    Ok(Pieces::new(skeleton.as_ref(), child, named))
}

/// Every geometry of the drawable at `place`.
fn originals_at(res: &Resource, place: Place) -> Result<Vec<Original>, ResourceError> {
    originals(res, drawable_at(res, place)?, &pieces_at(res, place)?)
}

/// The drawable whose shaders the meshes at `place` use: a fragment child's is the main one.
fn group_owner(res: &Resource, place: Place) -> Result<u64, ResourceError> {
    drawable_at(res, if matches!(place, Place::Child(_)) { Place::Main } else { place })
}

/// The name hashes of a `.wdd`'s drawables, in order ([`Place::Entry`]).
pub fn entry_hashes(template: &Resource) -> Result<Vec<u32>, ResourceError> {
    Ok(entries(template)?.into_iter().map(|(h, _)| h).collect())
}

fn main_skeleton(res: &Resource) -> Option<Skeleton> {
    let at = ptr(res, drawable_at(res, Place::Main).ok()? + 0x0C).ok()?;
    if valid(res, at) { read_skeleton(res, at).ok() } else { None }
}

/// The pieces of a fragment with a model of their own ([`Place::Child`]): a
/// vehicle's doors, its wheel. Then those with a model for being damaged, as
/// `<bone>_damaged`. Empty for other models.
pub fn child_models(template: &Resource) -> Vec<ChildModel> {
    let Ok(children) = children(template) else { return Vec::new() };
    let skeleton = main_skeleton(template).unwrap_or_default();
    let world = skeleton.world_transforms();
    let mut out: Vec<ChildModel> = Vec::new();
    for (i, c) in children.into_iter().enumerate() {
        let bone = usize::from(c.bone);
        let name = skeleton.bones.get(bone).map_or_else(|| format!("part_{i}"), |b| b.name.clone());
        let name = if c.damaged { format!("{name}_damaged") } else { name };
        let before = out.iter().filter(|o| o.bone.split('#').next() == Some(&name)).count();
        out.push(ChildModel {
            bone: if before > 0 { format!("{name}#{}", before + 1) } else { name },
            transform: world.get(bone).copied().unwrap_or(math::IDENTITY),
        });
    }
    out
}

/// The bones (index into the skeleton, name) the rigid pieces of the model at
/// `place` sit on, when there are several: [`NewMesh::bones`] says which one a
/// triangle belongs to.
pub fn rigid_pieces_at(template: &Resource, place: Place) -> Result<Vec<(u16, String)>, ResourceError> {
    let all = originals_at(template, place)?;
    let sites = rigid::sites(&all, 0);
    if sites.len() < 2 || all[0].bones.is_some() {
        return Ok(Vec::new());
    }
    let own = read_at(template, place)?.skeleton.or_else(|| main_skeleton(template)).unwrap_or_default();
    let name = |bone: usize| own.bones.get(bone).map_or_else(|| format!("piece_{bone}"), |b| b.name.clone());
    Ok(sites.iter().map(|s| (s.bone as u16, name(s.bone))).collect())
}

/// The shader indices meshes at `place` can use: those the template's meshes there use.
pub fn usable_shaders_at(template: &Resource, place: Place) -> Result<Vec<u16>, ResourceError> {
    let mut out: Vec<u16> = originals_at(template, place)?.iter().map(|o| o.shader).collect();
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

/// The shaders of [`usable_shaders_at`], with their colour texture and
/// whether a copy can take another.
pub fn shader_infos_at(template: &Resource, place: Place) -> Result<Vec<ShaderInfo>, ResourceError> {
    let usable = usable_shaders_at(template, place)?;
    if usable.is_empty() {
        return Ok(Vec::new());
    }
    let group = Group::read(template, ptr(template, group_owner(template, place)? + 0x08)?)?;
    let info = |index| {
        let texture = colour_texture(template, group.shader(index)?)?;
        Ok(ShaderInfo { index, takes_texture: texture.is_some(), texture })
    };
    usable.into_iter().map(info).collect()
}

/// How many detail levels the meshes at `place` have.
pub fn levels_at(template: &Resource, place: Place) -> Result<usize, ResourceError> {
    level_count(template, drawable_at(template, place)?)
}

/// Whether the meshes at `place` are skinned ([`NewMesh::bones`], [`NewMesh::blend`]).
pub fn is_skinned_at(template: &Resource, place: Place) -> Result<bool, ResourceError> {
    Ok(originals_at(template, place)?.iter().any(|o| o.bones.is_some()))
}

/// Reads the drawable at `place` (a fragment child's meshes in the space of
/// its bone, without shaders of its own).
pub fn read_at(res: &Resource, place: Place) -> Result<Drawable, ResourceError> {
    let named = !is_skinned(res, group_owner(res, place).or_else(|_| drawable_at(res, place))?)?;
    let child = match place {
        Place::Child(i) => children(res)?.get(i).map(|c| usize::from(c.bone)),
        _ => None,
    };
    read_drawable_on(res, drawable_at(res, place)?, child, named)
}

/// `template` (its RSC5 header has `flags`) with new meshes at the places of
/// `parts`, each given once. Other places keep theirs.
pub fn replace_parts(template: &Resource, flags: u32, parts: &[Part]) -> Result<Written, ResourceError> {
    if parts.is_empty() {
        return Err(bad("nothing to write"));
    }
    for (i, part) in parts.iter().enumerate() {
        if parts[..i].iter().any(|p| p.place == part.place) {
            return Err(bad(format!("{:?} is given twice", part.place)));
        }
        check_part(template, part).map_err(|e| at_place(part.place, e))?;
    }
    let mut textures: Vec<Texture> = Vec::new();
    for t in parts.iter().flat_map(|p| p.materials.unwrap_or_default()).filter_map(|m| m.texture.as_ref()) {
        if !textures.iter().any(|o| o.name.eq_ignore_ascii_case(&t.name)) {
            textures.push(t.clone());
        }
    }
    if textures.is_empty() || !keeps_textures(template, parts) {
        return Ok(Written { file: write(template, flags, parts, false)?, outside: textures });
    }
    let file = put_textures(template, flags, textures)?;
    let (_, flags) = rage_resource::rsc5_header(&file).ok_or_else(|| bad("not a resource"))?;
    Ok(Written { file: write(&Resource::from_rsc5(&file)?, flags, parts, true)?, outside: Vec::new() })
}

/// Whether the model keeps its textures inside (`.wdr`).
fn keeps_textures(template: &Resource, parts: &[Part]) -> bool {
    template.version != TYPE_FRAGMENT && parts.iter().all(|p| p.place == Place::Main)
}

/// The `.wdr` `template` with `textures` inside, added or in place of those with the same name.
fn put_textures(template: &Resource, flags: u32, textures: Vec<Texture>) -> Result<Vec<u8>, ResourceError> {
    use crate::wtd_write;
    let Some(embedded) = crate::wdr::embedded_textures(template, Resource::ROOT) else {
        let group = ptr(template, Resource::ROOT + 0x08)?;
        return wtd_write::add_embedded(template, flags, group + 0x04, &textures);
    };
    let dictionary = crate::ytd::parse_gta4_at(template, embedded.root)?;
    let edits: Vec<Edit> = textures.into_iter().map(Edit::Set).collect();
    let kind = template.version;
    Ok(wtd_write::apply_embedded(template, kind, flags, embedded.root, &embedded.in_use, &dictionary, &edits)?.file)
}

/// Prefixes a complaint with the place it is about.
fn at_place(place: Place, e: ResourceError) -> ResourceError {
    let ResourceError::Format(what) = e else { return e };
    match place {
        Place::Main => bad(what),
        Place::Child(i) => bad(format!("child model {i}: {what}")),
        Place::Entry(i) => bad(format!("drawable {i}: {what}")),
    }
}

fn check_part(template: &Resource, part: &Part) -> Result<(), ResourceError> {
    let levels = level_count(template, drawable_at(template, part.place)?)?;
    if part.lods.is_empty() || part.lods.len() > levels || part.lods.iter().any(|l| l.is_empty()) {
        return Err(bad(format!(
            "{} detail levels given, the model has {levels} (each given one needs meshes)",
            part.lods.len()
        )));
    }
    let usable = usable_shaders_at(template, part.place)?;
    for (k, m) in part.materials.unwrap_or_default().iter().enumerate() {
        if !usable.contains(&m.shader) {
            return Err(bad(format!("material {k} uses shader {}, the template only has {usable:?}", m.shader)));
        }
    }
    // The bones a skin can name: those of the skeleton.
    let skin = match is_skinned_at(template, part.place)? {
        true => read_at(template, part.place)?.skeleton.or_else(|| main_skeleton(template)).map(|s| s.bones.len()),
        false => None,
    };
    for (level, meshes) in part.lods.iter().enumerate() {
        for (i, m) in meshes.iter().enumerate() {
            let known = match part.materials {
                Some(materials) => (m.shader as usize) < materials.len(),
                None => usable.contains(&m.shader),
            };
            if !known {
                return Err(bad(format!("level {level}, mesh {i} uses shader {}, which is not there", m.shader)));
            }
            check_mesh(m, skin).map_err(|what| bad(format!("level {level}, mesh {i} {what}")))?;
        }
    }
    Ok(())
}

/// `skin`: the number of bones of a skinned model's skeleton.
fn check_mesh(m: &NewMesh, skin: Option<usize>) -> Result<(), String> {
    let n = m.positions.len();
    if n == 0 || m.indices.is_empty() || !m.indices.len().is_multiple_of(3) {
        return Err("has no triangles".into());
    }
    if n > MAX_VERTICES {
        return Err(format!("has {n} vertices; split it (at most {MAX_VERTICES} per mesh)"));
    }
    if m.indices.iter().any(|&k| k as usize >= n) {
        return Err("has triangles pointing at missing vertices".into());
    }
    let lengths = [m.normals.len(), m.uvs.len(), m.colors.len(), m.bones.len(), m.blend.len()];
    if lengths.iter().any(|&len| len != 0 && len != n) {
        return Err("has per-vertex data of the wrong length".into());
    }
    let numbers = m.positions.iter().chain(&m.normals).flatten().chain(m.uvs.iter().flatten());
    if numbers.into_iter().any(|v| !v.is_finite()) {
        return Err("has values that are not numbers".into());
    }
    if let Some(count) = skin {
        let blended = m.blend.iter().flat_map(|b| b.bones.iter().zip(b.weights).filter(|(_, w)| *w > 0.0));
        let used = m.bones.iter().chain(blended.map(|(b, _)| b));
        if let Some(bone) = used.copied().find(|&b| usize::from(b) >= count) {
            return Err(format!("is on bone {bone}, the skeleton has {count}"));
        }
    }
    Ok(())
}

/// Writes the parts; with `inside`, the textures of the materials are in the model already.
fn write(template: &Resource, flags: u32, parts: &[Part], inside: bool) -> Result<Vec<u8>, ResourceError> {
    let mut e = Rsc5Editor::new(template, flags)?;
    let mut groups: Vec<Group> = Vec::new();
    for part in parts {
        let at = ptr(template, group_owner(template, part.place)? + 0x08)?;
        let k = match groups.iter().position(|g| g.at == at) {
            Some(k) => k,
            None => {
                groups.push(Group::read(template, at)?);
                groups.len() - 1
            }
        };
        write_part(&mut e, template, part, &mut groups[k], inside).map_err(|e| at_place(part.place, e))?;
    }
    for group in groups {
        group.finish(&mut e)?;
    }
    e.build()
}

/// A shader of the template as a mesh uses it.
struct Used {
    /// Its index in the template, and the one meshes get.
    source: u16,
    index: u16,
    bucket: u8,
}

/// The shader of every material (or of every mesh's own index, without materials).
fn used_shader(
    e: &mut Rsc5Editor,
    template: &Resource,
    (part, shader): (&Part, u16),
    group: &mut Group,
    inside: bool,
) -> Result<Used, ResourceError> {
    let (source, texture) = match part.materials {
        Some(materials) => (materials[shader as usize].shader, materials[shader as usize].texture.as_ref()),
        None => (shader, None),
    };
    let index = match texture {
        Some(t) if inside => group.bound(e, source, Bind::Inside(texture_inside(template, &t.name)?))?,
        Some(t) => group.bound(e, source, Bind::Named(t.name.clone()))?,
        None => source,
    };
    Ok(Used { source, index, bucket: template.u8(group.shader(source)? + 0x09)? })
}

/// The address of the texture `name` inside a `.wdr`.
fn texture_inside(res: &Resource, name: &str) -> Result<u64, ResourceError> {
    let group = ptr(res, Resource::ROOT + 0x08)?;
    for texture in pointer_list(res, ptr(res, group + 0x04)? + 0x18)? {
        let stored = res.string(ptr(res, texture + 0x14)?)?;
        if crate::ytd::gta4_texture_name(&stored).eq_ignore_ascii_case(name) {
            return Ok(texture);
        }
    }
    Err(bad(format!("texture {name} is missing")))
}

fn write_part(
    e: &mut Rsc5Editor,
    template: &Resource,
    part: &Part,
    group: &mut Group,
    inside: bool,
) -> Result<(), ResourceError> {
    let root = drawable_at(template, part.place)?;
    let all = originals_at(template, part.place)?;
    let mut closest: Vec<Vec<[f32; 3]>> = Vec::new();
    for level in 0..level_count(template, root)? {
        let meshes = part.lods[level.min(part.lods.len() - 1)];
        let mut models: Vec<(u8, Vec<Geometry>)> = Vec::new();
        let mut mask = 0;
        for (i, m) in meshes.iter().enumerate() {
            let used = used_shader(e, template, (part, m.shader), group, inside)?;
            mask |= 1u32.checked_shl(used.bucket.into()).unwrap_or(0);
            let split = rigid::split(m, &all, level).map_err(|e| bad(format!("level {level}, mesh {i} {e}")))?;
            for (site, m) in split {
                // Those of the same piece and level first: their vertices are the closest.
                let mut sources: Vec<&Original> = all.iter().filter(|o| o.shader == used.source).collect();
                if sources.iter().any(|o| o.site.bone == site.bone) {
                    sources.retain(|o| o.site.bone == site.bone);
                }
                sources.sort_by_key(|o| o.level != level);
                let model = match models.iter().position(|(number, _)| *number == site.number) {
                    Some(k) => k,
                    None => {
                        models.push((site.number, Vec::new()));
                        models.len() - 1
                    }
                };
                for piece in pieces(&m, &sources)? {
                    let geometry = write_geometry(e, template, sources[0], &piece)?;
                    models[model].1.push((geometry, used.index, piece));
                }
                if level == 0 {
                    closest.push(m.positions);
                }
            }
        }
        let mut blocks = Vec::new();
        for (number, written) in &models {
            let source = all.iter().min_by_key(|o| (o.site.number != *number, o.level != level));
            let source = source.map_or(all[0].model, |o| o.model);
            blocks.push(write_model(e, template, (source, *number), written)?);
        }
        point_level(e, root, level, &blocks)?;
        let old = template.u32(root + 0x60 + level as u64 * 4)?;
        let kept = if old == NO_LEVEL { 0 } else { old & !BUCKETS };
        put_u32(e.resource.bytes_mut(root + 0x60 + level as u64 * 4, 4)?, 0, kept | mask);
    }
    write_bounds(e, template, root, &all, &closest)?;
    if template.version == TYPE_FRAGMENT {
        let transform = match part.place {
            Place::Child(i) => child_models(template).get(i).map_or(math::IDENTITY, |c| c.transform),
            _ => math::IDENTITY,
        };
        widen_fragment(e, part.lods[0], &transform)?;
    }
    Ok(())
}

/// A written geometry, the index of its shader, and what is in it.
type Geometry = (Block, u16, Piece);

/// A geometry with its buffers, copied from `source`.
fn write_geometry(
    e: &mut Rsc5Editor,
    template: &Resource,
    source: &Original,
    piece: &Piece,
) -> Result<Block, ResourceError> {
    let count = u16::try_from(piece.positions.len()).map_err(|_| bad("too many vertices"))?;
    let mut buffer = template.bytes(source.vertex_buffer, VERTEX_BUFFER_SIZE)?.to_vec();
    put_u16(&mut buffer, 0x04, count);
    let buffer = e.add_system(buffer);
    let data = e.add_graphics(piece.vertices.clone());
    e.point(At::In(buffer, 0x08), data);
    e.point(At::In(buffer, 0x18), data);
    let declaration = e.add_system(template.bytes(source.declaration, DECLARATION_SIZE)?.to_vec());
    e.point(At::In(buffer, 0x10), declaration);

    let mut indices = template.bytes(source.index_buffer, INDEX_BUFFER_SIZE)?.to_vec();
    put_u32(&mut indices, 0x04, piece.indices.len() as u32);
    let indices = e.add_system(indices);
    let data = e.add_graphics(piece.indices.iter().flat_map(|i| i.to_le_bytes()).collect());
    e.point(At::In(indices, 0x08), data);

    let mut geometry = template.bytes(source.geometry, GEOMETRY_SIZE)?.to_vec();
    put_u32(&mut geometry, 0x2C, piece.indices.len() as u32);
    put_u32(&mut geometry, 0x30, piece.indices.len() as u32 / 3);
    put_u16(&mut geometry, 0x34, count);
    put_u16(&mut geometry, 0x3E, piece.bones.as_ref().map_or(0, |b| b.len() as u16));
    let geometry = e.add_system(geometry);
    e.point(At::In(geometry, 0x0C), buffer);
    e.point(At::In(geometry, 0x1C), indices);
    if let Some(bones) = &piece.bones {
        let table = e.add_system(bones.iter().flat_map(|b| b.to_le_bytes()).collect());
        e.point(At::In(geometry, 0x38), table);
    }
    Ok(geometry)
}

/// A model of one detail level, copied from `source`, on bone `number` of
/// the geometries `written`.
fn write_model(
    e: &mut Rsc5Editor,
    template: &Resource,
    (source, number): (u64, u8),
    written: &[Geometry],
) -> Result<Block, ResourceError> {
    let count = u16::try_from(written.len()).map_err(|_| bad("too many meshes"))?;
    let mut model = template.bytes(source, MODEL_SIZE)?.to_vec();
    put_u16(&mut model, 0x08, count);
    put_u16(&mut model, 0x0A, count);
    put_u16(&mut model, 0x1A, count);
    model[0x17] = number;
    let has_spheres = ptr(template, source + 0x0C)? != 0;
    let model = e.add_system(model);

    let list = e.add_system(vec![0; written.len() * 4]);
    for (i, (geometry, _, _)) in written.iter().enumerate() {
        e.point(At::In(list, i * 4), *geometry);
    }
    e.point(At::In(model, 0x04), list);
    let mapping = e.add_system(written.iter().flat_map(|(_, shader, _)| shader.to_le_bytes()).collect());
    e.point(At::In(model, 0x10), mapping);
    if has_spheres {
        let mut spheres = Vec::new();
        if written.len() > 1 {
            spheres.push(sphere(written.iter().flat_map(|(_, _, p)| &p.positions)));
        }
        spheres.extend(written.iter().map(|(_, _, p)| p.sphere.unwrap_or_else(|| sphere(p.positions.iter()))));
        let spheres = e.add_system(spheres.iter().flatten().flat_map(|v| v.to_le_bytes()).collect());
        e.point(At::In(model, 0x0C), spheres);
    }
    Ok(model)
}

/// Makes `models` those of detail level `level`.
fn point_level(e: &mut Rsc5Editor, root: u64, level: usize, models: &[Block]) -> Result<(), ResourceError> {
    let count = u16::try_from(models.len()).map_err(|_| bad("too many pieces"))?;
    let list = e.add_system(vec![0; models.len() * 4]);
    for (i, model) in models.iter().enumerate() {
        e.point(At::In(list, i * 4), *model);
    }
    let mut header = vec![0; 8];
    put_u16(&mut header, 4, count);
    put_u16(&mut header, 6, count);
    let header = e.add_system(header);
    e.point(At::In(header, 0), list);
    e.point(At::Kept(root + 0x40 + level as u64 * 4), header);
    Ok(())
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|k| (a[k] - b[k]) * (a[k] - b[k])).sum::<f32>().sqrt()
}

fn reach<'a>(centre: [f32; 3], points: impl Iterator<Item = &'a [f32; 3]>) -> f32 {
    points.map(|p| distance(*p, centre)).fold(0.0, f32::max)
}

/// The centre of the points' box and the distance of the furthest from it.
fn sphere<'a>(points: impl Iterator<Item = &'a [f32; 3]> + Clone) -> [f32; 4] {
    let (min, max) = bounds(points.clone());
    let centre: [f32; 3] = std::array::from_fn(|k| (min[k] + max[k]) / 2.0);
    [centre[0], centre[1], centre[2], reach(centre, points)]
}

fn put_floats(e: &mut Rsc5Editor, at: u64, values: &[f32]) -> Result<(), ResourceError> {
    for (k, v) in values.iter().enumerate() {
        e.resource.bytes_mut(at + k as u64 * 4, 4)?.copy_from_slice(&v.to_le_bytes());
    }
    Ok(())
}

/// The box, centre and radius of a drawable: around the vertices as they are
/// stored, rigid pieces in their own space (as the game has it). Meshes with the same box as the
/// old ones keep them; where the old box was larger than its meshes (room for
/// animations), the new one is by as much.
fn write_bounds(
    e: &mut Rsc5Editor,
    template: &Resource,
    root: u64,
    originals: &[Original],
    meshes: &[Vec<[f32; 3]>],
) -> Result<(), ResourceError> {
    let old_points = || originals.iter().filter(|o| o.level == 0).flat_map(|o| &o.positions);
    let new_points = || meshes.iter().flatten();
    let (old, new) = (bounds(old_points()), bounds(new_points()));
    if old == new {
        return Ok(());
    }
    let stored: ([f32; 3], [f32; 3]) =
        (crate::drawable::floats(template, root + 0x20)?, crate::drawable::floats(template, root + 0x30)?);
    let old_centre: [f32; 3] = crate::drawable::floats(template, root + 0x10)?;
    let [old_radius] = crate::drawable::floats(template, root + 0x70)?;
    let min: [f32; 3] = std::array::from_fn(|k| new.0[k] - (old.0[k] - stored.0[k]).max(0.0));
    let max: [f32; 3] = std::array::from_fn(|k| new.1[k] + (stored.1[k] - old.1[k]).max(0.0));
    let centre: [f32; 3] = std::array::from_fn(|k| (min[k] + max[k]) / 2.0);
    let room = (old_radius - reach(old_centre, old_points())).max(0.0);
    put_floats(e, root + 0x10, &centre)?;
    put_floats(e, root + 0x20, &min)?;
    put_floats(e, root + 0x30, &max)?;
    put_floats(e, root + 0x70, &[reach(centre, new_points()) + room])
}

/// Makes the sphere around all pieces of a fragment large enough for `meshes`.
fn widen_fragment(e: &mut Rsc5Editor, meshes: &[NewMesh], transform: &Mat4) -> Result<(), ResourceError> {
    let centre: [f32; 3] = crate::drawable::floats(&e.resource, Resource::ROOT + 0x10)?;
    let [radius] = crate::drawable::floats(&e.resource, Resource::ROOT + 0x1C)?;
    let points: Vec<[f32; 3]> =
        meshes.iter().flat_map(|m| &m.positions).map(|p| math::transform_point(transform, *p)).collect();
    let needed = reach(centre, points.iter());
    if needed > radius * 1.001 { put_floats(e, Resource::ROOT + 0x1C, &[needed]) } else { Ok(()) }
}

#[cfg(test)]
mod tests;
