//! WAV files or an openFormats `.oac` (OpenIV's export of a container, with its folder of WAVs) dropped on a
//! GTA V audio container (`.awc`) or its folder, imported there, or picked with Replace… on one: the container
//! is written again with the new sounds, after the drop dialog has shown what changes (which sounds, their
//! length and format). As in OpenIV, the files are not copied in themselves.
//!
//! In an opened container (the file list or the audio player) Replace… works on the selected sound, Import… also
//! adds sounds, and Delete takes sounds out.

use openrage_app::audio::replace::{self, Replaced, WavsTo};
use openrage_app::install::LooseFile;
use rage_formats::awc::Awc;

use crate::drop_ui::{Pending, Place};
use crate::*;

/// The container dropped files go to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AwcTarget {
    /// The container's virtual path and name.
    pub(crate) vpath: String,
    pub(crate) name: String,
    /// The archive folder it is in, as the drop dialog sees it.
    pub(crate) place: Place,
    /// Which of its sounds WAV files go to.
    pub(crate) to: WavsTo,
}

/// Why the sounds of an opened container cannot be changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Locked {
    /// Streamed audio of a kind that is not written yet.
    Stream,
    /// Red Dead Redemption 2 and GTA VI.
    OtherGame,
    /// An ADPCM stream: its channels can be replaced, but no sound can be added or deleted.
    StreamChannels,
}

impl Locked {
    /// The windows' `audio-locked` (0: not locked).
    pub(crate) fn code(reason: Option<Self>) -> i32 {
        match reason {
            None => 0,
            Some(Self::Stream) => 1,
            Some(Self::OtherGame) => 2,
            Some(Self::StreamChannels) => 3,
        }
    }

    /// Whether a sound of the container can be given new audio.
    pub(crate) fn can_replace(reason: Option<Self>) -> bool {
        matches!(reason, None | Some(Self::StreamChannels))
    }

    fn reason(self, name: &str) -> String {
        match self {
            Self::Stream => format!(
                "{name} is streamed audio (music, radio, cutscenes): it can be played and saved as WAV, but not \
                 changed yet."
            ),
            Self::OtherGame => format!("{name} cannot be changed: only GTA V audio containers can."),
            Self::StreamChannels => format!(
                "{name} is streamed audio: its channels can be replaced, but sounds cannot be added or deleted."
            ),
        }
    }
}

/// Whether the sounds of `awc` (of the game in `game_dir`) can be changed, or why not.
pub(crate) fn locked(awc: &Awc, game_dir: Option<&Path>) -> Option<Locked> {
    use rage_formats::awc::WriteError;
    if game_dir
        .is_some_and(|d| matches!(openrage_app::detect::game_of(d, &["rdr2", "gta6"]), Some(Game::Rdr2 | Game::Gta6)))
    {
        return Some(Locked::OtherGame);
    }
    if awc.stream_format.is_some() {
        return match awc.stream_writable() {
            Ok(()) => Some(Locked::StreamChannels),
            Err(WriteError::NotGtaV) => Some(Locked::OtherGame),
            Err(_) => Some(Locked::Stream),
        };
    }
    awc.writable().err().map(|_| Locked::OtherGame)
}

/// [`locked`] for the container opened in the file list; `None` also when none is open.
pub(crate) fn open_locked(a: &App) -> Option<Locked> {
    match a.listing.as_ref().map(|l| &l.location) {
        Some(Location::Audio { awc }) => locked(awc, a.game_dir.as_deref()),
        _ => None,
    }
}

/// Where the new sounds come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Source {
    Wavs(Vec<PathBuf>),
    /// An `.oac`; its WAVs and clips are next to it.
    Oac(PathBuf),
}

fn is_awc(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".awc")
}

fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(s, _)| s)
}

/// What files give sounds from, and the name a container would have to match.
#[derive(Debug, PartialEq, Eq)]
struct Found {
    source: Source,
    name: Option<String>,
    /// The WAVs came as a folder (one sound each, as OpenIV exports a container).
    folder: bool,
}

/// The files next to an `.oac` that belong to it: its WAVs and facial animations.
fn is_part(name: &str) -> bool {
    replace::is_wav(name) || name.to_ascii_lowercase().ends_with(".yclip")
}

/// The sounds in a drop or import: one `.oac` (with its WAVs, if they came along), the folder of one, or WAV files
/// only. `Ok(None)`: ordinary files. `Err`: an `.oac` that cannot be used, and why (it is never copied as it is).
fn source_of(files: &[LooseFile]) -> Result<Option<Found>, String> {
    let oacs: Vec<&LooseFile> = files.iter().filter(|f| replace::is_oac(&f.rel)).collect();
    match oacs.as_slice() {
        [] => Ok(oac_beside(files).or_else(|| wavs_of(files))),
        [one] => with_parts_only(one, files).map(Some),
        many => Err(format!("{} .oac files: import one at a time, each is converted.", many.len())),
    }
}

/// The one `.oac` of a drop, unless files that do not belong to it came along.
fn with_parts_only(one: &LooseFile, files: &[LooseFile]) -> Result<Found, String> {
    match files.iter().find(|f| !replace::is_oac(&f.rel) && !is_part(&f.rel)) {
        Some(other) => Err(format!(
            "{} is converted, not copied: import it without other files ({}).",
            file_name(&one.rel),
            other.rel
        )),
        None => Ok(oac(one.source.clone())),
    }
}

/// The `.oac` next to the dropped folder of its WAVs.
fn oac_beside(files: &[LooseFile]) -> Option<Found> {
    let folder = only_folder(files).filter(|_| files.iter().all(|f| is_part(&f.rel)))?;
    let first = files.first()?;
    let dir = first.source.ancestors().nth(first.rel.split('/').count())?;
    vfs::find_case_insensitive(dir, &format!("{folder}.oac")).map(oac)
}

/// WAV files only: loose ones, or one folder of them.
fn wavs_of(files: &[LooseFile]) -> Option<Found> {
    let folder = only_folder(files);
    let loose = || files.iter().all(|f| !f.rel.contains('/'));
    if files.is_empty() || !files.iter().all(|f| replace::is_wav(&f.rel)) || !(folder.is_some() || loose()) {
        return None;
    }
    let single = || (files.len() == 1).then(|| stem(&files[0].rel));
    let name = folder.or_else(single).map(str::to_owned);
    let source = Source::Wavs(files.iter().map(|f| f.source.clone()).collect());
    Some(Found { source, name, folder: folder.is_some() })
}

fn file_name(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

fn oac(path: PathBuf) -> Found {
    let name = path.file_stem().map(|n| n.to_string_lossy().into_owned());
    Found { source: Source::Oac(path), name, folder: false }
}

/// The one top folder all `files` are in.
fn only_folder(files: &[LooseFile]) -> Option<&str> {
    let (first, _) = files.first()?.rel.split_once('/')?;
    files.iter().all(|f| f.rel.split_once('/').is_some_and(|(top, _)| top == first)).then_some(first)
}

/// The container files dropped on (or imported into) `listing` give new sounds to, and from what: the opened
/// container itself, or an `.awc` of an archive folder. An `.oac` goes to the one named like it; WAVs go to the
/// selected one, or the one named like the single WAV or their folder. `Ok(None)`: the files are copied as usual.
/// `Err`: audio with no container to go to, and what to do.
pub(crate) fn target_of(
    listing: &Listing,
    selected: Option<&Item>,
    files: &[LooseFile],
    overlay: &str,
) -> Result<Option<(AwcTarget, Source)>, String> {
    if let Location::Audio { .. } = listing.location {
        return into_opened(listing, selected, files, overlay);
    }
    let Some(found) = source_of(files)? else { return Ok(None) };
    let place = drop_ui::place_of(listing, overlay).ok().filter(|p| matches!(p, Place::Archive { .. }));
    let item = place.and_then(|place| Some((place, container(listing, selected, &found)?)));
    match item {
        Some((place, item)) => {
            let vpath = browser::join(&listing.vpath, &item.name);
            Ok(Some((AwcTarget { vpath, name: item.name.clone(), place, to: WavsTo::Named(None) }, found.source)))
        }
        None if needs_container(listing, &found) => Err(no_container(&found)),
        None => Ok(None),
    }
}

/// The `.awc` of an archive folder `found` goes to.
fn container<'a>(listing: &'a Listing, selected: Option<&'a Item>, found: &Found) -> Option<&'a Item> {
    let listed = |i: &&Item| i.kind != ItemKind::Dir && i.mark != Some(Mark::Removed) && is_awc(&i.name);
    // An .oac names its container: another one that happens to be selected is not meant.
    let selected = selected.filter(|_| !matches!(found.source, Source::Oac(_))).filter(listed);
    selected.or_else(|| {
        let name = found.name.as_deref()?;
        listing.items.iter().filter(listed).find(|i| stem(&i.name).eq_ignore_ascii_case(name))
    })
}

/// Whether `found` must not be copied as it is: an `.oac` anywhere, a folder of WAVs in an archive (but GTA IV
/// has no `.awc` containers: an ordinary folder there).
fn needs_container(listing: &Listing, found: &Found) -> bool {
    let archive = matches!(listing.location, Location::Archive(..) | Location::Rpf8(..));
    matches!(found.source, Source::Oac(_)) || (found.folder && archive)
}

/// Why audio was not imported: there is no container of its name here.
fn no_container(found: &Found) -> String {
    let name = found.name.as_deref().unwrap_or_default();
    let what = match &found.source {
        Source::Oac(_) => format!("{name}.oac was not imported"),
        Source::Wavs(_) => format!("The WAV files of {name} were not imported"),
    };
    format!(
        "{what}: there is no {name}.awc in this archive folder to convert it into. Open the folder that has \
         {name}.awc, or select another .awc and use Replace…"
    )
}

/// [`target_of`] for files dropped in an opened container: only audio, the selected sound as the fallback.
fn into_opened(
    listing: &Listing,
    selected: Option<&Item>,
    files: &[LooseFile],
    overlay: &str,
) -> Result<Option<(AwcTarget, Source)>, String> {
    if files.is_empty() {
        return Ok(None);
    }
    let Some(found) = source_of(files)? else { return Err(ONLY_AUDIO.to_owned()) };
    let to = WavsTo::Named(selected.and_then(sound_id));
    Ok(Opened::of(listing).target(overlay, to).map(|target| (target, found.source)))
}

const ONLY_AUDIO: &str = "An audio container takes .wav files or one .oac, no other files.";

/// The id a listed sound is named by.
fn sound_id(item: &Item) -> Option<u32> {
    u32::from_str_radix(&item.name, 16).ok()
}

/// An opened container, in the file list or in the audio player.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Opened {
    pub(crate) vpath: String,
    pub(crate) origin: Origin,
}

impl Opened {
    fn of(listing: &Listing) -> Self {
        Self { vpath: listing.vpath.clone(), origin: listing.origin }
    }

    /// The container as the target of new sounds: its folder is the place.
    fn target(&self, overlay: &str, to: WavsTo) -> Option<AwcTarget> {
        let stripped = drop_ui::strip_overlay(&self.vpath, overlay);
        let in_overlay = stripped.is_some() || self.origin != Origin::Base;
        let rel = stripped.unwrap_or_else(|| self.vpath.clone());
        let (folder, awc) = rel.rsplit_once('/')?;
        let place = Place::Archive { vpath: folder.to_owned(), in_overlay };
        Some(AwcTarget { vpath: self.vpath.clone(), name: awc.to_owned(), place, to })
    }
}

/// What is done to the sounds of the opened container.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Change {
    /// New audio for sounds it has (streams: for their channels).
    Replace,
    /// Sounds are added or taken out.
    Resize,
}

/// The container opened in the file list, unless it cannot be changed so (then a message says why).
fn changeable(ui: &AppWindow, change: Change) -> Option<Opened> {
    let (opened, reason) = with_app(|a| {
        let listing = a.listing.as_ref().filter(|l| matches!(l.location, Location::Audio { .. }))?;
        Some((Opened::of(listing), open_locked(a)))
    })?;
    let allowed = match change {
        Change::Replace => Locked::can_replace(reason),
        Change::Resize => reason.is_none(),
    };
    if allowed {
        return Some(opened);
    }
    let reason = reason?;
    show_error(ui, reason.reason(&container_window::file_name(&opened.vpath)));
    None
}

/// Whether the file list shows an opened container (the edit actions work on its sounds then).
pub(crate) fn active() -> bool {
    with_app(|a| matches!(a.listing.as_ref().map(|l| &l.location), Some(Location::Audio { .. })))
}

/// Import… in the container opened in the file list.
pub(crate) fn import(ui: &AppWindow) {
    if let Some(opened) = changeable(ui, Change::Resize) {
        pick_import(ui, opened);
    }
}

/// Replace… on the sound selected in the file list.
pub(crate) fn replace_selected(ui: &AppWindow) {
    let Some(opened) = changeable(ui, Change::Replace) else { return };
    let id = with_app(|a| a.listing.as_ref()?.items.get(a.selected?).and_then(sound_id));
    match id {
        Some(id) => pick_replacement(ui, opened, id),
        None => ui.set_status("Select a sound first.".into()),
    }
}

/// Delete on the sounds selected in the file list.
pub(crate) fn delete_selected(ui: &AppWindow) {
    let Some(opened) = changeable(ui, Change::Resize) else { return };
    let ids = with_app(|a| {
        let Some(l) = a.listing.as_ref() else { return Vec::new() };
        marks::picked(a).into_iter().filter_map(|i| l.items.get(i).and_then(sound_id)).collect::<Vec<u32>>()
    });
    delete(ui, &opened, ids);
}

/// Asks for WAV files or an `.oac` to import into `opened`.
pub(crate) fn pick_import(ui: &AppWindow, opened: Opened) {
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let title = format!("Import sounds into {}", container_window::file_name(&opened.vpath));
        let dialog = rfd::FileDialog::new().set_title(title).add_filter("WAV or .oac", &["wav", "WAV", "oac", "OAC"]);
        let Some(files) = dialog.pick_files() else { return };
        let _ = weak.upgrade_in_event_loop(move |ui| {
            bring_to_front(&ui);
            import_files(&ui, &opened, &files);
        });
    });
}

/// Converts the picked files for `opened` and shows the dialog; WAVs that name none of its sounds are added.
pub(crate) fn import_files(ui: &AppWindow, opened: &Opened, files: &[PathBuf]) {
    let found = source_of(&drop_ui::collect(files).files).and_then(|f| f.ok_or_else(|| ONLY_AUDIO.to_owned()));
    match found {
        Ok(found) => offer_opened(ui, opened, WavsTo::NamedOrNew, found.source),
        Err(reason) => show_error(ui, reason),
    }
}

/// Asks for the WAV file that replaces the sound `id` of `opened`.
pub(crate) fn pick_replacement(ui: &AppWindow, opened: Opened, id: u32) {
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let dialog = rfd::FileDialog::new().set_title(format!("Replace sound {id:08x}"));
        let Some(file) = dialog.add_filter("WAV audio", &["wav", "WAV"]).pick_file() else { return };
        let _ = weak.upgrade_in_event_loop(move |ui| {
            bring_to_front(&ui);
            replace_sound(&ui, &opened, id, file);
        });
    });
}

/// Lets the user pick a WAV for all channels of the opened stream and shows the dialog.
pub(crate) fn pick_stream_replacement(ui: &AppWindow, opened: Opened) {
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let dialog = rfd::FileDialog::new().set_title("Replace the stream's channels");
        let Some(file) = dialog.add_filter("WAV audio", &["wav", "WAV"]).pick_file() else { return };
        let _ = weak.upgrade_in_event_loop(move |ui| {
            bring_to_front(&ui);
            offer_opened(&ui, &opened, WavsTo::Stream, Source::Wavs(vec![file]));
        });
    });
}

/// Converts `file` for the sound `id` of `opened` and shows the dialog.
pub(crate) fn replace_sound(ui: &AppWindow, opened: &Opened, id: u32, file: PathBuf) {
    offer_opened(ui, opened, WavsTo::Sound(id), Source::Wavs(vec![file]));
}

fn offer_opened(ui: &AppWindow, opened: &Opened, to: WavsTo, source: Source) {
    if let Some(target) = opened.target(overlay_name(), to) {
        offer(ui, target, source);
    }
}

/// Deletes the sounds `ids` of `opened` as one change (one journal entry), in the background.
pub(crate) fn delete(ui: &AppWindow, opened: &Opened, ids: Vec<u32>) {
    let (Some(game_dir), keys) = with_app(|a| (a.game_dir.clone(), a.keys.clone())) else { return };
    if ids.is_empty() {
        return ui.set_status("Select a sound first.".into());
    }
    let vpath = opened.vpath.clone();
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let name = container_window::file_name(&vpath);
        let result = without(&game_dir, keys, &vpath, &ids);
        let _ = weak.upgrade_in_event_loop(move |ui| match result {
            Ok(data) => {
                let ops = vec![(vpath, OpTarget::Op(Op::Set(data)))];
                run_archive_ops(&ui, ops, deleted(&name, &ids), None);
            }
            Err(e) => show_error(&ui, format!("Cannot delete sounds of {name}: {e:#}")),
        });
    });
}

/// What deleting the sounds `ids` of the container `name` is called in the history.
fn deleted(name: &str, ids: &[u32]) -> String {
    match ids {
        [id] => format!("Deleted sound {id:08x} of {name}"),
        many => format!("Deleted {} sounds of {name}", many.len()),
    }
}

/// The container at `vpath`, as the game sees it (mods included), without the sounds `ids`.
fn without(game_dir: &Path, keys: Option<Arc<GtaVKeys>>, vpath: &str, ids: &[u32]) -> anyhow::Result<Vec<u8>> {
    let awc = openrage_app::audio::load(game_dir, keys, vpath)?;
    replace::without_sounds(&awc, &container_window::file_name(vpath), ids)
}

/// Lines of the preview at most; the rest are counted.
const PREVIEW_LINES: usize = 12;

/// The dialog's title and the lines under it for a replacement.
pub(crate) fn describe(target: &AwcTarget, replaced: &Replaced) -> (String, String) {
    let title = match replaced.changes.as_slice() {
        [one] => format!("Replace a sound of {} with {}", target.name, one.source),
        many => format!("Replace {} sounds of {}", many.len(), target.name),
    };
    let mut lines: Vec<String> = replaced.changes.iter().take(PREVIEW_LINES).map(|c| c.describe()).collect();
    if replaced.changes.len() > PREVIEW_LINES {
        lines.push(format!("… and {} more", replaced.changes.len() - PREVIEW_LINES));
    }
    lines.extend(replaced.notes.iter().cloned());
    (title, lines.join("\n"))
}

/// Files dropped on the file list or picked with Import…: when they give an audio container new sounds, converts
/// them in the background and asks where to write the container; audio with no container to go to is refused with
/// a message. False when the files are to be copied as usual.
pub(crate) fn dropped(ui: &AppWindow, files: &[LooseFile]) -> bool {
    let overlay = overlay_name();
    if active() && changeable(ui, Change::Replace).is_none() {
        return true;
    }
    let found = with_app(|a| match a.listing.as_ref() {
        Some(l) => target_of(l, a.selected.and_then(|i| l.items.get(i)), files, overlay),
        None => Ok(None),
    });
    match found {
        Ok(Some((target, source))) => offer(ui, target, source),
        Ok(None) => return false,
        Err(reason) => show_error(ui, reason),
    }
    true
}

/// Whether Replace… with `file` on the entry `name` gives an audio container new sounds.
pub(crate) fn replaces_sounds(name: &str, file: &Path) -> bool {
    let file = file.to_string_lossy();
    is_awc(name) && (replace::is_wav(&file) || replace::is_oac(&file))
}

/// Replace… with a WAV or `.oac` file on an `.awc` entry (`vpath`, `name`) of the archive folder shown.
pub(crate) fn replace_entry(ui: &AppWindow, vpath: &str, name: &str, file: PathBuf) {
    let place = with_app(|a| a.listing.as_ref().map(|l| drop_ui::place_of(l, overlay_name())));
    match place {
        Some(Ok(place)) => {
            let target = AwcTarget { vpath: vpath.to_owned(), name: name.to_owned(), place, to: WavsTo::Named(None) };
            let source =
                if replace::is_oac(&file.to_string_lossy()) { Source::Oac(file) } else { Source::Wavs(vec![file]) };
            offer(ui, target, source);
        }
        Some(Err(reason)) => ui.set_status(reason.into()),
        None => {}
    }
}

/// Reads the new sounds and the container, writes the new container, then opens the drop dialog for it.
fn offer(ui: &AppWindow, target: AwcTarget, source: Source) {
    let (Some(game_dir), keys) = with_app(|a| (a.game_dir.clone(), a.keys.clone())) else { return };
    ui.set_status(format!("Converting audio for {}…", target.name).into());
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let result = convert(&game_dir, keys, &target, &source);
        let _ = weak.upgrade_in_event_loop(move |ui| match result {
            Ok(replaced) => show(&ui, &game_dir, target, replaced),
            Err(e) => show_error(&ui, format!("Cannot replace sounds of {}: {e:#}", target.name)),
        });
    });
}

/// The container as the game sees it (mods included) with the new sounds (on the calling thread).
fn convert(
    game_dir: &Path,
    keys: Option<Arc<GtaVKeys>>,
    target: &AwcTarget,
    source: &Source,
) -> anyhow::Result<Replaced> {
    let awc = openrage_app::audio::load(game_dir, keys, &target.vpath)?;
    let wavs = match source {
        Source::Oac(path) => return replace::replace_with_oac(&awc, &target.name, path),
        Source::Wavs(wavs) => wavs,
    };
    let mut files = Vec::with_capacity(wavs.len());
    for path in wavs {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let data = std::fs::read(path).map_err(|e| anyhow::anyhow!("cannot read {name}: {e}"))?;
        files.push((name, data));
    }
    replace::replace_with_wavs(&awc, &target.name, &files, target.to)
}

/// The drop dialog for writing the new container: here (the game's archive) or in the overlay folder.
fn show(ui: &AppWindow, game_dir: &Path, target: AwcTarget, replaced: Replaced) {
    let game = drop_ui::game_kind(game_dir);
    let offer = drop_ui::offer(&game, &target.place, &drop_ui::mods_shown(game_dir, &target.place, game.overlay));
    let keep = with_app(|a| a.cfg.keep_originals.unwrap_or(true));
    let replaces = format!("{} is replaced.", target.name);
    let here_note = drop_ui::warned(&offer.here, replaces.clone(), keep);
    let mods_note = match &offer.mods.target {
        Ok(_) => replaces,
        Err(reason) => reason.clone(),
    };
    let (title, lines) = describe(&target, &replaced);
    ui.set_drop_title(title.into());
    ui.set_drop_names(lines.into());
    ui.set_drop_here_path(offer.here.shown.clone().into());
    ui.set_drop_here_note(here_note.into());
    ui.set_drop_here_ok(offer.here.target.is_ok());
    ui.set_drop_mods_path(offer.mods.shown.clone().into());
    ui.set_drop_mods_note(mods_note.into());
    ui.set_drop_mods_ok(offer.mods.target.is_ok());
    let what = match replaced.changes.as_slice() {
        [one] => format!("a sound of {} with {}", target.name, one.source),
        many => format!("{} sounds of {}", many.len(), target.name),
    };
    let select = row_to_select(&target, &replaced);
    let pending = Pending::replacing(what, offer, target.name, replaced.data, select);
    with_app(|a| a.pending_drop = Some(pending));
    ui.set_drop_visible(true);
}

/// The row to select once the container is written: in the opened container the first new sound (it stays open),
/// in its folder the container; nothing when the file list is elsewhere (a change made in the audio player).
fn row_to_select(target: &AwcTarget, replaced: &Replaced) -> Option<String> {
    let shown = with_app(|a| a.listing.as_ref().map(|l| l.vpath.clone()))?;
    if shown.eq_ignore_ascii_case(&target.vpath) {
        return replaced.changes.first().map(|c| format!("{:08x}", c.id));
    }
    let folder = browser::parent(&target.vpath).unwrap_or_default();
    shown.eq_ignore_ascii_case(&folder).then(|| target.name.clone())
}

#[cfg(test)]
mod tests;
