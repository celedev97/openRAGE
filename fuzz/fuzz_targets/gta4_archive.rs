//! GTA IV archives (IMG3, RPF2, RPF3): the table and every entry's data,
//! opened without a key.
#![no_main]

use libfuzzer_sys::fuzz_target;
use openrage_fuzz::{MAX_ENTRIES, scratch_file};
use rage_rpf::Gta4Archive;

fuzz_target!(|data: &[u8]| {
    let path = scratch_file(data, "img");
    let Ok(archive) = Gta4Archive::open(&path, None) else { return };
    let _ = archive.children(Gta4Archive::ROOT).count();
    for id in 0..archive.len().min(MAX_ENTRIES) {
        let _ = archive.entry_path(id);
        let entry = archive.entry(id);
        if entry.is_dir() {
            continue;
        }
        let _ = entry.size();
        let _ = archive.read(id);
        if entry.resource_type().is_some() {
            let _ = archive.read_resource(id);
        }
    }
});
