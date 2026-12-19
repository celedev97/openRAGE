use std::sync::Arc;

use openrage_app::models::{LoadedModel, Part};
use openrage_app::render::{Camera, Materials};
use rage_formats::math;

use super::super::*;
use crate::ModelPreview;

/// At the origin, looking along +Y with Z up.
pub(super) fn camera() -> Camera {
    Camera {
        eye: [0.0; 3],
        forward: [0.0, 1.0, 0.0],
        right: [1.0, 0.0, 0.0],
        up: [0.0, 0.0, 1.0],
        distance: 5.0,
        radius: 50.0,
        fov: 60f32.to_radians(),
    }
}

pub(super) fn part(transform: math::Mat4, bone: Option<usize>) -> Part {
    Part { name: "part".into(), group: String::new(), drawable: 0, transform, visible: true, bone }
}

pub(super) fn at(p: [f32; 3]) -> math::Mat4 {
    math::from_trs(p, [0.0, 0.0, 0.0, 1.0], [1.0; 3])
}

pub(super) fn scaled(s: [f32; 3]) -> math::Mat4 {
    math::from_trs([0.0; 3], [0.0, 0.0, 0.0, 1.0], s)
}

/// A model without drawables: enough to stand for one in a scene.
pub(super) fn empty_preview() -> Arc<ModelPreview> {
    let loaded = LoadedModel::from_drawables(Vec::new());
    let look = std::sync::RwLock::new(loaded.default_look());
    let materials = Materials::new(&loaded);
    Arc::new(ModelPreview { loaded, look, materials, name: "empty".into() })
}

/// The clip-space position of `p` under a column-major matrix.
pub(super) fn project(m: &[f32; 16], p: [f32; 3]) -> [f32; 4] {
    std::array::from_fn(|row| m[row] * p[0] + m[4 + row] * p[1] + m[8 + row] * p[2] + m[12 + row])
}

/// The middle of a picture of `preview` without shading. `None` without a graphics adapter (CI).
pub(super) fn seen(preview: &Arc<ModelPreview>) -> Option<[u8; 3]> {
    if !usable() {
        return None;
    }
    let look = preview.loaded.default_look();
    let item = SceneItem { preview, look: &look, model: math::IDENTITY, skin: None };
    let around = Around { shading: Shading::Unlit, ..Around::default() };
    let picture = render_scene_pixels(&[item], &around, &camera(), 16, 16);
    // Freed now: at the end of the thread wgpu's own thread locals can be gone, which aborts the tests.
    STATE.with(|state| *state.borrow_mut() = State::default());
    let middle = picture.expect("a picture").as_slice()[8 * 16 + 8];
    Some([middle.r, middle.g, middle.b])
}
