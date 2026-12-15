//! `replace-model` for Red Dead Redemption 2 collision files (`.ybn`), and the rewrite check of
//! `rpf8 --collisions --rebuild`.

use crate::*;

use rage_formats::ybn_write::{self, CollisionMesh};

use super::edit::ReplaceOptions;

/// The collision file at `node` as a resource, and its file (`RSC8` header and pages).
fn read_template(node: Node, vpath: &str) -> Result<(Vec<u8>, rage_resource::Resource)> {
    match node {
        Node::Rpf8File(rpf, i) => {
            let entry = rpf.entries().and_then(|e| e.get(i)).with_context(|| format!("{vpath} not found"))?;
            Ok((rpf.resource_file(entry)?, rpf.read_resource(entry)?))
        }
        Node::PlainFile(path) => {
            let file = fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
            let res = rage_rpf::rpf8::parse_resource_file(&file)
                .with_context(|| format!("{vpath} is not an RSC8 resource file"))?;
            Ok((file, res))
        }
        _ => bail!("{vpath} is not a file inside an archive"),
    }
}

/// Refuses what the Red Dead Redemption 2 collision writer cannot do.
fn check_options(o: &ReplaceOptions) -> Result<()> {
    if !o.lods.is_empty() || o.collision.is_some() || o.drawable.is_some() {
        bail!("--lod, --collision and --drawable do not apply to a collision file (.ybn)");
    }
    if o.mods {
        bail!(
            "--mods is not available for Red Dead Redemption 2 yet: write the file with --out and put it in lml/replace"
        );
    }
    Ok(())
}

/// The OBJ as a collision. Collision materials have no names for Red Dead Redemption 2 yet: an OBJ material named
/// by a number (`12`) gets that material type, others the original's first.
fn collision_of_obj(meshes: &[openrage_app::obj::ObjMesh]) -> CollisionMesh {
    let mut out = CollisionMesh::default();
    for m in meshes {
        let base = out.positions.len() as u32;
        out.positions.extend_from_slice(&m.positions);
        out.indices.extend(m.indices.iter().map(|i| i + base));
        let material = m.material.trim().parse::<u8>().ok();
        out.materials.extend(std::iter::repeat_n(material, m.indices.len() / 3));
    }
    out
}

/// A written collision, read back: its bounds checked as the game's own are.
fn verify_written(res: &rage_resource::Resource) -> Result<rage_formats::ybn::Stats> {
    for b in ybn_write::bvh_bounds_rdr2(res) {
        ybn_write::check_bvh_rdr2(res, b).context("the written collision")?;
    }
    let (_, stats) = rage_formats::ybn::parse_rdr2(res).context("the written collision does not read back")?;
    Ok(stats)
}

/// The donor: a loose RSC8 file, else a path in the game.
fn read_donor(game_dir: &Path, donor: &str, keys: Option<Arc<GtaVKeys>>) -> Result<rage_resource::Resource> {
    let loose = Path::new(donor);
    let node = if loose.is_file() {
        Node::PlainFile(loose.to_path_buf())
    } else {
        rage_mods::resolve(game_dir, donor, keys)?.0
    };
    let res = read_template(node, donor)?.1;
    if !ybn_write::can_donate_rdr2(&res) {
        bail!("{donor} has no triangle mesh collision to copy the structure from");
    }
    Ok(res)
}

pub(crate) fn replace_rdr2_collision(
    game_dir: &Path,
    node: Node,
    (vpath, obj): (&str, &Path),
    o: &ReplaceOptions,
    keys: Option<Arc<GtaVKeys>>,
) -> Result<()> {
    check_options(o)?;
    let donor = o.donor.map(|d| read_donor(game_dir, d, keys)).transpose()?;
    let Some(out) = o.out else { bail!("--out is needed") };
    let (file, template) = read_template(node, vpath)?;
    let text = fs::read_to_string(obj).with_context(|| format!("reading {}", obj.display()))?;
    let meshes = openrage_app::obj::read(&text).with_context(|| format!("reading {}", obj.display()))?;
    let written = ybn_write::replace_collision_rdr2(&template, &collision_of_obj(&meshes), donor.as_ref())?;
    let bytes = rage_rpf::rpf8::resource_file_with_pages(&file, &written).context("building the resource file")?;
    let back = rage_rpf::rpf8::parse_resource_file(&bytes).context("the written file does not read back")?;
    let stats = verify_written(&back)?;
    outln!("collision: {} triangles, {} vertices", stats.triangles, stats.vertices);
    fs::write(out, &bytes).with_context(|| format!("writing {}", out.display()))?;
    outln!("Saved {} ({})", out.display(), human(bytes.len() as u64));
    Ok(())
}

/// What the rewrite check made of a collision file.
pub(crate) enum Rewrite {
    /// Written anew from its own triangles, and read back the same.
    Same,
    /// Nothing to write from: no triangle mesh, primitives, or too many triangles or vertices.
    Skipped,
}

/// The triangles of a collision as the writer takes them (material types per triangle).
fn own_triangles(d: &rage_formats::drawable::Drawable) -> CollisionMesh {
    let mut out = CollisionMesh::default();
    for m in &d.meshes {
        let base = out.positions.len() as u32;
        out.positions.extend_from_slice(&m.positions);
        out.indices.extend(m.indices.iter().map(|i| i + base));
        let material = d.shaders[m.shader as usize].name_hash.wrapping_sub(rage_formats::ybn::MATERIAL_BASE);
        out.materials.extend(std::iter::repeat_n(u8::try_from(material).ok(), m.indices.len() / 3));
    }
    out
}

/// Checks the hierarchies of the file's own bounds, then writes the file anew from its own triangles.
pub(crate) fn rewrite_check(res: &rage_resource::Resource) -> Result<Rewrite, String> {
    let text = |e: rage_resource::ResourceError| e.to_string();
    for b in ybn_write::bvh_bounds_rdr2(res) {
        ybn_write::check_bvh_rdr2(res, b).map_err(text)?;
    }
    let (d, stats) = rage_formats::ybn::parse_rdr2(res).map_err(text)?;
    let too_big = stats.triangles.max(stats.vertices) > ybn_write::MAX_TRIANGLES;
    if stats.primitives > 0 || stats.triangles == 0 || too_big || !ybn_write::can_donate_rdr2(res) {
        return Ok(Rewrite::Skipped);
    }
    let written = ybn_write::replace_collision_rdr2(res, &own_triangles(&d), None).map_err(text)?;
    let back = verify_written(&written).map_err(|e| format!("{e:#}"))?;
    if back.triangles != stats.triangles {
        return Err(format!("{} triangles written, {} read back", stats.triangles, back.triangles));
    }
    Ok(Rewrite::Same)
}
