//! Red Dead Redemption 2: archives, keys, names and peds.

use crate::*;
use rage_rpf::rpf8::{Compression, Rdr2Keys, Rpf8};
use rage_rpf::rpf8_names::NameIndex;

mod peds;

pub(crate) use peds::*;

/// Which files `openrage rpf8` parses instead of only reading them.
#[derive(Clone, Copy)]
pub(crate) struct Checks {
    pub(crate) textures: bool,
    pub(crate) models: bool,
    pub(crate) texts: bool,
    pub(crate) meta: bool,
    /// With `meta`: convert every PSO file to XML and back instead.
    pub(crate) rebuild: bool,
    pub(crate) audio: bool,
    pub(crate) anims: bool,
    pub(crate) collisions: bool,
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let p = e?.path();
        if p.is_dir() {
            collect(&p, out)?;
        } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("rpf")) {
            out.push(p);
        }
    }
    Ok(())
}

/// Counts and report lines for one archive file and everything nested in it.
#[derive(Default)]
struct Tally {
    archives: usize,
    nested: usize,
    readable: usize,
    entries: usize,
    failed: usize,
    /// Textures decoded, models parsed or text tables read.
    textures: usize,
    /// Triangles of the models, or strings of the text tables.
    triangles: usize,
    /// PSO files rebuilt byte for byte, and ones not fully readable.
    identical: usize,
    resources: usize,
    unreadable: usize,
    /// Fragment children with meshes (wheels) and cloths.
    parts: usize,
    cloths: usize,
    lines: Vec<String>,
}
/// Parses a texture dictionary and decodes all its textures; returns how many.
fn check_textures(rpf: &Rpf8, e: &rage_rpf::rpf8::Entry) -> Result<usize, String> {
    let res = rpf.read_resource(e).map_err(|err| err.to_string())?;
    let dict = rage_formats::ytd::parse_rdr2(&res).map_err(|err| err.to_string())?;
    if let Some(err) = dict.errors.first() {
        return Err(format!(
            "{} of {} textures unreadable, e.g. {err}",
            dict.errors.len(),
            dict.errors.len() + dict.textures.len()
        ));
    }
    for t in &dict.textures {
        if t.to_rgba().is_none() {
            return Err(format!("{}: cannot decode {}", t.name, t.format.name()));
        }
    }
    Ok(dict.textures.len())
}
fn has_implausible_positions(d: &rage_formats::drawable::Drawable) -> bool {
    d.meshes.iter().any(|m| m.positions.iter().any(|p| p.iter().any(|v| !v.is_finite() || v.abs() > 1.0e6)))
}

/// Parses a model; returns its triangle count, and for a fragment its
/// children with meshes and its cloths.
fn check_model(rpf: &Rpf8, e: &rage_rpf::rpf8::Entry) -> Result<(usize, usize, usize), String> {
    use rage_formats::drawable;
    let res = rpf.read_resource(e).map_err(|err| err.to_string())?;
    let (mut parts, mut cloths) = (0, 0);
    let drawables = match e.ext_id {
        3 => {
            // The body, the children with meshes (wheels) and the cloth.
            let f = drawable::parse_fragment_rdr2(&res).map_err(|err| err.to_string())?;
            (parts, cloths) = (f.children.len(), f.cloths.len());
            std::iter::once(f.drawable).chain(f.children.into_iter().map(|c| c.drawable)).chain(f.cloths).collect()
        }
        4 => drawable::parse_ydd_rdr2(&res).map_err(|err| err.to_string())?.into_iter().map(|(_, d)| d).collect(),
        _ => vec![drawable::parse_ydr_rdr2(&res).map_err(|err| err.to_string())?],
    };
    let triangles: usize = drawables.iter().map(|d| d.triangle_count()).sum();
    if drawables.iter().all(|d| d.meshes.is_empty()) {
        return Err("no meshes".into());
    }
    if drawables.iter().any(has_implausible_positions) {
        return Err("implausible vertex positions".into());
    }
    Ok((triangles, parts, cloths))
}
/// Converts a metadata file to XML; returns how many problems it had.
fn check_meta(rpf: &Rpf8, e: &rage_rpf::rpf8::Entry) -> Result<usize, String> {
    let xml = if e.is_resource {
        let res = rpf.read_resource(e).map_err(|err| err.to_string())?;
        if !rage_formats::meta::is_meta(res.version) {
            return Err(format!("resource version {} is not a meta file", res.version));
        }
        openrage_app::metadata::from_resource(&res).map_err(|err| err.to_string())?
    } else {
        openrage_app::metadata::from_bytes_rdr2(&rpf.read(e).map_err(|err| err.to_string())?)
            .map_err(|err| err.to_string())?
    };
    Ok(xml.errors.len())
}
/// Reads a text table; returns its string count.
fn check_texts(rpf: &Rpf8, e: &rage_rpf::rpf8::Entry, rebuild: bool) -> Result<usize, String> {
    let res = rpf.read_resource(e).map_err(|err| err.to_string())?;
    if rebuild {
        super::verify_rdr2::texts::check(&res)?;
    }
    Ok(rage_formats::ldb::parse(&res).map_err(|err| err.to_string())?.len())
}
/// Decodes every sound of an audio container; `None` when it is not one.
fn check_audio(rpf: &Rpf8, e: &rage_rpf::rpf8::Entry) -> Result<Option<(usize, f32)>, String> {
    let data = rpf.read(e).map_err(|err| err.to_string())?;
    if !data.starts_with(b"ADAT") {
        return Ok(None);
    }
    let awc = rage_formats::awc::Awc::parse_rdr2(data).map_err(|err| err.to_string())?;
    if awc.stream_format.is_some() {
        let pcm = awc.decode_stream().map_err(|err| err.to_string())?;
        return Ok(Some((1, pcm.duration_secs())));
    }
    let mut secs = 0.0;
    for i in 0..awc.sounds.len() {
        secs += awc.decode_sound(i).map_err(|err| format!("sound {:08x}: {err}", awc.sounds[i].id))?.duration_secs();
    }
    Ok(Some((awc.sounds.len(), secs)))
}
/// Indentation and name of the entry a message belongs to.
struct At<'a> {
    indent: &'a str,
    name: &'a str,
}
impl Tally {
    fn fail(&mut self, at: &At, err: impl std::fmt::Display) {
        self.failed += 1;
        self.lines.push(format!("{}{}: {err}", at.indent, at.name));
    }
}
/// What one level of the archive walk needs besides the archive itself.
struct Walk<'a> {
    depth: usize,
    list: bool,
    checks: Checks,
    indent: &'a str,
}
fn list_line(e: &rage_rpf::rpf8::Entry, indent: &str, name: &str) -> String {
    let comp = match e.compression {
        Compression::None => "",
        Compression::Deflate => " deflate",
        Compression::Oodle => " oodle",
        Compression::Unknown(_) => " ?",
    };
    let enc = if e.is_encrypted() { " encrypted" } else { "" };
    format!("{indent}{name:<60} {:>10}{comp}{enc}", e.size())
}
fn scan_anims(rpf: &Rpf8, e: &rage_rpf::rpf8::Entry, at: &At, t: &mut Tally) {
    // Extension id 67 is `.#cd` (`.ycd` on PC).
    if !(e.ext_id == 67 && e.is_resource) {
        return;
    }
    match rpf
        .read_resource(e)
        .map_err(|err| err.to_string())
        .and_then(|res| rage_formats::clip::parse_ycd(&res).map_err(|err| err.to_string()))
    {
        Ok(dict) => {
            for a in &dict.animations {
                for f in 0..a.frames {
                    for k in 0..a.tracks.len() {
                        let _ = a.value(k, f as f32);
                    }
                }
            }
            t.textures += dict.clips.len();
            t.triangles += dict.animations.len();
        }
        Err(err) => t.fail(at, err),
    }
}
fn scan_audio(rpf: &Rpf8, e: &rage_rpf::rpf8::Entry, at: &At, t: &mut Tally) {
    // Audio containers have no extension (their hash covers the path).
    if !(e.ext_id == 0xFF && !e.is_resource) {
        return;
    }
    match check_audio(rpf, e) {
        Ok(Some((sounds, secs))) => {
            t.textures += sounds;
            t.triangles += secs.round() as usize;
        }
        Ok(None) => {}
        Err(err) => t.fail(at, err),
    }
}
/// `openrage xml <path> --set <file>`: writes edited XML back into a metadata file.
pub(crate) fn cmd_set_xml(game_dir: &Path, path: &str, xml: &Path) -> Result<()> {
    let started = Instant::now();
    let text = fs::read_to_string(xml).with_context(|| format!("reading {}", xml.display()))?;
    let applied = openrage_app::rdr2::metadata::set_xml(game_dir, path, &text)?;
    report(&applied, started);
    Ok(())
}

/// `openrage xml-write`: writes XML as a metadata file of its own, from template files.
pub(crate) fn cmd_xml_write(
    game_dir: &Path,
    xml: &Path,
    out: &Path,
    templates: &[String],
    deflate: bool,
) -> Result<()> {
    use openrage_app::rdr2::metadata::{template, write_file};
    if let Ok(names) = open_index(game_dir).and_then(|i| Ok(i.known_names()?)) {
        rage_formats::names::register(names);
    }
    let templates =
        templates.iter().map(|t| template(game_dir, t).with_context(|| t.clone())).collect::<Result<Vec<_>>>()?;
    let text = fs::read_to_string(xml).with_context(|| format!("reading {}", xml.display()))?;
    let data = write_file(&templates, &text, deflate)?;
    fs::write(out, &data).with_context(|| format!("writing {}", out.display()))?;
    outln!("Wrote {} ({})", out.display(), human(data.len() as u64));
    Ok(())
}

/// `openrage text <path> --import <file>`: writes edited text back into a text table.
pub(crate) fn cmd_import_yldb(game_dir: &Path, path: &str, file: &Path) -> Result<()> {
    use openrage_app::texttable;
    if !texttable::is_rdr2_text_table(path) {
        bail!("--import works for text tables (.yldb) in Red Dead Redemption 2");
    }
    let started = Instant::now();
    let text = fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
    match texttable::set_rdr2_text(game_dir, path, &text)? {
        Some(applied) => report(&applied, started),
        None => outln!("No changes."),
    }
    Ok(())
}

fn pso_rebuild(rpf: &Rpf8, e: &rage_rpf::rpf8::Entry) -> Result<Option<super::verify::PsoRoundTrip>, String> {
    let d = rpf.read(e).map_err(|err| err.to_string())?;
    if !rage_formats::pso::is_pso(&d) {
        return Ok(None);
    }
    let same = super::verify::pso_round_trip(&d, true)?;
    if !matches!(same, super::verify::PsoRoundTrip::Unreadable) {
        pso_changed(&d)?;
    }
    Ok(Some(same))
}

/// The XML with its first number changed; `None` without one.
pub(super) fn with_changed_number(xml: &str) -> Option<String> {
    const VALUE: &str = " value=\"";
    let mut from = 0;
    while let Some(at) = xml[from..].find(VALUE) {
        let start = from + at + VALUE.len();
        let end = start + xml[start..].find('"')?;
        // (32 digits are 16 bytes in hexadecimal, which no short number may replace.)
        if end - start < 32 && xml[start..end].parse::<f64>().is_ok() {
            let new = if &xml[start..end] == "1" { "2" } else { "1" };
            return Some([&xml[..start], new, &xml[end..]].concat());
        }
        from = end;
    }
    None
}

/// A changed number must read back as written, with all else as it was.
fn pso_changed(data: &[u8]) -> Result<(), String> {
    let xml = |d: &[u8]| -> Result<String, String> {
        Ok(rage_formats::pso::parse_rdr2(d).map_err(|err| err.to_string())?.to_xml_with_limit(1 << 30).0)
    };
    let Some(edited) = with_changed_number(&xml(data)?) else { return Ok(()) };
    let file = openrage_app::rdr2::metadata::from_xml(data, &edited).map_err(|err| format!("edited: {err:#}"))?;
    if xml(&file)? != edited {
        return Err("edited: a changed number reads back differently".into());
    }
    Ok(())
}
fn scan_rebuild(rpf: &Rpf8, e: &rage_rpf::rpf8::Entry, at: &At, t: &mut Tally) {
    use super::verify::PsoRoundTrip;
    if !matches!(e.ext_id, 1 | 11 | 73 | 74) {
        return;
    }
    if e.is_resource {
        match super::verify_rdr2::resources::check_entry(rpf, e) {
            Ok(()) => t.resources += 1,
            Err(err) => t.fail(at, err),
        }
        return;
    }
    match pso_rebuild(rpf, e) {
        Ok(None) => {}
        Ok(Some(r)) => {
            t.textures += 1;
            match r {
                PsoRoundTrip::Identical => t.identical += 1,
                PsoRoundTrip::SameXml => {}
                PsoRoundTrip::Unreadable => t.unreadable += 1,
            }
        }
        Err(err) => t.fail(at, err),
    }
}
fn scan_meta(rpf: &Rpf8, e: &rage_rpf::rpf8::Entry, at: &At, t: &mut Tally) {
    // .ymap 73, .ytyp 74, .ymt 11, .ymf 1
    if !matches!(e.ext_id, 1 | 11 | 73 | 74) {
        return;
    }
    match check_meta(rpf, e) {
        Ok(problems) => {
            t.textures += 1;
            t.triangles += problems;
            if problems > 0 {
                t.lines.push(format!("{}{}: {problems} parts not read", at.indent, at.name));
            }
        }
        Err(err) => t.fail(at, err),
    }
}
fn scan_models(rpf: &Rpf8, e: &rage_rpf::rpf8::Entry, at: &At, t: &mut Tally) {
    if !(matches!(e.ext_id, 2..=4) && e.is_resource) {
        return;
    }
    match check_model(rpf, e) {
        Ok((n, parts, cloths)) => {
            t.textures += 1;
            t.triangles += n;
            t.parts += parts;
            t.cloths += cloths;
        }
        Err(err) => t.fail(at, err),
    }
}
/// Reads a collision file (.ybn); with --list, each file gets a line with its bounds and triangles.
fn scan_collisions(rpf: &Rpf8, e: &rage_rpf::rpf8::Entry, at: &At, t: &mut Tally, list: bool) {
    if !(e.ext_id == 6 && e.is_resource) {
        return;
    }
    let read = || {
        let res = rpf.read_resource(e).map_err(|err| err.to_string())?;
        rage_formats::ybn::parse_rdr2(&res).map_err(|err| err.to_string())
    };
    match read() {
        Ok((d, stats)) => {
            t.textures += 1;
            t.triangles += stats.triangles;
            t.parts += stats.bounds;
            t.cloths += stats.primitives;
            if list {
                t.lines.push(format!(
                    "{}  bounds {} triangles {} primitives {} meshes {}",
                    at.indent,
                    stats.bounds,
                    stats.triangles,
                    stats.primitives,
                    d.meshes.len()
                ));
            }
        }
        Err(err) => t.fail(at, err),
    }
}
fn scan_texts(rpf: &Rpf8, e: &rage_rpf::rpf8::Entry, rebuild: bool, at: &At, t: &mut Tally) {
    // Extension id 76 is `.#ldb` (`.yldb` on PC).
    if !(e.ext_id == 76 && e.is_resource) {
        return;
    }
    match check_texts(rpf, e, rebuild) {
        Ok(n) => {
            t.textures += 1;
            t.triangles += n;
        }
        Err(err) => t.fail(at, err),
    }
}
fn scan_textures(rpf: &Rpf8, e: &rage_rpf::rpf8::Entry, rebuild: bool, at: &At, t: &mut Tally) {
    if !(e.ext_id == 5 && e.is_resource) {
        return;
    }
    let read = check_textures(rpf, e);
    let written = if rebuild { super::verify_rdr2::dictionaries::check_entry(rpf, e) } else { Ok(None) };
    match read.and_then(|n| written.map(|w| (n, w))) {
        Ok((n, written)) => {
            t.textures += n;
            // Dictionaries written and read back, and those in an older layout.
            t.identical += written.is_some() as usize;
            t.unreadable += (rebuild && written.is_none()) as usize;
        }
        Err(err) => t.fail(at, err),
    }
}

/// A metadata file: converted to XML, or with `rebuild` converted to XML and back.
fn scan_meta_file(rpf: &Rpf8, e: &rage_rpf::rpf8::Entry, rebuild: bool, at: &At, t: &mut Tally) {
    if rebuild {
        scan_rebuild(rpf, e, at, t);
    } else {
        scan_meta(rpf, e, at, t);
    }
}

/// Parses a non-archive entry the way the selected check says; without one it is only read.
fn check_entry(rpf: &Rpf8, e: &rage_rpf::rpf8::Entry, checks: Checks, list: bool, at: &At, t: &mut Tally) {
    if checks.anims {
        scan_anims(rpf, e, at, t);
    } else if checks.collisions {
        scan_collisions(rpf, e, at, t, list);
    } else if checks.audio {
        scan_audio(rpf, e, at, t);
    } else if checks.meta {
        scan_meta_file(rpf, e, checks.rebuild, at, t);
    } else if checks.models {
        scan_models(rpf, e, at, t);
    } else if checks.texts {
        scan_texts(rpf, e, checks.rebuild, at, t);
    } else if checks.textures {
        scan_textures(rpf, e, checks.rebuild, at, t);
    } else if let Err(err) = rpf.read(e) {
        t.fail(at, err);
    }
}
fn walk_entry(rpf: &Rpf8, e: &rage_rpf::rpf8::Entry, w: &Walk, t: &mut Tally) {
    t.entries += 1;
    let name = e.display_name(rpf.header().platform);
    if w.list {
        t.lines.push(list_line(e, w.indent, &name));
    }
    let at = At { indent: w.indent, name: &name };
    if e.ext_id != 0 {
        return check_entry(rpf, e, w.checks, w.list, &at, t);
    }
    match rpf.open_child(e) {
        Ok(child) => {
            t.nested += 1;
            walk(&child, w.depth + 1, w.list, w.checks, t);
        }
        Err(err) => t.fail(&at, err),
    }
}
fn walk(rpf: &Rpf8, depth: usize, list: bool, checks: Checks, t: &mut Tally) {
    let Some(entries) = rpf.entries() else { return };
    t.readable += 1;
    let indent = "  ".repeat(depth + 1);
    let w = Walk { depth, list, checks, indent: &indent };
    for e in entries {
        walk_entry(rpf, e, &w, t);
    }
}

/// What scanning one archive file needs besides the file itself.
struct Scan<'a> {
    root: &'a Path,
    keys: &'a Option<Arc<Rdr2Keys>>,
    names: &'a Option<Arc<NameIndex>>,
    list: bool,
    checks: Checks,
}

impl Scan<'_> {
    /// Opens one archive file and walks it; returns the display name and the tally.
    fn file(&self, file: &Path) -> (String, Tally) {
        let name = file
            .strip_prefix(self.root)
            .ok()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(file)
            .display()
            .to_string();
        let mut t = Tally::default();
        if file.metadata().is_ok_and(|m| m.len() == 0) {
            t.lines.push(format!("{name}: empty file"));
            return (name, t);
        }
        match Rpf8::open_with_keys(file, self.keys.clone()) {
            Ok(rpf) => self.walk_archive(rpf, &name, &mut t),
            Err(e) => {
                t.failed += 1;
                t.lines.push(format!("{name}: {e}"));
            }
        }
        (name, t)
    }

    fn walk_archive(&self, mut rpf: Rpf8, name: &str, t: &mut Tally) {
        if let Some(n) = self.names {
            rpf.set_names(std::sync::Arc::clone(n));
        }
        t.archives = 1;
        let h = rpf.header();
        let table =
            if h.is_encrypted() { format!("encrypted (key {})", h.decryption_tag) } else { "plaintext".to_string() };
        t.lines.push(format!(
            "{name}: {} entries, table {table}, platform '{}', {} bytes",
            h.entry_count,
            h.platform,
            rpf.size()
        ));
        walk(&rpf, 0, self.list, self.checks, t);
    }
}

/// The counters of all archive files together.
#[derive(Default)]
struct Totals {
    ok: usize,
    nested: usize,
    plain: usize,
    entries: usize,
    failed: usize,
    empty: usize,
    textures: usize,
    triangles: usize,
    identical: usize,
    resources: usize,
    unreadable: usize,
    parts: usize,
    cloths: usize,
}

impl Totals {
    fn add(&mut self, t: &Tally) {
        if t.archives == 0 && t.failed == 0 {
            self.empty += 1;
        }
        self.ok += t.archives;
        self.nested += t.nested;
        self.plain += t.readable;
        self.entries += t.entries;
        self.failed += t.failed;
        self.textures += t.textures;
        self.triangles += t.triangles;
        self.identical += t.identical;
        self.resources += t.resources;
        self.unreadable += t.unreadable;
        self.parts += t.parts;
        self.cloths += t.cloths;
    }
}

/// The line that says what the selected checks found.
fn print_check_summary(t: &Totals, checks: Checks) {
    let Totals { textures, triangles, identical, unreadable, parts, cloths, .. } = *t;
    if checks.textures {
        outln!("\n{textures} textures decoded");
    }
    if checks.textures && checks.rebuild {
        outln!(
            "{identical} dictionaries written in place, anew, and with textures added, removed and resized, \
             each read back as written ({unreadable} in GTA V's layout not checked)"
        );
    }
    if checks.models {
        outln!("\n{textures} models parsed ({triangles} triangles; fragments: {parts} parts, {cloths} cloths)");
    }
    if checks.texts {
        outln!("\n{textures} text tables read ({triangles} strings)");
    }
    if checks.texts && checks.rebuild {
        outln!("Each written from its text, unchanged and with strings changed, added and removed, and read back");
    }
    if checks.meta && checks.rebuild {
        outln!(
            "\n{textures} PSO files converted to XML and back: {identical} identical, {} with other bytes but \
             the same XML, {unreadable} not fully readable (skipped)",
            textures - identical - unreadable
        );
        outln!(
            "{} metadata resources written from their XML, unchanged, with a changed number and (maps) with an \
             object added, each read back as written",
            t.resources
        );
    } else if checks.meta {
        outln!("\n{textures} metadata files converted ({triangles} parts not read)");
    }
    if checks.audio {
        outln!("\n{textures} sounds decoded ({:.1} hours)", triangles as f64 / 3600.0);
    }
    if checks.collisions {
        outln!("\n{textures} collision files read ({triangles} triangles, {parts} bounds, {cloths} primitives)");
    }
    if checks.anims {
        outln!("\n{textures} clips, {triangles} animations read (every frame evaluated)");
    }
}

pub(crate) fn cmd_rpf8(path: &Path, list: bool, checks: Checks) -> Result<()> {
    let keys = openrage_app::rdr2::load_keys()?;
    let start = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
    let names = openrage_app::rdr2::game_folder(start).and_then(|g| openrage_app::rdr2::load_names(&g));
    let mut files = Vec::new();
    if path.is_dir() {
        collect(path, &mut files)?;
        files.sort();
    } else {
        files.push(path.to_path_buf());
    }
    let scan = Scan { root: path, keys: &keys, names: &names, list, checks };
    let tallies: Vec<(String, Tally)> = {
        use rayon::prelude::*;
        files.par_iter().map(|file| scan.file(file)).collect()
    };
    let mut totals = Totals::default();
    for (_, t) in &tallies {
        for l in &t.lines {
            outln!("{l}");
        }
        totals.add(t);
    }
    print_check_summary(&totals, checks);
    let Totals { ok, nested, plain, entries, failed, empty, .. } = totals;
    outln!(
        "\n{ok} archives read ({nested} more nested in them), {empty} empty, {failed} failed; {plain} with a readable table ({entries} entries).{}",
        if keys.is_some() {
            ""
        } else {
            " Encrypted tables need keys from your game: see `openrage rdr2-keys --help`."
        }
    );
    if failed > 0 {
        bail!("{failed} archives or entries could not be read");
    }
    Ok(())
}

/// The stored RDR2 keys, if `openrage rdr2-keys` was run.
pub(crate) fn cmd_rdr2_keys(game: &Path, dump: Option<&Path>, file: Option<&Path>) -> Result<()> {
    use rage_rpf::rpf8_exe::{keys_in_dump, tables_from_exe};
    use rage_rpf::rpf8_keys::{Candidates, archives_under, identify, parse_secrets};
    let started = Instant::now();
    if dump.is_none() && file.is_none() {
        bail!("pass --dump <memory dump of the running game> or --file <key file>");
    }
    let exe_path = game.join(openrage_app::detect::RDR2_EXE);
    let exe = std::fs::read(&exe_path).with_context(|| format!("cannot read {}", exe_path.display()))?;
    let tables = tables_from_exe(&exe)?;
    drop(exe);
    outln!("RDR2.exe: cipher tables and IV found");
    let mut candidates = Candidates { contexts: vec![tables.context], ivs: vec![tables.iv], keys: tables.keys };
    if let Some(file) = file {
        let blocks = parse_secrets(&std::fs::read(file).with_context(|| format!("cannot read {}", file.display()))?);
        let before = candidates.keys.len();
        candidates.keys.extend(Candidates::from_blocks(blocks).keys);
        outln!("{}: {} key candidates", file.display(), candidates.keys.len() - before);
    }
    if let Some(dump) = dump {
        let found = keys_in_dump(dump, &tables.key_start, |done, total| {
            eprint!("\rsearching the dump: {} %", done * 100 / total.max(1));
        })
        .with_context(|| format!("cannot read {}", dump.display()))?;
        eprintln!();
        outln!("{}: {} key candidates", dump.display(), found.len());
        candidates.keys.extend(found);
        candidates.keys.sort();
        candidates.keys.dedup();
    }
    let archives = archives_under(game);
    if archives.is_empty() {
        bail!("no .rpf archives under {}", game.display());
    }
    let found = identify(&candidates, &archives)?;
    let path = openrage_app::paths::rdr2_keys().context("no config folder")?;
    found.store.save(&path)?;
    outln!(
        "{} keys recognised; {} of {} encrypted archive tables open; stored in {} ({:.1} s)",
        found.store.keys.len(),
        found.tables.0,
        found.tables.1,
        path.display(),
        started.elapsed().as_secs_f32()
    );
    if !found.missing.is_empty() {
        outln!("Still unknown: key ids {:?} (their files stay closed)", found.missing);
    }
    Ok(())
}

pub(crate) fn cmd_rdr2_names(game: &Path, import: Option<&Path>) -> Result<()> {
    use openrage_app::rdr2::collect::{Caches, Parts, Progress, collect};
    use rage_rpf::rpf8_keys::archives_under;
    use rage_rpf::rpf8_names::{NameIndex, entry_hashes};
    use std::sync::atomic::AtomicBool;
    let started = Instant::now();
    let keys = openrage_app::rdr2::load_keys()?.context("no RDR2 keys yet: run `openrage rdr2-keys` first")?;
    let caches = Caches::of(game).context("no cache folder")?;
    let (known, wanted) = match import {
        Some(list) => {
            let files = archives_under(game);
            if files.is_empty() {
                bail!("no .rpf archives under {}", game.display());
            }
            let wanted = entry_hashes(&files, &keys, &AtomicBool::new(false));
            let mut index = NameIndex::load(&caches.names)?.unwrap_or_default();
            let text = std::fs::read_to_string(list).with_context(|| format!("cannot read {}", list.display()))?;
            let added = index.add_list(&text, &wanted);
            outln!("{}: {added} new names", list.display());
            let words = openrage_app::rdr2::save_words(game, &text)?;
            outln!("{words} words kept to name fields and assets in .ymap, .ytyp and other metadata");
            index.save(&caches.names)?;
            (index.trusted_count(), wanted.len())
        }
        None => {
            let never = AtomicBool::new(false);
            let found = collect(game, &keys, &caches, Parts::All, &never, |p| match p {
                Progress::Tables => eprintln!("reading the archive tables"),
                Progress::Names { done, total } => eprint!("\rsearching the game's files: {done}/{total} archives"),
                Progress::Textures { done, total } => eprint!("\rindexing textures: {done}/{total} archives"),
            })?
            .context("the collection was stopped")?;
            eprintln!();
            outln!(
                "{} textures in {} dictionaries indexed; stored in {}",
                found.textures,
                found.dictionaries,
                caches.textures.display()
            );
            (found.names, found.entries)
        }
    };
    outln!(
        "{known} of {wanted} entry names known ({:.1} %); stored in {} ({:.0} s)",
        known as f64 * 100.0 / wanted.max(1) as f64,
        caches.names.display(),
        started.elapsed().as_secs_f32()
    );
    Ok(())
}
