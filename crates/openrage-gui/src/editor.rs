//! Text editor windows. A file opens read-only; once edit mode is unlocked in
//! the main window it can be changed and saved, which writes it into the mods
//! folder (with undo) like every other change.

use openrage_app::gta4::TextForm;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use slint::ComponentHandle;

use openrage_app::texttable::{self, Kind};

use crate::{AppWindow, EditorWindow};

pub(crate) mod find;

/// How tabs are shown in the editor (the text field has no glyph for a
/// tab): as a visible arrow on request, else as blank space.
pub const TAB_SHOWN: char = '→';
pub const TAB_HIDDEN: char = '\u{a0}';

/// `Document::converted` value of script disassemblies.
const SCRIPT: &str = "script";
/// What a GTA VI file holds, as a list.
const LISTING: &str = "list of contents";
/// What a plugin makes of a file, beside OpenRAGE's own view of it.
const PLUGIN: &str = "plugin view";

/// A file loaded for editing.
pub struct Document {
    pub vpath: String,
    pub name: String,
    pub text: String,
    /// Original line endings and byte order mark, restored when saving.
    pub crlf: bool,
    pub bom: bool,
    /// Tabs are shown as [`TAB_SHOWN`] or [`TAB_HIDDEN`] (only when the file
    /// contains neither, so saving restores them exactly).
    pub tab_mark: bool,
    /// Why the file cannot be saved (empty: it can).
    pub locked_reason: String,
    /// Converted from this binary format for viewing (e.g. "PSO").
    pub converted: Option<String>,
    /// A binary text table shown as text; saving converts it back.
    pub table: Option<Kind>,
    /// A GTA IV file with a text form ([`TextForm`]: placements, path nodes,
    /// navigation meshes) shown as text: its original bytes.
    /// Saving converts the text back; unchanged lines keep their bytes.
    pub text_form: Option<Vec<u8>>,
    /// Metadata of Red Dead Redemption 2 shown as XML: its original bytes.
    pub metadata: Option<Vec<u8>>,
    /// A Red Dead Redemption 2 particle file (`.ypt`) shown as text: its original file. Saving applies the
    /// changed lines to it (see [`rage_formats::ypt_script`]).
    pub ypt: Option<Vec<u8>>,
    /// Other ways to show the same file, (label, text), the first shown first;
    /// empty for one way only. The window offers a choice between them.
    pub views: Vec<(String, String)>,
}

impl Document {
    /// Decodes file contents; `None` for binary data.
    pub fn from_bytes(vpath: String, data: &[u8]) -> Option<Self> {
        let name = vpath.rsplit('/').next().unwrap_or(&vpath).to_owned();
        let (bom, body) = match data.strip_prefix(b"\xEF\xBB\xBF") {
            Some(rest) => (true, rest),
            None => (false, data),
        };
        match std::str::from_utf8(body) {
            Ok(text) if !text.contains('\0') => {
                let crlf = text.contains("\r\n");
                let mut text = if crlf { text.replace("\r\n", "\n") } else { text.to_owned() };
                // Only when it can be undone exactly on saving.
                let tab_mark = text.contains('\t') && !text.contains(TAB_SHOWN) && !text.contains(TAB_HIDDEN);
                if tab_mark {
                    text = text.replace('\t', &TAB_HIDDEN.to_string());
                }
                Some(Self {
                    vpath,
                    name,
                    text,
                    crlf,
                    bom,
                    tab_mark,
                    locked_reason: String::new(),
                    converted: None,
                    table: None,
                    text_form: None,
                    metadata: None,
                    ypt: None,
                    views: Vec::new(),
                })
            }
            _ => {
                // Other encodings are shown but not saved (it would change the file's encoding).
                let text = rage_core::text::decode_text(data, usize::MAX)?;
                Some(Self {
                    vpath,
                    name,
                    text,
                    crlf: false,
                    bom: false,
                    tab_mark: false,
                    locked_reason: "This file is not UTF-8 text; it is shown read-only so its encoding stays intact."
                        .into(),
                    converted: None,
                    table: None,
                    text_form: None,
                    metadata: None,
                    ypt: None,
                    views: Vec::new(),
                })
            }
        }
    }

    /// A read-only view of text converted from a binary file (e.g. metadata as XML).
    pub fn converted(vpath: String, text: String, format: &str) -> Self {
        let name = format!("{} (XML)", vpath.rsplit('/').next().unwrap_or(&vpath));
        let locked_reason = format!(
            "Converted from {format} for viewing; it cannot be saved back yet. Use Export XML… to keep a copy."
        );
        Self {
            vpath,
            name,
            text,
            crlf: false,
            bom: false,
            tab_mark: false,
            locked_reason,
            converted: Some(format.to_owned()),
            table: None,
            text_form: None,
            metadata: None,
            ypt: None,
            views: Vec::new(),
        }
    }

    /// A read-only view of a script's disassembly.
    pub fn script(vpath: String, text: String) -> Self {
        let name = format!("{} (disassembly)", vpath.rsplit('/').next().unwrap_or(&vpath));
        Self {
            vpath,
            name,
            text,
            crlf: false,
            bom: false,
            tab_mark: false,
            locked_reason: "Disassembled from the compiled script for reading; scripts cannot be edited here.".into(),
            converted: Some(SCRIPT.into()),
            table: None,
            text_form: None,
            metadata: None,
            ypt: None,
            views: Vec::new(),
        }
    }

    /// A read-only list of what a GTA VI file holds (see `openrage_app::gta6::facts`).
    pub fn listing(vpath: String, text: String) -> Self {
        let name = format!("{} (contents)", vpath.rsplit('/').next().unwrap_or(&vpath));
        Self {
            vpath,
            name,
            text,
            crlf: false,
            bom: false,
            tab_mark: false,
            locked_reason: "A list of what the file holds, for reading; the file itself is not text.".into(),
            converted: Some(LISTING.into()),
            table: None,
            text_form: None,
            metadata: None,
            ypt: None,
            views: Vec::new(),
        }
    }

    /// A read-only view of what a plugin made of a file (its preview text),
    /// with OpenRAGE's own view of the file (`original`) to switch to.
    pub fn plugin_view(vpath: String, text: String, plugin: &str, original: Option<String>) -> Self {
        let name = vpath.rsplit('/').next().unwrap_or(&vpath).to_owned();
        let mut views = vec![(format!("Plugin: {plugin}"), text.clone())];
        views.extend(original.map(|o| ("Original (OpenRAGE)".to_owned(), o)));
        Self {
            name,
            locked_reason: format!("Made by the plugin {plugin}, for reading; the file itself is not text."),
            converted: Some(PLUGIN.into()),
            views: if views.len() > 1 { views } else { Vec::new() },
            ..Self::listing(vpath, text)
        }
    }

    /// A Red Dead Redemption 2 text table (`.yldb`) as editable text.
    pub fn rdr2_text_table(vpath: &str) -> anyhow::Result<Self> {
        let data = crate::read_rdr2_file(vpath)?;
        Self::from_table(vpath.to_owned(), Kind::Yldb, &data).map_err(anyhow::Error::msg)
    }

    /// Metadata of Red Dead Redemption 2 as editable XML; saving puts it back
    /// into `original`, the file it came from.
    pub fn rdr2_metadata(vpath: String, text: String, format: &str, original: Vec<u8>) -> Self {
        Self { locked_reason: String::new(), metadata: Some(original), ..Self::converted(vpath, text, format) }
    }

    /// Opens a file: text tables (`.gxt2`, `.nametable`) as editable text that
    /// is converted back on saving, other files via [`from_bytes`](Self::from_bytes).
    pub fn from_file(vpath: String, data: &[u8]) -> Result<Self, String> {
        if vpath.to_ascii_lowercase().ends_with(".ypt") {
            return Self::particles(vpath, data);
        }
        let Some(kind) = Kind::of(&vpath) else {
            return Self::from_bytes(vpath, data).ok_or_else(|| "not a text file".to_owned());
        };
        Self::from_table(vpath, kind, data)
    }

    fn from_table(vpath: String, kind: Kind, data: &[u8]) -> Result<Self, String> {
        let (mut text, _) = texttable::to_text(kind, data).map_err(|e| format!("{e:#}"))?;
        let name = vpath.rsplit('/').next().unwrap_or(&vpath).to_owned();
        let tab_mark = text.contains('\t') && !text.contains(TAB_SHOWN) && !text.contains(TAB_HIDDEN);
        if tab_mark {
            text = text.replace('\t', &TAB_HIDDEN.to_string());
        }
        Ok(Self {
            vpath,
            name,
            text,
            crlf: false,
            bom: false,
            tab_mark,
            locked_reason: String::new(),
            converted: None,
            table: Some(kind),
            text_form: None,
            metadata: None,
            ypt: None,
            views: Vec::new(),
        })
    }

    /// A Red Dead Redemption 2 particle file (`.ypt`) as editable text: one `set` line per keyframe list, and
    /// script lines (`rename`, `clone`...) can be added; saving writes the file again.
    fn particles(vpath: String, data: &[u8]) -> Result<Self, String> {
        let res = rage_rpf::rpf8::parse_resource_file(data).ok_or("not a Red Dead Redemption 2 particle file")?;
        let model = rage_formats::ypt_model::parse(&res).map_err(|e| e.to_string())?;
        let name = vpath.rsplit('/').next().unwrap_or(&vpath).to_owned();
        let text = rage_formats::ypt_script::export(&model).replacen(
            "then `openrage ypt apply`",
            "then save (more lines: rename OLD NEW, clone emitter|particle SRC NEW, ...)",
            1,
        );
        Ok(Self {
            vpath,
            name,
            text,
            crlf: false,
            bom: false,
            tab_mark: false,
            locked_reason: String::new(),
            converted: None,
            table: None,
            text_form: None,
            metadata: None,
            ypt: Some(data.to_vec()),
            views: Vec::new(),
        })
    }

    /// A GTA IV file as editable text (see [`TextForm::to_text`]).
    pub fn text_form(vpath: String, text: String, original: Vec<u8>) -> Self {
        let name = vpath.rsplit('/').next().unwrap_or(&vpath).to_owned();
        Self {
            vpath,
            name,
            text,
            crlf: false,
            bom: false,
            tab_mark: false,
            locked_reason: String::new(),
            converted: None,
            table: None,
            text_form: Some(original),
            metadata: None,
            ypt: None,
            views: Vec::new(),
        }
    }

    /// What saving writes: the text, or for text tables, files with a text form and metadata the converted file.
    pub fn save_bytes(&self, text: &str) -> Result<Vec<u8>, String> {
        let bytes = self.encode(text);
        if let Some(original) = &self.ypt {
            let res = rage_rpf::rpf8::parse_resource_file(original).ok_or("the original file cannot be read")?;
            let new = rage_formats::ypt_script::apply_text(&res, &String::from_utf8_lossy(&bytes))
                .map_err(|e| e.to_string())?;
            let raw = rage_rpf::rpf8::resource_file_with_pages(original, &new).ok_or("cannot write the file")?;
            return rage_rpf::rpf8::oodle_stored_resource_file(&raw).ok_or_else(|| "cannot pack the file".to_owned());
        }
        if let (Some(original), Some(form)) = (&self.text_form, TextForm::of(&self.vpath)) {
            let new = form.from_text(&String::from_utf8_lossy(&bytes), original).map_err(|e| format!("{e:#}"))?;
            return Ok(new.unwrap_or_else(|| original.clone()));
        }
        if let Some(original) = &self.metadata {
            return openrage_app::rdr2::metadata::from_xml(original, &String::from_utf8_lossy(&bytes))
                .map_err(|e| format!("{e:#}"));
        }
        match self.table {
            Some(kind) => texttable::from_text(kind, &String::from_utf8_lossy(&bytes)).map_err(|e| format!("{e:#}")),
            None => Ok(bytes),
        }
    }

    /// File contents for `text`, with the original line endings and BOM.
    pub fn encode(&self, text: &str) -> Vec<u8> {
        let mut out = Vec::with_capacity(text.len() + 3);
        if self.bom {
            out.extend_from_slice(b"\xEF\xBB\xBF");
        }
        let text = if self.tab_mark { text.replace([TAB_SHOWN, TAB_HIDDEN], "\t") } else { text.to_owned() };
        if self.crlf {
            out.extend_from_slice(text.replace("\r\n", "\n").replace('\n', "\r\n").as_bytes());
        } else {
            out.extend_from_slice(text.as_bytes());
        }
        out
    }
}

thread_local! {
    static OPEN: RefCell<Vec<(u64, EditorWindow)>> = const { RefCell::new(Vec::new()) };
    static NEXT_ID: Cell<u64> = const { Cell::new(0) };
}

/// Opens an editor window for `doc` (or brings an open one for the same file forward).
pub fn open(ui: &AppWindow, doc: Document) {
    let existing = OPEN.with(|o| {
        o.borrow().iter().find(|(_, w)| w.get_path().eq_ignore_ascii_case(&doc.vpath)).map(|(_, w)| w.clone_strong())
    });
    if let Some(win) = existing {
        let _ = win.show();
        return;
    }
    let Ok(win) = EditorWindow::new() else { return };
    fill_window(&win, ui, &doc);
    let id = NEXT_ID.with(|n| {
        n.set(n.get() + 1);
        n.get()
    });
    let doc = Rc::new(RefCell::new(doc));

    wire_save(&win, ui, &doc);
    wire_text_edited(&win, find::wire(&win));
    wire_main_window_links(&win, ui);
    wire_toggle_tabs(&win, &doc);
    wire_views(&win, &doc);
    wire_reload(&win, ui, &doc);
    wire_close(&win, id);
    crate::tour::editor::wire(ui, &win);

    if win.show().is_ok() {
        reset_view_soon(&win);
        OPEN.with(|o| o.borrow_mut().push((id, win)));
    }
}

/// Sets the initial look and content of a new editor window.
fn fill_window(win: &EditorWindow, ui: &AppWindow, doc: &Document) {
    win.set_overlay_folder(crate::overlay_name().into());
    win.set_write_in_game(crate::writes_in_game());
    win.set_theme_mode(ui.get_theme_mode());
    crate::accent::apply(win);
    win.set_mono_font(ui.get_mono_font());
    win.set_heading(doc.name.clone().into());
    win.set_path(doc.vpath.clone().into());
    // The text field of the cupertino style (macOS) starts its text closer to its edge.
    if cfg!(target_os = "macos") {
        win.set_text_inset(2.0);
    }
    set_text(win, &doc.text);
    win.set_editable(ui.get_edit_mode());
    win.set_locked_reason(doc.locked_reason.clone().into());
    win.set_status(status_line(doc).into());
    win.set_has_tabs(doc.tab_mark);
    set_views(win, doc);
}

/// The ways to show the document, the first one chosen.
fn set_views(win: &EditorWindow, doc: &Document) {
    let labels: Vec<slint::SharedString> = doc.views.iter().map(|(label, _)| label.into()).collect();
    win.set_views(slint::ModelRc::new(slint::VecModel::from(labels)));
    win.set_view(0);
}

/// The lines the text field shows for `text`: one more than its line breaks, so an empty text has one
/// and the empty line after a final line break counts (it gets a line number like the others).
pub fn line_count(text: &str) -> i32 {
    let breaks = text.bytes().filter(|&b| b == b'\n').count();
    i32::try_from(breaks + 1).unwrap_or(i32::MAX)
}

/// Shows `text` in the window, with its lines counted. A replace in the text before can no longer be taken back.
fn set_text(win: &EditorWindow, text: &str) {
    win.set_text(text.into());
    win.set_line_count(line_count(text));
    win.set_replace_undoable(false);
    win.invoke_text_set();
}

/// While the text is typed into, its lines are counted again and the find bar follows.
fn wire_text_edited(win: &EditorWindow, search: Rc<find::Search>) {
    let w = win.as_weak();
    win.on_text_edited(move |text| {
        if let Some(win) = w.upgrade() {
            win.set_line_count(line_count(&text));
            search.text_edited(&win, &text);
        }
    });
}

fn wire_save(win: &EditorWindow, ui: &AppWindow, doc: &Rc<RefCell<Document>>) {
    let (w, d, main) = (win.as_weak(), Rc::clone(doc), ui.as_weak());
    win.on_save(move || {
        let (Some(win), Some(ui)) = (w.upgrade(), main.upgrade()) else { return };
        let text = win.get_text().to_string();
        let doc = d.borrow();
        let bytes = match doc.save_bytes(&text) {
            Ok(b) => b,
            Err(e) => {
                log::error!("Cannot save: {e}");
                win.set_status(format!("Cannot save: {e}").into());
                return;
            }
        };
        win.set_saving(true);
        win.set_status(format!("Saving into the {} folder…", crate::write_folder()).into());
        let w2 = w.clone();
        crate::save_file(&ui, doc.vpath.clone(), bytes, format!("Edited {}", doc.name), move |result| {
            let Some(win) = w2.upgrade() else { return };
            win.set_saving(false);
            match result {
                Ok(msg) => {
                    win.set_modified(false);
                    win.set_status(msg.into());
                    if win.get_confirm_close() {
                        win.set_confirm_close(false);
                    }
                }
                Err(e) => {
                    log::error!("Saving failed: {e}");
                    win.set_status(format!("Saving failed: {e}").into());
                }
            }
        });
    });
}

/// The edit-mode toggle (owned by the main window) and the path copy button.
fn wire_main_window_links(win: &EditorWindow, ui: &AppWindow) {
    let main = ui.as_weak();
    win.on_set_edit_mode(move |on| {
        // The main window owns the edit mode; it tells every editor.
        if let Some(ui) = main.upgrade() {
            ui.set_edit_mode(on);
        }
    });
    let w = win.as_weak();
    win.on_copy_path(move || {
        let Some(win) = w.upgrade() else { return };
        let path = win.get_path();
        let msg = match crate::copy_to_clipboard(&path) {
            Ok(()) => format!("Copied {path}"),
            Err(e) => format!("Cannot copy to the clipboard: {e}"),
        };
        win.set_status(msg.into());
    });
}

fn wire_toggle_tabs(win: &EditorWindow, doc: &Rc<RefCell<Document>>) {
    let (w, d) = (win.as_weak(), Rc::clone(doc));
    win.on_toggle_tabs(move || {
        let Some(win) = w.upgrade() else { return };
        if !d.borrow().tab_mark {
            return;
        }
        let shown = !win.get_tabs_shown();
        win.set_text(show_tabs(&win.get_text(), shown).into());
        win.set_tabs_shown(shown);
        // The two ways to show a tab differ in length: places in the text are not where they were.
        win.invoke_text_set();
    });
}

/// Switches between the ways to show the document.
fn wire_views(win: &EditorWindow, doc: &Rc<RefCell<Document>>) {
    let (w, d) = (win.as_weak(), Rc::clone(doc));
    win.on_pick_view(move |i| {
        let Some(win) = w.upgrade() else { return };
        let mut doc = d.borrow_mut();
        let Some((_, text)) = usize::try_from(i).ok().and_then(|i| doc.views.get(i)).cloned() else { return };
        set_text(&win, &text);
        doc.text = text;
        win.set_view(i);
        win.set_status(status_line(&doc).into());
        reset_view_soon(&win);
    });
}

/// Reads the file again the way it was first opened: `Ok(None)` when it is no longer text.
fn read_document(ui: &AppWindow, vpath: String, converted: Option<String>) -> anyhow::Result<Option<Document>> {
    if converted.as_deref() == Some(PLUGIN) {
        return Ok(crate::plugins_ui::plugin_document(&vpath));
    }
    let converted = converted.is_some();
    if openrage_app::texttable::is_rdr2_text_table(&vpath) {
        Document::rdr2_text_table(&vpath).map(Some)
    } else if converted
        && (vpath.to_ascii_lowercase().ends_with(".ysc") || vpath.to_ascii_lowercase().ends_with(".sco"))
    {
        crate::read_script_listing(ui, &vpath).map(|text| Some(Document::script(vpath, text)))
    } else if converted {
        crate::read_xml(ui, &vpath).and_then(|x| crate::xmlview::as_document(vpath, x)).map(Some)
    } else {
        crate::read_file(ui, &vpath).map(|data| Document::from_file(vpath, &data).ok())
    }
}

fn wire_reload(win: &EditorWindow, ui: &AppWindow, doc: &Rc<RefCell<Document>>) {
    let (w, d, main) = (win.as_weak(), Rc::clone(doc), ui.as_weak());
    win.on_reload(move || {
        let (Some(win), Some(ui)) = (w.upgrade(), main.upgrade()) else { return };
        let (vpath, converted) = {
            let doc = d.borrow();
            (doc.vpath.clone(), doc.converted.clone())
        };
        match read_document(&ui, vpath, converted) {
            Ok(Some(new)) => {
                set_text(&win, &show_tabs(&new.text, win.get_tabs_shown()));
                reset_view_soon(&win);
                win.set_has_tabs(new.tab_mark);
                win.set_locked_reason(new.locked_reason.clone().into());
                win.set_modified(false);
                win.set_status(status_line(&new).into());
                set_views(&win, &new);
                *d.borrow_mut() = new;
            }
            Ok(None) => win.set_status("The file is no longer text.".into()),
            Err(e) => {
                log::error!("Cannot read the file: {e:#}");
                win.set_status(format!("Cannot read the file: {e:#}").into());
            }
        }
    });
}

fn wire_close(win: &EditorWindow, id: u64) {
    let w = win.as_weak();
    win.on_discard_and_close(move || {
        if let Some(win) = w.upgrade() {
            let _ = win.hide();
        }
        forget(id);
    });
    let w = win.as_weak();
    win.window().on_close_requested(move || {
        let Some(win) = w.upgrade() else { return slint::CloseRequestResponse::HideWindow };
        if win.get_modified() {
            win.set_confirm_close(true);
            return slint::CloseRequestResponse::KeepWindowShown;
        }
        forget(id);
        slint::CloseRequestResponse::HideWindow
    });
}

/// Scrolls to the top left once the window has its size.
fn reset_view_soon(win: &EditorWindow) {
    let weak = win.as_weak();
    slint::Timer::single_shot(std::time::Duration::from_millis(80), move || {
        if let Some(w) = weak.upgrade() {
            w.invoke_reset_view();
        }
    });
}

/// Switches how tabs look in the editor text.
pub fn show_tabs(text: &str, shown: bool) -> String {
    if shown {
        text.replace(TAB_HIDDEN, &TAB_SHOWN.to_string())
    } else {
        text.replace(TAB_SHOWN, &TAB_HIDDEN.to_string())
    }
}

/// What kind of file this is. The number of lines is shown beside it and follows the text.
fn status_line(doc: &Document) -> String {
    let endings = if doc.crlf { "CRLF" } else { "LF" };
    let tabs = if doc.tab_mark { " · contains tabs" } else { "" };
    if let Some(format) = &doc.converted {
        if format == SCRIPT {
            return "script disassembly".into();
        }
        if format == PLUGIN {
            return "read-only".into();
        }
        if format == LISTING {
            return format!("{LISTING}, read-only");
        }
        if doc.metadata.is_some() {
            return format!("XML of a {format} file, saved back in its own format");
        }
        return format!("XML converted from {format}");
    }
    if let Some(kind) = doc.table {
        return format!("{}, saved back in its own format", kind.name());
    }
    let encoding = if !doc.locked_reason.is_empty() {
        "other encoding"
    } else if doc.bom {
        "UTF-8 with BOM"
    } else {
        "UTF-8"
    };
    format!("{encoding} · {endings}{tabs}")
}

fn forget(id: u64) {
    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
        OPEN.with(|o| o.borrow_mut().retain(|(i, _)| *i != id));
    });
}

/// Follows the main window's edit mode.
pub fn set_editable(editable: bool) {
    OPEN.with(|o| o.borrow().iter().for_each(|(_, w)| w.set_editable(editable)));
}

/// Follows the chosen write target (GTA IV: update folder or game files).
pub fn set_write_in_game(on: bool) {
    OPEN.with(|o| o.borrow().iter().for_each(|(_, w)| w.set_write_in_game(on)));
}

pub fn set_theme(mode: i32) {
    OPEN.with(|o| o.borrow().iter().for_each(|(_, w)| w.set_theme_mode(mode)));
}

/// Whether an open editor shows its guided tour.
pub(crate) fn touring() -> bool {
    OPEN.with(|o| o.borrow().iter().any(|(_, w)| !w.get_tour().is_empty()))
}

/// The newest editor window (for debug snapshots).
#[cfg(debug_assertions)]
pub fn newest() -> Option<EditorWindow> {
    OPEN.with(|o| o.borrow().last().map(|(_, w)| w.clone_strong()))
}

/// Applies a changed accent color to every open window of this kind.
pub fn set_accent() {
    OPEN.with(|o| o.borrow().iter().for_each(|(_, w)| crate::accent::apply(w)));
}

#[cfg(test)]
mod tests;
