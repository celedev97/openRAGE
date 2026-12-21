//! Extra textures for the model of a viewer: a texture dictionary or a DDS file picked by the user. Textures
//! added here are used before the model's own of the same name; "remove" takes them away again.

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use rage_formats::texture::Texture;
use rage_formats::ytd::{Layout, Stored, TextureDictionary};
use rage_resource::Resource;

use super::{Content, SharedState, refresh_lists};
use crate::{ModelPreview, ViewerWindow};

/// Reads a `.ytd` of GTA V, GTA IV or RDR2, or a `.dds` (one texture named like the file).
pub fn read_file(path: &Path) -> Result<TextureDictionary> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    match ext.as_str() {
        "dds" => {
            let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("texture");
            Ok(single(rage_formats::dds::from_dds(name, &bytes).map_err(|e| anyhow::anyhow!("{e}"))?))
        }
        "ytd" => dictionary(&bytes),
        _ => bail!("only .ytd and .dds files can be added"),
    }
}

fn dictionary(bytes: &[u8]) -> Result<TextureDictionary> {
    if let Ok(res) = Resource::from_rsc7(bytes) {
        return Ok(rage_formats::ytd::parse(&res)?);
    }
    if let Ok(res) = Resource::from_rsc5(bytes) {
        return Ok(rage_formats::ytd::parse_gta4(&res)?);
    }
    let res = rage_rpf::rpf8::parse_resource_file(bytes).context("not a texture dictionary of a RAGE game")?;
    Ok(rage_formats::ytd::parse_rdr2(&res)?)
}

/// A dictionary of one texture (only its textures are looked at here).
fn single(texture: Texture) -> TextureDictionary {
    TextureDictionary {
        stored: vec![Stored { template: Vec::new(), data_ptr: 0 }],
        textures: vec![texture],
        errors: Vec::new(),
        layout: Layout::Legacy,
        version: 0,
        root: Vec::new(),
    }
}

/// Opens the file dialog and adds what was picked to the viewer's model.
pub fn pick_and_add(w: &slint::Weak<ViewerWindow>, state: &SharedState) {
    let Some(path) = rfd::FileDialog::new()
        .set_title("Add textures to the model")
        .add_filter("Textures", &["ytd", "dds"])
        .pick_file()
    else {
        return;
    };
    add(w, state, &path);
}

/// Adds the textures of `path` to the model and shows it again.
pub fn add(w: &slint::Weak<ViewerWindow>, state: &SharedState, path: &Path) {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("textures").to_owned();
    let result = read_file(path).and_then(|dict| {
        if dict.textures.is_empty() {
            bail!("{name} holds no textures");
        }
        change(state, |m| m.add_textures(added_name(&name), dict))
    });
    finish(w, state, result.map(|()| format!("Added {name}")));
}

/// Takes the added textures called `name` (as the window lists them) off the model.
pub fn remove(w: &slint::Weak<ViewerWindow>, state: &SharedState, name: &str) {
    let result = change(state, |m| m.remove_added_textures(&added_name(name)));
    finish(w, state, result.map(|()| format!("Removed {name}")));
}

/// The texture variants to choose from (none for a model that has only one).
pub fn variants(model: &ModelPreview) -> Vec<slint::SharedString> {
    let all = &model.loaded.variants;
    if all.len() > 1 { all.iter().map(|(label, _)| label.into()).collect() } else { Vec::new() }
}

/// Puts another texture variant on the clothing the viewer shows.
pub fn choose_variant(w: &slint::Weak<ViewerWindow>, state: &SharedState, index: usize) {
    let Some(win) = w.upgrade() else { return };
    let file = state.borrow().model().and_then(|m| m.loaded.variants.get(index).map(|(_, f)| f.clone()));
    let Some(file) = file else { return };
    let (game, keys) = crate::with_app(|a| (a.game_dir.clone(), a.keys.clone()));
    let result = game
        .context("no game folder")
        .and_then(|game| openrage_app::models::load_variant(&game, keys, &win.get_path(), &file))
        .and_then(|dict| change(state, |m| m.wear(index, dict)))
        .with_context(|| format!("Cannot show {file}"));
    finish(w, state, result.map(|()| String::new()));
}

fn added_name(name: &str) -> String {
    format!("{}{name}", openrage_app::models::ADDED_PREFIX)
}

/// The names of the textures added to a model, as shown in the window.
pub fn names(model: &ModelPreview) -> Vec<slint::SharedString> {
    let prefix = openrage_app::models::ADDED_PREFIX;
    model.loaded.external.iter().filter_map(|(n, _)| n.strip_prefix(prefix)).map(Into::into).collect()
}

/// Puts a changed copy of the model in place of the shown one (its parts stay as they are).
fn change(state: &SharedState, f: impl FnOnce(&mut openrage_app::models::LoadedModel)) -> Result<()> {
    let mut st = state.borrow_mut();
    let Content::Model(old) = &st.content else { bail!("only models take textures") };
    let mut loaded = old.loaded.clone();
    f(&mut loaded);
    swap_model(&mut st, loaded);
    Ok(())
}

/// Shows `loaded` in place of the shown model: its parts stay shown or hidden as they were.
pub(super) fn swap_model(st: &mut super::State, loaded: openrage_app::models::LoadedModel) {
    let preview = crate::model_preview(loaded);
    if let Content::Model(old) = &st.content
        && let (Ok(old_look), Ok(mut look)) = (old.look.read(), preview.look.write())
        && old_look.parts.len() == look.parts.len()
    {
        look.parts.clone_from(&old_look.parts);
    }
    st.content = Content::Model(Arc::new(preview));
}

/// The textures the user added to a model (to put on another copy of it).
pub(super) fn added(model: &ModelPreview) -> Vec<(String, TextureDictionary)> {
    let prefix = openrage_app::models::ADDED_PREFIX;
    model.loaded.external.iter().filter(|(n, _)| n.starts_with(prefix)).cloned().collect()
}

fn finish(w: &slint::Weak<ViewerWindow>, state: &SharedState, result: Result<String>) {
    let Some(win) = w.upgrade() else { return };
    match result {
        Ok(text) => win.set_texture_status(text.into()),
        Err(e) => win.set_texture_status(format!("{e:#}").into()),
    }
    let st = state.borrow();
    if let Content::Model(m) = &st.content {
        refresh_lists(&win, m, &st.entries);
        super::texture_list::show(&win, m);
        win.set_added_textures(slint::ModelRc::new(slint::VecModel::from(names(m))));
        win.set_texture_variant_index(m.loaded.variant as i32);
    }
    drop(st);
    super::render(w, state);
}
