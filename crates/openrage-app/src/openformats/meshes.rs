//! The detail levels of openFormats files as meshes for the model writer:
//! every model of a level stays a model on its bone, and every vertex
//! component the template's shaders have keeps its values.

use super::*;

pub(super) fn same_geometry(a: &OfGeometry, b: &OfGeometry) -> bool {
    a.shader == b.shader
        && a.decl == b.decl
        && a.indices == b.indices
        && a.attributes.len() == b.attributes.len()
        && a.attributes.iter().zip(&b.attributes).all(|((ka, va), (kb, vb))| {
            ka == kb && va.len() == vb.len() && va.iter().flatten().zip(vb.iter().flatten()).all(|(x, y)| close(*x, *y))
        })
}

/// Whether the files' models are the game file's.
pub(super) fn same_meshes(a: &OfDrawable, b: &OfDrawable) -> bool {
    a.lods.iter().zip(&b.lods).all(|(la, lb)| {
        la.models.len() == lb.models.len()
            && la.models.iter().zip(&lb.models).all(|(ma, mb)| {
                (ma.bone, ma.skinned, ma.bone_count, ma.mask) == (mb.bone, mb.skinned, mb.bone_count, mb.mask)
                    && ma.geometries.len() == mb.geometries.len()
                    && ma.geometries.iter().zip(&mb.geometries).all(|(x, y)| same_geometry(x, y))
            })
    })
}

/// Whether the files' detail levels (models and distances) are the game file's.
pub(super) fn same_levels(a: &OfDrawable, b: &OfDrawable) -> bool {
    same_meshes(a, b) && a.lods.iter().zip(&b.lods).all(|(x, y)| close(x.distance, y.distance))
}

/// The new detail levels of one drawable.
pub(super) struct PlaceMeshes {
    levels: Vec<Vec<NewMesh>>,
    distances: [f32; 4],
}

/// What converting the files' geometries into meshes of the template needs.
pub(super) struct MeshCtx<'a> {
    /// The vertex layouts the template has: (shader, skinned, slots).
    pub(super) layouts: &'a [(u16, bool, Vec<usize>)],
    pub(super) world: &'a [math::Mat4],
    pub(super) shader_map: &'a [u16],
    pub(super) bone_map: &'a dyn Fn(usize) -> Option<usize>,
    /// The bone count a skinned model of the template has (that of the skeleton).
    pub(super) skinned_bones: u8,
}

/// The bone count the template's skinned models have: as the game's files
/// have it, the skeleton's (`bones`, when it has none yet).
pub(super) fn skinned_bone_count(tpl: &OfDrawable, bones: usize) -> u8 {
    let counts = tpl.lods.iter().flat_map(|l| &l.models).filter(|m| m.skinned).map(|m| m.bone_count);
    counts.max().unwrap_or(u8::try_from(bones).unwrap_or(u8::MAX))
}

/// Writes the new detail levels of the changed drawables onto the template.
pub(super) fn write_places(
    template: &Resource,
    changes: &[DrawableChange],
    notes: &mut Vec<String>,
) -> Result<Vec<u8>> {
    let meshes: Vec<(Place, &PlaceMeshes)> =
        changes.iter().filter_map(|c| c.meshes.as_ref().map(|m| (c.place, m))).collect();
    let levels: Vec<Vec<&[NewMesh]>> =
        meshes.iter().map(|(_, m)| m.levels.iter().map(Vec::as_slice).collect()).collect();
    let parts: Vec<ydr_write::Part> = meshes
        .iter()
        .zip(&levels)
        .map(|((place, m), lods)| ydr_write::Part {
            place: *place,
            lods,
            materials: None,
            distances: Some(m.distances),
        })
        .collect();
    let file = ydr_write::replace_parts(template, &parts, None)?;
    for (_, m) in &meshes {
        let vertices: usize = m.levels.iter().flatten().map(|m| m.positions.len()).sum();
        notes.push(format!("meshes written: {} detail level(s), {vertices} vertices", m.levels.len()));
    }
    Ok(file)
}

/// The distance of a detail level that is not there.
const NO_LEVEL: f32 = 9998.0;

/// The files' detail levels as meshes for the drawable at `place`.
pub(super) fn place_meshes(
    template: &Resource,
    place: Place,
    tpl: &OfDrawable,
    d: &OfDrawable,
    shader_map: &[u16],
    bone_map: &dyn Fn(usize) -> Option<usize>,
    notes: &mut Vec<String>,
) -> Result<PlaceMeshes> {
    let layouts = ydr_write::vertex_layouts_at(template, place)?;
    let world = tpl.skeleton.as_ref().map(|s| skeleton(s).world_transforms()).unwrap_or_default();
    let skinned_bones = skinned_bone_count(tpl, world.len());
    let ctx = MeshCtx { layouts: &layouts, world: &world, shader_map, bone_map, skinned_bones };
    let mut levels: Vec<Vec<NewMesh>> = Vec::new();
    let filled = |l: &of::OfLod| !l.models.is_empty();
    let (Some(first), Some(last)) = (d.lods.iter().position(filled), d.lods.iter().rposition(filled)) else {
        bail!("the files have no meshes");
    };
    for lod in &d.lods[first..=last] {
        levels.push(lod_meshes(&ctx, lod, &tpl.lods[levels.len()], notes)?);
    }
    if first > 0 {
        notes.push("the empty detail levels in front were left out".into());
    }
    let distances = std::array::from_fn(|k| d.lods.get(first + k).map_or(NO_LEVEL, |l| l.distance));
    if tpl.lods.iter().zip(&d.lods).any(|(a, b)| !close(a.distance, b.distance))
        && place == Place::Main
        && ydr_write::is_fragment(template)
    {
        notes.push("the distances of the detail levels are kept from the game file".into());
    }
    Ok(PlaceMeshes { levels, distances })
}

/// The meshes of one detail level of the files (`old`: that of the game file).
pub(super) fn lod_meshes(
    ctx: &MeshCtx,
    lod: &of::OfLod,
    old: &of::OfLod,
    notes: &mut Vec<String>,
) -> Result<Vec<NewMesh>> {
    // The files have one mask for all models of a level.
    let old_mask = old.models.first().map(|m| m.mask);
    let mut meshes = Vec::new();
    for (index, m) in lod.models.iter().enumerate() {
        let (model, bone) = mesh_model(ctx, (index, m), old_mask, notes)?;
        let skinned = model.skinned;
        // A fixed model written as a skinned one: into model space.
        let to_model = (skinned && !m.skinned && bone != 0).then(|| ctx.world.get(bone)).flatten();
        for g in &m.geometries {
            let mut mesh = geometry_mesh(ctx, g, skinned, bone, to_model)?;
            mesh.model = Some(model);
            note_lost_components(ctx, &mesh, skinned, notes);
            meshes.extend(crate::obj::split(mesh));
        }
    }
    Ok(meshes)
}

/// How model `index` of a level is written, and the bone it is on.
fn mesh_model(
    ctx: &MeshCtx,
    (index, m): (usize, &of::OfModel),
    old_mask: Option<u8>,
    notes: &mut Vec<String>,
) -> Result<(MeshModel, usize)> {
    let bone = (ctx.bone_map)(m.bone as usize)
        .with_context(|| format!("model on bone {}, which the game file's skeleton does not have", m.bone))?;
    let skinned = skinned_as_written(ctx, m);
    if m.skinned && !skinned {
        note_once(notes, "skinned models became fixed ones: the shaders they use are only there for fixed models");
    }
    let model = MeshModel {
        index: index as u16,
        skinned,
        bone: if m.skinned { 0 } else { u8::try_from(bone).context("a model on a bone past 255")? },
        // Fixed models count no bones, skinned ones those of the skeleton.
        bone_count: match (skinned, m.skinned) {
            (true, false) => ctx.skinned_bones,
            (false, true) => 0,
            _ => m.bone_count,
        },
        render_mask: (old_mask != Some(m.mask)).then_some(m.mask),
    };
    Ok((model, bone))
}

fn note_once(notes: &mut Vec<String>, note: &str) {
    if !notes.iter().any(|n| n == note) {
        notes.push(note.to_owned());
    }
}

/// Whether a model is written skinned: as it is, unless the template has its
/// shaders only the other way.
fn skinned_as_written(ctx: &MeshCtx, m: &of::OfModel) -> bool {
    let all = |skinned: bool| {
        m.geometries.iter().all(|g| {
            let shader = ctx.shader_map.get(g.shader as usize);
            ctx.layouts.iter().any(|(s, k, _)| Some(s) == shader && *k == skinned)
        })
    };
    if !all(m.skinned) && all(!m.skinned) { !m.skinned } else { m.skinned }
}

/// Notes the vertex components of a mesh that no layout of its shader has.
fn note_lost_components(ctx: &MeshCtx, mesh: &NewMesh, skinned: bool, notes: &mut Vec<String>) {
    for (slot, _) in &mesh.components {
        let kept = ctx.layouts.iter().any(|(s, k, slots)| *s == mesh.shader && *k == skinned && slots.contains(slot));
        if !kept && let Some(c) = (0..16).find(|&c| ydr_write::vertex_slot(c) == *slot) {
            let what = match c {
                component::NORMAL => "normals".to_owned(),
                component::COLOUR0 | component::COLOUR1 => format!("colour {}", c - component::COLOUR0),
                component::TANGENT => "tangents".to_owned(),
                component::BINORMAL => "binormals".to_owned(),
                _ => format!("texture coordinates {}", c - component::TEXCOORD0),
            };
            note_once(notes, &format!("{what} are left out: shader {} takes none", mesh.shader));
        }
    }
}

/// A geometry of the files as a mesh of the template, on `bone`.
pub(super) fn geometry_mesh(
    ctx: &MeshCtx,
    g: &OfGeometry,
    skinned: bool,
    bone: usize,
    to_model: Option<&math::Mat4>,
) -> Result<NewMesh> {
    let shader = *ctx
        .shader_map
        .get(g.shader as usize)
        .with_context(|| format!("a geometry uses shader {}, which the files do not have", g.shader))?;
    let xyz = |c: usize| -> Vec<[f32; 3]> {
        g.attribute(c).map(|v| v.iter().map(|p| [p[0], p[1], p[2]]).collect()).unwrap_or_default()
    };
    let unit = |v: &[[f32; 4]]| -> Vec<[f32; 4]> { v.iter().map(|c| c.map(|x| x / 255.0)).collect() };
    let mut mesh = NewMesh {
        shader,
        positions: xyz(component::POSITION),
        normals: xyz(component::NORMAL),
        uvs: g.attribute(component::TEXCOORD0).map(|v| v.iter().map(|t| [t[0], t[1]]).collect()).unwrap_or_default(),
        colors: g.attribute(component::COLOUR0).map(unit).unwrap_or_default(),
        indices: g.indices.clone(),
        ..Default::default()
    };
    for (c, v) in &g.attributes {
        let values = match *c {
            component::POSITION | component::BLEND_WEIGHTS | component::BLEND_INDICES => continue,
            component::COLOUR0 | component::COLOUR1 => unit(v),
            _ => v.clone(),
        };
        mesh.components.push((ydr_write::vertex_slot(*c), values));
    }
    if let Some(t) = to_model {
        move_mesh(&mut mesh, t);
    }
    if skinned {
        skin_mesh(ctx.bone_map, g, bone, &mut mesh)?;
    }
    Ok(mesh)
}

/// Moves a mesh by `t`: its points and its directions.
fn move_mesh(mesh: &mut NewMesh, t: &math::Mat4) {
    mesh.positions.iter_mut().for_each(|p| *p = math::transform_point(t, *p));
    mesh.normals.iter_mut().for_each(|n| *n = math::transform_dir(t, *n));
    let directions = [component::NORMAL, component::TANGENT, component::BINORMAL].map(ydr_write::vertex_slot);
    for (_, values) in mesh.components.iter_mut().filter(|(slot, _)| directions.contains(slot)) {
        for v in values {
            let d = math::transform_dir(t, [v[0], v[1], v[2]]);
            *v = [d[0], d[1], d[2], v[3]];
        }
    }
}

/// Gives a mesh for a skinned template its bones and blend weights.
pub(super) fn skin_mesh(
    bone_map: &dyn Fn(usize) -> Option<usize>,
    g: &OfGeometry,
    bone: usize,
    mesh: &mut NewMesh,
) -> Result<()> {
    let blend_attributes = (g.attribute(component::BLEND_INDICES), g.attribute(component::BLEND_WEIGHTS));
    mesh.bones = match blend_attributes {
        (Some(idx), Some(w)) => idx
            .iter()
            .zip(w)
            .map(|(i, w)| {
                let k = (0..4).max_by(|&a, &b| w[a].total_cmp(&w[b])).unwrap_or(0);
                bone_map(i[k] as usize).map(|b| b as u16).with_context(|| {
                    format!("a vertex moves with bone {}, which the game file's skeleton does not have", i[k])
                })
            })
            .collect::<Result<_>>()?,
        _ => vec![bone as u16; mesh.positions.len()],
    };
    // All four bones with their weights (peds, clothing).
    if let (Some(idx), Some(w)) = blend_attributes {
        mesh.blend = idx.iter().zip(w).map(|(i, w)| vertex_blend(bone_map, i, w)).collect::<Result<_>>()?;
    }
    Ok(())
}

/// How far from 1 the weights of the game's vertices add up (they are bytes).
const WEIGHT_SUM_TOLERANCE: f32 = 0.013;

/// The four bones of a vertex with their weights, adding up to 1; those of
/// the game's own vertices, which only nearly do, stay as they are.
pub(super) fn vertex_blend(
    bone_map: &dyn Fn(usize) -> Option<usize>,
    i: &[f32; 4],
    w: &[f32; 4],
) -> Result<ydr_write::Blend> {
    let mut b = ydr_write::Blend::default();
    for k in 0..4 {
        b.weights[k] = w[k].max(0.0);
        // A bone without weight does not move the vertex: any will do.
        let bone = bone_map(i[k] as usize).or((b.weights[k] == 0.0).then_some(0));
        let bone = bone.with_context(|| {
            format!("a vertex is also moved by bone {}, which the game file's skeleton does not have", i[k])
        })?;
        b.bones[k] = bone as u16;
    }
    let sum: f32 = b.weights.iter().sum();
    if sum > 0.0 && (sum - 1.0).abs() > WEIGHT_SUM_TOLERANCE {
        b.weights.iter_mut().for_each(|x| *x /= sum);
    }
    Ok(b)
}
