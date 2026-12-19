use super::*;
use rage_resource::rsc5::{Pages, flags};

struct Mem(Vec<u8>);

impl Mem {
    fn put(&mut self, at: usize, data: &[u8]) {
        self.0[at..at + data.len()].copy_from_slice(data);
    }
    fn u16s(&mut self, at: usize, v: &[u16]) {
        v.iter().enumerate().for_each(|(i, v)| self.put(at + i * 2, &v.to_le_bytes()));
    }
    fn u32s(&mut self, at: usize, v: &[u32]) {
        v.iter().enumerate().for_each(|(i, v)| self.put(at + i * 4, &v.to_le_bytes()));
    }
    fn floats(&mut self, at: usize, v: &[f32]) {
        v.iter().enumerate().for_each(|(i, v)| self.put(at + i * 4, &v.to_le_bytes()));
    }
}

fn address(at: u32) -> u32 {
    ROOT as u32 + at
}

/// Two squares side by side in 100 m from (200, -100, 0), 10 m high, each in a leaf of its own:
/// vertices 0 1 4 3 and 1 2 5 4, with y up.
fn sample() -> (Resource, u32) {
    let mut m = Mem(vec![0; 0x1000]);
    m.floats(0x40, &[100.0, 100.0, 10.0]);
    for (field, value) in [
        (0x58, address(0x200)),
        (0x60, address(0x280)),
        (0x64, address(0x300)),
        (0x68, 8),
        (0x6C, address(0x400)),
        (0x70, address(0x500)),
        (0x74, address(0x800)),
        (0x78, 6),
        (0x7C, 2),
        (0x80, 77),
        (0x88, 0),
        (0x8C, 1),
    ] {
        m.u32s(field, &[value]);
    }
    // Every 20 m, at half the height.
    for i in 0..6u16 {
        m.u16s(0x200 + usize::from(i) * 6, &[(i % 3) * 13107 + 13107, (i / 3) * 13107, 32768]);
    }
    m.u16s(0x280, &[0, 1, 4, 3, 1, 2, 5, 4]);
    let none = Edge { to: None, kinds: [0, 13] };
    let to = |area, polygon| Edge { to: Some((area, polygon)), kinds: [6, 12] };
    for (k, e) in [none, to(77, 1), none, to(78, 500), none, none, none, to(77, 0)].iter().enumerate() {
        m.u32s(0x300 + k * 8, &edge_words(e));
    }
    let mesh_x = [(1760i16, 1920i16, 19660u16), (1920, 2080, 32767)];
    for (i, (x0, x1, centre)) in mesh_x.into_iter().enumerate() {
        let at = 0x400 + i * 0x28;
        m.u32s(at, &[51 << 26 | 4 << 21 | 0x82, (i as u32 * 4) | 77 << 17 | 3 << 29]);
        m.u16s(at + 0x10, &[x0 as u16, x1 as u16, -800i16 as u16, -640i16 as u16, 40, 41, 5, centre, 6553, 0xCD]);
    }
    for (k, (x0, x1)) in [(200.0, 300.0), (200.0, 240.0), (240.0, 300.0)].into_iter().enumerate() {
        let at = 0x500 + k * 0x40;
        m.floats(at, &[x0, -100.0, 0.0]);
        m.floats(at + 0x10, &[x1, 0.0, 10.0]);
        if k > 0 {
            let leaf = 0x600 + k * 0x10;
            m.u32s(at + 0x2C, &[address(leaf as u32)]);
            m.u32s(leaf, &[0, address(0x700 + k as u32 * 0x10), 0, 1]);
            m.u16s(0x700 + k * 0x10, &[k as u16 - 1]);
        }
    }
    m.u32s(0x530, &[address(0x540), address(0x580)]);
    m.u16s(0x800, &[13107, 0, 0, 77, 0, 65535, 65535, 65535, 78, 9, 0x4002]);
    let pages = Pages { count: 16, shift: 0 };
    assert_eq!(m.0.len(), pages.size());
    (Resource { version: TYPE, system: m.0, graphics: vec![] }, flags(pages, Pages::default(), 0))
}

fn changed(text: &str) -> Resource {
    let (res, flags) = sample();
    Resource::from_rsc5(&from_text(&res, flags, text).unwrap().unwrap()).unwrap()
}

#[test]
fn a_mesh_is_read() {
    let mesh = parse(&sample().0).unwrap();
    assert_eq!((mesh.area, mesh.vertices.len(), mesh.polygons.len()), (77, 6, 2));
    assert_eq!(mesh.vertices[5][..2], [260.0, -80.0]);
    let p = &mesh.polygons[0];
    assert_eq!((p.flags, p.extra, p.kind, p.vertices.as_slice()), (0x82, 5, 3, [0, 1, 4, 3].as_slice()));
    assert_eq!([p.edges[0].to, p.edges[1].to, p.edges[3].to], [None, Some((77, 1)), Some((78, 500))]);
    let l = mesh.links[0];
    assert_eq!((l.ends[1].position, l.ends[1].area, l.ends[1].polygon), ([300.0, 0.0, 10.0], 78, 9));
    assert_eq!((l.kind, l.heading), (2, 0x40));
}

#[test]
fn the_text_changes_nothing_by_itself() {
    let (res, flags) = sample();
    let text = parse(&res).unwrap().to_text();
    assert!(text.contains("\npolygon 0 000082 0005 3\n  edge 0 - - 0 13\n  edge 1 77 1 6 12\n"), "{text}");
    assert_eq!(from_text(&res, flags, &text).unwrap(), None);
    let checked = check(&res, flags).unwrap();
    assert_eq!((checked.polygons, checked.links, checked.other_bounds, checked.other_places), (2, 1, 0, 0));
}

#[test]
fn flags_edges_and_links_are_changed() {
    let text = "polygon 1 1fffff 0007 1\nedge 3 - - 0 13\nedge 0 90 3 1 12\n\
                link 0 220 -100 5 77 1 300 0 10 78 9 1 5\n";
    let back = changed(text);
    let (old, new) = (parse(&sample().0).unwrap(), parse(&back).unwrap());
    let p = &new.polygons[1];
    assert_eq!((p.flags, p.extra, p.kind), (0x1F_FFFF, 7, 1));
    assert_eq!((p.edges[3].to, p.edges[0].to, p.edges[0].kinds), (None, Some((90, 3)), [1, 12]));
    assert_eq!((new.links[0].ends[0].polygon, new.links[0].kind, new.links[0].heading), (1, 1, 5));
    assert!((new.links[0].ends[0].position[2] - 5.0).abs() < 1e-3);
    assert_eq!((&new.polygons[0], &new.vertices), (&old.polygons[0], &old.vertices));
    assert_eq!(back.system.len(), sample().0.system.len());
}

#[test]
fn moved_vertices_take_boxes_and_the_tree_along() {
    let (res, _) = sample();
    // Lower and to the side: polygon 0 now reaches into the second leaf.
    let back = changed("vertex 4 250 -70 1\n");
    let mesh = parse(&back).unwrap();
    assert!(mesh.vertices[4].iter().zip([250.0, -70.0, 1.0]).all(|(a, b): (&f32, f32)| (a - b).abs() < 2e-3));
    let polygon = pointer(&back, ROOT + 0x6C).unwrap();
    let bounds = numbers::<6>(&back, polygon + 0x10).unwrap().map(|v| v as i16);
    assert_eq!((bounds[0], bounds[2], bounds[5]), (1760, -800, 41));
    assert!(bounds[1].abs_diff(2000) <= 1 && bounds[3].abs_diff(-560) <= 1 && bounds[4].abs_diff(8) <= 1, "{bounds:?}");
    let lists = |res: &Resource| {
        let mut all: Vec<_> = leaves(res).unwrap().into_iter().map(|l| (l.area[0] as i32, l.polygons)).collect();
        all.sort();
        all
    };
    assert_eq!(lists(&res), [(200, vec![0]), (240, vec![1])]);
    assert_eq!(lists(&back), [(200, vec![0]), (240, vec![0, 1])]);
    assert_eq!(mesh.polygons, parse(&res).unwrap().polygons);
}

#[test]
fn what_does_not_fit_is_refused() {
    let (res, flags) = sample();
    let refused = |text: &str| from_text(&res, flags, text).unwrap_err().to_string();
    assert!(refused("\nvertex 6 1 2 3").contains("line 2: there is no vertex 6"));
    assert!(refused("vertex 0 1 2").contains("expected"));
    assert!(refused("vertex 0 400 -50 1").contains("outside"));
    assert!(refused("vertex 0 NaN 0 0").contains("position"));
    assert!(refused("vertex 4 220 -100 5\nvertex 1 220 -60 5").contains("turned over"));
    assert!(refused("polygon 2 0 0 0").contains("no polygon 2"));
    assert!(refused("polygon 1 200000 0 0").contains("hexadecimal"));
    assert!(refused("polygon 1 0 0 8").contains("below 8"));
    assert!(refused("edge 0 - - 0 0").contains("before any polygon"));
    assert!(refused("polygon 1 0 0 0\nedge 4 - - 0 0").contains("no edge 4"));
    assert!(refused("polygon 1 0 0 0\nedge 0 77 2 0 0").contains("no polygon 2 in area 77"));
    assert!(refused("polygon 1 0 0 0\nedge 0 5 65535 0 0").contains("cannot lead to polygon 65535"));
    assert!(refused("link 0 1 2 3").contains("expected"));
    assert!(refused("cover 0").contains("\"cover\""));
}

#[test]
fn files_of_another_form_are_refused() {
    let broken = |at: usize, value: u32| {
        let (mut res, _) = sample();
        res.system[at..at + 4].copy_from_slice(&value.to_le_bytes());
        parse(&res).unwrap_err().to_string()
    };
    assert!(broken(0x68, 9).contains("no polygon"));
    assert!(broken(0x280, 6).contains("not there"));
    assert!(broken(0x304, 0).contains("edge"));
    assert!(broken(0x400, 0).contains("0 vertices"));
    assert!(broken(0x404, 1).contains("polygon 0"));
    assert!(broken(0x80, 4095).contains("area 4095"));
    assert!(broken(0x78, 1 << 30).contains("bytes"));
    let (mut res, _) = sample();
    res.version = 2;
    assert!(parse(&res).is_err());
}
