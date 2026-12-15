use super::*;
use rage_formats::texture::{Dimension, Format, Texture};
use rage_resource::{Resource, ResourceError};
use std::path::PathBuf;

fn texture(name: &str, w: u32, h: u32, levels: u32, format: Format) -> Texture {
    let t = Texture {
        name: name.into(),
        width: w,
        height: h,
        depth: 1,
        levels,
        format,
        dimension: Dimension::Texture2D,
        usage: 0,
        data: Vec::new(),
    };
    let size = t.expected_size().unwrap();
    Texture { data: vec![0xAB; size], ..t }
}

fn empty_resource() -> Resource {
    Resource { version: 0, system: Vec::new(), graphics: Vec::new() }
}

#[test]
fn gta5_models_are_told_by_their_last_extension() {
    assert_eq!(gta5_model_ext("x64a.rpf/vehicles/adder.ydr"), Some("ydr"));
    assert_eq!(gta5_model_ext("adder.YFT"), Some("yft"));
    assert_eq!(gta5_model_ext("a/b.c/peds.Ydd"), Some("ydd"));
    assert_eq!(gta5_model_ext("adder.ytd"), None);
    assert_eq!(gta5_model_ext("ydr"), Some("ydr"));
    assert_eq!(gta5_model_ext("adder.ydr.bak"), None);
}

#[test]
fn gta4_models_are_wdr_files() {
    assert!(is_gta4_model("pc/models/x.wdr"));
    assert!(is_gta4_model("X.WDR"));
    assert!(!is_gta4_model("x.wtd"));
    assert!(!is_gta4_model("x.wdr.bak"));
}

#[test]
fn a_model_is_a_wdr_or_a_gta5_drawable() {
    for model in ["a.wdr", "a.ydr", "a.yft", "a.ydd"] {
        assert!(is_model(model), "{model}");
    }
    for other in ["a.ytd", "a.wtd", "a.rpf", "a"] {
        assert!(!is_model(other), "{other}");
    }
}

#[test]
fn the_journal_text_names_the_file_and_the_edit() {
    let set = |n: &str| Edit::Set(texture(n, 4, 4, 1, Format::B8G8R8A8_UNORM));
    assert_eq!(describe("x64a.rpf/adder.ytd", &[set("body")]), "Put texture body into adder.ytd");
    assert_eq!(describe("x64a.rpf/adder.ytd", &[Edit::Remove("body".into())]), "Removed texture body from adder.ytd");
    assert_eq!(
        describe("adder.ytd", &[set("a"), set("b"), Edit::Remove("c".into())]),
        "Changed 3 textures in adder.ytd"
    );
    assert_eq!(describe("adder.ytd", &[]), "Changed 0 textures in adder.ytd");
}

#[test]
fn the_error_for_a_file_outside_archives_names_it() {
    assert_eq!(not_in_archive("a/b.ytd"), "a/b.ytd is not a file inside an archive");
}

#[test]
fn a_loose_file_that_is_no_rdr2_resource_cannot_be_edited() {
    let missing = PathBuf::from("this-file-does-not-exist.ytd");
    let err = edit_node(Node::PlainFile(missing), "lml/x.ytd", &[]).unwrap_err();
    assert_eq!(err.to_string(), "lml/x.ytd is not a file inside an archive");
}

#[test]
fn folders_cannot_be_edited() {
    let err = edit_node(Node::Dir(PathBuf::from(".")), "somewhere", &[]).unwrap_err();
    assert_eq!(err.to_string(), "somewhere is not a file inside an archive");
}

#[test]
fn an_rdr2_result_is_the_header_with_the_new_sizes_and_the_pages() {
    let resource = Resource { version: 2, system: vec![1; 32], graphics: vec![2; 16] };
    let edit = ytd_write::Rdr2Edit { resource, in_place: false, replaced: 1, added: 2, removed: 3 };
    let mut original = b"RSC8".to_vec();
    original.extend(0x1F02u32.to_le_bytes());
    // Old sizes 0x40 and 0x100 with the version in the low nibbles.
    original.extend((0x40u64 | 0x100 << 32 | 2 << 32).to_le_bytes());
    original.extend([9; 24]);
    let result = rdr2_result(original.clone(), edit);
    assert_eq!(&result.file[..8], &original[..8]);
    let flags = u64::from_le_bytes(result.file[8..16].try_into().unwrap());
    assert_eq!(flags, 32 | 16 << 32 | 2 << 32);
    assert_eq!(&result.file[16..], [[1u8; 32].as_slice(), &[2u8; 16]].concat());
    assert_eq!((result.in_place, result.replaced, result.added, result.removed), (false, 1, 2, 3));
}

#[test]
fn rewriting_something_that_is_no_rdr2_dictionary_is_an_error() {
    let err = rdr2_rewrite(&empty_resource(), &[]).err().unwrap();
    assert!(err.to_string().starts_with("reading the texture dictionary"), "{err}");
}

#[test]
fn only_missing_room_is_a_reason_to_skip_a_check() {
    let format = |m: &str| ResourceError::Format(m.into());
    assert!(no_room(&format("the texture does not fit")));
    assert!(no_room(&format("there is no room left")));
    assert!(no_room(&format("all pages are used")));
    assert!(!no_room(&format("bad magic")));
}

#[test]
fn texture_keys_ignore_the_case_of_the_name_only() {
    let a = texture("Body", 4, 4, 1, Format::B8G8R8A8_UNORM);
    let mut b = a.clone();
    b.name = "bODY".into();
    assert_eq!(texture_key(&a), texture_key(&b));
    b.data[0] ^= 1;
    assert_ne!(texture_key(&a), texture_key(&b));
    let (name, w, h, levels, format, _) = texture_key(&a);
    assert_eq!((name.as_str(), w, h, levels, format), ("body", 4, 4, 1, Format::B8G8R8A8_UNORM.0));
}

fn dictionary(textures: Vec<Texture>) -> rage_formats::ytd::TextureDictionary {
    rage_formats::ytd::TextureDictionary {
        textures,
        errors: Vec::new(),
        layout: rage_formats::ytd::Layout::Legacy,
        version: 13,
        root: Vec::new(),
        stored: Vec::new(),
    }
}

#[test]
fn textures_match_in_any_order_and_only_when_all_agree() {
    let a = texture("a", 4, 4, 1, Format::B8G8R8A8_UNORM);
    let b = texture("b", 8, 8, 1, Format::B8G8R8A8_UNORM);
    let dict = dictionary(vec![a.clone(), b.clone()]);
    assert!(textures_match(vec![texture_key(&b), texture_key(&a)], &dict));
    assert!(!textures_match(vec![texture_key(&a)], &dict));
    let mut changed = b.clone();
    changed.data[3] = 0;
    assert!(!textures_match(vec![texture_key(&a), texture_key(&changed)], &dict));
}

#[test]
fn a_file_that_is_no_model_has_nothing_to_check() {
    let verdict = check_model_textures(&empty_resource(), "x64a.rpf/adder.ytd", 0, 0).unwrap();
    assert_eq!(verdict, ModelCheck::NoTextures);
}

#[test]
fn a_model_that_cannot_be_read_is_an_error_not_a_verdict() {
    assert!(check_model_textures(&empty_resource(), "adder.ydr", 0, 0).is_err());
}

#[test]
fn the_textures_of_a_model_that_cannot_be_read_are_none() {
    assert!(gta5_model_textures(&empty_resource(), "adder.ydr").is_none());
    assert!(gta5_model_textures(&empty_resource(), "adder.ytd").is_none());
    assert!(gta4_model_textures(&empty_resource()).is_none());
}

fn picture_file(name: &str, w: u32, h: u32) -> PathBuf {
    let rgba: Vec<u8> = (0..w * h).flat_map(|i| [(i % w * 255 / w) as u8, (i / w * 255 / h) as u8, 80, 255]).collect();
    let dir =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-pictures").join(std::process::id().to_string());
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, rage_formats::png(w, h, &rgba).unwrap()).unwrap();
    path
}

fn stored(format: Format) -> Texture {
    Texture {
        name: "old".into(),
        width: 64,
        height: 32,
        depth: 1,
        levels: 1,
        format,
        dimension: Dimension::Texture2D,
        usage: 20,
        data: Vec::new(),
    }
}

#[test]
fn a_picture_becomes_a_texture_like_the_one_it_replaces() {
    let path = picture_file("like.png", 20, 12);
    let old = stored(Format::BC3_UNORM_SRGB);
    let t = texture_from_file("old", &path, &ImportOptions::default(), Some(&old)).unwrap();
    assert_eq!((t.width, t.height, t.format), (20, 12, Format::BC3_UNORM_SRGB));
    assert_eq!(t.data.len(), t.expected_size().unwrap());
    // Nothing to follow: BC1 for an opaque picture, data (not colour).
    let new = texture_from_file("new", &path, &ImportOptions::default(), None).unwrap();
    assert_eq!(new.format, Format::BC1_UNORM);
}

#[test]
fn import_options_override_the_old_texture() {
    use rage_formats::texture::encode::Codec;
    let path = picture_file("opts.png", 20, 12);
    let old = stored(Format::BC1_UNORM_SRGB);
    let options =
        ImportOptions { codec: Some(Codec::Bc7), size: Some(ImportSize::Same), levels: Some(3), srgb: Some(false) };
    let t = texture_from_file("old", &path, &options, Some(&old)).unwrap();
    assert_eq!((t.width, t.height, t.levels, t.format), (64, 32, 3, Format::BC7_UNORM));
    let options = ImportOptions { size: Some(ImportSize::Same), ..Default::default() };
    assert!(texture_from_file("new", &path, &options, None).is_err());
}

#[test]
fn import_sizes_are_parsed() {
    assert_eq!(ImportSize::parse("256x128"), Some(ImportSize::Pixels(256, 128)));
    assert_eq!(ImportSize::parse("SAME"), Some(ImportSize::Same));
    assert_eq!(ImportSize::parse("big"), None);
    assert_eq!(ImportSize::parse("12x"), None);
}

#[test]
fn a_missing_picture_names_the_file() {
    let err =
        texture_from_file("x", &PathBuf::from("no-such-picture.png"), &ImportOptions::default(), None).unwrap_err();
    assert!(err.to_string().starts_with("reading no-such-picture.png"), "{err}");
}
