//! The editor of Red Dead Redemption 2 particle files (`.ypt`): effects, their parts and the curves of each
//! part as fields, with the colour of a colour curve beside it. Saving writes the file into the mods folder.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use rage_formats::ypt_edit::Ypt;
use rage_formats::ypt_model::{self, Key, KeyframeList, ParticleModel};
use rage_formats::ypt_script::run_line;
use rage_formats::ypt_sim::Sim;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::{AppWindow, ParticleItem, ParticleRow, ParticleWindow};

/// A value list being shown: its name, which of the lists of that name it is, and the keys.
struct Shown {
    prop: String,
    index: usize,
    keys: Vec<Key>,
}

struct State {
    vpath: String,
    name: String,
    original: Vec<u8>,
    ypt: Ypt,
    model: ParticleModel,
    /// Changed lists not written into `ypt` yet: (is emitter, rule, property, index) -> keys.
    edits: BTreeMap<(bool, String, String, usize), Vec<Key>>,
    effect: usize,
    part: usize,
    emitter: bool,
    /// What the value rows stand for: (list, key) of `shown`, `None` for a heading.
    rows: Vec<Option<(usize, usize)>>,
    shown: Vec<Shown>,
    sim: Sim,
}

thread_local! {
    static OPEN: RefCell<Vec<(u64, ParticleWindow)>> = const { RefCell::new(Vec::new()) };
    static NEXT: Cell<u64> = const { Cell::new(0) };
}

/// Opens the editor for a particle file (the whole resource file), or tells why it cannot.
pub(crate) fn open(ui: &AppWindow, vpath: String, data: Vec<u8>) -> Result<(), String> {
    let existing = OPEN.with(|o| {
        o.borrow().iter().find(|(_, w)| w.get_path().eq_ignore_ascii_case(&vpath)).map(|(_, w)| w.clone_strong())
    });
    if let Some(win) = existing {
        let _ = win.show();
        return Ok(());
    }
    let res = rage_rpf::rpf8::parse_resource_file(&data).ok_or("not a Red Dead Redemption 2 particle file")?;
    let model = ypt_model::parse(&res).map_err(|e| e.to_string())?;
    let ypt = Ypt::new(&res).map_err(|e| e.to_string())?;
    let name = vpath.rsplit('/').next().unwrap_or(&vpath).to_owned();
    let win = ParticleWindow::new().map_err(|e| e.to_string())?;
    win.set_overlay_folder(crate::overlay_name().into());
    win.set_write_in_game(crate::writes_in_game());
    win.set_theme_mode(ui.get_theme_mode());
    crate::accent::apply(&win);
    win.set_heading(name.clone().into());
    win.set_path(vpath.clone().into());
    win.set_editable(ui.get_edit_mode());
    let sim = Sim::new(&model, 0);
    let st = Rc::new(RefCell::new(State {
        vpath,
        name,
        original: data,
        ypt,
        model,
        edits: BTreeMap::new(),
        effect: 0,
        part: 0,
        emitter: false,
        rows: Vec::new(),
        shown: Vec::new(),
        sim,
    }));
    fill_all(&win, &mut st.borrow_mut());
    win.set_status(
        "Pick an effect, then one of its parts, then change the numbers. Nothing is written until you save.".into(),
    );
    wire(&win, ui, &st);
    // The picture of the effect moves: a step every 33 ms.
    let timer = Rc::new(slint::Timer::default());
    {
        let (w, s) = (win.as_weak(), Rc::clone(&st));
        timer.start(slint::TimerMode::Repeated, std::time::Duration::from_millis(33), move || {
            let Some(win) = w.upgrade() else { return };
            let mut st = s.borrow_mut();
            st.sim.step(1.0 / 30.0);
            draw(&win, &st.sim);
        });
    }
    let id = NEXT.with(|n| {
        n.set(n.get() + 1);
        n.get()
    });
    OPEN.with(|o| o.borrow_mut().push((id, win.clone_strong())));
    win.window().on_close_requested(move || {
        timer.stop();
        OPEN.with(|o| o.borrow_mut().retain(|(i, _)| *i != id));
        slint::CloseRequestResponse::HideWindow
    });
    win.show().map_err(|e| e.to_string())
}

/// The edit mode of the main window changed.
pub(crate) fn set_editable(editable: bool) {
    OPEN.with(|o| o.borrow().iter().for_each(|(_, w)| w.set_editable(editable)));
}

fn wire(win: &ParticleWindow, ui: &AppWindow, st: &Rc<RefCell<State>>) {
    let (w, s) = (win.as_weak(), Rc::clone(st));
    win.on_pick_effect(move |i| {
        let Some(win) = w.upgrade() else { return };
        let mut st = s.borrow_mut();
        st.effect = i.max(0) as usize;
        st.part = 0;
        new_sim(&mut st);
        fill_parts(&win, &st);
        fill_rows(&win, &mut st);
    });
    let (w, s) = (win.as_weak(), Rc::clone(st));
    win.on_pick_part(move |i| {
        let Some(win) = w.upgrade() else { return };
        let mut st = s.borrow_mut();
        st.part = i.max(0) as usize;
        win.set_part(i);
        fill_rows(&win, &mut st);
    });
    let (w, s) = (win.as_weak(), Rc::clone(st));
    win.on_pick_kind(move |k| {
        let Some(win) = w.upgrade() else { return };
        let mut st = s.borrow_mut();
        st.emitter = k == 1;
        win.set_kind(k);
        fill_rows(&win, &mut st);
    });
    let (w, s) = (win.as_weak(), Rc::clone(st));
    win.on_edit_cell(move |row, col, text| {
        let Some(win) = w.upgrade() else { return };
        let mut st = s.borrow_mut();
        match edit_cell(&mut st, row as usize, col as usize, text.as_str()) {
            Ok(()) => match flush(&mut st) {
                Ok(()) => {
                    win.set_modified(true);
                    new_sim(&mut st);
                }
                Err(e) => win.set_status(format!("Cannot apply the value: {e}").into()),
            },
            Err(e) => win.set_status(e.into()),
        }
        fill_rows(&win, &mut st);
    });
    let (w, s) = (win.as_weak(), Rc::clone(st));
    win.on_duplicate(move |new| {
        let Some(win) = w.upgrade() else { return };
        let mut st = s.borrow_mut();
        match duplicate(&mut st, new.trim()) {
            Ok(msg) => {
                win.set_modified(true);
                win.set_copy_name(SharedString::new());
                new_sim(&mut st);
                fill_all(&win, &mut st);
                win.set_status(msg.into());
            }
            Err(e) => win.set_status(format!("Cannot make the copy: {e}").into()),
        }
    });
    let s = Rc::clone(st);
    win.on_restart(move || s.borrow_mut().sim.reset());
    let main = ui.as_weak();
    win.on_set_edit_mode(move |on| {
        if let Some(ui) = main.upgrade() {
            ui.set_edit_mode(on);
        }
    });
    let (w, s, main) = (win.as_weak(), Rc::clone(st), ui.as_weak());
    win.on_save(move || {
        let (Some(win), Some(ui)) = (w.upgrade(), main.upgrade()) else { return };
        let bytes = match save_bytes(&mut s.borrow_mut()) {
            Ok(b) => b,
            Err(e) => return win.set_status(format!("Cannot save: {e}").into()),
        };
        win.set_saving(true);
        win.set_status(format!("Saving into the {} folder…", crate::write_folder()).into());
        let (vpath, name) = {
            let st = s.borrow();
            (st.vpath.clone(), st.name.clone())
        };
        let w2 = w.clone();
        crate::save_file(&ui, vpath, bytes, format!("Edited {name}"), move |result| {
            let Some(win) = w2.upgrade() else { return };
            win.set_saving(false);
            match result {
                Ok(msg) => {
                    win.set_modified(false);
                    win.set_status(msg.into());
                }
                Err(e) => win.set_status(format!("Saving failed: {e}").into()),
            }
        });
    });
    let w = win.as_weak();
    win.on_copy_path(move || {
        if let Some(win) = w.upgrade() {
            let _ = crate::copy_to_clipboard(&win.get_path());
        }
    });
}

const PREVIEW: (u32, u32) = (560, 190);

fn draw(win: &ParticleWindow, sim: &Sim) {
    let rgba = sim.render(PREVIEW.0 as usize, PREVIEW.1 as usize);
    let mut buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(PREVIEW.0, PREVIEW.1);
    buf.make_mut_bytes().copy_from_slice(&rgba);
    win.set_preview(slint::Image::from_rgba8(buf));
    win.set_preview_empty(sim.is_empty());
}

fn fill_all(win: &ParticleWindow, st: &mut State) {
    let items: Vec<ParticleItem> = st
        .model
        .effects
        .iter()
        .map(|e| ParticleItem {
            title: e.name.as_str().into(),
            detail: format!("{} part{}", e.events.len(), if e.events.len() == 1 { "" } else { "s" }).into(),
        })
        .collect();
    win.set_effects(ModelRc::new(VecModel::from(items)));
    win.set_effect(st.effect as i32);
    fill_parts(win, st);
    win.set_kind(i32::from(st.emitter));
    fill_rows(win, st);
}

fn new_sim(st: &mut State) {
    st.sim = Sim::new(&st.model, st.effect);
}

fn fill_parts(win: &ParticleWindow, st: &State) {
    let model = &st.model;
    let items: Vec<ParticleItem> = model
        .effects
        .get(st.effect)
        .map(|e| {
            e.events
                .iter()
                .enumerate()
                .map(|(i, ev)| {
                    let p = ev.particle.and_then(|p| model.particles.get(p)).map_or("?", |p| p.name.as_str());
                    let m = ev.emitter.and_then(|m| model.emitters.get(m)).map_or("?", |m| m.name.as_str());
                    ParticleItem { title: format!("{}. {p}", i + 1).into(), detail: format!("spawned by {m}").into() }
                })
                .collect()
        })
        .unwrap_or_default();
    win.set_parts(ModelRc::new(VecModel::from(items)));
    win.set_part(st.part as i32);
}

/// The rule being edited: its name and its value lists.
fn current_rule(st: &State) -> Option<(String, Vec<(String, &KeyframeList)>)> {
    let ev = st.model.effects.get(st.effect)?.events.get(st.part)?;
    if st.emitter {
        let r = st.model.emitters.get(ev.emitter?)?;
        Some((r.name.clone(), r.keyframes.iter().filter(|l| !l.keys.is_empty()).map(|l| (l.name.clone(), l)).collect()))
    } else {
        let r = st.model.particles.get(ev.particle?)?;
        let lists = r.behaviours.iter().flat_map(|b| &b.keyframes).filter(|l| !l.keys.is_empty());
        Some((r.name.clone(), lists.map(|l| (l.name.clone(), l)).collect()))
    }
}

fn fill_rows(win: &ParticleWindow, st: &mut State) {
    let mut rows = Vec::new();
    let mut refs = Vec::new();
    let mut shown = Vec::new();
    let mut note = String::new();
    if let Some((rule, mut lists)) = current_rule(st) {
        // Colour first, then size and glow, then the rest: what people come to change.
        lists.sort_by_key(|(n, _)| match n.to_ascii_lowercase() {
            n if n.contains("rgba") => 0,
            n if n.contains("size") || n.contains("emissive") => 1,
            _ => 2,
        });
        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
        for (name, list) in lists {
            let idx = *seen.entry(name.clone()).and_modify(|i| *i += 1).or_insert(0);
            let keys = st
                .edits
                .get(&(st.emitter, rule.clone(), name.clone(), idx))
                .cloned()
                .unwrap_or_else(|| list.keys.clone());
            let (title, hint, colour) = describe(&name);
            rows.push(ParticleRow {
                heading: true,
                title: if idx > 0 { format!("{title} ({})", idx + 1).into() } else { title.into() },
                hint: format!("{hint}   [time · {}]", if colour { "R G B A" } else { "x y z w" }).into(),
                ..Default::default()
            });
            refs.push(None);
            let li = shown.len();
            for (ki, k) in keys.iter().enumerate() {
                let v = k.value.map(fmt);
                rows.push(ParticleRow {
                    time: fmt(k.time).into(),
                    a: v[0].clone().into(),
                    b: v[1].clone().into(),
                    c: v[2].clone().into(),
                    d: v[3].clone().into(),
                    has_colour: colour,
                    colour: slint::Color::from_argb_f32(
                        k.value[3].clamp(0.0, 1.0),
                        k.value[0].clamp(0.0, 1.0),
                        k.value[1].clamp(0.0, 1.0),
                        k.value[2].clamp(0.0, 1.0),
                    ),
                    ..Default::default()
                });
                refs.push(Some((li, ki)));
            }
            shown.push(Shown { prop: name, index: idx, keys });
        }
        note = if st.emitter {
            format!("{rule}: how many particles are made, how long they live, how fast they go.")
        } else {
            format!("{rule}: colour, size, movement and look of each particle.")
        };
    }
    win.set_kind_help(note.into());
    win.set_rows(ModelRc::new(VecModel::from(rows)));
    st.rows = refs;
    st.shown = shown;
}

fn fmt(v: f32) -> String {
    let s = format!("{v:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// A readable title and hint for a list (`class:property`), and whether it is a colour.
fn describe(name: &str) -> (String, String, bool) {
    let (class, prop) = name.split_once(':').unwrap_or(("", name));
    let words = |s: &str| {
        let s = s.trim_start_matches("m_").trim_end_matches("KFP");
        let mut out = String::new();
        for c in s.chars() {
            if c.is_uppercase() && !out.is_empty() {
                out.push(' ');
            }
            out.extend(c.to_lowercase());
        }
        out
    };
    let colour = prop.contains("rgba");
    let known = match prop {
        "m_rgbaMinKFP" => Some(("Colour (lower end)", "each particle picks a colour between the two ends")),
        "m_rgbaMaxKFP" => Some(("Colour (upper end)", "each particle picks a colour between the two ends")),
        "m_emissiveIntensityKFP" => Some(("Glow", "how much light the particle gives off")),
        "m_spawnRateOverTimeKFP" => Some(("Particles per second", "how many are made each second")),
        "m_spawnRateOverDistKFP" => Some(("Particles per metre", "how many are made while it moves")),
        "m_particleLifeKFP" => Some(("Life", "seconds a particle lives (min, max)")),
        "m_speedScalarKFP" => Some(("Speed", "how fast particles leave")),
        "m_sizeScalarKFP" => Some(("Size scale", "how big the emission area is")),
        _ => None,
    };
    if let Some((t, h)) = known {
        return (t.to_owned(), h.to_owned(), colour);
    }
    let class = class.trim_start_matches("ptxu_").trim_start_matches("ptx");
    (format!("{} — {}", class, words(prop)), name.to_owned(), colour)
}

fn edit_cell(st: &mut State, row: usize, col: usize, text: &str) -> Result<(), String> {
    let Some(Some((li, ki))) = st.rows.get(row).copied() else { return Ok(()) };
    let value: f32 = text.trim().replace(',', ".").parse().map_err(|_| format!("'{}' is not a number", text.trim()))?;
    if !value.is_finite() {
        return Err("the value must be a finite number".into());
    }
    let (rule, _) = current_rule(st).ok_or("nothing is selected")?;
    let shown = st.shown.get_mut(li).ok_or("the list changed")?;
    let key = shown.keys.get_mut(ki).ok_or("the list changed")?;
    match col {
        0 => key.time = value.clamp(0.0, 1.0),
        1..=4 => key.value[col - 1] = value,
        _ => return Ok(()),
    }
    st.edits.insert((st.emitter, rule, shown.prop.clone(), shown.index), shown.keys.clone());
    Ok(())
}

/// Writes the changed lists into the file and reads the model again.
fn flush(st: &mut State) -> Result<(), String> {
    for ((emitter, rule, prop, idx), keys) in std::mem::take(&mut st.edits) {
        let curve: Vec<String> = keys
            .iter()
            .map(|k| format!("{}:{}", k.time, k.value.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(",")))
            .collect();
        let line =
            format!("set {} {rule} {prop}#{idx}={}", if emitter { "emitter" } else { "particle" }, curve.join(";"));
        run_line(&mut st.ypt, &line).map_err(|e| format!("{line}: {e}"))?;
    }
    st.model = ypt_model::parse(&st.ypt.to_resource()).map_err(|e| e.to_string())?;
    Ok(())
}

/// A copy of the effect (and of its parts) under a new name.
fn duplicate(st: &mut State, new: &str) -> Result<String, String> {
    if new.is_empty() || new.contains(char::is_whitespace) {
        return Err("give a name without spaces".into());
    }
    flush(st)?;
    let effect = st.model.effects.get(st.effect).ok_or("no effect selected")?.clone();
    let mut repoint = Vec::new();
    let many = effect.events.len() > 1;
    for (i, ev) in effect.events.iter().enumerate() {
        let name = if many { format!("{new}_{}", i + 1) } else { new.to_owned() };
        let mut pick = |index: Option<usize>, emitter: bool| -> Result<Option<String>, String> {
            let Some(index) = index else { return Ok(None) };
            let src = if emitter { &st.model.emitters[index].name } else { &st.model.particles[index].name };
            let kind =
                if emitter { rage_formats::ypt_edit::Kind::Emitters } else { rage_formats::ypt_edit::Kind::Particles };
            st.ypt.clone_rule(kind, src, &name).map_err(|e| format!("{src}: {e}"))?;
            Ok(Some(name.clone()))
        };
        let em = pick(ev.emitter, true)?;
        let pa = pick(ev.particle, false)?;
        repoint.push((i, em, pa));
    }
    st.ypt.clone_effect(&effect.name, new, &repoint).map_err(|e| e.to_string())?;
    st.model = ypt_model::parse(&st.ypt.to_resource()).map_err(|e| e.to_string())?;
    if let Some(i) = st.model.effects.iter().position(|e| e.name == new) {
        st.effect = i;
        st.part = 0;
    }
    Ok(format!("Made the copy '{new}' of '{}'; edit its parts, then save. Start it in game by that name.", effect.name))
}

fn save_bytes(st: &mut State) -> Result<Vec<u8>, String> {
    flush(st)?;
    let raw =
        rage_rpf::rpf8::resource_file_with_pages(&st.original, &st.ypt.to_resource()).ok_or("cannot write the file")?;
    rage_rpf::rpf8::oodle_stored_resource_file(&raw).ok_or_else(|| "cannot pack the file".to_owned())
}
