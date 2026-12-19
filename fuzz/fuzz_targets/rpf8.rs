//! RDR2 archives (RPF8), opened without keys, and standalone RSC8 resources.
#![no_main]

use libfuzzer_sys::fuzz_target;
use openrage_fuzz::{MAX_ENTRIES, scratch_file};
use rage_rpf::rpf8::{self, Rpf8};

fn walk(rpf: &Rpf8, depth: u8) {
    let Some(entries) = rpf.entries() else { return };
    for entry in entries.iter().take(MAX_ENTRIES) {
        let _ = rpf.file_span(entry);
        if entry.is_resource {
            let _ = rpf.read_resource(entry);
        } else {
            let _ = rpf.read(entry);
            if depth < 3 {
                if let Ok(child) = rpf.open_child(entry) {
                    walk(&child, depth + 1);
                }
            }
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let _ = rpf8::parse_resource_file(data);
    let path = scratch_file(data, "rpf");
    if let Ok(rpf) = Rpf8::open_with_keys(&path, None) {
        walk(&rpf, 0);
    }
});
