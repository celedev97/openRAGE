//! The preview pictures made on this computer: the asset explorer's "make
//! the missing pictures" and `openrage-gui --thumbs`.

use super::*;

/// Makes the missing pictures of the shown assets on this computer, into
/// the cache folder (after a game update brought new ones; the props).
pub(super) fn make_pictures(ui: &AppWindow) {
    let Some(root) = thumbs::cache_root() else { return };
    let todo = with_shelf(|s| missing(&s.list, &s.shown));
    start_pictures(ui, todo, root);
}

/// Renders the pictures of `todo` into `root` in the background, showing
/// the progress; the cards follow when it is done.
pub(super) fn start_pictures(ui: &AppWindow, todo: Vec<Asset>, root: PathBuf) {
    let (Some(dir), keys) = with_app(|a| (a.game_dir.clone(), a.keys.clone())) else { return };
    if todo.is_empty() || ui.get_asset_pictures_running() {
        return;
    }
    let stop = Arc::new(AtomicBool::new(false));
    with_state(|s| s.stop_pictures = stop.clone());
    ui.set_asset_pictures_running(true);
    ui.set_asset_pictures_done(0);
    ui.set_asset_pictures_total(todo.len() as i32);
    let w = ui.as_weak();
    std::thread::spawn(move || {
        let progress = |n: usize| {
            let _ = w.upgrade_in_event_loop(move |ui| ui.set_asset_pictures_done(n as i32));
        };
        make_all(&dir, keys, &todo, &root, &stop, progress);
        let _ = w.upgrade_in_event_loop(|ui| {
            ui.set_asset_pictures_running(false);
            refresh_cards(&ui);
        });
    });
}

/// Pictures loaded at once: models are read side by side, drawn one by one.
const BATCH: usize = 8;

/// Renders the pictures of `todo` into `root` (`<game>/<category>/<name>.webp`),
/// calling `progress` with the number done, until `stop` is set.
pub(super) fn make_all(
    game_dir: &Path,
    keys: Option<Arc<GtaVKeys>>,
    todo: &[Asset],
    root: &Path,
    stop: &AtomicBool,
    progress: impl Fn(usize),
) {
    let _resources = crate::gpu::ThreadResources;
    let mut done = 0;
    for batch in todo.chunks(BATCH) {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let loaded: Vec<_> = batch.par_iter().map(|v| (v, load(game_dir, keys.clone(), v))).collect();
        for (v, model) in loaded {
            let written = model.and_then(|m| render_picture(m, v)).and_then(|webp| write(root, v, &webp));
            if let Err(e) = written {
                log::warn!("Preview picture of {}: {e:#}", v.name);
            }
            done += 1;
            progress(done);
        }
    }
}

pub(super) fn load(game_dir: &Path, keys: Option<Arc<GtaVKeys>>, v: &Asset) -> anyhow::Result<Arc<ModelPreview>> {
    Ok(Arc::new(model_preview(assets::load(game_dir, keys, v)?)))
}

/// Writes the picture next to its place first and moves it there when complete:
/// a failed write (full disk) leaves no file that counts as a picture.
pub(super) fn write(root: &Path, v: &Asset, data: &[u8]) -> anyhow::Result<()> {
    let file = root.join(relative(v));
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let part = file.with_added_extension("part");
    let written = std::fs::write(&part, data).and_then(|()| std::fs::rename(&part, &file));
    if written.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    written.with_context(|| format!("writing {}", file.display()))
}

/// What paint and glass are for the GPU's studio light.
const KINDS: Kinds = Kinds { paint: crate::gpu::PAINT, glass: crate::gpu::GLASS };

/// The preview picture of `v` from its model: its paint (vehicles), studio
/// light, cropped to the model; WebP.
pub(super) fn render_picture(preview: Arc<ModelPreview>, v: &Asset) -> anyhow::Result<Vec<u8>> {
    let mut look = preview.loaded.default_look();
    paint::apply(&preview.loaded, &mut look, v.paint, Some(KINDS));
    let (lo, hi) = openrage_app::render::bounds(&preview.loaded, &look.parts).context("nothing to show")?;
    let camera =
        openrage_app::render::orbit_camera(lo, hi, thumbs::view_of(v.category, preview.loaded.skeleton.as_ref()));
    // Weapons lie in the air, seen from the side: no ground for a shadow.
    let shadow = v.category != Category::Weapons;
    let scene = crate::thumb_shadow::Scene { preview: &preview, look: &look, skin: None, bounds: (lo, hi) };
    let rgba =
        crate::thumb_shadow::render(&scene, &camera, shadow, thumbs::RENDER).context("no usable graphics card")?;
    let small = thumbs::fit(&rgba, thumbs::RENDER, thumbs::SIZE, thumbs::MARGIN);
    thumbs::encode_webp(&small, thumbs::SIZE.0, thumbs::SIZE.1)
}

/// What `--thumbs` was asked for.
pub(super) struct ThumbsArgs {
    pub(super) root: PathBuf,
    pub(super) categories: Vec<Category>,
    pub(super) only: Vec<String>,
    pub(super) missing: bool,
}

pub(super) fn thumbs_args(args: &[String]) -> anyhow::Result<ThumbsArgs> {
    let values = |flag: &str| args.windows(2).filter(|w| w[0] == flag).map(|w| w[1].clone()).collect::<Vec<_>>();
    let is_value = |i: usize| i > 0 && matches!(args[i - 1].as_str(), "--only" | "--category");
    let root = match args.iter().enumerate().find(|(i, a)| !a.starts_with("--") && !is_value(*i)) {
        Some((_, out)) => PathBuf::from(out),
        None => thumbs::cache_root().context("no cache folder")?,
    };
    let mut categories = Vec::new();
    for key in values("--category") {
        categories.push(Category::from_key(&key).with_context(|| format!("no category {key}"))?);
    }
    if categories.is_empty() {
        categories = SHIPPED.to_vec();
    }
    Ok(ThumbsArgs { root, categories, only: values("--only"), missing: args.iter().any(|a| a == "--missing") })
}

/// `openrage-gui --thumbs [<folder>] [--category <vehicles|weapons|peds|props>]…
/// [--missing] [--only <name>]…`: makes the preview pictures of the
/// configured game without opening a window (for the downloadable
/// picture packs, see openRAGE-org/openrage-thumbnails; without `--category`
/// the vehicles, weapons and peds). Default folder: the cache, which the asset
/// explorer reads first.
pub(crate) fn thumbs_command(args: &[String]) -> anyhow::Result<()> {
    let cfg = Config::load();
    let dir = cfg.default_game.clone().or(cfg.game_dir.clone()).unwrap_or_default();
    let game = assets::game_of(&dir).with_context(|| {
        format!("the default game is none of {} (Settings → Game)", assets::supported_games().join(", "))
    })?;
    let keys = assets::source(game).with_context(|| "the game has no catalogues")?.open(&dir)?;
    let a = thumbs_args(args)?;
    for category in &a.categories {
        let todo: Vec<Asset> = assets::catalogue(*category, &dir, keys.clone())
            .into_iter()
            .filter(|v| {
                v.model_path.is_some() && (a.only.is_empty() || a.only.iter().any(|o| o.eq_ignore_ascii_case(&v.name)))
            })
            .filter(|v| !a.missing || !a.root.join(relative(v)).exists())
            .collect();
        let started = std::time::Instant::now();
        let total = todo.len();
        make_all(&dir, keys.clone(), &todo, &a.root, &AtomicBool::new(false), |n| eprint!("\r{n} / {total}"));
        let secs = started.elapsed().as_secs_f32();
        eprintln!("\n{total} {} drawn into {} ({secs:.0} s)", category.key(), a.root.display());
    }
    Ok(())
}
