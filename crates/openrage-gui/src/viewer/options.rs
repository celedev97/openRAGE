//! The viewer's render options (edges, vertices, geometry), its keys and the help page that lists them.

use std::collections::HashSet;
use std::time::Instant;

use openrage_app::render::{PosedMesh, View};

use crate::grid::LineVertex;

/// What a key of the viewer does (besides the movement keys, see [`is_move_key`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// Switches between orbiting and flying.
    Camera,
    Reset,
    Edges,
    Points,
    Geometry,
    /// The collision model (`.ybn` next to the model).
    Bounds,
    Skeleton,
    /// The next level of detail.
    Lod,
}

/// The keys of the commands (F was the fly key before C was added: both stay).
const COMMAND_KEYS: [(&str, Command); 9] = [
    ("f", Command::Camera),
    ("c", Command::Camera),
    ("r", Command::Reset),
    ("t", Command::Edges),
    ("p", Command::Points),
    ("g", Command::Geometry),
    ("b", Command::Bounds),
    ("k", Command::Skeleton),
    ("l", Command::Lod),
];

/// The command of a (lower-case) key.
pub fn command(key: &str) -> Option<Command> {
    COMMAND_KEYS.iter().find(|(k, _)| *k == key).map(|(_, c)| *c)
}

/// Keys that move the camera while they are held: W A S D, Q E and the number pad's 8 2 4 6.
pub fn is_move_key(key: &str) -> bool {
    matches!(key, "w" | "a" | "s" | "d" | "q" | "e" | "8" | "2" | "4" | "6")
}

/// A key as the lower-case letter it stands for (Ctrl turns letters into control characters).
pub fn normalize(text: &str) -> String {
    match text.chars().next() {
        Some(c) if text.chars().count() == 1 && (c as u32) >= 1 && (c as u32) <= 26 => {
            char::from(b'a' + c as u8 - 1).to_string()
        }
        _ => text.to_lowercase(),
    }
}

/// What the help page shows: a heading, or the keys of a function and what they do.
pub struct HelpEntry {
    pub keys: &'static str,
    pub text: &'static str,
    pub heading: bool,
}

const fn heading(text: &'static str) -> HelpEntry {
    HelpEntry { keys: "", text, heading: true }
}

const fn key(keys: &'static str, text: &'static str) -> HelpEntry {
    HelpEntry { keys, text, heading: false }
}

/// Every key of the viewer window. A test checks the keys handled in Rust against this list.
pub const HELP: &[HelpEntry] = &[
    heading("Looking around"),
    key("Drag", "Turns the camera around the model (flying: looks around)"),
    key("Mouse wheel", "Zooms (flying: sets the speed)"),
    key("R · double-click", "Back to the first view"),
    heading("Moving the camera"),
    key("W S", "Forward and backward (orbiting: zoom in and out)"),
    key("A D", "Left and right (orbiting: around the model)"),
    key("Q E", "Down and up"),
    key("NumPad 8 2", "Camera up and down"),
    key("NumPad 4 6", "Camera left and right"),
    key("Shift", "Hold for faster movement"),
    key("Ctrl", "Hold for slower movement"),
    heading("Display"),
    key("F1", "Shows and hides this help"),
    key("F2 · I", "Shows and hides the details panel"),
    key("C · F", "Switches between the orbiting and the flying camera"),
    key("T", "Shows the edges of the faces over the model"),
    key("P", "Shows the vertices as points"),
    key("G", "Shows and hides the geometry (the shaded model)"),
    key("B", "Shows the collision model, with or instead of the geometry"),
    key("K", "Shows the skeleton of the model in its rest pose"),
    key("L", "Loads the next level of detail of the model (GTA V)"),
    key("H", "Hold to hide the buttons on the picture"),
    key("Esc", "Closes this help, then the viewer window"),
];

/// The help page as rows for the window.
pub fn help_rows() -> Vec<crate::HelpRow> {
    HELP.iter().map(|e| crate::HelpRow { keys: e.keys.into(), text: e.text.into(), heading: e.heading }).collect()
}

/// Which render options are on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Flags {
    pub edges: bool,
    pub points: bool,
    pub geometry: bool,
    pub bounds: bool,
    pub skeleton: bool,
    /// Studio light instead of the headlight, and how the surfaces are shown.
    pub studio: bool,
    pub shading: crate::gpu::Shading,
}

impl Flags {
    /// Nothing special: the model is just shown.
    pub fn plain(self) -> bool {
        let lines = self.edges || self.points || self.bounds || self.skeleton;
        !lines && self.geometry && !self.studio && self.shading == crate::gpu::Shading::Lit
    }
}

/// The viewer's shadings in the order of its buttons: the first is studio light
/// (textures under studio lamps), the rest a [`crate::gpu::Shading`] under the headlight.
pub fn shading(index: i32) -> (bool, crate::gpu::Shading) {
    use crate::gpu::Shading;
    match index {
        1 => (true, Shading::Lit),
        2 => (false, Shading::Unlit),
        3 => (false, Shading::Clay),
        4 => (false, Shading::Normals),
        5 => (false, Shading::Uv),
        _ => (false, Shading::Lit),
    }
}

/// The most triangles whose edges are drawn, and the most vertices drawn as points.
const MAX_TRIANGLES: usize = 300_000;
const MAX_POINTS: usize = 80_000;
const EDGE: [f32; 4] = [0.2, 0.62, 1.0, 0.9];
const BONE: [f32; 4] = [1.0, 0.35, 0.3, 1.0];
const POINT: [f32; 4] = [1.0, 0.78, 0.16, 1.0];
/// How far the lines of the model's own surface are moved towards the camera, as a part of its radius.
const LIFT: f32 = 0.002;
/// Half the length of a point's cross, as a part of the model's radius.
const POINT_SIZE: f32 = 0.004;

/// The edges of the triangles, each shared edge once.
pub fn edge_lines(meshes: &[PosedMesh]) -> Vec<LineVertex> {
    let total: usize = meshes.iter().map(|m| m.indices.len() / 3).sum();
    let stride = total.div_ceil(MAX_TRIANGLES).max(1);
    let mut out = Vec::new();
    for mesh in meshes {
        let mut seen: HashSet<(u32, u32)> = HashSet::new();
        for tri in mesh.indices.as_chunks::<3>().0.iter().step_by(stride) {
            for (a, b) in [(tri[0], tri[1]), (tri[1], tri[2]), (tri[2], tri[0])] {
                let (pa, pb) = (mesh.positions.get(a as usize), mesh.positions.get(b as usize));
                if let (Some(pa), Some(pb)) = (pa, pb)
                    && seen.insert((a.min(b), a.max(b)))
                {
                    out.push(LineVertex { pos: *pa, colour: EDGE });
                    out.push(LineVertex { pos: *pb, colour: EDGE });
                }
            }
        }
    }
    out
}

/// The vertices as small crosses (a line list cannot draw points), sized by the model's `radius`.
pub fn point_marks(meshes: &[PosedMesh], radius: f32) -> Vec<LineVertex> {
    let total: usize = meshes.iter().map(|m| m.positions.len()).sum();
    let stride = total.div_ceil(MAX_POINTS).max(1);
    let size = radius * POINT_SIZE;
    let mut out = Vec::new();
    for p in meshes.iter().flat_map(|m| m.positions.iter()).step_by(stride) {
        for axis in 0..3 {
            let (mut a, mut b) = (*p, *p);
            a[axis] -= size;
            b[axis] += size;
            out.push(LineVertex { pos: a, colour: POINT });
            out.push(LineVertex { pos: b, colour: POINT });
        }
    }
    out
}

/// The bones of a skeleton in its rest pose: a line from each bone to its parent.
pub fn skeleton_lines(skeleton: &rage_formats::drawable::Skeleton) -> Vec<LineVertex> {
    let world = skeleton.world_transforms();
    let at = |m: &rage_formats::math::Mat4| rage_formats::math::transform_point(m, [0.0; 3]);
    let mut out = Vec::new();
    for (i, bone) in skeleton.bones.iter().enumerate() {
        let parent = usize::try_from(bone.parent).ok().filter(|&p| p < i);
        if let (Some(p), Some(m)) = (parent.and_then(|p| world.get(p)), world.get(i)) {
            out.push(LineVertex { pos: at(p), colour: BONE });
            out.push(LineVertex { pos: at(m), colour: BONE });
        }
    }
    out
}

/// The overlay lines for the options that are on.
pub fn overlay(meshes: &[PosedMesh], flags: Flags, radius: f32) -> Vec<LineVertex> {
    let mut lines = if flags.edges { edge_lines(meshes) } else { Vec::new() };
    if flags.points {
        lines.extend(point_marks(meshes, radius));
    }
    lines
}

/// A corner of a bounding box.
pub type Corner = [f32; 3];

/// How a picture is made besides the model: its pose, whether the grid is drawn, and its width and height.
#[derive(Clone, Copy)]
pub struct Shot<'a> {
    pub skin: Option<&'a [rage_formats::math::Mat4]>,
    pub grid: bool,
    pub size: (usize, usize),
}

/// The picture of a model with the options in `flags`: the GPU path only (`None` without a GPU). `collision` is
/// drawn with the model for the bounds option.
pub fn render_image(
    model: &std::sync::Arc<crate::ModelPreview>,
    flags: Flags,
    collision: Option<&std::sync::Arc<crate::ModelPreview>>,
    camera: impl FnOnce(Corner, Corner) -> openrage_app::render::Camera,
    shot: Shot,
) -> Option<(slint::Image, slint::ModelRc<crate::GizmoAxis>)> {
    let Shot { skin, grid, size: (w, h) } = shot;
    let mut look = model.look.read().ok()?.clone();
    let (lo, hi) = crate::model_ui::standing_bounds(&model.loaded, &look.parts)?;
    let camera = camera(lo, hi);
    let lines = if grid { crate::grid::lines(lo, hi) } else { Vec::new() };
    let meshes = openrage_app::render::posed_meshes(&model.loaded, &look, skin);
    let overlay = lifted_overlay(model, &meshes, flags, &camera);
    if !flags.geometry {
        look.parts.iter_mut().for_each(|v| *v = false);
    }
    let bounds_look = collision.filter(|_| flags.bounds).and_then(|c| Some((c, c.look.read().ok()?.clone())));
    let extra = bounds_look.as_ref().map(|(c, l)| (*c, l));
    let extras = crate::gpu::Extras {
        lines: &lines,
        overlay: &overlay,
        collision: extra,
        size: (w as u32, h as u32),
        studio: flags.studio,
        shading: flags.shading,
    };
    let img = crate::gpu::render_with(model, &look, &camera, skin, &extras)?;
    Some((img, crate::gizmo_axes(&camera)))
}

/// The overlay lines of the options in `flags`. Lines cannot take a depth bias, so they are lifted off the
/// surface towards the camera instead.
fn lifted_overlay(
    model: &crate::ModelPreview,
    meshes: &[openrage_app::render::PosedMesh],
    flags: Flags,
    camera: &openrage_app::render::Camera,
) -> Vec<LineVertex> {
    let mut overlay = overlay(meshes, flags, camera.radius);
    if let Some(skeleton) = model.loaded.skeleton.as_ref().filter(|_| flags.skeleton) {
        overlay.extend(skeleton_lines(skeleton));
    }
    let lift = camera.radius * LIFT;
    let standing = model.loaded.standing();
    for v in &mut overlay {
        let pos = rage_formats::math::transform_point(&standing, v.pos);
        v.pos = std::array::from_fn(|k| pos[k] - camera.forward[k] * lift);
    }
    overlay
}

/// Keys of the orbiting camera that are held down (it moves while they are).
pub struct OrbitKeys {
    held: HashSet<String>,
    shift: bool,
    ctrl: bool,
    last: Instant,
}

/// Radians a second at normal pace.
const TURN: f32 = 1.2;
/// Zoom factors a second.
const ZOOM: f32 = 1.6;
const FAST: f32 = 3.0;
const SLOW: f32 = 0.25;

impl Default for OrbitKeys {
    fn default() -> Self {
        Self { held: HashSet::new(), shift: false, ctrl: false, last: Instant::now() }
    }
}

impl OrbitKeys {
    /// Whether the key moves the camera.
    pub fn press(&mut self, key: &str, shift: bool) -> bool {
        self.shift = shift;
        if !is_move_key(key) {
            return false;
        }
        if self.held.is_empty() {
            self.last = Instant::now();
        }
        self.held.insert(key.to_owned());
        true
    }

    /// Whether keys are still held.
    pub fn release(&mut self, key: &str, shift: bool) -> bool {
        self.shift = shift;
        self.held.remove(key);
        !self.held.is_empty()
    }

    pub fn set_ctrl(&mut self, ctrl: bool) {
        self.ctrl = ctrl;
    }

    pub fn clear(&mut self) {
        self.held.clear();
    }

    fn pace(&self) -> f32 {
        if self.ctrl {
            SLOW
        } else if self.shift {
            FAST
        } else {
            1.0
        }
    }

    /// Moves `view` as long as the time since the last call.
    pub fn tick(&mut self, view: &mut View) {
        let dt = self.last.elapsed().as_secs_f32().min(0.1);
        self.last = Instant::now();
        self.step(view, dt);
    }

    fn step(&self, view: &mut View, dt: f32) {
        let held = |keys: &[&str]| f32::from(u8::from(keys.iter().any(|k| self.held.contains(*k))));
        let turn = TURN * self.pace() * dt;
        view.yaw += (held(&["d", "6"]) - held(&["a", "4"])) * turn;
        view.pitch =
            (view.pitch + (held(&["8", "e"]) - held(&["2", "q"])) * turn).clamp(-super::MAX_PITCH, super::MAX_PITCH);
        let zoom = ZOOM.powf(self.pace() * dt * (held(&["w"]) - held(&["s"])));
        view.zoom = (view.zoom * zoom).clamp(0.2, 20.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_of_the_help_page_is_handled() {
        // The keys the window handles itself (Slint), then the ones of `command` and `is_move_key`.
        let slint = ["f1", "f2", "i", "h", "esc", "drag", "mouse", "wheel", "double-click", "shift", "ctrl"];
        for entry in HELP.iter().filter(|e| !e.heading) {
            for token in entry.keys.split([' ', '·']).map(|t| t.trim().to_lowercase()).filter(|t| !t.is_empty()) {
                let known = slint.contains(&token.as_str())
                    || command(&token).is_some()
                    || is_move_key(&token)
                    || token == "numpad"
                    || token == "click";
                assert!(known, "the help lists {token}, but nothing handles it");
            }
        }
    }

    #[test]
    fn every_command_has_a_line_in_the_help() {
        for key in ["f", "c", "r", "t", "p", "g", "b", "k", "l"] {
            assert!(command(key).is_some());
            assert!(HELP.iter().any(|e| e.keys.to_lowercase().split([' ', '·']).any(|t| t.trim() == key)), "{key}");
        }
    }

    #[test]
    fn control_characters_are_the_letters_ctrl_was_held_with() {
        assert_eq!(normalize("\u{17}"), "w");
        assert_eq!(normalize("W"), "w");
        assert_eq!(normalize("8"), "8");
    }

    #[test]
    fn a_shared_edge_is_drawn_once() {
        let positions = vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]];
        let indices = [0u32, 1, 2, 2, 1, 3];
        let lines = edge_lines(&[PosedMesh { positions, indices: &indices }]);
        assert_eq!(lines.len(), 5 * 2);
    }

    #[test]
    fn a_point_is_three_short_lines() {
        let mesh = PosedMesh { positions: vec![[1.0, 2.0, 3.0]], indices: &[] };
        let marks = point_marks(&[mesh], 10.0);
        assert_eq!(marks.len(), 6);
        assert!(marks.iter().all(|v| v.pos.iter().zip([1.0, 2.0, 3.0]).all(|(a, b)| (a - b).abs() <= 0.1)));
    }

    #[test]
    fn held_keys_turn_and_zoom_the_orbit() {
        let mut keys = OrbitKeys::default();
        let mut view = View::default();
        let before = view;
        assert!(keys.press("d", false) && keys.press("w", false) && keys.press("8", false));
        keys.step(&mut view, 0.5);
        assert!(view.yaw > before.yaw && view.zoom > before.zoom && view.pitch > before.pitch);
        let normal = view.yaw - before.yaw;
        let mut fast = before;
        keys.press("d", true);
        keys.step(&mut fast, 0.5);
        assert!(fast.yaw - before.yaw > normal, "shift is faster");
        let mut slow = before;
        keys.set_ctrl(true);
        keys.step(&mut slow, 0.5);
        assert!(slow.yaw - before.yaw < normal, "ctrl is slower");
        assert!(!keys.press("x", false));
        keys.clear();
        assert!(!keys.release("d", false));
    }
}
