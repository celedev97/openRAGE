//! Numbers, vectors and bytes as the XML gives them, turned into the bytes of a field.

use super::super::xml_values::{floats, split_numbers};
use super::*;

pub(super) use super::super::xml_values::number;

/// 16-byte vectors of three or four numbers. The fourth place of a vector of
/// three has no value (`NaN`, as the game's marker for it is read) or one the file keeps there.
pub(super) fn vectors(kind: u8, tokens: &[String]) -> R<Vec<u8>> {
    let mut bytes = floats(tokens, tokens.len().next_multiple_of(4))?;
    if kind == ty::FLOAT_XYZ {
        for v in bytes.as_chunks_mut::<16>().0 {
            let padding: &mut [u8] = &mut v[12..];
            if padding.f32_at(0).is_some_and(f32::is_nan) {
                padding.copy_from_slice(&NO_VALUE.to_le_bytes());
            }
        }
    }
    Ok(bytes)
}

/// A vector field, its numbers in the attributes `x`, `y`, `z` (and `w`).
/// A vector of three keeps a value behind them only when `w` gives one.
pub(super) fn vector_field(kind: u8, node: Node<'_, '_>) -> R<Vec<u8>> {
    let n = vector_len(kind).ok_or_else(|| format!("unexpected data type {kind:#04x}"))?;
    let v = ["x", "y", "z", "w"][..n].iter().map(|a| float(attr(node, a)?)).collect::<R<Vec<f32>>>()?;
    let mut bytes: Vec<u8> = v.iter().flat_map(|f| f.to_le_bytes()).collect();
    if kind == ty::FLOAT_XYZ {
        let padding = node.attribute("w").map_or(Ok(NO_VALUE), |w| float(w).map(f32::to_bits))?;
        bytes.extend(padding.to_le_bytes());
    }
    Ok(bytes)
}

pub(super) fn hex(s: &str) -> R<Vec<u8>> {
    let digits: String = s.split_whitespace().collect();
    if !digits.len().is_multiple_of(2) || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("not bytes in hex".into());
    }
    Ok((0..digits.len()).step_by(2).filter_map(|i| u8::from_str_radix(&digits[i..i + 2], 16).ok()).collect())
}

/// The bytes of one item of a number array, as the reader writes it.
pub(super) fn array_item(kind: u8, s: &str) -> R<Vec<u8>> {
    match kind {
        ty::FLOAT_XYZ | ty::FLOAT_XYZW => {
            let numbers = split_numbers(s);
            if numbers.len() != 4 {
                return Err(format!("{} numbers where 4 belong", numbers.len()));
            }
            vectors(kind, &numbers)
        }
        ty::HASH => Ok(names::parse_value(s.trim()).to_le_bytes().to_vec()),
        _ => number(kind, s),
    }
}

/// The bytes of an array kept in the structure, `len` items as [`inline_array`] writes them.
pub(super) fn inline_bytes(kind: u8, len: usize, node: Node<'_, '_>) -> R<Vec<u8>> {
    let items = tokens(node);
    let wrong = |n: usize| format!("{n} items where the structure holds {len}");
    if matches!(kind, ty::FLOAT_XYZ | ty::FLOAT_XYZW) {
        return if items.len() == len * 4 { vectors(kind, &items) } else { Err(wrong(items.len() / 4)) };
    }
    if matches!(kind, ty::SBYTE | ty::UBYTE | ty::SSHORT | ty::USHORT | ty::SINT | ty::UINT | ty::FLOAT) {
        if items.len() != len {
            return Err(wrong(items.len()));
        }
        return Ok(items.iter().map(|t| number(kind, t)).collect::<R<Vec<_>>>()?.concat());
    }
    let bytes = hex(&text(node))?;
    if bytes.len() == len { Ok(bytes) } else { Err(wrong(bytes.len())) }
}
