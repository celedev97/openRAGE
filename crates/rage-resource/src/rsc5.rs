//! The pages of a GTA IV (RSC5) resource and adding data to one.
//!
//! A segment's flags hold a base size (`256 << shift`) and an 11-bit number of
//! base pages. That number is not a plain count: its upper seven bits count
//! main pages of 16 base pages, the lower four stand for one page each of 8,
//! 4, 2 and 1 base pages, in that order behind the main ones. The game loads
//! every page into a block of memory of its own, so nothing may reach across
//! the end of a page. (In the game's own files nothing does: 70,845 textures
//! of its dictionaries and all 361,750 vertex and index buffers and 65,280
//! textures of its models were checked.) The map the game fills in while
//! loading has room for 128 pages.
//!
//! [`Rsc5Editor`] adds blocks to a resource: what is there keeps its address,
//! new blocks go into new pages (or the graphics memory is laid out anew), and
//! pointers to them are patched once their place is known.

use std::ops::Range;

use crate::{GRAPHICS_BASE, Resource, ResourceError, SYSTEM_BASE, write_rsc5};

/// Most pages of a resource, both segments together.
pub const MAX_PAGES: usize = 128;
/// Base pages of a main page.
const MAIN: usize = 16;
const MAX_MAIN_PAGES: usize = 0x7F;
const MAX_SHIFT: u32 = 15;
/// Laying out anew, more pages than this are only used when there is no other way.
const GOOD_PAGES: usize = 32;

/// The pages of one segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Pages {
    /// Base pages (see the module text for how they are grouped).
    pub count: u32,
    /// The base page is `256 << shift` bytes.
    pub shift: u32,
}

impl Pages {
    /// The system memory's pages.
    pub fn system(flags: u32) -> Self {
        Self { count: flags & 0x7FF, shift: (flags >> 11) & 0xF }
    }

    /// The graphics memory's pages.
    pub fn graphics(flags: u32) -> Self {
        Self { count: (flags >> 15) & 0x7FF, shift: (flags >> 26) & 0xF }
    }

    fn base(self) -> usize {
        256 << self.shift
    }

    pub fn size(self) -> usize {
        self.count as usize * self.base()
    }

    /// The number of pages.
    pub fn number(self) -> usize {
        (self.count >> 4) as usize + (self.count & 0xF).count_ones() as usize
    }

    /// Where every page lies in the segment.
    pub fn ranges(self) -> Vec<Range<usize>> {
        let main = (self.count >> 4) as usize;
        let tail = [8, 4, 2, 1].into_iter().filter(|n| self.count & n != 0).map(|n| n as usize);
        let mut at = 0;
        std::iter::repeat_n(MAIN, main)
            .chain(tail)
            .map(|n| {
                let start = at;
                at += n * self.base();
                start..at
            })
            .collect()
    }

    /// Whether `range` lies in one page.
    pub fn contain(self, range: Range<usize>) -> bool {
        self.ranges().iter().any(|p| p.start <= range.start && range.end <= p.end)
    }
}

/// The flags of a resource with these pages. `top` keeps the two highest bits of the original.
pub fn flags(system: Pages, graphics: Pages, top: u32) -> u32 {
    system.count | system.shift << 11 | graphics.count << 15 | graphics.shift << 26 | (top & 0xC000_0000)
}

/// Finds a place for blocks of `sizes` bytes, each inside one page and
/// aligned to `align`, behind the pages `kept` (whose content keeps its
/// place). Uses at most `max_pages` pages. Returns the pages and the blocks' offsets.
pub fn place(
    kept: Pages,
    sizes: &[usize],
    align: usize,
    max_pages: usize,
) -> Result<(Pages, Vec<usize>), ResourceError> {
    if sizes.is_empty() {
        return Ok((kept, Vec::new()));
    }
    let candidates = (kept.shift..=MAX_SHIFT).filter_map(|shift| place_at(kept, shift, sizes, align, max_pages));
    candidates
        .min_by_key(|(pages, _)| (pages.number().max(GOOD_PAGES.max(kept.number() + 1)), pages.size(), pages.number()))
        .ok_or_else(|| {
            ResourceError::Format(format!(
                "{} bytes do not fit into the pages of a resource",
                sizes.iter().sum::<usize>()
            ))
        })
}

/// [`place`] with a given page size.
fn place_at(kept: Pages, shift: u32, sizes: &[usize], align: usize, max_pages: usize) -> Option<(Pages, Vec<usize>)> {
    let main = (256 << shift) * MAIN;
    if sizes.iter().any(|s| *s > main) {
        return None;
    }
    // Pages of the kept part: those before its last one are full.
    let mut used: Vec<usize> = Vec::new();
    let mut left = kept.size();
    while left > 0 {
        used.push(left.min(main));
        left -= left.min(main);
    }
    let first_open = used.len().saturating_sub(1);
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(sizes[i]));
    let mut offsets = vec![0; sizes.len()];
    for i in order {
        let fits = |u: &usize| u.next_multiple_of(align) + sizes[i] <= main;
        let page = match used[first_open..].iter().position(fits) {
            Some(p) => first_open + p,
            None => {
                used.push(0);
                used.len() - 1
            }
        };
        let at = used[page].next_multiple_of(align);
        offsets[i] = page * main + at;
        used[page] = at + sizes[i];
    }
    let blocks = kept.ranges().into_iter().chain(offsets.iter().zip(sizes).map(|(&o, &s)| o..o + s));
    let last = (used.len() - 1) * main;
    let in_last: Vec<Range<usize>> = blocks.filter(|b| b.end > last).collect();
    let pages = shorten_last(used.len(), shift, &in_last);
    (pages.number() <= max_pages && used.len() <= MAX_MAIN_PAGES).then_some((pages, offsets))
}

/// The last main page as smaller ones, if `blocks` (those in it) lie inside them.
fn shorten_last(main_pages: usize, shift: u32, blocks: &[Range<usize>]) -> Pages {
    let full = (main_pages * MAIN) as u32;
    (full - MAIN as u32 + 1..full)
        .map(|count| Pages { count, shift })
        .find(|p| {
            let ranges = p.ranges();
            blocks.iter().all(|b| ranges.iter().any(|r| r.start <= b.start && b.end <= r.end))
        })
        .unwrap_or(Pages { count: full, shift })
}

/// A block added with [`Rsc5Editor::add_system`] or [`Rsc5Editor::add_graphics`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Block {
    graphics: bool,
    index: usize,
}

/// Where a pointer is stored.
#[derive(Debug, Clone, Copy)]
pub enum At {
    /// An address in the system memory of the original.
    Kept(u64),
    /// Bytes into an added system block.
    In(Block, usize),
}

/// Adds blocks to a resource (see the module text).
pub struct Rsc5Editor {
    kind: u32,
    flags: u32,
    /// The original's memory; its system part can be changed in place.
    pub resource: Resource,
    keep_graphics: bool,
    system: Vec<Vec<u8>>,
    graphics: Vec<Vec<u8>>,
    /// Where, the block pointed at, bytes into it.
    pointers: Vec<(At, Block, usize)>,
}

/// Structures, names and lists: the game's are 16-byte aligned.
const SYSTEM_ALIGN: usize = 16;
/// Pixel data and buffers (the game's are aligned to 128 and 16).
const GRAPHICS_ALIGN: usize = 256;

impl Rsc5Editor {
    /// `flags` are the RSC5 header's; they must describe `resource`.
    pub fn new(resource: &Resource, flags: u32) -> Result<Self, ResourceError> {
        let expected = Pages::system(flags).size() + Pages::graphics(flags).size();
        let actual = resource.system.len() + resource.graphics.len();
        if Pages::system(flags).size() != resource.system.len() || actual != expected {
            return Err(ResourceError::SizeMismatch { actual, expected });
        }
        Ok(Self {
            kind: resource.version,
            flags,
            resource: resource.clone(),
            keep_graphics: true,
            system: Vec::new(),
            graphics: Vec::new(),
            pointers: Vec::new(),
        })
    }

    /// Drops the original's graphics memory: what is still needed of it has to be added again.
    pub fn without_graphics(mut self) -> Self {
        self.keep_graphics = false;
        self
    }

    /// Adds a structure, name or list.
    pub fn add_system(&mut self, data: Vec<u8>) -> Block {
        self.system.push(data);
        Block { graphics: false, index: self.system.len() - 1 }
    }

    /// Adds a buffer or pixel data.
    pub fn add_graphics(&mut self, data: Vec<u8>) -> Block {
        self.graphics.push(data);
        Block { graphics: true, index: self.graphics.len() - 1 }
    }

    /// Stores `value` in an added system block.
    pub fn set_u32(&mut self, block: Block, offset: usize, value: u32) {
        debug_assert!(!block.graphics);
        self.system[block.index][offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    /// Stores the address of `to` at `at` (when the file is written).
    pub fn point(&mut self, at: At, to: Block) {
        self.point_into(at, to, 0);
    }

    /// Like [`Self::point`], to the byte `offset` of `to`.
    pub fn point_into(&mut self, at: At, to: Block, offset: usize) {
        self.pointers.push((at, to, offset));
    }

    /// The RSC5 file.
    pub fn build(mut self) -> Result<Vec<u8>, ResourceError> {
        let (sys_pages, sys_at) = place_blocks(Pages::system(self.flags), &self.system, SYSTEM_ALIGN, MAX_PAGES)?;
        let kept = if self.keep_graphics { Pages::graphics(self.flags) } else { Pages::default() };
        let room = MAX_PAGES
            .checked_sub(sys_pages.number())
            .ok_or_else(|| ResourceError::Format("the system pages leave no room for graphics".into()))?;
        let (gfx_pages, gfx_at) = place_blocks(kept, &self.graphics, GRAPHICS_ALIGN, room)?;
        let address = |b: Block| {
            if b.graphics { GRAPHICS_BASE + gfx_at[b.index] as u64 } else { SYSTEM_BASE + sys_at[b.index] as u64 }
        };
        let mut graphics = if self.keep_graphics { std::mem::take(&mut self.resource.graphics) } else { Vec::new() };
        fill(&mut graphics, gfx_pages, &self.graphics, &gfx_at);
        fill(&mut self.resource.system, sys_pages, &self.system, &sys_at);
        for &(at, to, into) in &self.pointers {
            let at = match at {
                At::Kept(a) => a,
                At::In(b, offset) => address(b) + offset as u64,
            };
            self.resource.bytes_mut(at, 4)?.copy_from_slice(&(address(to) as u32 + into as u32).to_le_bytes());
        }
        write_rsc5(self.kind, flags(sys_pages, gfx_pages, self.flags), &self.resource.system, &graphics)
    }
}

fn place_blocks(
    kept: Pages,
    blocks: &[Vec<u8>],
    align: usize,
    max_pages: usize,
) -> Result<(Pages, Vec<usize>), ResourceError> {
    let sizes: Vec<usize> = blocks.iter().map(Vec::len).collect();
    place(kept, &sizes, align, max_pages)
}

/// Grows `memory` to its pages and copies the blocks to their places.
fn fill(memory: &mut Vec<u8>, pages: Pages, blocks: &[Vec<u8>], at: &[usize]) {
    memory.resize(pages.size(), 0);
    for (data, &at) in blocks.iter().zip(at) {
        memory[at..at + data.len()].copy_from_slice(data);
    }
}

#[cfg(test)]
mod tests;
