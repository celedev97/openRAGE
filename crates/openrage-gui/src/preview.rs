//! Text / hex rendering of file contents for the preview pane.

use crate::*;
use openrage_app::gta4::TextForm;
use std::fmt::Write;

mod entry;
mod hit;
pub(crate) mod image;

const MAX_TEXT_BYTES: usize = 192 * 1024;
const MAX_TEXT_LINES: usize = 4000;
const MAX_HEX_BYTES: usize = 32 * 1024;

/// Renders `data` as text if it looks like text, otherwise as a hex dump.
pub fn render(data: &[u8]) -> String {
    match rage_core::text::decode_text(data, MAX_TEXT_BYTES) {
        Some(text) => truncate_text(text),
        None => hex_dump(data),
    }
}

fn truncate_text(text: String) -> String {
    let mut out = String::with_capacity(text.len().min(MAX_TEXT_BYTES));
    for (i, line) in text.lines().enumerate() {
        if i == MAX_TEXT_LINES {
            out.push_str("\n… (preview truncated)");
            return out;
        }
        out.push_str(&line.replace('\t', "    "));
        out.push('\n');
    }
    if text.len() >= MAX_TEXT_BYTES {
        out.push_str("… (preview truncated)");
    }
    out
}

/// Classic 16-bytes-per-line hex dump with ASCII column.
pub fn hex_dump(data: &[u8]) -> String {
    let shown = &data[..data.len().min(MAX_HEX_BYTES)];
    let mut out = String::with_capacity(shown.len() * 4 + 64);
    for (line, chunk) in shown.chunks(16).enumerate() {
        let _ = write!(out, "{:08x}  ", line * 16);
        for i in 0..16 {
            match chunk.get(i) {
                Some(b) => {
                    let _ = write!(out, "{b:02x} ");
                }
                None => out.push_str("   "),
            }
            if i == 7 {
                out.push(' ');
            }
        }
        out.push_str(" |");
        out.extend(chunk.iter().map(|&b| if (0x20..0x7F).contains(&b) { b as char } else { '.' }));
        out.push_str("|\n");
    }
    if data.len() > shown.len() {
        let _ = write!(out, "… ({} more bytes)", data.len() - shown.len());
    }
    out
}

/// What the preview worker needs to load an item off the UI thread.
#[derive(Clone)]
pub(crate) enum PreviewSource {
    DiskFile(PathBuf),
    DiskArchive(PathBuf),
    Entry(Arc<Rpf7>, EntryId),
    /// A file in a Red Dead Redemption 2 archive (index into its entries).
    Rpf8(Arc<rage_rpf::Rpf8>, usize),
    /// A recovered file of a GTA VI archive (index into its entries).
    Rpf9(Arc<rage_rpf::Rpf9>, usize),
    /// A file in a GTA IV archive.
    Gta4(Arc<rage_rpf::Gta4Archive>, rage_rpf::Gta4EntryId),
    /// A texture of an opened texture dictionary (index into its textures).
    Texture(Arc<rage_formats::ytd::TextureDictionary>, usize),
    /// A search hit; resolved in the worker. `query` is set for text hits to show the matching line.
    Virtual {
        game_dir: PathBuf,
        vpath: String,
        query: Option<String>,
        /// Resolve through the mods overlay.
        overlay: bool,
    },
}

/// What selecting a row found out, before the window is touched.
struct Selected {
    item: Item,
    vpath: String,
    source: Option<PreviewSource>,
    keys: Option<Arc<GtaVKeys>>,
    generation: u64,
    /// A hit of a search: its row says why it matched, not what the file is.
    search: bool,
}

/// What the preview of a selected item needs more than loading its contents.
enum SpecialPreview {
    ClipDictionary,
    AudioContainer,
    AudioData,
    Sound,
    Video,
    Model,
}

pub(crate) fn select_row(ui: &AppWindow, row: usize) {
    marks::drop_marks(ui);
    let Some(sel) = with_app(|a| select_state(a, row)) else { return };
    groups::show_selection(ui);
    mark_selected(ui, row, &sel.item);
    let info = if sel.search { base_info(&sel.item) } else { selection_info(&sel.item) };
    set_info(ui, &sel.item.name, &sel.vpath, &info, badges::icon(&sel.item.name, sel.item.kind));
    reset_preview(ui);
    // A hit or change is looked up in its folder first, which tells what it really is.
    if matches!(sel.source, Some(PreviewSource::Virtual { .. })) {
        start_hit_preview(ui, sel, info);
        return;
    }
    if let Some(special) = special_preview(&sel.item) {
        show_special_preview(ui, special, sel.vpath, info, sel.generation);
        return;
    }
    start_preview_load(ui, row, sel, info);
}

/// Remembers the selection and works out where the preview comes from.
fn select_state(a: &mut App, row: usize) -> Option<Selected> {
    let listing = a.listing.as_ref()?;
    let idx = *a.visible.get(row)?;
    a.selected = Some(idx);
    let item = listing.items.get(idx)?.clone();
    let source = preview_source(listing, &item, idx, &a.game_dir, a.overlay);
    let search = matches!(listing.location, Location::Search { .. });
    let generation = a.preview_generation.fetch_add(1, Ordering::SeqCst) + 1;
    let vpath = item.vpath.clone().unwrap_or_else(|| browser::join(&listing.vpath, &item.name));
    Some(Selected { item, vpath, source, keys: a.keys.clone(), generation, search })
}

fn virtual_source(
    game_dir: &Option<PathBuf>,
    vpath: String,
    query: Option<String>,
    overlay: bool,
) -> Option<PreviewSource> {
    game_dir.clone().map(|game_dir| PreviewSource::Virtual { game_dir, vpath, query, overlay })
}

pub(crate) fn preview_source(
    listing: &Listing,
    item: &Item,
    idx: usize,
    game_dir: &Option<PathBuf>,
    overlay: bool,
) -> Option<PreviewSource> {
    match (&listing.location, item.entry) {
        (Location::History, _) => None,
        (_, None) if item.mark == Some(Mark::Removed) => {
            // Removed by the mod: show the original.
            let vpath = item.vpath.clone().unwrap_or_else(|| browser::join(&listing.vpath, &item.name));
            virtual_source(game_dir, vpath, None, false)
        }
        (Location::Changes { .. }, _) => virtual_source(game_dir, item.vpath.clone().unwrap_or_default(), None, true),
        (Location::Search { query, .. }, _) => {
            let vpath = item.vpath.clone().unwrap_or_default();
            let query = (item.info == legend::HIT_TEXT).then(|| text_hit_query(query));
            virtual_source(game_dir, vpath, query, overlay)
        }
        (Location::Textures { dict, .. }, _) => Some(PreviewSource::Texture(Arc::clone(dict), idx)),
        (Location::Disk(dir), _) => disk_source(&modded_dir(listing, item, dir, game_dir, overlay), item),
        (location, entry) => archive_source(location, entry, item),
    }
}

/// Where a file of a disk folder really is: a file the mods folder replaces or adds is in its counterpart of the folder.
fn modded_dir(listing: &Listing, item: &Item, dir: &Path, game_dir: &Option<PathBuf>, overlay: bool) -> PathBuf {
    let from_mods = overlay && listing.origin != Origin::Mods && matches!(item.mark, Some(Mark::Replaced | Mark::New));
    let counterpart = game_dir.as_deref().filter(|_| from_mods).and_then(|game| {
        let mods = rage_mods::mods_dir(game)?;
        vfs::find_case_insensitive(&mods, &listing.vpath).filter(|p| p.is_dir())
    });
    counterpart.unwrap_or_else(|| dir.to_path_buf())
}

fn disk_source(dir: &Path, item: &Item) -> Option<PreviewSource> {
    match item.kind {
        ItemKind::Archive => Some(PreviewSource::DiskArchive(dir.join(&item.name))),
        ItemKind::File | ItemKind::Resource => Some(PreviewSource::DiskFile(dir.join(&item.name))),
        _ => None,
    }
}

fn archive_source(location: &Location, entry: Option<EntryId>, item: &Item) -> Option<PreviewSource> {
    if item.kind == ItemKind::Dir {
        return None;
    }
    match (location, entry) {
        (Location::Archive(rpf, _), Some(id)) => Some(PreviewSource::Entry(Arc::clone(rpf), id)),
        (Location::Rpf8(rpf, dir), _) => {
            rpf.find(&browser::join(dir, &item.name)).map(|i| PreviewSource::Rpf8(Arc::clone(rpf), i))
        }
        (Location::Rpf9(rpf, dir), _) => rpf
            .loaded()
            .and_then(|entries| rpf.find(&entries, &browser::join(dir, &item.name)))
            .map(|i| PreviewSource::Rpf9(Arc::clone(rpf), i)),
        (Location::Gta4(a, dir), _) => a.find_child(*dir, &item.name).map(|i| PreviewSource::Gta4(Arc::clone(a), i)),
        _ => None,
    }
}

fn mark_selected(ui: &AppWindow, row: usize, item: &Item) {
    ui.set_file_selected(row as i32);
    with_app(|a| a.pending_viewer = false);
    ui.set_image_viewable(is_viewable(item));
    ui.set_can_extract(true);
    ui.set_texture_selected(item.kind == ItemKind::Texture);
    if with_app(|a| matches!(a.listing.as_ref().map(|l| &l.location), Some(Location::History))) {
        ui.set_history_group(item.info.clone().into());
    }
    ui.set_entry_selected(item.entry.is_some());
    disk_edit::show_selection(ui);
}

/// Type and size of an item.
fn base_info(item: &Item) -> Meta {
    vec![kv("Type", badges::type_name(&item.name, item.kind)), kv("Size", human_size(item.size))]
}

fn selection_info(item: &Item) -> Meta {
    let mut info = base_info(item);
    if !item.info.is_empty() && item.kind != ItemKind::Sound {
        // Resources show their version ("v171"); other items a short note.
        let is_version = item.info.strip_prefix('v').is_some_and(|v| v.chars().all(|c| c.is_ascii_digit()));
        info.push(kv(if is_version { "Version" } else { "Details" }, &item.info));
    }
    info
}

/// A file that was double-clicked while its preview loads: it opens (or plays) with what the preview loaded.
pub(crate) struct PreviewOpening {
    /// The game it is in.
    game_dir: Option<PathBuf>,
    vpath: String,
    model: bool,
    /// Keeps its row saying that it is opening.
    _loading: loading::Loading,
}

/// The selected file opens as soon as its preview has loaded.
pub(crate) fn opens_when_loaded(ui: &AppWindow) {
    let selected = with_app(|a| {
        let l = a.listing.as_ref()?;
        let item = l.items.get(a.selected?)?;
        Some((item.vpath.clone().unwrap_or_else(|| browser::join(&l.vpath, &item.name)), is_model_item(item)))
    });
    let Some((vpath, model)) = selected.filter(|_| ui.get_preview_loading()) else { return };
    let opening = PreviewOpening {
        game_dir: with_app(|a| a.game_dir.clone()),
        _loading: loading::file(ui, &vpath),
        vpath,
        model,
    };
    with_app(|a| a.preview_opening = Some(opening));
}

/// The preview has loaded (or could not be).
pub(crate) fn preview_loaded(ui: &AppWindow) {
    ui.set_preview_loading(false);
    with_app(|a| a.preview_opening = None);
}

/// Clears what was showing: it belongs to the row (or folder) before.
pub(crate) fn reset_preview(ui: &AppWindow) {
    // A model that was to open does so on its own now that its preview goes away.
    if let Some(o) = with_app(|a| a.preview_opening.take().filter(|o| o.model && o.game_dir == a.game_dir)) {
        open_model(ui, o.vpath.clone(), None);
    }
    preview_loaded(ui);
    ui.set_preview_text(SharedString::new());
    ui.set_has_image(false);
    ui.set_model_mode(false);
    ui.set_model_textures(0);
    with_app(|a| a.model = None);
    stop_sound(ui);
    ui.set_audio_mode(false);
    ui.set_video_mode(false);
    with_app(|a| {
        a.sound = None;
        a.video = None;
    });
    audiodata_ui::reset(ui);
    ui.set_suggestions(ModelRc::default());
    ui.set_suggest_title(SharedString::new());
    ui.set_suggest_pending(false);
    with_app(|a| {
        a.suggestions.clear();
        a.suggest_ycd.clear();
        a.suggest_awc.clear();
        a.suggest_pending = false;
    });
}

/// The preview a file gets for its type alone.
fn file_preview(name: &str) -> Option<SpecialPreview> {
    if browser::is_audio(name) {
        Some(SpecialPreview::AudioContainer)
    } else if openrage_app::audiodata::is_audio_data(name) {
        Some(SpecialPreview::AudioData)
    } else {
        browser::is_video(name).then_some(SpecialPreview::Video)
    }
}

fn special_preview(item: &Item) -> Option<SpecialPreview> {
    let removed = item.mark == Some(Mark::Removed);
    if is_clip_dictionary(item) && !removed {
        return Some(SpecialPreview::ClipDictionary);
    }
    if item.kind == ItemKind::File
        && !removed
        && let Some(special) = file_preview(&item.name)
    {
        return Some(special);
    }
    if item.kind == ItemKind::Sound {
        return Some(SpecialPreview::Sound);
    }
    is_model_item(item).then_some(SpecialPreview::Model)
}

fn show_special_preview(ui: &AppWindow, special: SpecialPreview, vpath: String, info: Meta, generation: u64) {
    match special {
        SpecialPreview::ClipDictionary => show_clip_dictionary(ui, vpath, info),
        SpecialPreview::AudioContainer => show_audio_container(ui, vpath, info, generation),
        SpecialPreview::AudioData => audiodata_ui::show_audio_data(ui, &vpath, info),
        SpecialPreview::Sound => {
            let awc = with_app(|a| match a.listing.as_ref().map(|l| &l.location) {
                Some(Location::Audio { awc }) => Some(Arc::clone(awc)),
                _ => None,
            });
            if let Some(awc) = awc {
                let index = with_app(|a| a.selected).unwrap_or(0);
                start_sound_preview(ui, awc, index, info, generation);
            }
        }
        SpecialPreview::Video => start_video_preview(ui, vpath, info, generation),
        SpecialPreview::Model => start_model_preview(ui, vpath, info, generation),
    }
}

/// Everything the worker thread of a preview needs.
struct PreviewJob {
    delivery: Delivery,
    plugin: Option<(String, bool)>,
    nameless: bool,
    game: plugins::GameContext,
    source: PreviewSource,
    keys: Option<Arc<GtaVKeys>>,
    vpath: String,
    info: Meta,
}

/// Where a preview's result goes: the window, if the selection is still the current one.
struct Delivery {
    weak: slint::Weak<AppWindow>,
    counter: Arc<AtomicU64>,
    generation: u64,
}

impl Delivery {
    fn is_current(&self) -> bool {
        self.counter.load(Ordering::SeqCst) == self.generation
    }

    /// Runs `f` on the UI thread unless a newer selection superseded this one.
    fn post(self, f: impl FnOnce(&AppWindow) + Send + 'static) {
        let Delivery { weak, counter, generation } = self;
        let _ = weak.upgrade_in_event_loop(move |ui| {
            if counter.load(Ordering::SeqCst) == generation {
                f(&ui);
            }
        });
    }
}

fn start_preview_load(ui: &AppWindow, row: usize, sel: Selected, info: Meta) {
    let nameless = may_be_video(row);
    let Some((job, _)) = preview_job(ui, sel, info, nameless) else {
        preview_loaded(ui);
        return;
    };
    ui.set_preview_loading(true);
    std::thread::spawn(move || run_preview_job(job));
}

/// The job that loads a selection's preview, and the item it is for.
fn preview_job(ui: &AppWindow, sel: Selected, info: Meta, nameless: bool) -> Option<(PreviewJob, Item)> {
    let Selected { item, vpath, source, keys, generation, .. } = sel;
    let source = source?;
    let counter = with_app(|a| Arc::clone(&a.preview_generation));
    let weak = ui.as_weak();
    // Files the explorer has no viewer for may have one from a plugin.
    let plugin = (matches!(item.kind, ItemKind::File | ItemKind::Resource) && !badges::is_known(&item.name))
        .then(|| plugins::previews(&item.name))
        .flatten();
    let game = plugins::GameContext { dir: with_app(|a| a.game_dir.clone()), keys: keys.clone() };
    let delivery = Delivery { weak, counter, generation };
    Some((PreviewJob { delivery, plugin, nameless, game, source, keys, vpath, info }, item))
}

fn run_preview_job(job: PreviewJob) {
    finish_job(job, None, None);
}

/// A hit of a search, or a change: what the worker needs to look it up in its folder.
struct HitJob {
    item: Item,
    search: bool,
}

/// What the window takes over from a looked-up hit: its kind, its details and the info panel.
struct Adopt {
    item: Item,
    vpath: String,
}

impl HitJob {
    /// The item as its folder shows it. A search hit says why it matched in its own info, not what the file is.
    fn panel_item(&self, found: Option<Item>) -> Item {
        let kind = found.as_ref().map_or(self.item.kind, |f| f.kind);
        let size = found.as_ref().map_or(self.item.size, |f| f.size);
        let info = match found {
            Some(f) if self.search => f.info,
            _ if self.search => String::new(),
            _ => self.item.info.clone(),
        };
        Item { kind, size, info, ..self.item.clone() }
    }
}

/// Selecting a hit: the worker finds the file in its folder, then the preview is what that folder shows for it.
fn start_hit_preview(ui: &AppWindow, sel: Selected, info: Meta) {
    let search = sel.search;
    let item = sel.item.clone();
    let Some((job, _)) = preview_job(ui, sel, info, false) else {
        preview_loaded(ui);
        return;
    };
    ui.set_preview_loading(true);
    let hit = HitJob { item, search };
    std::thread::spawn(move || run_hit_job(job, hit));
}

fn run_hit_job(job: PreviewJob, hit: HitJob) {
    let found = resolve_job_source(job.source, &job.keys);
    let item = hit.panel_item(found.item);
    let info = selection_info(&item);
    let adopt = Adopt { item: item.clone(), vpath: job.vpath.clone() };
    if let Some(special) = special_preview(&item) {
        let PreviewJob { delivery, vpath, .. } = job;
        let generation = delivery.generation;
        delivery.post(move |ui| {
            adopt_hit(ui, Some(&adopt));
            show_special_preview(ui, special, vpath, info, generation);
        });
        return;
    }
    let nameless = item.kind == ItemKind::File && !item.name.contains('.');
    finish_job(PreviewJob { source: found.source, info, nameless, ..job }, found.matching, Some(adopt));
}

/// Makes the window show what a looked-up hit is: its kind in the list, the info panel and the large view.
fn adopt_hit(ui: &AppWindow, adopt: Option<&Adopt>) {
    let Some(Adopt { item, vpath }) = adopt else { return };
    let row = with_app(|a| {
        let idx = a.selected?;
        let row = a.visible.iter().position(|&v| v == idx)?;
        a.listing.as_mut()?.items.get_mut(idx)?.kind = item.kind;
        let listing = a.listing.as_ref()?;
        let marked = a.marks.items(listing).contains(&idx);
        let listed = &listing.items[idx];
        let opening = loading::Opening::now().has_item(listing, listed);
        Some((row, FileRow { marked, opening, ..navigate::listed_row(listing, listed) }))
    });
    if let Some((row, data)) = row {
        slint::Model::set_row_data(&ui.get_files(), row, data);
    }
    ui.set_image_viewable(is_viewable(item));
    set_info(ui, &item.name, vpath, &selection_info(item), badges::icon(&item.name, item.kind));
}

/// A job's source, with a hit or change looked up in its folder.
struct Found {
    source: PreviewSource,
    /// The folder's item for the file.
    item: Option<Item>,
    /// The line a text hit matched.
    matching: Option<String>,
}

fn resolve_job_source(source: PreviewSource, keys: &Option<Arc<GtaVKeys>>) -> Found {
    let PreviewSource::Virtual { game_dir, vpath, query, overlay } = source else {
        return Found { source, item: None, matching: None };
    };
    match hit::resolve(&game_dir, &vpath, keys.clone(), overlay) {
        Some(hit::Resolved { item, source: Some(source) }) => {
            let matching = query.and_then(|q| matching_line(&source, &q));
            Found { source, item: Some(item), matching }
        }
        // A folder: there is nothing to show but what it is.
        Some(hit::Resolved { item, .. }) => Found {
            source: PreviewSource::Virtual { game_dir, vpath, query: None, overlay },
            item: Some(item),
            matching: None,
        },
        // Not found in its folder: the path alone is resolved when loading.
        None => {
            Found { source: PreviewSource::Virtual { game_dir, vpath, query, overlay }, item: None, matching: None }
        }
    }
}

fn matching_line(source: &PreviewSource, query: &str) -> Option<String> {
    rage_index::snippet(&rage_index::node_text(&hit::source_node(source)?)?, query)
}

/// What a search looks for in the text of a file: the query without its operators, a hash in the form metadata
/// names it by.
pub(crate) fn text_hit_query(query: &str) -> String {
    let text = rage_index::Query::parse(query).text;
    match rage_index::parse_hash(&text) {
        Some(h) => format!("0x{h:08X}"),
        None => text,
    }
}

/// Where a text hit has what was searched for, in the file its preview shows: `line 12 · 3 matches`, the line
/// being the one the preview names. `None` for a file that cannot be read or does not have the text as typed.
pub(crate) fn hit_match_note(
    game_dir: &Path,
    vpath: &str,
    query: &str,
    keys: Option<Arc<GtaVKeys>>,
    overlay: bool,
) -> Option<String> {
    let source = hit::resolve(game_dir, vpath, keys, overlay)?.source?;
    let text = rage_index::node_text(&hit::source_node(&source)?)?;
    Some(match_note(&text, rage_index::locate(&text, query)?))
}

/// The line and the number of matches; a text of one line (GTA VI metadata is indexed as its words) only has
/// its matches counted.
fn match_note(text: &str, found: rage_index::TextMatch) -> String {
    let matches = if found.count == 1 { "1 match".to_owned() } else { format!("{} matches", found.count) };
    if text.trim_end().contains('\n') { format!("line {} · {matches}", found.line) } else { matches }
}

/// Loads a job's preview in the worker and shows it, unless a newer selection superseded it.
fn finish_job(job: PreviewJob, matching: Option<String>, adopt: Option<Adopt>) {
    let PreviewJob { delivery, plugin, nameless, game, source, keys, vpath, info } = job;
    if nameless && is_video_source(&source) {
        let generation = delivery.generation;
        delivery.post(move |ui| {
            adopt_hit(ui, adopt.as_ref());
            start_video_preview(ui, vpath, info, generation);
        });
        return;
    }
    let mut from_plugin = plugin.and_then(|(id, specific)| plugin_preview(&id, specific, &game, &vpath));
    // A plugin's 3D model goes to the model view.
    if let Some(model) = from_plugin.as_mut().and_then(|p| p.model.take()) {
        let extra = from_plugin.map(|p| p.info).unwrap_or_default();
        let preview = model_preview(model);
        delivery.post(move |ui| {
            adopt_hit(ui, adopt.as_ref());
            preview_loaded(ui);
            show_model_preview(ui, preview, info.iter().cloned().chain(extra).collect());
        });
        return;
    }
    let (extra, body, image) = match from_plugin {
        Some(p) => (p.info, p.text, p.image),
        None => load_found(Found { source, item: None, matching }, keys),
    };
    if !delivery.is_current() {
        return; // a newer selection superseded this one
    }
    let image = image.map(|(w, h, rgba)| slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&rgba, w, h));
    delivery.post(move |ui| {
        adopt_hit(ui, adopt.as_ref());
        show_loaded_preview(ui, info, extra, body, image);
    });
}

/// Shows what the worker loaded: metadata, text and the image, if any.
fn show_loaded_preview(
    ui: &AppWindow,
    info: Meta,
    extra: Meta,
    body: String,
    image: Option<slint::SharedPixelBuffer<slint::Rgba8Pixel>>,
) {
    with_app(|a| a.play_when_ready = false);
    if !extra.is_empty() {
        set_meta(ui, &info.iter().cloned().chain(extra).collect());
    }
    ui.set_preview_text(body.into());
    match image {
        Some(buffer) => {
            ui.set_preview_image(slint::Image::from_rgba8(buffer));
            ui.set_has_image(true);
            if with_app(|a| std::mem::take(&mut a.pending_viewer)) {
                open_viewer(ui);
            }
        }
        None => ui.set_has_image(false),
    }
    preview_loaded(ui);
}

/// Whether the row is a file whose name does not tell what it is. RDR2's
/// videos have no names, for example.
pub(crate) fn may_be_video(row: usize) -> bool {
    with_app(|a| {
        let listing = a.listing.as_ref()?;
        let item = listing.items.get(*a.visible.get(row)?)?;
        Some(item.kind == ItemKind::File && !item.name.contains('.'))
    }) == Some(true)
}

/// Whether the file is a video, by its first bytes.
fn is_video_source(source: &PreviewSource) -> bool {
    use rage_formats::bink::is_bink;
    match source {
        PreviewSource::Rpf8(rpf, i) => {
            rpf.entries().and_then(|e| e.get(*i)).and_then(|e| rpf.read(e).ok()).is_some_and(|d| is_bink(&d))
        }
        PreviewSource::DiskFile(path) => {
            let mut start = [0; 4];
            std::fs::File::open(path).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut start)).is_ok()
                && is_bink(&start)
        }
        _ => false,
    }
}

pub(crate) fn texture_info(t: &rage_formats::texture::Texture) -> Meta {
    vec![
        kv("Dimensions", format!("{} × {}", t.width, t.height)),
        kv("Format", t.format.name()),
        kv("Mip levels", t.levels),
        kv("Usage", t.usage_name()),
        kv("Data", human_size(t.data.len() as u64)),
    ]
}

/// Textures shown in a dictionary's overview.
pub(crate) const SHEET_CELLS: usize = 16;

/// An overview of a texture dictionary: up to 16 textures in a grid
/// (aspect kept, transparent background).
pub(crate) fn texture_sheet(textures: &[rage_formats::texture::Texture]) -> Option<Rgba> {
    let picked: Vec<Rgba> = textures.iter().take(SHEET_CELLS).filter_map(texture_image).collect();
    if picked.is_empty() {
        return None;
    }
    if picked.len() == 1 {
        return picked.into_iter().next();
    }
    let columns = (picked.len() as f32).sqrt().ceil() as usize;
    let rows = picked.len().div_ceil(columns);
    const CELL: usize = 192;
    const GAP: usize = 8;
    let (w, h) = (columns * CELL + (columns - 1) * GAP, rows * CELL + (rows - 1) * GAP);
    let mut out = vec![0u8; w * h * 4];
    for (i, (tw, th, rgba)) in picked.iter().enumerate() {
        let (tw, th) = (*tw as usize, *th as usize);
        let scale = (CELL as f32 / tw.max(th) as f32).min(1.0);
        let (sw, sh) = (((tw as f32 * scale) as usize).max(1), ((th as f32 * scale) as usize).max(1));
        let (cx, cy) = ((i % columns) * (CELL + GAP) + (CELL - sw) / 2, (i / columns) * (CELL + GAP) + (CELL - sh) / 2);
        for y in 0..sh {
            for x in 0..sw {
                let (sx, sy) = (x * tw / sw, y * th / sh);
                let src = (sy * tw + sx) * 4;
                let dst = ((cy + y) * w + cx + x) * 4;
                out[dst..dst + 4].copy_from_slice(&rgba[src..src + 4]);
            }
        }
    }
    Some((w as u32, h as u32, out))
}

/// Summary and texture sheet of a texture dictionary for the preview.
pub(crate) fn texture_dict_preview(dict: &rage_formats::ytd::TextureDictionary) -> (Meta, String, Option<Rgba>) {
    let names: Vec<&str> = dict.textures.iter().take(8).map(|t| t.name.as_str()).collect();
    let more = if dict.textures.len() > 8 { ", …" } else { "" };
    let shown = dict.textures.len().min(SHEET_CELLS);
    let meta = vec![
        kv("Textures", dict.textures.len()),
        kv("Contains", format!("{}{more}", names.join(", "))),
        note(format!("The preview shows {shown} of them. Double-click to open the dictionary.")),
    ];
    (meta, String::new(), texture_sheet(&dict.textures))
}

pub(crate) fn texture_image(t: &rage_formats::texture::Texture) -> Option<Rgba> {
    t.to_rgba().map(|rgba| (t.width, t.height, rgba))
}

/// Preview with an optional image: textures and texture dictionaries show a picture.
pub(crate) fn load_preview(source: PreviewSource, keys: Option<Arc<GtaVKeys>>) -> (Meta, String, Option<Rgba>) {
    match source {
        virt @ PreviewSource::Virtual { .. } => load_found(resolve_job_source(virt, &keys), keys),
        PreviewSource::Texture(dict, idx) => image::texture_preview(&dict, idx),
        other => match image::dictionary_preview(other) {
            Ok(shown) => shown,
            Err(other) => match image::picture_preview(other) {
                Ok(shown) => shown,
                Err(other) => {
                    // A program shows its icon above what else is known about it.
                    let icon = image::program_icon(&other);
                    let (mut meta, body) = load_preview_text(other, keys);
                    if icon.is_some() {
                        meta.insert(0, kv("Icon", "the program's own"));
                    }
                    (meta, body, icon)
                }
            },
        },
    }
}

/// The preview of a resolved job source, with the matching line of a text hit first.
fn load_found(found: Found, keys: Option<Arc<GtaVKeys>>) -> (Meta, String, Option<Rgba>) {
    let (mut meta, body, image) = match found.source {
        // Not looked up in its folder: resolved by its path alone.
        virt @ PreviewSource::Virtual { .. } => {
            let (meta, body) = load_preview_text(virt, keys);
            (meta, body, None)
        }
        other => load_preview(other, keys),
    };
    if let Some(line) = found.matching {
        meta.insert(0, kv("Match", line));
    }
    (meta, body, image)
}

/// Returns (metadata, preview body). A file that cannot be read shows an "Error" row, which is logged too.
pub(crate) fn load_preview_text(source: PreviewSource, keys: Option<Arc<GtaVKeys>>) -> (Meta, String) {
    let (meta, body) = preview_text(source, keys);
    for (_, error) in meta.iter().filter(|(key, _)| key == "Error") {
        log::warn!("Preview: {error}");
    }
    (meta, body)
}

fn preview_text(source: PreviewSource, keys: Option<Arc<GtaVKeys>>) -> (Meta, String) {
    match source {
        PreviewSource::Virtual { game_dir, vpath, query: Some(query), overlay } => {
            virtual_match_preview(game_dir, vpath, query, overlay, keys)
        }
        PreviewSource::Virtual { game_dir, vpath, query: None, overlay } => {
            virtual_preview(&game_dir, &vpath, overlay, keys)
        }
        PreviewSource::Rpf8(rpf, i) => rpf8_preview(&rpf, i),
        PreviewSource::Rpf9(rpf, i) => rpf9_preview(&rpf, i),
        PreviewSource::Gta4(a, i) => gta4_preview(&a, i),
        PreviewSource::Texture(..) => (Meta::new(), String::new()),
        PreviewSource::DiskFile(path) => disk_file_preview(&path),
        PreviewSource::DiskArchive(path) => disk_archive_preview(&path, keys),
        PreviewSource::Entry(rpf, id) => entry_preview(&rpf, id),
    }
}

/// A text search hit: the preview of the file, with the matching line first.
fn virtual_match_preview(
    game_dir: PathBuf,
    vpath: String,
    query: String,
    overlay: bool,
    keys: Option<Arc<GtaVKeys>>,
) -> (Meta, String) {
    let matching = vfs::resolve(&game_dir, &vpath, keys.clone())
        .ok()
        .and_then(|node| rage_index::snippet(&rage_index::node_text(&node)?, &query));
    let (mut meta, body) = preview_text(PreviewSource::Virtual { game_dir, vpath, query: None, overlay }, keys);
    if let Some(line) = matching {
        meta.insert(0, kv("Match", line));
    }
    (meta, body)
}

/// A search hit, resolved on disk (or through the mods overlay).
fn virtual_preview(game_dir: &Path, vpath: &str, overlay: bool, keys: Option<Arc<GtaVKeys>>) -> (Meta, String) {
    let resolved = if overlay {
        rage_mods::resolve(game_dir, vpath, keys.clone()).map(|(n, _)| n)
    } else {
        vfs::resolve(game_dir, vpath, keys.clone())
    };
    match resolved {
        Ok(node) => node_preview(node, keys),
        Err(e) => (vec![kv("Error", e)], String::new()),
    }
}

fn node_preview(node: Node, keys: Option<Arc<GtaVKeys>>) -> (Meta, String) {
    match node {
        Node::ArchiveFile(rpf, id) => load_preview_text(PreviewSource::Entry(rpf, id), keys),
        Node::ArchiveDir(rpf, id) if id == Rpf7::ROOT => (archive_info(&rpf), String::new()),
        Node::ArchiveDir(..) | Node::Dir(_) => (Meta::new(), String::new()),
        Node::PlainFile(p) => load_preview_text(PreviewSource::DiskFile(p), keys),
        other => other_node_preview(other),
    }
}

fn other_node_preview(node: Node) -> (Meta, String) {
    match node {
        Node::Rpf8File(rpf, i) => rpf8_preview(&rpf, i),
        Node::Rpf9File(rpf, i) => rpf9_preview(&rpf, i),
        Node::Rpf9Dir(rpf, dir) if dir.is_empty() => (rpf9_archive_info(&rpf), String::new()),
        Node::Gta4File(a, i) => gta4_preview(&a, i),
        Node::Gta4Dir(a, i) if i == rage_rpf::Gta4Archive::ROOT => (gta4_archive_info(&a), String::new()),
        _ => (Meta::new(), String::new()),
    }
}

fn disk_file_preview(path: &Path) -> (Meta, String) {
    if openrage_app::metadata::is_metadata(&path.file_name().unwrap_or_default().to_string_lossy()) {
        return match std::fs::read(path)
            .map_err(anyhow::Error::from)
            .and_then(|d| openrage_app::metadata::from_bytes(&d))
        {
            Ok(xml) => metadata_lines(xml),
            Err(e) => (vec![kv("Error", e)], String::new()),
        };
    }
    if let Some(kind) = openrage_app::texttable::Kind::of(&path.to_string_lossy()) {
        return match std::fs::read(path) {
            Ok(data) => text_table_preview(kind, &data),
            Err(e) => (vec![kv("Error", e)], String::new()),
        };
    }
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("wpl")) {
        let game = openrage_app::gta4::game_folder(path);
        return match std::fs::read(path)
            .map_err(anyhow::Error::from)
            .and_then(|d| openrage_app::gta4::wpl_to_text(game.as_deref(), &d))
        {
            Ok(converted) => wpl_preview(table_text_preview("GTA IV placement file", Ok(converted))),
            Err(e) => (vec![kv("Error", format!("{e:#}"))], String::new()),
        };
    }
    let mut data = Vec::new();
    match File::open(path).and_then(|f| f.take(1 << 20).read_to_end(&mut data)) {
        Ok(_) => (Meta::new(), preview::render(&data)),
        Err(e) => (vec![kv("Error", e)], String::new()),
    }
}

fn disk_archive_preview(path: &Path, keys: Option<Arc<GtaVKeys>>) -> (Meta, String) {
    if rage_rpf::Gta4Archive::file_is_gta4(path) {
        return entry::info_or_error(rage_rpf::Gta4Archive::open_default(path), gta4_archive_info);
    }
    // GTA VI: a texture pool.
    if browser::is_texture_pool(&path.to_string_lossy()) {
        return texture_pool_preview(path);
    }
    // GTA VI: RPF9. Described from its header and a stored index: no scan here.
    if rage_rpf::Rpf9::file_is_rpf9(path) {
        return entry::info_or_error(rage_rpf::Rpf9::open(path), rpf9_archive_info);
    }
    // RDR2: RPF8, not RPF7.
    if rage_rpf::Rpf8::file_is_rpf8(path) {
        return entry::info_or_error(rage_rpf::Rpf8::open_default(path), rpf8_archive_info);
    }
    entry::info_or_error(Rpf7::open(path, keys), archive_info)
}

fn texture_pool_preview(path: &Path) -> (Meta, String) {
    match rage_formats::ttpf::Pool::open(path) {
        Ok(pool) => {
            let plain = (0..pool.len()).filter(|i| pool.descriptor(*i).is_some_and(|d| d.is_2d())).count();
            let meta = vec![
                kv("Format", "Texture pool (GTA VI)"),
                kv("Textures", grouped(pool.len())),
                kv("Arrays, cube maps, volumes", grouped(pool.len() - plain)),
                note(
                    "Opens as folders of 64 textures. Textures have no names here, only numbers. \
                     Arrays, cube maps and volumes are not read yet; textures packed with BCPack \
                     are shown from their largest level that is not.",
                ),
            ];
            (meta, String::new())
        }
        Err(e) => (vec![kv("Error", e)], String::new()),
    }
}

fn entry_preview(rpf: &Rpf7, id: EntryId) -> (Meta, String) {
    let entry = rpf.entry(id).clone();
    if entry.is_archive() {
        return entry::info_or_error(rpf.open_child(id), archive_info);
    }
    if let Some(preview) = entry_special_preview(rpf, id, &entry.name) {
        return preview;
    }
    match entry.kind {
        EntryKind::Resource { size, .. } => entry::rpf7_resource(rpf, id, &entry, size),
        EntryKind::Binary { stored_size, size, encrypted, .. } => {
            entry::rpf7_file(rpf, id, stored_size, size, encrypted)
        }
        EntryKind::Directory { .. } => (Meta::new(), String::new()),
    }
}

/// The previews of entries with a dedicated format: metadata, media, scripts and text tables.
fn entry_special_preview(rpf: &Rpf7, id: EntryId, name: &str) -> Option<(Meta, String)> {
    if openrage_app::metadata::is_metadata(name)
        && let Some(preview) = metadata_preview(rpf, id)
    {
        return Some(preview);
    }
    if openrage_app::media::is_media(name)
        && let Ok(data) = rpf.read(id)
    {
        return Some(media_preview(&data));
    }
    if name.to_ascii_lowercase().ends_with(".ysc")
        && let Some(preview) = script_preview(rpf, id)
    {
        return Some(preview);
    }
    if let Some(kind) = openrage_app::texttable::Kind::of(name)
        && let Ok(data) = rpf.read(id)
    {
        return Some(text_table_preview(kind, &data));
    }
    None
}

fn media_preview(data: &[u8]) -> (Meta, String) {
    match openrage_app::media::rows(data) {
        Ok(rows) => {
            let mut meta: Meta = rows.into_iter().filter(|(_, v)| !v.is_empty()).collect();
            meta.push(note("Right-click → Export as SWF… opens it in Flash tools such as JPEXS or Ruffle."));
            (meta, String::new())
        }
        Err(e) => (vec![kv("Error", format!("{e:#}"))], String::new()),
    }
}

/// A text table shown as text in the preview.
pub(crate) fn text_table_preview(kind: openrage_app::texttable::Kind, data: &[u8]) -> (Meta, String) {
    table_text_preview(kind.name(), openrage_app::texttable::to_text(kind, data))
}

/// A placement file's preview: double-click shows it in 3D (not in the editor).
pub(crate) fn wpl_preview((meta, text): (Meta, String)) -> (Meta, String) {
    let mut meta: Meta = meta.into_iter().filter(|(k, v)| !(k.is_empty() && v.contains("ouble-click"))).collect();
    meta.push(note("Double-click to see its objects in 3D."));
    (meta, text)
}

/// A text table already converted to text (with its entry count) for the preview.
pub(crate) fn table_text_preview(format: &str, converted: anyhow::Result<(String, usize)>) -> (Meta, String) {
    match converted {
        Ok((text, count)) => {
            // The preview font has no tab glyph.
            let mut text = text.replace('\t', "    ");
            let mut meta = vec![kv("Format", format), kv("Entries", count)];
            if entry::cut_long_text(&mut text) {
                meta.push(note("Showing the start; double-click to open all of it in the editor."));
            } else {
                meta.push(note("Double-click to open it in the editor."));
            }
            (meta, text)
        }
        Err(e) => (vec![kv("Error", format!("{e:#}"))], String::new()),
    }
}

/// Metadata shown as XML in the preview (the start of it for big files).
pub(crate) fn metadata_preview(rpf: &Rpf7, id: EntryId) -> Option<(Meta, String)> {
    let xml = rpf.read(id).ok().and_then(|d| openrage_app::metadata::from_bytes(&d).ok())?;
    Some(metadata_lines(xml))
}

pub(crate) fn metadata_lines(xml: openrage_app::metadata::Xml) -> (Meta, String) {
    let mut meta = vec![kv("Format", xml.encoding.name())];
    if let Some(root) = &xml.root {
        meta.push(kv("Content", root));
    }
    meta.push(kv("XML", human_size(xml.text.len() as u64)));
    if !xml.errors.is_empty() {
        meta.push(kv("Unreadable parts", xml.errors.len()));
    }
    let mut text = xml.text;
    if entry::cut_long_text(&mut text) {
        meta.push(note("Showing the start; double-click to see all of it."));
    } else {
        meta.push(note("Double-click to open it as XML."));
    }
    (meta, text)
}

/// What a Red Dead Redemption 2 particle file holds: counts, and each effect with its parts.
fn particle_preview(mut meta: Meta, res: Result<rage_resource::Resource, String>) -> (Meta, String) {
    let model = res.and_then(|r| rage_formats::ypt_model::parse(&r).map_err(|e| e.to_string()));
    match model {
        Ok(m) => {
            meta.push(kv("Effects", m.effects.len()));
            meta.push(kv("Emitter rules", m.emitters.len()));
            meta.push(kv("Particle rules", m.particles.len()));
            meta.push(note("Double-click to edit its effects, parts and values."));
            let text = m
                .effects
                .iter()
                .map(|e| {
                    let parts: Vec<&str> =
                        e.events.iter().filter_map(|ev| ev.particle.map(|i| m.particles[i].name.as_str())).collect();
                    format!("{}\n    {}\n", e.name, parts.join(", "))
                })
                .collect();
            (meta, text)
        }
        Err(e) => {
            meta.push(kv("Error", e));
            (meta, String::new())
        }
    }
}

/// Facts about a file in an RDR2 archive, and its text when it is text.
pub(crate) fn rpf8_preview(rpf: &rage_rpf::Rpf8, i: usize) -> (Meta, String) {
    let Some(e) = rpf.entries().and_then(|es| es.get(i)) else { return (Meta::new(), String::new()) };
    // Type and size are already in the file's general info.
    let mut meta = entry::rpf8_facts(e);
    if entry::rpf8_is_text_table(rpf, i, e) {
        let (table, text) = table_text_preview("RDR2 text table", openrage_app::texttable::rdr2_entry_to_text(rpf, i));
        meta.extend(table);
        return (meta, text);
    }
    if entry::rpf8_is_metadata(rpf, i, e) {
        return entry::rpf8_metadata(rpf, i, meta);
    }
    if rpf.entry_name(i).to_ascii_lowercase().ends_with(".ypt") && e.resource_version().is_some() {
        return particle_preview(meta, rpf.read_resource(e).map_err(|e| e.to_string()));
    }
    if entry::rpf8_never_text(e) {
        return (meta, String::new());
    }
    entry::rpf8_text(meta, rpf.read(e))
}

/// Format, encryption and counts of a GTA IV archive.
pub(crate) fn gta4_archive_info(a: &rage_rpf::Gta4Archive) -> Meta {
    let ids = 1..a.len();
    let dirs = ids.clone().filter(|&i| a.entry(i).is_dir()).count();
    let resources = ids.clone().filter(|&i| a.entry(i).resource_type().is_some()).count();
    let mut meta = vec![
        kv("Archive", a.display_name()),
        kv("Format", format!("{} (GTA IV)", a.format().name())),
        kv("Encryption", if a.is_encrypted() { "AES" } else { "none" }),
    ];
    if dirs > 0 {
        meta.push(kv("Folders", dirs));
    }
    meta.push(kv("Files", a.len() - 1 - dirs - resources));
    meta.push(kv("Resources", resources));
    meta
}

/// Details of a file in a GTA IV archive; plain text files are shown as text.
pub(crate) fn gta4_preview(a: &rage_rpf::Gta4Archive, i: rage_rpf::Gta4EntryId) -> (Meta, String) {
    let e = a.entry(i);
    let form = TextForm::of(&e.name).filter(|f| f.in_window() && *f != TextForm::Placements);
    if let (Some(form), false) = (form, matches!(e.kind, rage_rpf::Gta4EntryKind::Dir { .. })) {
        return entry::gta4_text_form(a, i, form);
    }
    match e.kind {
        rage_rpf::Gta4EntryKind::Resource { resource_type, .. } => entry::gta4_resource(a, i, resource_type),
        rage_rpf::Gta4EntryKind::File { .. } if e.name.to_ascii_lowercase().ends_with(".wpl") => entry::gta4_wpl(a, i),
        rage_rpf::Gta4EntryKind::File { .. } if e.name.to_ascii_lowercase().ends_with(".sco") => entry::gta4_sco(a, i),
        rage_rpf::Gta4EntryKind::File { stored, compressed, .. } => entry::gta4_file(a, i, stored, compressed),
        rage_rpf::Gta4EntryKind::Dir { .. } => (Meta::new(), String::new()),
    }
}

/// Overview of a GTA VI archive (RPF9): what was recovered, if it has been
/// indexed already. Never starts the scan.
pub(crate) fn rpf9_archive_info(rpf: &rage_rpf::Rpf9) -> Meta {
    use openrage_app::extract::human_size;
    let mut meta = vec![
        kv("Format", "RPF9 (GTA VI)"),
        kv("Data", human_size(rpf.data_len())),
        kv("Declared index slots", grouped(rpf.header().entry_count as usize)),
        kv("TOC transform tag", format!("{:#04x}", rpf.header().toc_transform)),
    ];
    match openrage_app::rpf9::known_entries(rpf) {
        Some(entries) => {
            let c = openrage_app::rpf9::coverage(rpf, &entries);
            meta.push(kv(if rpf.is_native() { "Files" } else { "Recovered files" }, grouped(c.files as usize)));
            meta.push(kv("Unpacked", human_size(c.unpacked)));
            if rpf.is_native() {
                meta.push(note(
                    "Read with the game's executable. The table holds only hashes of names: files whose name is \
                     not known are under entries/.",
                ));
                return meta;
            }
            meta.push(kv("Not read", human_size(c.unread)));
        }
        None => meta.push(note(
            "Not indexed yet: opening it reads the whole archive once, which takes a while for large ones.",
        )),
    }
    meta.push(note(
        "The table of contents is encrypted, so names and folders are unknown. Files are found in the data itself \
         and named by their offset; data that is neither zlib, Bink 2 nor an audio container is not listed. \
         Recovered streams do not correspond one-to-one to the declared index slots.",
    ));
    meta
}

/// Facts about a recovered file of a GTA VI archive, and the start of it as
/// text or hex.
pub(crate) fn rpf9_preview(rpf: &rage_rpf::Rpf9, i: usize) -> (Meta, String) {
    let Some(entries) = rpf.loaded() else { return (Meta::new(), String::new()) };
    let Some(e) = entries.get(i) else { return (Meta::new(), String::new()) };
    let mut meta = entry::rpf9_facts(rpf, e);
    if let Some(xml) = entry::rpf9_metadata(rpf, i, e) {
        let (more, text) = metadata_lines(xml);
        meta.extend(more);
        return (meta, text);
    }
    if let Some(facts) = openrage_app::gta6::facts::listing(rpf, i, &rpf.entry_name(e).to_ascii_lowercase()) {
        meta.extend(facts);
        return (meta, String::new());
    }
    if entry::rpf9_never_text(rpf, e) {
        return (meta, String::new());
    }
    match entry::rpf9_start(rpf, e, &mut meta) {
        Some(start) => (meta, entry::rpf9_text(&start)),
        None => (meta, String::new()),
    }
}

/// Overview of an RDR2 archive (RPF8).
pub(crate) fn rpf8_archive_info(rpf: &rage_rpf::Rpf8) -> Meta {
    let mut meta = vec![kv("Format", "RPF8")];
    match rpf.entries() {
        Some(entries) => {
            let archives = entries.iter().filter(|e| e.ext_id == 0).count();
            let resources = entries.iter().filter(|e| e.is_resource).count();
            meta.push(kv("Entries", entries.len()));
            meta.push(kv("Resources", resources));
            meta.push(kv("Nested archives", archives));
        }
        None => meta.push(note("The entry table is encrypted: set up the RDR2 keys to see what is inside.")),
    }
    meta
}

pub(crate) fn archive_info(rpf: &Rpf7) -> Meta {
    let (mut dirs, mut files, mut resources, mut archives) = (0, 0, 0, 0);
    for e in rpf.entries() {
        match e.kind_label() {
            "dir" => dirs += 1,
            "rpf" => archives += 1,
            "resource" => resources += 1,
            _ => files += 1,
        }
    }
    vec![
        kv("Format", "RPF7"),
        kv("Encryption", format!("{:?}", rpf.encryption())),
        kv("Folders", dirs),
        kv("Files", files),
        kv("Resources", resources),
        kv("Nested archives", archives),
    ]
}

/// A script's facts and the start of its strings, for the preview.
pub(crate) fn script_preview(rpf: &Rpf7, id: EntryId) -> Option<(Meta, String)> {
    let s = rage_formats::ysc::parse(&rpf.read_resource(id).ok()?).ok()?;
    let functions = s.disassemble().map(|c| c.iter().filter(|i| i.name == "ENTER").count()).unwrap_or(0);
    let strings = s.all_strings();
    let meta = vec![
        kv("Script", &s.name),
        kv("Code", human_size(s.code.len() as u64)),
        kv("Functions", functions),
        kv("Natives", s.natives.len()),
        kv("Statics", s.statics.len()),
        kv("Strings", strings.len()),
        note("Double-click to read the disassembly."),
    ];
    let mut text = String::from("Strings used by the script:\n\n");
    entry::push_strings(&mut text, &strings);
    Some((meta, text))
}

#[cfg(test)]
mod tests;
