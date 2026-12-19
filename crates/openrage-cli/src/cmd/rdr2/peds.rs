//! `openrage rdr2-ped`: Red Dead Redemption 2's peds, their outfits and the files of their parts.

use crate::*;

pub(crate) fn cmd_rdr2_ped(
    game: &Path,
    name: Option<&str>,
    outfit: Option<usize>,
    check: bool,
    load: bool,
) -> Result<()> {
    use openrage_app::metaped;
    if !(openrage_app::detect::game_of(game, &["rdr2"]) == Some(openrage_app::batch::Game::Rdr2)) {
        bail!("{} is not a Red Dead Redemption 2 folder", game.display());
    }
    let started = Instant::now();
    let peds = metaped::ped_list(game)?;
    let Some(name) = name.filter(|_| !check) else {
        if !check {
            print_ped_list(&peds);
            return Ok(());
        }
        return if load { load_rdr2_peds(game, &peds, started) } else { check_rdr2_peds(game, &peds, started) };
    };
    print_ped(game, &peds, name, outfit)?;
    eprintln!("{:.2} s", started.elapsed().as_secs_f64());
    Ok(())
}

/// One ped: its base skeleton and its outfits (or the one asked for) with their parts.
fn print_ped(game: &Path, peds: &[openrage_app::metaped::Ped], name: &str, outfit: Option<usize>) -> Result<()> {
    use openrage_app::metaped;
    let finder = PedFinder::new(game)?;
    match peds.iter().find(|p| p.name.eq_ignore_ascii_case(name)) {
        Some(p) => outln!("{}: base skeleton {}", p.name, metaped::base_fragment(p)),
        None => outln!("{name}: not in the ped list"),
    }
    let outfits = metaped::load_outfits(game, &finder.index, name)?;
    outln!("{} outfits", outfits.len());
    for (k, o) in outfits.iter().enumerate().filter(|(k, _)| outfit.is_none_or(|n| n == *k)) {
        outln!("outfit {k}: {} parts, {} face shape values", o.assets.len(), o.expressions.len());
        for a in &o.assets {
            finder.print_part(a);
        }
    }
    Ok(())
}

fn print_ped_list(peds: &[openrage_app::metaped::Ped]) {
    for p in peds {
        outln!("{:<40} {}", p.name, p.base);
    }
    outln!("{} peds", peds.len());
}

/// Finds the files of a ped's parts, for showing and checking them.
pub(crate) struct PedFinder {
    pub(crate) index: Arc<openrage_app::metaped::AssetIndex>,
    pub(crate) textures: Arc<openrage_app::rdr2::TextureIndex>,
    pub(crate) palettes: Vec<(u32, String)>,
}

impl PedFinder {
    fn new(game: &Path) -> Result<PedFinder> {
        use openrage_app::metaped;
        let textures = openrage_app::rdr2::texture_index(game)
            .context("no texture index yet: run `openrage rdr2-names <game folder>` first")?;
        let built = std::sync::atomic::AtomicBool::new(false);
        let index = metaped::index(game, |done, total| {
            built.store(true, std::sync::atomic::Ordering::Relaxed);
            if done % 500 == 0 || done == total {
                eprint!("\rindexing the peds' models: {done}/{total} dictionaries");
            }
        })
        .context("no RDR2 keys yet: run `openrage rdr2-keys` first")?;
        if built.into_inner() {
            eprintln!();
        }
        let palettes = metaped::palettes(game)?;
        Ok(PedFinder { index, textures, palettes })
    }

    /// The name of a hash (or the hash), and whether the file was found.
    fn show(hash: u32, found: bool) -> String {
        let name = rage_formats::names::value(hash);
        if found { name } else { format!("{name} (missing)") }
    }

    fn model(&self, hash: u32) -> String {
        match self.index.drawable(hash) {
            Some(d) if hash != 0 => {
                let file = d.file.chain.last().map(|h| rage_formats::names::value(*h)).unwrap_or_default();
                format!("{} (in {file}.ydd #{})", rage_formats::names::value(hash), d.index)
            }
            _ => Self::show(hash, hash == 0),
        }
    }

    fn texture(&self, hash: u32) -> String {
        if hash == 0 {
            return "-".into();
        }
        match self.textures.name_of(hash) {
            Some(n) => n.to_owned(),
            None => Self::show(hash, false),
        }
    }

    fn palette(&self, hash: u32) -> String {
        match self.palettes.iter().find(|(h, _)| *h == hash) {
            Some((_, n)) => n.clone(),
            None => Self::show(hash, false),
        }
    }

    /// One part of an outfit: its model, textures, material and palette.
    fn print_part(&self, a: &openrage_app::metaped::Asset) {
        outln!("  {}", self.model(a.drawable));
        outln!(
            "    albedo {}  normal {}  material {}",
            self.texture(a.albedo),
            self.texture(a.normal),
            rage_formats::names::value(a.material)
        );
        if a.palette != 0 {
            outln!("    palette {}  tints {:?}", self.palette(a.palette), a.tints);
        }
    }

    /// Notes what of one part of a ped's outfit is not found.
    fn check_part(&self, a: &openrage_app::metaped::Asset, ped: &str, note: &mut impl FnMut(&'static str, String)) {
        use rage_formats::names::value;
        if a.drawable == 0 {
            note("part without model", ped.to_owned());
        } else if self.index.drawable(a.drawable).is_none() {
            note("model", format!("{} ({})", value(a.drawable), ped));
        }
        for (hash, what) in [(a.albedo, "albedo texture"), (a.normal, "normal texture")] {
            if hash != 0 && self.textures.find_hash(hash).is_none() {
                note(what, format!("{} ({})", value(hash), ped));
            }
        }
        if a.palette != 0 && !self.palettes.iter().any(|(h, _)| *h == a.palette) {
            note("palette", format!("{} ({})", value(a.palette), ped));
        }
    }
}

/// Puts every ped together (its first outfit) as the viewer does: parts,
/// skeleton and textures; reports what fails or stays untextured.
pub(crate) fn load_rdr2_peds(game: &Path, peds: &[openrage_app::metaped::Ped], started: Instant) -> Result<()> {
    use rayon::prelude::*;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    PedFinder::new(game)?; // builds the index first, once
    let done = AtomicUsize::new(0);
    let failed: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let (parts, shaders, untextured, no_skeleton) =
        (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
    // A few at a time: a ped takes a few hundred MB while it is read.
    let pool = rayon::ThreadPoolBuilder::new().num_threads(4).build()?;
    pool.install(|| {
        peds.par_iter().for_each(|p| {
            match openrage_app::models::load_rdr2_ped(game, &p.name, 0) {
                Ok(m) => {
                    parts.fetch_add(m.parts.len(), Ordering::Relaxed);
                    if m.skeleton.is_none() {
                        no_skeleton.fetch_add(1, Ordering::Relaxed);
                    }
                    for (_, d) in &m.drawables {
                        for s in &d.shaders {
                            shaders.fetch_add(1, Ordering::Relaxed);
                            if s.base_texture().is_none_or(|t| m.texture(d, t).is_none()) {
                                untextured.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                    }
                }
                Err(e) => failed.lock().unwrap().push(format!("{}: {e:#}", p.name)),
            }
            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
            eprint!("\r{n}/{} peds", peds.len());
        })
    });
    eprintln!();
    let failed = failed.into_inner().unwrap();
    outln!(
        "{} peds put together, {} parts; {} of {} shaders without their colour texture; {} without a skeleton",
        peds.len() - failed.len(),
        parts.into_inner(),
        untextured.into_inner(),
        shaders.into_inner(),
        no_skeleton.into_inner()
    );
    outln!("{} failed", failed.len());
    for f in failed.iter().take(20) {
        outln!("  {f}");
    }
    eprintln!("{:.1} s", started.elapsed().as_secs_f64());
    Ok(())
}

/// Checks every ped: its outfit file, every part's model and textures, its palette.
pub(crate) fn check_rdr2_peds(game: &Path, peds: &[openrage_app::metaped::Ped], started: Instant) -> Result<()> {
    let finder = PedFinder::new(game)?;
    let (outfit_files, models) = finder.index.counts();
    eprintln!("{outfit_files} outfit files, {models} models indexed ({:.1} s)", started.elapsed().as_secs_f64());
    let mut check = PedCheck::default();
    for (n, p) in peds.iter().enumerate() {
        eprint!("\r{}/{} peds", n + 1, peds.len());
        check.add(game, &finder, p);
    }
    eprintln!();
    outln!("{} peds, {} outfits, {} parts", peds.len(), check.outfits, check.parts);
    if check.missing.is_empty() {
        outln!("all parts found");
    }
    for (what, (count, example)) in &check.missing {
        outln!("missing {what}: {count} (e.g. {example})");
    }
    eprintln!("{:.1} s", started.elapsed().as_secs_f64());
    Ok(())
}

/// What `check_rdr2_peds` counts.
#[derive(Default)]
struct PedCheck {
    outfits: usize,
    parts: usize,
    /// Problem → (count, example).
    missing: std::collections::BTreeMap<&'static str, (usize, String)>,
}

impl PedCheck {
    fn note(&mut self, what: &'static str, example: String) {
        self.missing.entry(what).or_insert((0, example)).0 += 1;
    }

    /// One ped: its outfit file and every part of its outfits.
    fn add(&mut self, game: &Path, finder: &PedFinder, p: &openrage_app::metaped::Ped) {
        let list = match openrage_app::metaped::load_outfits(game, &finder.index, &p.name) {
            Ok(l) => l,
            Err(e) => return self.note("outfit file", format!("{}: {e:#}", p.name)),
        };
        if list.is_empty() {
            self.note("ped without outfits", p.name.clone());
        }
        self.outfits += list.len();
        for a in list.iter().flat_map(|o| &o.assets) {
            self.parts += 1;
            finder.check_part(a, &p.name, &mut |what, example| self.note(what, example));
        }
    }
}
