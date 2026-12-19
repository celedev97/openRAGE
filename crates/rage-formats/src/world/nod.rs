//! GTA IV path nodes (`nodes<area>.nod`): the roads and footpaths traffic and
//! peds follow, with their links. Read and written, also as text.
//!
//! The map is cut into 8 × 8 areas, a file each. Little endian:
//!
//! * header: u32 number of nodes, of those for vehicles (they come first) and
//!   for peds, and of links;
//! * node (32 bytes): `0x00` an address left over from the game's tools, `0x04`
//!   u32 0, `0x08` u16 area, `0x0A` u16 its number in the file, `0x0C` hash of
//!   the street's name, `0x10` u16 0x7FFE, `0x12` u16 its first link, `0x14`
//!   i16 x and y in eighths of a metre, `0x18` i16 z in 128ths, then six
//!   bytes of flags whose meaning is only known in part: the lower half of the
//!   fifth is the number of links;
//! * link (8 bytes): u16 area and u16 number of the node it leads to, u8 its
//!   length in metres, u8 lanes, u16 flags.
//!
//! Checked on the 192 files of the game and its episodes. Links of other
//! areas name nodes by their number, so numbers of existing nodes must stay.

use std::fmt::Write;

const HEADER: usize = 0x10;
const NODE: usize = 0x20;
const LINK: usize = 8;
const UNUSED_COST: u16 = 0x7FFE;
/// Parts of a metre positions are stored in.
const XY: f32 = 8.0;
const Z: f32 = 128.0;
const MAX_LINKS: usize = 15;

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct NodError(String);

fn bad(msg: impl Into<String>) -> NodError {
    NodError(msg.into())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// The area and number of the node it leads to.
    pub area: u16,
    pub node: u16,
    /// Metres.
    pub length: u8,
    pub lanes: u8,
    pub flags: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    address: u32,
    /// Hash of the street's name (0: none).
    pub street: u32,
    position: [i16; 3],
    /// The number of links in them is that of `links`.
    pub flags: [u8; 6],
    pub links: Vec<Link>,
}

impl Node {
    pub fn position(&self) -> [f32; 3] {
        let [x, y, z] = self.position.map(f32::from);
        [x / XY, y / XY, z / Z]
    }
}

/// The nodes of an area.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PathNodes {
    /// The area's number (of no meaning without nodes).
    pub area: u16,
    pub vehicles: Vec<Node>,
    pub peds: Vec<Node>,
}

fn u16_at(d: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([d[at], d[at + 1]])
}

fn u32_at(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}

/// Reads a `.nod` file; what is not known is refused.
pub fn parse(d: &[u8]) -> Result<PathNodes, NodError> {
    if d.len() < HEADER {
        return Err(bad("not a path node file"));
    }
    let [nodes, vehicles, peds, links] = [0, 4, 8, 12].map(|at| u32_at(d, at) as usize);
    let size = nodes.checked_mul(NODE).zip(links.checked_mul(LINK)).and_then(|(n, l)| n.checked_add(l));
    if size.and_then(|s| s.checked_add(HEADER)) != Some(d.len()) || vehicles.checked_add(peds) != Some(nodes) {
        return Err(bad(format!("{nodes} nodes and {links} links do not fill {} bytes", d.len())));
    }
    let area = if nodes > 0 { u16_at(d, HEADER + 0x08) } else { 0 };
    let links_at = HEADER + nodes * NODE;
    let mut next = 0;
    let mut all = Vec::with_capacity(nodes);
    for (i, n) in d[HEADER..links_at].as_chunks::<NODE>().0.iter().enumerate() {
        let count = usize::from(n[0x1E] & 0xF);
        let known = (u32_at(n, 0x04), u16_at(n, 0x08), usize::from(u16_at(n, 0x0A)), u16_at(n, 0x10));
        if known != (0, area, i, UNUSED_COST) || usize::from(u16_at(n, 0x12)) != next || next + count > links {
            return Err(bad(format!("node {i} has a form that is not known")));
        }
        let own = d[links_at + next * LINK..][..count * LINK].as_chunks::<LINK>().0.iter().map(|l| Link {
            area: u16_at(l, 0),
            node: u16_at(l, 2),
            length: l[4],
            lanes: l[5],
            flags: u16_at(l, 6),
        });
        all.push(Node {
            address: u32_at(n, 0x00),
            street: u32_at(n, 0x0C),
            position: [0x14, 0x16, 0x18].map(|at| u16_at(n, at) as i16),
            flags: [n[0x1A], n[0x1B], n[0x1C], n[0x1D], n[0x1E], n[0x1F]],
            links: own.collect(),
        });
        next += count;
    }
    if next != links {
        return Err(bad(format!("{} links belong to no node", links - next)));
    }
    let peds = all.split_off(vehicles);
    Ok(PathNodes { area, vehicles: all, peds })
}

impl PathNodes {
    fn nodes(&self) -> impl Iterator<Item = &Node> {
        self.vehicles.iter().chain(&self.peds)
    }

    /// The file.
    pub fn write(&self) -> Result<Vec<u8>, NodError> {
        let links: usize = self.nodes().map(|n| n.links.len()).sum();
        let nodes = self.vehicles.len() + self.peds.len();
        if nodes > usize::from(u16::MAX) || links > usize::from(u16::MAX) {
            return Err(bad(format!("{nodes} nodes with {links} links are too many")));
        }
        let mut out = Vec::with_capacity(HEADER + nodes * NODE + links * LINK);
        for n in [nodes, self.vehicles.len(), self.peds.len(), links] {
            out.extend((n as u32).to_le_bytes());
        }
        let mut first = 0u16;
        for (i, n) in self.nodes().enumerate() {
            if n.links.len() > MAX_LINKS {
                return Err(bad(format!("node {i} has {} links, at most {MAX_LINKS} are possible", n.links.len())));
            }
            out.extend(n.address.to_le_bytes());
            out.extend([0; 4]);
            out.extend(self.area.to_le_bytes());
            out.extend((i as u16).to_le_bytes());
            out.extend(n.street.to_le_bytes());
            out.extend(UNUSED_COST.to_le_bytes());
            out.extend(first.to_le_bytes());
            out.extend(n.position.iter().flat_map(|v| v.to_le_bytes()));
            let mut flags = n.flags;
            flags[4] = flags[4] & 0xF0 | n.links.len() as u8;
            out.extend(flags);
            first += n.links.len() as u16;
        }
        for l in self.nodes().flat_map(|n| &n.links) {
            out.extend(l.area.to_le_bytes());
            out.extend(l.node.to_le_bytes());
            out.extend([l.length, l.lanes]);
            out.extend(l.flags.to_le_bytes());
        }
        Ok(out)
    }

    /// The nodes as text ([`from_text`] reads it).
    pub fn to_text(&self) -> String {
        let mut out = String::from(TEXT_HEADER);
        // Writing to a string does not fail.
        let _ = writeln!(out, "area {}", self.area);
        for (i, n) in self.nodes().enumerate() {
            let kind = if i < self.vehicles.len() { "vehicle" } else { "ped" };
            let ([x, y, z], f) = (n.position(), n.flags);
            let _ = writeln!(
                out,
                "{kind} {i} {x} {y} {z} {:08x} {:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
                n.street, f[0], f[1], f[2], f[3], f[4], f[5]
            );
            for l in &n.links {
                let _ = writeln!(out, "  link {} {} {} {} {:04x}", l.area, l.node, l.length, l.lanes, l.flags);
            }
        }
        out
    }
}

const TEXT_HEADER: &str = "\
# GTA IV path nodes (.nod). Put them back with `openrage text FILE --import`.
# vehicle|ped NUMBER X Y Z STREET FLAGS, then its links: link AREA NODE LENGTH LANES FLAGS
# Nodes are numbered from 0, those of vehicles first. Links, also of other areas, name a node by its number:
# numbers of nodes that are there must stay the same.
";

fn number<T: std::str::FromStr>(word: &str) -> Result<T, String> {
    word.parse().map_err(|_| format!("{word:?} does not fit here"))
}

fn hex(word: &str, digits: usize) -> Result<u64, String> {
    let value = (word.len() == digits).then(|| u64::from_str_radix(word, 16).ok()).flatten();
    value.ok_or_else(|| format!("{word:?} are not {digits} hexadecimal digits"))
}

/// A coordinate in the parts it is stored in.
fn coordinate(word: &str, parts: f32) -> Result<i16, String> {
    let value = (number::<f32>(word)? * parts).round();
    let fits = (f32::from(i16::MIN)..=f32::from(i16::MAX)).contains(&value);
    if fits { Ok(value as i16) } else { Err(format!("{word} is outside of the map")) }
}

fn node_line(words: &[&str]) -> Result<Node, String> {
    let [_, x, y, z, street, flags] = words else { return Err("expected NUMBER X Y Z STREET FLAGS".into()) };
    let flags = hex(flags, 12)?.to_be_bytes();
    Ok(Node {
        address: 0,
        street: hex(street, 8)? as u32,
        position: [coordinate(x, XY)?, coordinate(y, XY)?, coordinate(z, Z)?],
        flags: [flags[2], flags[3], flags[4], flags[5], flags[6], flags[7]],
        links: Vec::new(),
    })
}

fn link_line(words: &[&str]) -> Result<Link, String> {
    let [area, node, length, lanes, flags] = words else { return Err("expected AREA NODE LENGTH LANES FLAGS".into()) };
    Ok(Link {
        area: number(area)?,
        node: number(node)?,
        length: number(length)?,
        lanes: number(lanes)?,
        flags: hex(flags, 4)? as u16,
    })
}

fn text_line(words: &[&str], out: &mut PathNodes) -> Result<(), String> {
    match words[0] {
        "area" => out.area = number(words.get(1).ok_or("expected a number")?)?,
        kind @ ("vehicle" | "ped") => {
            let next = out.vehicles.len() + out.peds.len();
            if number::<usize>(words.get(1).unwrap_or(&""))? != next {
                return Err(format!("this has to be node {next}"));
            }
            let node = node_line(&words[1..])?;
            if kind == "ped" {
                out.peds.push(node);
            } else if out.peds.is_empty() {
                out.vehicles.push(node);
            } else {
                return Err("the nodes of vehicles come before those of peds".into());
            }
        }
        "link" => {
            let last = if out.peds.is_empty() { out.vehicles.last_mut() } else { out.peds.last_mut() };
            last.ok_or("a link before any node")?.links.push(link_line(&words[1..])?);
        }
        other => return Err(format!("{other:?} is not known")),
    }
    Ok(())
}

/// Reads the text form. What the text does not have (left-over addresses) is
/// taken from the nodes of `original`.
pub fn from_text(text: &str, original: &PathNodes) -> Result<PathNodes, NodError> {
    let mut out = PathNodes { area: original.area, ..Default::default() };
    for (i, line) in text.lines().enumerate() {
        let words: Vec<&str> = line.split_whitespace().collect();
        if words.first().is_some_and(|w| !w.starts_with('#')) {
            text_line(&words, &mut out).map_err(|what| bad(format!("line {}: {what}", i + 1)))?;
        }
    }
    let nodes = out.vehicles.len() + out.peds.len();
    for (i, node) in out.nodes().enumerate() {
        if let Some(l) = node.links.iter().find(|l| l.area == out.area && usize::from(l.node) >= nodes) {
            return Err(bad(format!("node {i} has a link to node {}, which is not there", l.node)));
        }
    }
    for (new, old) in out.vehicles.iter_mut().zip(&original.vehicles).chain(out.peds.iter_mut().zip(&original.peds)) {
        new.address = old.address;
        // The text shows the number of links as part of the flags.
        new.flags[4] = new.flags[4] & 0xF0 | new.links.len().min(MAX_LINKS) as u8;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(area: u16, node: u16) -> Link {
        Link { area, node, length: 12, lanes: 9, flags: 0xC040 }
    }

    fn node(address: u32, position: [i16; 3], links: Vec<Link>) -> Node {
        Node { address, street: 0xBF5D_DF97, position, flags: [1, 0xB3, 15, 5, 0x90 | links.len() as u8, 0x84], links }
    }

    fn sample() -> PathNodes {
        PathNodes {
            area: 29,
            vehicles: vec![
                node(0x146D_0520, [100, -33, 129], vec![link(29, 1), link(30, 700)]),
                node(0x146D_0540, [0, 0, 0], vec![link(29, 0)]),
            ],
            peds: vec![node(0x146D_0560, [8, 16, -128], vec![])],
        }
    }

    #[test]
    fn files_read_back_as_written() {
        let file = sample().write().unwrap();
        assert_eq!(file.len(), HEADER + 3 * NODE + 3 * LINK);
        assert_eq!(parse(&file).unwrap(), sample());
        assert_eq!(sample().vehicles[0].position(), [12.5, -4.125, 129.0 / 128.0]);
        assert_eq!(parse(&[0; 16]).unwrap().write().unwrap(), [0; 16], "areas without roads");
    }

    #[test]
    fn the_text_form_keeps_everything() {
        let text = sample().to_text();
        assert!(
            text.contains("\nvehicle 0 12.5 -4.125 1.0078125 bf5ddf97 01b30f059284\n  link 29 1 12 9 c040\n"),
            "{text}"
        );
        assert_eq!(from_text(&text, &sample()).unwrap(), sample());
    }

    #[test]
    fn nodes_and_links_are_changed_and_added() {
        let mut text = sample().to_text().replace("vehicle 1 0 0 0", "vehicle 1 3.3 0 -1");
        text += "ped 3 1 2 3 00000000 000000000000\n  link 29 2 5 0 0000\n  link 29 0 5 0 0000\n";
        let new = from_text(&text, &sample()).unwrap();
        let back = parse(&new.write().unwrap()).unwrap();
        assert_eq!(back.vehicles[1].position(), [3.25, 0.0, -1.0]);
        assert_eq!((back.peds.len(), back.peds[1].links.len(), back.peds[1].flags[4]), (2, 2, 2));
        assert_eq!(back.vehicles[0], sample().vehicles[0]);
    }

    #[test]
    fn what_does_not_fit_is_refused() {
        let refused = |text: &str| from_text(text, &sample()).unwrap_err().to_string();
        assert!(refused("ped 1 0 0 0 00000000 000000000000").contains("node 0"));
        assert!(refused("link 1 1 1 1 0000").contains("before any node"));
        assert!(refused("ped 0 0 0 0 00000000 000000000000\nvehicle 1 0 0 0 00000000 000000000000").contains("line 2"));
        assert!(refused("ped 0 9000 0 0 00000000 000000000000").contains("outside"));
        assert!(refused("ped 0 0 0 0 0 000000000000").contains("8 hexadecimal"));
        assert!(refused("ped 0 0 0").contains("expected"));
        assert!(refused("ped 0 0 0 0 00000000 000000000000\nlink 29 1 1 1 0000").contains("not there"));
        assert!(refused("tree").contains("\"tree\""));
        let mut many = sample();
        many.peds[0].links = vec![link(1, 1); 16];
        assert!(many.write().unwrap_err().to_string().contains("16 links"));
        let mut file = sample().write().unwrap();
        file[HEADER + 0x10] = 0;
        assert!(parse(&file).unwrap_err().to_string().contains("node 0"));
        assert!(parse(&file[..40]).is_err());
        assert!(parse(&[]).is_err());
    }
}
