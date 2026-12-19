//! The patched muda in vendor/muda (issue #312): letter shortcuts must not depend on the
//! keyboard layout, and the patch must be the muda that Cargo actually builds.

#[path = "../../../vendor/muda/src/accelerator/ascii_vk.rs"]
mod ascii_vk;

use ascii_vk::ascii_virtual_key;

#[test]
fn letters_and_digits_keep_their_windows_key_codes() {
    // VK_A, VK_O, VK_Z, VK_0, VK_9 from the Windows headers.
    assert_eq!(ascii_virtual_key('a'), Some(0x41));
    assert_eq!(ascii_virtual_key('o'), Some(0x4F));
    assert_eq!(ascii_virtual_key('O'), Some(0x4F));
    assert_eq!(ascii_virtual_key('z'), Some(0x5A));
    assert_eq!(ascii_virtual_key('0'), Some(0x30));
    assert_eq!(ascii_virtual_key('9'), Some(0x39));
}

#[test]
fn other_characters_have_no_fixed_key_code() {
    // Their keys move between layouts; muda keeps reporting them as unsupported.
    for character in [',', '.', '+', 'щ', 'é', ' '] {
        assert_eq!(ascii_virtual_key(character), None, "{character:?}");
    }
}

#[test]
fn every_shortcut_of_the_menu_bar_has_a_key_code() {
    // The character keys of the main window's menu bar: none may be left to `VkKeyScanW` alone.
    let main = include_str!("../../openrage-ui/ui/windows/main.slint");
    let mut found = 0;
    for line in main.lines().filter(|line| line.trim_start().starts_with("shortcut: @keys(")) {
        let keys = line.split("@keys(").nth(1).and_then(|rest| rest.split(')').next()).unwrap();
        let key = keys.rsplit('+').next().unwrap().trim().trim_matches('"');
        found += 1;
        // Named keys (F2, Return, LeftArrow, ...) and "," do not go through the fallback.
        if key.chars().count() == 1 && key != "," {
            let character = key.chars().next().unwrap();
            assert!(ascii_virtual_key(character).is_some(), "{line}");
        }
    }
    assert!(found > 10, "the menu bar's shortcuts were not found ({found})");
}

#[test]
fn the_patched_muda_is_the_one_in_use() {
    // A `[patch.crates-io]` entry that no longer matches the muda version Slint wants is
    // silently unused (Cargo only warns); then the crash of issue #312 is back.
    let lock = include_str!("../../../Cargo.lock");
    // Line by line: a Windows checkout may have CRLF line endings.
    let packages: Vec<Vec<&str>> = lock
        .split("[[package]]")
        .map(|package| package.lines().map(str::trim).collect::<Vec<_>>())
        .filter(|lines| lines.contains(&"name = \"muda\""))
        .collect();
    assert_eq!(packages.len(), 1, "exactly one muda in Cargo.lock");
    assert!(
        !packages[0].iter().any(|line| line.starts_with("source = ")),
        "muda comes from a registry, not from vendor/muda: update or remove the patch (vendor/muda/README.openrage.md)"
    );
}
