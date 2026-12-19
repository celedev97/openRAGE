// Copyright 2022-2022 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

// OpenRAGE patch (issue #312), see README.openrage.md at the root of this crate.

/// The Windows virtual-key code of an ASCII letter or digit, whatever the keyboard layout.
///
/// `VK_A`..`VK_Z` are `0x41`..`0x5A` (the upper-case letters) and `VK_0`..`VK_9` are
/// `0x30`..`0x39` (the digits). Windows reports these codes for the keys in those positions
/// under every layout, which is why Ctrl+O works with a Russian layout too. `VkKeyScanW`, in
/// contrast, returns -1 for a letter the active layout cannot type, such as `o` under a Russian
/// layout. That used to fail the whole menu item.
pub(crate) fn ascii_virtual_key(character: char) -> Option<u16> {
    match character {
        'a'..='z' => Some(character.to_ascii_uppercase() as u16),
        'A'..='Z' | '0'..='9' => Some(character as u16),
        _ => None,
    }
}
