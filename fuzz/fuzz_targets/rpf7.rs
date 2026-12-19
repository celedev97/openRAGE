//! GTA V archives (RPF7): the table of contents, every entry's data and
//! nested archives, opened without keys.
#![no_main]

use libfuzzer_sys::fuzz_target;
use openrage_fuzz::{MAX_ENTRIES, scratch_file};
use rage_rpf::{EntryKind, Rpf7};

fn walk(rpf: &Rpf7, depth: u8) {
    for id in 0..rpf.entries().len().min(MAX_ENTRIES) {
        let _ = rpf.path_of(id);
        let _ = rpf.children(id).count();
        let _ = rpf.file_span(id);
        match rpf.entry(id).kind {
            EntryKind::Directory { .. } => {}
            EntryKind::Binary { .. } => {
                let _ = rpf.read(id);
                if depth < 3 && rpf.entry(id).name.to_ascii_lowercase().ends_with(".rpf") {
                    if let Ok(child) = rpf.open_child(id) {
                        walk(&child, depth + 1);
                    }
                }
            }
            EntryKind::Resource { .. } => {
                let _ = rpf.read(id);
                let _ = rpf.read_resource(id);
            }
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let path = scratch_file(data, "rpf");
    if let Ok(rpf) = Rpf7::open(&path, None) {
        walk(&rpf, 0);
    }
});
