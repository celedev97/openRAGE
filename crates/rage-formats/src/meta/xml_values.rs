//! Values of the XML the meta writers turn into bytes, the same for every game.

use super::pso::write::{float, int, parse_bool};
use super::*;

type R<T> = Result<T, String>;

/// One number as its little-endian bytes; one its type cannot hold is an error.
pub(super) fn number(kind: u8, s: &str) -> R<Vec<u8>> {
    match kind {
        ty::BOOLEAN => Ok(vec![parse_bool(s.trim())?]),
        ty::FLOAT => Ok(float(s)?.to_le_bytes().to_vec()),
        ty::HALF => half(float(s)?).map(|h| h.to_le_bytes().to_vec()),
        _ => {
            let (size, signed) = int_layout(kind).ok_or_else(|| format!("data type {kind:#04x} cannot be written"))?;
            integer(s, size, signed)
        }
    }
}

/// The bytes of an integer type and whether it is signed.
fn int_layout(kind: u8) -> Option<(usize, bool)> {
    Some(match kind {
        ty::SBYTE => (1, true),
        ty::UBYTE | ty::BYTE_ENUM => (1, false),
        ty::SSHORT => (2, true),
        ty::USHORT => (2, false),
        ty::SINT => (4, true),
        ty::UINT => (4, false),
        ty::ULONG | ty::ULONG2 => (8, false),
        _ => return None,
    })
}

/// An integer of `size` bytes; one outside its range is an error.
fn integer(s: &str, size: usize, signed: bool) -> R<Vec<u8>> {
    let v = int(s)?;
    let bits = size as u32 * 8;
    let (low, high) = if signed { (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1) } else { (0, (1 << bits) - 1) };
    if !(low..=high).contains(&v) {
        return Err(format!("{s} is not between {low} and {high}"));
    }
    Ok(v.to_le_bytes()[..size].to_vec())
}

/// The nearest half-precision float.
fn half(v: f32) -> R<u16> {
    let sign = if v.is_sign_negative() { 0x8000 } else { 0 };
    let v = v.abs();
    if v.is_nan() || v.is_infinite() {
        return Ok(sign | if v.is_nan() { 0x7E00 } else { 0x7C00 });
    }
    if v >= 65520.0 {
        return Err(format!("{v} is more than the field holds"));
    }
    // The values above zero grow with their bits: the first that is not below `v`.
    let (mut low, mut high) = (0u16, 0x7BFF);
    while low < high {
        let middle = low + (high - low) / 2;
        if f16_to_f32(middle) < v { low = middle + 1 } else { high = middle }
    }
    let below = low.saturating_sub(1);
    Ok(sign | if v - f16_to_f32(below) < f16_to_f32(low) - v { below } else { low })
}

/// `n` numbers as floats.
pub(super) fn floats(items: &[String], n: usize) -> R<Vec<u8>> {
    if items.len() != n {
        return Err(format!("{} numbers where {n} belong", items.len()));
    }
    let values: Vec<f32> = items.iter().map(|t| float(t)).collect::<R<_>>()?;
    Ok(values.iter().flat_map(|v| v.to_le_bytes()).collect())
}

/// The numbers of a vector item, as the reader writes it: `1, 2, 3, 0`.
pub(super) fn split_numbers(s: &str) -> Vec<String> {
    s.split([',', ' ']).map(str::trim).filter(|t| !t.is_empty()).map(str::to_owned).collect()
}

/// The pointer at `at`, which is set to zero.
pub(super) fn take_pointer(bytes: &mut [u8], at: usize) -> R<u64> {
    let ptr = u64_at(bytes, at)?;
    bytes[at..at + 8].fill(0);
    Ok(ptr)
}
