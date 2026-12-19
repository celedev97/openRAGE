//! `openrage map`: map files and GTA IV placement files as scenes, and how many of their objects have a model.

use crate::*;

pub(crate) fn cmd_map(
    game_dir: &Path,
    path: Option<&str>,
    render: Option<&Path>,
    yaw: f32,
    export: Option<&Path>,
    check: bool,
    keys: Option<Arc<GtaVKeys>>,
) -> Result<()> {
    let started = Instant::now();
    let Some(scene) = load_map_scene(game_dir, path, check, keys, started)? else { return Ok(()) };
    let path = path.unwrap_or("map");
    eprintln!();
    print_map_summary(path, &scene, "archetypes without a model", started);
    show_map_scene(path, &scene, MapOutput { render, yaw, export })
}

/// What `openrage map` writes besides the summary.
struct MapOutput<'a> {
    render: Option<&'a Path>,
    yaw: f32,
    export: Option<&'a Path>,
}

/// The extent of a loaded scene, then its glTF export and its picture.
fn show_map_scene(path: &str, scene: &openrage_app::world::MapScene, output: MapOutput) -> Result<()> {
    let looks: Vec<openrage_app::models::Look> = scene.models.iter().map(|(_, m, _)| m.default_look()).collect();
    let items: Vec<(&openrage_app::models::LoadedModel, &openrage_app::models::Look, &[rage_formats::math::Mat4])> =
        scene.models.iter().zip(&looks).map(|((_, m, t), l)| (m, l, t.as_slice())).collect();
    let (lo, hi) = openrage_app::world::scene_bounds(&items).context("nothing to show")?;
    let center = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, lo[2]];
    outln!(
        "extent {:.0} × {:.0} × {:.0} m around ({:.0}, {:.0}, {:.0})",
        hi[0] - lo[0],
        hi[1] - lo[1],
        hi[2] - lo[2],
        center[0],
        center[1],
        center[2]
    );
    if let Some(out) = output.export {
        export_map(path, &items, center, out)?;
    }
    if let Some(out) = output.render {
        render_map(out, scene, &looks, (lo, hi), output.yaw)?;
    }
    Ok(())
}

/// Writes the scene as one glTF file, named after the map file.
fn export_map(
    path: &str,
    items: &[(&openrage_app::models::LoadedModel, &openrage_app::models::Look, &[rage_formats::math::Mat4])],
    center: [f32; 3],
    out: &Path,
) -> Result<()> {
    let stem = path.rsplit('/').next().unwrap_or(path).split('.').next().unwrap_or("map");
    let glb = openrage_app::models::scene_to_glb(stem, items, center).context("nothing to export")?;
    fs::write(out, &glb)?;
    outln!("Wrote {} ({})", out.display(), human(glb.len() as u64));
    Ok(())
}

/// Loads the scene of a map file (GTA VI: around it or the overview); `None` after `--check` has run.
fn load_map_scene(
    game_dir: &Path,
    path: Option<&str>,
    check: bool,
    keys: Option<Arc<GtaVKeys>>,
    started: Instant,
) -> Result<Option<openrage_app::world::MapScene>> {
    use openrage_app::world;
    if openrage_app::detect::game_of(game_dir, &["gta6"]) == Some(openrage_app::batch::Game::Gta6) {
        return gta6_map_scene(game_dir, path, check).map(Some);
    }
    let w = world::load(game_dir, keys.clone())?;
    let files = world::files(game_dir)?;
    if check {
        check_maps(game_dir, &w, &files, keys, started)?;
        return Ok(None);
    }
    let path = path.context("which map file? (or --check for all)")?;
    let scene =
        world::load_map(&w, &files, game_dir, keys, path, &|done, total| show_progress("loading models", done, total))?;
    Ok(Some(scene))
}

fn show_progress(what: &str, done: usize, total: usize) {
    if done.is_multiple_of(25) || done == total {
        eprint!("\r{what}: {done}/{total}    ");
    }
}

fn gta6_map_scene(game_dir: &Path, path: Option<&str>, check: bool) -> Result<openrage_app::world::MapScene> {
    if check {
        bail!("--check is not supported for GTA VI yet");
    }
    match path {
        Some(path) => openrage_app::gta6_world::place(game_dir, path, openrage_app::gta6_world::AROUND, &show_progress),
        None => openrage_app::gta6_world::overview(game_dir, &show_progress),
    }
}

/// The objects and models of a scene; `missing` names the models not found.
fn print_map_summary(path: &str, scene: &openrage_app::world::MapScene, missing: &str, started: Instant) {
    let placed: usize = scene.models.iter().map(|(_, _, t)| t.len()).sum();
    outln!(
        "{}: {} objects, {} models loaded ({placed} placed), {} {missing} ({:.1}s)",
        path,
        scene.objects,
        scene.models.len(),
        scene.missing.len(),
        started.elapsed().as_secs_f32()
    );
    for (name, n) in scene.missing.iter().take(10) {
        outln!("  no model: {n:>3} × {name}");
    }
}

/// Software-renders the whole scene to a PNG.
fn render_map(
    out: &Path,
    scene: &openrage_app::world::MapScene,
    looks: &[openrage_app::models::Look],
    (lo, hi): ([f32; 3], [f32; 3]),
    yaw: f32,
) -> Result<()> {
    use openrage_app::render;
    let materials: Vec<render::Materials> = scene.models.iter().map(|(_, m, _)| render::Materials::new(m)).collect();
    let mut soft = Vec::new();
    for (((_, m, ts), l), mat) in scene.models.iter().zip(looks).zip(&materials) {
        for t in ts {
            soft.push(render::SceneItem { model: m, look: l, materials: mat, transform: *t, skin: None });
        }
    }
    let camera = render::orbit_camera(lo, hi, render::View { yaw: yaw.to_radians(), ..Default::default() });
    let rgba = render::render_scene(&soft, &camera, 1280, 800);
    fs::write(out, rage_formats::png(1280, 800, &rgba)?)?;
    outln!("Rendered {}", out.display());
    Ok(())
}

/// A GTA IV placement file (`.wpl`) as a scene: summary, glTF export, picture.
/// With `check`, every placement file of the game: how many objects have a model.
pub(crate) fn cmd_map_gta4(
    game_dir: &Path,
    path: Option<&str>,
    render: Option<&Path>,
    yaw: f32,
    export: Option<&Path>,
    check: bool,
) -> Result<()> {
    use openrage_app::gta4;
    let started = Instant::now();
    if check {
        return check_maps_gta4(game_dir, started);
    }
    let path = path.context("which placement file (.wpl)? (or --check for all)")?;
    let scene = gta4::load_map(game_dir, path, &|done, total| {
        if done % 25 == 0 || done == total {
            eprint!("\rloading models: {done}/{total}");
        }
    })?;
    eprintln!();
    print_map_summary(path, &scene, "models not found", started);
    show_map_scene(path, &scene, MapOutput { render, yaw, export })
}

/// Every GTA IV placement file, on disk and in the archives, with its path.
fn gta4_placement_files(game_dir: &Path) -> Result<Vec<(String, Vec<u8>)>> {
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut disk = Vec::new();
    collect_archives(game_dir, &["wpl"], &mut disk);
    for p in disk {
        let rel = p.strip_prefix(game_dir).unwrap_or(&p).to_string_lossy().replace('\\', "/");
        files.push((rel, fs::read(&p)?));
    }
    let (starts, _) = gta4_starts(game_dir, "")?;
    for (prefix, a, root) in &starts {
        vfs::walk_gta4(a, *root, prefix, &mut |id, p| {
            if a.entry(id).name.to_ascii_lowercase().ends_with(".wpl")
                && let Ok(d) = a.read(id)
            {
                files.push((p.to_owned(), d));
            }
        });
    }
    Ok(files)
}

/// The objects of GTA IV placement files, and those without a model.
struct PlacedObjects<'a> {
    game_dir: &'a Path,
    index: &'a openrage_app::gta4::TextureIndex,
    objects: usize,
    unnamed: usize,
    no_file: usize,
    interiors: usize,
    missing: std::collections::HashMap<String, usize>,
}

impl PlacedObjects<'_> {
    fn check(&mut self, name: &str) {
        self.objects += 1;
        // Without a name (counted by the caller) or without a file.
        if !name.is_empty() && self.index.model_source(name, self.game_dir, self.game_dir).is_none() {
            self.no_file += 1;
            *self.missing.entry(name.to_owned()).or_default() += 1;
        }
    }

    fn add_file(&mut self, data: &[u8]) {
        let Ok(wpl) = rage_formats::wpl::parse(data) else { return };
        let index = self.index;
        for i in &wpl.instances {
            // An interior: the objects inside it.
            if let Some(inside) = index.mlo_entities(i.model_hash) {
                self.interiors += 1;
                inside.iter().for_each(|e| self.check(&e.model));
                continue;
            }
            match index.model_name(i.model_hash) {
                None => {
                    self.check("");
                    self.unnamed += 1;
                }
                Some(n) => self.check(&n),
            }
        }
    }
}

/// Every GTA IV placement file: how many of its objects name a model the
/// game's `.ide` files define and an archive holds.
pub(crate) fn check_maps_gta4(game_dir: &Path, started: Instant) -> Result<()> {
    let index = openrage_app::gta4::texture_index(game_dir);
    let files = gta4_placement_files(game_dir)?;
    let mut placed = PlacedObjects {
        game_dir,
        index: &index,
        objects: 0,
        unnamed: 0,
        no_file: 0,
        interiors: 0,
        missing: Default::default(),
    };
    for (_, data) in &files {
        placed.add_file(data);
    }
    let PlacedObjects { objects, unnamed, no_file, interiors, missing, .. } = placed;
    let mut missing: Vec<(String, usize)> = missing.into_iter().collect();
    missing.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    for (name, n) in missing.iter().take(15) {
        outln!("  no model file: {n:>4} × {name}");
    }
    outln!(
        "{} placement files, {objects} objects ({interiors} interiors expanded): {} with a model, {unnamed} with an unknown model name, {no_file} whose model was not found ({:.1}s)",
        files.len(),
        objects - unnamed - no_file,
        started.elapsed().as_secs_f32()
    );
    Ok(())
}

/// Every map file: how many of its objects have a model.
pub(crate) fn check_maps(
    game_dir: &Path,
    w: &openrage_app::world::World,
    files: &openrage_app::world::Files,
    keys: Option<Arc<GtaVKeys>>,
    started: Instant,
) -> Result<()> {
    use rayon::prelude::*;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let done = AtomicUsize::new(0);
    let total = w.maps.len();
    let results: Vec<Option<(usize, Vec<String>)>> = w
        .maps
        .par_iter()
        .map(|(vpath, _, _)| {
            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
            if n.is_multiple_of(500) || n == total {
                eprint!("\r{n}/{total} map files");
            }
            let xml = openrage_app::world::read_map(game_dir, keys.clone(), vpath)?;
            let placed = openrage_app::world::scene_entities(w, &xml);
            let missing = placed
                .iter()
                .filter(|p| !files.models.contains_key(&p.archetype))
                .map(|p| p.archetype.clone())
                .collect();
            Some((placed.len(), missing))
        })
        .collect();
    eprintln!();
    let unreadable = results.iter().filter(|r| r.is_none()).count();
    let (mut objects, mut missing_n) = (0usize, 0usize);
    let mut missing: HashMap<String, usize> = HashMap::new();
    let mut empty = 0;
    for (n, m) in results.into_iter().flatten() {
        objects += n;
        if n == 0 {
            empty += 1;
        }
        missing_n += m.len();
        for a in m {
            *missing.entry(a).or_default() += 1;
        }
    }
    outln!(
        "{total} map files ({unreadable} unreadable, {empty} without objects to show), {objects} objects; \
         {missing_n} objects ({} archetypes) without a model",
        missing.len()
    );
    let mut top: Vec<(String, usize)> = missing.into_iter().collect();
    top.sort_by_key(|t| std::cmp::Reverse(t.1));
    for (name, n) in top.iter().take(15) {
        outln!("  {n:>5} × {name}");
    }
    eprintln!("{:.1} s", started.elapsed().as_secs_f32());
    Ok(())
}
