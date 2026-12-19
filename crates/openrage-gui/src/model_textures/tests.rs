use super::*;
use crate::util::test_support::*;
use openrage_app::models::LoadedModel;
use rage_formats::drawable::{Drawable, Shader, param};
use rage_formats::texture::{Dimension, Format, Texture};
use rage_formats::ytd::{Layout, TextureDictionary};

const MODEL: &str = "x64e.rpf/levels/gta5/vehicles.rpf/adder.yft";
const BESIDE: &str = "x64e.rpf/levels/gta5/vehicles.rpf";

fn texture(name: &str) -> Texture {
    Texture {
        name: name.into(),
        width: 2,
        height: 2,
        depth: 1,
        levels: 1,
        format: Format::R8G8B8A8_UNORM,
        dimension: Dimension::Texture2D,
        usage: 0,
        data: vec![200; 16],
    }
}

fn dictionary(names: &[&str]) -> TextureDictionary {
    TextureDictionary {
        textures: names.iter().map(|n| texture(n)).collect(),
        errors: Vec::new(),
        layout: Layout::Rdr2,
        version: 0,
        root: Vec::new(),
        stored: Vec::new(),
    }
}

/// A car using `badges` (embedded), `adder_body` (beside it) and `lost` (nowhere).
fn car() -> Arc<ModelPreview> {
    let names = ["adder_body", "badges", "lost"];
    let shader = Shader {
        name_hash: 0,
        textures: names.iter().map(|n| (*n).to_owned()).collect(),
        samplers: names.iter().map(|n| (param::DIFFUSE_TEX, (*n).to_owned())).collect(),
        ..Default::default()
    };
    let d = Drawable { shaders: vec![shader], textures: Some(dictionary(&["badges"])), ..Default::default() };
    let mut loaded = LoadedModel::from_drawables(vec![("adder".into(), d)]);
    loaded.external.push(("adder.ytd".into(), dictionary(&["Adder_Body"])));
    Arc::new(model_ui::model_preview(loaded))
}

fn dict(name: &str) -> TextureOrigin {
    TextureOrigin::Dictionary(name.into())
}

#[test]
fn origins_become_row_kinds_with_their_source() {
    assert_eq!(kind(Some(&TextureOrigin::Embedded)), (EMBEDDED, ""));
    assert_eq!(kind(Some(&dict("adder.ytd"))), (DICTIONARY, "adder.ytd"));
    assert_eq!(kind(Some(&TextureOrigin::Added("mine.dds".into()))), (ADDED, "mine.dds"));
    assert_eq!(kind(Some(&TextureOrigin::Shared)), (SHARED, ""));
    assert_eq!(kind(None), (MISSING, ""));
}

#[test]
fn only_dictionary_names_that_are_files_name_a_file() {
    assert_eq!(file_of("adder.ytd"), Some("adder.ytd"));
    assert_eq!(file_of("cs_taxi.wtd"), Some("cs_taxi.wtd"));
    assert_eq!(file_of("core.ypt textures"), Some("core.ypt"));
    assert_eq!(file_of("palettes (baked)"), None);
    assert_eq!(file_of("body_d (shared)"), None);
    assert_eq!(file_of("noextension"), None);
    assert_eq!(file_of(".ytd"), None);
    assert_eq!(file_of("odd.verylong"), None);
}

#[test]
fn each_origin_has_its_place() {
    let embedded = Place::Path(format!("{MODEL}/{}", browser::MODEL_TEXTURES));
    assert_eq!(place(Some(MODEL), Some(&TextureOrigin::Embedded)), embedded);
    let beside = Place::File { name: "vehshare.ytd".into(), beside: BESIDE.into() };
    assert_eq!(place(Some(MODEL), Some(&dict("vehshare.ytd"))), beside);
    assert_eq!(place(Some(MODEL), Some(&dict("palettes (baked)"))), Place::Nowhere);
    assert_eq!(place(Some(MODEL), Some(&TextureOrigin::Shared)), Place::Nowhere);
    assert_eq!(place(Some(MODEL), Some(&TextureOrigin::Added("a.ytd".into()))), Place::Nowhere);
    assert_eq!(place(Some(MODEL), None), Place::Nowhere);
    // Without a path (a model a plugin made) or embedded in a file with no texture listing.
    assert_eq!(place(None, Some(&dict("adder.ytd"))), Place::Nowhere);
    assert_eq!(place(Some("a.rpf/tree.ydr.xml"), Some(&TextureOrigin::Embedded)), Place::Nowhere);
}

#[test]
fn the_dictionary_beside_the_model_wins_then_the_first_hit() {
    let hits = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let found = hits(&["x64e.rpf/vehshare.ytd", &format!("{BESIDE}/VEHSHARE.ytd"), "update/vehshare_old.ytd"]);
    assert_eq!(pick_location("vehshare.ytd", BESIDE, &found), format!("{BESIDE}/VEHSHARE.ytd"));
    let found = hits(&["update/vehshare_old.ytd", "x64e.rpf/vehshare.ytd", "update/x/vehshare.ytd"]);
    assert_eq!(pick_location("vehshare.ytd", BESIDE, &found), "x64e.rpf/vehshare.ytd");
    assert_eq!(pick_location("adder.ytd", BESIDE, &[]), format!("{BESIDE}/adder.ytd"));
    assert_eq!(pick_location("adder.ytd", "", &[]), "adder.ytd");
}

#[test]
fn rows_mark_missing_textures_and_what_can_be_found() {
    let used = car().loaded.used_textures();
    let thumb = Some(texture_window::image(&(1, 1, vec![0, 0, 0, 255])));
    let rows = rows(Some(MODEL), &used, &[None, thumb]);
    let seen: Vec<(&str, i32, &str, bool, bool)> =
        rows.iter().map(|r| (r.name.as_str(), r.kind, r.source.as_str(), r.has_thumb, r.located)).collect();
    assert_eq!(
        seen,
        [
            ("lost", MISSING, "", false, false),
            ("Adder_Body", DICTIONARY, "adder.ytd", true, true),
            ("badges", EMBEDDED, "", false, true),
        ]
    );
}

#[test]
fn lists_are_the_same_when_their_textures_and_places_are() {
    let used = car().loaded.used_textures();
    let plain = rows(Some(MODEL), &used, &[]);
    let thumb = Some(texture_window::image(&(1, 1, vec![0, 0, 0, 255])));
    assert!(same_rows(&plain, &rows(Some(MODEL), &used, &[None, thumb])));
    assert!(!same_rows(&plain, &rows(None, &used, &[])));
    assert!(!same_rows(&plain, &plain[1..]));
}

#[test]
fn thumbnails_follow_the_list() {
    let thumbs = thumbnails(&car());
    assert_eq!(thumbs.len(), 3);
    assert!(thumbs[0].is_none());
    assert_eq!(thumbs[1].as_ref().map(|(w, h, _)| (*w, *h)), Some((2, 2)));
}

#[test]
fn finding_a_dictionary_works_on_a_thread_without_app_state() {
    // The worker thread has no app state: reading it there panicked.
    let scratch = Scratch::new("model-textures-locate");
    let game = scratch.path().to_path_buf();
    let found = std::thread::spawn(move || {
        let beside = Place::File { name: "adder.ytd".into(), beside: BESIDE.into() };
        (
            locate(Some(&game), beside.clone()),
            locate(None, beside),
            locate(None, Place::Path("a.ytd".into())),
            locate(None, Place::Nowhere),
        )
    })
    .join()
    .expect("no panic");
    let beside = Some(format!("{BESIDE}/adder.ytd"));
    assert_eq!(found, (beside.clone(), beside, Some("a.ytd".into()), None));
}

#[test]
fn opening_a_texture_that_is_nowhere_starts_no_search_on_the_ui_thread() {
    let ui = headless();
    install_app(None);
    let used = car().loaded.used_textures();
    // Missing: the worker finds nothing and reports it on the (here absent) event loop.
    go(&ui, Some(MODEL), &used[0], Action::Open);
    go(&ui, None, &used[1], Action::Reveal);
}

#[test]
fn showing_a_texture_in_the_file_browser_selects_it_in_its_dictionary() {
    let s = game_folder();
    install_app(Some(&game_path(&s)));
    let ui = headless();
    act(&ui, "common.rpf/textures/test.ytd", "BETA".into(), Action::Reveal);
    // `navigate` lists in the background: list the same place here.
    let path = with_app(|a| a.navigate_generation.load(Ordering::Relaxed));
    assert!(path > 0, "a navigation started");
    navigate_now(&ui, &browser::join("common.rpf/textures/test.ytd", "BETA"), true);
    assert_eq!(ui.get_address().as_str(), "common.rpf/textures/test.ytd");
    let selected = with_app(|a| a.selected.and_then(|i| a.listing.as_ref().map(|l| l.items[i].name.clone())));
    assert_eq!(selected.as_deref(), Some("beta"));
}
