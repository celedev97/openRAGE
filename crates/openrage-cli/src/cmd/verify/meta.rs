//! `openrage verify --meta`: metadata files read as XML, and PSO files converted back.

use super::*;
use std::collections::BTreeMap;

/// Per worker: files and bytes of XML by extension, errors, files with unreadable parts.
#[derive(Default)]
struct MetaStats {
    counts: BTreeMap<String, (usize, usize)>,
    errors: Vec<String>,
    problems: Vec<String>,
}

impl CheckStats for MetaStats {
    fn merge(&mut self, other: MetaStats) {
        for (k, v) in other.counts {
            let e = self.counts.entry(k).or_default();
            e.0 += v.0;
            e.1 += v.1;
        }
        self.errors.extend(other.errors);
        self.problems.extend(other.problems);
    }

    fn take_errors(&mut self) -> Vec<String> {
        std::mem::take(&mut self.errors)
    }
}

fn check_meta(a: &Rpf7, id: EntryId, p: &str, s: &mut MetaStats) {
    let name = &a.entry(id).name;
    let ext = name.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
    let result = a.read(id).map_err(anyhow::Error::from).and_then(|d| openrage_app::metadata::from_bytes(&d));
    let c = s.counts.entry(ext).or_insert((0, 0));
    c.0 += 1;
    match result {
        Ok(x) => {
            c.1 += x.text.len();
            if let Some(e) = x.errors.first() {
                s.problems.push(format!("{p}: {} problems, first: {e}", x.errors.len()));
            }
        }
        Err(e) => s.errors.push(format!("{p}: {e:#}")),
    }
}

pub(crate) fn cmd_verify_meta(game_dir: &Path, within: &str, keys: Option<Arc<GtaVKeys>>) -> Result<()> {
    let starts = archive_roots(game_dir, within, keys)?;
    let started = Instant::now();
    let (mut t, errors) = check_entries(&starts, |e| openrage_app::metadata::is_metadata(&e.name), check_meta);
    t.problems.sort();
    print_failures(&errors, 30);
    for e in t.problems.iter().take(30) {
        outln!("PART {e}");
    }
    for (ext, (n, bytes)) in &t.counts {
        outln!("  .{ext:<5} {n:>6} files, {} of XML", human(*bytes as u64));
    }
    let total: usize = t.counts.values().map(|c| c.0).sum();
    outln!(
        "{total} metadata files, {} errors, {} with unreadable parts ({:.1}s)",
        errors.len(),
        t.problems.len(),
        started.elapsed().as_secs_f32()
    );
    if !errors.is_empty() || !t.problems.is_empty() {
        bail!("{} errors, {} partial", errors.len(), t.problems.len());
    }
    Ok(())
}

/// What converting one PSO file to XML and back gave.
pub(crate) enum PsoRoundTrip {
    /// The same bytes.
    Identical,
    /// Other bytes that read back to the same XML.
    SameXml,
    /// The original has parts that cannot be read, so its XML is incomplete.
    Unreadable,
}

/// Converts a PSO file to XML and back, and compares.
pub(crate) fn pso_round_trip(data: &[u8], rdr2: bool) -> Result<PsoRoundTrip, String> {
    use rage_formats::pso;
    let parse = |d: &[u8]| if rdr2 { pso::parse_rdr2(d) } else { pso::parse(d) };
    let original = parse(data).map_err(|e| e.to_string())?;
    let (xml, problems) = original.to_xml_with_limit(1 << 30);
    if !problems.is_empty() {
        return Ok(PsoRoundTrip::Unreadable);
    }
    let written = original.from_xml(&xml).map_err(|e| format!("writing: {e}"))?;
    if written == data {
        return Ok(PsoRoundTrip::Identical);
    }
    let (again, problems) = parse(&written).map_err(|e| format!("reading back: {e}"))?.to_xml_with_limit(1 << 30);
    if let Some(p) = problems.first() {
        return Err(format!("reading back: {p}"));
    }
    if again != xml {
        let line = xml.lines().zip(again.lines()).position(|(a, b)| a != b).unwrap_or(0);
        let show = |t: &str| t.lines().nth(line).unwrap_or("(end)").trim().chars().take(120).collect::<String>();
        return Err(format!("XML differs at line {}: {} → {}", line + 1, show(&xml), show(&again)));
    }
    Ok(PsoRoundTrip::SameXml)
}

check_stats! {
    /// Per worker: PSO files identical, with the same XML, not fully readable;
    /// meta resources with the same blocks, with the same content.
    PsoCounts {
        same: usize,
        xml: usize,
        unreadable: usize,
        meta_same: usize,
        meta_content: usize,
    }
}

/// Writes a meta resource anew from its own XML and compares everything it
/// holds; true if its blocks are the same too.
fn meta_round_trip(data: &[u8]) -> Result<bool> {
    use rage_formats::meta;
    let res = rage_resource::Resource::from_rsc7(data)?;
    let original = meta::parse(&res)?;
    let (xml, _) = original.to_xml_with_limit(usize::MAX);
    let written = rewritten(&res, &xml)?;
    if written.content()? != original.content()? || written.name != original.name {
        bail!("the content differs");
    }
    if written.to_xml_with_limit(usize::MAX) != (xml, Vec::new()) {
        bail!("the XML differs");
    }
    Ok(written.same_blocks(&original))
}

/// The meta resource `res` written anew from `xml`, as read back.
fn rewritten(res: &rage_resource::Resource, xml: &str) -> Result<rage_formats::meta::Meta> {
    use rage_formats::meta;
    Ok(meta::parse(&rage_resource::Resource::from_rsc7(&meta::from_xml(res, xml)?)?)?)
}

fn check_meta_resource(data: &[u8], p: &str, c: &mut PsoCounts) {
    match meta_round_trip(data) {
        Ok(true) => c.meta_same += 1,
        Ok(false) => c.meta_content += 1,
        Err(e) => c.errors.push(format!("{p}: {e:#}")),
    }
}

fn check_pso(a: &Rpf7, id: EntryId, p: &str, c: &mut PsoCounts) {
    let data = match a.read(id) {
        Ok(d) => d,
        Err(err) => return c.errors.push(format!("{p}: {err}")),
    };
    if data.starts_with(b"RSC7") {
        return check_meta_resource(&data, p, c);
    }
    if !rage_formats::pso::is_pso(&data) {
        return;
    }
    match pso_round_trip(&data, false) {
        Ok(PsoRoundTrip::Identical) => c.same += 1,
        Ok(PsoRoundTrip::SameXml) => c.xml += 1,
        Ok(PsoRoundTrip::Unreadable) => c.unreadable += 1,
        Err(err) => c.errors.push(format!("{p}: {err}")),
    }
}

pub(crate) fn cmd_verify_meta_rebuild(game_dir: &Path, within: &str, keys: Option<Arc<GtaVKeys>>) -> Result<()> {
    let starts = archive_roots(game_dir, within, keys)?;
    let started = Instant::now();
    let (t, errors) = check_entries(
        &starts,
        |e| !(e.is_dir() || e.is_archive()) && openrage_app::metadata::is_metadata(&e.name),
        check_pso,
    );
    print_failures(&errors, 40);
    outln!(
        "{} meta resources: {} written anew with the same blocks, {} with the same content in other blocks",
        t.meta_same + t.meta_content,
        t.meta_same,
        t.meta_content
    );
    outln!(
        "{} PSO files: {} identical, {} with other bytes but the same XML, {} not fully readable \
         (skipped); {} errors in all ({:.1}s)",
        t.same + t.xml + t.unreadable,
        t.same,
        t.xml,
        t.unreadable,
        errors.len(),
        started.elapsed().as_secs_f32()
    );
    if !errors.is_empty() {
        bail!("{} files do not convert back", errors.len());
    }
    Ok(())
}
