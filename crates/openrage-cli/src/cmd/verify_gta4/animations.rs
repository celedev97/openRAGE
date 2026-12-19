//! `openrage verify --animations --rebuild` for GTA IV: the writer of `.wad` files.

use super::*;
use rage_formats::{wad, wad_write};

check_stats! {
    WrittenWads {
        files: usize,
        animations: usize,
        tracks: usize,
        values: usize,
    }
}

/// Every value the viewer sees.
fn viewed(res: &rage_resource::Resource) -> Result<Vec<f32>> {
    let dictionary = wad::parse_wad(res)?;
    let mut out = Vec::new();
    for a in &dictionary.animations {
        for t in 0..a.tracks.len() {
            out.extend((0..a.frames).flat_map(|f| a.value(t, f as f32).unwrap_or_default()));
        }
    }
    Ok(out)
}

/// Whether the viewer sees the same. It normalises rotations stored as four
/// numbers, but not those stored as a whole, which rounds differently.
fn looks_same(a: &[f32], b: &[f32]) -> bool {
    let same = |(x, y): (&f32, &f32)| x.to_bits() == y.to_bits() || (x - y).abs() <= 1e-5 * x.abs().max(1.0);
    a.len() == b.len() && a.iter().zip(b).all(same)
}

fn check_written(a: &Gta4Archive, id: Gta4EntryId, p: &str, s: &mut WrittenWads) {
    s.files += 1;
    let checked = a.read(id).map_err(anyhow::Error::from).and_then(|data| {
        let (_, flags) = rage_resource::rsc5_header(&data).context("no RSC5 header")?;
        let res = rage_resource::Resource::from_rsc5(&data)?;
        let (checked, anew) = wad_write::check(&res, flags)?;
        if !looks_same(&viewed(&res)?, &viewed(&rage_resource::Resource::from_rsc5(&anew)?)?) {
            bail!("the viewer shows other values after writing");
        }
        Ok(checked)
    });
    match checked {
        Ok(c) => {
            s.animations += c.animations;
            s.tracks += c.tracks;
            s.values += c.values;
        }
        Err(e) => s.errors.push(format!("{p}: {e:#}")),
    }
}

/// Writes every GTA IV animation dictionary anew and compares what it says.
pub(crate) fn cmd_verify_gta4_animations_rebuild(game_dir: &Path, within: &str) -> Result<()> {
    let (starts, open_errors) = gta4_starts(game_dir, within)?;
    let started = Instant::now();
    let wanted = |a: &Gta4Archive, id| a.entry(id).name.to_ascii_lowercase().ends_with(".wad");
    let (t, errors) = check_gta4_entries(&starts, open_errors, wanted, check_written);
    print_failures(&errors, 50);
    outln!(
        "{} animation dictionaries written and read back the same: {} animations, {} tracks, {} values, {} errors ({:.1}s)",
        t.files,
        t.animations,
        t.tracks,
        t.values,
        errors.len(),
        started.elapsed().as_secs_f32()
    );
    fail_on_errors(&errors)
}
