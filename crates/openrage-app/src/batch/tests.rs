use std::sync::atomic::AtomicUsize;

use rage_formats::texture::{Dimension, Format, Texture};
use rage_formats::ytd::{Layout, Stored, TextureDictionary};
use rage_rpf::ArchiveWriter;

use super::*;

/// A folder of its own below the workspace's `target/tmp`, removed again when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp/openrage-app-batch")
            .join(format!("{name}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("game")).expect("scratch folder");
        Self(dir)
    }

    fn game(&self) -> PathBuf {
        self.0.join("game")
    }

    fn out(&self) -> PathBuf {
        self.0.join("out")
    }

    fn source(&self) -> Source {
        Source { game_dir: self.game(), keys: None, overlay: false }
    }

    /// Extracts `vpaths` into the output folder.
    fn run(&self, vpaths: &[&str], conversions: &str) -> BatchSummary {
        let vpaths: Vec<String> = vpaths.iter().map(|v| (*v).to_owned()).collect();
        let conversions = Conversions::parse(conversions).expect("conversion name");
        extract_batch(&self.source(), &vpaths, &self.out(), conversions, &AtomicBool::new(false), &mut |_| {})
            .expect("batch")
    }

    /// What the output folder holds, as sorted relative paths.
    fn written(&self) -> Vec<String> {
        files::walk(&self.out()).iter().map(|p| files::relative(&self.out(), p)).collect()
    }

    fn read(&self, rel: &str) -> Vec<u8> {
        fs::read(self.out().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A texture dictionary resource with `alpha` (BGRA) and `beta` (a format without a PNG decoder would
/// need real data, so both are plain).
fn ytd_bytes() -> Vec<u8> {
    let texture = |name: &str| {
        let t = Texture {
            name: name.into(),
            width: 4,
            height: 4,
            depth: 1,
            levels: 1,
            format: Format::B8G8R8A8_UNORM,
            dimension: Dimension::Texture2D,
            usage: 20,
            data: Vec::new(),
        };
        let n = t.expected_size().expect("size");
        Texture { data: vec![7; n], ..t }
    };
    let textures = vec![texture("alpha"), texture("beta")];
    let mut root = vec![0u8; 64];
    root[8] = 1;
    let dict = TextureDictionary {
        stored: textures
            .iter()
            .map(|_| Stored { template: vec![0; Layout::Legacy.texture_size()], data_ptr: 0 })
            .collect(),
        textures,
        errors: Vec::new(),
        layout: Layout::Legacy,
        version: 13,
        root,
    };
    rage_formats::ytd_write::rebuild(&dict).expect("ytd")
}

/// A GTA V game folder with `pack.rpf`: `a/note.txt`, `b/note.txt`, `data/map.ymt` (XML text),
/// `data/hello.txt`, `data/skin.ytd`, `data/broken.ytd` (not a resource), and a loose `readme.txt`.
fn game() -> Scratch {
    let s = Scratch::new("game");
    let mut w = ArchiveWriter::new();
    w.add_file("a/note.txt", b"first".to_vec()).expect("file");
    w.add_file("b/note.txt", b"second".to_vec()).expect("file");
    w.add_file("data/map.ymt", b"<CMapData />".to_vec()).expect("file");
    w.add_file("data/hello.txt", b"hello".to_vec()).expect("file");
    w.add_resource_file("data/skin.ytd", ytd_bytes()).expect("resource");
    w.add_file("data/broken.ytd", b"not a resource".to_vec()).expect("file");
    fs::write(s.game().join("pack.rpf"), w.build().expect("archive")).expect("archive file");
    fs::write(s.game().join("readme.txt"), b"loose").expect("loose file");
    s
}

fn paths(list: &[&str]) -> Vec<String> {
    list.iter().map(|v| (*v).to_owned()).collect()
}

#[test]
fn conversion_names_are_parsed() {
    assert!(Conversions::parse("raw").expect("raw").is_raw());
    assert_eq!(Conversions::parse("png").expect("png").textures, Some(TextureFormat::Png));
    assert_eq!(Conversions::parse("dds").expect("dds").textures, Some(TextureFormat::Dds));
    assert!(Conversions::parse("xml").expect("xml").meta_xml);
    let glb = Conversions::parse("glb").expect("glb");
    assert!(glb.models_glb && glb.textures.is_none() && !glb.meta_xml);
    let all = Conversions {
        textures: Some(TextureFormat::Png),
        meta_xml: true,
        models_glb: true,
        audio_wav: true,
        openformats: false,
    };
    assert_eq!(Conversions::parse("all"), Some(all));
    assert_eq!(glb.for_file("adder.YFT"), Some(Conversion::Glb));
    assert_eq!(glb.for_file("prop.ydr"), Some(Conversion::Glb));
    assert_eq!(glb.for_file("a.ybn"), None, "collisions are not exported as models");
    assert_eq!(Conversions::parse("png").expect("png").for_file("adder.yft"), None);
    let of = Conversions::parse("openformats").expect("openformats");
    assert_eq!(
        (of.for_file("adder.yft"), of.for_file("skin.YTD")),
        (Some(Conversion::OpenFormats), Some(Conversion::OpenFormats))
    );
    assert_eq!(of.for_file("boar_near.awc"), Some(Conversion::OpenFormats));
    assert_eq!((of.for_file("car.wdr"), of.for_file("map.ymap")), (None, None), "GTA V's files only");
    assert_eq!(Conversions::parse("all").expect("all").for_file("adder.yft"), Some(Conversion::Glb));
    let wav = Conversions::parse("wav").expect("wav");
    assert_eq!((wav.for_file("boar_near.AWC"), wav.for_file("a.ytd")), (Some(Conversion::Wav), None));
    assert_eq!(Conversions::parse("jpeg"), None);
    for name in Conversions::NAMES.split(", ") {
        assert!(Conversions::parse(name).is_some(), "{name}");
    }
}

#[test]
fn files_with_a_converter_are_known_by_their_extension() {
    for name in ["a.ytd", "A.YTD", "x.wtd", "x.#td", "core.ypt", "Logo.DDS"] {
        assert_eq!(Kind::of(name), Some(Kind::Textures), "{name}");
    }
    for name in ["a.ymap", "b.YTYP", "c.ymt", "d.#mt"] {
        assert_eq!(Kind::of(name), Some(Kind::Metadata), "{name}");
    }
    for name in ["a.ydr", "B.YFT", "c.ydd", "d.wdr", "e.#ft"] {
        assert_eq!(Kind::of(name), Some(Kind::Model), "{name}");
    }
    assert_eq!(Kind::of("boar_near.awc"), Some(Kind::Audio));
    for name in ["a.ybn", "b.txt", "ytd", "c.rpf", ""] {
        assert_eq!(Kind::of(name), None, "{name}");
    }
}

#[test]
fn a_conversion_applies_only_to_files_of_its_kind() {
    let all = Conversions::parse("all").expect("all");
    assert_eq!(all.for_file("a.ytd"), Some(Conversion::Textures(TextureFormat::Png)));
    assert_eq!(all.for_file("a.ymap"), Some(Conversion::Xml));
    assert_eq!(all.for_file("a.ydr"), Some(Conversion::Glb));
    assert_eq!(all.for_file("a.ybn"), None);
    let dds = Conversions::parse("dds").expect("dds");
    assert_eq!(dds.for_file("a.ytd"), Some(Conversion::Textures(TextureFormat::Dds)));
    assert_eq!(dds.for_file("a.ymap"), None);
    let xml = Conversions::parse("xml").expect("xml");
    assert_eq!(xml.for_file("a.ytd"), None);
    assert_eq!(Conversions::default().for_file("a.ymap"), None);
}

#[test]
fn a_selection_becomes_one_job_per_path() {
    let jobs = plan(&paths(&["pack.rpf/a/note.txt", "/pack.rpf/data/", "pack.rpf\\b\\note.txt"]));
    let named: Vec<(&str, &str)> = jobs.iter().map(|j| (j.vpath.as_str(), j.name.as_str())).collect();
    assert_eq!(
        named,
        [("pack.rpf/a/note.txt", "note.txt"), ("pack.rpf/data", "data"), ("pack.rpf/b/note.txt", "note.txt")]
    );
}

#[test]
fn a_path_selected_twice_or_inside_a_selected_folder_is_extracted_once() {
    let jobs = plan(&paths(&["x.rpf/data", "X.RPF/DATA", "x.rpf/data/a.txt", "x.rpf/database", "", "/"]));
    let vpaths: Vec<&str> = jobs.iter().map(|j| j.vpath.as_str()).collect();
    assert_eq!(vpaths, ["x.rpf/data", "x.rpf/database"]);
}

#[test]
fn taken_names_are_numbered_before_the_extension() {
    assert_eq!(numbered("a.ytd", 2), "a (2).ytd");
    assert_eq!(numbered("a.ymap.xml", 3), "a.ymap (3).xml");
    assert_eq!(numbered("folder", 2), "folder (2)");
    assert_eq!(numbered(".hidden", 2), ".hidden (2)");
    let mut claimed = HashSet::new();
    assert_eq!(unique_name("Note.txt", &mut claimed), "Note.txt");
    assert_eq!(unique_name("note.TXT", &mut claimed), "note (2).TXT");
    assert_eq!(unique_name("note.txt", &mut claimed), "note (3).txt");
    assert_eq!(unique_name("other.txt", &mut claimed), "other.txt");
}

#[test]
fn several_files_and_folders_are_extracted_in_one_go() {
    let s = game();
    let sum = s.run(&["pack.rpf/a/note.txt", "pack.rpf/data", "readme.txt"], "raw");
    assert_eq!(
        s.written(),
        ["data/broken.ytd", "data/hello.txt", "data/map.ymt", "data/skin.ytd", "note.txt", "readme.txt"]
    );
    assert_eq!(sum.files, 6);
    assert_eq!((sum.converted, sum.unconverted), (0, 0));
    assert!(sum.failures.is_empty(), "{:?}", sum.failures);
    assert_eq!(s.read("note.txt"), b"first");
    assert_eq!(s.read("readme.txt"), b"loose");
    assert!(!s.out().join(STAGING).exists());
    assert_eq!(sum.message(), format!("Extracted 6 files ({}) to {}", human_size(sum.bytes), s.out().display()));
}

#[test]
fn a_whole_archive_on_disk_is_extracted_into_a_folder_of_its_name() {
    let s = game();
    let sum = s.run(&["pack.rpf"], "raw");
    assert_eq!(sum.files, 6);
    assert!(s.written().contains(&"pack.rpf/a/note.txt".to_owned()), "{:?}", s.written());
}

#[test]
fn what_cannot_be_extracted_is_listed_and_the_rest_still_arrives() {
    let s = game();
    fs::create_dir_all(s.game().join("folder")).expect("folder");
    let sum = s.run(&["pack.rpf/missing.txt", "folder", "pack.rpf/data/hello.txt"], "raw");
    assert_eq!(s.written(), ["hello.txt"]);
    assert_eq!(sum.files, 1);
    assert_eq!(sum.failures.len(), 2, "{:?}", sum.failures);
    assert!(sum.failures[0].starts_with("pack.rpf/missing.txt: "), "{}", sum.failures[0]);
    assert!(sum.failures[1].starts_with("folder: a folder on disk"), "{}", sum.failures[1]);
    assert!(sum.message().contains(" — 2 failures, first: pack.rpf/missing.txt: "), "{}", sum.message());
}

#[test]
fn two_selected_files_of_the_same_name_both_arrive() {
    let s = game();
    let sum = s.run(&["pack.rpf/a/note.txt", "pack.rpf/b/note.txt"], "raw");
    assert_eq!(s.written(), ["note (2).txt", "note.txt"]);
    assert_eq!(s.read("note.txt"), b"first");
    assert_eq!(s.read("note (2).txt"), b"second");
    assert_eq!(sum.renamed, ["note.txt → note (2).txt"]);
    assert!(sum.message().contains(" — 1 renamed (name used twice), first: note.txt → note (2).txt"));
}

#[test]
fn files_of_an_earlier_run_are_replaced_and_other_files_stay() {
    let s = game();
    fs::create_dir_all(s.out().join("data")).expect("folder");
    fs::write(s.out().join("data/hello.txt"), b"old").expect("old file");
    fs::write(s.out().join("data/mine.txt"), b"mine").expect("own file");
    fs::write(s.out().join("data/keep.ymt"), b"<mine />").expect("own file");
    let sum = s.run(&["pack.rpf/data"], "xml");
    assert!(sum.renamed.is_empty());
    assert_eq!(s.read("data/hello.txt"), b"hello");
    assert_eq!(s.read("data/mine.txt"), b"mine");
    // Only files of this run are converted.
    assert_eq!(s.read("data/keep.ymt"), b"<mine />");
    assert!(!s.out().join("data/keep.ymt.xml").exists());
}

#[test]
fn metadata_is_extracted_as_xml_and_the_rest_as_it_is() {
    let s = game();
    let sum = s.run(&["pack.rpf/data"], "xml");
    assert_eq!(s.written(), ["data/broken.ytd", "data/hello.txt", "data/map.ymt.xml", "data/skin.ytd"]);
    assert_eq!(s.read("data/map.ymt.xml"), b"<CMapData />");
    assert_eq!((sum.files, sum.converted, sum.unconverted), (4, 1, 3));
    assert!(sum.failures.is_empty(), "{:?}", sum.failures);
    assert!(sum.message().contains(" — 1 converted, 3 extracted as they are"), "{}", sum.message());
}

#[test]
fn a_texture_dictionary_becomes_a_folder_of_png_images() {
    let s = game();
    let sum = s.run(&["pack.rpf/data/skin.ytd"], "png");
    assert_eq!(s.written(), ["skin/alpha.png", "skin/beta.png"]);
    assert!(s.read("skin/alpha.png").starts_with(b"\x89PNG"));
    assert_eq!((sum.files, sum.converted, sum.unconverted), (1, 1, 0));
}

#[test]
fn a_texture_dictionary_becomes_a_folder_of_dds_images() {
    let s = game();
    let sum = s.run(&["pack.rpf/data/skin.ytd"], "dds");
    assert_eq!(s.written(), ["skin/alpha.dds", "skin/beta.dds"]);
    assert!(s.read("skin/beta.dds").starts_with(b"DDS "));
    assert_eq!(sum.converted, 1);
}

/// An audio container (GTA V layout, unencrypted) with one PCM sound per id: 4 samples at 8 kHz each.
fn awc_bytes(ids: &[u32]) -> Vec<u8> {
    let mut format = vec![0u8; 24];
    format[0..4].copy_from_slice(&4u32.to_le_bytes());
    format[8..10].copy_from_slice(&8000u16.to_le_bytes());
    let data: Vec<u8> = [1i16, -2, 3, -4].iter().flat_map(|s| s.to_le_bytes()).collect();
    let head = 16 + ids.len() * (4 + 2 * 8);
    let word = |kind: u8, size: usize, offset: usize| ((kind as u64) << 56) | ((size as u64) << 28) | offset as u64;
    let mut out = Vec::new();
    out.extend(0x5441_4441u32.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out.extend((ids.len() as u32).to_le_bytes());
    out.extend((head as u32).to_le_bytes());
    for id in ids {
        out.extend((id | 2 << 29).to_le_bytes());
    }
    let mut at = head;
    for _ in ids {
        out.extend(word(rage_formats::awc::CHUNK_FORMAT, format.len(), at).to_le_bytes());
        out.extend(word(rage_formats::awc::CHUNK_DATA, data.len(), at + format.len()).to_le_bytes());
        at += format.len() + data.len();
    }
    for _ in ids {
        out.extend(&format);
        out.extend(&data);
    }
    out
}

#[test]
fn an_audio_container_becomes_a_folder_of_wav_files_named_like_openiv_does() {
    let s = Scratch::new("awc");
    let mut w = ArchiveWriter::new();
    w.add_file("sfx/boar_near.awc", awc_bytes(&[0x5164F6, 0x112EE6E])).expect("awc");
    w.add_file("sfx/broken.awc", b"not audio".to_vec()).expect("file");
    fs::write(s.game().join("audio.rpf"), w.build().expect("archive")).expect("archive file");
    let sum = s.run(&["audio.rpf/sfx"], "wav");
    assert_eq!(s.written(), ["sfx/boar_near/0x005164F6.wav", "sfx/boar_near/0x0112EE6E.wav", "sfx/broken.awc"]);
    let wav = s.read("sfx/boar_near/0x005164F6.wav");
    assert!(wav.starts_with(b"RIFF") && wav.ends_with(&[1, 0, 0xFE, 0xFF, 3, 0, 0xFC, 0xFF]), "{wav:?}");
    assert_eq!((sum.converted, sum.unconverted), (1, 1));
    assert_eq!(sum.failures.len(), 1, "{:?}", sum.failures);
}

#[test]
fn an_audio_container_becomes_an_oac_with_its_folder_of_wav_files() {
    let s = Scratch::new("oac");
    let mut w = ArchiveWriter::new();
    w.add_file("sfx/boar_near.awc", awc_bytes(&[0x5164F6])).expect("awc");
    w.add_file("sfx/broken.awc", b"not audio".to_vec()).expect("file");
    fs::write(s.game().join("audio.rpf"), w.build().expect("archive")).expect("archive file");
    let sum = s.run(&["audio.rpf/sfx"], "openformats");
    assert_eq!(s.written(), ["sfx/boar_near/0x005164F6.wav", "sfx/boar_near.oac", "sfx/broken.awc"]);
    let oac = rage_formats::oac::read_oac(&String::from_utf8(s.read("sfx/boar_near.oac")).expect("text")).expect("oac");
    assert_eq!(oac.tracks[0].wave.as_deref(), Some("boar_near/0x005164F6.wav"));
    assert_eq!((sum.converted, sum.unconverted), (1, 1));
}

#[test]
fn a_texture_dictionary_becomes_openformats_as_openiv_writes_them() {
    let s = game();
    let sum = s.run(&["pack.rpf/data/skin.ytd", "pack.rpf/data/broken.ytd"], "openformats");
    let written = s.written();
    assert!(written.contains(&"skin.otd".to_owned()), "{written:?}");
    assert!(!written.contains(&"skin.ytd".to_owned()) && written.contains(&"broken.ytd".to_owned()), "{written:?}");
    let otd = String::from_utf8(s.read("skin.otd")).expect("text");
    assert!(otd.contains("alpha") && otd.contains("beta"), "{otd}");
    assert_eq!((sum.converted, sum.unconverted), (1, 1));
}

#[test]
fn a_file_that_cannot_be_converted_is_extracted_as_it_is_and_listed() {
    let s = game();
    let sum = s.run(&["pack.rpf/data"], "all");
    assert_eq!(
        s.written(),
        ["data/broken.ytd", "data/hello.txt", "data/map.ymt.xml", "data/skin/alpha.png", "data/skin/beta.png"]
    );
    assert_eq!(s.read("data/broken.ytd"), b"not a resource");
    assert_eq!((sum.converted, sum.unconverted), (2, 2));
    assert_eq!(sum.failures.len(), 1, "{:?}", sum.failures);
    assert!(sum.failures[0].starts_with("data/broken.ytd: not converted, extracted as it is ("), "{}", sum.failures[0]);
}

#[test]
fn a_converted_name_that_is_taken_in_the_same_run_is_numbered() {
    let s = Scratch::new("taken");
    let mut w = ArchiveWriter::new();
    w.add_file("d/map.ymt", b"<a />".to_vec()).expect("file");
    w.add_file("d/map.ymt.xml", b"original xml".to_vec()).expect("file");
    w.add_resource_file("d/skin.ytd", ytd_bytes()).expect("resource");
    w.add_file("d/skin/readme.txt", b"folder of the same name".to_vec()).expect("file");
    fs::write(s.game().join("p.rpf"), w.build().expect("archive")).expect("archive file");
    let sum = s.run(&["p.rpf/d"], "all");
    assert!(sum.failures.is_empty(), "{:?}", sum.failures);
    assert_eq!(
        s.written(),
        ["d/map.ymt (2).xml", "d/map.ymt.xml", "d/skin/readme.txt", "d/skin (2)/alpha.png", "d/skin (2)/beta.png"]
    );
    assert_eq!(s.read("d/map.ymt.xml"), b"original xml");
    assert_eq!(s.read("d/map.ymt (2).xml"), b"<a />");
}

#[test]
fn a_cancelled_batch_stops_and_says_so() {
    let s = game();
    let cancel = AtomicBool::new(true);
    let sum =
        extract_batch(&s.source(), &paths(&["pack.rpf/data"]), &s.out(), Conversions::default(), &cancel, &mut |_| {})
            .expect("batch");
    assert!(sum.cancelled);
    assert!(s.written().is_empty());
    assert_eq!(sum.message(), "Cancelled after 0 files.");
}

#[test]
fn progress_counts_across_jobs_and_names_the_converting_phase() {
    let s = game();
    let mut steps = Vec::new();
    let conversions = Conversions::parse("xml").expect("xml");
    let vpaths = paths(&["pack.rpf/a/note.txt", "pack.rpf/data/map.ymt"]);
    extract_batch(&s.source(), &vpaths, &s.out(), conversions, &AtomicBool::new(false), &mut |step| {
        steps.push((step.converting, step.files, step.path.to_owned()));
    })
    .expect("batch");
    let extracted: Vec<u64> = steps.iter().filter(|s| !s.0).map(|s| s.1).collect();
    assert_eq!(extracted, [1, 2]);
    assert!(steps.contains(&(true, 1, "map.ymt".to_owned())), "{steps:?}");
}

#[test]
fn the_game_is_told_by_its_folder() {
    let s = Scratch::new("which");
    assert!(matches!(game_of(&s.game()), Game::Gta5(_)));
    fs::write(s.game().join("RDR2.exe"), b"").expect("exe");
    assert_eq!(game_of(&s.game()), Game::Rdr2);
}

#[test]
fn the_overlay_copy_of_a_file_is_extracted_when_asked_for() {
    let s = game();
    fs::create_dir_all(s.game().join("mods")).expect("mods");
    fs::write(s.game().join("mods/readme.txt"), b"modded").expect("mod file");
    let source = Source { overlay: true, ..s.source() };
    let vpaths = paths(&["readme.txt"]);
    extract_batch(&source, &vpaths, &s.out(), Conversions::default(), &AtomicBool::new(false), &mut |_| {})
        .expect("batch");
    assert_eq!(s.read("readme.txt"), b"modded");
}

/// A loose `.dds` of the game folder, with two mipmaps and bytes after the texture that a rewrite would lose.
fn loose_dds(s: &Scratch, name: &str) -> Vec<u8> {
    let t = Texture {
        name: "logo".into(),
        width: 4,
        height: 4,
        depth: 1,
        levels: 2,
        format: Format::B8G8R8A8_UNORM,
        dimension: Dimension::Texture2D,
        usage: 0,
        data: Vec::new(),
    };
    let size = t.expected_size().expect("size");
    let mut file = rage_formats::dds::to_dds(&Texture { data: vec![9; size], ..t });
    file.extend(b"tail");
    fs::write(s.game().join(name), &file).expect("loose texture");
    file
}

#[test]
fn a_loose_dds_becomes_a_png_and_stays_as_it_is_as_dds() {
    let s = game();
    let file = loose_dds(&s, "logo.dds");
    let sum = s.run(&["logo.dds"], "dds");
    assert_eq!(s.written(), ["logo.dds"]);
    assert_eq!(s.read("logo.dds"), file);
    assert_eq!((sum.converted, sum.unconverted), (1, 0));
    fs::remove_dir_all(s.out()).expect("clean");
    let sum = s.run(&["logo.dds"], "png");
    assert_eq!(s.written(), ["logo.png"]);
    assert!(s.read("logo.png").starts_with(b"\x89PNG"));
    assert_eq!((sum.converted, sum.unconverted), (1, 0));
}

#[test]
fn textures_that_cannot_be_read_stay_as_they_are() {
    let s = game();
    fs::write(s.game().join("bad.dds"), b"not a texture").expect("file");
    fs::write(s.game().join("bad.ypt"), b"not a resource").expect("file");
    for format in ["png", "dds"] {
        let sum = s.run(&["bad.dds", "bad.ypt"], format);
        assert_eq!(s.written(), ["bad.dds", "bad.ypt"], "{format}");
        assert_eq!((sum.converted, sum.unconverted, sum.failures.len()), (0, 2, 2), "{format}");
    }
}
