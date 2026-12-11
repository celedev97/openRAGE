use super::*;

fn location(archive: &str, chain: &[u32]) -> Location {
    Location { archive: archive.into(), chain: chain.to_vec() }
}

#[test]
fn an_index_needs_its_header() {
    assert!(TextureIndex::from_text("").is_none());
    assert!(TextureIndex::from_text("openrage-rdr2-textures 2\nD\ta\t1\n").is_none());
    assert!(TextureIndex::from_text("D\ta.rpf\t1\n").is_none());
    let empty = TextureIndex::from_text("openrage-rdr2-textures 1\n").unwrap();
    assert!(empty.textures.is_empty() && empty.dictionaries.is_empty());
}

#[test]
fn the_text_form_lists_dictionaries_then_sorted_textures() {
    let mut index = TextureIndex::default();
    index.dictionaries.push(location("textures_0.rpf", &[0x1234, 0xabcd_ef01]));
    index.dictionaries.push(location("x64/dlc.rpf", &[]));
    index.textures.insert("zebra".into(), 1);
    index.textures.insert("apple".into(), 0);
    assert_eq!(
        index.to_text(),
        "openrage-rdr2-textures 1\nD\ttextures_0.rpf\t00001234/abcdef01\nD\tx64/dlc.rpf\t\nT\tapple\t0\nT\tzebra\t1\n"
    );
}

#[test]
fn damaged_lines_of_an_index_are_skipped() {
    let text = "openrage-rdr2-textures 1\nD\ta.rpf\t00000001/zz/00000002\nD\tb.rpf\nT\tname\tnot-a-number\n\
                T\tgood\t0\nX\tunknown\t1\nT\tonly-two\n\n";
    let index = TextureIndex::from_text(text).unwrap();
    assert_eq!(index.dictionaries, [location("a.rpf", &[1, 2])]);
    assert_eq!(index.textures.len(), 1);
    assert_eq!(index.find("GOOD"), Some(&index.dictionaries[0]));
}

#[test]
fn a_texture_of_a_missing_dictionary_is_not_found() {
    let mut index = TextureIndex::default();
    index.textures.insert("lost".into(), 3);
    assert!(index.find("lost").is_none());
    assert!(index.find("never-heard-of").is_none());
    assert!(index.find_hash(rage_core::hash::joaat("lost")).is_none());
    assert_eq!(index.name_of(rage_core::hash::joaat("lost")), Some("lost"), "the name is known, the dictionary is not");
    assert_eq!(index.name_of(1), None);
}

#[test]
fn textures_are_found_by_the_hash_of_their_lower_case_name() {
    let mut index = TextureIndex::default();
    index.dictionaries.push(location("a.rpf", &[7]));
    index.textures.insert("hair_gen_999".into(), 0);
    assert_eq!(index.find_hash(rage_core::hash::joaat("HAIR_GEN_999")), Some(&index.dictionaries[0]));
}

#[test]
fn a_name_list_gives_words_for_metadata() {
    let words = words_in(
        "// shader names\npowerGridId\nblendAgeLayer=3\n  \nab\nbad word\nprops/p_chair01x.ydr\npowerGridId\n",
    );
    assert_eq!(words, ["powerGridId", "blendAgeLayer", "props/p_chair01x.ydr", "p_chair01x.ydr", "p_chair01x"]);
}

#[test]
fn listed_words_name_hashes_in_metadata() {
    rage_formats::names::register_words(words_in("openrageEntityFlag2\nprops/openrage_prop_rock.ydr\n"));
    let field = rage_core::hash::jenkins_bytes(b"openrageEntityFlag2");
    assert_eq!(rage_formats::names::field(field), "openrageEntityFlag2");
    assert_eq!(rage_formats::names::value(rage_core::hash::joaat("openrage_prop_rock")), "openrage_prop_rock");
}
