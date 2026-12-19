//! `openrage verify` for GTA IV.

use crate::*;
use rage_rpf::{Gta4Archive, Gta4EntryId};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

mod animations;
mod collisions;
mod cutscene;
mod models;
mod sounds;
mod text;
mod textures;

pub(crate) use animations::*;
pub(crate) use collisions::*;
pub(crate) use cutscene::*;
pub(crate) use models::*;
pub(crate) use sounds::*;
pub(crate) use text::*;
pub(crate) use textures::*;

/// Reads every entry of every GTA IV archive below `within` (or of the one
/// archive it names) and inflates every resource.
pub(crate) type Gta4Start = (String, Arc<rage_rpf::Gta4Archive>, rage_rpf::Gta4EntryId);

/// The GTA IV archives to process: the folder or archive `within` names, or
/// every archive below a real folder. Archives that fail to open are returned
/// as errors.
pub(crate) fn gta4_starts(game_dir: &Path, within: &str) -> Result<(Vec<Gta4Start>, Vec<String>)> {
    let mut open_errors = Vec::new();
    let starts: Vec<Gta4Start> = match vfs::resolve(game_dir, within, None)? {
        Node::Gta4Dir(a, id) => vec![(within.trim_end_matches('/').to_owned(), a, id)],
        Node::Dir(dir) => {
            let mut found = Vec::new();
            collect_archives(&dir, &["rpf", "img"], &mut found);
            found
                .into_iter()
                .filter(|p| Gta4Archive::file_is_gta4(p))
                .filter_map(|p| {
                    let rel = p.strip_prefix(game_dir).unwrap_or(&p).to_string_lossy().replace('\\', "/");
                    match Gta4Archive::open_default(&p) {
                        Ok(a) => Some((rel, Arc::new(a), Gta4Archive::ROOT)),
                        Err(e) => {
                            open_errors.push(format!("{rel}: {e}"));
                            None
                        }
                    }
                })
                .collect()
        }
        _ => bail!("{within} is not a folder or archive"),
    };
    Ok((starts, open_errors))
}

fn not_dir(a: &Gta4Archive, id: Gta4EntryId) -> bool {
    !a.entry(id).is_dir()
}

/// Runs `work` on every entry `wanted` accepts in the archives and merges the
/// stats; the errors, those of archives that did not open first, come sorted.
fn check_gta4_entries<S: CheckStats>(
    starts: &[Gta4Start],
    open_errors: Vec<String>,
    wanted: impl Fn(&Gta4Archive, Gta4EntryId) -> bool + Sync,
    work: impl Fn(&Gta4Archive, Gta4EntryId, &str, &mut S) + Sync,
) -> (S, Vec<String>) {
    merge_checked(for_each_gta4_entry_parallel(starts, false, wanted, work), open_errors)
}

/// Audio entries (RPF3), and those with a name instead of only a hash.
#[derive(Default)]
struct AudioNames {
    audio: AtomicUsize,
    named: AtomicUsize,
}

impl AudioNames {
    fn count(&self, a: &Gta4Archive, id: Gta4EntryId) {
        if let Some(hash) = a.audio_hash_of(id) {
            self.audio.fetch_add(1, Relaxed);
            if a.entry(id).name != format!("{hash:08x}") {
                self.named.fetch_add(1, Relaxed);
            }
        }
    }

    fn print(self) {
        let audio = self.audio.into_inner();
        if audio > 0 {
            outln!(
                "{} of {audio} audio entries named (from the game's audio configuration); the others show their hash",
                self.named.into_inner()
            );
        }
    }
}

/// Reads one entry: a resource inflated, a file's bytes; folders are skipped.
fn read_gta4_entry(a: &Gta4Archive, id: Gta4EntryId, p: &str, s: &mut VerifyStats) {
    let e = a.entry(id);
    let result = if e.is_dir() {
        return;
    } else if e.resource_type().is_some() {
        s.resources += 1;
        a.read_resource(id).map(|r| r.system.len() + r.graphics.len())
    } else {
        s.files += 1;
        a.read(id).map(|d| d.len())
    };
    match result {
        Ok(n) => s.bytes += n as u64,
        Err(err) => s.errors.push(format!("{p}: {err}")),
    }
}

pub(crate) fn cmd_verify_gta4(game_dir: &Path, within: &str) -> Result<()> {
    let (starts, open_errors) = gta4_starts(game_dir, within)?;
    let started = Instant::now();
    let names = AudioNames::default();
    let stats: Vec<VerifyStats> = for_each_gta4_entry_parallel(
        &starts,
        true,
        |_, _| true,
        |a, id, p, s| {
            names.count(a, id);
            read_gta4_entry(a, id, p, s);
        },
    );
    let archives = open_errors.len() + starts.len();
    let (mut total, errors) = merge_checked(stats, open_errors);
    total.archives += archives;
    print_failures(&errors, usize::MAX);
    names.print();
    print_verify_summary(&total, errors.len(), started);
    if !errors.is_empty() {
        bail!("verification found {} errors", errors.len());
    }
    Ok(())
}

check_stats! {
    ScoCounts {
        files: usize,
        instructions: usize,
    }
}

fn check_sco(a: &Gta4Archive, id: Gta4EntryId, p: &str, c: &mut ScoCounts) {
    c.files += 1;
    let checked = a
        .read(id)
        .map_err(anyhow::Error::from)
        .and_then(|d| openrage_app::gta4::read_sco(&d))
        .and_then(|s| s.check().map_err(|e| anyhow::anyhow!(e)));
    match checked {
        Ok(n) => c.instructions += n,
        Err(e) => c.errors.push(format!("{p}: {e:#}")),
    }
}

/// Disassembles every GTA IV script (`.sco`) and checks every jump, call and switch case.
pub(crate) fn cmd_verify_gta4_scripts(game_dir: &Path, within: &str) -> Result<()> {
    let (starts, open_errors) = gta4_starts(game_dir, within)?;
    let started = Instant::now();
    let (t, errors) = check_gta4_entries(
        &starts,
        open_errors,
        |a, id| a.entry(id).name.to_ascii_lowercase().ends_with(".sco"),
        check_sco,
    );
    print_failures(&errors, 50);
    outln!(
        "{} scripts, {} instructions, {} errors ({:.1}s)",
        t.files,
        t.instructions,
        errors.len(),
        started.elapsed().as_secs_f32()
    );
    fail_on_errors(&errors)
}

check_stats! {
    WadStats {
        files: usize,
        animations: usize,
        tracks: usize,
        frames: usize,
        bad_values: usize,
    }
}

/// Evaluates every frame of every track of one animation; counts the values that are not finite.
fn count_bad_values(anim: &rage_formats::clip::Animation) -> usize {
    let mut bad = 0;
    for t in 0..anim.tracks.len() {
        for f in 0..anim.frames {
            let ok = anim.value(t, f as f32).is_some_and(|v| v.iter().all(|c| c.is_finite()));
            if !ok {
                bad += 1;
            }
        }
    }
    bad
}

fn check_wad(a: &Gta4Archive, id: Gta4EntryId, p: &str, s: &mut WadStats) {
    let e = a.entry(id);
    if e.resource_type().is_none() || !e.name.to_ascii_lowercase().ends_with(".wad") {
        return;
    }
    s.files += 1;
    match a.read_resource(id).map_err(anyhow::Error::from).and_then(|r| Ok(rage_formats::wad::parse_wad(&r)?)) {
        Ok(dict) => {
            for anim in &dict.animations {
                s.animations += 1;
                s.tracks += anim.tracks.len();
                s.frames += anim.frames;
                s.bad_values += count_bad_values(anim);
            }
        }
        Err(err) => s.errors.push(format!("{p}: {err:#}")),
    }
}

/// Reads every GTA IV animation dictionary (`.wad`) and evaluates every frame of every track.
pub(crate) fn cmd_verify_gta4_animations(game_dir: &Path, within: &str) -> Result<()> {
    let (starts, open_errors) = gta4_starts(game_dir, within)?;
    let started = Instant::now();
    let (t, errors) = check_gta4_entries(&starts, open_errors, not_dir, check_wad);
    print_failures(&errors, 50);
    outln!(
        "{} animation dictionaries, {} animations ({} frames), {} bone tracks, {} values not finite, {} errors ({:.1}s)",
        t.files,
        t.animations,
        t.frames,
        t.tracks,
        t.bad_values,
        errors.len(),
        started.elapsed().as_secs_f32()
    );
    if !errors.is_empty() || t.bad_values > 0 {
        bail!("{} errors, {} bad values", errors.len(), t.bad_values);
    }
    Ok(())
}

#[derive(Default)]
struct CollisionStats {
    files: usize,
    bounds: usize,
    triangles: usize,
    primitives: usize,
    materials: std::collections::BTreeSet<u8>,
    errors: Vec<String>,
}

impl CheckStats for CollisionStats {
    fn merge(&mut self, s: CollisionStats) {
        self.files += s.files;
        self.bounds += s.bounds;
        self.triangles += s.triangles;
        self.primitives += s.primitives;
        self.materials.extend(s.materials);
        self.errors.extend(s.errors);
    }

    fn take_errors(&mut self) -> Vec<String> {
        std::mem::take(&mut self.errors)
    }
}

/// The collisions of a `.wbn`, a `.wbd`, or the one a fragment (`.wft`) keeps for itself, if it has one.
fn parse_gta4_collisions(r: &rage_resource::Resource, lower: &str) -> Result<Vec<rage_formats::ybn::Stats>> {
    use rage_formats::wbn;
    Ok(if lower.ends_with(".wft") {
        match rage_formats::wdr::fragment_bound(r) {
            Some(at) => vec![wbn::parse_bound(r, at)?.1],
            None => Vec::new(),
        }
    } else if lower.ends_with(".wbn") {
        vec![wbn::parse_wbn(r)?.1]
    } else {
        wbn::parse_wbd(r)?.into_iter().map(|(_, _, st)| st).collect()
    })
}

fn check_gta4_collision(a: &Gta4Archive, id: Gta4EntryId, p: &str, s: &mut CollisionStats) {
    let e = a.entry(id);
    let lower = e.name.to_ascii_lowercase();
    let wanted = [".wbn", ".wbd", ".wft"].iter().any(|x| lower.ends_with(x));
    if e.resource_type().is_none() || !wanted {
        return;
    }
    let parsed = a.read_resource(id).map_err(anyhow::Error::from).and_then(|r| parse_gta4_collisions(&r, &lower));
    if !matches!(&parsed, Ok(list) if list.is_empty()) {
        s.files += 1;
    }
    match parsed {
        Ok(list) => list.into_iter().for_each(|st| s.add(st)),
        Err(err) => s.errors.push(format!("{p}: {err:#}")),
    }
}

impl CollisionStats {
    fn add(&mut self, st: rage_formats::ybn::Stats) {
        self.bounds += st.bounds;
        self.triangles += st.triangles;
        self.primitives += st.primitives;
        self.materials.extend(st.materials);
    }
}

/// Reads every GTA IV collision file (`.wbn`, `.wbd`) and the collision of
/// every fragment (`.wft`) and builds their meshes.
pub(crate) fn cmd_verify_gta4_collisions(game_dir: &Path, within: &str) -> Result<()> {
    let (starts, open_errors) = gta4_starts(game_dir, within)?;
    let started = Instant::now();
    let (t, errors) = check_gta4_entries(&starts, open_errors, not_dir, check_gta4_collision);
    print_failures(&errors, 50);
    outln!(
        "{} collision files, {} bounds, {} triangles, {} spheres/capsules, {} material types, {} errors ({:.1}s)",
        t.files,
        t.bounds,
        t.triangles,
        t.primitives,
        t.materials.len(),
        errors.len(),
        started.elapsed().as_secs_f32()
    );
    fail_on_errors(&errors)
}

check_stats! {
    ModelStats {
        files: usize,
        drawables: usize,
        meshes: usize,
        triangles: usize,
        textured: usize,
        shaders: usize,
    }
}

/// The drawables of a model: a `.wdr`, every one of a `.wdd`, a `.wft`'s with its children's.
fn parse_gta4_drawables(r: &rage_resource::Resource, kind: &str) -> Result<Vec<rage_formats::drawable::Drawable>> {
    use rage_formats::wdr;
    Ok(match kind {
        "wdr" => vec![wdr::parse_wdr(r)?],
        "wdd" => wdr::parse_wdd(r)?.into_iter().map(|(_, d)| d).collect(),
        _ => {
            let f = wdr::parse_wft(r)?;
            std::iter::once(f.drawable).chain(f.children.into_iter().map(|c| c.drawable)).collect()
        }
    })
}

fn check_gta4_model(a: &Gta4Archive, id: Gta4EntryId, p: &str, s: &mut ModelStats) {
    let e = a.entry(id);
    let lower = e.name.to_ascii_lowercase();
    let kind = ["wdr", "wdd", "wft"].into_iter().find(|x| lower.ends_with(&format!(".{x}")));
    let (Some(kind), Some(_)) = (kind, e.resource_type()) else { return };
    s.files += 1;
    match a.read_resource(id).map_err(anyhow::Error::from).and_then(|r| parse_gta4_drawables(&r, kind)) {
        Ok(ds) => ds.iter().for_each(|d| s.add(d)),
        Err(err) => s.errors.push(format!("{p}: {err:#}")),
    }
}

impl ModelStats {
    fn add(&mut self, d: &rage_formats::drawable::Drawable) {
        self.drawables += 1;
        self.meshes += d.meshes.len();
        self.triangles += d.triangle_count();
        self.shaders += d.shaders.len();
        self.textured += d.shaders.iter().filter(|sh| sh.base_texture().is_some()).count();
    }
}

/// Parses every GTA IV model (`.wdr`, `.wdd`, `.wft`).
pub(crate) fn cmd_verify_gta4_models(game_dir: &Path, within: &str) -> Result<()> {
    let (starts, open_errors) = gta4_starts(game_dir, within)?;
    let started = Instant::now();
    let (t, errors) = check_gta4_entries(&starts, open_errors, not_dir, check_gta4_model);
    print_failures(&errors, 50);
    outln!(
        "{} model files, {} drawables, {} meshes, {} triangles, {}/{} shaders with a colour texture, {} errors ({:.1}s)",
        t.files,
        t.drawables,
        t.meshes,
        t.triangles,
        t.textured,
        t.shaders,
        errors.len(),
        started.elapsed().as_secs_f32()
    );
    fail_on_errors(&errors)
}

/// Compares a table as the editor writes it with the stored one; the entries that differ.
fn check_table(path: &Path, key: Option<&rage_crypto::Gta4Key>) -> Result<Vec<String>, rage_rpf::RpfError> {
    if Gta4Archive::open_default(path)?.format() == rage_rpf::Gta4Format::Img3 {
        return rage_rpf::gta4_editor::check_table(path, key).map(|(_, differ)| differ);
    }
    let (stored, rebuilt) = rage_rpf::gta4_rpf_editor::rebuild_toc(path, key)?;
    Ok(if stored == rebuilt { Vec::new() } else { vec!["the whole table".into()] })
}

/// Writes the table of every GTA IV package (`.rpf`) and the entries of every
/// image (`.img`) anew in memory and compares them with the stored ones: the
/// editors write tables exactly like the game's.
pub(crate) fn cmd_verify_gta4_tables(game_dir: &Path, within: &str) -> Result<()> {
    let root = game_dir.join(within.trim_start_matches('/'));
    let mut found = Vec::new();
    if root.is_file() {
        found.push(root);
    } else {
        collect_archives(&root, &["rpf", "img"], &mut found);
    }
    let key = rage_rpf::gta4::default_key();
    let started = Instant::now();
    let results: Vec<(String, Result<Vec<String>, String>)> = found
        .par_iter()
        .filter(|p| rage_rpf::Gta4Archive::file_is_gta4(p))
        .map(|p| {
            let rel = p.strip_prefix(game_dir).unwrap_or(p).to_string_lossy().replace('\\', "/");
            (rel, check_table(p, key.as_deref()).map_err(|e| e.to_string()))
        })
        .collect();
    let mut failed = 0;
    for (rel, r) in &results {
        let problem = match r {
            Ok(differ) if differ.is_empty() => continue,
            Ok(differ) => format!("the table written differs at {} (of {})", differ[0], differ.len()),
            Err(e) => e.clone(),
        };
        failed += 1;
        outln!("FAIL {rel}: {problem}");
    }
    outln!(
        "{} archives, {} tables written as the game has them, {failed} errors ({:.1}s)",
        results.len(),
        results.len() - failed,
        started.elapsed().as_secs_f32()
    );
    if failed > 0 {
        bail!("{failed} errors");
    }
    Ok(())
}
