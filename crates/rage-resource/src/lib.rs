//! RSC7 resources: the paged, pointer-linked binary format behind most GTA V
//! game assets (textures, models, maps, …).
//!
//! A resource inflates to two memory segments laid out back to back:
//! *system* memory (CPU-side structures) followed by *graphics* memory
//! (GPU buffers such as pixel data). Their sizes come from the page flags.
//! Pointers inside the resource address these segments virtually:
//! `0x5xxxxxxx` is an offset into system memory, `0x6xxxxxxx` into graphics
//! memory, and `0` means null.
#![forbid(unsafe_code)]

const SYSTEM_BASE: u64 = 0x5000_0000;
const GRAPHICS_BASE: u64 = 0x6000_0000;

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ResourceError {
    #[error("pointer {0:#x} is not a valid resource address")]
    BadPointer(u64),
    #[error("read of {len} bytes at {ptr:#x} lies outside the resource")]
    OutOfBounds { ptr: u64, len: usize },
    #[error("resource pages are {actual} bytes, page flags describe {expected}")]
    SizeMismatch { actual: usize, expected: usize },
    #[error("{0}")]
    Format(String),
}

/// Most bytes the pages of one resource may inflate to; a crafted resource
/// could otherwise exhaust memory (the game's largest are a few hundred MB).
pub const MAX_PAGES: u64 = 2 << 30;

/// Total size described by an RSC7 page flag word: a base page size
/// (`0x200 << shift`) times a weighted count of pages in nine size buckets.
pub fn page_size_from_flags(flags: u32) -> usize {
    let pages = ((flags >> 27) & 0x1)
        + (((flags >> 26) & 0x1) << 1)
        + (((flags >> 25) & 0x1) << 2)
        + (((flags >> 24) & 0x1) << 3)
        + (((flags >> 17) & 0x7F) << 4)
        + (((flags >> 11) & 0x3F) << 5)
        + (((flags >> 7) & 0xF) << 6)
        + (((flags >> 5) & 0x3) << 7)
        + (((flags >> 4) & 0x1) << 8);
    (0x200usize << (flags & 0xF)) * pages as usize
}

pub mod builder;
pub mod pages;
pub mod rsc5;

/// Type and flags of an RSC5 (GTA IV) resource header, if `file` starts with one.
pub fn rsc5_header(file: &[u8]) -> Option<(u32, u32)> {
    if file.len() < 12 || &file[0..4] != b"RSC\x05" {
        return None;
    }
    let word = |i: usize| u32::from_le_bytes(file[i..i + 4].try_into().unwrap());
    Some((word(4), word(8)))
}

/// System and graphics memory sizes described by RSC5 flags: each is an
/// 11-bit page count shifted by a 4-bit exponent (base page 256 bytes).
pub fn rsc5_sizes(flags: u32) -> (usize, usize) {
    let sys = ((flags & 0x7FF) as usize) << (((flags >> 11) & 0xF) + 8);
    let gfx = (((flags >> 15) & 0x7FF) as usize) << (((flags >> 26) & 0xF) + 8);
    (sys, gfx)
}

/// RSC5 flags for segments of the given sizes, and the padded sizes. Like
/// the game's own files, each segment gets at least 16 pages of the largest
/// size that allows it (so padding stays under a sixteenth). `top` keeps the
/// two highest flag bits of the original. For memory holding several things
/// use [`rsc5::place`]: it keeps them from reaching across a page.
pub fn rsc5_flags_for(system_len: usize, graphics_len: usize, top: u32) -> (u32, usize, usize) {
    fn part(len: usize) -> (u32, u32, usize) {
        if len == 0 {
            return (0, 0, 0);
        }
        let mut shift = 0u32;
        while shift < 15 && (256usize << (shift + 1)) * 16 <= len {
            shift += 1;
        }
        loop {
            let page = 256usize << shift;
            let count = len.div_ceil(page);
            if count <= 0x7FF || shift == 15 {
                return (count as u32, shift, count * page);
            }
            shift += 1;
        }
    }
    let (sc, ss, sys) = part(system_len);
    let (gc, gs, gfx) = part(graphics_len);
    (sc | (ss << 11) | (gc << 15) | (gs << 26) | (top & 0xC000_0000), sys, gfx)
}

/// Writes a GTA IV RSC5 resource: header plus zlib stream of system then
/// graphics memory. Segment lengths must match `flags` (see [`rsc5_flags_for`]).
pub fn write_rsc5(kind: u32, flags: u32, system: &[u8], graphics: &[u8]) -> Result<Vec<u8>, ResourceError> {
    use std::io::Write;
    let (sys, gfx) = rsc5_sizes(flags);
    if system.len() != sys || graphics.len() != gfx {
        return Err(ResourceError::SizeMismatch { actual: system.len() + graphics.len(), expected: sys + gfx });
    }
    let mut out = Vec::with_capacity(12 + (sys + gfx) / 2);
    out.extend_from_slice(b"RSC\x05");
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    let mut z = flate2::write::ZlibEncoder::new(out, flate2::Compression::default());
    z.write_all(system).and_then(|_| z.write_all(graphics)).map_err(|e| ResourceError::Format(e.to_string()))?;
    z.finish().map_err(|e| ResourceError::Format(e.to_string()))
}

/// An inflated resource, split into its memory segments.
#[derive(Clone)]
pub struct Resource {
    pub version: u32,
    pub system: Vec<u8>,
    pub graphics: Vec<u8>,
}

impl Resource {
    /// Splits inflated page data using the page flags of the resource entry.
    pub fn from_pages(
        version: u32,
        system_flags: u32,
        graphics_flags: u32,
        mut pages: Vec<u8>,
    ) -> Result<Self, ResourceError> {
        let sys = page_size_from_flags(system_flags);
        let gfx = page_size_from_flags(graphics_flags);
        if pages.len() < sys {
            return Err(ResourceError::SizeMismatch { actual: pages.len(), expected: sys + gfx });
        }
        let graphics = pages.split_off(sys);
        Ok(Self { version, system: pages, graphics })
    }

    /// Parses a standalone RSC7 file (16-byte header + deflated pages).
    pub fn from_rsc7(file: &[u8]) -> Result<Self, ResourceError> {
        use std::io::Read;
        if file.len() < 16 || &file[0..4] != b"RSC7" {
            return Err(ResourceError::Format("not an RSC7 resource".into()));
        }
        let word = |i: usize| u32::from_le_bytes(file[i..i + 4].try_into().unwrap());
        let mut pages = Vec::new();
        flate2::read::DeflateDecoder::new(&file[16..])
            .take(MAX_PAGES)
            .read_to_end(&mut pages)
            .map_err(|e| ResourceError::Format(format!("cannot inflate resource: {e}")))?;
        Self::from_pages(word(4), word(8), word(12), pages)
    }

    /// Parses a GTA IV RSC5 resource: a 12-byte header (`RSC\x05`, type,
    /// flags) followed by a zlib stream of system then graphics memory.
    /// Bytes after the end of the stream (archive padding) are ignored.
    pub fn from_rsc5(file: &[u8]) -> Result<Self, ResourceError> {
        use std::io::Read;
        let (version, flags) = rsc5_header(file).ok_or_else(|| ResourceError::Format("not an RSC5 resource".into()))?;
        let (sys, gfx) = rsc5_sizes(flags);
        let mut pages = Vec::with_capacity(sys + gfx);
        flate2::read::ZlibDecoder::new(&file[12..])
            .take((sys + gfx) as u64)
            .read_to_end(&mut pages)
            .map_err(|e| ResourceError::Format(format!("cannot inflate resource: {e}")))?;
        if pages.len() < sys {
            return Err(ResourceError::SizeMismatch { actual: pages.len(), expected: sys + gfx });
        }
        let graphics = pages.split_off(sys);
        Ok(Self { version, system: pages, graphics })
    }

    /// Segment and offset of a virtual address. Graphics memory can exceed
    /// 256 MiB (large Enhanced texture dictionaries), so its pointers may
    /// continue past `0x6FFFFFFF`.
    fn segment(&self, ptr: u64) -> Result<(&Vec<u8>, u64), ResourceError> {
        if ptr >= GRAPHICS_BASE {
            Ok((&self.graphics, ptr - GRAPHICS_BASE))
        } else if ptr >= SYSTEM_BASE {
            Ok((&self.system, ptr - SYSTEM_BASE))
        } else {
            Err(ResourceError::BadPointer(ptr))
        }
    }

    /// The bytes at a virtual address, `len` long.
    pub fn bytes(&self, ptr: u64, len: usize) -> Result<&[u8], ResourceError> {
        let (segment, offset) = self.segment(ptr)?;
        let start = offset as usize;
        segment
            .get(start..start.checked_add(len).ok_or(ResourceError::OutOfBounds { ptr, len })?)
            .ok_or(ResourceError::OutOfBounds { ptr, len })
    }

    /// Mutable bytes at a virtual address (for in-place edits).
    pub fn bytes_mut(&mut self, ptr: u64, len: usize) -> Result<&mut [u8], ResourceError> {
        let (segment, offset) = if ptr >= GRAPHICS_BASE {
            (&mut self.graphics, ptr - GRAPHICS_BASE)
        } else if ptr >= SYSTEM_BASE {
            (&mut self.system, ptr - SYSTEM_BASE)
        } else {
            return Err(ResourceError::BadPointer(ptr));
        };
        let start = offset as usize;
        let end = start.checked_add(len).ok_or(ResourceError::OutOfBounds { ptr, len })?;
        segment.get_mut(start..end).ok_or(ResourceError::OutOfBounds { ptr, len })
    }

    pub fn u8(&self, ptr: u64) -> Result<u8, ResourceError> {
        Ok(self.bytes(ptr, 1)?[0])
    }

    pub fn u16(&self, ptr: u64) -> Result<u16, ResourceError> {
        Ok(u16::from_le_bytes(self.bytes(ptr, 2)?.try_into().unwrap()))
    }

    pub fn u32(&self, ptr: u64) -> Result<u32, ResourceError> {
        Ok(u32::from_le_bytes(self.bytes(ptr, 4)?.try_into().unwrap()))
    }

    pub fn u64(&self, ptr: u64) -> Result<u64, ResourceError> {
        Ok(u64::from_le_bytes(self.bytes(ptr, 8)?.try_into().unwrap()))
    }

    /// NUL-terminated string at `ptr` (lossy UTF-8, at most 1024 bytes).
    pub fn string(&self, ptr: u64) -> Result<String, ResourceError> {
        let (segment, offset) = self.segment(ptr)?;
        let tail = segment.get(offset as usize..).ok_or(ResourceError::OutOfBounds { ptr, len: 1 })?;
        let end = tail.iter().take(1024).position(|&b| b == 0).unwrap_or(tail.len().min(1024));
        Ok(String::from_utf8_lossy(&tail[..end]).into_owned())
    }

    /// Address of the first system-memory byte (where the root structure lives).
    pub const ROOT: u64 = SYSTEM_BASE;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_sizes() {
        // One 8 KiB page (shift 4, one page in the "×1" bucket … expressed via bit 27).
        assert_eq!(page_size_from_flags(0x0800_0004), 0x200 << 4);
        assert_eq!(page_size_from_flags(0), 0);
    }

    fn rsc5(kind: u32, flags: u32, system: &[u8], graphics: &[u8]) -> Vec<u8> {
        write_rsc5(kind, flags, system, graphics).unwrap()
    }

    #[test]
    fn page_sizes_add_up_over_all_buckets() {
        // 3 pages of the 0x200<<2 base: counts in bits 17.. (x16), 11.. (x32), 7.. (x64), 5.. (x128), 4 (x256).
        assert_eq!(page_size_from_flags(2 | 1 << 4), (0x200 << 2) * 256);
        assert_eq!(page_size_from_flags(1 << 5), 0x200 * 128);
        assert_eq!(page_size_from_flags(1 << 7), 0x200 * 64);
        assert_eq!(page_size_from_flags(1 << 11), 0x200 * 32);
        assert_eq!(page_size_from_flags(1 << 17), 0x200 * 16);
        assert_eq!(page_size_from_flags(1 << 24), 0x200 * 8);
        assert_eq!(page_size_from_flags(1 << 25), 0x200 * 4);
        assert_eq!(page_size_from_flags(1 << 26), 0x200 * 2);
        assert_eq!(page_size_from_flags(1 << 27), 0x200);
    }

    #[test]
    fn the_rsc5_header_needs_magic_and_twelve_bytes() {
        let mut file = b"RSC\x05".to_vec();
        file.extend(7u32.to_le_bytes());
        assert_eq!(rsc5_header(&file), None);
        file.extend(0x1234u32.to_le_bytes());
        assert_eq!(rsc5_header(&file), Some((7, 0x1234)));
        file[3] = 7;
        assert_eq!(rsc5_header(&file), None);
        assert_eq!(rsc5_header(&[]), None);
    }

    #[test]
    fn rsc5_sizes_shift_the_page_counts() {
        assert_eq!(rsc5_sizes(0), (0, 0));
        assert_eq!(rsc5_sizes(3), (3 << 8, 0));
        assert_eq!(rsc5_sizes(3 | 2 << 11), (3 << 10, 0));
        assert_eq!(rsc5_sizes(5 << 15), (0, 5 << 8));
        assert_eq!(rsc5_sizes(5 << 15 | 1 << 26), (0, 5 << 9));
    }

    #[test]
    fn rsc5_flags_for_empty_segments_are_zero() {
        assert_eq!(rsc5_flags_for(0, 0, 0), (0, 0, 0));
        assert_eq!(rsc5_flags_for(0, 0, 0xFFFF_FFFF), (0xC000_0000, 0, 0));
    }

    #[test]
    fn rsc5_flags_for_pads_to_whole_pages_and_round_trip_through_the_sizes() {
        for (sys, gfx) in [(1usize, 1usize), (100, 5000), (4096, 0), (0, 123_456), (1 << 20, 3 << 20)] {
            let (flags, psys, pgfx) = rsc5_flags_for(sys, gfx, 0);
            assert!(psys >= sys && pgfx >= gfx);
            assert!(psys - sys <= sys.max(256) / 8 + 256, "padding of {sys} is {}", psys - sys);
            assert_eq!(rsc5_sizes(flags), (psys, pgfx));
        }
    }

    #[test]
    fn rsc5_flags_for_a_small_segment_uses_one_page_of_256_bytes() {
        assert_eq!(rsc5_flags_for(256, 0, 0), (1, 256, 0));
        assert_eq!(rsc5_flags_for(257, 0, 0).1, 512);
    }

    #[test]
    fn rsc5_flags_for_keeps_only_the_top_two_bits() {
        let (flags, _, _) = rsc5_flags_for(256, 256, 0xFFFF_FFFF);
        assert_eq!(flags & 0xC000_0000, 0xC000_0000);
        assert_eq!(flags & 0x3000_0000, 0);
    }

    #[test]
    fn an_rsc5_resource_is_written_and_read_back() {
        let (flags, psys, pgfx) = rsc5_flags_for(300, 700, 0);
        let system: Vec<u8> = (0..psys).map(|i| i as u8).collect();
        let graphics: Vec<u8> = (0..pgfx).map(|i| (i * 3) as u8).collect();
        let file = rsc5(0x24, flags, &system, &graphics);
        assert_eq!(&file[..4], b"RSC\x05");
        let res = Resource::from_rsc5(&file).unwrap();
        assert_eq!(res.version, 0x24);
        assert_eq!(res.system, system);
        assert_eq!(res.graphics, graphics);
    }

    #[test]
    fn writing_rsc5_with_the_wrong_segment_sizes_is_a_size_mismatch() {
        let (flags, psys, _) = rsc5_flags_for(256, 0, 0);
        let err = write_rsc5(1, flags, &vec![0; psys + 1], &[]).unwrap_err();
        assert!(
            matches!(err, ResourceError::SizeMismatch { actual, expected } if actual == psys + 1 && expected == psys)
        );
    }

    #[test]
    fn bytes_after_an_rsc5_stream_are_ignored() {
        let (flags, psys, pgfx) = rsc5_flags_for(256, 256, 0);
        let mut file = rsc5(2, flags, &vec![1; psys], &vec![2; pgfx]);
        file.extend([0xEE; 50]);
        let res = Resource::from_rsc5(&file).unwrap();
        assert_eq!((res.system.len(), res.graphics.len()), (psys, pgfx));
    }

    #[test]
    fn an_rsc5_file_with_a_short_stream_is_a_size_mismatch() {
        let (flags, psys, pgfx) = rsc5_flags_for(512, 256, 0);
        let mut file = rsc5(2, flags, &vec![1; psys], &vec![2; pgfx]);
        let (small_flags, small_sys, _) = rsc5_flags_for(256, 0, 0);
        let small = rsc5(2, small_flags, &vec![1; small_sys], &[]);
        file.splice(12.., small[12..].iter().copied());
        let err = Resource::from_rsc5(&file).err().unwrap();
        assert!(matches!(err, ResourceError::SizeMismatch { actual: 256, expected } if expected == psys + pgfx));
    }

    #[test]
    fn rsc5_without_the_magic_is_a_format_error() {
        let err = Resource::from_rsc5(b"RSC7............").err().unwrap();
        assert_eq!(err.to_string(), "not an RSC5 resource");
    }

    #[test]
    fn an_rsc5_stream_that_is_not_zlib_cannot_be_inflated() {
        let mut file = b"RSC\x05".to_vec();
        file.extend(1u32.to_le_bytes());
        file.extend(1u32.to_le_bytes());
        file.extend([0xFF; 20]);
        let err = Resource::from_rsc5(&file).err().unwrap();
        assert!(err.to_string().starts_with("cannot inflate resource"), "{err}");
    }

    #[test]
    fn rsc7_needs_sixteen_bytes_and_the_magic() {
        assert_eq!(Resource::from_rsc7(b"RSC7").err().unwrap().to_string(), "not an RSC7 resource");
        assert_eq!(Resource::from_rsc7(b"RSC5............").err().unwrap().to_string(), "not an RSC7 resource");
    }

    #[test]
    fn an_rsc7_stream_that_is_not_deflate_cannot_be_inflated() {
        let mut file = b"RSC7".to_vec();
        file.extend([0u8; 12]);
        file.extend([0x07; 8]);
        let err = Resource::from_rsc7(&file).err().unwrap();
        assert!(err.to_string().starts_with("cannot inflate resource"), "{err}");
    }

    #[test]
    fn from_pages_splits_system_from_graphics() {
        let res = Resource::from_pages(3, 1 << 27, 1 << 27, (0..0x400u32).map(|i| i as u8).collect()).unwrap();
        assert_eq!(res.version, 3);
        assert_eq!(res.system.len(), 0x200);
        assert_eq!(res.graphics.len(), 0x200);
        assert_eq!(res.graphics[0], 0);
        assert_eq!(res.system[1], 1);
    }

    #[test]
    fn from_pages_with_too_few_bytes_is_a_size_mismatch() {
        let err = Resource::from_pages(3, 1 << 27, 1 << 27, vec![0; 0x100]).err().unwrap();
        assert!(matches!(err, ResourceError::SizeMismatch { actual: 0x100, expected: 0x400 }));
        assert!(err.to_string().contains("page flags describe 1024"));
    }

    #[test]
    fn bytes_mut_edits_in_place() {
        let mut r = Resource { version: 1, system: vec![0; 8], graphics: vec![0; 8] };
        r.bytes_mut(0x5000_0002, 2).unwrap().copy_from_slice(&[7, 8]);
        r.bytes_mut(0x6000_0000, 1).unwrap()[0] = 9;
        assert_eq!(r.system, [0, 0, 7, 8, 0, 0, 0, 0]);
        assert_eq!(r.graphics[0], 9);
    }

    #[test]
    fn bytes_mut_rejects_bad_pointers_and_ranges() {
        let mut r = Resource { version: 1, system: vec![0; 8], graphics: vec![0; 8] };
        assert!(matches!(r.bytes_mut(0x10, 1), Err(ResourceError::BadPointer(0x10))));
        assert!(matches!(r.bytes_mut(0x5000_0007, 2), Err(ResourceError::OutOfBounds { len: 2, .. })));
        assert!(matches!(r.bytes_mut(0x5000_0000, usize::MAX), Err(ResourceError::OutOfBounds { .. })));
    }

    #[test]
    fn bytes_rejects_an_overflowing_length() {
        let r = Resource { version: 1, system: vec![0; 8], graphics: vec![] };
        assert!(matches!(r.bytes(0x5000_0001, usize::MAX), Err(ResourceError::OutOfBounds { .. })));
        assert_eq!(r.bytes(0x5000_0008, 0).unwrap(), &[] as &[u8]);
        assert!(r.bytes(0x5000_0009, 0).is_err());
    }

    #[test]
    fn integers_are_read_little_endian_from_either_segment() {
        let r =
            Resource { version: 1, system: vec![1, 2, 3, 4, 5, 6, 7, 8], graphics: vec![0xFF, 0xFE, 0, 0, 0, 0, 0, 0] };
        assert_eq!(r.u16(0x5000_0000).unwrap(), 0x0201);
        assert_eq!(r.u64(0x5000_0000).unwrap(), 0x0807_0605_0403_0201);
        assert_eq!(r.u16(0x6000_0000).unwrap(), 0xFEFF);
        assert!(r.u64(0x5000_0001).is_err());
    }

    #[test]
    fn strings_stop_at_nul_end_of_segment_or_1024_bytes() {
        let r = Resource { version: 1, system: b"ab\0cd".to_vec(), graphics: vec![b'x'; 2000] };
        assert_eq!(r.string(0x5000_0003).unwrap(), "cd");
        assert_eq!(r.string(0x5000_0002).unwrap(), "");
        assert_eq!(r.string(0x6000_0000).unwrap().len(), 1024);
        assert!(r.string(0x5000_0006).is_err());
        assert!(matches!(r.string(0x42), Err(ResourceError::BadPointer(0x42))));
    }

    #[test]
    fn strings_are_decoded_lossily() {
        let r = Resource { version: 1, system: vec![b'a', 0xFF, b'b', 0], graphics: vec![] };
        assert_eq!(r.string(0x5000_0000).unwrap(), "a\u{fffd}b");
    }

    #[test]
    fn the_error_messages_show_addresses_in_hex() {
        assert_eq!(ResourceError::BadPointer(255).to_string(), "pointer 0xff is not a valid resource address");
        assert_eq!(
            ResourceError::OutOfBounds { ptr: 0x5000_0000, len: 4 }.to_string(),
            "read of 4 bytes at 0x50000000 lies outside the resource"
        );
    }

    #[test]
    fn pointer_resolution() {
        let r = Resource { version: 1, system: b"abcd\0xyz".to_vec(), graphics: vec![9, 8, 7, 6] };
        assert_eq!(r.string(0x5000_0000).unwrap(), "abcd");
        assert_eq!(r.u8(0x6000_0002).unwrap(), 7);
        assert_eq!(r.u32(0x6000_0000).unwrap(), 0x0607_0809);
        assert!(matches!(r.u32(0x6000_0002), Err(ResourceError::OutOfBounds { .. })));
        assert!(matches!(r.u8(0x1234), Err(ResourceError::BadPointer(_))));
        // Graphics offsets beyond 256 MiB continue past 0x6FFFFFFF.
        let big = Resource { version: 1, system: vec![], graphics: vec![0; 0x1000_0010] };
        assert!(big.u8(0x7000_0004).is_ok());
    }
}
