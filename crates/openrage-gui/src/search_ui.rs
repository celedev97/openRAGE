//! The search, in a window of its own: it looks in every archive of the game and lists what it finds. A hit is
//! shown in its folder in the main window, where everything can be done with it.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};

use slint::Model;

use crate::*;

thread_local! {
    static WINDOW: RefCell<Option<SearchWindow>> = const { RefCell::new(None) };
    /// The path of every hit on show.
    static PATHS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// Set once the hits that are being looked into are no longer the ones on show.
    static STALE: RefCell<Arc<AtomicBool>> = RefCell::new(Arc::new(AtomicBool::new(false)));
}

/// How many text hits are looked into before what was found is put on their lines.
const LOCATE_BATCH: usize = 16;

/// Counts the searches of the window, so that only the newest one is shown.
static RUN: LazyLock<Arc<AtomicU64>> = LazyLock::new(|| Arc::new(AtomicU64::new(0)));

/// The search window, if it was opened.
pub(crate) fn window() -> Option<SearchWindow> {
    WINDOW.with(|w| w.borrow().as_ref().map(ComponentHandle::clone_strong))
}

/// Shows the search window and searches for `query` right away, unless it is empty.
pub(crate) fn open(ui: &AppWindow, query: &str) {
    let Some(win) = window().or_else(|| create(ui)) else { return };
    win.set_theme_mode(ui.get_theme_mode());
    accent::apply(&win);
    let query = query.trim();
    if !query.is_empty() {
        win.set_query(query.into());
        run(ui, &win, query);
    }
    let _ = win.show();
    win.invoke_focus_field();
}

fn create(ui: &AppWindow) -> Option<SearchWindow> {
    let win = SearchWindow::new().ok()?;
    let own = win.as_weak();
    win.on_close_window(move || {
        if let Some(win) = own.upgrade() {
            let _ = win.hide();
        }
    });
    let (main, own) = (ui.as_weak(), win.as_weak());
    win.on_search(move |text| {
        if let (Some(ui), Some(win)) = (main.upgrade(), own.upgrade()) {
            match with_filters(&win, &text) {
                Ok(query) => run(&ui, &win, &query),
                Err(e) => show(&win, text.trim(), Err(e), 0),
            }
        }
    });
    let main = ui.as_weak();
    win.on_open_hit(move |row| with_ui(&main, |ui| open_hit(ui, row)));
    let (main, own) = (ui.as_weak(), win.as_weak());
    win.on_show_in_main(move || {
        if let (Some(ui), Some(win)) = (main.upgrade(), own.upgrade()) {
            navigate(&ui, &format!("?{}", win.get_shown()), true);
            let _ = ui.show();
        }
    });
    WINDOW.with(|w| *w.borrow_mut() = Some(win.clone_strong()));
    Some(win)
}

/// The query with the window's filters added as operators (`ext:ydr in:x64e.rpf …`), or what is wrong with them.
fn with_filters(win: &SearchWindow, text: &str) -> Result<String, String> {
    let filters = Filters {
        ext: win.get_filter_ext().into(),
        within: win.get_filter_in().into(),
        kind: win.get_filter_kind(),
        scope: win.get_filter_match(),
        min_size: win.get_filter_min_size().into(),
        max_size: win.get_filter_max_size().into(),
    };
    filters.query(text)
}

/// The filters of the window, as typed.
#[derive(Default)]
struct Filters {
    ext: String,
    within: String,
    kind: i32,
    scope: i32,
    min_size: String,
    max_size: String,
}

impl Filters {
    /// The text followed by the filters as operators.
    fn query(&self, text: &str) -> Result<String, String> {
        let mut parts: Vec<String> = text.split_whitespace().map(str::to_owned).collect();
        list_operator(&mut parts, "ext", &self.ext);
        list_operator(&mut parts, "in", &self.within);
        if let Some(kind) =
            ["", "file", "resource", "archive", "folder"].get(self.kind as usize).filter(|k| !k.is_empty())
        {
            parts.push(format!("kind:{kind}"));
        }
        if let Some(scope) = ["", "name", "hash", "text"].get(self.scope as usize).filter(|s| !s.is_empty()) {
            parts.push(format!("only:{scope}"));
        }
        let size = |s: &str| -> Result<Option<String>, String> {
            let s = s.trim().replace(' ', "");
            if s.is_empty() {
                return Ok(None);
            }
            rage_index::parse_size(&s)
                .map(|_| Some(s.clone()))
                .ok_or_else(|| format!("\"{s}\" is no size (try 500, 10kb, 1.5mb)"))
        };
        match (size(&self.min_size)?, size(&self.max_size)?) {
            (None, None) => {}
            (min, max) => parts.push(format!("size:{}..{}", min.unwrap_or_default(), max.unwrap_or_default())),
        }
        Ok(parts.join(" "))
    }
}

/// `key:a,b` for the values of a list, and `-key:c,d` for those led by `-`.
fn list_operator(parts: &mut Vec<String>, key: &str, list: &str) {
    let values = list.split([',', ' ', ';']).map(str::trim).filter(|v| !v.is_empty() && *v != "-");
    let (not, yes): (Vec<&str>, Vec<&str>) = values.partition(|v| v.starts_with('-'));
    if !yes.is_empty() {
        parts.push(format!("{key}:{}", yes.join(",")));
    }
    if !not.is_empty() {
        let not: Vec<&str> = not.iter().map(|v| &v[1..]).collect();
        parts.push(format!("-{key}:{}", not.join(",")));
    }
}

/// Starts a search; its hits replace those on show when it is done.
fn run(ui: &AppWindow, win: &SearchWindow, query: &str) {
    if query.is_empty() {
        return;
    }
    win.set_busy(true);
    win.set_failed(false);
    win.set_summary(format!("Searching for \"{query}\"…").into());
    let started = search::search_then(ui, query.to_owned(), Arc::clone(&RUN), |_, query, found, ms| {
        if let Some(win) = window() {
            show(&win, &query, found, ms);
        }
    });
    if !started {
        show(win, query, Err("no game folder is open".into()), 0);
    }
}

/// Shows what a search found, or why it found nothing.
pub(crate) fn show(win: &SearchWindow, query: &str, found: search::Found, ms: u128) {
    win.set_busy(false);
    win.set_shown(query.into());
    win.set_selected(-1);
    let (items, summary) = match found {
        Ok((results, complete)) => {
            win.set_failed(false);
            search::found_items(query, &results, complete, ms)
        }
        Err(e) => {
            win.set_failed(true);
            (Vec::new(), format!("Search failed: {e}"))
        }
    };
    win.set_summary(summary.into());
    PATHS.with(|p| *p.borrow_mut() = items.iter().map(|i| i.vpath.clone().unwrap_or_default()).collect());
    win.set_hits(ModelRc::new(VecModel::from(items.iter().map(hit).collect::<Vec<_>>())));
    locate_text_hits(query, &items);
}

/// The rows and paths of the hits found by their text.
fn text_hits(items: &[Item]) -> Vec<(usize, String)> {
    let text = |i: &Item| i.info == legend::HIT_TEXT;
    items.iter().enumerate().filter(|(_, i)| text(i)).filter_map(|(row, i)| Some((row, i.vpath.clone()?))).collect()
}

/// Reads the text hits in the background and adds to each line where the text is: the index only knows that a
/// file has the words, not where or how often. The lines fill in a few at a time; a new list of hits ends it.
fn locate_text_hits(query: &str, items: &[Item]) {
    let stale = Arc::new(AtomicBool::new(false));
    STALE.with(|s| s.replace(Arc::clone(&stale))).store(true, Ordering::Relaxed);
    let hits = text_hits(items);
    let place = with_app(|a| a.game_dir.clone().map(|dir| (dir, a.keys.clone(), a.overlay)));
    let (Some((game_dir, keys, overlay)), false) = (place, hits.is_empty()) else { return };
    let query = preview::text_hit_query(query);
    std::thread::spawn(move || {
        for batch in hits.chunks(LOCATE_BATCH) {
            if stale.load(Ordering::Relaxed) {
                return;
            }
            let notes = match_notes(&game_dir, &query, batch, keys.as_ref(), overlay);
            let stale = Arc::clone(&stale);
            let _ = slint::invoke_from_event_loop(move || {
                if let (Some(win), false) = (window(), stale.load(Ordering::Relaxed)) {
                    add_notes(&win, notes);
                }
            });
        }
    });
}

/// Where each of the text hits has the text searched for; those that cannot be read are left out.
fn match_notes(
    game_dir: &Path,
    query: &str,
    hits: &[(usize, String)],
    keys: Option<&Arc<GtaVKeys>>,
    overlay: bool,
) -> Vec<(usize, String)> {
    let note = |vpath: &str| preview::hit_match_note(game_dir, vpath, query, keys.cloned(), overlay);
    hits.iter().filter_map(|(row, vpath)| Some((*row, note(vpath)?))).collect()
}

/// Adds what was found out about the hits of these rows to their details.
fn add_notes(win: &SearchWindow, notes: Vec<(usize, String)>) {
    let hits = win.get_hits();
    for (row, note) in notes {
        if let Some(mut hit) = hits.row_data(row) {
            hit.detail = format!("{} · {note}", hit.detail).into();
            hits.set_row_data(row, hit);
        }
    }
}

/// The line of a hit: its name, what it is, and where.
fn hit(item: &Item) -> SearchHit {
    let (icon, tint) = badges::icon(&item.name, item.kind);
    let mut detail = Vec::new();
    if item.size > 0 {
        detail.push(openrage_app::extract::human_size(item.size));
    }
    detail.push(badges::type_name(&item.name, item.kind));
    if !item.info.is_empty() {
        detail.push(item.info.to_string());
    }
    let location = item.vpath.as_deref().and_then(browser::parent).unwrap_or_default();
    SearchHit {
        name: item.name.as_str().into(),
        icon: icon.into(),
        tint,
        detail: detail.join(" · ").into(),
        location: if location.is_empty() { "(game folder)".into() } else { location.into() },
    }
}

/// Shows a hit in its folder in the main window.
fn open_hit(ui: &AppWindow, row: i32) {
    let Some(path) = PATHS.with(|p| p.borrow().get(row as usize).cloned()) else { return };
    show_in_folder(ui, &path);
    let _ = ui.show();
}

/// The search window follows the main window's theme and accent.
pub(crate) fn set_theme(mode: i32) {
    if let Some(win) = window() {
        win.set_theme_mode(mode);
    }
}

pub(crate) fn set_accent() {
    if let Some(win) = window() {
        accent::apply(&win);
    }
}

#[cfg(test)]
mod tests;
