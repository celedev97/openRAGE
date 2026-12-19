//! Preview pictures of assets, made ahead of time from their models
//! (`openrage-gui --thumbs`, GPU studio light). OpenRAGE ships a set of them;
//! pictures the user makes later go to the cache folder and come first.

use std::path::{Path, PathBuf};

use anyhow::Result;

use rage_formats::drawable::Skeleton;

use super::Category;
use crate::render::View;

/// Width and height of a preview picture.
pub const SIZE: (u32, u32) = (256, 192);

/// The size of the rendered picture before it is cropped to the model and
/// scaled down (smooth edges).
pub const RENDER: (u32, u32) = (1024, 768);

/// Free border around the model, in picture pixels.
pub const MARGIN: u32 = 8;

/// Where a picture lies below a thumbnail folder: `gta5/vehicles/adder.webp`.
pub fn relative_path(game: &str, category: Category, name: &str) -> PathBuf {
    Path::new(game).join(category.key()).join(format!("{}.webp", name.to_ascii_lowercase()))
}

/// The folder of pictures made on this computer (after a game update).
pub fn cache_root() -> Option<PathBuf> {
    Some(crate::paths::cache_dir()?.join("thumbs"))
}

/// The folder of pictures rendered again for assets a mod changes; they are
/// shown instead of the others while the mod is there.
pub fn modded_root() -> Option<PathBuf> {
    Some(cache_root()?.join("modded"))
}

/// The camera of a category's preview pictures: vehicles and props from the
/// front left, a little from above (they face +Y); peds (facing -Y) nearly
/// from the front; weapons (along +X) from their left side.
pub fn view(category: Category) -> View {
    match category {
        Category::Vehicles | Category::Props => View { yaw: 2.3, pitch: 0.3, zoom: 1.0 },
        Category::Peds => View { yaw: -1.25, pitch: 0.1, zoom: 1.0 },
        Category::Weapons => View { yaw: 1.57, pitch: 0.12, zoom: 1.0 },
    }
}

/// [`view`] for a model of the category: peds of GTA IV are built facing
/// either way, as the bones of their feet tell, and are seen from the front.
pub fn view_of(category: Category, skeleton: Option<&Skeleton>) -> View {
    let mut view = view(category);
    if category == Category::Peds && skeleton.is_some_and(faces_back) {
        view.yaw += std::f32::consts::PI;
    }
    view
}

/// Whether a GTA IV ped faces +Y: its toes lie that way from its foot.
fn faces_back(skeleton: &Skeleton) -> bool {
    // `Char_L_Toe0` in most skeletons, `Char_L_Toe` in some.
    let toe = skeleton.find_name("Char_L_Toe0").or_else(|| skeleton.find_name("Char_L_Toe"));
    let Some((foot, toe)) = skeleton.find_name("Char_L_Foot").zip(toe) else { return false };
    let at = skeleton.world_transforms();
    at[toe][13] > at[foot][13]
}

/// Turns premultiplied RGBA (as the GPU renders) into straight RGBA.
pub fn from_premultiplied(rgba: &mut [u8]) {
    for px in rgba.as_chunks_mut::<4>().0 {
        *px = unpremultiply(*px);
    }
}

/// The smallest rectangle holding every visible pixel: x, y, width, height.
pub fn opaque_bounds(rgba: &[u8], w: u32, h: u32) -> Option<(u32, u32, u32, u32)> {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for (i, px) in rgba.as_chunks::<4>().0.iter().enumerate() {
        if px[3] > 0 {
            let (x, y) = (i as u32 % w, i as u32 / w);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
    }
    (x0 <= x1 && y1 < h).then(|| (x0, y0, x1 - x0 + 1, y1 - y0 + 1))
}

/// Crops a picture of `from` size to what is visible and scales it into
/// the middle of a picture of `to` size, keeping its proportions.
pub fn fit(rgba: &[u8], from: (u32, u32), to: (u32, u32), margin: u32) -> Vec<u8> {
    let Some((x, y, w, h)) = opaque_bounds(rgba, from.0, from.1) else {
        return vec![0; (to.0 * to.1 * 4) as usize];
    };
    let (room_w, room_h) = (to.0.saturating_sub(2 * margin).max(1), to.1.saturating_sub(2 * margin).max(1));
    let scale = (room_w as f32 / w as f32).min(room_h as f32 / h as f32);
    let (sw, sh) = (((w as f32 * scale).round() as u32).max(1), ((h as f32 * scale).round() as u32).max(1));
    let mut crop = image::RgbaImage::new(w, h);
    for (cx, cy, px) in crop.enumerate_pixels_mut() {
        let i = (((y + cy) * from.0 + x + cx) * 4) as usize;
        *px = premultiply(&rgba[i..i + 4]);
    }
    let scaled = image::imageops::resize(&crop, sw, sh, image::imageops::FilterType::Triangle);
    let mut out = image::RgbaImage::new(to.0, to.1);
    image::imageops::replace(&mut out, &scaled, i64::from((to.0 - sw) / 2), i64::from((to.1 - sh) / 2));
    out.pixels().flat_map(|p| unpremultiply(p.0)).collect()
}

fn premultiply(p: &[u8]) -> image::Rgba<u8> {
    let a = u16::from(p[3]);
    let m = |c: u8| ((u16::from(c) * a + 127) / 255) as u8;
    image::Rgba([m(p[0]), m(p[1]), m(p[2]), p[3]])
}

fn unpremultiply(p: [u8; 4]) -> [u8; 4] {
    if p[3] == 0 {
        return [0; 4];
    }
    let a = u16::from(p[3]);
    let m = |c: u8| ((u16::from(c) * 255 + a / 2) / a).min(255) as u8;
    [m(p[0]), m(p[1]), m(p[2]), p[3]]
}

/// An RGBA picture as WebP (lossless: sharp edges, about a third smaller than PNG).
pub fn encode_webp(rgba: &[u8], w: u32, h: u32) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    image::codecs::webp::WebPEncoder::new_lossless(&mut out).encode(rgba, w, h, image::ExtendedColorType::Rgba8)?;
    Ok(out)
}

/// An RGBA picture as PNG.
pub fn encode_png(rgba: &[u8], w: u32, h: u32) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, w, h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::High);
    encoder.write_header()?.write_image_data(rgba)?;
    Ok(out)
}
