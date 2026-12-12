//! Previews that show a picture: a texture of an open dictionary, and texture dictionaries in archives.

use super::{PreviewSource, preview_source, resolve_job_source, texture_dict_preview, texture_image, texture_info};
use crate::*;

type Shown = (Meta, String, Option<Rgba>);

/// A texture of an opened dictionary: its facts and its picture, if it can be decoded.
pub(super) fn texture_preview(dict: &rage_formats::ytd::TextureDictionary, idx: usize) -> Shown {
    match dict.textures.get(idx) {
        Some(t) => {
            let image = texture_image(t);
            let mut meta = texture_info(t);
            if image.is_none() {
                meta.push(note("No preview decoder for this format (DDS export works)."));
            }
            (meta, String::new(), image)
        }
        None => (Meta::new(), String::new(), None),
    }
}

/// Whether an entry of a GTA VI archive is a texture dictionary.
fn rpf9_texture_dict(rpf: &rage_rpf::Rpf9, i: usize) -> bool {
    let name = rpf.loaded().and_then(|entries| Some(rpf.entry_name(entries.get(i)?)));
    name.is_some_and(|name| browser::is_texture_dict(&name))
}

/// Whether an entry of a GTA VI archive has a name that ends with `extension` (lower case, with the dot).
fn rpf9_has_extension(rpf: &rage_rpf::Rpf9, i: usize, extension: &str) -> bool {
    let name = rpf.loaded().and_then(|entries| Some(rpf.entry_name(entries.get(i)?)));
    name.is_some_and(|name| name.to_ascii_lowercase().ends_with(extension))
}

/// A GTA VI mask tile (`.#msk`): its size, its values, and a picture of them.
fn mask_preview(data: Result<Vec<u8>, String>) -> Shown {
    let mask = data.and_then(|d| rage_formats::msk::parse(&d).map_err(|e| e.to_string()));
    match mask {
        Ok(mask) => {
            let mut meta = vec![
                kv("Format", "Mask tile (GTA VI)"),
                kv("Cells", format!("{} × {}", mask.width, mask.height)),
                kv("Cells with a value", mask.stored()),
            ];
            let Some((low, high)) = mask.range() else {
                meta.push(note("This tile has no values."));
                return (meta, String::new(), None);
            };
            meta.push(kv("Values", format!("{low} to {high}")));
            meta.push(note(
                "The picture has north up: the brighter, the higher the value. What the values mean is not known.",
            ));
            (meta, String::new(), Some(mask.to_rgba()))
        }
        Err(e) => (vec![kv("Error", e)], String::new(), None),
    }
}

/// A GTA VI height map tile: where it is, its heights, and its highest ground as a picture.
fn height_map_preview(data: Result<Vec<u8>, String>) -> Shown {
    let map = data.and_then(|d| rage_formats::hmap::parse(&d).map_err(|e| e.to_string()));
    match map {
        Ok(map) => {
            let mut meta = vec![
                kv("Format", "Height map tile (GTA VI)"),
                kv("Tile", &map.name),
                kv("Cells", format!("{} × {}", map.width, map.height)),
                kv("From", format!("{}, {}", map.min[0], map.min[1])),
                kv("To", format!("{}, {}", map.max[0], map.max[1])),
            ];
            if let Some((low, high)) = map.range() {
                meta.push(kv("Ground", format!("{low:.1} to {high:.1}")));
            }
            meta.push(note("The picture shows the highest ground of each cell, north up: the brighter, the higher."));
            (meta, String::new(), Some(map.to_rgba()))
        }
        Err(e) => (vec![kv("Error", e)], String::new(), None),
    }
}

/// A dictionary's first texture, or the error that kept it from being read.
fn dict_or_error(dict: Result<rage_formats::ytd::TextureDictionary, String>) -> Shown {
    match dict {
        Ok(dict) => texture_dict_preview(&dict),
        Err(e) => (vec![kv("Error", e)], String::new(), None),
    }
}

/// The facts and the effects of a Red Dead Redemption 2 particle file.
fn particle_preview(res: Result<rage_resource::Resource, String>) -> Shown {
    let model = res.and_then(|r| rage_formats::ypt_model::parse(&r).map_err(|e| e.to_string()));
    match model {
        Ok(m) => {
            let meta = vec![
                kv("Asset", &m.name),
                kv("Effects", m.effects.len()),
                kv("Emitter rules", m.emitters.len()),
                kv("Particle rules", m.particles.len()),
                note("Right-click → Edit as text to change values, names and copies."),
            ];
            let text: String = m
                .effects
                .iter()
                .map(|e| {
                    let rules: Vec<String> =
                        e.events.iter().filter_map(|ev| ev.particle.map(|i| m.particles[i].name.clone())).collect();
                    format!("{}: {}\n", e.name, rules.join(", "))
                })
                .collect();
            (meta, text, None)
        }
        Err(e) => (vec![kv("Error", e)], String::new(), None),
    }
}

/// The preview of a texture dictionary in an archive; any other source is handed back.
pub(super) fn dictionary_preview(source: PreviewSource) -> Result<Shown, PreviewSource> {
    match source {
        PreviewSource::Rpf9(rpf, i) if rpf9_texture_dict(&rpf, i) => {
            Ok(dict_or_error(openrage_app::textures::gta6_dictionary(&rpf, i).map_err(|e| format!("{e:#}"))))
        }
        PreviewSource::Rpf9(rpf, i) if rpf9_has_extension(&rpf, i, ".#hdat") => {
            Ok(height_map_preview(rpf.read_at(i).map_err(|e| e.to_string())))
        }
        PreviewSource::Rpf9(rpf, i) if rpf9_has_extension(&rpf, i, ".#msk") => {
            Ok(mask_preview(rpf.read_at(i).map_err(|e| e.to_string())))
        }
        PreviewSource::Gta4(a, id) if browser::is_texture_dict(&a.entry(id).name) => Ok(dict_or_error(
            a.read_resource(id)
                .map_err(|e| e.to_string())
                .and_then(|r| rage_formats::ytd::parse_gta4(&r).map_err(|e| e.to_string())),
        )),
        // A Red Dead Redemption 2 particle file (version 81) holds particle rules, not textures.
        PreviewSource::Entry(rpf, id)
            if rpf.entry(id).name.to_ascii_lowercase().ends_with(".ypt")
                && rpf.entry(id).resource_version() == Some(81) =>
        {
            Ok(particle_preview(rpf.read_resource(id).map_err(|e| e.to_string())))
        }
        PreviewSource::Entry(rpf, id) if browser::is_texture_dict(&rpf.entry(id).name) => Ok(dict_or_error(
            rpf.read_resource(id)
                .map_err(|e| e.to_string())
                .and_then(|r| rage_formats::ytd::parse(&r).map_err(|e| e.to_string())),
        )),
        PreviewSource::DiskFile(path)
            if browser::is_texture_dict(&path.to_string_lossy()) && browser::is_loose_gta5(&path) =>
        {
            Ok(dict_or_error(openrage_app::textures::loose_dictionary(&path).map_err(|e| format!("{e:#}"))))
        }
        other => Err(other),
    }
}

/// The name and the bytes of a file that may be a picture, a DDS texture or a program; any other source is
/// handed back. Programs on disk are not read here: only their icon is, later.
fn named_bytes(
    source: PreviewSource,
    wanted: fn(&str) -> bool,
) -> Result<(String, Result<Vec<u8>, String>), PreviewSource> {
    match source {
        PreviewSource::DiskFile(path) if wanted(&path.to_string_lossy()) => {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let data = match std::fs::metadata(&path) {
                Ok(m) if m.len() > openrage_app::pictures::MAX_FILE => Err("the file is too large to show".to_owned()),
                _ => std::fs::read(&path).map_err(|e| e.to_string()),
            };
            Ok((name, data))
        }
        PreviewSource::Entry(rpf, id) if wanted(&rpf.entry(id).name) => {
            Ok((rpf.entry(id).name.clone(), rpf.read(id).map_err(|e| e.to_string())))
        }
        PreviewSource::Gta4(a, id) if wanted(&a.entry(id).name) => {
            Ok((a.entry(id).name.clone(), a.read(id).map_err(|e| e.to_string())))
        }
        other => Err(other),
    }
}

fn is_dds(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".dds")
}

/// A picture file: what it is, how large, and the picture.
fn picture_shown(name: &str, data: Result<Vec<u8>, String>) -> Shown {
    let picture = data.and_then(|d| openrage_app::pictures::decode(name, &d).map_err(|e| format!("{e:#}")));
    match picture {
        Ok(p) => {
            let meta = vec![kv("Format", p.format), kv("Size", format!("{} × {}", p.width, p.height))];
            (meta, String::new(), Some((p.width, p.height, p.rgba)))
        }
        Err(e) => (vec![kv("Error", e)], String::new(), None),
    }
}

/// Where the single texture a picture shows comes from, to read it again as the game has it: one of an opened
/// dictionary, or a loose `.dds`. The overview of a whole dictionary is a picture of several textures, not one.
#[derive(Clone)]
pub(crate) struct TextureFile {
    source: PreviewSource,
    keys: Option<Arc<GtaVKeys>>,
}

impl TextureFile {
    /// The texture of the selected item, if it is one.
    pub(crate) fn selected(a: &App) -> Option<Self> {
        let listing = a.listing.as_ref()?;
        let idx = a.selected?;
        let item = listing.items.get(idx)?;
        if item.kind != ItemKind::Texture && !is_dds(&item.name) {
            return None;
        }
        let source = preview_source(listing, item, idx, &a.game_dir, a.overlay)?;
        Some(Self { source, keys: a.keys.clone() })
    }

    /// The texture as a DDS file: its own format and all mipmaps; a loose `.dds` as it is.
    pub(crate) fn dds(self) -> Result<Vec<u8>, String> {
        if let PreviewSource::Texture(dict, idx) = &self.source {
            let texture = dict.textures.get(*idx).ok_or("the texture is no longer there")?;
            return Ok(rage_formats::dds::to_dds(texture));
        }
        match named_bytes(resolve_job_source(self.source, &self.keys).source, is_dds) {
            Ok((_, data)) => data,
            Err(_) => Err("the file cannot be read".to_owned()),
        }
    }
}

/// A loose DDS texture.
fn dds_shown(name: &str, data: Result<Vec<u8>, String>) -> Shown {
    let texture = data.and_then(|d| rage_formats::texture::dds::from_dds(name, &d).map_err(|e| e.to_string()));
    match texture {
        Ok(t) => {
            let image = texture_image(&t);
            let mut meta = texture_info(&t);
            if image.is_none() {
                meta.push(note("No preview decoder for this format."));
            }
            (meta, String::new(), image)
        }
        Err(e) => (vec![kv("Error", e)], String::new(), None),
    }
}

/// The preview of a picture file (`.png`, `.jpg`, `.dds`, …); any other source is handed back.
pub(super) fn picture_preview(source: PreviewSource) -> Result<Shown, PreviewSource> {
    let source = match named_bytes(source, openrage_app::pictures::is_picture) {
        Ok((name, data)) => return Ok(picture_shown(&name, data)),
        Err(other) => other,
    };
    named_bytes(source, is_dds).map(|(name, data)| dds_shown(&name, data))
}

/// The icon of a program (`.exe`), if the source is one and has an icon.
pub(crate) fn program_icon(source: &PreviewSource) -> Option<Rgba> {
    use openrage_app::pictures;
    let icon = match source {
        PreviewSource::DiskFile(path) if pictures::is_program(&path.to_string_lossy()) => {
            pictures::program_icon_file(path)
        }
        PreviewSource::Entry(rpf, id) if pictures::is_program(&rpf.entry(*id).name) => {
            pictures::program_icon_of(&rpf.read(*id).ok()?)
        }
        _ => return None,
    };
    icon.ok().map(|p| (p.width, p.height, p.rgba))
}
