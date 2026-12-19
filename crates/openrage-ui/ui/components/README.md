# Component library

The shared look of OpenRAGE: every window builds on these pieces and on the tokens in
`../theme.slint` (colours, spacing, radii, font sizes). Change a piece here and every window
follows.

Import them from `../widgets.slint` (it re-exports the library together with the
domain-specific widgets), not from `std-widgets.slint`: `Button`, `LineEdit` and `CheckBox` here replace
the standard ones one for one and take the accent colour and the rounder look.

| File | Components | Use for |
|---|---|---|
| `buttons.slint` | `Button`, `AccentButton`, `IconButton` | Plain actions; the one main action of a window (`AccentButton`, or `primary: true`); toolbar glyphs |
| `inputs.slint` | `LineEdit`, `Slider` | One-line text, `icon` for search fields; a number on a scale |
| `dropdowns.slint` | `Dropdown` | One choice of a list, optionally with colour squares (used by the model viewer; other windows still have the standard `ComboBox`) |
| `toggles.slint` | `CheckBox`, `ToggleRow` | On/off settings, the label wraps; a switch or one choice of a few as a row with a dot |
| `surfaces.slint` | `Card`, `Notice`, `WindowHeader`, `WindowFooter` | Grouped content; hints and warnings; the top and bottom of a tool window |
| `labels.slint` | `Pill`, `Chip`, `CopyLabel` | Read-only tags; filters with a count; names and hashes to copy with a click |
| `tabs.slint` | `PillTabs`, `Segment` | Switching between pages of a window; the choices of a segmented control |
| `motion.slint` | `Reveal` | A page, panel or dialog that fades in and slides the last few pixels into place when it appears |

Rules of thumb:

- One `AccentButton` per window or panel; everything else is a plain `Button`.
- Use the tokens (`Theme.space-*`, `Theme.radius-*`, `Theme.card`…) instead of fixed values.
- Animate with the motion tokens: `Theme.motion-fast` for hover and press, `Theme.motion` for
  things appearing, `Theme.motion-slow` for the side navigation folding. They drop to 0 ms when
  the user turns on *Reduce motion* (`Theme.reduce-motion`), so never write a fixed duration.
  Leave rows of a `ListView` and anything redrawn every frame (the 3D views) unanimated.
- New pieces that more than one window needs go here, each in the file of its kind.
