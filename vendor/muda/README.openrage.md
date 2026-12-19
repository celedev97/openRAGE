# muda 0.21.2, patched for OpenRAGE

This is muda 0.21.2 as published on crates.io (git `33dfdf7c6daceed1dddd73b658e0e4c912685f36`),
under its own licences (`LICENSE-APACHE`, `LICENSE-MIT`). The workspace's `Cargo.toml` uses it
through `[patch.crates-io]`. muda draws Slint's native menu bar on Windows and macOS. On Linux
it is not built.

## Why

Issue #312: on Windows, `openrage-gui.exe` panicked at startup with
`insertion index (is 1) should be <= len (is 0)` (`src/platform_impl/windows/mod.rs:673`)
when Windows started it with a Russian keyboard layout.

The menu bar has letter shortcuts such as Ctrl+O. muda turns the letter into a key code with
`VkKeyScanW`, which returns -1 when the active layout cannot type it (`o` under a Russian
layout). The item is then not added. Slint ignores that error, so the File menu stays empty
and the next item, inserted at index 1, panics.

## What is changed

Only `character_to_vk` in `src/accelerator/windows.rs`. When `VkKeyScanW` fails, the ASCII
letters and digits fall back to their fixed key codes (`VK_A`..`VK_Z`, `VK_0`..`VK_9`, from
the new `src/accelerator/ascii_vk.rs`). Windows reports these codes for the same keys under
every layout, so Ctrl+O also works with a Russian layout. Every change is marked
`OpenRAGE patch (issue #312)`. The packaging files `.cargo-ok`, `Cargo.lock` and
`Cargo.toml.orig` were left out.

`crates/openrage-gui/tests/muda_patch.rs` tests the fallback on every platform and checks that
the patch is in use.

## When to remove it

Remove this folder and the `[patch.crates-io]` entry once muda has the fix and the Slint
version OpenRAGE uses depends on that muda. If Slint moves to another muda version first,
Cargo warns that the patch is unused and the test above fails. Then either update this copy
to that version or remove it, if that version has the fix.
