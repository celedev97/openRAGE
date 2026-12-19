//! Whether written metadata says what the XML it was written from says.

use std::collections::HashSet;

use rage_core::hash::joaat;
use roxmltree::{Document, Node};

/// Checks that everything `wanted` says is in `read`, the XML read back from the written file:
/// the same elements, attributes and text. Spelling does not matter (white space, numbers,
/// a name or its hash) and `read` may say more, as the fields `wanted` leaves out are there as zero.
/// The first difference is the error.
pub(super) fn says_all(wanted: &str, read: &str) -> Result<(), String> {
    let (wanted, read) = (parse(wanted)?, parse(read)?);
    element(wanted.root_element(), read.root_element(), "")
}

fn parse(xml: &str) -> Result<Document<'_>, String> {
    let options = roxmltree::ParsingOptions { nodes_limit: u32::MAX, ..Default::default() };
    Document::parse_with_options(xml, options).map_err(|e| e.to_string())
}

fn element(wanted: Node, read: Node, path: &str) -> Result<(), String> {
    let path = format!("{path}/{}", wanted.tag_name().name());
    for attribute in wanted.attributes() {
        let found = read.attributes().find(|a| same_name(a.name(), attribute.name()));
        if !found.is_some_and(|a| same_text(attribute.value(), a.value())) {
            return Err(format!("{path}: attribute {} is not as written", attribute.name()));
        }
    }
    if !same_text(&own_text(wanted), &own_text(read)) {
        return Err(format!("{path}: the text is not as written"));
    }
    children(wanted, read, &path)
}

/// The children of `wanted` are each in `read`, in the order of the file and by name; the lists
/// (`Item`) are as long as written.
fn children(wanted: Node, read: Node, path: &str) -> Result<(), String> {
    let (items, found) = (count(wanted), count(read));
    if items != found {
        return Err(format!("{path}: {items} items written, {found} read back"));
    }
    let mut used = HashSet::new();
    for child in wanted.children().filter(Node::is_element) {
        let at = read
            .children()
            .filter(Node::is_element)
            .enumerate()
            .find(|(i, c)| !used.contains(i) && same_name(c.tag_name().name(), child.tag_name().name()));
        let Some((i, other)) = at else {
            return Err(format!("{path}/{}: not found when read back", child.tag_name().name()));
        };
        used.insert(i);
        element(child, other, path)?;
    }
    Ok(())
}

fn count(node: Node) -> usize {
    node.children().filter(|c| c.is_element() && c.tag_name().name() == "Item").count()
}

/// The text of `node` itself, not of its children.
fn own_text(node: Node) -> String {
    node.children().filter(Node::is_text).filter_map(|t| t.text()).collect::<Vec<_>>().join(" ")
}

/// The words of the texts are the same one by one, as names or numbers.
fn same_text(a: &str, b: &str) -> bool {
    let (mut a, mut b) = (a.split_whitespace(), b.split_whitespace());
    loop {
        match (a.next(), b.next()) {
            (None, None) => return true,
            (Some(x), Some(y)) if same_word(x, y) => {}
            _ => return false,
        }
    }
}

/// The same word, number (as the file keeps it: a float) or name (or its hash).
fn same_word(a: &str, b: &str) -> bool {
    let number = |s: &str| s.trim_end_matches(',').parse::<f32>().ok();
    a == b
        || number(a).is_some_and(|x| number(b) == Some(x))
        || same_name(a.trim_end_matches(','), b.trim_end_matches(','))
}

/// The same name, or one is the hash of the other (`hash_89ABCDEF`).
fn same_name(a: &str, b: &str) -> bool {
    a == b || hash(a) == hash(b)
}

fn hash(name: &str) -> u32 {
    name.strip_prefix("hash_")
        .filter(|hex| hex.len() == 8)
        .and_then(|hex| u32::from_str_radix(hex, 16).ok())
        .unwrap_or_else(|| joaat(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_said_back_whatever_its_spelling() {
        let wanted = "<A name=\"x\"><b value=\"1\"/><c>  1 2.50 \n hash_0000D431 </c><Item>q</Item></A>";
        let read = "<A name=\"x\"><z value=\"0\"/><c>1 2.5 hash_0000D431</c><b value=\"1.0\"/><Item>q</Item></A>";
        assert_eq!(says_all(wanted, read), Ok(()));
        let name = format!("<A><c>hash_{:08X}</c></A>", joaat("room"));
        assert_eq!(says_all(&name, "<A><c>Room</c></A>"), Ok(()));
    }

    #[test]
    fn what_is_missing_or_changed_is_an_error() {
        let wanted = "<A><b value=\"1\"/><Item>q</Item></A>";
        assert!(says_all(wanted, "<A><b value=\"2\"/><Item>q</Item></A>").is_err());
        assert!(says_all(wanted, "<A><Item>q</Item></A>").is_err());
        assert!(says_all(wanted, "<A><b value=\"1\"/><Item>q</Item><Item>r</Item></A>").is_err());
        assert!(says_all(wanted, "<A><b value=\"1\"/><Item>r</Item></A>").is_err());
    }
}
