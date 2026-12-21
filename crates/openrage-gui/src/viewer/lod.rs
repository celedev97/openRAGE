//! The level of detail of the viewer's model: `L` loads the next one (drawables of all games keep up to four), the
//! model comes from the game again with its texture variant and added textures.

use super::{Content, SharedState, refresh_lists, render, textures};
use crate::ViewerWindow;

/// Detail levels GTA V keeps.
const LEVELS: u64 = 4;
const NAMES: [&str; 4] = ["High", "Medium", "Low", "Very low"];

/// The name of detail level `level`.
pub fn name(level: u64) -> &'static str {
    NAMES[level.min(LEVELS - 1) as usize]
}

/// How many triangles a model has with all its parts shown.
fn triangles(model: &openrage_app::models::LoadedModel) -> usize {
    model.triangle_count(&vec![true; model.parts.len()])
}

/// The model at the next detail level that differs from the shown one (models often keep fewer levels than four,
/// and a missing level gives way to the next that exists), with its level.
fn next_level(win: &ViewerWindow, state: &SharedState) -> Result<(u64, openrage_app::models::LoadedModel), String> {
    let (current, shown) = {
        let st = state.borrow();
        let Content::Model(m) = &st.content else { return Err("Only models have levels of detail.".into()) };
        (st.lod, triangles(&m.loaded))
    };
    let path = win.get_path().to_string();
    let (game_dir, keys) = crate::with_app(|a| (a.game_dir.clone(), a.keys.clone()));
    let game_dir = game_dir.ok_or("No game folder.")?;
    for step in 1..LEVELS {
        let level = (current + step) % LEVELS;
        let (loaded, used) = openrage_app::models::load_lod(&game_dir, keys.clone(), &path, level)
            .map_err(|e| format!("Cannot load the model again: {e:#}"))?;
        if used != current && triangles(&loaded) != shown {
            return Ok((used, loaded));
        }
    }
    Err("This model has only one level of detail.".into())
}

/// Loads the model at its next detail level (after the last comes the first again).
pub fn next(w: &slint::Weak<ViewerWindow>, state: &SharedState) {
    let Some(win) = w.upgrade() else { return };
    if !win.get_model_mode() {
        return;
    }
    let (level, mut loaded) = match next_level(&win, state) {
        Ok(found) => found,
        Err(text) => {
            win.set_texture_status(text.into());
            return;
        }
    };
    {
        let mut st = state.borrow_mut();
        if let Content::Model(old) = &st.content {
            if let Some(worn) = old.loaded.worn() {
                loaded.wear(old.loaded.variant, worn.clone());
            }
            for (name, dict) in textures::added(old) {
                loaded.add_textures(name, dict);
            }
        }
        textures::swap_model(&mut st, loaded);
        st.lod = level;
        st.collision = None;
    }
    win.set_lod_level(level as i32);
    win.set_texture_status("".into());
    let st = state.borrow();
    if let Content::Model(m) = &st.content {
        refresh_lists(&win, m, &st.entries);
        super::texture_list::show(&win, m);
    }
    let clip = st.anim.as_ref().and_then(|a| a.clip);
    drop(st);
    // The new parts need the clip bound to them again.
    if let Some(c) = clip {
        win.invoke_anim_select(c as i32);
    }
    render(w, state);
}
