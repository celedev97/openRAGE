//! Replacing, adding and removing textures of a dictionary inside the game.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use rage_crypto::GtaVKeys;
use rage_formats::ytd_write::{self, Edit, EditResult};
use rage_rpf::EntryKind;
use rage_rpf::vfs::Node;

use crate::install::{Op, apply_at};

/// Applies texture edits to the `.ytd` (GTA IV: `.wtd`) at `vpath` (as the
/// game sees it, i.e. including mods) and writes the result into the mods
/// folder (GTA IV: the update folder or, when chosen, the game files).
pub fn edit_textures(
    game_dir: &Path,
    keys: Option<Arc<GtaVKeys>>,
    vpath: &str,
    edits: &[Edit],
) -> Result<(EditResult, PathBuf)> {
    let result = edited_file(game_dir, keys.clone(), vpath, edits)?;
    let applied = apply_at(game_dir, keys, vpath, Op::Set(result.file.clone()), &describe(vpath, edits))?;
    Ok((result, applied.path))
}

/// The dictionary at `vpath` with `edits` applied, as a resource file; nothing is written.
pub fn edited_file(game_dir: &Path, keys: Option<Arc<GtaVKeys>>, vpath: &str, edits: &[Edit]) -> Result<EditResult> {
    let (node, _) = rage_mods::resolve(game_dir, vpath, keys)?;
    edit_node(node, vpath, edits)
}

fn edit_node(node: Node, vpath: &str, edits: &[Edit]) -> Result<EditResult> {
    match node {
        Node::Rpf8File(rpf, i) => edit_rdr2_packed(rpf, i, vpath, edits),
        Node::PlainFile(path) => {
            edit_rdr2_replaced(&path, edits).and_then(|r| r.with_context(|| not_in_archive(vpath)))
        }
        Node::Gta4File(archive, id) => edit_gta4(archive, id, vpath, edits),
        Node::ArchiveFile(rpf, id) => edit_gta5(rpf, id, vpath, edits),
        _ => bail!(not_in_archive(vpath)),
    }
}

fn not_in_archive(vpath: &str) -> String {
    format!("{vpath} is not a file inside an archive")
}

/// The result of rewriting an RDR2 dictionary: `file` is its RSC8 header
/// (with the sizes of the new pages) followed by the pages.
fn rdr2_result(mut file: Vec<u8>, edit: ytd_write::Rdr2Edit) -> EditResult {
    file.truncate(16);
    let flags = u64::from_le_bytes(file[8..16].try_into().expect("8 bytes"));
    let size = |len: usize, old: u64| (len as u64 & 0xFFFF_FFF0) | (old & 0xF);
    let flags = size(edit.resource.system.len(), flags) | size(edit.resource.graphics.len(), flags >> 32) << 32;
    file[8..16].copy_from_slice(&flags.to_le_bytes());
    file.extend(&edit.resource.system);
    file.extend(&edit.resource.graphics);
    EditResult { file, in_place: edit.in_place, replaced: edit.replaced, added: edit.added, removed: edit.removed }
}

fn rdr2_rewrite(res: &rage_resource::Resource, edits: &[Edit]) -> Result<ytd_write::Rdr2Edit> {
    let dict = rage_formats::ytd::parse_rdr2(res).context("reading the texture dictionary")?;
    Ok(ytd_write::edit_rdr2(res, &dict, edits)?)
}

/// RDR2: replacements, additions and removals, written into the game's padded layout.
fn edit_rdr2_packed(rpf: Arc<rage_rpf::Rpf8>, i: usize, vpath: &str, edits: &[Edit]) -> Result<EditResult> {
    let entry = rpf.entries().and_then(|e| e.get(i)).with_context(|| format!("{vpath} not found"))?.clone();
    let res = rpf.read_resource(&entry)?;
    let changed = rdr2_rewrite(&res, edits)?;
    let file = rpf.resource_file(&entry)?;
    Ok(rdr2_result(file, changed))
}

/// RDR2: a dictionary already replaced in lml/replace (an RSC8 file); `None`
/// when `path` is not one.
fn edit_rdr2_replaced(path: &Path, edits: &[Edit]) -> Result<Option<EditResult>> {
    let Some(res) = std::fs::read(path).ok().as_deref().and_then(rage_rpf::rpf8::parse_resource_file) else {
        return Ok(None);
    };
    let changed = rdr2_rewrite(&res, edits)?;
    let file = std::fs::read(path)?;
    Ok(Some(rdr2_result(file, changed)))
}

/// GTA IV (.wtd): an RSC5 resource inside an image archive.
fn edit_gta4(
    archive: Arc<rage_rpf::Gta4Archive>,
    id: rage_rpf::Gta4EntryId,
    vpath: &str,
    edits: &[Edit],
) -> Result<EditResult> {
    let raw = archive.read(id)?;
    let (kind, flags) = rage_resource::rsc5_header(&raw).with_context(|| format!("{vpath} is not a resource"))?;
    let res = rage_resource::Resource::from_rsc5(&raw)?;
    if !is_gta4_model(vpath) {
        let dict = rage_formats::ytd::parse_gta4(&res).context("reading the texture dictionary")?;
        return Ok(rage_formats::wtd_write::apply(&res, kind, flags, &dict, edits)?);
    }
    // A model (.wdr) with its own textures.
    let embedded = rage_formats::wdr::embedded_textures(&res, rage_resource::Resource::ROOT)
        .with_context(|| format!("{vpath} has no textures of its own"))?;
    let dict = rage_formats::ytd::parse_gta4_at(&res, embedded.root).context("reading the model's textures")?;
    Ok(rage_formats::wtd_write::apply_embedded(&res, kind, flags, embedded.root, &embedded.in_use, &dict, edits)?)
}

fn edit_gta5(rpf: Arc<rage_rpf::Rpf7>, id: rage_rpf::EntryId, vpath: &str, edits: &[Edit]) -> Result<EditResult> {
    let EntryKind::Resource { system_flags, graphics_flags, .. } = rpf.entry(id).kind else {
        bail!("{vpath} is not a resource")
    };
    let res = rpf.read_resource(id)?;
    let Some(ext) = gta5_model_ext(vpath) else {
        let dict = rage_formats::ytd::parse(&res).context("reading the texture dictionary")?;
        return Ok(ytd_write::apply(&res, system_flags, graphics_flags, &dict, edits)?);
    };
    // A model (.ydr, .yft, .ydd) with textures of its own.
    let (enhanced, dicts) = rage_formats::drawable::embedded_texture_dicts(&res, ext)?;
    if dicts.is_empty() {
        bail!("{vpath} has no textures of its own");
    }
    Ok(rage_formats::model_textures::apply(&res, system_flags, graphics_flags, enhanced, &dicts, edits)?)
}

/// The textures of a GTA VI dictionary (`.#td`).
pub fn gta6_dictionary(rpf: &rage_rpf::Rpf9, index: usize) -> Result<rage_formats::ytd::TextureDictionary> {
    let (system, graphics) = crate::rpf9::resource(rpf, index)?;
    Ok(rage_formats::td6::parse(&system, &graphics)?)
}

/// The extension of a GTA V model (`ydr`, `yft`, `ydd`) named by `vpath`.
pub fn gta5_model_ext(vpath: &str) -> Option<&str> {
    let ext = vpath.rsplit('.').next()?;
    ["ydr", "yft", "ydd"].into_iter().find(|e| ext.eq_ignore_ascii_case(e))
}

/// Whether `vpath` names a model that can carry textures of its own
/// (GTA IV `.wdr`; GTA V `.ydr`, `.yft`, `.ydd`).
pub fn is_model(vpath: &str) -> bool {
    is_gta4_model(vpath) || gta5_model_ext(vpath).is_some()
}

/// The textures a GTA V model carries, all its texture lists together (each
/// name once).
pub fn gta5_model_textures(res: &rage_resource::Resource, vpath: &str) -> Option<rage_formats::ytd::TextureDictionary> {
    let (enhanced, dicts) = rage_formats::drawable::embedded_texture_dicts(res, gta5_model_ext(vpath)?).ok()?;
    let mut merged: Option<rage_formats::ytd::TextureDictionary> = None;
    for d in dicts {
        let Ok(dict) = rage_formats::ytd::parse_at(res, d, enhanced) else { continue };
        match &mut merged {
            None => merged = Some(dict),
            Some(m) => {
                for (t, s) in dict.textures.into_iter().zip(dict.stored) {
                    if !m.textures.iter().any(|x| x.name.eq_ignore_ascii_case(&t.name)) {
                        m.textures.push(t);
                        m.stored.push(s);
                    }
                }
                m.errors.extend(dict.errors);
            }
        }
    }
    merged
}

/// Whether `vpath` names a GTA IV drawable (`.wdr`), whose textures live inside it.
pub fn is_gta4_model(vpath: &str) -> bool {
    vpath.to_ascii_lowercase().ends_with(".wdr")
}

/// The textures embedded in a GTA IV drawable (`.wdr`), if it has any.
pub fn gta4_model_textures(res: &rage_resource::Resource) -> Option<rage_formats::ytd::TextureDictionary> {
    let embedded = rage_formats::wdr::embedded_textures(res, rage_resource::Resource::ROOT)?;
    rage_formats::ytd::parse_gta4_at(res, embedded.root).ok()
}

/// Journal text for a set of texture edits.
fn describe(vpath: &str, edits: &[Edit]) -> String {
    let name = vpath.rsplit('/').next().unwrap_or(vpath);
    match edits {
        [Edit::Set(t)] => format!("Put texture {} into {name}", t.name),
        [Edit::Remove(n)] => format!("Removed texture {n} from {name}"),
        _ => format!("Changed {} textures in {name}", edits.len()),
    }
}

/// Reads a DDS file as a texture to put into a dictionary under `name`.
pub fn texture_from_dds(name: &str, path: &Path) -> Result<rage_formats::texture::Texture> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    rage_formats::dds::from_dds(name, &bytes).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))
}

/// How a picture becomes a texture ([`texture_from_file`]); what is not set
/// follows the texture it replaces, or the picture itself.
#[derive(Debug, Clone, Default)]
pub struct ImportOptions {
    /// The storage format; by default the one of the texture being replaced
    /// (BC1 or BC3 for a new texture, by its transparency).
    pub codec: Option<rage_formats::texture::encode::Codec>,
    /// The size to resize to; by default the picture's own.
    pub size: Option<ImportSize>,
    /// Mip levels; by default the whole chain.
    pub levels: Option<u32>,
    /// Colour (sRGB) or data texture; by default as the texture being replaced (new ones: data).
    pub srgb: Option<bool>,
}

/// The size a picture is resized to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportSize {
    Pixels(u32, u32),
    /// The size of the texture being replaced.
    Same,
}

impl ImportSize {
    /// `256x128`, or `same` for the size of the texture being replaced.
    pub fn parse(text: &str) -> Option<Self> {
        if text.eq_ignore_ascii_case("same") {
            return Some(Self::Same);
        }
        let (w, h) = text.split_once(['x', 'X'])?;
        Some(Self::Pixels(w.trim().parse().ok()?, h.trim().parse().ok()?))
    }
}

/// The texture named `name` of the dictionary (or model) at `vpath`, as the
/// game sees it; `None` if there is none or the dictionary cannot be read.
pub fn existing_texture(
    game_dir: &Path,
    keys: Option<Arc<GtaVKeys>>,
    vpath: &str,
    name: &str,
) -> Option<rage_formats::texture::Texture> {
    let (node, _) = rage_mods::resolve(game_dir, vpath, keys).ok()?;
    let dict = dictionary_of(node, vpath)?;
    dict.textures.into_iter().find(|t| t.name.eq_ignore_ascii_case(name))
}

fn dictionary_of(node: Node, vpath: &str) -> Option<rage_formats::ytd::TextureDictionary> {
    match node {
        Node::Rpf8File(rpf, i) => rpf8_dictionary(&rpf, i),
        Node::PlainFile(path) => plain_dictionary(&path),
        Node::Gta4File(archive, id) => {
            gta4_dictionary(&rage_resource::Resource::from_rsc5(&archive.read(id).ok()?).ok()?, vpath)
        }
        Node::ArchiveFile(rpf, id) => gta5_dictionary(&rpf.read_resource(id).ok()?, vpath),
        _ => None,
    }
}

fn rpf8_dictionary(rpf: &rage_rpf::rpf8::Rpf8, index: usize) -> Option<rage_formats::ytd::TextureDictionary> {
    rdr2_dictionary(&rpf.read_resource(rpf.entries()?.get(index)?).ok()?)
}

fn plain_dictionary(path: &Path) -> Option<rage_formats::ytd::TextureDictionary> {
    rdr2_dictionary(&rage_rpf::rpf8::parse_resource_file(&std::fs::read(path).ok()?)?)
}

fn rdr2_dictionary(res: &rage_resource::Resource) -> Option<rage_formats::ytd::TextureDictionary> {
    rage_formats::ytd::parse_rdr2(res).ok()
}

fn gta4_dictionary(res: &rage_resource::Resource, vpath: &str) -> Option<rage_formats::ytd::TextureDictionary> {
    if is_gta4_model(vpath) { gta4_model_textures(res) } else { rage_formats::ytd::parse_gta4(res).ok() }
}

fn gta5_dictionary(res: &rage_resource::Resource, vpath: &str) -> Option<rage_formats::ytd::TextureDictionary> {
    if gta5_model_ext(vpath).is_some() { gta5_model_textures(res, vpath) } else { rage_formats::ytd::parse(res).ok() }
}

/// A texture for the dictionary under `name` from a picture file (PNG, JPEG,
/// TGA, BMP, GIF, WebP) or a DDS file (taken as it is, `options` do not
/// apply). `existing` is the texture of that name the dictionary has, if any.
pub fn texture_from_file(
    name: &str,
    path: &Path,
    options: &ImportOptions,
    existing: Option<&rage_formats::texture::Texture>,
) -> Result<rage_formats::texture::Texture> {
    use rage_formats::texture::encode::{Codec, EncodeOptions, texture_from_pixels};
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("dds")) {
        return texture_from_dds(name, path);
    }
    let picture = image::open(path).with_context(|| format!("reading {}", path.display()))?.to_rgba8();
    let size = match options.size {
        None => None,
        Some(ImportSize::Pixels(w, h)) => Some((w, h)),
        Some(ImportSize::Same) => Some(
            existing.map(|t| (t.width, t.height)).context("--size same: the dictionary has no texture of that name")?,
        ),
    };
    let codec = options.codec.or_else(|| existing.and_then(|t| Codec::for_format(t.format))).unwrap_or(Codec::Auto);
    let encode = EncodeOptions {
        codec,
        srgb: options.srgb.unwrap_or_else(|| existing.is_some_and(|t| t.format.is_srgb())),
        size,
        levels: options.levels,
        usage: 0,
    };
    let mut texture = texture_from_pixels(name, picture.width(), picture.height(), picture.as_raw(), &encode)
        .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
    if let Some(old) = existing {
        texture.usage = old.usage;
    }
    Ok(texture)
}

/// Whether a model edit failed only because the model's pages have no room.
fn no_room(e: &rage_resource::ResourceError) -> bool {
    let msg = e.to_string();
    msg.contains("does not fit") || msg.contains("no room") || msg.contains("pages")
}

/// What the in-memory check of a GTA V model's textures found
/// (`openrage verify --textures --rebuild`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelCheck {
    /// The model has no textures of its own.
    NoTextures,
    /// A texture of the model cannot be read, so it cannot be changed either.
    Unreadable(String),
    /// Every edit read back as expected; `grown` tells whether a texture of
    /// twice the size fitted into appended pages.
    Ok { grown: bool },
}

/// A comparable summary of a model's drawables: per drawable its meshes
/// (vertex and index counts, shader), shaders and bone count.
fn model_signature(res: &rage_resource::Resource, ext: &str) -> Result<Vec<String>> {
    use rage_formats::drawable::{self, Drawable};
    let drawables: Vec<Drawable> = match ext {
        "ydr" => vec![drawable::parse_ydr(res)?],
        "yft" => {
            let f = drawable::parse_fragment(res)?;
            std::iter::once(f.drawable).chain(f.children.into_iter().map(|c| c.drawable)).collect()
        }
        _ => drawable::parse_ydd(res)?.into_iter().map(|(_, d)| d).collect(),
    };
    Ok(drawables
        .iter()
        .map(|d| {
            let meshes: Vec<String> =
                d.meshes.iter().map(|m| format!("{}/{}/{}", m.positions.len(), m.indices.len(), m.shader)).collect();
            let shaders: Vec<String> =
                d.shaders.iter().map(|s| format!("{:08x}:{}", s.name_hash, s.textures.join(","))).collect();
            let bones = d.skeleton.as_ref().map_or(0, |s| s.bones.len());
            format!("{} | {} | {bones}", meshes.join(" "), shaders.join(" "))
        })
        .collect())
}

type TextureKey = (String, u32, u32, u32, u32, Vec<u8>);

fn texture_key(t: &rage_formats::texture::Texture) -> TextureKey {
    (t.name.to_ascii_lowercase(), t.width, t.height, t.levels, t.format.0, t.data.clone())
}

/// Whether the textures of `dict` are, in any order, exactly `expect`.
fn textures_match(mut expect: Vec<TextureKey>, dict: &rage_formats::ytd::TextureDictionary) -> bool {
    let mut got: Vec<_> = dict.textures.iter().map(texture_key).collect();
    expect.sort();
    got.sort();
    expect == got
}

/// The model under check, with what is needed to write and read it back.
struct ModelCheckCtx<'a> {
    res: &'a rage_resource::Resource,
    vpath: &'a str,
    ext: String,
    system_flags: u32,
    graphics_flags: u32,
    enhanced: bool,
    dicts: Vec<u64>,
    signature: Vec<String>,
}

impl<'a> ModelCheckCtx<'a> {
    /// The check of `vpath` and its textures as they are; `Err(verdict)` when there is nothing more to check.
    fn open(
        res: &'a rage_resource::Resource,
        vpath: &'a str,
        flags: (u32, u32),
    ) -> Result<std::result::Result<(Self, rage_formats::ytd::TextureDictionary), ModelCheck>> {
        let Some(ext) = gta5_model_ext(vpath).map(str::to_ascii_lowercase) else {
            return Ok(Err(ModelCheck::NoTextures));
        };
        let (enhanced, dicts) = rage_formats::drawable::embedded_texture_dicts(res, &ext)?;
        let Some(before) = gta5_model_textures(res, vpath).filter(|d| !dicts.is_empty() && !d.textures.is_empty())
        else {
            return Ok(Err(ModelCheck::NoTextures));
        };
        if let Some(e) = before.errors.first() {
            return Ok(Err(ModelCheck::Unreadable(e.clone())));
        }
        let signature = model_signature(res, &ext)?;
        let (system_flags, graphics_flags) = flags;
        Ok(Ok((Self { res, vpath, ext, system_flags, graphics_flags, enhanced, dicts, signature }, before)))
    }

    fn apply(&self, edits: &[Edit]) -> Result<EditResult, rage_resource::ResourceError> {
        rage_formats::model_textures::apply(
            self.res,
            self.system_flags,
            self.graphics_flags,
            self.enhanced,
            &self.dicts,
            edits,
        )
    }

    fn read_back(&self, file: &[u8]) -> Result<rage_formats::ytd::TextureDictionary> {
        let back = rage_resource::Resource::from_rsc7(file)?;
        let dict = gta5_model_textures(&back, self.vpath).context("textures gone")?;
        if model_signature(&back, &self.ext)? != self.signature {
            bail!("meshes, shaders or bones changed");
        }
        Ok(dict)
    }

    /// A texture written over with itself: nothing changes.
    fn check_same(&self, first: &rage_formats::texture::Texture) -> Result<()> {
        let same = self.apply(&[Edit::Set(first.clone())])?;
        let back = rage_resource::Resource::from_rsc7(&same.file)?;
        if !same.in_place || back.system != self.res.system || back.graphics != self.res.graphics {
            bail!("writing a texture over itself changed the resource");
        }
        Ok(())
    }

    /// A texture of twice the size, into appended pages if they allow it;
    /// whether they did.
    fn check_grown(&self, before: &rage_formats::ytd::TextureDictionary) -> Result<bool> {
        use rage_formats::texture::Texture;
        let first = &before.textures[0];
        let mut big = Texture { width: first.width * 2, height: first.height * 2, ..first.clone() };
        let size = big.expected_size().context("unsupported format")?;
        big.data = (0..size).map(|i| (i * 7 % 251) as u8).collect();
        match self.apply(&[Edit::Set(big.clone())]) {
            Ok(r) => {
                let dict = self.read_back(&r.file)?;
                let mut expect: Vec<_> = before.textures.iter().map(texture_key).collect();
                expect[0] = texture_key(&Texture { name: first.name.clone(), ..big });
                if !textures_match(expect, &dict) {
                    bail!("the grown texture or another texture reads back wrong");
                }
                Ok(true)
            }
            Err(e) if no_room(&e) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    /// A new texture (models with one texture list).
    fn check_added(&self, before: &rage_formats::ytd::TextureDictionary) -> Result<()> {
        use rage_formats::texture::Texture;
        let first = &before.textures[0];
        let mut extra = Texture { name: "openrage_check".into(), width: 8, height: 8, levels: 1, ..first.clone() };
        extra.data = vec![0x5A; extra.expected_size().context("unsupported format")?];
        let added = match self.apply(&[Edit::Set(extra.clone())]) {
            Ok(r) => r,
            Err(e) if no_room(&e) => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        let dict = self.read_back(&added.file)?;
        let mut expect: Vec<_> = before.textures.iter().map(texture_key).collect();
        expect.push(texture_key(&extra));
        if !textures_match(expect, &dict) {
            bail!("an added texture or another texture reads back wrong");
        }
        Ok(())
    }
}

/// Checks the model texture writer on one GTA V model, in memory: a texture
/// written over with itself must leave the resource byte for byte; a texture
/// twice the size (when the pages allow it) and, for models with one texture
/// list, an added texture must read back with every other texture, mesh,
/// shader and bone unchanged.
pub fn check_model_textures(
    res: &rage_resource::Resource,
    vpath: &str,
    system_flags: u32,
    graphics_flags: u32,
) -> Result<ModelCheck> {
    let (ctx, before) = match ModelCheckCtx::open(res, vpath, (system_flags, graphics_flags))? {
        Ok(opened) => opened,
        Err(verdict) => return Ok(verdict),
    };
    ctx.check_same(&before.textures[0])?;
    let grown = ctx.check_grown(&before)?;
    if ctx.dicts.len() == 1 {
        ctx.check_added(&before)?;
    }
    Ok(ModelCheck::Ok { grown })
}

#[cfg(test)]
mod tests;
