//! Writing every GTA IV collision with its own triangles and comparing.

use super::*;
use rage_formats::wbn_write::{self as w, Checked, Which};

check_stats! {
    CollisionRebuildStats {
        files: usize,
        collisions: usize,
        refused: usize,
        checked: Checked,
        shapes: usize,
        shapes_refused: usize,
        shapes_checked: Checked,
    }
}

fn check(a: &Gta4Archive, id: Gta4EntryId, p: &str, s: &mut CollisionRebuildStats) {
    let lower = a.entry(id).name.to_ascii_lowercase();
    let (dictionary, fragment) = (lower.ends_with(".wbd"), lower.ends_with(".wft"));
    if !(dictionary || fragment || lower.ends_with(".wbn")) || a.entry(id).resource_type().is_none() {
        return;
    }
    s.files += 1;
    let read = || -> Result<_> {
        let raw = a.read(id)?;
        let (_, flags) = rage_resource::rsc5_header(&raw).context("not a resource")?;
        let r = rage_resource::Resource::from_rsc5(&raw)?;
        let count = if dictionary { w::entry_hashes(&r)?.len() } else { 1 };
        Ok((r, flags, count))
    };
    let (r, flags, count) = match read() {
        Ok(x) => x,
        Err(err) => return s.errors.push(format!("{p}: {err:#}")),
    };
    if fragment {
        return check_fragment(&r, flags, p, s);
    }
    for i in 0..count {
        let which = if dictionary { Which::Entry(i) } else { Which::File };
        if w::can_replace(&r, which) {
            match w::check_bound(&r, flags, which) {
                Ok(Some(c)) => {
                    s.collisions += 1;
                    s.checked += c;
                }
                Ok(None) => s.refused += 1,
                Err(err) => s.errors.push(format!("{p}: {which:?}: {err}")),
            }
        } else if dictionary {
            match w::check_shapes(&r, flags, i) {
                Ok(Some(c)) => {
                    s.shapes += 1;
                    s.shapes_checked += c;
                }
                Ok(None) => s.shapes_refused += 1,
                Err(err) => s.errors.push(format!("{p}: {which:?}: {err}")),
            }
        } else {
            s.refused += 1;
        }
    }
}

fn check_fragment(r: &rage_resource::Resource, flags: u32, p: &str, s: &mut CollisionRebuildStats) {
    // Most fragments of the cutscenes have no collision.
    if rage_formats::wdr::fragment_bound(r).is_none() {
        return;
    }
    match w::check_fragment(r, flags) {
        Ok((c, left_out)) => {
            s.shapes += c.bounds;
            s.shapes_refused += left_out;
            s.shapes_checked += c;
        }
        Err(err) => s.errors.push(format!("{p}: {err}")),
    }
}

/// Writes every collision of the GTA IV files `.wbn`, `.wbd` and `.wft` anew
/// in memory and checks that it reads back the same.
pub(crate) fn cmd_verify_gta4_collisions_rebuild(game_dir: &Path, within: &str) -> Result<()> {
    let (starts, open_errors) = gta4_starts(game_dir, within)?;
    let started = Instant::now();
    let (t, errors) = check_gta4_entries(&starts, open_errors, not_dir, check);
    print_failures(&errors, 50);
    outln!("{} files with collisions, {} errors ({:.1}s)", t.files, errors.len(), started.elapsed().as_secs_f32());
    outln!("written and read back the same:");
    let line = |what: &str, count: usize, c: &Checked, refused: usize| {
        outln!(
            "  {what}: {count} ({} bounds, {} triangles), {refused} not; {} triangles got other material flags, {} \
             without a surface were left out",
            c.bounds,
            c.triangles,
            c.flags,
            c.empty
        );
    };
    line("areas and fixed things", t.collisions, &t.checked, t.refused);
    line("things that move and parts of fragments", t.shapes, &t.shapes_checked, t.shapes_refused);
    fail_on_errors(&errors)
}
