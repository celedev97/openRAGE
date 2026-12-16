//! A BC7 encoder using four of the format's eight modes.
//!
//! Every 4×4 block is encoded with each mode that suits it and the result
//! closest to the source is kept:
//!
//! * mode 6: one pair of RGBA endpoints with 16 steps between them; gradients
//!   and most smooth blocks;
//! * modes 4 and 5: colour and alpha fitted separately (alpha can swap places
//!   with a colour channel), with finer endpoints (5) or finer steps for one
//!   of the two (4); blocks whose alpha does not follow their colour;
//! * mode 1: two pairs of RGB endpoints, each for a part of the block chosen
//!   from 64 patterns; opaque blocks with edges between colours.
//!
//! Endpoints start on the principal axis of their pixels and are refined by
//! least squares.

/// Interpolation weights (out of 64) of 2-, 3- and 4-bit indices.
const WEIGHTS2: &[i32] = &[0, 21, 43, 64];
const WEIGHTS3: &[i32] = &[0, 9, 18, 27, 37, 46, 55, 64];
const WEIGHTS4: &[i32] = &[0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

/// The two-part patterns of the format: bit `i` set puts pixel `i` in the second part.
const PARTITIONS: [u16; 64] = [
    0xCCCC, 0x8888, 0xEEEE, 0xECC8, 0xC880, 0xFEEC, 0xFEC8, 0xEC80, 0xC800, 0xFFEC, 0xFE80, 0xE800, 0xFFE8, 0xFF00,
    0xFFF0, 0xF000, 0xF710, 0x008E, 0x7100, 0x08CE, 0x008C, 0x7310, 0x3100, 0x8CCE, 0x088C, 0x3110, 0x6666, 0x366C,
    0x17E8, 0x0FF0, 0x718E, 0x399C, 0xAAAA, 0xF0F0, 0x5A5A, 0x33CC, 0x3C3C, 0x55AA, 0x9696, 0xA55A, 0x73CE, 0x13C8,
    0x324C, 0x3BDC, 0x6996, 0xC33C, 0x9966, 0x0660, 0x0272, 0x04E4, 0x4E40, 0x2720, 0xC936, 0x936C, 0x39C6, 0x639C,
    0x9336, 0x9CC6, 0x817E, 0xE718, 0xCCF0, 0x0FCC, 0x7744, 0xEE22,
];

/// The pixel of the second part whose index is stored with one bit less.
const ANCHORS: [u8; 64] = [
    15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 2, 8, 2, 2, 8, 8, 15, 2, 8, 2, 2, 8, 8, 2, 2,
    15, 15, 6, 8, 2, 8, 15, 15, 2, 8, 2, 2, 2, 15, 15, 6, 6, 2, 6, 8, 15, 15, 2, 2, 15, 15, 15, 15, 15, 2, 2, 15,
];

/// How many of the patterns are fitted in full, after ranking all of them.
const PATTERNS_TRIED: usize = 6;

type Pixel = [f32; 4];

/// Size in bytes of the BC7 data of a `width`×`height` image.
pub fn compressed_size(width: usize, height: usize) -> usize {
    width.div_ceil(4) * height.div_ceil(4) * 16
}

/// Encodes `rgba` (8-bit, `width`×`height`) as BC7 into `out`
/// ([`compressed_size`] bytes). Edge blocks repeat the last row and column.
pub fn compress(rgba: &[u8], width: usize, height: usize, out: &mut [u8]) {
    let bw = width.div_ceil(4);
    for (n, target) in out.chunks_mut(16).take(bw * height.div_ceil(4)).enumerate() {
        target.copy_from_slice(&encode_block(&read_block(rgba, width, height, n % bw, n / bw)));
    }
}

fn read_block(rgba: &[u8], width: usize, height: usize, bx: usize, by: usize) -> [Pixel; 16] {
    std::array::from_fn(|i| {
        let x = (bx * 4 + i % 4).min(width - 1);
        let y = (by * 4 + i / 4).min(height - 1);
        std::array::from_fn(|c| f32::from(rgba[(y * width + x) * 4 + c]))
    })
}

/// How the endpoints of a part are stored: the quantized pair closest to two
/// ideal colours, as (stored values, shared bits, the colours they decode to).
type Quantize = fn(Pixel, Pixel) -> Ends;

#[derive(Clone, Copy, Default)]
struct Ends {
    q: [[u8; 4]; 2],
    p: [u8; 2],
    color: [[i32; 4]; 2],
}

/// The closest value of `bits` bits plus the low bit `p`, and what it decodes to.
fn with_low_bit(target: f32, bits: u32, p: u8) -> (u8, i32) {
    let total = bits + 1;
    let scale = ((1u32 << total) - 1) as f32 / 255.0;
    let max = (1i32 << bits) - 1;
    let q = ((target * scale - f32::from(p)) / 2.0).round().clamp(0.0, max as f32) as i32;
    let v = (q << 1 | i32::from(p)) << (8 - total);
    (q as u8, v | v >> total)
}

fn endpoint_with_low_bit(target: Pixel, bits: u32, p: u8) -> (f32, [u8; 4], [i32; 4]) {
    let (mut q, mut color, mut err) = ([0u8; 4], [0i32; 4], 0.0);
    for c in 0..4 {
        (q[c], color[c]) = with_low_bit(target[c], bits, p);
        err += (color[c] as f32 - target[c]).powi(2);
    }
    (err, q, color)
}

/// Mode 6: 7 bits per channel and a low bit per endpoint. An alpha of 255 needs the bit set.
fn quantize6(a: Pixel, b: Pixel) -> Ends {
    let mut ends = Ends::default();
    for (k, target) in [a, b].into_iter().enumerate() {
        let lowest = u8::from(target[3] >= 254.5);
        let best = (lowest..2)
            .map(|p| (p, endpoint_with_low_bit(target, 7, p)))
            .min_by(|x, y| x.1.0.total_cmp(&y.1.0))
            .expect("one or two candidates");
        (ends.p[k], ends.q[k], ends.color[k]) = (best.0, best.1.1, best.1.2);
    }
    ends
}

/// Mode 1: 6 bits per colour channel and one low bit for both endpoints.
fn quantize1(a: Pixel, b: Pixel) -> Ends {
    let candidate = |p: u8| {
        let (x, y) = (endpoint_with_low_bit(a, 6, p), endpoint_with_low_bit(b, 6, p));
        let mut ends = Ends { q: [x.1, y.1], p: [p, p], color: [x.2, y.2] };
        (ends.color[0][3], ends.color[1][3]) = (255, 255);
        let err: f32 =
            (0..3).map(|c| (ends.color[0][c] as f32 - a[c]).powi(2) + (ends.color[1][c] as f32 - b[c]).powi(2)).sum();
        (err, ends)
    };
    let (zero, one) = (candidate(0), candidate(1));
    if zero.0 <= one.0 { zero.1 } else { one.1 }
}

/// Mode 5, the colour part: 7 bits per channel.
fn quantize5_color(a: Pixel, b: Pixel) -> Ends {
    let mut ends = Ends::default();
    for (k, target) in [a, b].into_iter().enumerate() {
        for (c, &v) in target.iter().enumerate().take(3) {
            let q = (v * 127.0 / 255.0).round().clamp(0.0, 127.0) as i32;
            (ends.q[k][c], ends.color[k][c]) = (q as u8, q << 1 | q >> 6);
        }
    }
    ends
}

/// Mode 5, the separate channel (stored in the alpha position): 8 bits.
fn quantize5_alpha(a: Pixel, b: Pixel) -> Ends {
    let mut ends = Ends::default();
    for (k, target) in [a, b].into_iter().enumerate() {
        let q = target[3].round().clamp(0.0, 255.0) as u8;
        (ends.q[k][3], ends.color[k][3]) = (q, i32::from(q));
    }
    ends
}

/// The closest value of `bits` bits, and what it decodes to.
fn plain(target: f32, bits: u32) -> (u8, i32) {
    let q = (target * ((1u32 << bits) - 1) as f32 / 255.0).round().clamp(0.0, ((1u32 << bits) - 1) as f32) as i32;
    let v = q << (8 - bits);
    (q as u8, v | v >> bits)
}

/// Mode 4, the colour part: 5 bits per channel.
fn quantize4_color(a: Pixel, b: Pixel) -> Ends {
    let mut ends = Ends::default();
    for (k, target) in [a, b].into_iter().enumerate() {
        for (c, &v) in target.iter().enumerate().take(3) {
            (ends.q[k][c], ends.color[k][c]) = plain(v, 5);
        }
    }
    ends
}

/// Mode 4, the separate channel: 6 bits.
fn quantize4_alpha(a: Pixel, b: Pixel) -> Ends {
    let mut ends = Ends::default();
    for (k, target) in [a, b].into_iter().enumerate() {
        (ends.q[k][3], ends.color[k][3]) = plain(target[3], 6);
    }
    ends
}

/// A part of a block fitted with two endpoints: its error and each pixel's index.
#[derive(Clone, Copy)]
struct Fit {
    err: f32,
    ends: Ends,
    idx: [u8; 16],
}

/// What a fit looks at: the channels that count, the index weights and how endpoints are stored.
#[derive(Clone, Copy)]
struct Shape {
    channels: [f32; 4],
    weights: &'static [i32],
    quantize: Quantize,
}

const MODE6: Shape = Shape { channels: [1.0; 4], weights: WEIGHTS4, quantize: quantize6 };
const MODE1: Shape = Shape { channels: [1.0, 1.0, 1.0, 0.0], weights: WEIGHTS3, quantize: quantize1 };
const MODE5_COLOR: Shape = Shape { channels: [1.0, 1.0, 1.0, 0.0], weights: WEIGHTS2, quantize: quantize5_color };
const MODE5_ALPHA: Shape = Shape { channels: [0.0, 0.0, 0.0, 1.0], weights: WEIGHTS2, quantize: quantize5_alpha };

const COLOR: [f32; 4] = [1.0, 1.0, 1.0, 0.0];
const ALPHA: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
/// Mode 4 with the 3-bit indices on the alpha, and on the colour.
const MODE4: [[Shape; 2]; 2] = [
    [
        Shape { channels: COLOR, weights: WEIGHTS2, quantize: quantize4_color },
        Shape { channels: ALPHA, weights: WEIGHTS3, quantize: quantize4_alpha },
    ],
    [
        Shape { channels: COLOR, weights: WEIGHTS3, quantize: quantize4_color },
        Shape { channels: ALPHA, weights: WEIGHTS2, quantize: quantize4_alpha },
    ],
];

/// The nearest step between the endpoints for every pixel of `mask`.
fn assign(block: &[Pixel; 16], mask: u16, shape: &Shape, ends: Ends) -> Fit {
    let [a, b] = ends.color;
    let steps: Vec<Pixel> = shape
        .weights
        .iter()
        .map(|w| std::array::from_fn(|c| ((a[c] * (64 - w) + b[c] * w + 32) >> 6) as f32))
        .collect();
    let mut fit = Fit { err: 0.0, ends, idx: [0; 16] };
    for (i, px) in block.iter().enumerate().filter(|(i, _)| mask >> i & 1 != 0) {
        let error = |e: &Pixel| (0..4).map(|c| shape.channels[c] * (px[c] - e[c]).powi(2)).sum::<f32>();
        let (k, err) = steps.iter().map(error).enumerate().min_by(|x, y| x.1.total_cmp(&y.1)).expect("there are steps");
        fit.idx[i] = k as u8;
        fit.err += err;
    }
    fit
}

/// The endpoints that best reproduce the pixels of `mask` with the indices of `fit`, by least squares.
fn solve(block: &[Pixel; 16], mask: u16, shape: &Shape, fit: &Fit) -> Option<(Pixel, Pixel)> {
    let (mut aa, mut bb, mut ab) = (0.0f32, 0.0f32, 0.0f32);
    let (mut ca, mut cb) = ([0.0f32; 4], [0.0f32; 4]);
    for (i, px) in block.iter().enumerate().filter(|(i, _)| mask >> i & 1 != 0) {
        let w = shape.weights[fit.idx[i] as usize] as f32 / 64.0;
        let v = 1.0 - w;
        aa += v * v;
        bb += w * w;
        ab += v * w;
        for c in 0..4 {
            ca[c] += v * px[c];
            cb[c] += w * px[c];
        }
    }
    let det = aa * bb - ab * ab;
    if det.abs() < 1e-6 {
        return None;
    }
    let e0 = std::array::from_fn(|c| ((ca[c] * bb - cb[c] * ab) / det).clamp(0.0, 255.0));
    let e1 = std::array::from_fn(|c| ((cb[c] * aa - ca[c] * ab) / det).clamp(0.0, 255.0));
    Some((e0, e1))
}

/// The principal axis of the pixels of `mask` around their mean, and the variance it leaves unexplained.
fn principal_axis(block: &[Pixel; 16], mask: u16, channels: &[f32; 4]) -> (Pixel, Pixel, f32) {
    let inside = || block.iter().enumerate().filter(move |(i, _)| mask >> i & 1 != 0).map(|(_, px)| px);
    let n = mask.count_ones().max(1) as f32;
    let mut mean = [0.0f32; 4];
    for px in inside() {
        for c in 0..4 {
            mean[c] += px[c] / n;
        }
    }
    let mut cov = [[0.0f32; 4]; 4];
    for px in inside() {
        let d: Pixel = std::array::from_fn(|c| (px[c] - mean[c]) * channels[c]);
        for i in 0..4 {
            for j in 0..4 {
                cov[i][j] += d[i] * d[j];
            }
        }
    }
    let largest = (0..4).max_by(|&i, &j| cov[i][i].total_cmp(&cov[j][j])).expect("four channels");
    let mut axis = cov[largest];
    let mut explained = 0.0;
    for _ in 0..8 {
        let len = axis.iter().map(|v| v * v).sum::<f32>().sqrt();
        if len < 1e-6 {
            break;
        }
        axis = axis.map(|v| v / len);
        let next: Pixel = std::array::from_fn(|i| (0..4).map(|j| cov[i][j] * axis[j]).sum());
        explained = next.iter().map(|v| v * v).sum::<f32>().sqrt();
        axis = next;
    }
    let len = axis.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-6);
    let total: f32 = (0..4).map(|c| cov[c][c]).sum();
    (mean, axis.map(|v| v / len), total - explained)
}

/// Fits the pixels of `mask`: endpoints from both ends of their principal axis, then refined.
fn fit(block: &[Pixel; 16], mask: u16, shape: &Shape) -> Fit {
    let (mean, axis, _) = principal_axis(block, mask, &shape.channels);
    let t = |px: &Pixel| (0..4).map(|c| (px[c] - mean[c]) * axis[c]).sum::<f32>();
    let inside = || block.iter().enumerate().filter(move |(i, _)| mask >> i & 1 != 0).map(|(_, px)| px);
    let lo = inside().min_by(|a, b| t(a).total_cmp(&t(b))).expect("a part has pixels");
    let hi = inside().max_by(|a, b| t(a).total_cmp(&t(b))).expect("a part has pixels");
    let mut best = assign(block, mask, shape, (shape.quantize)(*lo, *hi));
    for _ in 0..4 {
        let Some((e0, e1)) = solve(block, mask, shape, &best) else { break };
        let next = assign(block, mask, shape, (shape.quantize)(e0, e1));
        if next.err >= best.err {
            break;
        }
        best = next;
    }
    best
}

fn encode_block(block: &[Pixel; 16]) -> [u8; 16] {
    let whole = fit(block, 0xFFFF, &MODE6);
    let mut best = (whole.err, pack6(whole));
    if best.0 < 1.0 {
        return best.1;
    }
    let opaque = block.iter().all(|p| p[3] >= 255.0);
    let others = if opaque { vec![mode1(block)] } else { vec![mode5(block), mode4(block)] };
    for other in others {
        if other.0 < best.0 {
            best = other;
        }
    }
    best.1
}

/// `block` with the channel `rotation` stands for (1 red, 2 green, 3 blue) swapped with alpha.
fn rotated(block: &[Pixel; 16], rotation: u32) -> [Pixel; 16] {
    let mut turned = *block;
    if rotation > 0 {
        turned.iter_mut().for_each(|px| px.swap(rotation as usize - 1, 3));
    }
    turned
}

/// The best mode 4 block over the choices of separate channel and of which part gets the finer steps.
fn mode4(block: &[Pixel; 16]) -> (f32, [u8; 16]) {
    (0..8u32)
        .map(|choice| {
            let (rotation, finer_color) = (choice >> 1, (choice & 1) as usize);
            let turned = rotated(block, rotation);
            let [color, alpha] = MODE4[finer_color].map(|shape| fit(&turned, 0xFFFF, &shape));
            (color.err + alpha.err, pack4(rotation, finer_color, color, alpha))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .expect("eight choices")
}

/// The best mode 5 block over the four choices of the separately stored channel.
fn mode5(block: &[Pixel; 16]) -> (f32, [u8; 16]) {
    (0..4u32)
        .map(|rotation| {
            let turned = rotated(block, rotation);
            let (color, alpha) = (fit(&turned, 0xFFFF, &MODE5_COLOR), fit(&turned, 0xFFFF, &MODE5_ALPHA));
            (color.err + alpha.err, pack5(rotation, color, alpha))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .expect("four rotations")
}

/// The best mode 1 block over the most promising patterns.
fn mode1(block: &[Pixel; 16]) -> (f32, [u8; 16]) {
    let channels = MODE1.channels;
    let mut ranked: Vec<(f32, usize)> = PARTITIONS
        .iter()
        .enumerate()
        .map(|(n, &m)| (principal_axis(block, m, &channels).2 + principal_axis(block, !m, &channels).2, n))
        .collect();
    ranked.sort_by(|a, b| a.0.total_cmp(&b.0));
    ranked
        .iter()
        .take(PATTERNS_TRIED)
        .map(|&(_, n)| {
            let parts = [fit(block, !PARTITIONS[n], &MODE1), fit(block, PARTITIONS[n], &MODE1)];
            (parts[0].err + parts[1].err, pack1(n, parts))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .expect("patterns were ranked")
}

/// The first pixel of a part (its anchor) stores its index without the top
/// bit: when that bit is set, the endpoints swap and the indices invert.
fn anchor(fit: &mut Fit, mask: u16, at: usize, steps: u8) {
    if fit.idx[at] < steps / 2 {
        return;
    }
    fit.ends.q.swap(0, 1);
    fit.ends.p.swap(0, 1);
    for (i, k) in fit.idx.iter_mut().enumerate() {
        if mask >> i & 1 != 0 {
            *k = steps - 1 - *k;
        }
    }
}

fn pack6(mut f: Fit) -> [u8; 16] {
    anchor(&mut f, 0xFFFF, 0, 16);
    let mut bits = BitWriter::default();
    bits.put(1 << 6, 7);
    for c in 0..4 {
        bits.put(u32::from(f.ends.q[0][c]), 7);
        bits.put(u32::from(f.ends.q[1][c]), 7);
    }
    bits.put(u32::from(f.ends.p[0]), 1);
    bits.put(u32::from(f.ends.p[1]), 1);
    bits.indices(&f.idx, 4, |i| i == 0);
    bits.bytes
}

fn pack5(rotation: u32, mut color: Fit, mut alpha: Fit) -> [u8; 16] {
    anchor(&mut color, 0xFFFF, 0, 4);
    anchor(&mut alpha, 0xFFFF, 0, 4);
    let mut bits = BitWriter::default();
    bits.put(1 << 5, 6);
    bits.put(rotation, 2);
    for c in 0..3 {
        bits.put(u32::from(color.ends.q[0][c]), 7);
        bits.put(u32::from(color.ends.q[1][c]), 7);
    }
    bits.put(u32::from(alpha.ends.q[0][3]), 8);
    bits.put(u32::from(alpha.ends.q[1][3]), 8);
    bits.indices(&color.idx, 2, |i| i == 0);
    bits.indices(&alpha.idx, 2, |i| i == 0);
    bits.bytes
}

fn pack4(rotation: u32, finer_color: usize, mut color: Fit, mut alpha: Fit) -> [u8; 16] {
    let steps = if finer_color == 1 { [8, 4] } else { [4, 8] };
    anchor(&mut color, 0xFFFF, 0, steps[0]);
    anchor(&mut alpha, 0xFFFF, 0, steps[1]);
    let mut bits = BitWriter::default();
    bits.put(1 << 4, 5);
    bits.put(rotation, 2);
    bits.put(finer_color as u32, 1);
    for c in 0..3 {
        bits.put(u32::from(color.ends.q[0][c]), 5);
        bits.put(u32::from(color.ends.q[1][c]), 5);
    }
    bits.put(u32::from(alpha.ends.q[0][3]), 6);
    bits.put(u32::from(alpha.ends.q[1][3]), 6);
    // The 2-bit indices come first, whichever part they belong to.
    let (two, three) = if finer_color == 1 { (&alpha, &color) } else { (&color, &alpha) };
    bits.indices(&two.idx, 2, |i| i == 0);
    bits.indices(&three.idx, 3, |i| i == 0);
    bits.bytes
}

fn pack1(pattern: usize, mut parts: [Fit; 2]) -> [u8; 16] {
    let (mask, second) = (PARTITIONS[pattern], ANCHORS[pattern] as usize);
    anchor(&mut parts[0], !mask, 0, 8);
    anchor(&mut parts[1], mask, second, 8);
    let mut bits = BitWriter::default();
    bits.put(1 << 1, 2);
    bits.put(pattern as u32, 6);
    for c in 0..3 {
        for part in &parts {
            bits.put(u32::from(part.ends.q[0][c]), 6);
            bits.put(u32::from(part.ends.q[1][c]), 6);
        }
    }
    bits.put(u32::from(parts[0].ends.p[0]), 1);
    bits.put(u32::from(parts[1].ends.p[0]), 1);
    let idx: [u8; 16] = std::array::from_fn(|i| parts[usize::from(mask >> i & 1)].idx[i]);
    bits.indices(&idx, 3, |i| i == 0 || i == second);
    bits.bytes
}

#[derive(Default)]
struct BitWriter {
    bytes: [u8; 16],
    at: usize,
}

impl BitWriter {
    fn put(&mut self, value: u32, count: usize) {
        for i in 0..count {
            if value >> i & 1 != 0 {
                self.bytes[self.at / 8] |= 1 << (self.at % 8);
            }
            self.at += 1;
        }
    }

    fn indices(&mut self, idx: &[u8; 16], width: usize, is_anchor: impl Fn(usize) -> bool) {
        for (i, &k) in idx.iter().enumerate() {
            self.put(u32::from(k), width - usize::from(is_anchor(i)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(data: &[u8], w: usize, h: usize) -> Vec<u8> {
        let mut px = vec![0u32; w * h];
        texture2ddecoder::decode_bc7(data, w, h, &mut px).unwrap();
        // Packed BGRA to RGBA.
        px.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, (p >> 24) as u8]).collect()
    }

    fn psnr(a: &[u8], b: &[u8]) -> f64 {
        let mse = a.iter().zip(b).map(|(x, y)| f64::from(x.abs_diff(*y)).powi(2)).sum::<f64>() / a.len() as f64;
        if mse == 0.0 { 99.0 } else { 10.0 * (255.0f64 * 255.0 / mse).log10() }
    }

    fn gradient(w: usize, h: usize, alpha: bool) -> Vec<u8> {
        (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                [(x * 255 / w) as u8, (y * 255 / h) as u8, ((x ^ y) * 4) as u8, if alpha { (x * 8) as u8 } else { 255 }]
            })
            .collect()
    }

    #[test]
    fn a_flat_color_comes_back_exactly_enough() {
        let rgba: Vec<u8> = (0..16 * 16).flat_map(|_| [200, 40, 90, 255]).collect();
        let mut out = vec![0; compressed_size(16, 16)];
        compress(&rgba, 16, 16, &mut out);
        let back = decode(&out, 16, 16);
        assert!(psnr(&rgba, &back) > 40.0, "{}", psnr(&rgba, &back));
        assert!(back.chunks(4).all(|p| p[3] == 255));
    }

    #[test]
    fn gradients_with_and_without_alpha_are_close() {
        for alpha in [false, true] {
            let rgba = gradient(32, 24, alpha);
            let mut out = vec![0; compressed_size(32, 24)];
            compress(&rgba, 32, 24, &mut out);
            let p = psnr(&rgba, &decode(&out, 32, 24));
            assert!(p > 32.0, "alpha {alpha}: {p}");
        }
    }

    /// Two colours per pattern part: exact only if the pattern, its anchor and the bit layout are the format's.
    #[test]
    fn every_two_part_pattern_decodes_as_it_was_encoded() {
        for (n, &mask) in PARTITIONS.iter().enumerate() {
            let rgba: Vec<u8> = (0..16)
                .flat_map(|i| if mask >> i & 1 != 0 { [30, 210, 60, 255] } else { [220, 40, 190, 255] })
                .collect();
            let block = read_block(&rgba, 4, 4, 0, 0);
            let parts = [fit(&block, !mask, &MODE1), fit(&block, mask, &MODE1)];
            let back = decode(&pack1(n, parts), 4, 4);
            let worst = rgba.iter().zip(&back).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert!(worst <= 4, "pattern {n}: off by {worst}");
        }
    }

    #[test]
    fn alpha_that_does_not_follow_the_colour_is_kept() {
        for rotation_channel in 0..4 {
            let rgba: Vec<u8> = (0..16u8)
                .flat_map(|i| {
                    let mut px = [40 + i % 4 * 50; 4];
                    px[rotation_channel] = 30 + i / 4 * 65;
                    px
                })
                .collect();
            let mut out = [0; 16];
            compress(&rgba, 4, 4, &mut out);
            let p = psnr(&rgba, &decode(&out, 4, 4));
            assert!(p > 32.0, "channel {rotation_channel}: {p}");
        }
    }

    #[test]
    fn sizes_that_are_not_multiples_of_four_are_padded() {
        let rgba = gradient(6, 5, false);
        let mut out = vec![0; compressed_size(6, 5)];
        assert_eq!(out.len(), 4 * 16);
        compress(&rgba, 6, 5, &mut out);
        assert!(out.iter().any(|&b| b != 0));
    }
}
