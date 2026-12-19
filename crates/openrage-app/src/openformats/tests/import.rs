use super::super::*;
use super::support::texture;
use rage_formats::openformats::{ExportedFile, OfTexture, export_otd};
use rage_formats::ytd::{Layout, Stored, TextureDictionary};
use std::collections::HashMap;

fn dictionary(textures: Vec<Texture>) -> TextureDictionary {
    let layout = Layout::Legacy;
    let mut root = vec![0u8; 64];
    root[8] = 1;
    TextureDictionary {
        stored: textures.iter().map(|_| Stored { template: vec![0; layout.texture_size()], data_ptr: 0 }).collect(),
        textures,
        errors: Vec::new(),
        layout,
        version: 13,
        root,
    }
}

/// A texture dictionary file and its page flags.
fn game_file(textures: Vec<Texture>) -> (Resource, (u32, u32)) {
    let file = rage_formats::ytd_write::rebuild(&dictionary(textures)).unwrap();
    let word = |i: usize| u32::from_le_bytes(file[i..i + 4].try_into().unwrap());
    (Resource::from_rsc7(&file).unwrap(), (word(8), word(12)))
}

fn import_files(files: &[ExportedFile], template: &Resource, flags: (u32, u32)) -> Result<Imported> {
    let map: HashMap<&str, &[u8]> = files.iter().map(|f| (f.path.as_str(), f.data.as_slice())).collect();
    let src = |p: &str| map.get(p).map(|d| d.to_vec()).ok_or_else(|| ResourceError::Format(format!("no file {p}")));
    import_with(template, flags, "test.ytd", &src, "test.otd", ImportOptions::default())
}

fn exported(textures: Vec<Texture>) -> Vec<ExportedFile> {
    export_otd("test", &textures.into_iter().map(|texture| OfTexture { texture }).collect::<Vec<_>>())
}

fn read(file: &[u8]) -> TextureDictionary {
    rage_formats::ytd::parse(&Resource::from_rsc7(file).unwrap()).unwrap()
}

#[test]
fn the_games_own_textures_import_as_no_change() {
    let (template, flags) = game_file(vec![texture("alpha", 1), texture("beta", 2)]);
    let files = exported(vec![texture("alpha", 1), texture("beta", 2)]);
    let imported = import_files(&files, &template, flags).unwrap();
    assert!(imported.file.is_none());
    assert_eq!(imported.notes, ["the textures are the game file's"]);
}

#[test]
fn a_changed_texture_is_replaced_under_the_games_spelling() {
    let (template, flags) = game_file(vec![texture("Alpha", 1), texture("beta", 2)]);
    let files = exported(vec![texture("alpha", 7), texture("beta", 2)]);
    let imported = import_files(&files, &template, flags).unwrap();
    assert_eq!(imported.notes, ["1 texture change(s)"]);
    let dict = read(&imported.file.unwrap());
    let alpha = dict.textures.iter().find(|t| t.name == "Alpha").expect("the game's spelling");
    assert!(alpha.data.iter().all(|b| *b == 7));
    let beta = dict.textures.iter().find(|t| t.name == "beta").unwrap();
    assert!(beta.data.iter().all(|b| *b == 2));
}

#[test]
fn added_and_removed_textures_are_reported() {
    let (template, flags) = game_file(vec![texture("alpha", 1), texture("beta", 2)]);
    let files = exported(vec![texture("alpha", 1), texture("gamma", 3)]);
    let imported = import_files(&files, &template, flags).unwrap();
    assert_eq!(imported.notes, ["2 texture change(s)", "added gamma", "removed beta"]);
    let dict = read(&imported.file.unwrap());
    let mut names: Vec<_> = dict.textures.iter().map(|t| t.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["alpha", "gamma"]);
}

#[test]
fn files_for_another_kind_of_game_file_are_refused() {
    let (template, flags) = game_file(vec![texture("alpha", 1)]);
    let none = |_: &str| -> Result<Vec<u8>, ResourceError> { unreachable!("nothing is read") };
    let go = |name: &str, main: &str| import_with(&template, flags, name, &none, main, ImportOptions::default());
    assert_eq!(go("car.ydr", "car.otd").unwrap_err().to_string(), "a .otd file goes onto a .ytd, not onto car.ydr");
    assert_eq!(go("car.ydr", "car.xyz").unwrap_err().to_string(), "a .xyz file goes onto a .?, not onto car.ydr");
    assert_eq!(go("car.ydr", "car").unwrap_err().to_string(), "a . file goes onto a .?, not onto car.ydr");
    assert_eq!(go("notes.txt", "notes.odr").unwrap_err().to_string(), "notes.txt has no openFormats counterpart");
}

#[test]
fn drawable_dictionaries_take_their_own_text_format() {
    let (template, flags) = game_file(vec![texture("alpha", 1)]);
    let none = |p: &str| -> Result<Vec<u8>, ResourceError> { Err(ResourceError::Format(format!("no {p}"))) };
    let go = |main: &str| import_with(&template, flags, "peds.ydd", &none, main, ImportOptions::default());
    assert!(go("peds.odd").unwrap_err().to_string().contains("no peds.odd"));
    assert_eq!(go("peds.odr").unwrap_err().to_string(), "a .odr file goes onto a .ydr, not onto peds.ydd");
}

#[test]
fn a_missing_file_is_an_error_naming_it() {
    let (template, flags) = game_file(vec![texture("alpha", 1)]);
    let err = import_files(&[], &template, flags).unwrap_err();
    assert!(err.to_string().contains("no file test.otd"), "{err}");
    let err = import_with(
        &template,
        flags,
        "car.ydr",
        &|p| Err(ResourceError::Format(format!("no {p}"))),
        "car.odr",
        ImportOptions::default(),
    )
    .unwrap_err();
    assert!(err.to_string().contains("no car.odr"), "{err}");
}

#[test]
fn a_texture_dictionary_exports_its_textures_as_dds_files() {
    let (template, _) = game_file(vec![texture("alpha", 1), texture("beta", 2)]);
    let files = export(&template, "pack.ytd").unwrap();
    let paths: Vec<_> = files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths.last(), Some(&"pack.otd"));
    assert!(paths.iter().any(|p| p.ends_with("alpha.dds")), "{paths:?}");
}
