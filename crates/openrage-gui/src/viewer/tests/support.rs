use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use openrage_app::config::Config;
use openrage_app::models::LoadedModel;
use rage_formats::clip::{Animation, BoneTrack, Clip, ClipDictionary, ClipPart, TRACK_BONE_ROTATION};
use rage_formats::drawable::{Bone, Drawable, Mesh, Shader, Skeleton, param};
use rage_formats::texture::{Dimension, Format, Texture};

use super::super::*;
use crate::ModelPreview;

thread_local! {
    static READY: Cell<bool> = const { Cell::new(false) };
}

/// Slint's testing backend (no display, no GPU, no event loop) for this thread, and the thread's app state with
/// default settings and no game.
pub(super) fn headless() {
    if !READY.with(|r| r.replace(true)) {
        i_slint_backend_testing::init_no_event_loop();
    }
    let app = crate::initial_app(Config::default(), None, None);
    crate::APP.with(|a| *a.borrow_mut() = Some(app));
}

pub(super) fn state(content: Content) -> SharedState {
    let entries = match &content {
        Content::Model(m) => part_entries(&m.loaded),
        Content::Image(..) => Vec::new(),
    };
    Rc::new(RefCell::new(State {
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
        rest: None,
    }))
}

pub(super) struct Harness {
    pub main: AppWindow,
    pub win: ViewerWindow,
    pub state: SharedState,
}

pub(super) fn harness(content: Content) -> Harness {
    headless();
    let main = AppWindow::new().expect("the main window builds");
    let win = ViewerWindow::new().expect("the viewer window builds");
    Harness { main, win, state: state(content) }
}

pub(super) fn image_harness() -> Harness {
    harness(Content::Image(slint::Image::default(), None))
}

pub(super) fn texture(name: &str) -> Texture {
    Texture {
        name: name.into(),
        width: 1,
        height: 1,
        depth: 1,
        levels: 1,
        format: Format::B8G8R8A8_UNORM,
        dimension: Dimension::Texture2D,
        usage: 0,
        data: vec![255; 4],
    }
}

/// A shader of the given name that is textured when `textured`.
pub(super) fn shader(name: &str, textured: bool) -> Shader {
    let texture_name = format!("{name}_tex");
    Shader {
        name_hash: rage_core::hash::joaat(name),
        textures: if textured { vec![texture_name.clone()] } else { Vec::new() },
        samplers: if textured { vec![(param::DIFFUSE_TEX, texture_name)] } else { Vec::new() },
        ..Default::default()
    }
}

pub(super) fn bone(name: &str, tag: u16, parent: i16) -> Bone {
    Bone { name: name.into(), tag, parent, translation: [0.0; 3], rotation: [0.0, 0.0, 0.0, 1.0], scale: [1.0; 3] }
}

/// A model whose drawables have no vertices at all, so that nothing in it is ever drawn: showing it never reaches
/// a graphics device. `parts` are (name, group) pairs, one drawable each.
pub(super) fn model(parts: &[(&str, &str)], shaders: Vec<Shader>, skeleton: Option<Skeleton>) -> Arc<ModelPreview> {
    let drawables = parts
        .iter()
        .map(|(name, _)| {
            let drawable = Drawable {
                name: (*name).into(),
                meshes: vec![Mesh::default()],
                shaders: shaders.clone(),
                ..Drawable::default()
            };
            ((*name).to_owned(), drawable)
        })
        .collect();
    let mut loaded = LoadedModel::from_drawables(drawables);
    for (part, (_, group)) in loaded.parts.iter_mut().zip(parts) {
        part.group = (*group).to_owned();
    }
    let shared = shaders.iter().filter(|s| !s.textures.is_empty()).map(|s| Arc::new(texture(&s.textures[0]))).collect();
    loaded.set_shared(shared);
    loaded.skeleton = skeleton;
    let everything = vec![true; loaded.parts.len()];
    assert!(openrage_app::render::bounds(&loaded, &everything).is_none(), "the test models have no geometry");
    let look = std::sync::RwLock::new(loaded.default_look());
    let materials = openrage_app::render::Materials::new(&loaded);
    Arc::new(ModelPreview { loaded, look, materials, name: "model".into() })
}

pub(super) fn skeleton() -> Skeleton {
    Skeleton { bones: vec![bone("root", 10, -1), bone("child", 20, 0)] }
}

/// An animation of two frames over `duration` seconds that turns the bone with `tag` by a quarter turn about Z.
pub(super) fn turning(tag: u16, duration: f32) -> Animation {
    let track = BoneTrack { bone: tag, format: 1, track: TRACK_BONE_ROTATION, ..BoneTrack::default() };
    let quarter = std::f32::consts::FRAC_1_SQRT_2;
    let turned = vec![[0.0, 0.0, 0.0, 1.0], [0.0, 0.0, quarter, quarter]];
    Animation::from_frames(2, duration, vec![track], vec![turned])
}

pub(super) fn clip(name: &str, animation: usize, duration: f32) -> Clip {
    Clip {
        name: name.into(),
        parts: vec![ClipPart { animation, start: 0.0, end: duration, rate: 1.0 }],
        sequential: false,
    }
}

/// A dictionary of one clip per animation, `clip0`, `clip1`, … each as long as its animation.
pub(super) fn dictionary(animations: Vec<Animation>) -> ClipDictionary {
    let clips = animations.iter().enumerate().map(|(i, a)| clip(&format!("clip{i}"), i, a.duration)).collect();
    ClipDictionary { clips, animations }
}

pub(super) fn anim_state(dict: ClipDictionary, clip: Option<usize>) -> AnimState {
    AnimState {
        dict: Arc::new(dict),
        clip,
        bindings: Vec::new(),
        time: 0.0,
        playing: false,
        speed: 1.0,
        last: Instant::now(),
        source: String::new(),
    }
}
