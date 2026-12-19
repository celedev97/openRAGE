//! Opening a folder in the system's file manager, showing a file there, or opening a file with its program.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The program that shows a folder: Explorer, Finder, or whatever the desktop has set up.
const PROGRAM: &str = if cfg!(target_os = "windows") {
    "explorer"
} else if cfg!(target_os = "macos") {
    "open"
} else {
    "xdg-open"
};

/// The command that shows `dir` in the file manager.
pub(crate) fn command(dir: &Path) -> Command {
    let mut command = Command::new(PROGRAM);
    command.arg(dir);
    command
}

/// Shows `dir` in the file manager; the error names the folder.
pub(crate) fn open(dir: &Path) -> Result<(), String> {
    if !dir.is_dir() {
        return Err(format!("{} is not a folder", dir.display()));
    }
    command(dir).spawn().map(|_| ()).map_err(|e| format!("Cannot open {}: {e}", dir.display()))
}

/// Opens `file` with the program the system has for it; the error names the file.
pub(crate) fn open_file(file: &Path) -> Result<(), String> {
    if !file.is_file() {
        return Err(format!("{} does not exist", file.display()));
    }
    command(file).spawn().map(|_| ()).map_err(|e| format!("Cannot open {}: {e}", file.display()))
}

/// The file or folder on disk that holds `vpath`: the path itself when it is on disk, otherwise the archive it
/// is inside (the outermost one, which is the file on disk). With `mods`, a file there wins over the game's own,
/// as the game sees it. `None` for paths that are not under the game folder (searches, the history).
pub(crate) fn disk_path(game_dir: &Path, mods: Option<&Path>, vpath: &str) -> Option<PathBuf> {
    if vpath.starts_with('?') || vpath.starts_with('!') {
        return None;
    }
    let mut found = game_dir.is_dir().then(|| game_dir.to_path_buf())?;
    let mut prefix = String::new();
    for segment in vpath.split('/').filter(|s| !s.is_empty()) {
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(segment);
        let in_mods = mods.and_then(|m| rage_rpf::vfs::find_case_insensitive(m, &prefix));
        match in_mods.or_else(|| rage_rpf::vfs::find_case_insensitive(game_dir, &prefix)) {
            Some(path) => found = path,
            None => break,
        }
        if found.is_file() {
            break; // an archive: what follows is inside it
        }
    }
    Some(found)
}

/// The command that shows `path` selected in its folder, where the system has one for that; otherwise the command
/// that opens its folder.
pub(crate) fn reveal_command(path: &Path) -> Command {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let mut command = Command::new("explorer");
        // Explorer wants the path quoted after the comma, which `arg` would not do.
        command.raw_arg(format!("/select,\"{}\"", path.display()));
        command
    }
    #[cfg(not(target_os = "windows"))]
    if cfg!(target_os = "macos") {
        let mut command = Command::new("open");
        command.arg("-R").arg(path);
        command
    } else {
        command(path.parent().unwrap_or(path))
    }
}

/// The D-Bus call that asks the desktop's file manager to show `path` selected (Nautilus, Dolphin, Nemo, …).
fn show_items_command(path: &Path) -> Command {
    let mut command = Command::new("dbus-send");
    command.args([
        "--session",
        "--print-reply",
        "--dest=org.freedesktop.FileManager1",
        "--type=method_call",
        "/org/freedesktop/FileManager1",
        "org.freedesktop.FileManager1.ShowItems",
    ]);
    command.arg(format!("array:string:{}", file_uri(path))).arg("string:");
    command
}

/// `path` as a `file://` URI: everything but unreserved characters and `/` percent-encoded.
fn file_uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    for b in path.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            uri.push(b as char);
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    uri
}

/// Shows `path` (a file or folder) selected in the system's file manager. On Linux the desktop's file manager is
/// asked over D-Bus; when none answers, the folder that holds it opens instead. The error names the path.
pub(crate) fn reveal(path: &Path) -> Result<(), String> {
    if path.symlink_metadata().is_err() {
        return Err(format!("{} does not exist", path.display()));
    }
    if cfg!(any(target_os = "windows", target_os = "macos")) {
        return reveal_command(path).spawn().map(|_| ()).map_err(|e| format!("Cannot show {}: {e}", path.display()));
    }
    let path = path.to_path_buf();
    // The D-Bus call waits for its answer, so it runs away from the window's thread.
    std::thread::spawn(move || {
        let shown = show_items_command(&path).output().is_ok_and(|o| o.status.success());
        if !shown && let Err(e) = reveal_command(&path).spawn() {
            log::warn!("Cannot show {}: {e}", path.display());
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_env::Scratch;

    #[test]
    fn the_folder_is_the_only_argument() {
        let c = command(Path::new("/games/GTA V"));
        assert_eq!(c.get_program(), PROGRAM);
        assert_eq!(c.get_args().collect::<Vec<_>>(), ["/games/GTA V"]);
    }

    #[test]
    fn something_that_is_not_a_folder_is_not_opened() {
        let missing = Path::new(env!("CARGO_MANIFEST_DIR")).join("no-such-folder-here");
        assert_eq!(open(&missing), Err(format!("{} is not a folder", missing.display())));
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        assert!(open(&file).is_err());
    }

    #[test]
    fn a_path_on_disk_is_itself() {
        let dir = Scratch::new("disk-path");
        dir.write("update/x64/Patch.rpf", b"RPF7");
        let found = |v: &str| disk_path(dir.path(), None, v);
        assert_eq!(found(""), Some(dir.path().to_path_buf()));
        assert_eq!(found("update/x64"), Some(dir.path().join("update/x64")));
        assert_eq!(found("update/x64/patch.rpf"), Some(dir.path().join("update/x64/Patch.rpf")));
    }

    #[test]
    fn a_path_inside_an_archive_is_the_archive() {
        let dir = Scratch::new("disk-path-inside");
        dir.write("x64/a.rpf", b"RPF7");
        let inside = "x64/a.rpf/levels/gta5/inner.rpf/stream/car.yft";
        assert_eq!(disk_path(dir.path(), None, inside), Some(dir.path().join("x64/a.rpf")));
        assert_eq!(disk_path(dir.path(), None, "?search"), None);
    }

    #[test]
    fn the_mods_copy_is_the_one_the_game_sees() {
        let game = Scratch::new("disk-path-mods");
        game.write("x64/a.rpf", b"RPF7");
        let mods = game.write("mods/x64/a.rpf", b"RPF7").parent().unwrap().parent().unwrap().to_path_buf();
        assert_eq!(disk_path(game.path(), Some(&mods), "x64/a.rpf/car.yft"), Some(mods.join("x64/a.rpf")));
        assert_eq!(disk_path(game.path(), None, "x64/a.rpf/car.yft"), Some(game.path().join("x64/a.rpf")));
    }

    #[test]
    fn the_file_manager_is_asked_for_the_file() {
        let c = show_items_command(Path::new("/games/GTA V/x64a.rpf"));
        let args: Vec<_> = c.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(args.contains(&"array:string:file:///games/GTA%20V/x64a.rpf".to_owned()), "{args:?}");
        assert_eq!(args.last().map(String::as_str), Some("string:"));
    }

    #[test]
    fn showing_a_missing_path_fails() {
        let missing = Path::new(env!("CARGO_MANIFEST_DIR")).join("no-such-file.rpf");
        assert_eq!(reveal(&missing), Err(format!("{} does not exist", missing.display())));
    }

    #[test]
    fn a_missing_file_is_not_opened() {
        let missing = Path::new(env!("CARGO_MANIFEST_DIR")).join("no-such.log");
        assert_eq!(open_file(&missing), Err(format!("{} does not exist", missing.display())));
        assert!(open_file(Path::new(env!("CARGO_MANIFEST_DIR"))).is_err());
    }
}
