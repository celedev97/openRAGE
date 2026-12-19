use super::super::*;
use crate::util::test_support::*;

fn value<'a>(meta: &'a Meta, key: &str) -> &'a str {
    meta.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str()).unwrap_or_default()
}

#[test]
fn a_picture_file_shows_its_format_its_size_and_the_picture() {
    let s = Scratch::new("preview-pictures");
    let png = rage_formats::png(2, 1, &[255, 0, 0, 255, 0, 255, 0, 255]).unwrap();
    let path = s.write("shot.png", &png);
    let (meta, body, image) = load_preview(PreviewSource::DiskFile(path), None);
    assert_eq!((value(&meta, "Format"), value(&meta, "Size"), body.as_str()), ("PNG image", "2 × 1", ""));
    assert_eq!(image, Some((2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255])));

    // A picture that is none says so instead of showing its bytes.
    let broken = s.write("broken.jpg", b"not a picture");
    let (meta, _, image) = load_preview(PreviewSource::DiskFile(broken), None);
    assert!(image.is_none() && !value(&meta, "Error").is_empty());
    let missing = s.path().join("gone.png");
    assert!(!value(&load_preview(PreviewSource::DiskFile(missing), None).0, "Error").is_empty());
}

#[test]
fn a_loose_dds_file_is_shown_as_a_texture() {
    let s = Scratch::new("preview-dds");
    let broken = s.write("a.dds", b"not a texture");
    let (meta, _, image) = load_preview(PreviewSource::DiskFile(broken), None);
    assert!(image.is_none() && !value(&meta, "Error").is_empty());
}

#[test]
fn a_program_without_an_icon_keeps_its_plain_preview() {
    let s = Scratch::new("preview-program");
    let path = s.write("tool.exe", b"MZ but nothing more");
    let (meta, body, image) = load_preview(PreviewSource::DiskFile(path), None);
    assert!(image.is_none() && value(&meta, "Icon").is_empty() && !body.is_empty());
}

#[test]
fn pictures_have_a_large_view() {
    for name in ["a.png", "a.JPG", "a.webp", "a.dds", "a.ytd"] {
        assert!(is_viewable(&item(name, ItemKind::File)), "{name}");
    }
    assert!(!is_viewable(&item("a.exe", ItemKind::File)) && !is_viewable(&item("a.txt", ItemKind::File)));
}

/// The texture of the item called `name` in the open listing, as the viewer would save it.
fn texture_of(name: &str) -> Option<image::TextureFile> {
    let i = index_of(name);
    with_app(|a| {
        a.selected = Some(i);
        image::TextureFile::selected(a)
    })
}

#[test]
fn a_texture_of_a_dictionary_is_saved_as_dds_in_its_own_format() {
    let s = game_folder();
    install_app(Some(&game_path(&s)));
    open_listing(&game_path(&s), "common.rpf/textures/test.ytd");
    let dds = texture_of("alpha").expect("a texture").dds().expect("dds");
    let read = rage_formats::dds::from_dds("alpha", &dds).expect("a dds file");
    with_app(|a| {
        let Some(Location::Textures { dict, .. }) = a.listing.as_ref().map(|l| &l.location) else { panic!("textures") };
        let game = &dict.textures[0];
        assert_eq!((read.format, read.levels, &read.data), (game.format, game.levels, &game.data));
    });
}

#[test]
fn a_loose_dds_is_saved_byte_for_byte_and_nothing_else_is_a_texture() {
    let s = game_folder();
    let file = b"DDS whatever it holds".to_vec();
    s.write("game/logo.dds", &file);
    install_app(Some(&game_path(&s)));
    open_listing(&game_path(&s), "");
    assert_eq!(texture_of("logo.dds").expect("a texture").dds(), Ok(file));
    assert!(texture_of("readme.txt").is_none());
    open_listing(&game_path(&s), "common.rpf/textures");
    assert!(texture_of("test.ytd").is_none(), "its preview is an overview of all its textures");
}
