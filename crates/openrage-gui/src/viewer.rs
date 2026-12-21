//! Separate viewer windows for models and images (opened by double-click).
//!
//! Each window keeps its own copy of what was selected and its own camera, so
//! several models can be compared side by side while browsing on.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use openrage_app::render::{self, Camera, View};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::fly::Fly;
use crate::preview::image::TextureFile;
use crate::{AppWindow, ClipRow, MaterialRow, ModelPreview, PaintChoice, PartRow, ViewerWindow};
use openrage_app::anim::Binding;
use rage_formats::clip::ClipDictionary;
use rage_formats::math::Mat4;

/// An animation playing in a viewer.
pub struct AnimState {
    dict: Arc<ClipDictionary>,
    clip: Option<usize>,
    /// Bone binding per part of the clip (one for most clips; one per section
    /// of a joined cutscene).
    bindings: Vec<Option<Binding>>,
    /// Seconds into the clip.
    time: f32,
    playing: bool,
    speed: f32,
    last: Instant,
    /// Where the game's data links the dictionary from (`From peds.ymt · …`; empty: a search result).
    source: String,
}

impl AnimState {
    fn clip_duration(&self) -> f32 {
        self.clip.and_then(|c| self.dict.clips.get(c)).map_or(0.0, |c| c.duration())
    }

    /// Skinning matrices for the current time.
    pub fn skin(&self, m: &ModelPreview) -> Option<Vec<Mat4>> {
        let clip = self.dict.clips.get(self.clip?)?;
        let (index, part, at) = clip.part_at(self.time)?;
        let anim = self.dict.animations.get(part.animation)?;
        let skeleton = m.loaded.skeleton.as_ref()?;
        Some(self.bindings.get(index)?.as_ref()?.skin(skeleton, anim, anim.frame_at(at)))
    }
}

pub enum Content {
    Model(Arc<ModelPreview>),
    /// A picture, and the texture it shows if it is one (that can be saved as DDS too).
    Image(slint::Image, Option<TextureFile>),
}

/// What a row of the parts list stands for.
#[derive(Clone)]
enum PartEntry {
    Part(usize),
    Group(Vec<usize>),
}

struct State {
    content: Content,
    anim: Option<AnimState>,
    /// What the animation list's rows open: virtual paths of clip
    /// dictionaries (a bare name: a linked one not in the game's files).
    results: Vec<String>,
    /// Where each row of the list comes from, while it lists the linked
    /// dictionaries (empty for search results).
    sources: Vec<String>,
    /// The animations the game's data links to the model, once looked up.
    links: Option<openrage_app::model_anims::Linked>,
    /// Waits for that lookup.
    links_timer: slint::Timer,
    anim_timer: slint::Timer,
    /// Rows of the parts list.
    entries: Vec<(String, i32, PartEntry)>,
    view: View,
    fly: Option<Fly>,
    timer: slint::Timer,
    /// Waits for an outfit loading in the background.
    outfit_timer: slint::Timer,
    /// Keys held while orbiting (the flying camera has its own).
    orbit: options::OrbitKeys,
    /// Ctrl is held: slower movement.
    ctrl: bool,
    /// The detail level of the model (0 the most detailed).
    lod: u64,
    /// Smoothed pictures per second the renderer manages (1 / time of one picture).
    fps: std::cell::Cell<f32>,
    /// The collision model, once looked for (`Some(None)`: there is none).
    collision: Option<Option<Arc<ModelPreview>>>,
    /// The pose without an animation (weapons: their parts sit at their bones).
    rest: Option<Vec<Mat4>>,
}

impl State {
    /// The pose of `m`: the animation's, else the rest pose, else none.
    fn skin(&self, m: &ModelPreview) -> Option<Vec<Mat4>> {
        self.anim.as_ref().and_then(|a| a.skin(m)).or_else(|| self.rest.clone())
    }

    fn model(&self) -> Option<&Arc<ModelPreview>> {
        match &self.content {
            Content::Model(m) => Some(m),
            Content::Image(..) => None,
        }
    }

    /// Size of the shown parts (for camera speed and clipping).
    fn bounds(&self) -> Option<([f32; 3], [f32; 3])> {
        let m = self.model()?;
        let look = m.look.read().ok()?;
        crate::model_ui::standing_bounds(&m.loaded, &look.parts)
    }

    fn camera(&self, lo: [f32; 3], hi: [f32; 3]) -> Camera {
        match &self.fly {
            Some(f) => {
                let radius = (0..3).map(|i| (hi[i] - lo[i]).powi(2)).sum::<f32>().sqrt() / 2.0;
                f.camera(radius)
            }
            None => render::orbit_camera(lo, hi, self.view),
        }
    }
}

thread_local! {
    static OPEN: RefCell<Vec<(u64, ViewerWindow)>> = const { RefCell::new(Vec::new()) };
    static NEXT_ID: Cell<u64> = const { Cell::new(0) };
}

/// Opens a viewer window for `content`, labelled with the main window's
/// current selection (title, path, details).
pub fn open(ui: &AppWindow, content: Content) {
    let labels = Labels {
        heading: ui.get_info_title().into(),
        path: ui.get_info_path().into(),
        icon: ui.get_info_icon().into(),
        tint: ui.get_info_tint(),
        rows: ui.get_info_rows(),
    };
    open_with(ui, content, labels, None);
}

/// What a viewer window shows about its model.
pub struct Labels {
    pub heading: String,
    pub path: String,
    pub icon: String,
    pub tint: slint::Color,
    pub rows: ModelRc<crate::InfoRow>,
}

type SharedState = Rc<RefCell<State>>;

/// Radians of rotation per pixel of dragging.
const ORBIT_RADIANS_PER_PIXEL: f32 = 0.01;
/// The camera never looks further up or down than this (radians).
const MAX_PITCH: f32 = 1.5;
/// Zoom factor per wheel notch.
const ZOOM_PER_NOTCH: f32 = 1.1;
/// Wheel delta of one notch.
const WHEEL_NOTCH: f32 = 120.0;
/// How often the free-fly camera moves while a key is held.
const FLY_FRAME: Duration = Duration::from_millis(16);
/// The playback speeds of the speed menu.
const ANIM_SPEEDS: [f32; 4] = [0.25, 0.5, 1.0, 2.0];
/// Appended to the status line of RDR2 clips.
const RDR2_MOTION_NOTE: &str = " · RDR2: some motion is approximated";
/// The side panel's Animation tab (after Details, Parts, Materials and Textures).
const ANIMATION_TAB: i32 = 4;

/// A clip dictionary to play, read before the window opens (a cutscene's takes a while).
pub struct Animation {
    pub vpath: String,
    pub dict: anyhow::Result<ClipDictionary>,
}

/// Opens a viewer; with `animation` its best fitting clip plays.
pub fn open_with(ui: &AppWindow, content: Content, labels: Labels, animation: Option<Animation>) {
    open_posed(ui, content, labels, animation, None);
}

/// Like [`open_with`], with the model shown in `rest` when no animation plays.
pub fn open_posed(
    ui: &AppWindow,
    content: Content,
    labels: Labels,
    animation: Option<Animation>,
    rest: Option<Vec<Mat4>>,
) {
    let Ok(win) = ViewerWindow::new() else { return };
    fill_window(ui, &win, labels, &content);
    let id = NEXT_ID.with(|n| {
        n.set(n.get() + 1);
        n.get()
    });
    let entries = match &content {
        Content::Model(m) => part_entries(&m.loaded),
        Content::Image(..) => Vec::new(),
    };
    if let Content::Model(m) = &content {
        win.set_software_rendering(crate::gpu::software());
        refresh_lists(&win, m, &entries);
        show_paints(&win, &m.loaded);
        show_liveries(&win, &m.loaded);
        if let Some(p) = &m.loaded.ped {
            let names: Vec<slint::SharedString> = (0..p.outfits).map(|k| slint::format!("Outfit {k}")).collect();
            win.set_outfits(ModelRc::new(VecModel::from(names)));
            win.set_outfit_index(p.outfit as i32);
        }
    }
    win.set_show_grid(crate::with_app(|a| a.cfg.viewer_grid.unwrap_or(true)));
    win.set_show_info(crate::with_app(|a| a.cfg.viewer_details.unwrap_or(false)));
    win.on_info_toggled(remember_details);
    let (shading, background) = crate::with_app(|a| (a.cfg.viewer_shading, a.cfg.viewer_background));
    win.set_shading(shading.and_then(|v| i32::try_from(v).ok()).unwrap_or(0));
    win.set_background_index(background.and_then(|v| i32::try_from(v).ok()).unwrap_or(0));
    let has_skeleton = matches!(&content, Content::Model(m) if m.loaded.skeleton.is_some());
    win.set_has_skeleton(has_skeleton);
    let state = Rc::new(RefCell::new(State {
        content,
        anim: None,
        results: Vec::new(),
        sources: Vec::new(),
        links: None,
        links_timer: slint::Timer::default(),
        anim_timer: slint::Timer::default(),
        entries,
        view: View::default(),
        fly: None,
        timer: slint::Timer::default(),
        outfit_timer: slint::Timer::default(),
        orbit: options::OrbitKeys::default(),
        ctrl: false,
        lod: 0,
        fps: std::cell::Cell::new(0.0),
        collision: None,
        rest,
    }));

    wire_orbit(&win, &state);
    wire_zoom(&win, &state);
    wire_fly(&win, &state);
    wire_parts(ui, &win, &state);
    wire_materials(ui, &win, &state);
    texture_list::wire(ui, &win, &state);
    if let Content::Model(m) = &state.borrow().content {
        texture_list::show(&win, m);
    }
    let (w, s) = (win.as_weak(), Rc::clone(&state));
    win.on_resized(move || render(&w, &s));
    wire_reset_view(&win, &state);
    wire_exports(ui, &win, &state);
    wire_export_dds(ui, &win, &state);
    wire_animation(&win, &state);
    wire_options(&win, &state);
    wire_window_close(&win, id);
    crate::tour::wire_viewer(ui, &win);

    start_initial_animation(&win, &state, animation, has_skeleton);
    if win.show().is_ok() {
        render(&win.as_weak(), &state);
        OPEN.with(|o| o.borrow_mut().push((id, win)));
    }
}

/// The window's texts and, for an image, the image: what it shows before the model's lists.
fn fill_window(ui: &AppWindow, win: &ViewerWindow, labels: Labels, content: &Content) {
    win.set_theme_mode(ui.get_theme_mode());
    crate::accent::apply(win);
    win.set_mono_font(ui.get_mono_font());
    win.set_heading(labels.heading.into());
    win.set_path(labels.path.into());
    win.set_icon_name(labels.icon.into());
    win.set_tint(labels.tint);
    win.set_rows(labels.rows);
    win.set_model_mode(matches!(content, Content::Model(_)));
    if let Content::Image(img, texture) = content {
        win.set_image(img.clone());
        win.set_can_export_dds(texture.is_some());
    }
}

fn wire_orbit(win: &ViewerWindow, state: &SharedState) {
    let (w, s) = (win.as_weak(), Rc::clone(state));
    win.on_orbit(move |dx, dy| {
        let mut st = s.borrow_mut();
        match &mut st.fly {
            // Dragging looks around.
            Some(f) => f.look(dx, dy),
            None => {
                st.view.yaw -= dx * ORBIT_RADIANS_PER_PIXEL;
                st.view.pitch = (st.view.pitch + dy * ORBIT_RADIANS_PER_PIXEL).clamp(-MAX_PITCH, MAX_PITCH);
            }
        }
        drop(st);
        render(&w, &s);
    });
}

fn wire_zoom(win: &ViewerWindow, state: &SharedState) {
    let (w, s) = (win.as_weak(), Rc::clone(state));
    win.on_zoom(move |delta| {
        let mut st = s.borrow_mut();
        if let Some(f) = &mut st.fly {
            f.wheel(delta);
            if let Some(win) = w.upgrade() {
                win.set_fly_speed(f.speed_text().into());
            }
        } else {
            st.view.zoom = (st.view.zoom * ZOOM_PER_NOTCH.powf(delta / WHEEL_NOTCH)).clamp(0.2, 20.0);
        }
        drop(st);
        render(&w, &s);
    });
}

/// The free-fly camera: its switch, the view along an axis, keys and focus.
fn wire_fly(win: &ViewerWindow, state: &SharedState) {
    let (w, s) = (win.as_weak(), Rc::clone(state));
    win.on_toggle_fly(move || toggle_fly(&w, &s));
    let (w, s) = (win.as_weak(), Rc::clone(state));
    win.on_grid_toggled(move |on| {
        remember_grid(on);
        render(&w, &s);
    });
    let (w, s) = (win.as_weak(), Rc::clone(state));
    win.on_look_along(move |axis| {
        {
            let mut st = s.borrow_mut();
            st.fly = None;
            st.view = crate::axis_view(axis, st.view);
        }
        if let Some(win) = w.upgrade() {
            win.set_fly_mode(false);
        }
        render(&w, &s);
    });
    let (w, s) = (win.as_weak(), Rc::clone(state));
    win.on_key_down(move |text, shift| key_down(&w, &s, &options::normalize(&text), shift));
    let s = Rc::clone(state);
    win.on_key_up(move |text, shift| {
        let key = options::normalize(&text);
        let mut st = s.borrow_mut();
        let st = &mut *st;
        let moving = match st.fly.as_mut() {
            Some(f) => f.key_up(&key, shift),
            None => st.orbit.release(&key, shift),
        };
        if !moving {
            st.timer.stop();
        }
    });
    let s = Rc::clone(state);
    win.on_ctrl_changed(move |ctrl| {
        let mut st = s.borrow_mut();
        st.ctrl = ctrl;
        st.orbit.set_ctrl(ctrl);
        if let Some(f) = &mut st.fly {
            f.set_slow(ctrl);
        }
    });
    let s = Rc::clone(state);
    win.on_focus_lost(move || {
        let mut st = s.borrow_mut();
        if let Some(f) = &mut st.fly {
            f.release();
        }
        st.orbit.clear();
        st.timer.stop();
    });
}

/// A key pressed in the viewer: a command, or a key that moves the camera while it is held.
fn key_down(w: &slint::Weak<ViewerWindow>, s: &SharedState, key: &str, shift: bool) {
    if let Some(command) = options::command(key) {
        run_command(w, s, command);
        return;
    }
    let mut st = s.borrow_mut();
    if st.model().is_none() {
        return;
    }
    let st = &mut *st;
    let ctrl = st.ctrl;
    let moves = match st.fly.as_mut() {
        Some(f) => {
            f.set_slow(ctrl);
            f.key_down(key, shift)
        }
        None => st.orbit.press(key, shift),
    };
    if moves && !st.timer.running() {
        let (w2, s2) = (w.clone(), Rc::clone(s));
        st.timer.start(slint::TimerMode::Repeated, FLY_FRAME, move || tick(&w2, &s2));
    }
}

fn run_command(w: &slint::Weak<ViewerWindow>, s: &SharedState, command: options::Command) {
    let Some(win) = w.upgrade() else { return };
    match command {
        options::Command::Camera => toggle_fly(w, s),
        options::Command::Reset => win.invoke_reset_view(),
        options::Command::Lod if win.get_model_mode() => lod::next(w, s),
        options::Command::Lod => {}
        _ if win.get_model_mode() => run_option(&win, w, s, command),
        _ => {}
    }
}

/// A render option of the window: how to read and how to set it.
type OptionAccess = (fn(&ViewerWindow) -> bool, fn(&ViewerWindow, bool));

/// The render option switches: they only make sense for a model.
fn run_option(win: &ViewerWindow, w: &slint::Weak<ViewerWindow>, s: &SharedState, command: options::Command) {
    let (get, set): OptionAccess = match command {
        options::Command::Edges => (ViewerWindow::get_edges, ViewerWindow::set_edges),
        options::Command::Points => (ViewerWindow::get_points, ViewerWindow::set_points),
        options::Command::Geometry => (ViewerWindow::get_geometry, ViewerWindow::set_geometry),
        options::Command::Bounds => (ViewerWindow::get_bounds, ViewerWindow::set_bounds),
        options::Command::Skeleton if win.get_has_skeleton() => {
            (ViewerWindow::get_skeleton, ViewerWindow::set_skeleton)
        }
        _ => return,
    };
    flip(win, w, s, get, set);
}

/// Flips a render option of the window and shows the model again.
fn flip(
    win: &ViewerWindow,
    w: &slint::Weak<ViewerWindow>,
    s: &SharedState,
    get: fn(&ViewerWindow) -> bool,
    set: fn(&ViewerWindow, bool),
) {
    set(win, !get(win));
    render(w, s);
}

/// The render option switches, the help page and the extra textures.
fn wire_options(win: &ViewerWindow, state: &SharedState) {
    win.set_help_rows(ModelRc::new(VecModel::from(options::help_rows())));
    if let Content::Model(m) = &state.borrow().content {
        win.set_added_textures(ModelRc::new(VecModel::from(textures::names(m))));
        win.set_texture_variants(ModelRc::new(VecModel::from(textures::variants(m))));
        win.set_texture_variant_index(m.loaded.variant as i32);
    }
    let (w, s) = (win.as_weak(), Rc::clone(state));
    win.on_options_changed(move || render(&w, &s));
    let (w, s) = (win.as_weak(), Rc::clone(state));
    win.on_look_changed(move |shading, background| {
        remember_look(shading, background);
        render(&w, &s);
    });
    let (w, s) = (win.as_weak(), Rc::clone(state));
    win.on_lod_next(move || lod::next(&w, &s));
    let (w, s) = (win.as_weak(), Rc::clone(state));
    win.on_add_texture(move || textures::pick_and_add(&w, &s));
    let (w, s) = (win.as_weak(), Rc::clone(state));
    win.on_remove_texture(move |name| textures::remove(&w, &s, &name));
    let (w, s) = (win.as_weak(), Rc::clone(state));
    win.on_texture_variant_selected(move |n| textures::choose_variant(&w, &s, n.max(0) as usize));
}

/// Showing and hiding parts, and the outfit of a ped.
fn wire_parts(ui: &AppWindow, win: &ViewerWindow, state: &SharedState) {
    let (w, s) = (win.as_weak(), Rc::clone(state));
    let main = ui.as_weak();
    win.on_part_toggled(move |row, on| {
        let st = s.borrow();
        let parts = match st.entries.get(row as usize) {
            Some((_, _, PartEntry::Part(p))) => vec![*p],
            Some((_, _, PartEntry::Group(ps))) => ps.clone(),
            None => return,
        };
        change_look(&st, |look| parts.iter().for_each(|&p| look.parts[p] = on));
        drop(st);
        look_changed(&w, &s, &main);
    });
    let (w, s) = (win.as_weak(), Rc::clone(state));
    let main = ui.as_weak();
    win.on_all_parts(move |on| {
        change_look(&s.borrow(), |look| look.parts.iter_mut().for_each(|v| *v = on));
        look_changed(&w, &s, &main);
    });
    let (w, s) = (win.as_weak(), Rc::clone(state));
    win.on_outfit_selected(move |n| change_outfit(&w, &s, n));
}

/// A GTA V vehicle's colour combinations for the colours list.
fn show_paints(win: &ViewerWindow, model: &openrage_app::models::LoadedModel) {
    let colour = |c: [u8; 3]| slint::Color::from_rgb_u8(c[0], c[1], c[2]);
    let choices: Vec<PaintChoice> = model
        .paints
        .iter()
        .enumerate()
        .map(|(i, p)| PaintChoice {
            primary: colour(p.primary),
            secondary: colour(p.secondary),
            wheels: colour(p.wheels.unwrap_or(p.primary)),
            standard: model.paint == Some(i),
        })
        .collect();
    win.set_paints(ModelRc::new(VecModel::from(choices)));
    win.set_paint_index(model.paint.map_or(-1, |i| i as i32));
}

/// Paints the model in combination `index` of its colour combinations.
fn set_paint(state: &State, index: i32) {
    let Some(m) = state.model() else { return };
    let Some(paint) = usize::try_from(index).ok().and_then(|i| m.loaded.paints.get(i)).copied() else { return };
    if let Ok(mut look) = m.look.write() {
        openrage_app::assets::paint::apply(&m.loaded, &mut look, Some(paint), None);
    }
}

/// A GTA V vehicle's liveries for the livery list (empty with one or none).
fn show_liveries(win: &ViewerWindow, model: &openrage_app::models::LoadedModel) {
    let liveries = &model.liveries;
    let names: Vec<slint::SharedString> =
        if liveries.has_choice() { liveries.names.iter().map(|n| n.as_str().into()).collect() } else { Vec::new() };
    win.set_liveries(ModelRc::new(VecModel::from(names)));
    win.set_livery_index(liveries.current as i32);
}

/// The model showing livery `index`: the same model with only the livery
/// layers' textures swapped (only pictures not decoded yet are decoded);
/// `None` when that livery is shown already or there is none.
fn with_livery(m: &ModelPreview, index: i32) -> Option<ModelPreview> {
    let mut loaded = m.loaded.clone();
    if !loaded.choose_livery(usize::try_from(index).ok()?) {
        return None;
    }
    let materials = m.materials.retextured(&loaded);
    let look = m.look.read().ok()?.clone();
    Some(ModelPreview { loaded, look: std::sync::RwLock::new(look), materials, name: m.name.clone() })
}

/// Shows livery `index` in the viewer.
fn set_livery(w: &slint::Weak<ViewerWindow>, state: &SharedState, index: i32) {
    let Some(win) = w.upgrade() else { return };
    let preview = match state.borrow().model() {
        Some(m) => with_livery(m, index),
        None => return,
    };
    let Some(preview) = preview.map(Arc::new) else { return };
    texture_list::show(&win, &preview);
    let clip = {
        let mut st = state.borrow_mut();
        st.content = Content::Model(preview);
        st.anim.as_ref().and_then(|a| a.clip)
    };
    // The clip is bound to the model it plays on.
    if let Some(c) = clip {
        win.invoke_anim_select(c as i32);
    }
    render(w, state);
}

fn wire_materials(ui: &AppWindow, win: &ViewerWindow, state: &SharedState) {
    let (w, s) = (win.as_weak(), Rc::clone(state));
    win.on_livery_selected(move |i| set_livery(&w, &s, i));
    let (w, s) = (win.as_weak(), Rc::clone(state));
    let main = ui.as_weak();
    win.on_paint_selected(move |i| {
        set_paint(&s.borrow(), i);
        look_changed(&w, &s, &main);
    });
    let (w, s) = (win.as_weak(), Rc::clone(state));
    let main = ui.as_weak();
    win.on_material_visible(move |i, on| {
        change_look(&s.borrow(), |look| {
            if let Some(m) = look.materials.get_mut(i as usize) {
                m.visible = on;
            }
        });
        look_changed(&w, &s, &main);
    });
    let (w, s) = (win.as_weak(), Rc::clone(state));
    let main = ui.as_weak();
    win.on_material_color(move |i, c| {
        set_tint(&s.borrow(), i, Some([c.red(), c.green(), c.blue()].map(|v| v as f32 / 255.0)));
        look_changed(&w, &s, &main);
    });
    let (w, s) = (win.as_weak(), Rc::clone(state));
    let main = ui.as_weak();
    win.on_material_hex(move |i, text| {
        let Some(rgb) = parse_hex(&text) else { return };
        set_tint(&s.borrow(), i, Some(rgb));
        look_changed(&w, &s, &main);
    });
    let (w, s) = (win.as_weak(), Rc::clone(state));
    let main = ui.as_weak();
    win.on_material_reset(move |i| {
        set_tint(&s.borrow(), i, None);
        look_changed(&w, &s, &main);
    });
}

fn wire_reset_view(win: &ViewerWindow, state: &SharedState) {
    let (w, s) = (win.as_weak(), Rc::clone(state));
    win.on_reset_view(move || {
        let mut st = s.borrow_mut();
        st.view = View::default();
        st.fly = None;
        st.timer.stop();
        drop(st);
        if let Some(win) = w.upgrade() {
            win.set_fly_mode(false);
        }
        render(&w, &s);
    });
}

fn wire_exports(ui: &AppWindow, win: &ViewerWindow, state: &SharedState) {
    let s = Rc::clone(state);
    let main = ui.as_weak();
    win.on_export_gltf(move || {
        if let Content::Model(m) = &s.borrow().content {
            crate::save_glb(Arc::clone(m), main.clone());
        }
    });
    let (s, w) = (Rc::clone(state), win.as_weak());
    let main = ui.as_weak();
    win.on_export_run(move || {
        let Some(win) = w.upgrade() else { return };
        win.set_export_open(false);
        if win.get_export_kind() == 0 {
            export_model(&win, &mut s.borrow_mut(), main.clone());
        } else {
            export_picture(&win, &s.borrow(), main.clone());
        }
    });
    let s = Rc::clone(state);
    let (main, w) = (ui.as_weak(), win.as_weak());
    win.on_save_png(move || {
        if let (Content::Image(img, _), Some(win)) = (&s.borrow().content, w.upgrade()) {
            crate::save_png_image(img, win.get_heading().to_string(), main.clone());
        }
    });
}

/// "Export to DDS…" of a window that shows a texture.
fn wire_export_dds(ui: &AppWindow, win: &ViewerWindow, state: &SharedState) {
    let s = Rc::clone(state);
    let (main, w) = (ui.as_weak(), win.as_weak());
    win.on_save_dds(move || {
        if let (Content::Image(_, Some(texture)), Some(win)) = (&s.borrow().content, w.upgrade()) {
            crate::save_dds_texture(texture.clone(), win.get_heading().to_string(), main.clone());
        }
    });
}

/// Exports the model as `.glb` with the export dialog's choices.
fn export_model(win: &ViewerWindow, st: &mut State, main: slint::Weak<AppWindow>) {
    let Content::Model(m) = &st.content else { return };
    let m = Arc::clone(m);
    let options = openrage_app::models::GlbOptions {
        all_parts: win.get_export_all_parts(),
        skeleton: win.get_export_skeleton(),
        textures: win.get_export_textures(),
        colours: win.get_export_colours(),
    };
    let collision = if win.get_export_collision() {
        if st.collision.is_none() {
            load_collision(win, st);
        }
        st.collision.clone().flatten()
    } else {
        None
    };
    crate::save_glb_with(m, options, collision, main);
}

/// The picture sizes the export dialog offers after the view's own (index 0).
const PICTURE_SIZES: [(usize, usize); 3] = [(1920, 1080), (2560, 1440), (3840, 2160)];

/// Renders the view again at the export dialog's size (transparent around the
/// model, with its shading) and saves it as PNG.
fn export_picture(win: &ViewerWindow, st: &State, main: slint::Weak<AppWindow>) {
    let Content::Model(m) = &st.content else { return };
    let index = usize::try_from(win.get_export_size()).unwrap_or(0);
    let view = ((win.get_area_width() - 32.0).max(64.0) as usize, (win.get_area_height() - 32.0).max(64.0) as usize);
    let size = index.checked_sub(1).and_then(|k| PICTURE_SIZES.get(k).copied()).unwrap_or(view);
    let (studio, shading) = options::shading(win.get_shading());
    let flags = options::Flags {
        edges: win.get_edges(),
        points: win.get_points(),
        geometry: win.get_geometry(),
        bounds: false,
        skeleton: win.get_skeleton(),
        studio,
        shading,
    };
    let skin = st.skin(m);
    let shot = options::Shot { skin: skin.as_deref(), grid: win.get_export_grid(), size };
    match options::render_image(m, flags, None, |lo, hi| st.camera(lo, hi), shot) {
        Some((img, _)) => crate::save_png_image(&straight(&img), win.get_heading().to_string(), main),
        None => win.set_texture_status("No graphics card to render the picture.".into()),
    }
}

/// `img` with straight alpha (the renderer's pictures are premultiplied, PNG is not).
fn straight(img: &slint::Image) -> slint::Image {
    let Some(buffer) = img.to_rgba8_premultiplied() else { return img.clone() };
    let mut rgba = buffer.as_bytes().to_vec();
    openrage_app::assets::thumbs::from_premultiplied(&mut rgba);
    let pixels =
        slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&rgba, buffer.width(), buffer.height());
    slint::Image::from_rgba8(pixels)
}

/// The clip dictionary search, opening one, choosing a clip and playback.
fn wire_animation(win: &ViewerWindow, state: &SharedState) {
    let (w, s) = (win.as_weak(), Rc::clone(state));
    win.on_anim_search(move |text| linked::search(&w, &s, &text));
    let (w, s) = (win.as_weak(), Rc::clone(state));
    win.on_anim_open(move |i| anim_open(&w, &s, i));
    let (w, s) = (win.as_weak(), Rc::clone(state));
    win.on_anim_select(move |i| anim_select(&w, &s, i));
    let (w, s) = (win.as_weak(), Rc::clone(state));
    win.on_anim_toggle(move || anim_toggle(&w, &s));
    let (w, s) = (win.as_weak(), Rc::clone(state));
    win.on_anim_seek(move |v| {
        if let Some(a) = s.borrow_mut().anim.as_mut() {
            a.time = v.clamp(0.0, 1.0) * a.clip_duration();
        }
        update_anim_ui(&w, &s);
        render(&w, &s);
    });
    let s = Rc::clone(state);
    win.on_anim_speed(move |i| {
        if let Some(a) = s.borrow_mut().anim.as_mut() {
            a.speed = ANIM_SPEEDS.get(i as usize).copied().unwrap_or(1.0);
        }
    });
}

/// Opens the clip dictionary of search result `i` (`-1`: closes the open one).
fn anim_open(w: &slint::Weak<ViewerWindow>, s: &SharedState, i: i32) {
    let Some(win) = w.upgrade() else { return };
    if i < 0 {
        s.borrow_mut().anim = None;
        win.set_anim_dictionary("".into());
        win.set_anim_clip(-1);
        render(w, s);
        return;
    }
    let Some(vpath) = s.borrow().results.get(i as usize).cloned() else { return };
    if !vpath.contains('/') {
        win.set_anim_status(format!("{vpath} is linked to this model, but it is not in the game's files.").into());
        return;
    }
    win.set_anim_status(format!("Loading {vpath} …").into());
    let source = s.borrow().sources.get(i as usize).map(|f| format!("From {f} · ")).unwrap_or_default();
    match crate::load_clip_dictionary(&vpath) {
        Ok(dict) => show_clip_dictionary(&win, s, &vpath, dict, &source),
        Err(e) => win.set_anim_status(format!("Cannot read {vpath}: {e:#}").into()),
    }
}

/// Lists the clips of `dict`; `source` (may be empty) starts the status line.
fn show_clip_dictionary(win: &ViewerWindow, s: &SharedState, vpath: &str, dict: ClipDictionary, source: &str) {
    let rows: Vec<ClipRow> = dict
        .clips
        .iter()
        .map(|c| ClipRow { name: c.name.clone().into(), info: format!("{:.1} s", c.duration()).into() })
        .collect();
    let name = vpath.rsplit('/').next().unwrap_or(vpath).to_owned();
    win.set_anim_clips(ModelRc::new(VecModel::from(rows)));
    win.set_anim_dictionary(name.into());
    win.set_anim_clip(-1);
    // RDR2 dictionaries: one channel kind is not decoded yet and
    // is interpolated between values every 64 frames.
    let rdr2 = dict.animations.iter().any(|a| a.flags != 0);
    let note = if rdr2 { RDR2_MOTION_NOTE } else { "" };
    win.set_anim_status(format!("{source}{} clips · {vpath}{note}", dict.clips.len()).into());
    s.borrow_mut().anim = Some(AnimState {
        dict: Arc::new(dict),
        clip: None,
        bindings: Vec::new(),
        time: 0.0,
        playing: false,
        speed: 1.0,
        last: Instant::now(),
        source: source.to_owned(),
    });
}

/// Binds clip `i` of the open dictionary to the model and starts playing it.
fn anim_select(w: &slint::Weak<ViewerWindow>, s: &SharedState, i: i32) {
    if !bind_clip(w, s, i) {
        return;
    }
    start_anim_timer(w, s);
}

/// Whether there is a clip `i` to play (then it is bound and the status shown).
fn bind_clip(w: &slint::Weak<ViewerWindow>, s: &SharedState, i: i32) -> bool {
    let mut st = s.borrow_mut();
    let skeleton = st.model().and_then(|m| m.loaded.skeleton.clone());
    let expressions = st.model().map(|m| m.loaded.expressions.clone()).unwrap_or_default();
    let Some(a) = st.anim.as_mut() else { return false };
    let Some(clip) = a.dict.clips.get(i as usize) else { return false };
    let bindings: Vec<Option<Binding>> = clip
        .parts
        .iter()
        .map(|p| {
            let anim = &a.dict.animations[p.animation];
            skeleton.as_ref().map(|sk| Binding::new(sk, anim).with_expressions(sk, anim, &expressions))
        })
        .collect();
    let moved = bindings.first().and_then(Option::as_ref).map_or(0, Binding::animated_bones);
    a.bindings = bindings;
    a.clip = Some(i as usize);
    a.time = 0.0;
    a.playing = true;
    a.last = Instant::now();
    let rdr2 = a.dict.animations.iter().any(|x| x.flags != 0);
    if let Some(win) = w.upgrade() {
        win.set_anim_clip(i);
        if moved == 0 {
            win.set_anim_status("This clip animates none of the model's bones (different skeleton).".into());
        } else {
            let note = if rdr2 { RDR2_MOTION_NOTE } else { "" };
            win.set_anim_status(format!("{}{moved} bones animated{note}", a.source).into());
        }
    }
    true
}

fn anim_toggle(w: &slint::Weak<ViewerWindow>, s: &SharedState) {
    let playing = {
        let mut st = s.borrow_mut();
        let Some(a) = st.anim.as_mut() else { return };
        if a.clip.is_none() {
            return;
        }
        if !a.playing && a.time >= a.clip_duration() {
            a.time = 0.0;
        }
        a.playing = !a.playing;
        a.last = Instant::now();
        a.playing
    };
    if playing {
        start_anim_timer(w, s);
    } else {
        s.borrow().anim_timer.stop();
        update_anim_ui(w, s);
    }
}

fn wire_window_close(win: &ViewerWindow, id: u64) {
    let w = win.as_weak();
    let wp = win.as_weak();
    win.on_copy_path(move || {
        if let Some(win) = wp.upgrade() {
            let path = win.get_path();
            if let Err(e) = crate::copy_to_clipboard(&path) {
                log::warn!("Cannot copy to the clipboard: {e}");
            }
        }
    });
    win.on_close_viewer(move || {
        if let Some(win) = w.upgrade() {
            let _ = win.hide();
        }
        forget(id);
    });
    win.window().on_close_requested(move || {
        forget(id);
        slint::CloseRequestResponse::HideWindow
    });
}

/// Starts the clip given to [`open_with`], else lists the animations the
/// game's data links to the model.
fn start_initial_animation(win: &ViewerWindow, state: &SharedState, animation: Option<Animation>, has_skeleton: bool) {
    if let Some(Animation { vpath: ycd, dict }) = animation.filter(|_| has_skeleton) {
        let rows = vec![ClipRow { name: ycd.rsplit('/').next().unwrap_or(&ycd).into(), info: ycd.clone().into() }];
        win.set_anim_results(ModelRc::new(VecModel::from(rows)));
        state.borrow_mut().results = vec![ycd.clone()];
        match dict {
            Ok(dict) => show_clip_dictionary(win, state, &ycd, dict, ""),
            Err(e) => win.set_anim_status(format!("Cannot read {ycd}: {e:#}").into()),
        }
        win.invoke_anim_select(best_clip_index(win, state) as i32);
        win.set_panel_tab(ANIMATION_TAB);
    } else if has_skeleton {
        linked::start(win, state);
    }
}

/// The clip that moves most of this model's bones (in a cutscene: its own).
fn best_clip_index(win: &ViewerWindow, state: &SharedState) -> usize {
    let st = state.borrow();
    let skeleton = st.model().and_then(|m| m.loaded.skeleton.as_ref());
    match (st.anim.as_ref(), skeleton) {
        (Some(a), Some(sk)) => {
            let tags: std::collections::HashSet<u16> = sk.bones.iter().map(|b| b.tag).collect();
            openrage_app::suggest::best_clip(&openrage_app::suggest::clip_tags(&a.dict), &tags, &win.get_path())
        }
        _ => 0,
    }
}

/// Loads another outfit of an RDR2 ped in the background and shows it in
/// place of the current one (camera and animation stay).
fn change_outfit(w: &slint::Weak<ViewerWindow>, state: &Rc<RefCell<State>>, outfit: i32) {
    let Some(ped) = state.borrow().model().and_then(|m| m.loaded.ped.clone()) else { return };
    let Some(game) = crate::game_dir() else { return };
    if let Some(win) = w.upgrade() {
        win.set_outfit_status(format!("Loading outfit {outfit} …").into());
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(openrage_app::models::load_rdr2_ped(&game, &ped.name, outfit.max(0) as usize));
    });
    // Poll for the result on the UI thread (the state is not Send).
    let (w, s) = (w.clone(), Rc::clone(state));
    state.borrow().outfit_timer.start(slint::TimerMode::Repeated, Duration::from_millis(50), move || {
        let Ok(result) = rx.try_recv() else { return };
        s.borrow().outfit_timer.stop();
        let Some(win) = w.upgrade() else { return };
        match result {
            Ok(loaded) => {
                let preview = Arc::new(crate::model_preview(loaded));
                let entries = part_entries(&preview.loaded);
                refresh_lists(&win, &preview, &entries);
                texture_list::show(&win, &preview);
                let clip = {
                    let mut st = s.borrow_mut();
                    st.entries = entries;
                    st.content = Content::Model(preview);
                    st.anim.as_ref().and_then(|a| a.clip)
                };
                win.set_outfit_status("".into());
                // The new parts need the clip bound to them again.
                if let Some(c) = clip {
                    win.invoke_anim_select(c as i32);
                }
                render(&w, &s);
            }
            Err(e) => win.set_outfit_status(format!("Cannot load outfit {outfit}: {e:#}").into()),
        }
    });
}

/// Drops a closed window (later, not from inside its own callback).
fn forget(id: u64) {
    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
        OPEN.with(|o| o.borrow_mut().retain(|(i, _)| *i != id));
    });
}

fn render(w: &slint::Weak<ViewerWindow>, state: &Rc<RefCell<State>>) {
    let Some(win) = w.upgrade() else { return };
    let mut st = state.borrow_mut();
    if !matches!(st.content, Content::Model(_)) {
        return;
    }
    let flags = options::Flags {
        edges: win.get_edges(),
        points: win.get_points(),
        geometry: win.get_geometry(),
        bounds: win.get_bounds(),
        skeleton: win.get_skeleton(),
        studio: options::shading(win.get_shading()).0,
        shading: options::shading(win.get_shading()).1,
    };
    if flags.bounds && st.collision.is_none() {
        load_collision(&win, &mut st);
    }
    let started = Instant::now();
    let st = &*st;
    let Content::Model(m) = &st.content else { return };
    let width = (win.get_area_width() - 32.0).max(64.0) as usize;
    let height = (win.get_area_height() - 32.0).max(64.0) as usize;
    let skin = st.skin(m);
    let grid = win.get_show_grid();
    let size = (width, height);
    let drawn = if flags.plain() {
        None
    } else {
        options::render_image(
            m,
            flags,
            st.collision.as_ref().and_then(Option::as_ref),
            |lo, hi| st.camera(lo, hi),
            options::Shot { skin: skin.as_deref(), grid, size },
        )
    };
    let drawn = drawn.or_else(|| crate::render_image(m, |lo, hi| st.camera(lo, hi), skin.as_deref(), grid, size));
    if let Some((img, gizmo)) = drawn {
        if !win.get_hud_hidden()
            && let Some(soft) = backdrop::blurred(&img)
        {
            win.set_backdrop(soft);
        }
        win.set_image(img);
        win.set_gizmo(gizmo);
    }
    let fps = smooth_fps(st.fps.get(), started.elapsed());
    win.set_stats(stats_text(m, st.lod, fps).into());
    st.fps.set(fps);
}

/// Pictures per second from the time one took, smoothed over the last ones.
fn smooth_fps(previous: f32, took: Duration) -> f32 {
    let now = 1.0 / took.as_secs_f32().max(0.001);
    if previous <= 0.0 { now } else { previous * 0.7 + now * 0.3 }
}

/// Looks for the model's collision (beside it or inside it) and keeps it as a model of its own.
fn load_collision(win: &ViewerWindow, st: &mut State) {
    let path = win.get_path().to_string();
    let (game_dir, keys) = crate::with_app(|a| (a.game_dir.clone(), a.keys.clone()));
    let loaded = game_dir.and_then(|g| openrage_app::models::load_collision(&g, keys, &path).ok());
    win.set_texture_status(if loaded.is_some() { "".into() } else { "This model has no collision.".into() });
    st.collision = Some(loaded.map(|model| Arc::new(crate::model_preview(model))));
}

/// The numbers shown at the top left of the picture.
fn stats_text(m: &ModelPreview, lod: u64, fps: f32) -> String {
    let Ok(look) = m.look.read() else { return String::new() };
    let l = &m.loaded;
    let bones = l.skeleton.as_ref().map_or(0, |s| s.bones.len());
    let mut text = format!(
        "FPS: {fps:.0}\nPolygons: {}\nVertices: {}\nParts: {}\nMaterials: {}\nLevel of detail: {}",
        l.triangle_count(&look.parts),
        l.vertex_count(&look.parts),
        look.parts.iter().filter(|v| **v).count(),
        l.materials.len(),
        lod::name(lod)
    );
    if bones > 0 {
        text.push_str(&format!("\nBones: {bones}"));
    }
    text
}

/// Lists the clip dictionaries whose names contain `text` (or the one a full path names).
fn anim_search_rows(win: &ViewerWindow, state: &SharedState, text: &str) {
    // A full path (from "Copy path") opens directly: RDR2 has no search index.
    let text = text.trim();
    let lower = text.to_ascii_lowercase();
    let found = if text.contains('/') && (lower.ends_with(".ycd") || crate::model_ui::is_gta6_clips(&lower)) {
        vec![text.to_owned()]
    } else {
        let gta6 = crate::current_game(&["gta6"]) == Some(openrage_app::batch::Game::Gta6);
        crate::find_files(text, if gta6 { ".#cd" } else { ".ycd" }, 200)
    };
    let rows: Vec<ClipRow> = found
        .iter()
        .map(|v| {
            let (dir, name) = v.rsplit_once('/').unwrap_or(("", v));
            ClipRow { name: name.into(), info: dir.into() }
        })
        .collect();
    win.set_anim_status(if found.is_empty() {
        format!("No clip dictionaries match \"{text}\" (the search index may still be building).").into()
    } else {
        "".into()
    });
    win.set_anim_results(ModelRc::new(VecModel::from(rows)));
    win.set_anim_dictionary("".into());
    state.borrow_mut().results = found;
}

fn start_anim_timer(w: &slint::Weak<ViewerWindow>, state: &Rc<RefCell<State>>) {
    let (w2, s2) = (w.clone(), Rc::clone(state));
    state.borrow().anim_timer.start(slint::TimerMode::Repeated, Duration::from_millis(16), move || {
        let done = {
            let mut st = s2.borrow_mut();
            let looping = w2.upgrade().is_some_and(|win| win.get_anim_loop());
            let Some(a) = st.anim.as_mut() else { return };
            let dt = a.last.elapsed().as_secs_f32().min(0.1);
            a.last = Instant::now();
            let total = a.clip_duration();
            a.time += dt * a.speed;
            if a.time >= total {
                if looping && total > 0.0 {
                    a.time %= total;
                } else {
                    a.time = total;
                    a.playing = false;
                }
            }
            !a.playing
        };
        update_anim_ui(&w2, &s2);
        render(&w2, &s2);
        if done {
            s2.borrow().anim_timer.stop();
        }
    });
    update_anim_ui(w, state);
}

fn update_anim_ui(w: &slint::Weak<ViewerWindow>, state: &Rc<RefCell<State>>) {
    let (Some(win), st) = (w.upgrade(), state.borrow()) else { return };
    let Some(a) = &st.anim else { return };
    let total = a.clip_duration().max(0.001);
    win.set_anim_position(a.time / total);
    win.set_anim_playing(a.playing);
    win.set_anim_time(format!("{:.2} / {:.2} s", a.time, total).into());
}

/// Switches between orbiting and flying, starting where the camera is.
/// Keeps whether the grid and the axes are shown, for the next viewer and the next start.
/// Keeps the viewer's shading and background for the next model.
fn remember_look(shading: i32, background: i32) {
    if let Err(e) = crate::with_app(|a| {
        a.cfg.viewer_shading = u32::try_from(shading).ok();
        a.cfg.viewer_background = u32::try_from(background).ok();
        a.cfg.save()
    }) {
        log::warn!("Could not save the settings: {e}");
    }
}

/// Keeps whether the details panel is shown, for the next viewer (only when it changed).
fn remember_details(on: bool) {
    if crate::with_app(|a| a.cfg.viewer_details.unwrap_or(false) == on) {
        return;
    }
    if let Err(e) = crate::with_app(|a| {
        a.cfg.viewer_details = Some(on);
        a.cfg.save()
    }) {
        log::warn!("Could not save the settings: {e}");
    }
}

fn remember_grid(on: bool) {
    if let Err(e) = crate::with_app(|a| {
        a.cfg.viewer_grid = Some(on);
        a.cfg.save()
    }) {
        log::warn!("Could not save the settings: {e}");
    }
}

fn toggle_fly(w: &slint::Weak<ViewerWindow>, state: &Rc<RefCell<State>>) {
    let mut st = state.borrow_mut();
    if st.model().is_none() {
        return;
    }
    if st.fly.take().is_none() {
        let Some((lo, hi)) = st.bounds() else { return };
        let cam = render::orbit_camera(lo, hi, st.view);
        st.fly = Some(Fly::new(&cam, 2.0 * cam.radius));
    }
    st.timer.stop();
    let flying = st.fly.is_some();
    let speed = st.fly.as_ref().map(Fly::speed_text).unwrap_or_default();
    drop(st);
    if let Some(win) = w.upgrade() {
        win.set_fly_mode(flying);
        win.set_fly_speed(speed.into());
    }
    render(w, state);
}

/// Moves the camera while movement keys are held.
fn tick(w: &slint::Weak<ViewerWindow>, state: &Rc<RefCell<State>>) {
    {
        let mut st = state.borrow_mut();
        let st = &mut *st;
        match &mut st.fly {
            Some(f) => f.tick(),
            None => st.orbit.tick(&mut st.view),
        }
    }
    render(w, state);
}

/// Rows of the parts list: groups (wheels, ped components, …) with their
/// parts below; a group of one part is a single row.
fn part_entries(model: &openrage_app::models::LoadedModel) -> Vec<(String, i32, PartEntry)> {
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    for (i, p) in model.parts.iter().enumerate() {
        if p.group.is_empty() {
            groups.push((String::new(), vec![i]));
        } else if let Some(g) = groups.iter_mut().find(|(name, _)| *name == p.group) {
            g.1.push(i);
        } else {
            groups.push((p.group.clone(), vec![i]));
        }
    }
    let mut out = Vec::new();
    for (group, mut members) in groups {
        members.sort_by(|a, b| model.parts[*a].name.cmp(&model.parts[*b].name));
        match members.as_slice() {
            [single] => {
                let name = &model.parts[*single].name;
                let label =
                    if group.is_empty() || group == *name { name.clone() } else { format!("{group} · {name}") };
                out.push((label, 0, PartEntry::Part(*single)));
            }
            _ => {
                out.push((group, 0, PartEntry::Group(members.clone())));
                for m in members {
                    out.push((model.parts[m].name.clone(), 1, PartEntry::Part(m)));
                }
            }
        }
    }
    out
}

/// Fills the parts and materials lists from the model's current look.
fn refresh_lists(win: &ViewerWindow, model: &ModelPreview, entries: &[(String, i32, PartEntry)]) {
    let Ok(look) = model.look.read() else { return };
    let parts: Vec<PartRow> = entries
        .iter()
        .map(|(name, level, entry)| {
            let (visible, count) = match entry {
                PartEntry::Part(p) => (look.parts.get(*p).copied().unwrap_or(false), 0),
                PartEntry::Group(ps) => (ps.iter().any(|&p| look.parts[p]), ps.len() as i32),
            };
            PartRow { name: name.clone().into(), visible, level: *level, count }
        })
        .collect();
    let rgb = |c: f32| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
    let materials: Vec<MaterialRow> = model
        .loaded
        .materials
        .iter()
        .zip(&look.materials)
        .map(|(slot, m)| MaterialRow {
            label: slot.label.clone().into(),
            visible: m.visible,
            color: slint::Color::from_rgb_u8(rgb(m.tint[0]), rgb(m.tint[1]), rgb(m.tint[2])),
            paint: slot.paint,
            textured: slot.textured,
        })
        .collect();
    update_model(win.get_parts(), parts, |m| win.set_parts(m));
    update_model(win.get_materials(), materials, |m| win.set_materials(m));
}

/// Updates rows in place (keeps the list's scroll position) or replaces the model.
pub(crate) fn update_model<T: Clone + PartialEq + 'static>(
    current: ModelRc<T>,
    rows: Vec<T>,
    set: impl FnOnce(ModelRc<T>),
) {
    if current.row_count() == rows.len() {
        for (i, row) in rows.into_iter().enumerate() {
            if current.row_data(i).as_ref() != Some(&row) {
                current.set_row_data(i, row);
            }
        }
    } else {
        set(ModelRc::new(VecModel::from(rows)));
    }
}

fn change_look(state: &State, f: impl FnOnce(&mut openrage_app::models::Look)) {
    if let Some(m) = state.model()
        && let Ok(mut look) = m.look.write()
    {
        f(&mut look);
    }
}

/// Sets a material's colour (`None`: back to its default).
fn set_tint(state: &State, material: i32, rgb: Option<[f32; 3]>) {
    let Some(m) = state.model() else { return };
    let default = m.loaded.default_look();
    change_look(state, |look| {
        let i = material as usize;
        if let (Some(slot), Some(def)) = (look.materials.get_mut(i), default.materials.get(i)) {
            slot.tint = match rgb {
                Some([r, g, b]) => [r, g, b, 1.0],
                None => def.tint,
            };
        }
    });
}

/// `#RRGGBB` or `RRGGBB` → colour.
fn parse_hex(text: &str) -> Option<[f32; 3]> {
    let t = text.trim().trim_start_matches('#');
    if t.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(t, 16).ok()?;
    Some([(v >> 16) & 0xFF, (v >> 8) & 0xFF, v & 0xFF].map(|c| c as f32 / 255.0))
}

/// After the look changed: refresh the lists, this viewer and the main preview
/// (they share the look).
fn look_changed(w: &slint::Weak<ViewerWindow>, state: &Rc<RefCell<State>>, main: &slint::Weak<AppWindow>) {
    if let Some(win) = w.upgrade() {
        let st = state.borrow();
        if let Some(m) = st.model() {
            refresh_lists(&win, m, &st.entries);
        }
    }
    render(w, state);
    if let Some(ui) = main.upgrade() {
        crate::render_model(&ui);
    }
}

/// Applies the color scheme to every open viewer.
pub fn set_theme(mode: i32) {
    OPEN.with(|o| o.borrow().iter().for_each(|(_, w)| w.set_theme_mode(mode)));
}

/// The newest viewer window (for debug snapshots).
#[cfg(debug_assertions)]
pub fn newest() -> Option<ViewerWindow> {
    OPEN.with(|o| o.borrow().last().map(|(_, w)| w.clone_strong()))
}

/// Whether an open viewer shows its guided tour.
pub(crate) fn touring() -> bool {
    OPEN.with(|o| o.borrow().iter().any(|(_, w)| !w.get_tour().is_empty()))
}

/// Applies a changed accent color to every open window of this kind.
pub fn set_accent() {
    OPEN.with(|o| o.borrow().iter().for_each(|(_, w)| crate::accent::apply(w)));
}

mod backdrop;
mod linked;
mod lod;
pub(crate) mod options;
mod texture_list;
mod textures;

#[cfg(test)]
mod tests;
