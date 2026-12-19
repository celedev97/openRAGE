//! GTA IV navigation meshes (`.wnv`, RSC5 resource type 1): the polygons peds
//! walk on. Read, also as text, and changed in place.
//!
//! A file covers a square of 100 m (or a boat). Its root:
//!
//! * `0x40` the size (3 floats), `0x58` vertices, `0x60` the polygons' vertex
//!   numbers (u16), `0x64` their edges, `0x68` the number of both, `0x6C`
//!   polygons, `0x70` the search tree, `0x74` links, `0x78` the numbers of
//!   vertices and (`0x7C`) polygons, `0x80` the area, `0x88` the number of
//!   cover points in the tree, `0x8C` that of links;
//! * vertex: three u16, parts of the size from the tree's lowest corner on;
//! * polygon (40 bytes): `0x00` flags (21 bits) and the number of vertices
//!   (5 bits), `0x04` u16 its first vertex number, `0x06` u16 the area
//!   (from bit 1 on) and a kind (3 bits), `0x10` its box: least and greatest
//!   x, y and z, i16 in eighths of a metre, `0x1C` u16 whose meaning is not
//!   known, `0x1E` its centre, two u16 like those of vertices;
//! * edge (8 bytes), from a vertex to the next: u32 the area (12 bits), a kind
//!   (4 bits) and the number of the polygon behind it; u32 the area, the
//!   polygon (16 bits) and another kind. Without a neighbour area and polygon
//!   have all bits set;
//! * node of the tree (64 bytes): two corners, `0x2C` the data of a leaf,
//!   `0x30` four children. A leaf: `0x04` the numbers of the polygons that
//!   reach into it, `0x08` cover points, `0x0C` u16 how many of each;
//! * link (22 bytes; ladders and the like): twice a position (as vertices),
//!   area and polygon, then u8 a kind and u8 a heading.
//!
//! Checked on the 3,620 meshes of the main game. Other meshes name polygons by
//! their numbers, so polygons are neither added nor removed. Cover points are
//! kept as they are.

use std::fmt::Write;

use rage_resource::rsc5::{At, Rsc5Editor};
use rage_resource::{Resource, ResourceError};

/// Resource type of navigation meshes.
pub const TYPE: u32 = 1;

const ROOT: u64 = Resource::ROOT;
const VERTEX: u64 = 6;
const EDGE: u64 = 8;
const POLYGON: u64 = 0x28;
const LINK: u64 = 22;
const FLAGS: u32 = (1 << 21) - 1;
const MAX_AREA: u16 = 0xFFE;
const FULL: f64 = 65535.0;
/// Parts of a metre the boxes of polygons are stored in.
const BOX: f64 = 8.0;
const MAX_NODES: usize = 1 << 12;

fn bad(msg: impl Into<String>) -> ResourceError {
    ResourceError::Format(msg.into())
}

/// The polygon behind an edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edge {
    /// Its area and number; `None` at the border of where peds can go.
    pub to: Option<(u16, u16)>,
    pub kinds: [u8; 2],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Polygon {
    pub flags: u32,
    /// A value whose meaning is not known.
    pub extra: u16,
    pub kind: u8,
    /// Numbers of its vertices.
    pub vertices: Vec<u16>,
    /// What is behind the edge from each vertex to the next.
    pub edges: Vec<Edge>,
}

/// An end of a [`Link`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct End {
    pub position: [f32; 3],
    pub area: u16,
    pub polygon: u16,
}

/// A way between polygons that do not touch, like a ladder.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Link {
    pub ends: [End; 2],
    pub kind: u8,
    pub heading: u8,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NavMesh {
    pub area: u16,
    /// The lowest corner of what it covers, and its size.
    pub corner: [f32; 3],
    pub size: [f32; 3],
    pub vertices: Vec<[f32; 3]>,
    pub polygons: Vec<Polygon>,
    pub links: Vec<Link>,
    pub cover_points: usize,
}

/// A leaf of the search tree.
struct Leaf {
    at: u64,
    /// Least x and y, greatest x and y.
    area: [f64; 4],
    polygons: Vec<u16>,
}

fn f32_at(res: &Resource, at: u64) -> Result<f32, ResourceError> {
    res.u32(at).map(f32::from_bits)
}

fn vector(res: &Resource, at: u64) -> Result<[f32; 3], ResourceError> {
    Ok([f32_at(res, at)?, f32_at(res, at + 4)?, f32_at(res, at + 8)?])
}

fn pointer(res: &Resource, at: u64) -> Result<u64, ResourceError> {
    res.u32(at).map(u64::from)
}

fn numbers<const N: usize>(res: &Resource, at: u64) -> Result<[u16; N], ResourceError> {
    let mut out = [0; N];
    for (i, n) in out.iter_mut().enumerate() {
        *n = res.u16(at + i as u64 * 2)?;
    }
    Ok(out)
}

/// The number of things at a root field, which have to fit the file.
fn count(res: &Resource, field: u64) -> Result<u64, ResourceError> {
    let n = res.u32(ROOT + field)?;
    if n as usize > res.system.len() {
        return Err(bad(format!("{n} things in a file of {} bytes", res.system.len())));
    }
    Ok(n.into())
}

fn read_edge(res: &Resource, at: u64) -> Result<Edge, ResourceError> {
    let (a, b) = (res.u32(at)?, res.u32(at + 4)?);
    let (area, polygon) = ((a & 0xFFF) as u16, (a >> 16) as u16);
    if (b & 0xFFF, b >> 12 & 0xFFFF) != (area.into(), polygon.into()) || (area == 0xFFF) != (polygon == 0xFFFF) {
        return Err(bad("an edge has a form that is not known"));
    }
    Ok(Edge { to: (area != 0xFFF).then_some((area, polygon)), kinds: [(a >> 12 & 0xF) as u8, (b >> 28) as u8] })
}

fn edge_words(e: &Edge) -> [u32; 2] {
    let (area, polygon) = e.to.map_or((0xFFF, 0xFFFF), |(a, p)| (u32::from(a), u32::from(p)));
    let [a, b] = e.kinds.map(u32::from);
    [area | a << 12 | polygon << 16, area | polygon << 12 | b << 28]
}

impl NavMesh {
    fn place(&self, v: [u16; 3]) -> [f32; 3] {
        std::array::from_fn(|k| (f64::from(v[k]) / FULL * f64::from(self.size[k]) + f64::from(self.corner[k])) as f32)
    }

    /// A position as it is stored.
    fn stored(&self, p: [f32; 3]) -> Result<[u16; 3], String> {
        let mut out = [0; 3];
        for k in 0..3 {
            let (from, size) = (f64::from(self.corner[k]), f64::from(self.size[k]));
            let part = if size > 0.0 { (f64::from(p[k]) - from) / size } else { f64::from(p[k]) - from };
            if !(-1e-5..=1.0 + 1e-5).contains(&part) {
                return Err(format!("{} is outside of this mesh ({from} to {})", p[k], from + size));
            }
            out[k] = (part * FULL).round() as u16;
        }
        Ok(out)
    }

    fn corners<'a>(&'a self, polygon: &'a Polygon) -> impl Iterator<Item = [f64; 3]> + 'a {
        polygon.vertices.iter().map(|v| self.vertices[usize::from(*v)].map(f64::from))
    }

    /// Twice the area of a polygon seen from above.
    fn area_of(&self, polygon: &Polygon) -> f64 {
        let corners: Vec<_> = self.corners(polygon).collect();
        let next = corners.iter().cycle().skip(1);
        corners.iter().zip(next).map(|(a, b)| a[0] * b[1] - a[1] * b[0]).sum()
    }

    /// The box of a polygon and its centre, as stored.
    fn bounds(&self, polygon: &Polygon) -> ([i16; 6], [u16; 2]) {
        let mut bounds = [0; 6];
        let mut centre = [0; 2];
        for k in 0..3 {
            let along = || self.corners(polygon).map(|c| c[k]);
            bounds[k * 2] = (along().fold(f64::INFINITY, f64::min) * BOX).floor() as i16;
            bounds[k * 2 + 1] = (along().fold(f64::NEG_INFINITY, f64::max) * BOX).ceil() as i16;
            if k < 2 {
                let middle = along().sum::<f64>() / polygon.vertices.len() as f64;
                centre[k] = ((middle - f64::from(self.corner[k])) / f64::from(self.size[k]) * FULL) as u16;
            }
        }
        (bounds, centre)
    }

    /// Whether a polygon reaches into a rectangle (more than touching it):
    /// there is no line along a side of one of them with both on other sides.
    fn reaches(&self, polygon: &Polygon, [x0, y0, x1, y1]: [f64; 4]) -> bool {
        let corners: Vec<[f64; 3]> = self.corners(polygon).collect();
        let square = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
        let sides = corners.iter().zip(corners.iter().cycle().skip(1)).map(|(a, b)| [b[1] - a[1], a[0] - b[0]]);
        sides.chain([[1.0, 0.0], [0.0, 1.0]]).filter(|n| *n != [0.0, 0.0]).all(|[nx, ny]| {
            let span = |values: &mut dyn Iterator<Item = f64>| {
                values.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)))
            };
            let a = span(&mut corners.iter().map(|c| c[0] * nx + c[1] * ny));
            let b = span(&mut square.iter().map(|c| c[0] * nx + c[1] * ny));
            a.1.min(b.1) - a.0.max(b.0) > 1e-3 * nx.hypot(ny)
        })
    }
}

fn read_polygon(res: &Resource, at: u64, i: usize, area: u16, first: u64) -> Result<Polygon, ResourceError> {
    let (word, start, owner) = (res.u32(at)?, res.u16(at + 4)?, res.u16(at + 6)?);
    // Numbers of more than 16 bits are stored without their upper part.
    if start != first as u16 || owner & 0x1FFF != area << 1 {
        return Err(bad(format!("polygon {i} has a form that is not known")));
    }
    let count = u64::from(word >> 21 & 0x1F);
    if count < 3 {
        return Err(bad(format!("polygon {i} has {count} vertices")));
    }
    let (list, edges) = (pointer(res, ROOT + 0x60)?, pointer(res, ROOT + 0x64)?);
    let own = first..first + count;
    Ok(Polygon {
        flags: word & FLAGS,
        extra: res.u16(at + 0x1C)?,
        kind: (owner >> 13) as u8,
        vertices: own.clone().map(|k| res.u16(list + k * 2)).collect::<Result<_, _>>()?,
        edges: own.map(|k| read_edge(res, edges + k * EDGE)).collect::<Result<_, _>>()?,
    })
}

fn read_link(res: &Resource, at: u64, mesh: &NavMesh) -> Result<Link, ResourceError> {
    let w: [u16; 11] = numbers(res, at)?;
    let end = |k: usize| End { position: mesh.place([w[k], w[k + 1], w[k + 2]]), area: w[k + 3], polygon: w[k + 4] };
    let [kind, heading] = w[10].to_le_bytes();
    Ok(Link { ends: [end(0), end(5)], kind, heading })
}

/// Reads a navigation mesh; what is not known is refused.
pub fn parse(res: &Resource) -> Result<NavMesh, ResourceError> {
    if res.version != TYPE {
        return Err(bad(format!("resource type {} is not a navigation mesh", res.version)));
    }
    let area = res.u32(ROOT + 0x80)?;
    let mut mesh = NavMesh {
        area: u16::try_from(area).ok().filter(|a| *a <= MAX_AREA).ok_or_else(|| bad(format!("area {area}")))?,
        corner: vector(res, pointer(res, ROOT + 0x70)?)?,
        size: vector(res, ROOT + 0x40)?,
        vertices: Vec::new(),
        polygons: Vec::new(),
        links: Vec::new(),
        cover_points: count(res, 0x88)? as usize,
    };
    if !mesh.corner.iter().chain(&mesh.size).all(|v| v.is_finite()) || mesh.size.iter().any(|s| *s < 0.0) {
        return Err(bad("a mesh without a size"));
    }
    let vertices = pointer(res, ROOT + 0x58)?;
    for i in 0..count(res, 0x78)? {
        mesh.vertices.push(mesh.place(numbers(res, vertices + i * VERTEX)?));
    }
    let polygons = pointer(res, ROOT + 0x6C)?;
    let mut first = 0;
    for i in 0..count(res, 0x7C)? {
        let polygon = read_polygon(res, polygons + i * POLYGON, i as usize, mesh.area, first)?;
        if polygon.vertices.iter().any(|v| usize::from(*v) >= mesh.vertices.len()) {
            return Err(bad(format!("polygon {i} names a vertex that is not there")));
        }
        first += polygon.vertices.len() as u64;
        mesh.polygons.push(polygon);
    }
    if first != count(res, 0x68)? {
        return Err(bad("vertex numbers that belong to no polygon"));
    }
    let links = pointer(res, ROOT + 0x74)?;
    for i in 0..count(res, 0x8C)? {
        let link = read_link(res, links + i * LINK, &mesh)?;
        mesh.links.push(link);
    }
    Ok(mesh)
}

fn leaves(res: &Resource) -> Result<Vec<Leaf>, ResourceError> {
    let mut out = Vec::new();
    let mut open = vec![pointer(res, ROOT + 0x70)?];
    let mut nodes = 0;
    while let Some(node) = open.pop() {
        nodes += 1;
        if nodes > MAX_NODES {
            return Err(bad("a search tree without an end"));
        }
        let (low, high) = (vector(res, node)?, vector(res, node + 0x10)?);
        let data = pointer(res, node + 0x2C)?;
        if data != 0 {
            let list = pointer(res, data + 0x04)?;
            let polygons = (0..u64::from(res.u16(data + 0x0C)?)).map(|k| res.u16(list + k * 2));
            out.push(Leaf {
                at: data,
                area: [low[0], low[1], high[0], high[1]].map(f64::from),
                polygons: polygons.collect::<Result<_, _>>()?,
            });
        }
        for k in 0..4 {
            open.extend(Some(pointer(res, node + 0x30 + k * 4)?).filter(|p| *p != 0));
        }
    }
    Ok(out)
}

const HEADER: &str = "\
# A GTA IV navigation mesh (.wnv). Put it back with `openrage text FILE --import`.
# vertex NUMBER X Y Z
# polygon NUMBER FLAGS EXTRA KIND, then the polygon behind each of its edges:
#   edge NUMBER AREA POLYGON KIND KIND   (`edge NUMBER - - KIND KIND`: nothing behind it)
# link NUMBER, then twice X Y Z AREA POLYGON, then KIND HEADING
# What is left out here stays as it is. Vertices, polygons and links are changed, not added or removed.
";

impl NavMesh {
    /// The mesh as text ([`from_text`] reads it).
    pub fn to_text(&self) -> String {
        let mut out = String::from(HEADER);
        // Writing to a string does not fail.
        let _ = writeln!(out, "# area {}, {} cover points (not shown)", self.area, self.cover_points);
        for (i, [x, y, z]) in self.vertices.iter().enumerate() {
            let _ = writeln!(out, "vertex {i} {x} {y} {z}");
        }
        for (i, p) in self.polygons.iter().enumerate() {
            let corners: Vec<String> = p.vertices.iter().map(u16::to_string).collect();
            let _ = writeln!(out, "# vertices {}", corners.join(" "));
            let _ = writeln!(out, "polygon {i} {:06x} {:04x} {}", p.flags, p.extra, p.kind);
            for (k, e) in p.edges.iter().enumerate() {
                let to = e.to.map_or("- -".into(), |(area, polygon)| format!("{area} {polygon}"));
                let _ = writeln!(out, "  edge {k} {to} {} {}", e.kinds[0], e.kinds[1]);
            }
        }
        for (i, l) in self.links.iter().enumerate() {
            let _ = write!(out, "link {i}");
            for End { position: [x, y, z], area, polygon } in l.ends {
                let _ = write!(out, " {x} {y} {z} {area} {polygon}");
            }
            let _ = writeln!(out, " {} {}", l.kind, l.heading);
        }
        out
    }
}

fn number<T: std::str::FromStr>(word: &str) -> Result<T, String> {
    word.parse().map_err(|_| format!("{word:?} does not fit here"))
}

fn small(word: &str, below: u8) -> Result<u8, String> {
    let value = number::<u8>(word)?;
    if value < below { Ok(value) } else { Err(format!("{word} is not below {below}")) }
}

fn hex(word: &str, most: u32) -> Result<u32, String> {
    let value = u32::from_str_radix(word, 16).ok().filter(|v| *v <= most);
    value.ok_or_else(|| format!("{word:?} is not a hexadecimal number up to {most:x}"))
}

fn position(words: &[&str]) -> Result<[f32; 3], String> {
    let mut out = [0.0; 3];
    for (value, word) in out.iter_mut().zip(words) {
        *value = number::<f32>(word)?;
    }
    out.iter().all(|v| v.is_finite()).then_some(out).ok_or_else(|| "not a position".into())
}

impl NavMesh {
    /// Area and number of a polygon; those of this mesh must be there.
    fn target(&self, area: &str, polygon: &str) -> Result<(u16, u16), String> {
        let (area, polygon) = (number::<u16>(area)?, number::<u16>(polygon)?);
        if area > MAX_AREA || (area == self.area && usize::from(polygon) >= self.polygons.len()) {
            return Err(format!("there is no polygon {polygon} in area {area}"));
        }
        Ok((area, polygon))
    }

    /// Takes over a line; `polygon` is the one edges belong to.
    fn line(&mut self, words: &[&str], polygon: &mut Option<usize>) -> Result<(), String> {
        let index = |count: usize| {
            let i = number::<usize>(words.get(1).unwrap_or(&""))?;
            if i < count { Ok(i) } else { Err(format!("there is no {} {i} here", words[0])) }
        };
        let expected = |what: &str| Err(format!("expected {} NUMBER {what}", words[0]));
        match words[0] {
            "vertex" => {
                let i = index(self.vertices.len())?;
                if words.len() != 5 {
                    return expected("X Y Z");
                }
                self.vertices[i] = position(&words[2..])?;
            }
            "polygon" => {
                let i = index(self.polygons.len())?;
                let [_, _, flags, extra, kind] = words else { return expected("FLAGS EXTRA KIND") };
                let p = &mut self.polygons[i];
                (p.flags, p.extra, p.kind) = (hex(flags, FLAGS)?, hex(extra, 0xFFFF)? as u16, small(kind, 8)?);
                *polygon = Some(i);
            }
            "edge" => {
                let p = polygon.ok_or("an edge before any polygon")?;
                let k = index(self.polygons[p].edges.len())?;
                let [_, _, area, to, a, b] = words else { return expected("AREA POLYGON KIND KIND") };
                let to = if (*area, *to) == ("-", "-") { None } else { Some(self.target(area, to)?) };
                // The file marks an open edge with this number; "- -" says so.
                if to.is_some_and(|(_, polygon)| polygon == 0xFFFF) {
                    return Err("an edge cannot lead to polygon 65535; an open edge is \"- -\"".into());
                }
                self.polygons[p].edges[k] = Edge { to, kinds: [small(a, 16)?, small(b, 16)?] };
            }
            "link" => {
                let i = index(self.links.len())?;
                if words.len() != 14 {
                    return expected("X Y Z AREA POLYGON X Y Z AREA POLYGON KIND HEADING");
                }
                let end = |w: &[&str]| -> Result<End, String> {
                    let (area, polygon) = self.target(w[3], w[4])?;
                    Ok(End { position: position(&w[..3])?, area, polygon })
                };
                let ends = [end(&words[2..7])?, end(&words[7..12])?];
                self.links[i] = Link { ends, kind: number(words[12])?, heading: number(words[13])? };
            }
            other => return Err(format!("{other:?} is not known")),
        }
        Ok(())
    }
}

/// Puts what the text says into the file with this content and RSC5 flags;
/// `None` if that changes nothing.
pub fn from_text(res: &Resource, flags: u32, text: &str) -> Result<Option<Vec<u8>>, ResourceError> {
    let before = parse(res)?;
    let mut after = before.clone();
    let mut polygon = None;
    for (i, line) in text.lines().enumerate() {
        let words: Vec<&str> = line.split_whitespace().collect();
        if words.first().is_some_and(|w| !w.starts_with('#')) {
            after.line(&words, &mut polygon).map_err(|what| bad(format!("line {}: {what}", i + 1)))?;
        }
    }
    if after == before { Ok(None) } else { write(res, flags, &before, &after).map(Some) }
}

fn put(res: &mut Resource, at: u64, values: &[u16]) -> Result<(), ResourceError> {
    let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
    res.bytes_mut(at, bytes.len())?.copy_from_slice(&bytes);
    Ok(())
}

/// Writes what differs between the meshes into the file.
fn write(res: &Resource, flags: u32, before: &NavMesh, after: &NavMesh) -> Result<Vec<u8>, ResourceError> {
    let mut e = Rsc5Editor::new(res, flags)?;
    let vertices = pointer(res, ROOT + 0x58)?;
    let mut moved = vec![false; after.vertices.len()];
    for (i, v) in after.vertices.iter().enumerate().filter(|(i, v)| before.vertices[*i] != **v) {
        let stored = after.stored(*v).map_err(|what| bad(format!("vertex {i}: {what}")))?;
        put(&mut e.resource, vertices + i as u64 * VERTEX, &stored)?;
        moved[i] = true;
    }
    write_polygons(&mut e, before, after, &moved)?;
    let links = pointer(res, ROOT + 0x74)?;
    for (i, l) in after.links.iter().enumerate().filter(|(i, l)| before.links[*i] != **l) {
        let at = links + i as u64 * LINK;
        for (end, old, at) in [(l.ends[0], before.links[i].ends[0], at), (l.ends[1], before.links[i].ends[1], at + 10)]
        {
            if end.position != old.position {
                let stored = after.stored(end.position).map_err(|what| bad(format!("link {i}: {what}")))?;
                put(&mut e.resource, at, &stored)?;
            }
            put(&mut e.resource, at + 6, &[end.area, end.polygon])?;
        }
        put(&mut e.resource, at + 20, &[u16::from_le_bytes([l.kind, l.heading])])?;
    }
    e.build()
}

fn write_polygons(e: &mut Rsc5Editor, before: &NavMesh, after: &NavMesh, moved: &[bool]) -> Result<(), ResourceError> {
    let (polygons, edges) = (pointer(&e.resource, ROOT + 0x6C)?, pointer(&e.resource, ROOT + 0x64)?);
    let mut first = 0;
    let mut reshaped = Vec::new();
    for (i, (new, old)) in after.polygons.iter().zip(&before.polygons).enumerate() {
        let at = polygons + i as u64 * POLYGON;
        if (new.flags, new.extra, new.kind) != (old.flags, old.extra, old.kind) {
            let word = e.resource.u32(at)? & !FLAGS | new.flags;
            put(&mut e.resource, at, &[word as u16, (word >> 16) as u16])?;
            put(&mut e.resource, at + 0x06, &[after.area << 1 | u16::from(new.kind) << 13])?;
            put(&mut e.resource, at + 0x1C, &[new.extra])?;
        }
        for (k, edge) in new.edges.iter().enumerate().filter(|(k, edge)| old.edges[*k] != **edge) {
            let words = edge_words(edge).map(|w| [w as u16, (w >> 16) as u16]);
            put(&mut e.resource, edges + (first + k as u64) * EDGE, words.as_flattened())?;
        }
        first += new.vertices.len() as u64;
        if new.vertices.iter().any(|v| moved[usize::from(*v)]) {
            if after.area_of(new) <= 0.0 && before.area_of(old) > 0.0 {
                return Err(bad(format!("polygon {i} would be turned over: its vertices go round the other way")));
            }
            let (bounds, centre) = after.bounds(new);
            put(&mut e.resource, at + 0x10, &bounds.map(|v| v as u16))?;
            put(&mut e.resource, at + 0x1E, &centre)?;
            reshaped.push((i as u16, new));
        }
    }
    // The search tree has to find moved polygons where they are now, too.
    for leaf in if reshaped.is_empty() { Vec::new() } else { leaves(&e.resource)? } {
        let new = reshaped.iter().filter(|(i, p)| !leaf.polygons.contains(i) && after.reaches(p, leaf.area));
        let mut list: Vec<u16> = new.map(|(i, _)| *i).chain(leaf.polygons.iter().copied()).collect();
        if list.len() > leaf.polygons.len() {
            list.sort_unstable();
            let count = u16::try_from(list.len()).map_err(|_| bad("too many polygons in one place"))?;
            put(&mut e.resource, leaf.at + 0x0C, &[count])?;
            let block = e.add_system(list.iter().flat_map(|i| i.to_le_bytes()).collect());
            e.point(At::Kept(leaf.at + 0x04), block);
        }
    }
    Ok(())
}

/// What [`check`] compared.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Checked {
    pub polygons: usize,
    pub vertices: usize,
    pub links: usize,
    pub cover_points: usize,
    /// Polygons whose stored box or centre is not the one this module computes.
    pub other_bounds: usize,
    /// Polygons missing in a part of the search tree this module says they reach into.
    pub other_places: usize,
}

impl std::ops::AddAssign for Checked {
    fn add_assign(&mut self, o: Self) {
        self.polygons += o.polygons;
        self.vertices += o.vertices;
        self.links += o.links;
        self.cover_points += o.cover_points;
        self.other_bounds += o.other_bounds;
        self.other_places += o.other_places;
    }
}

/// The text must change nothing, and the mesh with every value written anew
/// must be the same file content.
pub fn check(res: &Resource, flags: u32) -> Result<Checked, ResourceError> {
    let mesh = parse(res)?;
    if from_text(res, flags, &mesh.to_text())?.is_some() {
        return Err(bad("the text of the navigation mesh changes it"));
    }
    // Everything is different from a mesh of other values.
    let mut other = mesh.clone();
    other.polygons.iter_mut().for_each(|p| {
        p.flags ^= 1;
        p.edges.iter_mut().for_each(|e| e.kinds[0] ^= 1);
    });
    other.links.iter_mut().for_each(|l| l.kind ^= 1);
    let back = Resource::from_rsc5(&write(res, flags, &other, &mesh)?)?;
    if back.system != res.system {
        return Err(bad("the navigation mesh differs after writing"));
    }
    for (i, v) in mesh.vertices.iter().enumerate() {
        // Where a mesh is nearly flat, several stored heights are the same number.
        if mesh.place(mesh.stored(*v).map_err(bad)?) != *v {
            return Err(bad(format!("vertex {i} is stored in another way")));
        }
    }
    let polygons = pointer(res, ROOT + 0x6C)?;
    let mut checked = Checked {
        polygons: mesh.polygons.len(),
        vertices: mesh.vertices.len(),
        links: mesh.links.len(),
        cover_points: mesh.cover_points,
        ..Default::default()
    };
    for (i, p) in mesh.polygons.iter().enumerate() {
        let at = polygons + i as u64 * POLYGON;
        let (bounds, centre) = mesh.bounds(p);
        let near = numbers::<6>(res, at + 0x10)?.iter().zip(bounds).all(|(a, b)| (*a as i16).abs_diff(b) <= 2)
            && numbers::<2>(res, at + 0x1E)?.iter().zip(centre).all(|(a, b)| a.abs_diff(b) <= 2);
        checked.other_bounds += usize::from(!near);
    }
    for leaf in leaves(res)? {
        let listed: std::collections::HashSet<u16> = leaf.polygons.iter().copied().collect();
        let missing = mesh.polygons.iter().enumerate();
        checked.other_places +=
            missing.filter(|(i, p)| !listed.contains(&(*i as u16)) && mesh.reaches(p, leaf.area)).count();
    }
    Ok(checked)
}

#[cfg(test)]
mod tests;
