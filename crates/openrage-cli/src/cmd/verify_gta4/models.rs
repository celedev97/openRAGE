//! Writing every GTA IV model with its own meshes and comparing.

use super::*;
use rage_formats::wdr_write::{Checked, check_place};
use rage_formats::ydr_write::Place;

check_stats! {
    RebuildStats {
        files: usize,
        drawables: usize,
        refused: usize,
        odd: usize,
        checked: Checked,
    }
}

/// Every place of a model meshes can go to.
fn places(r: &rage_resource::Resource, name: &str) -> Result<Vec<Place>> {
    use rage_formats::wdr_write as w;
    if name.ends_with(".wdd") {
        return Ok((0..w::entry_hashes(r)?.len()).map(Place::Entry).collect());
    }
    let children = (0..w::child_models(r).len()).map(Place::Child);
    Ok(std::iter::once(Place::Main).chain(children).collect())
}

fn check(a: &Gta4Archive, id: Gta4EntryId, p: &str, s: &mut RebuildStats) {
    let e = a.entry(id);
    let lower = e.name.to_ascii_lowercase();
    if ![".wdr", ".wdd", ".wft"].iter().any(|x| lower.ends_with(x)) || e.resource_type().is_none() {
        return;
    }
    s.files += 1;
    let read = || -> Result<_> {
        let raw = a.read(id)?;
        let (_, flags) = rage_resource::rsc5_header(&raw).context("not a resource")?;
        let r = rage_resource::Resource::from_rsc5(&raw)?;
        let places = places(&r, &lower)?;
        Ok((r, flags, places))
    };
    let (r, flags, places) = match read() {
        Ok(x) => x,
        Err(err) => return s.errors.push(format!("{p}: {err:#}")),
    };
    for place in places {
        match check_place(&r, flags, place) {
            Ok(c) => {
                s.drawables += usize::from(c.meshes > 0);
                s.checked += c;
            }
            // What the writer says it cannot do is no error, but counted.
            Err(err) if err.to_string().contains("cannot be written yet") => s.refused += 1,
            // Meshes of the game itself with a NaN normal or texture coordinate: not to be had from a new mesh.
            Err(err) if err.to_string().contains("not numbers") => s.odd += 1,
            Err(err) => s.errors.push(format!("{p}: {place:?}: {err}")),
        }
    }
}

/// Writes every GTA IV model (`.wdr`, `.wdd`, `.wft`) anew with its own
/// meshes in memory and checks that it reads back the same.
pub(crate) fn cmd_verify_gta4_models_rebuild(game_dir: &Path, within: &str) -> Result<()> {
    let (starts, open_errors) = gta4_starts(game_dir, within)?;
    let started = Instant::now();
    let (t, errors) = check_gta4_entries(&starts, open_errors, not_dir, check);
    print_failures(&errors, 50);
    outln!(
        "{} model files: {} drawables with {} meshes ({} vertices) written and read back the same, {} refused, \
         {} not compared (the game's values are not numbers), {} errors ({:.1}s)",
        t.files,
        t.drawables,
        t.checked.meshes,
        t.checked.vertices,
        t.refused,
        t.odd,
        errors.len(),
        started.elapsed().as_secs_f32()
    );
    outln!(
        "Vertices in another order, as an import has them: {} got another colour, tangent or further texture \
         coordinates than the original ({:.3} %)",
        t.checked.guessed,
        t.checked.guessed as f64 * 100.0 / t.checked.vertices.max(1) as f64
    );
    fail_on_errors(&errors)
}
