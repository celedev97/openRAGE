//! Models of a map shown many at a time: they keep only the textures
//! their shaders show, no larger than needed from afar, and share them.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, Weak};

use rage_formats::drawable::{Drawable, Shader, param};
use rage_formats::texture::{Format, Texture};

use super::LoadedModel;
use super::used::Found;

/// The names of the textures a shader shows; terrain also its four layers,
/// and RDR2's the mask that mixes them.
fn shown_by(s: &Shader) -> impl Iterator<Item = &str> {
    let mask = s.terrain_tint().and(s.terrain_mask());
    let relief = [s.sampler(param::BUMP_TEX), s.sampler(param::SPECULAR_TEX), mask];
    let layers = s.terrain().and_then(rage_formats::drawable::terrain_atlas_layers).into_iter().flatten();
    [s.base_texture(), s.overlay_texture(), s.ground_texture()].into_iter().chain(relief).flatten().chain(layers)
}

/// The names of the textures a drawable's shaders show.
fn shown(d: &Drawable) -> impl Iterator<Item = &str> {
    d.shaders.iter().flat_map(shown_by)
}

/// `texture` at most `side` wide and high: without its largest levels, and
/// one that is not packed (as large in memory as a packed one of twice the
/// side) at half of that. As it is when it cannot be made smaller.
pub(super) fn smaller(texture: &Texture, side: u32) -> Texture {
    let plain = [Format::R8G8B8A8_UNORM, Format::R8G8B8A8_UNORM_SRGB, Format::B8G8R8A8_UNORM].contains(&texture.format);
    if plain && texture.levels == 1 && texture.depth <= 1 {
        return halved(texture.clone(), side / 2);
    }
    let fits = |level: u32| (texture.width >> level).max(texture.height >> level) <= side;
    let last = texture.levels.saturating_sub(1);
    let skip = if texture.depth > 1 { 0 } else { (0..last).find(|l| fits(*l)).unwrap_or(last) };
    let before: Option<usize> = (0..skip).map(|l| texture.level_size(l)).sum();
    let Some(data) = before.and_then(|b| texture.data.get(b..)) else { return texture.clone() };
    Texture {
        name: texture.name.clone(),
        width: (texture.width >> skip).max(1),
        height: (texture.height >> skip).max(1),
        levels: texture.levels - skip,
        data: data.to_vec(),
        ..*texture
    }
}

/// A texture of four bytes a pixel, halved (each pixel the mean of four)
/// until it is at most `side` wide and high.
fn halved(mut texture: Texture, side: u32) -> Texture {
    let even = |t: &Texture| t.width.is_multiple_of(2) && t.height.is_multiple_of(2);
    let whole = |t: &Texture| t.data.len() == (t.width * t.height * 4) as usize;
    while texture.width.max(texture.height) > side.max(1) && even(&texture) && whole(&texture) {
        let (w, h) = ((texture.width / 2) as usize, (texture.height / 2) as usize);
        let at = |x: usize, y: usize, k: usize| u32::from(texture.data[(y * w * 2 + x) * 4 + k]);
        let mean = |i: usize| {
            let (x, y, k) = ((i / 4 % w) * 2, (i / 4 / w) * 2, i % 4);
            ((at(x, y, k) + at(x + 1, y, k) + at(x, y + 1, k) + at(x + 1, y + 1, k) + 2) / 4) as u8
        };
        texture.data = (0..w * h * 4).map(mean).collect();
        (texture.width, texture.height) = (w as u32, h as u32);
    }
    texture
}

/// The texture of this name from dictionary `from` that models share at the time, or `make`'s.
fn share(from: &str, name: &str, side: u32, make: impl FnOnce() -> Texture) -> Arc<Texture> {
    type Known = HashMap<(String, String, u32), Weak<Texture>>;
    static KNOWN: OnceLock<Mutex<Known>> = OnceLock::new();
    let mut known = KNOWN.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    let key = (from.to_owned(), name.to_ascii_lowercase(), side);
    if let Some(theirs) = known.get(&key).and_then(Weak::upgrade) {
        return theirs;
    }
    let texture = Arc::new(make());
    if known.len().is_power_of_two() {
        known.retain(|_, t| t.strong_count() > 0);
    }
    known.insert(key, Arc::downgrade(&texture));
    texture
}

impl LoadedModel {
    /// Whether a texture the shaders show is in none of the model's dictionaries.
    pub fn lacks_textures(&self) -> bool {
        self.drawables.iter().any(|(_, d)| shown(d).any(|name| self.texture(d, name).is_none()))
    }

    /// Keeps only the textures the shaders show, at most `side` wide
    /// and high and shared with the other models that were made lean; the
    /// dictionaries they came from are let go of. Textures of the same name
    /// from the same dictionary are taken to be the same.
    pub fn make_lean(&mut self, side: u32) {
        let mut names: Vec<&str> = self.drawables.iter().flat_map(|(_, d)| shown(d)).collect();
        names.sort_unstable();
        names.dedup();
        let found = |name: &&str| {
            let (texture, place, drawable) =
                self.drawables.iter().find_map(|(n, d)| self.find_texture(d, name).map(|(t, f)| (t, f, n)))?;
            // Only what comes from the same dictionary is the same: textures of different
            // dictionaries share names (`decal_dirt`, `metal_01`) but not their pictures.
            let from = match place {
                Found::Added(i) | Found::External(i) => self.external.get(i).map(|(n, _)| n.to_ascii_lowercase()),
                Found::Embedded => Some(format!("{}#embedded", drawable.to_ascii_lowercase())),
                Found::Shared => return self.shared_texture(name).cloned(),
            };
            Some(share(&from.unwrap_or_default(), name, side, || smaller(texture, side)))
        };
        let shared: Vec<Arc<Texture>> = names.iter().filter_map(found).collect();
        self.external = Vec::new();
        self.drawables.iter_mut().for_each(|(_, d)| d.textures = None);
        self.set_shared(shared);
    }
}

#[cfg(test)]
pub(super) mod tests {
    use rage_formats::texture::Dimension;

    use super::*;

    pub fn texture(side: u32, levels: u32) -> Texture {
        let format = Format::from_d3d9(21).unwrap();
        let size: usize = (0..levels).map(|l| ((side >> l) * (side >> l) * 4) as usize).sum();
        let data = (0..size).map(|i| i as u8).collect();
        Texture {
            name: "t".into(),
            width: side,
            height: side,
            depth: 1,
            levels,
            format,
            dimension: Dimension::Texture2D,
            usage: 0,
            data,
        }
    }

    #[test]
    fn a_large_texture_loses_its_largest_levels() {
        let small = smaller(&texture(16, 3), 8);
        assert_eq!((small.width, small.height, small.levels), (8, 8, 2));
        assert_eq!(small.data.len(), 8 * 8 * 4 + 4 * 4 * 4);
        assert_eq!(small.data[0], texture(16, 3).data[16 * 16 * 4]);
    }

    #[test]
    fn a_texture_keeps_its_smallest_level_and_one_that_fits_stays() {
        let small = smaller(&texture(16, 2), 2);
        assert_eq!((small.width, small.levels), (8, 1));
        let same = smaller(&texture(8, 2), 8);
        assert_eq!((same.width, same.levels, same.data.len()), (8, 2, texture(8, 2).data.len()));
    }

    #[test]
    fn a_texture_that_is_not_packed_is_halved_to_half_the_side() {
        let mut plain = texture(4, 1);
        plain.format = Format::R8G8B8A8_UNORM;
        plain.data = (0..16).flat_map(|p| [p as u8 * 4, 0, 255, 8]).collect();
        let small = smaller(&plain, 4);
        assert_eq!((small.width, small.height, small.levels), (2, 2, 1));
        // The mean of the pixels 0, 1, 4 and 5, then of 2, 3, 6 and 7.
        assert_eq!(small.data[..8], [10, 0, 255, 8, 18, 0, 255, 8]);
        assert_eq!(smaller(&plain, 8).width, 4);
    }

    #[test]
    fn models_share_a_texture_of_the_same_name_from_the_same_dictionary() {
        let a = share("cs1_01.ytd", "Lean_Test_Wall", 8, || texture(8, 1));
        let b = share("cs1_01.ytd", "lean_test_wall", 8, || texture(4, 1));
        assert!(Arc::ptr_eq(&a, &b));
        assert!(!Arc::ptr_eq(&a, &share("cs1_01.ytd", "lean_test_wall", 4, || texture(4, 1))));
        let other = share("cs4_02.ytd", "lean_test_wall", 8, || texture(2, 1));
        assert!(!Arc::ptr_eq(&a, &other), "another dictionary's texture of the same name is another picture");
    }

    /// A model of one drawable whose shader shows `name`, with `dict`'s textures.
    fn model_with(dict: &str, name: &str, side: u32) -> LoadedModel {
        let mut shader = Shader::default();
        shader.samplers.push((param::DIFFUSE_SAMPLER, name.to_owned()));
        shader.textures.push(name.to_owned());
        let drawable = Drawable { name: "d".into(), shaders: vec![shader], ..Drawable::default() };
        let mut model = LoadedModel::from_drawables(vec![("d".into(), drawable)]);
        let mut t = texture(side, 1);
        t.name = name.to_owned();
        let layout = rage_formats::ytd::Layout::Rdr2;
        let (textures, errors, root, stored) = (vec![t], Vec::new(), Vec::new(), Vec::new());
        let dictionary = rage_formats::ytd::TextureDictionary { textures, errors, layout, version: 0, root, stored };
        model.add_textures(dict.to_owned(), dictionary);
        model
    }

    #[test]
    fn lean_models_keep_their_own_dictionarys_picture_of_a_common_name() {
        let (mut a, mut b) = (model_with("lean_a.ytd", "lean_common", 4), model_with("lean_b.ytd", "lean_common", 2));
        a.make_lean(64);
        b.make_lean(64);
        let side = |m: &LoadedModel| m.drawables.iter().find_map(|(_, d)| m.texture(d, "lean_common")).map(|t| t.width);
        assert_eq!((side(&a), side(&b)), (Some(4), Some(2)));
    }
}
