//! A BC7 encoder (mode 6 only).
//!
//! Mode 6 stores one subset per 4×4 block: two RGBA endpoints of 7 bits per
//! channel plus a shared low bit each, and 4-bit indices. It handles colour
//! and alpha together, so it suits every block, at a quality between BC3 and
//! a full BC7 encoder (which tries all eight modes). Blocks are fitted along
//! the principal axis of their pixels, then the endpoints are refined by
//! least squares a few times.

/// Interpolation weights of 4-bit indices (out of 64).
const WEIGHTS: [i32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

type Pixel = [f32; 4];

/// Size in bytes of the BC7 data of a `width`×`height` image.
pub fn compressed_size(width: usize, height: usize) -> usize {
    width.div_ceil(4) * height.div_ceil(4) * 16
}

/// Encodes `rgba` (8-bit, `width`×`height`) as BC7 into `out`
/// ([`compressed_size`] bytes). Edge blocks repeat the last row and column.
pub fn compress(rgba: &[u8], width: usize, height: usize, out: &mut [u8]) {
    let (bw, bh) = (width.div_ceil(4), height.div_ceil(4));
    for by in 0..bh {
        for bx in 0..bw {
            let mut block = [[0f32; 4]; 16];
            for (i, px) in block.iter_mut().enumerate() {
                let x = (bx * 4 + i % 4).min(width - 1);
                let y = (by * 4 + i / 4).min(height - 1);
                for c in 0..4 {
                    px[c] = f32::from(rgba[(y * width + x) * 4 + c]);
                }
            }
            let at = (by * bw + bx) * 16;
            out[at..at + 16].copy_from_slice(&encode_block(&block));
        }
    }
}

/// One endpoint, quantized: 7-bit channels and the shared low bit.
#[derive(Clone, Copy)]
struct Endpoint {
    q: [u8; 4],
    p: u8,
}

impl Endpoint {
    fn color(self) -> [i32; 4] {
        self.q.map(|q| i32::from(q) << 1 | i32::from(self.p))
    }
}

/// The endpoint closest to `target`, trying both values of the shared bit
/// (or only 1, which makes an alpha of 255 exact, in opaque blocks).
fn quantize(target: Pixel, opaque: bool) -> Endpoint {
    let mut best = (f32::MAX, Endpoint { q: [0; 4], p: 0 });
    for p in u8::from(opaque)..2 {
        let mut q = [0u8; 4];
        let mut err = 0.0;
        for c in 0..4 {
            let v = ((target[c] - f32::from(p)) / 2.0).round().clamp(0.0, 127.0);
            q[c] = v as u8;
            let d = f32::from(q[c]) * 2.0 + f32::from(p) - target[c];
            err += d * d;
        }
        if err < best.0 {
            best = (err, Endpoint { q, p });
        }
    }
    best.1
}

fn palette(a: Endpoint, b: Endpoint) -> [[i32; 4]; 16] {
    let (a, b) = (a.color(), b.color());
    std::array::from_fn(|i| std::array::from_fn(|c| (a[c] * (64 - WEIGHTS[i]) + b[c] * WEIGHTS[i] + 32) >> 6))
}

/// The nearest palette entry of every pixel and the total squared error.
fn assign(block: &[Pixel; 16], pal: &[[i32; 4]; 16]) -> ([u8; 16], f32) {
    let mut idx = [0u8; 16];
    let mut total = 0.0;
    for (i, px) in block.iter().enumerate() {
        let mut best = (f32::MAX, 0u8);
        for (k, e) in pal.iter().enumerate() {
            let err: f32 = (0..4).map(|c| (px[c] - e[c] as f32).powi(2)).sum();
            if err < best.0 {
                best = (err, k as u8);
            }
        }
        idx[i] = best.1;
        total += best.0;
    }
    (idx, total)
}

/// The endpoints (as floats) that best reproduce the block with `idx`, by least squares.
fn solve(block: &[Pixel; 16], idx: &[u8; 16]) -> Option<(Pixel, Pixel)> {
    let (mut aa, mut bb, mut ab) = (0.0f32, 0.0f32, 0.0f32);
    let (mut ca, mut cb) = ([0.0f32; 4], [0.0f32; 4]);
    for (px, &k) in block.iter().zip(idx) {
        let w = WEIGHTS[k as usize] as f32 / 64.0;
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
    let (mut e0, mut e1) = ([0.0; 4], [0.0; 4]);
    for c in 0..4 {
        e0[c] = ((ca[c] * bb - cb[c] * ab) / det).clamp(0.0, 255.0);
        e1[c] = ((cb[c] * aa - ca[c] * ab) / det).clamp(0.0, 255.0);
    }
    Some((e0, e1))
}

/// First guess of the endpoints: the pixels at both ends of the block's principal axis.
fn initial_endpoints(block: &[Pixel; 16]) -> (Pixel, Pixel) {
    let mut mean = [0.0f32; 4];
    for px in block {
        for c in 0..4 {
            mean[c] += px[c] / 16.0;
        }
    }
    let mut cov = [[0.0f32; 4]; 4];
    for px in block {
        for i in 0..4 {
            for j in 0..4 {
                cov[i][j] += (px[i] - mean[i]) * (px[j] - mean[j]);
            }
        }
    }
    let mut axis = [1.0f32, 1.0, 1.0, 1.0];
    for _ in 0..8 {
        let next: [f32; 4] = std::array::from_fn(|i| (0..4).map(|j| cov[i][j] * axis[j]).sum());
        let len = next.iter().map(|v| v * v).sum::<f32>().sqrt();
        if len < 1e-6 {
            break;
        }
        axis = next.map(|v| v / len);
    }
    let t = |px: &Pixel| (0..4).map(|c| (px[c] - mean[c]) * axis[c]).sum::<f32>();
    let lo = block.iter().min_by(|a, b| t(a).total_cmp(&t(b))).expect("16 pixels");
    let hi = block.iter().max_by(|a, b| t(a).total_cmp(&t(b))).expect("16 pixels");
    (*lo, *hi)
}

fn encode_block(block: &[Pixel; 16]) -> [u8; 16] {
    let (lo, hi) = initial_endpoints(block);
    let opaque = block.iter().all(|p| p[3] >= 255.0);
    let (mut a, mut b) = (quantize(lo, opaque), quantize(hi, opaque));
    let (mut idx, mut err) = assign(block, &palette(a, b));
    let mut best = (err, a, b, idx);
    for _ in 0..4 {
        let Some((e0, e1)) = solve(block, &idx) else { break };
        let (na, nb) = (quantize(e0, opaque), quantize(e1, opaque));
        let (nidx, nerr) = assign(block, &palette(na, nb));
        if nerr >= err {
            break;
        }
        (a, b, idx, err) = (na, nb, nidx, nerr);
        best = (err, a, b, idx);
    }
    pack(best.1, best.2, best.3)
}

/// The block's 128 bits: mode 6, endpoints, shared bits, indices. The first
/// pixel's index has one bit less, so its top bit must be 0: the endpoints
/// swap (and the indices invert) when it is not.
fn pack(mut a: Endpoint, mut b: Endpoint, mut idx: [u8; 16]) -> [u8; 16] {
    if idx[0] >= 8 {
        std::mem::swap(&mut a, &mut b);
        for i in &mut idx {
            *i = 15 - *i;
        }
    }
    let mut bits = BitWriter::default();
    bits.put(1 << 6, 7);
    for c in 0..4 {
        bits.put(u32::from(a.q[c]), 7);
        bits.put(u32::from(b.q[c]), 7);
    }
    bits.put(u32::from(a.p), 1);
    bits.put(u32::from(b.p), 1);
    for (i, &k) in idx.iter().enumerate() {
        bits.put(u32::from(k), if i == 0 { 3 } else { 4 });
    }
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

    #[test]
    fn sizes_that_are_not_multiples_of_four_are_padded() {
        let rgba = gradient(6, 5, false);
        let mut out = vec![0; compressed_size(6, 5)];
        assert_eq!(out.len(), 4 * 16);
        compress(&rgba, 6, 5, &mut out);
        assert!(out.iter().any(|&b| b != 0));
    }
}
