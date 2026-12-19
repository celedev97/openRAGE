use super::*;
use crate::rsc5_header;

fn pages(count: u32, shift: u32) -> Pages {
    Pages { count, shift }
}

#[test]
fn main_pages_come_first_then_halves_down_to_one() {
    let p = pages(2 << 4 | 0b1011, 1);
    let b = 512;
    let ranges = [0..16 * b, 16 * b..32 * b, 32 * b..40 * b, 40 * b..42 * b, 42 * b..43 * b];
    assert_eq!(p.ranges(), ranges);
    assert_eq!((p.number(), p.size()), (5, 43 * b));
    assert!(p.contain(0..16 * b));
    assert!(!p.contain(15 * b..17 * b));
}

#[test]
fn flags_round_trip() {
    let (s, g) = (pages(0x123, 5), pages(0x7F0, 9));
    let f = flags(s, g, 0xFFFF_FFFF);
    assert_eq!((Pages::system(f), Pages::graphics(f)), (s, g));
    assert_eq!(f >> 30, 3);
    assert_eq!(crate::rsc5_sizes(f), (s.size(), g.size()));
}

/// Every block in one page, none on another or on what was there, and the old pages still whole.
fn check(kept: Pages, sizes: &[usize], align: usize, max: usize) -> Pages {
    let (p, at) = place(kept, sizes, align, max).unwrap();
    assert!(p.number() <= max && p.count <= 0x7FF);
    let mut blocks: Vec<_> = at.iter().zip(sizes).map(|(&a, &s)| a..a + s).collect();
    for b in &blocks {
        assert!(b.start.is_multiple_of(align) && b.start >= kept.size(), "{b:?}");
    }
    blocks.extend(kept.ranges());
    for b in &blocks {
        assert!(p.contain(b.clone()), "{b:?} crosses a page of {p:?}");
    }
    blocks.sort_by_key(|b| b.start);
    assert!(blocks.windows(2).all(|w| w[0].end <= w[1].start), "blocks overlap");
    p
}

#[test]
fn blocks_never_cross_a_page() {
    let mut seed = 1u32;
    let mut next = |max: usize| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        (seed >> 8) as usize % max + 1
    };
    for round in 0..300 {
        let sizes: Vec<usize> = (0..next(40)).map(|_| next(if round % 3 == 0 { 300_000 } else { 5000 })).collect();
        let kept = match round % 4 {
            0 => Pages::default(),
            1 => pages(next(0x60) as u32, 0),
            2 => pages(next(0x7FF) as u32, next(5) as u32),
            _ => pages(0x7FF, 3),
        };
        check(kept, &sizes, if round % 2 == 0 { 16 } else { 256 }, 128);
    }
}

#[test]
fn nothing_added_changes_nothing() {
    let kept = pages(0x1A, 4);
    assert_eq!(place(kept, &[], 16, 128).unwrap(), (kept, Vec::new()));
}

#[test]
fn the_last_page_is_only_as_large_as_needed() {
    let p = check(Pages::default(), &[4096, 200], 16, 128);
    assert_eq!(p, pages(17, 0));
    // A block as large as a page makes the pages larger.
    assert!(check(Pages::default(), &[5 << 20], 256, 128).size() >= 5 << 20);
}

#[test]
fn what_cannot_fit_is_refused() {
    assert!(place(Pages::default(), &[200 << 20], 16, 128).is_err());
    assert!(place(Pages::default(), &[4096; 4], 16, 0).is_err());
}

fn resource() -> (Resource, u32) {
    let f = flags(pages(3, 0), pages(5, 0), 0xC000_0000);
    (Resource { version: 110, system: vec![1; 3 * 256], graphics: vec![2; 5 * 256] }, f)
}

#[test]
fn added_blocks_are_pointed_at_and_the_original_stays() {
    let (res, f) = resource();
    let mut e = Rsc5Editor::new(&res, f).unwrap();
    let name = e.add_system(b"name\0".to_vec());
    let list = e.add_system(vec![0; 8]);
    let data = e.add_graphics(vec![9; 9000]);
    e.point(At::Kept(SYSTEM_BASE + 8), list);
    e.point(At::In(list, 0), name);
    e.point(At::In(list, 4), data);
    let file = e.build().unwrap();
    let (kind, f2) = rsc5_header(&file).unwrap();
    assert_eq!((kind, f2 >> 30), (110, 3));
    let back = Resource::from_rsc5(&file).unwrap();
    assert_eq!(back.system[..8], res.system[..8]);
    assert_eq!(back.system[12..768], res.system[12..]);
    assert_eq!(back.graphics[..1280], res.graphics[..]);
    let list = u64::from(back.u32(SYSTEM_BASE + 8).unwrap());
    assert_eq!(back.string(u64::from(back.u32(list).unwrap())).unwrap(), "name");
    let data = u64::from(back.u32(list + 4).unwrap());
    assert_eq!(back.bytes(data, 9000).unwrap(), [9; 9000]);
    let at = (data - GRAPHICS_BASE) as usize;
    assert!(Pages::graphics(f2).contain(at..at + 9000));
}

#[test]
fn graphics_memory_can_be_laid_out_anew() {
    let (res, f) = resource();
    let mut e = Rsc5Editor::new(&res, f).unwrap().without_graphics();
    let data = e.add_graphics(vec![7; 100]);
    e.point(At::Kept(SYSTEM_BASE), data);
    let back = Resource::from_rsc5(&e.build().unwrap()).unwrap();
    assert_eq!(back.u32(SYSTEM_BASE).unwrap(), 0x6000_0000);
    assert_eq!((back.graphics[0], back.graphics.len()), (7, 256));
}

#[test]
fn an_untouched_resource_is_written_as_it_was() {
    let (res, f) = resource();
    let file = Rsc5Editor::new(&res, f).unwrap().build().unwrap();
    assert_eq!(rsc5_header(&file), Some((110, f)));
    let back = Resource::from_rsc5(&file).unwrap();
    assert!(back.system == res.system && back.graphics == res.graphics);
}

#[test]
fn flags_of_another_resource_are_refused() {
    let (res, f) = resource();
    assert!(Rsc5Editor::new(&res, f + 1).is_err());
    let (mut e, outside) = (Rsc5Editor::new(&res, f).unwrap(), SYSTEM_BASE + 0x10_0000);
    let b = e.add_system(vec![0; 4]);
    e.point(At::Kept(outside), b);
    assert!(e.build().is_err());
}
