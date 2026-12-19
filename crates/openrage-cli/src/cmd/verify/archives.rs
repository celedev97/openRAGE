//! `openrage verify` without a format: every file of the archives read and unpacked.

use super::*;

#[derive(Default)]
pub(crate) struct VerifyStats {
    pub(crate) archives: usize,
    pub(crate) files: usize,
    pub(crate) resources: usize,
    pub(crate) bytes: u64,
    pub(crate) errors: Vec<String>,
}

impl CheckStats for VerifyStats {
    fn merge(&mut self, s: VerifyStats) {
        self.archives += s.archives;
        self.files += s.files;
        self.resources += s.resources;
        self.bytes += s.bytes;
        self.errors.extend(s.errors);
    }

    fn take_errors(&mut self) -> Vec<String> {
        std::mem::take(&mut self.errors)
    }
}

/// The summary line of the archives read.
pub(crate) fn print_verify_summary(total: &VerifyStats, errors: usize, started: Instant) {
    outln!(
        "{} archives, {} files, {} resources, {} decoded, {} errors ({:.1}s)",
        total.archives,
        total.files,
        total.resources,
        human(total.bytes),
        errors,
        started.elapsed().as_secs_f32()
    );
}

/// Reads one entry: a resource's pages, a file's bytes; archives are only counted.
fn read_entry(a: &Rpf7, id: EntryId, p: &str, s: &mut VerifyStats) {
    let e = a.entry(id);
    let result = if e.is_archive() {
        s.archives += 1;
        return;
    } else if e.resource_version().is_some() {
        s.resources += 1;
        a.read_resource_pages(id)
    } else {
        s.files += 1;
        a.read(id)
    };
    match result {
        Ok(data) => s.bytes += data.len() as u64,
        Err(err) => s.errors.push(format!("{p}: {err}")),
    }
}

pub(crate) fn cmd_verify(game_dir: &Path, within: &str, keys: Option<Arc<GtaVKeys>>) -> Result<()> {
    match vfs::resolve(game_dir, within, keys.clone())? {
        node @ (Node::Rpf9Dir(..) | Node::Rpf9File(..)) => return verify_rpf9(node, within),
        node @ Node::Dir(_)
            if openrage_app::detect::game_of(game_dir, &["gta6"]) == Some(openrage_app::batch::Game::Gta6) =>
        {
            return verify_rpf9(node, within);
        }
        _ => {}
    }
    let starts = archive_roots(game_dir, within, keys)?;
    let started = Instant::now();
    let (stats, nested) = for_each_entry_parallel_reporting(&starts, true, |e| !e.is_dir(), read_entry);
    let (mut total, errors) = merge_checked(stats, nested);
    total.archives += starts.len();
    print_failures(&errors, usize::MAX);
    print_verify_summary(&total, errors.len(), started);
    if !errors.is_empty() {
        bail!("verification found {} errors", errors.len());
    }
    Ok(())
}

/// Checks that the files of RPF9 archives can be read. Where the archive's
/// own table is not read, only what the recovery scan finds is checked.
fn verify_rpf9(node: Node, within: &str) -> Result<()> {
    let started = Instant::now();
    let mut total = VerifyStats::default();
    match node {
        Node::Rpf9Dir(rpf, dir) => verify_rpf9_archive(&rpf, &dir, None, &mut total)?,
        Node::Rpf9File(rpf, i) => verify_rpf9_archive(&rpf, "", Some(i), &mut total)?,
        Node::Dir(dir) => verify_rpf9_folder(&dir, &mut total),
        _ => bail!("{within}: not an RPF9 recovery path"),
    }
    if total.archives == 0 && total.errors.is_empty() {
        bail!("{within}: no RPF9 archives found");
    }
    print_failures(&total.errors, usize::MAX);
    outln!(
        "{} RPF9 archives, {} files checked, {} decoded, {} errors ({:.1}s)",
        total.archives,
        total.files,
        human(total.bytes),
        total.errors.len(),
        started.elapsed().as_secs_f32()
    );
    outln!(
        "For archives whose own table is not read, this checks zlib decoding, entry bounds and unpacked sizes. Original names, encrypted table of contents and undiscovered data are not verified; raw audio/video checks do not validate their media contents."
    );
    if !total.errors.is_empty() {
        bail!("verification found {} errors", total.errors.len());
    }
    Ok(())
}

/// Every RPF9 archive below a folder on disk; one that cannot be opened or read is an error of its own.
fn verify_rpf9_folder(dir: &Path, total: &mut VerifyStats) {
    let mut found = Vec::new();
    collect_rpfs(dir, &mut found);
    for path in found.into_iter().filter(|p| rage_rpf::Rpf9::file_is_rpf9(p)) {
        let checked = rage_rpf::Rpf9::open(&path)
            .map_err(anyhow::Error::from)
            .and_then(|rpf| verify_rpf9_archive(&rpf, "", None, total));
        if let Err(e) = checked {
            total.errors.push(format!("{}: {e:#}", path.display()));
        }
    }
}

fn verify_rpf9_archive(rpf: &rage_rpf::Rpf9, dir: &str, file: Option<usize>, total: &mut VerifyStats) -> Result<()> {
    let entries = rpf.entries()?;
    total.archives += 1;
    let coverage = openrage_app::rpf9::coverage(rpf, &entries);
    outln!(
        "{}: {}: {} files, {} stored of {} data, {} unread (includes padding)",
        rpf.display_name(),
        if rpf.is_native() { "archive table" } else { "recovery coverage" },
        coverage.files,
        human(coverage.stored),
        human(rpf.data_len()),
        human(coverage.unread)
    );
    if file.is_some_and(|i| i >= entries.len()) {
        bail!("invalid recovery entry index");
    }
    let prefix =
        if dir.is_empty() { String::new() } else { format!("{}/", dir.trim_matches('/').to_ascii_lowercase()) };
    for (i, entry) in entries.iter().enumerate() {
        let name = rpf.entry_name(entry);
        if file.map_or_else(|| !name.to_ascii_lowercase().starts_with(&prefix), |selected| selected != i) {
            continue;
        }
        total.files += 1;
        match rpf.copy_to(entry, &mut std::io::sink()) {
            Ok(bytes) if bytes == entry.size => total.bytes += bytes,
            Ok(bytes) => total.errors.push(format!(
                "{}/{name}: expected {} unpacked bytes, read {bytes}",
                rpf.display_name(),
                entry.size
            )),
            Err(error) => total.errors.push(format!("{}/{name}: {error}", rpf.display_name())),
        }
    }
    Ok(())
}

#[cfg(test)]
mod rpf9_tests {
    use super::*;

    fn archive(name: &str) -> (PathBuf, rage_rpf::Rpf9) {
        // Below the workspace's `target/tmp`, joined part by part (Windows keeps no `..` in a joined literal).
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("tmp")
            .join(format!("openrage-cli-rpf9-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut bytes = vec![0u8; 64];
        bytes[..4].copy_from_slice(b"9FPR");
        bytes[4..8].copy_from_slice(&64u32.to_le_bytes());
        // A complete zlib stream containing "hello", followed by alignment.
        bytes.extend_from_slice(b"\x78\x9c\xcb\x48\xcd\xc9\xc9\x07\x00\x06\x2c\x02\x15");
        bytes.resize(80, 0);
        let path = dir.join("common.rpf");
        fs::write(&path, bytes).unwrap();
        (dir, rage_rpf::Rpf9::open(&path).unwrap())
    }

    #[test]
    fn verifies_recovered_paths_and_skips_other_archive_formats() {
        let (dir, rpf) = archive("paths");
        fs::write(dir.join(openrage_app::detect::GTA6_EXE), b"MZ").unwrap();
        fs::write(dir.join("other.rpf"), b"not RPF9").unwrap();
        fs::create_dir(dir.join("empty")).unwrap();
        assert!(cmd_verify(&dir, "empty", None).is_err());
        let entries = rpf.entries().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].size, 5);
        let name = rpf.entry_name(&entries[0]);
        assert!(cmd_verify(&dir, "", None).is_ok());
        assert!(cmd_verify(&dir, "common.rpf", None).is_ok());
        assert!(cmd_verify(&dir, "common.rpf/txt", None).is_ok());
        assert!(cmd_verify(&dir, &format!("common.rpf/{name}"), None).is_ok());
        let mut stats = VerifyStats::default();
        verify_rpf9_archive(&rpf, "txt", None, &mut stats).unwrap();
        assert_eq!((stats.archives, stats.files, stats.bytes), (1, 1, 5));
        assert!(stats.errors.is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn detects_corrupted_data_against_a_recovery_index() {
        let (dir, rpf) = archive("corrupt");
        let entries = rpf.entries().unwrap();
        assert_eq!(entries.len(), 1);
        // Keep the already-recovered index, then break the stream checksum.
        let mut bytes = fs::read(rpf.path()).unwrap();
        bytes[76] ^= 1;
        fs::write(rpf.path(), bytes).unwrap();
        let mut stats = VerifyStats::default();
        verify_rpf9_archive(&rpf, "", Some(0), &mut stats).unwrap();
        assert_eq!((stats.files, stats.errors.len()), (1, 1));
        assert!(verify_rpf9(Node::Rpf9Dir(Arc::new(rpf), String::new()), "common.rpf").is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
