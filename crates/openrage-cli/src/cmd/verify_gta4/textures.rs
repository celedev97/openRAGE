//! `openrage verify --textures` for GTA IV: texture dictionaries and models with textures of their own.

use super::*;

/// Parses every GTA IV texture dictionary (`.wtd`) and decodes every texture.
#[derive(Default)]
struct TextureStats {
    dicts: usize,
    textures: usize,
    decoded: usize,
    rebuilt: usize,
    models: usize,
    identical: usize,
    formats: std::collections::BTreeMap<String, usize>,
    errors: Vec<String>,
}

impl CheckStats for TextureStats {
    fn merge(&mut self, s: TextureStats) {
        self.dicts += s.dicts;
        self.textures += s.textures;
        self.decoded += s.decoded;
        self.rebuilt += s.rebuilt;
        self.models += s.models;
        self.identical += s.identical;
        self.errors.extend(s.errors);
        for (k, v) in s.formats {
            *self.formats.entry(k).or_default() += v;
        }
    }

    fn take_errors(&mut self) -> Vec<String> {
        std::mem::take(&mut self.errors)
    }
}

/// A parsed GTA IV texture dictionary with what its rebuild needs.
struct Gta4Dict {
    kind: u32,
    flags: u32,
    res: rage_resource::Resource,
    root: u64,
    dict: rage_formats::ytd::TextureDictionary,
    /// A model (`.wdr`) with textures of its own.
    model: bool,
}

/// Reads and parses a dictionary or model; `None` for a model without textures of its own.
fn read_gta4_dict(a: &rage_rpf::Gta4Archive, id: rage_rpf::Gta4EntryId, model: bool) -> Result<Option<Gta4Dict>> {
    let raw = a.read(id)?;
    let (kind, flags) = rage_resource::rsc5_header(&raw).context("no RSC5 header")?;
    let res = rage_resource::Resource::from_rsc5(&raw)?;
    let root = if model {
        rage_formats::wdr::embedded_textures(&res, rage_resource::Resource::ROOT).map(|e| e.root)
    } else {
        Some(rage_resource::Resource::ROOT)
    };
    let Some(root) = root else { return Ok(None) };
    let dict = rage_formats::ytd::parse_gta4_at(&res, root)?;
    Ok(Some(Gta4Dict { kind, flags, res, root, dict, model }))
}

/// The textures of a dictionary in a form that can be compared.
fn texture_key(d: &rage_formats::ytd::TextureDictionary) -> impl PartialEq {
    let mut v: Vec<_> =
        d.textures.iter().map(|t| (t.name.clone(), t.width, t.height, t.levels, t.format, t.data.clone())).collect();
    v.sort_by(|x, y| x.0.cmp(&y.0));
    v
}

/// No texture of a written dictionary may cross a page of its resource.
fn check_pages(file: &[u8], d: &rage_formats::ytd::TextureDictionary) -> Result<(), rage_resource::ResourceError> {
    let (_, flags) = rage_resource::rsc5_header(file).unwrap_or_default();
    let pages = rage_resource::rsc5::Pages::graphics(flags);
    for (t, s) in d.textures.iter().zip(&d.stored) {
        let at = s.data_ptr.saturating_sub(0x6000_0000) as usize;
        if !pages.contain(at..at + t.data.len()) {
            return Err(rage_resource::ResourceError::Format(format!("{} crosses a page", t.name)));
        }
    }
    Ok(())
}

/// The writer's rebuild must read back to the same textures.
fn check_texture_rebuild(d: &Gta4Dict, p: &str, s: &mut TextureStats) {
    let Gta4Dict { kind, flags, res, root, dict, model } = d;
    let mut same_memory = false;
    let check = if *model {
        rage_formats::wtd_write::rebuild_embedded(res, *kind, *flags, *root, dict)
            .and_then(|file| rage_resource::Resource::from_rsc5(&file))
            .and_then(|r| {
                // Nothing changed: the model must come out byte for byte.
                same_memory = r.system == res.system && r.graphics == res.graphics;
                rage_formats::ytd::parse_gta4_at(&r, *root)
            })
    } else {
        rage_formats::wtd_write::rebuild(res, *kind, *flags, dict).and_then(|file| {
            let back = rage_formats::ytd::parse_gta4(&rage_resource::Resource::from_rsc5(&file)?)?;
            check_pages(&file, &back)?;
            Ok(back)
        })
    };
    s.identical += same_memory as usize;
    match check {
        Ok(back) if back.errors.is_empty() && texture_key(&back) == texture_key(dict) => s.rebuilt += 1,
        Ok(_) => s.errors.push(format!("{p}: rebuilt dictionary differs")),
        Err(e) => s.errors.push(format!("{p}: rebuild failed: {e}")),
    }
}

/// Counts the textures of a dictionary and decodes each one.
fn decode_textures(dict: &rage_formats::ytd::TextureDictionary, p: &str, s: &mut TextureStats) {
    for t in &dict.textures {
        s.textures += 1;
        *s.formats.entry(t.format.name()).or_default() += 1;
        match t.to_rgba() {
            Some(_) => s.decoded += 1,
            None => s.errors.push(format!("{p}/{}: cannot decode {}", t.name, t.format.name())),
        }
    }
}

fn check_gta4_texture_entry(
    rebuild: bool,
    a: &rage_rpf::Gta4Archive,
    id: rage_rpf::Gta4EntryId,
    p: &str,
    s: &mut TextureStats,
) {
    let e = a.entry(id);
    let lower = e.name.to_ascii_lowercase();
    // Texture dictionaries, and models (.wdr) with textures of their own.
    let model = lower.ends_with(".wdr");
    if e.resource_type().is_none() || !(lower.ends_with(".wtd") || model) {
        return;
    }
    let d = match read_gta4_dict(a, id, model) {
        Ok(Some(d)) => d,
        Ok(None) => return,
        Err(err) => return s.errors.push(format!("{p}: {err:#}")),
    };
    s.dicts += 1;
    s.models += model as usize;
    s.errors.extend(d.dict.errors.iter().map(|err| format!("{p}: {err}")));
    if rebuild && d.dict.errors.is_empty() {
        check_texture_rebuild(&d, p, s);
    }
    decode_textures(&d.dict, p, s);
}

fn print_texture_summary(total: &TextureStats, errors: &[String], rebuild: bool, started: Instant) {
    print_failures(errors, 50);
    let formats: Vec<String> = total.formats.iter().map(|(f, n)| format!("{f} {n}")).collect();
    outln!("formats: {}", formats.join(", "));
    if rebuild {
        outln!("{} dictionaries rebuilt and read back identically", total.rebuilt);
        outln!(
            "{} of {} models with textures rebuilt byte for byte (unchanged textures keep their place)",
            total.identical,
            total.models
        );
    }
    outln!(
        "{} texture dictionaries ({} in models), {} textures, {} decoded, {} errors ({:.1}s)",
        total.dicts,
        total.models,
        total.textures,
        total.decoded,
        errors.len(),
        started.elapsed().as_secs_f32()
    );
}

pub(crate) fn cmd_verify_gta4_textures(game_dir: &Path, within: &str, rebuild: bool) -> Result<()> {
    let (starts, open_errors) = gta4_starts(game_dir, within)?;
    let started = Instant::now();
    let (total, errors) =
        check_gta4_entries(&starts, open_errors, not_dir, |a, id, p, s| check_gta4_texture_entry(rebuild, a, id, p, s));
    print_texture_summary(&total, &errors, rebuild, started);
    fail_on_errors(&errors)
}
