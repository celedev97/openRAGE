//! Making game textures from ordinary pictures: resizing, mip levels and
//! block compression (BC1, BC3, BC4, BC5, BC7) or plain 8-bit RGBA.

use rage_resource::ResourceError;

use crate::texture::{Dimension, Format, Texture, bc7};

/// How a picture is stored in the game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    /// BC1 when every pixel is opaque, BC3 otherwise.
    Auto,
    Bc1,
    /// "DXT5": colour and a smooth alpha.
    Bc3,
    /// One channel (red).
    Bc4,
    /// Two channels (red and green), e.g. normal maps.
    Bc5,
    /// Colour and alpha at the best quality of the block formats.
    Bc7,
    /// Uncompressed 8-bit RGBA.
    Rgba8,
}

impl Codec {
    /// The codec by its usual names (`bc1`, `dxt5`, `bc7`, `rgba`, …).
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "auto" => Self::Auto,
            "bc1" | "dxt1" => Self::Bc1,
            "bc3" | "dxt5" => Self::Bc3,
            "bc4" | "ati1" => Self::Bc4,
            "bc5" | "ati2" => Self::Bc5,
            "bc7" => Self::Bc7,
            "rgba" | "rgba8" | "raw" => Self::Rgba8,
            _ => return None,
        })
    }

    /// The codec that produces `format` (any variant of it); `None` for formats without an encoder.
    pub fn for_format(format: Format) -> Option<Self> {
        Some(match format.0 {
            70..=72 => Self::Bc1,
            76..=78 => Self::Bc3,
            79..=81 => Self::Bc4,
            82..=84 => Self::Bc5,
            97..=99 => Self::Bc7,
            28 | 29 => Self::Rgba8,
            _ => return None,
        })
    }

    /// The codec itself: `Auto` is BC1 for opaque pictures and BC3 otherwise.
    fn chosen(self, opaque: bool) -> Self {
        match (self, opaque) {
            (Self::Auto, true) => Self::Bc1,
            (Self::Auto, false) => Self::Bc3,
            (codec, _) => codec,
        }
    }

    /// The plain format and its sRGB variant (the same one where there is none).
    fn formats(self) -> (Format, Format) {
        match self {
            Self::Bc1 => (Format::BC1_UNORM, Format::BC1_UNORM_SRGB),
            Self::Bc3 | Self::Auto => (Format::BC3_UNORM, Format::BC3_UNORM_SRGB),
            Self::Bc4 => (Format::BC4_UNORM, Format::BC4_UNORM),
            Self::Bc5 => (Format::BC5_UNORM, Format::BC5_UNORM),
            Self::Bc7 => (Format::BC7_UNORM, Format::BC7_UNORM_SRGB),
            Self::Rgba8 => (Format::R8G8B8A8_UNORM, Format::R8G8B8A8_UNORM_SRGB),
        }
    }

    fn format(self, opaque: bool, srgb: bool) -> Format {
        let (plain, with_srgb) = self.chosen(opaque).formats();
        if srgb { with_srgb } else { plain }
    }
}

#[derive(Debug, Clone)]
pub struct EncodeOptions {
    pub codec: Codec,
    /// Colour textures (diffuse maps) are sRGB; normal and data maps are not.
    pub srgb: bool,
    /// Resize the picture to this size first; `None` keeps its own.
    pub size: Option<(u32, u32)>,
    /// Mip levels; `None` for the whole chain down to one block (4 pixels, or
    /// 1 for uncompressed).
    pub levels: Option<u32>,
    /// Usage class; 0 guesses from the name (`_n` is a normal map, …).
    pub usage: u8,
}

impl Default for EncodeOptions {
    fn default() -> Self {
        Self { codec: Codec::Auto, srgb: false, size: None, levels: None, usage: 0 }
    }
}

const MAX_SIZE: u32 = 8192;

fn bad(msg: impl Into<String>) -> ResourceError {
    ResourceError::Format(msg.into())
}

/// A texture from 8-bit RGBA pixels: resized, with mip levels, compressed.
pub fn texture_from_pixels(
    name: &str,
    width: u32,
    height: u32,
    rgba: &[u8],
    opts: &EncodeOptions,
) -> Result<Texture, ResourceError> {
    let (nw, nh) = opts.size.unwrap_or((width, height));
    // The game needs block compressed textures in whole blocks of 4×4 pixels.
    // (A side too large to round up is as much an error as one past the limit.)
    let whole = |side: u32| side.checked_next_multiple_of(4).unwrap_or(u32::MAX);
    let (nw, nh) = if opts.codec == Codec::Rgba8 { (nw, nh) } else { (whole(nw), whole(nh)) };
    if [width, height, nw, nh].iter().any(|&v| v == 0 || v > MAX_SIZE) || rgba.len() != (width * height * 4) as usize {
        return Err(bad(format!("texture {name}: {width}×{height} to {nw}×{nh} with {} bytes of pixels", rgba.len())));
    }
    let base = if (nw, nh) == (width, height) { rgba.to_vec() } else { resize(rgba, width, height, nw, nh) };
    let opaque = base.as_chunks::<4>().0.iter().all(|p| p[3] == 255);
    let format = opts.codec.format(opaque, opts.srgb);
    let block = format.block_bytes().is_some();
    let max_levels = if block { 32 - (nw.min(nh) / 4).max(1).leading_zeros() } else { 32 - nw.min(nh).leading_zeros() };
    let levels = opts.levels.map_or(max_levels, |l| l.clamp(1, 32 - nw.max(nh).leading_zeros()));
    let mut data = Vec::new();
    let mut level = (nw, nh, base);
    for l in 0..levels {
        if l > 0 {
            let (w, h) = ((level.0 / 2).max(1), (level.1 / 2).max(1));
            level = (w, h, halve(&level.2, level.0 as usize, level.1 as usize));
        }
        compress_level(format, &level.2, level.0 as usize, level.1 as usize, &mut data);
    }
    let usage = if opts.usage == 0 { crate::texture::ytd_write::guess_usage(name) } else { opts.usage };
    Ok(Texture {
        name: name.to_owned(),
        width: nw,
        height: nh,
        depth: 1,
        levels,
        format,
        dimension: Dimension::Texture2D,
        usage,
        data,
    })
}

fn compress_level(format: Format, rgba: &[u8], w: usize, h: usize, out: &mut Vec<u8>) {
    let params = texpresso::Params { algorithm: texpresso::Algorithm::ClusterFit, ..Default::default() };
    let block = |codec: texpresso::Format, out: &mut Vec<u8>| {
        let start = out.len();
        out.resize(start + codec.compressed_size(w, h), 0);
        codec.compress(rgba, w, h, params, &mut out[start..]);
    };
    match format.0 {
        70..=72 => block(texpresso::Format::Bc1, out),
        76..=78 => block(texpresso::Format::Bc3, out),
        79..=81 => block(texpresso::Format::Bc4, out),
        82..=84 => block(texpresso::Format::Bc5, out),
        97..=99 => {
            let start = out.len();
            out.resize(start + bc7::compressed_size(w, h), 0);
            bc7::compress(rgba, w, h, &mut out[start..]);
        }
        _ => out.extend_from_slice(rgba),
    }
}

/// Half the size (at least 1×1), each pixel the average of up to four.
fn halve(rgba: &[u8], w: usize, h: usize) -> Vec<u8> {
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let mut out = vec![0u8; nw * nh * 4];
    for y in 0..nh {
        for x in 0..nw {
            for c in 0..4 {
                let mut sum = 0u32;
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let (sx, sy) = ((x * 2 + dx).min(w - 1), (y * 2 + dy).min(h - 1));
                    sum += u32::from(rgba[(sy * w + sx) * 4 + c]);
                }
                out[(y * nw + x) * 4 + c] = ((sum + 2) / 4) as u8;
            }
        }
    }
    out
}

/// The weights with which the source pixels contribute to each destination
/// pixel along one axis: a triangle filter, as wide as the source pixels
/// that fall into one destination pixel when shrinking.
fn axis_weights(src: usize, dst: usize) -> Vec<Vec<(usize, f32)>> {
    let scale = src as f32 / dst as f32;
    let radius = scale.max(1.0);
    (0..dst)
        .map(|d| {
            let center = (d as f32 + 0.5) * scale - 0.5;
            let first = (center - radius).ceil() as i64;
            let last = (center + radius).floor() as i64;
            let mut taps: Vec<(usize, f32)> = (first..=last)
                .map(|i| (i.clamp(0, src as i64 - 1) as usize, (1.0 - (i as f32 - center).abs() / radius).max(0.0)))
                .filter(|t| t.1 > 0.0)
                .collect();
            let sum: f32 = taps.iter().map(|t| t.1).sum();
            taps.iter_mut().for_each(|t| t.1 /= sum);
            taps
        })
        .collect()
}

/// Resamples 8-bit RGBA pixels to another size (area average when shrinking,
/// bilinear when growing).
pub fn resize(rgba: &[u8], w: u32, h: u32, nw: u32, nh: u32) -> Vec<u8> {
    let (w, h, nw, nh) = (w as usize, h as usize, nw as usize, nh as usize);
    let (xs, ys) = (axis_weights(w, nw), axis_weights(h, nh));
    // Horizontal pass: nw × h.
    let mut mid = vec![0f32; nw * h * 4];
    for y in 0..h {
        for (x, taps) in xs.iter().enumerate() {
            for c in 0..4 {
                mid[(y * nw + x) * 4 + c] = taps.iter().map(|&(i, k)| k * f32::from(rgba[(y * w + i) * 4 + c])).sum();
            }
        }
    }
    let mut out = vec![0u8; nw * nh * 4];
    for (y, taps) in ys.iter().enumerate() {
        for x in 0..nw {
            for c in 0..4 {
                let v: f32 = taps.iter().map(|&(i, k)| k * mid[(i * nw + x) * 4 + c]).sum();
                out[(y * nw + x) * 4 + c] = v.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(w: u32, h: u32, alpha: u8) -> Vec<u8> {
        (0..w * h).flat_map(|i| [(i % w * 255 / w) as u8, (i / w * 255 / h) as u8, 90, alpha]).collect()
    }

    fn psnr(a: &[u8], b: &[u8]) -> f64 {
        let mse = a.iter().zip(b).map(|(x, y)| f64::from(x.abs_diff(*y)).powi(2)).sum::<f64>() / a.len() as f64;
        if mse == 0.0 { 99.0 } else { 10.0 * (255.0f64 * 255.0 / mse).log10() }
    }

    #[test]
    fn every_codec_makes_a_readable_texture_of_the_right_size() {
        let src = picture(40, 24, 200);
        for (codec, format) in [
            (Codec::Auto, Format::BC3_UNORM),
            (Codec::Bc1, Format::BC1_UNORM),
            (Codec::Bc3, Format::BC3_UNORM),
            (Codec::Bc4, Format::BC4_UNORM),
            (Codec::Bc5, Format::BC5_UNORM),
            (Codec::Bc7, Format::BC7_UNORM),
            (Codec::Rgba8, Format::R8G8B8A8_UNORM),
        ] {
            let opts = EncodeOptions { codec, size: Some((64, 32)), ..Default::default() };
            let t = texture_from_pixels("test", 40, 24, &src, &opts).unwrap();
            assert_eq!((t.width, t.height, t.format), (64, 32, format), "{codec:?}");
            assert_eq!(t.data.len(), t.expected_size().unwrap(), "{codec:?}");
            assert_eq!(t.levels, if codec == Codec::Rgba8 { 6 } else { 4 }, "{codec:?}");
            assert!(t.to_rgba().is_some(), "{codec:?}");
        }
    }

    #[test]
    fn colour_survives_compression() {
        let src = picture(64, 64, 255);
        for codec in [Codec::Bc1, Codec::Bc3, Codec::Bc7, Codec::Rgba8] {
            let t = texture_from_pixels("c", 64, 64, &src, &EncodeOptions { codec, ..Default::default() }).unwrap();
            let p = psnr(&src, &t.to_rgba().unwrap());
            assert!(p > 30.0, "{codec:?}: {p}");
        }
    }

    #[test]
    fn auto_picks_bc1_for_opaque_pictures_and_srgb_follows_the_option() {
        let opaque = texture_from_pixels("o", 8, 8, &picture(8, 8, 255), &EncodeOptions::default()).unwrap();
        assert_eq!(opaque.format, Format::BC1_UNORM);
        let opts = EncodeOptions { srgb: true, ..Default::default() };
        assert_eq!(texture_from_pixels("o", 8, 8, &picture(8, 8, 255), &opts).unwrap().format, Format::BC1_UNORM_SRGB);
        assert_eq!(texture_from_pixels("a", 8, 8, &picture(8, 8, 10), &opts).unwrap().format, Format::BC3_UNORM_SRGB);
    }

    #[test]
    fn levels_can_be_limited_and_odd_sizes_work() {
        let opts = EncodeOptions { levels: Some(2), codec: Codec::Rgba8, ..Default::default() };
        let t = texture_from_pixels("odd", 30, 18, &picture(30, 18, 255), &opts).unwrap();
        assert_eq!((t.width, t.height, t.levels), (30, 18, 2));
        assert_eq!(t.data.len(), t.expected_size().unwrap());
    }

    #[test]
    fn block_compressed_sizes_are_rounded_up_to_whole_blocks() {
        for codec in [Codec::Auto, Codec::Bc1, Codec::Bc3, Codec::Bc4, Codec::Bc5, Codec::Bc7] {
            let opts = EncodeOptions { codec, ..Default::default() };
            let t = texture_from_pixels("odd", 30, 18, &picture(30, 18, 255), &opts).unwrap();
            assert_eq!((t.width, t.height), (32, 20), "{codec:?}");
            assert_eq!(t.data.len(), t.expected_size().unwrap());
        }
        let opts = EncodeOptions { codec: Codec::Bc3, size: Some((300, 201)), ..Default::default() };
        let t = texture_from_pixels("odd", 8, 8, &picture(8, 8, 255), &opts).unwrap();
        assert_eq!((t.width, t.height), (300, 204));
    }

    #[test]
    fn a_size_too_large_to_round_up_is_an_error() {
        let opts = EncodeOptions { codec: Codec::Bc1, size: Some((u32::MAX - 1, 8)), ..Default::default() };
        assert!(texture_from_pixels("huge", 8, 8, &picture(8, 8, 255), &opts).is_err());
    }

    #[test]
    fn resizing_keeps_flat_colours() {
        let flat: Vec<u8> = (0..10 * 7).flat_map(|_| [10, 20, 30, 255]).collect();
        for (w, h) in [(5, 3), (20, 14), (10, 1), (1, 7)] {
            let out = resize(&flat, 10, 7, w, h);
            assert!(out.chunks(4).all(|p| p == [10, 20, 30, 255]), "{w}×{h}");
        }
    }

    #[test]
    fn bad_sizes_and_pixel_counts_are_refused() {
        assert!(texture_from_pixels("x", 0, 4, &[], &EncodeOptions::default()).is_err());
        assert!(texture_from_pixels("x", 4, 4, &[0; 10], &EncodeOptions::default()).is_err());
        let opts = EncodeOptions { size: Some((9000, 4)), ..Default::default() };
        assert!(texture_from_pixels("x", 4, 4, &[0; 64], &opts).is_err());
    }
}
