use std::io::Write;

use super::*;

/// The smallest file that passes as WebP here: the RIFF/WEBP header.
const WEBP: &[u8] = b"RIFF\x04\x00\x00\x00WEBPVP8L";

fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, data) in files {
        if name.ends_with('/') {
            zip.add_directory(*name, stored).unwrap();
        } else {
            zip.start_file(*name, stored).unwrap();
            zip.write_all(data).unwrap();
        }
    }
    zip.finish().unwrap().into_inner()
}

fn release(tag: &str, draft: bool, prerelease: bool, assets: &[&str]) -> serde_json::Value {
    let assets: Vec<_> = assets
        .iter()
        .map(|name| serde_json::json!({ "name": name, "size": 1234, "browser_download_url": format!("https://example.invalid/{tag}/{name}") }))
        .collect();
    serde_json::json!({ "tag_name": tag, "draft": draft, "prerelease": prerelease, "assets": assets })
}

#[test]
fn the_newest_finished_release_of_the_game_is_offered() {
    let json = serde_json::json!([
        release("gta5-2027.01.01", true, false, &["gta5.zip", "SHA256SUMS.txt"]),
        release("gta5-2026.12.31", false, true, &["gta5.zip", "SHA256SUMS.txt"]),
        release("rdr2-2026.12.20", false, false, &["rdr2.zip", "SHA256SUMS.txt"]),
        release("gta5-2026.12.15", false, false, &["gta5.zip"]),
        release("gta5-2026.12.14", false, false, &["gta5.zip", "SHA256SUMS.txt"]),
        release("gta5-2026.11.01", false, false, &["gta5.zip", "SHA256SUMS.txt"]),
    ])
    .to_string();
    let offer = offer_from_releases(&json, "gta5").unwrap().unwrap();
    assert_eq!(offer.tag, "gta5-2026.12.14", "drafts, pre-releases and releases without checksums are skipped");
    assert_eq!(offer.url, "https://example.invalid/gta5-2026.12.14/gta5.zip");
    assert_eq!(offer.sums_url, "https://example.invalid/gta5-2026.12.14/SHA256SUMS.txt");
    assert_eq!(offer.size, 1234);
    assert_eq!(offer_from_releases(&json, "rdr2").unwrap().unwrap().tag, "rdr2-2026.12.20");
    assert_eq!(offer_from_releases(&json, "gta4").unwrap(), None);
    assert_eq!(offer_from_releases("[]", "gta5").unwrap(), None);
    assert!(offer_from_releases("{}", "gta5").is_err());
}

#[test]
fn of_two_packs_of_a_day_the_one_published_last_is_offered() {
    let published = |tag: &str, time: &str| {
        let mut r = release(tag, false, false, &["gta5.zip", "SHA256SUMS.txt"]);
        r["published_at"] = format!("2026-12-15T{time}Z").into();
        r
    };
    let (first, second) = (published("gta5-2026.12.15", "22:52:51"), published("gta5-2026.12.15-2", "23:40:00"));
    for list in [[&first, &second], [&second, &first]] {
        let json = serde_json::json!(list).to_string();
        assert_eq!(offer_from_releases(&json, "gta5").unwrap().unwrap().tag, "gta5-2026.12.15-2");
    }
}

#[test]
fn a_game_name_that_only_starts_the_same_is_another_game() {
    let json =
        serde_json::json!([release("gta5x-2026.12.14", false, false, &["gta5.zip", "SHA256SUMS.txt"])]).to_string();
    assert_eq!(offer_from_releases(&json, "gta5").unwrap(), None);
}

#[test]
fn only_pictures_of_the_game_in_known_categories_are_pack_paths() {
    assert!(is_picture_path("gta5/vehicles/adder.webp", "gta5"));
    assert!(is_picture_path("gta5/props/prop_bench_01a.webp", "gta5"));
    for bad in [
        "rdr2/vehicles/adder.webp",
        "gta5/boats/adder.webp",
        "gta5/vehicles/adder.png",
        "gta5/vehicles/.webp",
        "gta5/vehicles/../adder.webp",
        "gta5/vehicles/sub/adder.webp",
        "gta5/adder.webp",
        "/gta5/vehicles/adder.webp",
        "gta5/vehicles/c:adder.webp",
        "gta5/vehicles/a\\b.webp",
    ] {
        assert!(!is_picture_path(bad, "gta5"), "{bad}");
    }
}

#[test]
fn a_pack_of_pictures_passes_the_check() {
    let data = zip_of(&[
        ("gta5/", b""),
        ("gta5/vehicles/", b""),
        ("gta5/vehicles/adder.webp", WEBP),
        ("gta5/weapons/weapon_pistol.webp", WEBP),
    ]);
    assert_eq!(check(&data, "gta5").unwrap(), 2);
}

#[test]
fn a_pack_with_anything_else_is_refused() {
    let other = zip_of(&[("gta5/vehicles/adder.webp", WEBP), ("readme.txt", b"hello")]);
    assert!(check(&other, "gta5").unwrap_err().to_string().contains("readme.txt"));
    let not_webp = zip_of(&[("gta5/vehicles/adder.webp", b"MZ\x90\x00 not a picture")]);
    assert!(check(&not_webp, "gta5").unwrap_err().to_string().contains("not a WebP"));
    let other_game = zip_of(&[("rdr2/vehicles/adder.webp", WEBP)]);
    assert!(check(&other_game, "gta5").is_err());
    assert!(check(&zip_of(&[("gta5/", b"")]), "gta5").unwrap_err().to_string().contains("no pictures"));
    assert!(check(b"not a zip", "gta5").is_err());
}

#[test]
fn pictures_are_read_from_an_opened_pack() {
    let data = zip_of(&[("gta5/vehicles/adder.webp", WEBP), ("gta5/peds/a_m_y_hipster_01.webp", b"RIFF")]);
    let pack = Pack::from_reader(Box::new(std::io::Cursor::new(data))).unwrap();
    assert_eq!(pack.len(), 2);
    assert!(pack.contains("gta5/vehicles/adder.webp"));
    assert_eq!(pack.get("gta5/vehicles/adder.webp").as_deref(), Some(WEBP));
    assert_eq!(pack.get("gta5/peds/a_m_y_hipster_01.webp").as_deref(), Some(&b"RIFF"[..]));
    assert_eq!(pack.get("gta5/vehicles/zentorno.webp"), None);
    assert!(Pack::from_reader(Box::new(std::io::Cursor::new(b"no zip".to_vec()))).is_err());
}
