//! Model previews, the viewer window, animations and exporting models.

use crate::*;
use anyhow::Context as _;

/// A loaded model ready to be rendered.
pub(crate) struct ModelPreview {
    pub(crate) loaded: openrage_app::models::LoadedModel,
    /// Shown parts and material colours (shared by the preview and viewer windows).
    pub(crate) look: std::sync::RwLock<openrage_app::models::Look>,
    pub(crate) materials: openrage_app::render::Materials,
    pub(crate) name: String,
}

pub(crate) fn start_model_preview(ui: &AppWindow, vpath: String, info: Meta, generation: u64) {
    let Some((game_dir, keys, counter)) =
        with_app(|a| a.game_dir.clone().map(|d| (d, a.keys.clone(), Arc::clone(&a.preview_generation))))
    else {
        return;
    };
    ui.set_preview_loading(true);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let extra =
            if browser::is_particles(&vpath) { particle_rows(&game_dir, keys.clone(), &vpath) } else { Meta::new() };
        let result = load_model_preview(&game_dir, keys, &vpath);
        if counter.load(Ordering::SeqCst) != generation {
            return;
        }
        let _ = weak.upgrade_in_event_loop(move |ui| {
            if counter.load(Ordering::SeqCst) != generation {
                return;
            }
            preview_loaded(&ui);
            match result {
                Ok(m) => {
                    let mut meta = info.clone();
                    meta.extend(extra.iter().cloned());
                    show_model_preview(&ui, m, meta);
                }
                Err(e) => {
                    let mut meta = info.clone();
                    // Particle dictionaries without models still have effects to show.
                    if extra.is_empty() {
                        meta.push(kv("Error", format!("Cannot read the model: {e:#}")));
                    } else {
                        meta.extend(extra.iter().cloned());
                    }
                    set_meta(&ui, &meta);
                }
            }
        });
    });
}

/// Shows a loaded model in the preview pane, with its counts in the info panel.
pub(crate) fn show_model_preview(ui: &AppWindow, m: ModelPreview, mut meta: Meta) {
    let l = &m.loaded;
    // A model with textures of its own (GTA IV .wdr, GTA V .ydr/.yft/.ydd): offer to open them.
    let selected_wdr = with_app(|a| {
        let l = a.listing.as_ref()?;
        let item = &l.items[a.selected?];
        openrage_app::textures::is_model(&item.name).then(|| browser::join(&l.vpath, &item.name))
    });
    // Textures of all its drawables (a .ydd has a list per drawable), each name once.
    let mut names: Vec<String> = l
        .drawables
        .iter()
        .filter_map(|(_, d)| d.textures.as_ref())
        .flat_map(|t| t.textures.iter().map(|x| x.name.to_ascii_lowercase()))
        .collect();
    names.sort();
    names.dedup();
    let own = if selected_wdr.is_some() { names.len() } else { 0 };
    ui.set_model_textures(own as i32);
    with_app(|a| a.model_textures_path = selected_wdr.filter(|_| own > 0));
    let (mut meshes, mut shaders, mut textured) = (0, 0, 0);
    let vis = l.default_visibility();
    for (_, d) in l.shown(&vis) {
        meshes += d.meshes.len();
        shaders += d.shaders.len();
        textured += d.shaders.iter().filter(|s| s.base_texture().is_some_and(|t| l.texture(d, t).is_some())).count();
    }
    let shown = vis.iter().filter(|v| **v).count();
    if l.parts.len() > 1 {
        meta.push(kv("Parts", format!("{shown} shown of {}", l.parts.len())));
    }
    meta.push(kv("Meshes", meshes));
    meta.push(kv("Vertices", grouped(l.vertex_count(&vis))));
    meta.push(kv("Triangles", grouped(l.triangle_count(&vis))));
    meta.push(kv("Textured", format!("{textured} of {shaders} shaders")));
    set_meta(ui, &meta);
    with_app(|a| {
        a.model = Some(Arc::new(m));
        a.model_view = openrage_app::render::View::default();
    });
    ui.set_model_mode(true);
    render_model(ui);
    if with_app(|a| std::mem::take(&mut a.pending_viewer)) {
        open_viewer(ui);
    }
}

/// Summary rows of a particle dictionary: counts and the first effect names.
pub(crate) fn particle_rows(game_dir: &Path, keys: Option<Arc<GtaVKeys>>, vpath: &str) -> Meta {
    let read = || -> anyhow::Result<rage_formats::ypt::ParticleDictionary> {
        let (node, _) = rage_mods::resolve(game_dir, vpath, keys)?;
        let res = match node {
            Node::ArchiveFile(rpf, id) => rpf.read_resource(id)?,
            // Red Dead Redemption 2.
            Node::Rpf8File(rpf, i) => {
                let entry = rpf.entries().and_then(|e| e.get(i)).context("no such entry")?;
                rpf.read_resource(entry)?
            }
            _ => anyhow::bail!("not in an archive"),
        };
        Ok(rage_formats::ypt::parse(&res)?)
    };
    match read() {
        Ok(p) => {
            let mut rows = vec![
                kv("Effects", p.effects.len()),
                kv("Emitters", p.emitters.len()),
                kv("Particle rules", p.particles.len()),
                kv("Textures", p.textures.as_ref().map_or(0, |t| t.textures.len())),
                kv("Models", p.drawables.len()),
            ];
            let mut names: Vec<&str> = p.effects.iter().map(String::as_str).collect();
            names.sort_unstable();
            let more = if names.len() > 12 { format!(", … ({} in all)", names.len()) } else { String::new() };
            if !names.is_empty() {
                rows.push(kv("Effect names", format!("{}{more}", names[..names.len().min(12)].join(", "))));
            }
            rows.push(note("Double-click to browse its textures; Open in viewer shows its models."));
            rows
        }
        Err(e) => vec![kv("Error", format!("Cannot read the particle dictionary: {e:#}"))],
    }
}

pub(crate) fn load_model_preview(
    game_dir: &Path,
    keys: Option<Arc<GtaVKeys>>,
    vpath: &str,
) -> anyhow::Result<ModelPreview> {
    let mut model = openrage_app::models::load(game_dir, keys.clone(), vpath)?;
    openrage_app::world::add_archetype_textures(game_dir, keys, vpath, &mut model);
    Ok(model_preview(model))
}

/// A loaded model ready to show: default look, materials, a name for exports.
pub(crate) fn model_preview(loaded: openrage_app::models::LoadedModel) -> ModelPreview {
    let materials = openrage_app::render::Materials::new(&loaded);
    let name = match &loaded.ped {
        Some(p) => format!("{}_outfit_{}", p.name.to_ascii_lowercase(), p.outfit),
        None => loaded.drawables.first().map(|(n, _)| n.clone()).unwrap_or_default(),
    };
    let look = std::sync::RwLock::new(loaded.default_look());
    ModelPreview { loaded, look, materials, name }
}

/// Loads a model in the background and opens it in a viewer playing `ycd`.
pub(crate) fn open_model_with_animation(ui: &AppWindow, model: String, ycd: String) {
    open_model(ui, model, Some(ycd));
}

/// Loads a model in the background and opens it in a viewer (playing `ycd`, if given).
pub(crate) fn open_model(ui: &AppWindow, model: String, ycd: Option<String>) {
    let Some((game_dir, keys)) = with_app(|a| a.game_dir.clone().map(|d| (d, a.keys.clone()))) else { return };
    ui.set_status(format!("Opening {model} …").into());
    // The user opened the animation, so that is what is said to be opening.
    let loading = loading::file(ui, ycd.as_deref().unwrap_or(&model));
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let result = load_model_preview(&game_dir, keys.clone(), &model);
        // A cutscene's animation is large: read here, not when the window opens.
        let animation = ycd
            .filter(|_| result.is_ok())
            .map(|vpath| viewer::Animation { dict: openrage_app::anim::load_clips(&game_dir, keys, &vpath), vpath });
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let _loading = loading;
            match result {
                Ok(m) => {
                    let name = model.rsplit('/').next().unwrap_or(&model).to_owned();
                    let (icon, tint) = badges::icon(&name, ItemKind::Resource);
                    let labels = viewer::Labels {
                        heading: name,
                        path: model.clone(),
                        icon: icon.into(),
                        tint,
                        rows: ModelRc::default(),
                    };
                    viewer::open_with(&ui, viewer::Content::Model(Arc::new(m)), labels, animation);
                    ui.set_status(SharedString::new());
                }
                Err(e) => show_error(&ui, format!("Cannot open {model}: {e:#}")),
            }
        });
    });
}

/// Models a clip dictionary can be played on, best first (slow: runs off the
/// UI thread). Candidates come from the names the dictionary and its clips
/// hint at, all peds for human animations and all vehicles for vehicle
/// animations without a named vehicle; they are ranked by how many of the
/// animated bones their skeletons have.
pub(crate) fn suggest_models(game_dir: &Path, keys: Option<Arc<GtaVKeys>>, profile: &suggest::Profile) -> Vec<String> {
    let game = openrage_app::detect::game_of(game_dir, &["gta4", "rdr2"]);
    if game == Some(Game::Gta4) {
        let tags: std::collections::HashSet<u16> =
            profile.animations.iter().flat_map(|(t, _)| t.iter().copied()).collect();
        return openrage_app::gta4::animation_models(game_dir, &tags);
    }
    let Some(index) = index_path(game_dir).filter(|p| p.exists()).and_then(|p| Index::open(&p).ok()) else {
        return Vec::new();
    };
    let named = named_models(&index, profile);
    let mut candidates: Vec<suggest::Candidate> = Vec::new();
    let mut load: Vec<String> = named.clone();
    if game == Some(Game::Rdr2) {
        candidates.extend(rdr2_ped_candidates(&index, game_dir, profile));
    } else if let Some(animal) = &profile.animal {
        load.extend(search_paths(&index, &format!("a_c_{animal}"), 160).into_iter().filter(|v| v.ends_with(".ydd")));
    } else if profile.kinds.contains(&suggest::Kind::Ped) {
        let skeleton = suggest::ped_skeleton();
        candidates.extend(
            ped_models(&index, profile)
                .into_iter()
                .map(|vpath| suggest::Candidate { vpath, tags: Some(skeleton.clone()) }),
        );
    }
    if profile.kinds.contains(&suggest::Kind::Vehicle) && !named.iter().any(|v| v.contains("/vehicles")) {
        load.extend(vehicle_models(&index));
    }
    if profile.kinds.contains(&suggest::Kind::Prop) && named.is_empty() {
        load.extend(prop_models(&index, profile));
    }
    load.sort();
    load.dedup();
    candidates.extend(skeleton_candidates(game_dir, keys, &load));
    let mut ranked = suggest::rank(profile, candidates);
    ranked.truncate(200);
    ranked
}

fn search_paths(index: &Index, query: &str, limit: usize) -> Vec<String> {
    index.search(query, limit, None).map(|r| r.hits.into_iter().map(|h| h.vpath).collect()).unwrap_or_default()
}

fn is_model(v: &str) -> bool {
    let n = v.to_ascii_lowercase();
    (n.ends_with(".ydd") || n.ends_with(".yft") || n.ends_with(".ydr")) && !n.ends_with("_hi.yft")
}

/// Models named exactly like a hint; peds as their drawable dictionary.
fn named_models(index: &Index, profile: &suggest::Profile) -> Vec<String> {
    let mut named: Vec<String> = Vec::new();
    for hint in profile.hints.iter().take(80) {
        let hits: Vec<String> = search_paths(index, hint, 100)
            .into_iter()
            .filter(|v| is_model(v) && suggest::model_stem(v) == *hint)
            .collect();
        let has_ydd = hits.iter().any(|v| v.ends_with(".ydd"));
        named.extend(hits.into_iter().filter(|v| !has_ydd || v.ends_with(".ydd")));
    }
    named
}

/// RDR2's people and animals share bone names: rank them all by their
/// base skeletons (vehicles and objects follow as for GTA V).
fn rdr2_ped_candidates(index: &Index, game_dir: &Path, profile: &suggest::Profile) -> Vec<suggest::Candidate> {
    if !(profile.kinds.contains(&suggest::Kind::Ped) || profile.rdr2_peds) {
        return Vec::new();
    }
    // The game has some 90,000 `.ymt` files; the outfit files are among them.
    let outfits: Vec<String> = search_paths(index, ".ymt", 200_000)
        .into_iter()
        .filter(|v| {
            let (dir, name) = v.rsplit_once('/').unwrap_or(("", v));
            openrage_app::models::is_rdr2_ped_file(name, dir)
        })
        .collect();
    suggest::rdr2_ped_candidates(game_dir, outfits)
}

/// The GTA V peds to try, female ones first for female clips.
fn ped_models(index: &Index, profile: &suggest::Profile) -> Vec<String> {
    // All peds share one skeleton: no need to load each.
    const PREFIXES: [&str; 13] =
        ["a_m_", "a_f_", "s_m_", "s_f_", "g_m_", "g_f_", "u_m_", "u_f_", "ig_", "cs_", "csb_", "mp_", "player_"];
    let mut peds: Vec<String> = search_paths(index, ".ydd", 24000)
        .into_iter()
        .filter(|v| {
            let n = v.rsplit('/').next().unwrap_or(v).to_ascii_lowercase();
            n.ends_with(".ydd")
                && PREFIXES.iter().any(|p| n.starts_with(p))
                && !n.contains("_p.ydd")
                && v.contains("peds")
        })
        .collect();
    // Female clips suggest female peds first.
    peds.sort_by_key(|v| {
        let n = suggest::model_stem(v);
        let is_female = n.contains("_f_") || n.starts_with("a_f") || n.starts_with("s_f");
        (is_female != profile.female, v.starts_with("update"), n)
    });
    // Once each, the base game's copy (sorted before the update's).
    let mut seen = std::collections::HashSet::new();
    peds.retain(|v| seen.insert(suggest::model_stem(v)));
    peds.truncate(150);
    peds
}

/// No vehicle named: try them all (their skeletons are cached).
fn vehicle_models(index: &Index) -> Vec<String> {
    let mut vehicles: Vec<String> = search_paths(index, ".yft", 200_000)
        .into_iter()
        .filter(|v| is_model(v) && v.contains("/vehicles") && !v.contains("vehiclemods"))
        .collect();
    vehicles.sort_by_key(|v| (suggest::model_stem(v), v.starts_with("update"), v.len()));
    vehicles.dedup_by(|a, b| suggest::model_stem(a) == suggest::model_stem(b));
    vehicles
}

/// Objects sharing a word of the dictionary or clip names: the
/// longest that names any model (RDR2's prop clips name models whose
/// file names are not known).
fn prop_models(index: &Index, profile: &suggest::Profile) -> Vec<String> {
    let mut words: Vec<&String> = profile.hints.iter().filter(|h| !h.contains('@')).collect();
    words.sort_by_key(|h| std::cmp::Reverse(h.len()));
    for word in words.into_iter().take(6) {
        let models: Vec<String> = search_paths(index, word, 400).into_iter().filter(|v| is_model(v)).take(80).collect();
        if !models.is_empty() {
            return models;
        }
    }
    Vec::new()
}

/// Reads the skeletons of `load` in parallel.
fn skeleton_candidates(game_dir: &Path, keys: Option<Arc<GtaVKeys>>, load: &[String]) -> Vec<suggest::Candidate> {
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    let chunk = load.len().div_ceil(threads).max(1);
    let mut candidates = Vec::new();
    std::thread::scope(|scope| {
        let jobs: Vec<_> = load
            .chunks(chunk)
            .map(|paths| {
                let keys = keys.clone();
                scope.spawn(move || {
                    paths
                        .iter()
                        .map(|v| suggest::Candidate {
                            vpath: v.clone(),
                            tags: suggest::skeleton_tags(game_dir, keys.clone(), v),
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        for job in jobs {
            candidates.extend(job.join().unwrap_or_default());
        }
    });
    candidates
}

/// The corners of what is shown of a model that stands alone ([`standing`](openrage_app::models::LoadedModel::standing)).
pub(crate) fn standing_bounds(
    model: &openrage_app::models::LoadedModel,
    shown: &[bool],
) -> Option<([f32; 3], [f32; 3])> {
    let (lo, hi) = openrage_app::render::bounds(model, shown)?;
    let [a, b] = [lo, hi].map(|p| rage_formats::math::transform_point(&model.standing(), p));
    Some((std::array::from_fn(|k| a[k].min(b[k])), std::array::from_fn(|k| a[k].max(b[k]))))
}

/// Renders a model into an image of `w × h` pixels: on the GPU if there is
/// one, else with the software renderer. With `grid`, the floor grid and the
/// axes are drawn around it.
pub(crate) fn render_image(
    model: &Arc<ModelPreview>,
    camera: impl FnOnce([f32; 3], [f32; 3]) -> openrage_app::render::Camera,
    skin: Option<&[rage_formats::math::Mat4]>,
    grid: bool,
    (w, h): (usize, usize),
) -> Option<(slint::Image, ModelRc<GizmoAxis>)> {
    let look = model.look.read().ok()?.clone();
    let Some((lo, hi)) = standing_bounds(&model.loaded, &look.parts) else {
        // Nothing shown: an empty (transparent) image.
        let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(w as u32, h as u32);
        return Some((slint::Image::from_rgba8_premultiplied(buffer), ModelRc::default()));
    };
    let camera = camera(lo, hi);
    let gizmo = gizmo_axes(&camera);
    // The grid and the axes are drawn by the GPU renderer only.
    let lines = if grid { crate::grid::lines(lo, hi) } else { Vec::new() };
    if std::env::var_os("OPENRAGE_SOFTWARE_RENDERER").is_none()
        && let Some(img) = gpu::render(model, &look, &camera, skin, &lines, (w as u32, h as u32))
    {
        return Some((img, gizmo));
    }
    let item = openrage_app::render::SceneItem {
        model: &model.loaded,
        look: &look,
        materials: &model.materials,
        transform: model.loaded.standing(),
        skin,
    };
    let rgba = openrage_app::render::render_scene(&[item], &camera, w, h);
    let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&rgba, w as u32, h as u32);
    Some((slint::Image::from_rgba8(buffer), gizmo))
}

/// The world axes as the camera sees them, for the orientation compass.
pub(crate) fn gizmo_axes(camera: &openrage_app::render::Camera) -> ModelRc<GizmoAxis> {
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let axes: Vec<GizmoAxis> = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
        .iter()
        .map(|a| GizmoAxis { dx: dot(*a, camera.right), dy: -dot(*a, camera.up), away: dot(*a, camera.forward) > 0.0 })
        .collect();
    ModelRc::new(VecModel::from(axes))
}

/// Orbit angles that look along an axis (0 = X, 1 = Y, 2 = Z from above).
pub(crate) fn axis_view(axis: i32, current: openrage_app::render::View) -> openrage_app::render::View {
    let mut v = current;
    match axis {
        0 => {
            v.yaw = 0.0;
            v.pitch = 0.0;
        }
        1 => {
            v.yaw = std::f32::consts::FRAC_PI_2;
            v.pitch = 0.0;
        }
        _ => v.pitch = 1.5,
    }
    v
}

/// The size of pictures made for the preview area, in the screen's pixels.
pub(crate) fn preview_pixels(ui: &AppWindow) -> (usize, usize) {
    let scale = ui.window().scale_factor().clamp(0.5, 4.0);
    let pixels = |length: f32| ((length - 16.0).max(64.0) * scale).round() as usize;
    (pixels(ui.get_preview_area_width()), pixels(ui.get_preview_area_height()))
}

/// Renders the current model at the size of the preview area.
pub(crate) fn render_model(ui: &AppWindow) {
    let Some((model, view)) = with_app(|a| a.model.clone().map(|m| (m, a.model_view))) else { return };
    let (w, h) = preview_pixels(ui);
    if let Some((img, gizmo)) =
        render_image(&model, |lo, hi| openrage_app::render::orbit_camera(lo, hi, view), None, false, (w, h))
    {
        ui.set_gizmo(gizmo);
        ui.set_preview_image(img);
        ui.set_has_image(true);
    }
}

/// Opens the selected model or image in its own window (once it has loaded).
pub(crate) fn open_viewer(ui: &AppWindow) {
    if ui.get_model_mode() {
        if let Some(m) = with_app(|a| a.model.clone()) {
            viewer::open(ui, viewer::Content::Model(m));
            return;
        }
    } else if ui.get_has_image() {
        let texture = with_app(|a| preview::image::TextureFile::selected(a));
        viewer::open(ui, viewer::Content::Image(ui.get_preview_image(), texture));
        return;
    }
    if ui.get_preview_loading() {
        with_app(|a| a.pending_viewer = true);
        opens_when_loaded(ui);
        ui.set_status("The viewer opens when the preview has loaded…".into());
    }
}

pub(crate) fn export_gltf(ui: &AppWindow) {
    if let Some(model) = with_app(|a| a.model.clone()) {
        save_glb(model, ui.as_weak());
    }
}

/// Asks for a file name and writes a scene's shown objects as one `.glb`
/// (centred on `center`); reports in the main window.
pub(crate) fn save_scene_glb(
    name: String,
    items: Vec<(Arc<ModelPreview>, openrage_app::models::Look, Vec<rage_formats::math::Mat4>)>,
    center: [f32; 3],
    main: Weak<AppWindow>,
) {
    std::thread::spawn(move || {
        let stem = name.split('.').next().unwrap_or(&name).to_owned();
        let Some(path) = rfd::FileDialog::new()
            .set_title("Export glTF")
            .set_file_name(format!("{stem}.glb"))
            .add_filter("glTF binary", &["glb"])
            .save_file()
        else {
            return;
        };
        let _loading = loading::begin_in(&main, loading::Kind::Work);
        let refs: Vec<(&openrage_app::models::LoadedModel, &openrage_app::models::Look, &[rage_formats::math::Mat4])> =
            items.iter().map(|(p, l, t)| (&p.loaded, l, t.as_slice())).collect();
        let result = openrage_app::models::scene_to_glb(&stem, &refs, center)
            .ok_or_else(|| "nothing visible to export".to_owned())
            .and_then(|glb| std::fs::write(&path, glb).map_err(|e| e.to_string()));
        let message = match result {
            Ok(()) => format!("Exported {}", path.display()),
            Err(e) => failed(format!("Cannot export {stem}: {e}")),
        };
        let _ = main.upgrade_in_event_loop(move |ui| ui.set_status(message.into()));
    });
}

/// Asks for a file name and writes the model as `.glb`; reports in the main window.
pub(crate) fn save_glb(model: Arc<ModelPreview>, main: Weak<AppWindow>) {
    save_glb_with(model, openrage_app::models::GlbOptions::default(), None, main);
}

/// Asks for a file name and writes the model as `.glb` with what `options`
/// chooses; `collision`, when given, goes into a second file beside it
/// (`<name>_collision.glb`). Reports in the main window.
pub(crate) fn save_glb_with(
    model: Arc<ModelPreview>,
    options: openrage_app::models::GlbOptions,
    collision: Option<Arc<ModelPreview>>,
    main: Weak<AppWindow>,
) {
    std::thread::spawn(move || {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Export glTF")
            .set_file_name(format!("{}.glb", model.name))
            .add_filter("glTF binary", &["glb"])
            .save_file()
        else {
            return;
        };
        let _loading = loading::begin_in(&main, loading::Kind::Work);
        let mut result = write_glb(&model, options, &path);
        if let Some(c) = collision.filter(|_| result.is_ok()) {
            let stem = path.file_stem().map_or_else(|| model.name.clone(), |s| s.to_string_lossy().into_owned());
            result = write_glb(&c, options, &path.with_file_name(format!("{stem}_collision.glb")));
        }
        let msg = match result {
            Ok(()) => format!("Exported {}", path.display()),
            Err(e) => failed(format!("Export failed: {e}")),
        };
        let _ = main.upgrade_in_event_loop(move |ui| ui.set_status(msg.into()));
    });
}

/// Writes `model` as `.glb` to `path`.
fn write_glb(
    model: &ModelPreview,
    options: openrage_app::models::GlbOptions,
    path: &std::path::Path,
) -> Result<(), String> {
    let look = model.look.read().map(|l| l.clone()).unwrap_or_else(|_| model.loaded.default_look());
    let glb = openrage_app::models::to_glb_with(&model.loaded, &model.name, &look, options)
        .ok_or_else(|| "nothing visible to export".to_owned())?;
    std::fs::write(path, glb).map_err(|e| e.to_string())
}

/// A format the pictures of a viewer are saved in.
struct PictureFormat {
    /// The title of the file dialog.
    title: &'static str,
    name: &'static str,
    extension: &'static str,
}

const PNG: PictureFormat = PictureFormat { title: "Export to PNG", name: "PNG image", extension: "png" };
const DDS: PictureFormat = PictureFormat { title: "Export to DDS", name: "DDS texture", extension: "dds" };

/// Asks for a file name and saves an image shown in a viewer as PNG.
pub(crate) fn save_png_image(img: &slint::Image, name: String, main: Weak<AppWindow>) {
    let Some(pixels) = img.to_rgba8() else { return };
    let (w, h) = (pixels.width(), pixels.height());
    let rgba = pixels.as_bytes().to_vec();
    save_picture(&PNG, name, main, move || rage_formats::png(w, h, &rgba).map_err(|e| e.to_string()));
}

/// Asks for a file name and saves the texture shown in a viewer as DDS: the game's format, with all its mipmaps.
pub(crate) fn save_dds_texture(texture: preview::image::TextureFile, name: String, main: Weak<AppWindow>) {
    save_picture(&DDS, name, main, move || texture.dds());
}

/// Asks for a file name for a picture of this format and writes what `data` makes there.
fn save_picture(
    format: &'static PictureFormat,
    name: String,
    main: Weak<AppWindow>,
    data: impl FnOnce() -> Result<Vec<u8>, String> + Send + 'static,
) {
    std::thread::spawn(move || {
        let stem = name.rsplit_once('.').map_or(name.as_str(), |(s, _)| s).to_owned();
        let Some(path) = rfd::FileDialog::new()
            .set_title(format.title)
            .set_file_name(format!("{stem}.{}", format.extension))
            .add_filter(format.name, &[format.extension])
            .save_file()
        else {
            return;
        };
        let _loading = loading::begin_in(&main, loading::Kind::Work);
        let result = data().and_then(|data| std::fs::write(&path, data).map_err(|e| e.to_string()));
        let msg = match result {
            Ok(()) => format!("Saved {}", path.display()),
            Err(e) => failed(format!("Saving failed: {e}")),
        };
        let _ = main.upgrade_in_event_loop(move |ui| ui.set_status(msg.into()));
    });
}

// ---------------------------------------------------------------------------
// Animations

/// Whether an item is a clip dictionary (`.ycd`; GTA IV `.wad`; GTA VI `.#cd`, and its animation
/// dictionaries, `.#ad`).
pub(crate) fn is_clip_dictionary(item: &Item) -> bool {
    let n = item.name.to_ascii_lowercase();
    n.ends_with(".ycd") || is_gta6_clips(&n) || (n.ends_with(".wad") && item.kind == ItemKind::Resource)
}

/// A GTA VI clip dictionary (`.#cd`) or animation dictionary (`.#ad`), by its lower-case name.
pub(crate) fn is_gta6_clips(lower: &str) -> bool {
    lower.ends_with(".#cd") || lower.ends_with(".#ad")
}

/// What kind of animation a clip dictionary holds, for its preview.
fn clip_kind(gta6: bool, game: Option<Game>, profile: &suggest::Profile) -> String {
    if gta6 {
        "GTA VI animation".to_owned()
    } else if game == Some(Game::Gta4) {
        "GTA IV animation".to_owned()
    } else {
        profile.describe()
    }
}

/// What was found out about a clip dictionary: facts for the info panel and the models it can be played on.
struct ClipFacts {
    info: Meta,
    models: Vec<String>,
}

/// A double-clicked clip dictionary that opens as soon as its models are found.
pub(crate) struct ClipOpening {
    vpath: String,
    /// Keeps the window saying that the file is opening.
    _loading: loading::Loading,
}

/// Reads a clip dictionary and looks for the models it fits (slow: runs off the UI thread).
fn clip_facts(game_dir: &Path, keys: Option<Arc<GtaVKeys>>, vpath: &str) -> anyhow::Result<ClipFacts> {
    let dict = openrage_app::anim::load_clips(game_dir, keys.clone(), vpath)?;
    let profile = suggest::Profile::new(vpath, &dict);
    let mut info = vec![kv("Clips", dict.clips.len()), kv("Animations", dict.animations.len())];
    // The kinds are told apart by GTA V's bone tags. GTA VI names bones by hash:
    // its fitting models are the skeletons that have the bones the animations move.
    let gta6 = is_gta6_clips(&vpath.to_ascii_lowercase());
    info.push(kv("Kind", clip_kind(gta6, openrage_app::detect::game_of(game_dir, &["gta4"]), &profile)));
    let names: Vec<&str> = dict.clips.iter().take(12).map(|c| c.name.as_str()).collect();
    let more = if dict.clips.len() > 12 { ", …" } else { "" };
    info.push(kv("Clips", format!("{}{more}", names.join(", "))));
    info.push(note("Pick a model to play the animation on it; double-click the file opens the first."));
    let models = if gta6 {
        openrage_app::gta6_models::animation_models(game_dir, vpath, &dict)
    } else {
        suggest_models(game_dir, keys, &profile)
    };
    Ok(ClipFacts { info, models })
}

/// Selecting a `.ycd` (or `.wad`, `.#cd`, `.#ad`): its clips and the models it fits, both found in the background.
pub(crate) fn show_clip_dictionary(ui: &AppWindow, vpath: String, mut info: Meta) {
    let opened = with_app(|a| a.game_dir.is_some());
    if !opened {
        info.push(kv("Error", "no game folder"));
        set_meta(ui, &info);
        return;
    }
    set_meta(ui, &info);
    ui.set_suggest_title("Looking for fitting models…".into());
    ui.set_suggest_icon("model".into());
    ui.set_suggestions(ModelRc::default());
    ui.set_suggest_pending(true);
    with_app(|a| {
        a.suggestions.clear();
        a.suggest_ycd = vpath.clone();
        a.suggest_pending = true;
    });
    look_at_clips(ui, vpath, info);
}

/// Double click on a clip dictionary: plays it on the first model it fits, once that is known.
pub(crate) fn open_clip_dictionary(ui: &AppWindow, vpath: String) {
    let (first, looking) = with_app(|a| {
        let shown = a.suggest_ycd == vpath;
        (a.suggestions.first().filter(|_| shown).cloned(), shown && a.suggest_pending)
    });
    if let Some(model) = first {
        open_model_with_animation(ui, model, vpath);
        return;
    }
    if with_app(|a| a.game_dir.is_none()) {
        show_error(ui, "Cannot open the animation: no game folder is open".into());
        return;
    }
    // Clicked again while it opens: it is on its way.
    if with_app(|a| a.clip_opening.as_ref().is_some_and(|o| o.vpath == vpath)) {
        return;
    }
    ui.set_status("Looking for a model to play the animation on…".into());
    let opening = ClipOpening { vpath: vpath.clone(), _loading: loading::file(ui, &vpath) };
    with_app(|a| a.clip_opening = Some(opening));
    // Not looked at yet (a search hit is looked up in its folder first), or nothing was found: look (again).
    if !looking {
        look_at_clips(ui, vpath, Meta::new());
    }
}

/// Reads a clip dictionary in the background; then shows what was found if it is (still) selected, and opens it if
/// it was double-clicked.
fn look_at_clips(ui: &AppWindow, vpath: String, info: Meta) {
    let Some((game_dir, keys)) = with_app(|a| a.game_dir.clone().map(|d| (d, a.keys.clone()))) else { return };
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        // A panic over a damaged file must not leave it opening for ever.
        let facts = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| clip_facts(&game_dir, keys, &vpath)))
            .unwrap_or_else(|_| Err(anyhow::anyhow!("the file could not be read")));
        let _ = weak.upgrade_in_event_loop(move |ui| clips_looked_at(&ui, &game_dir, &vpath, info, facts));
    });
}

fn clips_looked_at(ui: &AppWindow, game_dir: &Path, vpath: &str, info: Meta, facts: anyhow::Result<ClipFacts>) {
    // Another file may have been selected meanwhile, or the same one again, which is looked at anew.
    if with_app(|a| a.suggest_ycd == vpath && a.suggest_pending) && !info.is_empty() {
        show_clip_facts(ui, info, &facts);
    }
    let opening = with_app(|a| {
        let same_game = a.game_dir.as_deref() == Some(game_dir);
        a.clip_opening.take_if(|o| o.vpath == vpath).filter(|_| same_game)
    });
    // Dropped at the end, when the model has taken over saying that the file opens.
    let Some(_opening) = opening else { return };
    let name = vpath.rsplit('/').next().unwrap_or(vpath);
    match facts {
        Ok(ClipFacts { models, .. }) => match models.into_iter().next() {
            Some(model) => open_model_with_animation(ui, model, vpath.to_owned()),
            None => show_error(
                ui,
                format!("No model to play {name} on was found (the search index may still be building)."),
            ),
        },
        Err(e) => show_error(ui, format!("Cannot open {name}: {e:#}")),
    }
}

/// The info panel and the list of models of the selected clip dictionary.
fn show_clip_facts(ui: &AppWindow, mut info: Meta, facts: &anyhow::Result<ClipFacts>) {
    ui.set_suggest_pending(false);
    with_app(|a| a.suggest_pending = false);
    let models = match facts {
        Ok(facts) => {
            info.extend(facts.info.iter().cloned());
            facts.models.clone()
        }
        Err(e) => {
            info.push(kv("Error", format!("{e:#}")));
            set_meta(ui, &info);
            ui.set_suggest_title(SharedString::new());
            return;
        }
    };
    set_meta(ui, &info);
    let rows: Vec<ClipRow> = models
        .iter()
        .map(|m| {
            let (dir, name) = m.rsplit_once('/').unwrap_or(("", m));
            ClipRow { name: name.into(), info: dir.into() }
        })
        .collect();
    ui.set_suggest_title(
        if rows.is_empty() {
            "No fitting models found (the search index may still be building).".to_owned()
        } else {
            format!("{} fitting models, best first — click one to play the animation", rows.len())
        }
        .into(),
    );
    ui.set_suggestions(ModelRc::new(VecModel::from(rows)));
    with_app(|a| a.suggestions = models);
}

/// Files whose name contains `query` and ends with `extension`, from the search index.
pub(crate) fn find_files(query: &str, extension: &str, limit: usize) -> Vec<String> {
    let Some(game_dir) = with_app(|a| a.game_dir.clone()) else { return Vec::new() };
    find_files_in(&game_dir, query, extension, limit)
}

/// [`find_files`] in the index of `game_dir` (needs no app state: for worker threads).
pub(crate) fn find_files_in(game_dir: &Path, query: &str, extension: &str, limit: usize) -> Vec<String> {
    let Some(path) = openrage_app::index_path(game_dir).filter(|p| p.exists()) else { return Vec::new() };
    let Ok(index) = rage_index::Index::open(&path) else { return Vec::new() };
    let Ok(results) = index.search(query, limit * 4, None) else { return Vec::new() };
    let mut out: Vec<String> = results
        .hits
        .into_iter()
        .filter(|h| h.name.to_ascii_lowercase().ends_with(extension))
        .map(|h| h.vpath)
        .collect();
    // The base game first, then updates and DLC.
    out.sort_by_key(|v| (v.starts_with("update"), v.len()));
    out.truncate(limit);
    out
}

pub(crate) fn load_clip_dictionary(vpath: &str) -> anyhow::Result<rage_formats::clip::ClipDictionary> {
    let (game_dir, keys) = with_app(|a| (a.game_dir.clone(), a.keys.clone()));
    let game_dir = game_dir.ok_or_else(|| anyhow::anyhow!("no game folder"))?;
    openrage_app::anim::load_clips(&game_dir, keys, vpath)
}

#[cfg(test)]
mod tests;
