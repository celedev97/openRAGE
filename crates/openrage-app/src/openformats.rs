//! OpenIV's openFormats for game files: exporting drawables, fragments,
//! drawable dictionaries and texture dictionaries as text files with DDS
//! textures, and importing them back onto the game file they came from.
//!
//! Importing fits the files onto the original (the template), like
//! replacing a model with an OBJ: the model keeps its shaders, skeleton,
//! physics and parts, and gets the meshes and detail levels of the files
//! (written by [`ydr_write`]) and their embedded textures. A drawable
//! dictionary gets those of every drawable the files have. Texture
//! dictionaries get the textures of the `.otd`. What the writer cannot
//! change (shader parameters, the skeleton) is reported as a note when the
//! files differ from the game file there.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use rage_formats::drawable::{Bone, Skeleton};
use rage_formats::math;
use rage_formats::openformats::{self as of, ExportedFile, OfDrawable, OfGeometry, Source, component};
use rage_formats::texture::Texture;
use rage_formats::ydr_write::{self, MeshModel, NewMesh, Place};
use rage_resource::{Resource, ResourceError};

mod dictionary;
mod meshes;

use dictionary::import_dictionary;
#[cfg(test)]
use meshes::skinned_bone_count;
#[cfg(test)]
use meshes::{MeshCtx, geometry_mesh, lod_meshes, same_geometry, same_meshes, skin_mesh, vertex_blend};
use meshes::{PlaceMeshes, place_meshes, same_levels, write_places};

/// The kinds of game files with an openFormats counterpart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `.ydr` ↔ `.odr`
    Drawable,
    /// `.yft` ↔ `.oft`
    Fragment,
    /// `.ydd` ↔ `.odd`
    Dictionary,
    /// `.ytd` ↔ `.otd`
    Textures,
}

impl Kind {
    /// The kind of a game file, by its name.
    pub fn of_game_file(name: &str) -> Option<Self> {
        let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
        Some(match ext.as_str() {
            "ydr" => Self::Drawable,
            "yft" => Self::Fragment,
            "ydd" => Self::Dictionary,
            "ytd" => Self::Textures,
            _ => return None,
        })
    }

    /// The extension of the main openFormats file.
    pub fn open_ext(self) -> &'static str {
        match self {
            Self::Drawable => "odr",
            Self::Fragment => "oft",
            Self::Dictionary => "odd",
            Self::Textures => "otd",
        }
    }
}

fn stem(name: &str) -> &str {
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
    name.rsplit_once('.').map_or(name, |(s, _)| s)
}

/// The openFormats files of a game file (`name`: its file name).
pub fn export(res: &Resource, name: &str) -> Result<Vec<ExportedFile>> {
    let kind = Kind::of_game_file(name).with_context(|| format!("{name} has no openFormats counterpart"))?;
    let stem = stem(name);
    Ok(match kind {
        Kind::Drawable => of::export_odr(&of::read_ydr(res, stem)?),
        Kind::Fragment => of::export_oft(&of::read_yft(res, stem)?),
        Kind::Dictionary => of::export_odd(stem, &of::read_ydd(res)?),
        Kind::Textures => of::export_otd(stem, &of::read_ytd(res)?),
    })
}

/// Writes exported files into `dir`; returns the path of the main file
/// (the last one).
pub fn write_files(dir: &Path, files: &[ExportedFile]) -> Result<PathBuf> {
    let mut main = None;
    for f in files {
        let path = dir.join(&f.path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }
        std::fs::write(&path, &f.data).with_context(|| format!("writing {}", path.display()))?;
        main = Some(path);
    }
    main.context("nothing to export")
}

/// A game file made from openFormats files.
#[derive(Debug)]
pub struct Imported {
    /// The new game file (RSC7); `None` when the files are the game file's.
    pub file: Option<Vec<u8>>,
    /// What was taken over and what was kept, for people.
    pub notes: Vec<String>,
}

/// Options for [`import_with`].
#[derive(Debug, Clone, Copy, Default)]
pub struct ImportOptions {
    /// Write the meshes anew even when they are the game file's.
    pub always_rebuild_meshes: bool,
}

/// Imports the openFormats file at `main` onto the game file `template`
/// (read from an entry with these page flags; `name` its file name).
pub fn import(template: &Resource, flags: (u32, u32), name: &str, main: &Path) -> Result<Imported> {
    let dir = main.parent().unwrap_or(Path::new(".")).to_path_buf();
    let src = move |p: &str| -> Result<Vec<u8>, ResourceError> {
        let path = dir.join(p);
        std::fs::read(&path).map_err(|e| ResourceError::Format(format!("{}: {e}", path.display())))
    };
    let file = main.file_name().context("no file name")?.to_string_lossy().into_owned();
    import_with(template, flags, name, &src, &file, ImportOptions::default())
}

/// Like [`import`], reading the files through `src` (`main`: the path of the
/// main file for it).
pub fn import_with(
    template: &Resource,
    flags: (u32, u32),
    name: &str,
    src: Source,
    main: &str,
    options: ImportOptions,
) -> Result<Imported> {
    let kind = Kind::of_game_file(name).with_context(|| format!("{name} has no openFormats counterpart"))?;
    let ext = main.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    if ext != kind.open_ext() {
        bail!("a .{} file goes onto a .{}, not onto {name}", ext, game_ext(&ext).unwrap_or("?"));
    }
    match kind {
        Kind::Drawable => {
            let d = of::parse_odr(src, main)?;
            import_drawable(template, of::read_ydr(template, stem(name))?, &d, options, Vec::new())
        }
        Kind::Fragment => {
            let f = of::parse_oft(src, main)?;
            let t = of::read_yft(template, stem(name))?;
            let mut notes = Vec::new();
            if !t.children.is_empty() || !f.children.is_empty() {
                notes.push(format!(
                    "the fragment's {} parts (wheels, …) and its physics are kept from the game file",
                    t.children.len()
                ));
            }
            import_drawable(template, t.drawable, &f.drawable, options, notes)
        }
        Kind::Textures => import_textures(template, flags, &of::parse_otd(src, main)?),
        Kind::Dictionary => import_dictionary(template, &of::parse_odd(src, main)?, options),
    }
}

/// The game file extension an openFormats extension belongs to.
pub fn game_ext(open_ext: &str) -> Option<&'static str> {
    Some(match open_ext.to_ascii_lowercase().as_str() {
        "odr" => "ydr",
        "oft" => "yft",
        "odd" => "ydd",
        "otd" => "ytd",
        _ => return None,
    })
}

fn import_textures(template: &Resource, flags: (u32, u32), textures: &[of::OfTexture]) -> Result<Imported> {
    use rage_formats::ytd_write::{Edit, apply};
    let dict = rage_formats::ytd::parse(template)?;
    let mut edits = Vec::new();
    let mut notes = Vec::new();
    for t in textures {
        let mut t = t.texture.clone();
        match dict.textures.iter().find(|o| of::same_texture_name(&o.name, &t.name)) {
            Some(old) if same_texture(old, &t) => continue,
            Some(old) => t.name = old.name.clone(),
            None => notes.push(format!("added {}", t.name)),
        }
        edits.push(Edit::Set(t));
    }
    for old in &dict.textures {
        if !textures.iter().any(|t| of::same_texture_name(&old.name, &t.texture.name)) {
            notes.push(format!("removed {}", old.name));
            edits.push(Edit::Remove(old.name.clone()));
        }
    }
    if edits.is_empty() {
        return Ok(Imported { file: None, notes: vec!["the textures are the game file's".into()] });
    }
    let changed = edits.len();
    let r = apply(template, flags.0, flags.1, &dict, &edits)?;
    notes.insert(0, format!("{changed} texture change(s)"));
    Ok(Imported { file: Some(r.file), notes })
}

fn same_texture(a: &Texture, b: &Texture) -> bool {
    (a.width, a.height, a.depth, a.levels, a.format, a.dimension)
        == (b.width, b.height, b.depth, b.levels, b.format, b.dimension)
        && a.data == b.data
}

fn skeleton(s: &of::OfSkeleton) -> Skeleton {
    Skeleton {
        bones: s
            .bones
            .iter()
            .map(|b| Bone {
                name: b.name.clone(),
                tag: b.tag,
                parent: b.parent,
                translation: b.translation,
                rotation: b.rotation,
                scale: b.scale,
            })
            .collect(),
    }
}

/// Whether two values read from text and from the game are the same (the
/// text keeps seven significant digits).
fn close(a: f32, b: f32) -> bool {
    a == b || (a - b).abs() <= 1e-5 + 1e-5 * a.abs().max(b.abs()) || (a.is_nan() && b.is_nan())
}

/// The game file's shader `s` (the files' shader `i`): the same index when the names agree.
fn shader_index(tpl: &OfDrawable, i: usize, s: &of::OfShader) -> Result<usize> {
    match tpl.shaders.get(i) {
        Some(t) if t.name.eq_ignore_ascii_case(&s.name) => Ok(i),
        _ => tpl.shaders.iter().position(|t| t.name.eq_ignore_ascii_case(&s.name)).with_context(|| {
            format!("shader {i} ({}.sps) is not one of the model's shaders; its shaders cannot be changed", s.name)
        }),
    }
}

fn same_param_value(a: &of::OfValue, b: &of::OfValue) -> bool {
    match (a, b) {
        (of::OfValue::Texture(a), of::OfValue::Texture(b)) => a.eq_ignore_ascii_case(b),
        (of::OfValue::Floats(a), of::OfValue::Floats(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| close(*x, *y))
        }
        _ => false,
    }
}

fn shader_params_differ(s: &of::OfShader, t: &of::OfShader) -> bool {
    s.params.len() != t.params.len()
        || s.params
            .iter()
            .any(|(n, v)| !t.params.iter().any(|(tn, tv)| tn.eq_ignore_ascii_case(n) && same_param_value(v, tv)))
}

/// Shaders: the files' shader i is the game file's shader of that name,
/// the same index when the names agree.
fn map_shaders(tpl: &OfDrawable, d: &OfDrawable, notes: &mut Vec<String>) -> Result<Vec<u16>> {
    let mut shader_map = Vec::new();
    for (i, s) in d.shaders.iter().enumerate() {
        let index = shader_index(tpl, i, s)?;
        if shader_params_differ(s, &tpl.shaders[index]) {
            notes.push(format!("shader {i} ({}): changed parameters are not imported, the model's stay", s.name));
        }
        shader_map.push(index as u16);
    }
    Ok(shader_map)
}

/// A bone of the files' skeleton → the game file's (by tag, else name).
fn map_bone(file_skel: Option<&of::OfSkeleton>, tpl_skel: Option<&of::OfSkeleton>, i: usize) -> Option<usize> {
    let (Some(fs), Some(ts)) = (file_skel, tpl_skel) else {
        // Without the files' skeleton the numbers are the game file's; without
        // the game file's (clothing uses the ped's) they cannot be checked.
        return tpl_skel.map_or(Some(i), |ts| (i < ts.bones.len()).then_some(i));
    };
    let b = fs.bones.get(i)?;
    ts.bones
        .iter()
        .position(|t| t.tag == b.tag && t.name.eq_ignore_ascii_case(&b.name))
        .or_else(|| ts.bones.iter().position(|t| t.tag == b.tag))
        .or_else(|| ts.bones.iter().position(|t| t.name.eq_ignore_ascii_case(&b.name)))
}

/// Embedded textures: the changed and new ones, renamed to the game file's spelling.
fn changed_textures(tpl: &OfDrawable, d: &OfDrawable, notes: &mut Vec<String>) -> Vec<Texture> {
    let mut changed = Vec::new();
    for t in &d.textures {
        let mut t = t.texture.clone();
        match tpl.textures.iter().find(|o| of::same_texture_name(&o.texture.name, &t.name)) {
            Some(o) if same_texture(&o.texture, &t) => continue,
            Some(o) => t.name = o.texture.name.clone(),
            None => notes.push(format!("embedded texture {} added (no shader of the model uses it yet)", t.name)),
        }
        changed.push(t);
    }
    for o in &tpl.textures {
        if !d.textures.iter().any(|t| of::same_texture_name(&o.texture.name, &t.texture.name)) {
            notes.push(format!("embedded texture {} is kept (shaders use textures by name)", o.texture.name));
        }
    }
    changed
}

fn note_skeleton_kept(file_skel: Option<&of::OfSkeleton>, tpl_skel: Option<&of::OfSkeleton>, notes: &mut Vec<String>) {
    if let (Some(a), Some(b)) = (file_skel, tpl_skel)
        && (a.bones.len() != b.bones.len()
            || a.bones.iter().zip(&b.bones).any(|(x, y)| x.tag != y.tag || x.name != y.name))
    {
        notes.push(format!("the skeleton is kept from the game file ({} bones)", b.bones.len()));
    }
}

/// What importing changes about one drawable of the game file.
struct DrawableChange {
    place: Place,
    /// Its meshes, when they differ from the game file's.
    meshes: Option<PlaceMeshes>,
    /// Embedded textures that are new or differ.
    textures: Vec<Texture>,
}

/// What importing `d` onto the drawable `tpl` at `place` changes.
fn drawable_change(
    template: &Resource,
    place: Place,
    tpl: &OfDrawable,
    d: &OfDrawable,
    options: ImportOptions,
    notes: &mut Vec<String>,
) -> Result<DrawableChange> {
    let shader_map = map_shaders(tpl, d, notes)?;
    let (file_skel, tpl_skel) = (d.skeleton.as_ref(), tpl.skeleton.as_ref());
    note_skeleton_kept(file_skel, tpl_skel, notes);
    let bone_map = |i: usize| map_bone(file_skel, tpl_skel, i);
    let meshes = (options.always_rebuild_meshes || !same_levels(d, tpl))
        .then(|| place_meshes(template, place, tpl, d, &shader_map, &bone_map, notes))
        .transpose()?;
    Ok(DrawableChange { place, meshes, textures: changed_textures(tpl, d, notes) })
}

/// The game file with the changes written, `None` when there are none.
fn write_changes(template: &Resource, changes: &[DrawableChange], notes: &mut Vec<String>) -> Result<Option<Vec<u8>>> {
    let mut file = None;
    if changes.iter().any(|c| c.meshes.is_some()) {
        file = Some(write_places(template, changes, notes)?);
    }
    let textures: Vec<(Place, &[Texture])> =
        changes.iter().filter(|c| !c.textures.is_empty()).map(|c| (c.place, c.textures.as_slice())).collect();
    if !textures.is_empty() {
        let names: Vec<&str> = textures.iter().flat_map(|(_, t)| t.iter().map(|t| t.name.as_str())).collect();
        notes.push(format!("embedded textures replaced: {}", names.join(", ")));
        let rebuilt = file.as_deref().map(Resource::from_rsc7).transpose()?;
        file = Some(ydr_write::replace_embedded_textures_at(rebuilt.as_ref().unwrap_or(template), &textures)?);
    }
    Ok(file)
}

fn import_drawable(
    template: &Resource,
    tpl: OfDrawable,
    d: &OfDrawable,
    options: ImportOptions,
    mut notes: Vec<String>,
) -> Result<Imported> {
    let change = drawable_change(template, Place::Main, &tpl, d, options, &mut notes)?;
    if change.meshes.is_none() {
        notes.push("the meshes are the game file's; they stay as they are".into());
    }
    let file = write_changes(template, &[change], &mut notes)?;
    if file.is_none() {
        notes.push("nothing differs from the game file".into());
    }
    Ok(Imported { file, notes })
}

#[cfg(test)]
mod tests;
