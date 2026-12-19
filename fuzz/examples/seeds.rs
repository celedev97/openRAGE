//! Writes the seed inputs in `seeds/<target>/`: small, valid files made with
//! OpenRAGE's own writers, so the fuzzer starts from inputs that reach deep
//! into the parsers instead of from nothing.
//!
//!     cargo run --example seeds
//!
//! The output is checked in; rerun this when a writer changes.

use std::fs;
use std::path::Path;

use openrage_fuzz::encode_resource;
use rage_formats::texture::{Dimension, Format, Texture};
use rage_formats::ytd::{Layout, Stored, TextureDictionary};
use rage_resource::Resource;
use rage_rpf::ArchiveWriter;

fn texture(name: &str, size: u32, format: Format, fill: u8) -> Texture {
    let t = Texture {
        name: name.into(),
        width: size,
        height: size,
        depth: 1,
        levels: 1,
        format,
        dimension: Dimension::Texture2D,
        usage: 20,
        data: Vec::new(),
    };
    let n = t.expected_size().expect("size");
    Texture { data: (0..n).map(|i| fill.wrapping_add(i as u8)).collect(), ..t }
}

/// A GTA V texture dictionary (RSC7) with a BC1 and an uncompressed texture.
fn ytd(layout: Layout, version: u32) -> Vec<u8> {
    let textures = vec![texture("alpha", 8, Format::BC1_UNORM, 1), texture("beta", 4, Format::B8G8R8A8_UNORM, 2)];
    let mut root = vec![0u8; 64];
    root[8] = 1;
    let dict = TextureDictionary {
        stored: textures.iter().map(|_| Stored { template: vec![0; layout.texture_size()], data_ptr: 0 }).collect(),
        textures,
        errors: Vec::new(),
        layout,
        version,
        root,
    };
    rage_formats::ytd_write::rebuild(&dict).expect("ytd")
}

/// An audio container with one PCM sound.
fn awc() -> Vec<u8> {
    let mut format = vec![0u8; 24];
    format[0..4].copy_from_slice(&16_000u32.to_le_bytes());
    format[8..10].copy_from_slice(&8000u16.to_le_bytes());
    let data = vec![0x11u8; 8];
    let head = 16 + 4 + 2 * 8;
    let word = |kind: u8, size: usize, offset: usize| ((kind as u64) << 56) | ((size as u64) << 28) | offset as u64;
    let mut out = Vec::new();
    out.extend(0x5441_4441u32.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out.extend(1u32.to_le_bytes());
    out.extend((head as u32).to_le_bytes());
    out.extend((7u32 | 2 << 29).to_le_bytes());
    out.extend(word(rage_formats::awc::CHUNK_FORMAT, format.len(), head).to_le_bytes());
    out.extend(word(rage_formats::awc::CHUNK_DATA, data.len(), head + format.len()).to_le_bytes());
    out.extend(format);
    out.extend(data);
    out
}

/// A GTA V archive with files, a resource and a nested archive.
fn rpf7() -> Vec<u8> {
    let mut inner = ArchiveWriter::new();
    inner.add_file("deep/note.txt", b"nested note\n".to_vec()).expect("inner file");
    let mut w = ArchiveWriter::new();
    w.add_file("data/hello.txt", b"hello hello hello hello".to_vec()).expect("file");
    w.add_file("data/config.xml", b"<a><b c=\"1\"/></a>".to_vec()).expect("file");
    w.add_resource_file("textures/test.ytd", ytd(Layout::Legacy, 13)).expect("resource");
    w.add_file("inner.rpf", inner.build().expect("inner")).expect("nested");
    w.add_file("sounds.awc", awc()).expect("awc");
    w.build().expect("archive")
}

/// A GTA IV image (IMG3), every file on its own 2048-byte blocks.
fn img3(files: &[(&str, &[u8])]) -> Vec<u8> {
    let words = |out: &mut Vec<u8>, w: &[u32]| w.iter().for_each(|x| out.extend(x.to_le_bytes()));
    let names: Vec<u8> = files.iter().flat_map(|(n, _)| n.bytes().chain([0])).collect();
    let toc_len = files.len() * 16 + names.len();
    let first_block = (20 + toc_len).div_ceil(2048);
    let mut out = Vec::new();
    words(&mut out, &[0xA94E_2A52, 3, files.len() as u32, toc_len as u32]);
    out.extend(16u16.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    let mut block = first_block;
    for (_, data) in files {
        let blocks = data.len().div_ceil(2048).max(1);
        words(&mut out, &[data.len() as u32, 0, block as u32]);
        out.extend((blocks as u16).to_le_bytes());
        out.extend(0u16.to_le_bytes());
        block += blocks;
    }
    out.extend(&names);
    out.resize(first_block * 2048, 0);
    for (_, data) in files {
        out.extend(*data);
        out.resize(out.len().div_ceil(2048).max(1) * 2048, 0);
    }
    out
}

fn write(target: &str, name: &str, data: &[u8]) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("seeds").join(target);
    fs::create_dir_all(&dir).expect("seed folder");
    fs::write(dir.join(name), data).expect("seed file");
}

fn main() {
    write("rpf7", "sample-archive", &rpf7());
    write("gta4_archive", "two-files.img", &img3(&[("a.txt", b"first file"), ("b.dat", &[7u8; 300])]));

    let legacy = ytd(Layout::Legacy, 13);
    let enhanced = ytd(Layout::Enhanced, 5);
    write("rsc_file", "legacy.ytd", &legacy);
    write("rsc_file", "enhanced.ytd", &enhanced);
    write("rsc_file", "bc1.dds", &rage_formats::dds::to_dds(&texture("t", 8, Format::BC1_UNORM, 3)));

    // Selector 0 is the texture dictionary parser of the `resource` target.
    for (name, file) in [("ytd-legacy", &legacy), ("ytd-enhanced", &enhanced)] {
        let res = Resource::from_rsc7(file).expect("own resource");
        write("resource", name, &encode_resource(0, &res));
    }

    // Selector 13 is the audio container parser of the `byte_formats` target.
    let mut sound = vec![13u8];
    sound.extend(awc());
    write("byte_formats", "pcm.awc", &sound);
}
