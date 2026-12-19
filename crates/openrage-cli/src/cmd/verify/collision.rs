//! `openrage verify --collisions --rebuild`: the collision writer checked against the game's collisions.

use super::*;
use rage_formats::drawable;

/// The triangles of a collision as a mesh to write: every triangle, also
/// of spheres, boxes and capsules (as the viewer builds them), with its
/// material type.
pub(crate) fn collision_mesh(d: &rage_formats::drawable::Drawable) -> rage_formats::ybn_write::CollisionMesh {
    let mut out = rage_formats::ybn_write::CollisionMesh::default();
    for m in &d.meshes {
        let material = d
            .shaders
            .get(m.shader as usize)
            .map_or(0, |s| s.name_hash.wrapping_sub(rage_formats::ybn::MATERIAL_BASE) as u8);
        let base = out.positions.len() as u32;
        out.positions.extend_from_slice(&m.positions);
        out.indices.extend(m.indices.iter().map(|i| i + base));
        out.materials.extend(std::iter::repeat_n(Some(material), m.indices.len() / 3));
    }
    out
}

check_stats! {
    /// Counts of one worker of `cmd_verify_collision_writer`.
    CollisionCounts {
        files: usize,
        /// Game hierarchies checked.
        hierarchies: usize,
        /// Collisions written anew and read back the same.
        written: usize,
        /// No triangle mesh to copy, or too large.
        skipped: usize,
    }
}

/// Collisions of boxes and spheres only borrow the structure of a triangle mesh.
type CollisionDonor<'a> = Option<(&'a rage_resource::Resource, bool)>;

/// How far the area per material may differ after the rewrite: relative, plus absolute.
const AREA_TOLERANCE_RELATIVE: f64 = 0.01;
const AREA_TOLERANCE_ABSOLUTE: f64 = 0.05;
/// The bounds may differ by this fraction of their extent, plus a minimum.
const BOUNDS_SLACK_DIVISOR: f32 = 30000.0;
const BOUNDS_SLACK_MINIMUM: f32 = 1e-3;

fn triangle_area(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> f64 {
    let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
    let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
    0.5 * ((n[0] * n[0] + n[1] * n[1] + n[2] * n[2]) as f64).sqrt()
}

/// Per material type: triangles and area.
/// Triangles that lie on the coarser vertex grid of the one new bound can collapse
/// (slivers), so triangles may get fewer, never more; the area stays.
fn material_totals(d: &drawable::Drawable) -> std::collections::BTreeMap<u32, (usize, f64)> {
    let mut t = std::collections::BTreeMap::new();
    for m in &d.meshes {
        let e = t.entry(d.shaders[m.shader as usize].name_hash).or_insert((0usize, 0f64));
        for c in m.indices.as_chunks::<3>().0 {
            let [a, b, c] = c.map(|i| m.positions[i as usize]);
            e.0 += 1;
            e.1 += triangle_area(a, b, c);
        }
    }
    t
}

fn compare_materials(before: &drawable::Drawable, after: &drawable::Drawable) -> Result<()> {
    let (x, y) = (material_totals(before), material_totals(after));
    if x.len() != y.len() {
        bail!("materials {:?} written as {:?}", x.keys().collect::<Vec<_>>(), y.keys().collect::<Vec<_>>());
    }
    for ((m, a), (n, b)) in x.iter().zip(&y) {
        if m != n || b.0 > a.0 || (a.1 - b.1).abs() > AREA_TOLERANCE_RELATIVE * a.1 + AREA_TOLERANCE_ABSOLUTE {
            bail!("material {m:x}: {} triangles, area {:.2} written as {} triangles, area {:.2}", a.0, a.1, b.0, b.1);
        }
    }
    Ok(())
}

fn compare_collisions(before: &drawable::Drawable, after: &drawable::Drawable) -> Result<()> {
    compare_materials(before, after)?;
    let slack: Vec<f32> = (0..3)
        .map(|k| (before.bounds_max[k] - before.bounds_min[k]) / BOUNDS_SLACK_DIVISOR + BOUNDS_SLACK_MINIMUM)
        .collect();
    if (0..3).any(|k| {
        (before.bounds_min[k] - after.bounds_min[k]).abs() > slack[k]
            || (before.bounds_max[k] - after.bounds_max[k]).abs() > slack[k]
    }) {
        bail!(
            "box {:?}..{:?} written as {:?}..{:?}",
            before.bounds_min,
            before.bounds_max,
            after.bounds_min,
            after.bounds_max
        );
    }
    Ok(())
}

/// Writes the collision of `res` anew from `mesh`; returns the written resource and its collision root.
fn rewrite_collision(
    res: &rage_resource::Resource,
    ydr: bool,
    mesh: &rage_formats::ybn_write::CollisionMesh,
    donor: CollisionDonor,
) -> Result<(rage_resource::Resource, u64)> {
    use rage_formats::ybn_write;
    let file = ybn_write::replace_collision(res, ydr, mesh, donor)?;
    let back = rage_resource::Resource::from_rsc7(&file)?;
    let at = ybn_write::collision_of(&back, ydr)?;
    for b in ybn_write::bvh_bounds(&back, at) {
        ybn_write::check_bvh(&back, b).context("the written hierarchy")?;
    }
    Ok((back, at))
}

/// Checks the game's own hierarchies of the collision at `root`.
fn check_game_hierarchies(res: &rage_resource::Resource, root: u64, c: &mut CollisionCounts) -> Result<()> {
    use rage_formats::ybn_write;
    for b in ybn_write::bvh_bounds(res, root) {
        ybn_write::check_bvh(res, b).context("the game's own hierarchy")?;
        c.hierarchies += 1;
    }
    Ok(())
}

/// Checks the game's own hierarchies of a collision and reads it.
fn game_collision(res: &rage_resource::Resource, ydr: bool, c: &mut CollisionCounts) -> Result<drawable::Drawable> {
    use rage_formats::{ybn, ybn_write};
    let root = ybn_write::collision_of(res, ydr)?;
    check_game_hierarchies(res, root, c)?;
    Ok(ybn::parse_at(res, root)?.0)
}

/// Writes the collision anew from `mesh` and compares what the reader gets back.
fn check_written(
    res: &rage_resource::Resource,
    ydr: bool,
    before: &drawable::Drawable,
    mesh: &rage_formats::ybn_write::CollisionMesh,
    donor: CollisionDonor,
) -> Result<()> {
    let (back, at) = rewrite_collision(res, ydr, mesh, donor)?;
    let (after, _) = rage_formats::ybn::parse_at(&back, at)?;
    compare_collisions(before, &after)?;
    if ydr {
        let (a, b) = (drawable::parse_ydr(res)?, drawable::parse_ydr(&back)?);
        if a.meshes.len() != b.meshes.len() {
            bail!("the drawable's meshes changed");
        }
    }
    Ok(())
}

fn check_collision(
    res: &rage_resource::Resource,
    ydr: bool,
    donor: CollisionDonor,
    c: &mut CollisionCounts,
) -> Result<()> {
    let before = game_collision(res, ydr, c)?;
    let mesh = collision_mesh(&before);
    if mesh.indices.len() / 3 > rage_formats::ybn_write::MAX_TRIANGLES || mesh.indices.is_empty() {
        c.skipped += 1;
        return Ok(());
    }
    check_written(res, ydr, &before, &mesh, donor)?;
    c.written += 1;
    Ok(())
}

/// Checks the game's collision hierarchies against the writer's reading of
/// them, then writes every GTA V `.ybn` and drawable collision anew from
/// its own triangles (`ybn_write`) and compares what the reader gets back.
pub(crate) fn cmd_verify_collision_writer(game_dir: &Path, within: &str, keys: Option<Arc<GtaVKeys>>) -> Result<()> {
    let starts = archive_roots(game_dir, within, keys.clone())?;
    let started = Instant::now();
    let donor = openrage_app::obj::find_collision_donor(game_dir, within, keys.clone());
    let donor = donor.as_ref().map(|(r, y)| (r, *y));
    let (t, errors): (CollisionCounts, _) = check_entries(
        &starts,
        |e| has_extension(&e.name, &[".ydr", ".ybn"]),
        |a, id, p, c| check_collision_entry(a, id, p, donor, c),
    );
    outln!(
        "{} collisions ({} game hierarchies as expected), {} written anew and read back the same, {} skipped (no triangles, or over {}), {} errors ({:.1}s)",
        t.files,
        t.hierarchies,
        t.written,
        t.skipped,
        rage_formats::ybn_write::MAX_TRIANGLES,
        errors.len(),
        started.elapsed().as_secs_f32()
    );
    list_failures(&errors, "collisions")
}

/// A `.ybn`, or a drawable with a collision of its own: written anew and compared.
fn check_collision_entry(a: &Rpf7, id: EntryId, p: &str, donor: CollisionDonor, c: &mut CollisionCounts) {
    let ydr = a.entry(id).name.to_ascii_lowercase().ends_with(".ydr");
    let Ok(res) = a.read_resource(id) else { return };
    if ydr && rage_formats::ybn_write::collision_of(&res, true).is_err() {
        return;
    }
    c.files += 1;
    if let Err(e) = check_collision(&res, ydr, donor, c) {
        c.errors.push(format!("{p}: {e:#}"));
    }
}
