//! Names behind the hashes in metadata files (field, structure and enum names),
//! plus names an application registers at run time (model and texture names, …).
//!
//! The built-in list comes from CodeWalker's `MetaNames` (MIT licence, see NOTICE).

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

use rage_core::hash::{jenkins_bytes, joaat};

/// One name per line, hashed case-sensitively; `name hash` lines give the hash.
const LIST: &str = include_str!("meta_names.txt");

fn builtin() -> &'static HashMap<u32, &'static str> {
    static TABLE: OnceLock<HashMap<u32, &'static str>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut map = HashMap::new();
        for line in LIST.lines().filter(|l| !l.is_empty() && !l.starts_with('#')) {
            match line.split_once(' ') {
                Some((name, hash)) => {
                    if let Ok(h) = u32::from_str_radix(hash, 16) {
                        map.insert(h, name);
                    }
                }
                None => {
                    map.insert(jenkins_bytes(line.as_bytes()), line);
                }
            }
        }
        map
    })
}

fn extra() -> &'static RwLock<HashMap<u32, String>> {
    static EXTRA: OnceLock<RwLock<HashMap<u32, String>>> = OnceLock::new();
    EXTRA.get_or_init(Default::default)
}

/// Makes more names known (hashed with the usual lowercase joaat), e.g. the
/// model and texture names found in the game's archives.
///
/// The registry is process-wide and only grows: every later lookup in the
/// process (XML export of metadata, model names, …) sees these names.
/// Registering is optional; without it, unknown hashes print as hex.
pub fn register<I, S>(names: I)
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut map = extra().write().unwrap_or_else(|e| e.into_inner());
    for name in names {
        let name = name.as_ref();
        map.entry(joaat(name)).or_insert_with(|| name.to_owned());
    }
}

fn exact() -> &'static RwLock<HashMap<u32, String>> {
    static EXACT: OnceLock<RwLock<HashMap<u32, String>>> = OnceLock::new();
    EXACT.get_or_init(Default::default)
}

/// Makes a list of words known that may be either kind of name: asset names
/// (hashed in lowercase, like [`register`]) or structure and field names (hashed
/// as written, like the built-in list). RDR2 metadata names its fields with
/// hashes of names that CodeWalker's list, made for GTA V, does not have.
///
/// Like [`register`], the registry is process-wide and only grows.
pub fn register_words<I, S>(words: I)
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut map = exact().write().unwrap_or_else(|e| e.into_inner());
    let mut lower = extra().write().unwrap_or_else(|e| e.into_inner());
    for word in words {
        let word = word.as_ref();
        lower.entry(joaat(word)).or_insert_with(|| word.to_owned());
        // A name without capitals hashes the same either way.
        if word.bytes().any(|b| b.is_ascii_uppercase()) {
            map.entry(jenkins_bytes(word.as_bytes())).or_insert_with(|| word.to_owned());
        }
    }
}

/// How many names were registered with [`register`].
pub fn registered() -> usize {
    extra().read().map(|m| m.len()).unwrap_or(0)
}

/// A registered name for `hash`, if reading it back (with `back`) gives the
/// same hash: a word with capitals is known under two hashes (as written and
/// in lowercase), and printing it for the wrong one would change the hash when
/// the XML is converted back.
fn registered_name(hash: u32, back: fn(&str) -> u32) -> Option<String> {
    let from_exact = || exact().read().ok().and_then(|m| m.get(&hash).cloned());
    let from_extra = || extra().read().ok().and_then(|m| m.get(&hash).cloned());
    [from_extra(), from_exact()].into_iter().flatten().find(|name| back(name) == hash)
}

/// A structure, field or enum name: the known name or `hash_XXXXXXXX`; empty for 0.
pub fn field(hash: u32) -> String {
    if hash == 0 {
        return String::new();
    }
    builtin()
        .get(&hash)
        .map(|s| (*s).to_owned())
        .or_else(|| registered_name(hash, parse))
        .unwrap_or_else(|| format!("hash_{hash:08X}"))
}

/// A hash value stored in a field (usually a model, texture or other asset
/// name): like [`field`] but registered names win.
pub fn value(hash: u32) -> String {
    if hash == 0 {
        return String::new();
    }
    registered_name(hash, parse_value)
        .or_else(|| builtin().get(&hash).map(|s| (*s).to_owned()))
        .unwrap_or_else(|| format!("hash_{hash:08X}"))
}

/// Built-in names to their hashes (a name listed under several hashes keeps the first).
fn builtin_reverse() -> &'static HashMap<&'static str, u32> {
    static TABLE: OnceLock<HashMap<&'static str, u32>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut by_hash: Vec<(u32, &str)> = builtin().iter().map(|(h, n)| (*h, *n)).collect();
        by_hash.sort_unstable();
        let mut map = HashMap::new();
        for (h, n) in by_hash {
            map.entry(n).or_insert(h);
        }
        map
    })
}

/// The hash behind text written by [`value`]: `hash_XXXXXXXX`, a registered
/// or built-in name, or else the lowercase joaat of the text (how the games
/// hash asset names), so a new name typed into the XML gets its usual hash.
pub fn parse_value(text: &str) -> u32 {
    if let Some(h) = text.strip_prefix("hash_").and_then(|h| u32::from_str_radix(h, 16).ok()) {
        return h;
    }
    if text.is_empty() {
        return 0;
    }
    let lower = joaat(text);
    if extra().read().ok().is_some_and(|m| m.get(&lower).is_some_and(|n| n == text)) {
        return lower;
    }
    if let Some(h) = builtin_reverse().get(text) {
        return *h;
    }
    let exact_hash = jenkins_bytes(text.as_bytes());
    if exact().read().ok().is_some_and(|m| m.get(&exact_hash).is_some_and(|n| n == text)) {
        return exact_hash;
    }
    lower
}

/// The hash a name in the XML stands for (`hash_XXXXXXXX` or a name).
pub fn parse(text: &str) -> u32 {
    match text.strip_prefix("hash_").and_then(|h| u32::from_str_radix(h, 16).ok()) {
        Some(h) => h,
        None if text.is_empty() => 0,
        None => {
            let exact = jenkins_bytes(text.as_bytes());
            let known = builtin().get(&exact).is_some_and(|n| *n == text)
                || self::exact().read().ok().is_some_and(|m| m.get(&exact).is_some_and(|n| n == text));
            if known { exact } else { joaat(text) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_names() {
        assert_eq!(field(jenkins_bytes(b"CMapData")), "CMapData");
        assert_eq!(field(jenkins_bytes(b"AABB")), "AABB");
        assert_eq!(field(jenkins_bytes(b"aabb")), "aabb");
        assert_eq!(field(1), "hash_00000001");
        assert_eq!(field(0), "");
        assert_eq!(parse("hash_00000001"), 1);
        assert_eq!(parse("AABB"), jenkins_bytes(b"AABB"));
        assert_eq!(parse("adder"), 0xB779_A091);
        for h in [jenkins_bytes(b"CMapData"), jenkins_bytes(b"aabb"), 0x1234_5678, 0] {
            assert_eq!(parse_value(&value(h)), h);
        }
        assert_eq!(parse_value("adder"), 0xB779_A091);
    }

    #[test]
    fn registered_words_name_fields_as_written_and_values_in_lowercase() {
        register_words(["openrageFieldWord", "openrage_lower_word"]);
        let field_hash = jenkins_bytes(b"openrageFieldWord");
        assert_eq!(field(field_hash), "openrageFieldWord");
        assert_eq!(parse("openrageFieldWord"), field_hash);
        assert_eq!(parse_value("openrageFieldWord"), joaat("openrageFieldWord"), "a value is an asset name");
        assert_eq!(value(joaat("openrageFieldWord")), "openrageFieldWord");
        assert_eq!(field(joaat("openrage_lower_word")), "openrage_lower_word");
        assert_eq!(parse("openrage_lower_word"), joaat("openrage_lower_word"));
    }

    #[test]
    fn a_registered_name_is_printed_only_where_it_reads_back_to_the_same_hash() {
        register_words(["OpenrageRoundTrip"]);
        let as_written = jenkins_bytes(b"OpenrageRoundTrip");
        let lowercase = joaat("OpenrageRoundTrip");
        assert_ne!(as_written, lowercase);
        // A field is hashed as written, a value in lowercase.
        assert_eq!(field(as_written), "OpenrageRoundTrip");
        assert_eq!(value(lowercase), "OpenrageRoundTrip");
        // The other hash of the same word stays a hash instead of changing on the way back.
        assert_eq!(value(as_written), format!("hash_{as_written:08X}"));
        assert_eq!(field(lowercase), format!("hash_{lowercase:08X}"));
        for h in [as_written, lowercase] {
            assert_eq!(parse(&field(h)), h);
            assert_eq!(parse_value(&value(h)), h);
        }
    }

    #[test]
    fn registered_names() {
        register(["openrage_test_model"]);
        assert_eq!(value(joaat("openrage_test_model")), "openrage_test_model");
    }
}
