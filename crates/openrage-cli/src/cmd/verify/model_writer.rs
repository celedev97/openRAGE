//! `openrage verify --models --rebuild`: the model writer checked against the game's models.

use super::*;
use rage_formats::{drawable, ydr_write};
use ydr_write::Place;

/// Writes every GTA V `.ydr`, `.yft` (the body and the children's own
/// models: wheels) and `.ydd` (every drawable) anew with its own meshes
/// (through the model writer) and compares what the reader gets back.
/// Skinned meshes keep the bones and weights of every vertex.
pub(crate) fn cmd_verify_model_writer(game_dir: &Path, within: &str, keys: Option<Arc<GtaVKeys>>) -> Result<()> {
    let starts = archive_roots(game_dir, within, keys)?;
    let started = Instant::now();
    let (t, errors) = check_entries(
        &starts,
        |e| has_extension(&e.name, &MODEL_EXTENSIONS),
        |a, id, p, counts: &mut WriterCounts| {
            let name = a.entry(id).name.to_ascii_lowercase();
            counts.seen += 1;
            match a.read_resource(id).map_err(anyhow::Error::from).and_then(|r| check_model_writer(&r, &name)) {
                Ok((0, _, _)) => {}
                Ok((_, c, e)) => {
                    counts.written += 1;
                    counts.children += c;
                    counts.entries += e;
                }
                Err(e) => counts.errors.push(format!("{p}: {e:#}")),
            }
        },
    );
    outln!(
        "{} models, {} written anew and read back identically ({} fragment child models, {} dictionary drawables among them), {} errors ({:.1}s)",
        t.seen,
        t.written,
        t.children,
        t.entries,
        errors.len(),
        started.elapsed().as_secs_f32()
    );
    list_failures(&errors, "models")
}

check_stats! {
    WriterCounts {
        seen: usize,
        written: usize,
        children: usize,
        entries: usize,
    }
}

/// Places written (0: nothing to write) and child models / dictionary drawables among them.
type Written = (usize, usize, usize);

/// The places of a model with the meshes to write back into them.
type ChosenPlaces = Vec<(Place, Vec<ydr_write::NewMesh>)>;

/// The texture each material copy gets: 2×2 pixels, RGBA.
const CHECK_TEXTURE_SIDE: u32 = 2;
const CHECK_TEXTURE_RGBA: [u8; 16] = [200; 16];

fn check_model_writer(res: &rage_resource::Resource, name: &str) -> Result<Written> {
    let chosen = chosen_places(res, name)?;
    if chosen.is_empty() {
        return Ok((0, 0, 0));
    }
    check_meshes_written(res, name, &chosen)?;
    let children = chosen.iter().filter(|(p, _)| matches!(p, Place::Child(_))).count();
    let entries = chosen.iter().filter(|(p, _)| matches!(p, Place::Entry(_))).count();
    let written = (chosen.len(), children, entries);
    check_materials_written(res, &chosen)?;
    Ok(written)
}

fn chosen_places(res: &rage_resource::Resource, name: &str) -> Result<ChosenPlaces> {
    let places: Vec<Place> = if name.ends_with(".ydd") {
        (0..ydr_write::entry_hashes(res)?.len()).map(Place::Entry).collect()
    } else {
        std::iter::once(Place::Main).chain((0..ydr_write::child_models(res).len()).map(Place::Child)).collect()
    };
    let mut chosen = ChosenPlaces::new();
    for place in places {
        let meshes = usable_meshes(res, place)?;
        if !meshes.is_empty() {
            chosen.push((place, meshes));
        }
    }
    Ok(chosen)
}

/// The meshes of a place the model writer can take, as new meshes.
fn usable_meshes(res: &rage_resource::Resource, place: Place) -> Result<Vec<ydr_write::NewMesh>> {
    let before = ydr_write::read_at(res, place)?;
    let usable = ydr_write::usable_shaders_at(res, place).with_context(|| format!("{place:?}"))?;
    let skinned = ydr_write::is_skinned_at(res, place)?;
    Ok(before
        .meshes
        .iter()
        .filter(|m| usable.contains(&m.shader) && !m.indices.is_empty() && m.bone_indices.is_empty() != skinned)
        .map(new_mesh)
        .collect())
}

fn new_mesh(m: &drawable::Mesh) -> ydr_write::NewMesh {
    // Vertices on one bone each (vehicles) as the OBJ import gives them;
    // blended ones (peds) with all their bones and weights.
    let (bones, blend) = if m.bone_indices.is_empty() {
        (Vec::new(), Vec::new())
    } else if single_bone(m) {
        (main_bones(m), Vec::new())
    } else {
        let blend = m
            .bone_indices
            .iter()
            .zip(&m.bone_weights)
            .map(|(b, w)| ydr_write::Blend { bones: *b, weights: *w })
            .collect();
        (Vec::new(), blend)
    };
    ydr_write::NewMesh {
        shader: m.shader,
        positions: m.positions.clone(),
        normals: m.normals.clone(),
        uvs: m.uvs.clone(),
        colors: m.colors.clone(),
        indices: m.indices.clone(),
        bones,
        blend,
        ..Default::default()
    }
}

/// The bone with the most weight, per vertex.
fn main_bones(m: &drawable::Mesh) -> Vec<u16> {
    m.bone_indices
        .iter()
        .zip(&m.bone_weights)
        .map(|(b, w)| b[(0..4).fold(0, |k, i| if w[i] > w[k] { i } else { k })])
        .collect()
}

fn single_bone(m: &drawable::Mesh) -> bool {
    m.bone_weights.iter().all(|w| w.iter().filter(|&&x| x > 0.0).count() == 1)
}

fn weight_byte(w: f32) -> u8 {
    (w * 255.0).round() as u8
}

/// Writes the chosen meshes anew and compares what the reader gets back.
fn check_meshes_written(res: &rage_resource::Resource, name: &str, chosen: &ChosenPlaces) -> Result<()> {
    let lods: Vec<[&[ydr_write::NewMesh]; 1]> = chosen.iter().map(|(_, m)| [m.as_slice()]).collect();
    let parts: Vec<ydr_write::Part> = chosen
        .iter()
        .zip(&lods)
        .map(|((place, _), l)| ydr_write::Part { place: *place, lods: l, materials: None, distances: None })
        .collect();
    let file = ydr_write::replace_parts(res, &parts, None)?;
    let after_res = rage_resource::Resource::from_rsc7(&file)?;
    // What the game gets reads back as a whole.
    if name.ends_with(".ydd") {
        drawable::parse_ydd(&after_res)?;
    } else {
        ydr_write::read_back(&file)?;
    }
    compare_written(&after_res, chosen)
}

fn compare_written(after_res: &rage_resource::Resource, chosen: &ChosenPlaces) -> Result<()> {
    for (place, meshes) in chosen {
        let after = ydr_write::read_at(after_res, *place)?;
        if after.meshes.len() != meshes.len() {
            bail!("{place:?}: {} meshes written, {} read back", meshes.len(), after.meshes.len());
        }
        for (i, (a, m)) in after.meshes.iter().zip(meshes).enumerate() {
            compare_written_mesh(*place, i, a, m)?;
        }
    }
    Ok(())
}

/// Bit for bit: some of the game's vertices hold NaN, which never equals itself.
fn same_bits(x: &[f32], y: &[f32]) -> bool {
    x.len() == y.len() && x.iter().zip(y).all(|(p, q)| p.to_bits() == q.to_bits())
}

fn normals_close(x: &[[f32; 3]], y: &[[f32; 3]]) -> bool {
    x.len() == y.len() && x.iter().zip(y).all(|(p, q)| (0..3).all(|k| (p[k] - q[k]).abs() < 0.01))
}

fn compare_written_mesh(place: Place, i: usize, a: &drawable::Mesh, m: &ydr_write::NewMesh) -> Result<()> {
    if !same_bits(a.positions.as_flattened(), m.positions.as_flattened())
        || a.indices != m.indices
        || a.shader != m.shader
    {
        bail!("{place:?} mesh {i}: geometry differs after writing");
    }
    if !m.uvs.is_empty() && !same_bits(a.uvs.as_flattened(), m.uvs.as_flattened()) {
        bail!("{place:?} mesh {i}: texture coordinates differ after writing");
    }
    if !m.normals.is_empty() && !normals_close(&a.normals, &m.normals) {
        bail!("{place:?} mesh {i}: normals differ after writing");
    }
    compare_written_skin(place, i, a, m)
}

fn compare_written_skin(place: Place, i: usize, a: &drawable::Mesh, m: &ydr_write::NewMesh) -> Result<()> {
    if !m.colors.is_empty() && a.colors.first() != m.colors.first() {
        bail!("{place:?} mesh {i}: colours differ after writing");
    }
    if m.blend.is_empty() {
        if main_bones(a) != m.bones {
            bail!("{place:?} mesh {i}: vertices move with other bones after writing");
        }
    } else {
        let got = a.bone_indices.iter().zip(&a.bone_weights).map(|(b, w)| (*b, w.map(weight_byte)));
        if got.ne(m.blend.iter().map(|bl| (bl.bones, bl.weights.map(weight_byte)))) {
            bail!("{place:?} mesh {i}: bones or weights differ after writing");
        }
    }
    Ok(())
}

/// A fragment child's shaders are its body's.
fn material_owner(p: Place) -> Place {
    if matches!(p, Place::Child(_)) { Place::Main } else { p }
}

/// Materials: a shader copy per mesh shader, with a texture where the
/// place's shader group has an embedded dictionary to put it in.
/// (A model with an empty embedded dictionary borrows the structure from another one when
/// importing; here only models with embedded textures get one.)
fn check_materials_written(res: &rage_resource::Resource, chosen: &ChosenPlaces) -> Result<()> {
    let mut materials: Vec<Vec<ydr_write::NewMaterial>> = Vec::new();
    let mut with_materials = Vec::new();
    for (place, meshes) in chosen {
        let embedded =
            ydr_write::read_at(res, material_owner(*place))?.textures.is_some_and(|t| !t.textures.is_empty());
        let (mats, meshes) = material_copies(embedded, meshes)?;
        materials.push(mats);
        with_materials.push(meshes);
    }
    let lods: Vec<[&[ydr_write::NewMesh]; 1]> = with_materials.iter().map(|m| [m.as_slice()]).collect();
    let parts: Vec<ydr_write::Part> = chosen
        .iter()
        .zip(&lods)
        .zip(&materials)
        .map(|(((place, _), l), mats)| ydr_write::Part {
            place: *place,
            lods: l,
            materials: Some(mats),
            distances: None,
        })
        .collect();
    let file = match ydr_write::replace_parts(res, &parts, None) {
        Ok(f) => f,
        // Shaders without a colour slot cannot take a texture: fine, skip that part.
        Err(e) if e.to_string().contains("colour") => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    let after_res = rage_resource::Resource::from_rsc7(&file)?;
    check_material_copies(res, &after_res, chosen, &materials, &with_materials)
}

/// The meshes with their shaders renumbered to a new material per shader.
fn material_copies(
    embedded: bool,
    meshes: &[ydr_write::NewMesh],
) -> Result<(Vec<ydr_write::NewMaterial>, Vec<ydr_write::NewMesh>)> {
    let mut mats: Vec<ydr_write::NewMaterial> = Vec::new();
    let mut meshes = meshes.to_vec();
    for m in &mut meshes {
        let k = match mats.iter().position(|mat| mat.shader == m.shader) {
            Some(k) => k,
            None => {
                let texture = embedded
                    .then(|| {
                        ydr_write::texture_from_rgba(
                            &format!("openrage_check_{}", mats.len()),
                            CHECK_TEXTURE_SIDE,
                            CHECK_TEXTURE_SIDE,
                            &CHECK_TEXTURE_RGBA,
                        )
                    })
                    .transpose()?;
                mats.push(ydr_write::NewMaterial { shader: m.shader, texture });
                mats.len() - 1
            }
        };
        m.shader = k as u16;
    }
    Ok((mats, meshes))
}

fn check_material_copies(
    res: &rage_resource::Resource,
    after_res: &rage_resource::Resource,
    chosen: &ChosenPlaces,
    materials: &[Vec<ydr_write::NewMaterial>],
    with_materials: &[Vec<ydr_write::NewMesh>],
) -> Result<()> {
    // Where each part's copies start: after the group's shaders and the copies of earlier parts.
    let mut next: Vec<(Place, usize)> = Vec::new();
    for (((place, _), mats), meshes) in chosen.iter().zip(materials).zip(with_materials) {
        let o = material_owner(*place);
        let start = claim_copies(&mut next, res, o, mats.len())?;
        let group = ydr_write::read_at(after_res, o)?;
        check_shader_copies(*place, &group, mats, start)?;
        let after = ydr_write::read_at(after_res, *place)?;
        if after.meshes.iter().map(|m| m.shader as usize).ne(meshes.iter().map(|m| start + m.shader as usize)) {
            bail!("{place:?} materials: meshes do not use their shader copies");
        }
    }
    for (o, n) in &next {
        let got = ydr_write::read_at(after_res, *o)?.shaders.len();
        if got != *n {
            bail!("{o:?} materials: {got} shaders, expected {n}");
        }
    }
    Ok(())
}

/// Reserves `count` shader copies in the group of `o`; returns where they start.
fn claim_copies(
    next: &mut Vec<(Place, usize)>,
    res: &rage_resource::Resource,
    o: Place,
    count: usize,
) -> Result<usize> {
    let first = match next.iter_mut().find(|(p, _)| *p == o) {
        Some((_, n)) => n,
        None => {
            next.push((o, ydr_write::read_at(res, o)?.shaders.len()));
            &mut next.last_mut().expect("pushed").1
        }
    };
    let start = *first;
    *first += count;
    Ok(start)
}

fn check_shader_copies(
    place: Place,
    group: &drawable::Drawable,
    mats: &[ydr_write::NewMaterial],
    start: usize,
) -> Result<()> {
    for (k, mat) in mats.iter().enumerate() {
        let Some(shader) = group.shaders.get(start + k) else {
            bail!("{place:?} materials: {} shaders, copy {} missing", group.shaders.len(), start + k);
        };
        let Some(t) = &mat.texture else { continue };
        if !shader.textures.contains(&t.name) {
            bail!("{place:?} material {k}: its shader does not use {}", t.name);
        }
        let found = group.textures.as_ref().and_then(|d| d.textures.iter().find(|x| x.name == t.name));
        if found.and_then(|x| x.to_rgba()).as_deref() != Some(&CHECK_TEXTURE_RGBA[..]) {
            bail!("{place:?} material {k}: texture {} not embedded intact", t.name);
        }
    }
    Ok(())
}
