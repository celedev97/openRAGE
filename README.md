<div align="center">

<img src="crates/openrage-ui/ui/logo.svg" alt="OpenRAGE logo" width="72">

# OpenRAGE

**The open-source successor to OpenIV — mod GTA V and Red Dead Redemption 2, and explore GTA VI, on Linux, Windows and macOS.**

[![Downloads](https://img.shields.io/github/downloads/Two-Play/openRAGE/total?label=downloads)](https://github.com/Two-Play/openRAGE/releases)
[![Latest release](https://img.shields.io/github/v/release/Two-Play/openRAGE?include_prereleases&label=release)](https://github.com/Two-Play/openRAGE/releases/latest)

### 🌴 New: GTA VI works!

**Browse and search its RPF9 archives, fly over the whole map in 3D, view models, textures and animations, play sounds and videos.**<br>
[What works in GTA VI](https://openrage.dev/gta-vi/) (read-only preview, with your own copy of the game)

Browse and search every archive, preview textures, models, sounds and animations, read metadata as XML,<br>
replace textures and sounds, install and make `.oiv` packages — compatible with OpenIV's `mods` folder, with undo.

**[Website](https://openrage.dev/)** · **[Download](https://github.com/Two-Play/openrage/releases/latest)** · [Getting started](https://openrage.dev/getting-started/) · [Documentation](https://openrage.dev/guide/) · [Command line](https://openrage.dev/cli/)

[![Website](https://img.shields.io/badge/website-openrage.dev-c2410c.svg)](https://openrage.dev/)
[![CI](https://github.com/Two-Play/openrage/actions/workflows/ci.yml/badge.svg)](https://github.com/Two-Play/openrage/actions/workflows/ci.yml)
[![Code quality](https://app.codacy.com/project/badge/Grade/b51832dcb1464119ab0f48db6835ecbf)](https://app.codacy.com/gh/Two-Play/openRAGE/dashboard?utm_source=gh&utm_medium=referral&utm_content=&utm_campaign=Badge_grade)
[![Coverage](https://app.codacy.com/project/badge/Coverage/b51832dcb1464119ab0f48db6835ecbf)](https://app.codacy.com/gh/Two-Play/openRAGE/dashboard?utm_source=gh&utm_medium=referral&utm_content=&utm_campaign=Badge_coverage)
[![Dev environment](https://github.com/Two-Play/openrage/actions/workflows/dev-env.yml/badge.svg)](https://github.com/Two-Play/openrage/actions/workflows/dev-env.yml)
[![License: GPL-3.0](https://img.shields.io/badge/license-GPL--3.0-blue.svg)](LICENSE)
[![Rust 1.99](https://img.shields.io/badge/rust-1.99-orange.svg?logo=rust)](rust-toolchain.toml)
[![Platforms](https://img.shields.io/badge/platform-Linux%20%7C%20Windows%20%7C%20macOS-lightgrey.svg)](#installation)
[![GUI: Slint](https://img.shields.io/badge/GUI-Slint-2379F4.svg)](https://slint.dev)
[![GPU: wgpu](https://img.shields.io/badge/GPU-wgpu-8A2BE2.svg)](https://wgpu.rs)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/overview-dark.png">
  <img alt="OpenRAGE explorer showing a vehicles archive of GTA V with a 3D preview of a car" src="docs/images/overview-light.png" width="900">
</picture>

</div>

> [!NOTE]
> OpenRAGE is an independent community project. It is not affiliated with or endorsed by Rockstar Games or Take-Two Interactive, nor made by the OpenIV team. It contains **no game files and no encryption keys**: keys are taken from your own copy of the game at runtime.

## Highlights

OpenIV's last release was in January 2022. OpenRAGE picks up where it left off and stays compatible with it.

- **GTA VI explorer (preview):** browse and extract RPF9 archives, with folders, names and nested archives; see the whole map in 3D; preview models with their materials, collisions, navigation meshes, textures, metadata and text tables, play sounds and videos, search names and text, list clip dictionaries and play them on vehicles, weapons, props and parts of people.
- **Explorer and search:** archives, even nested ones, open like folders, as a list or as icons; names, hashes and full text of the whole game in milliseconds, with filters.
- **Asset explorer (GTA V, GTA IV and GTA VI):** vehicles, weapons, peds and props with pictures, search and filters; open one in 3D in its colours and liveries, or jump to its file. GTA VI comes without paint and liveries; people are shown without hair, and most clothes and guns in one plain colour.
- **World map (beta):** fly through the whole map of GTA V, GTA IV, Red Dead Redemption 2 and GTA VI.
- **Every major format:** textures, models, audio, videos (Bink 1 and 2, with a player), animations, metadata as XML, collisions, paths, nav meshes, cutscenes, scripts, game text. Texture dictionaries and audio containers open in a window of their own, as in OpenIV.
- **Coming from OpenIV?** Your `mods` folder and `.oiv` packages work as they are ([how to switch](https://openrage.dev/getting-started/#coming-from-openiv)).
- **Mods, safely:** changes to archives go to OpenIV's `mods` folder, not into your game files (unless you choose that; the originals are then kept). They can be undone, and `.oiv` packages show every change before they are installed and can be uninstalled.
- **Make mods (GTA V):** replace textures and sounds, build `.oiv` packages from your changes, create new archives and DLC packs with add-on vehicles, step by step.
- **In your language:** English, German and Spanish; a short tour explains each part of the program. [Help translate](docs/translating.md).
- **Models in:** replace props, vehicle bodies and clothing of GTA V (Legacy and Enhanced) with your own models, from OBJ or OpenIV's openFormats; doors and bonnets keep moving (preview).
- **ASI mods:** see and switch GTA V's ASI mods, and on Linux let Proton load the ASI loader with one click.
- **Tested on the whole game:** every format is checked against every file of GTA V ([details](https://openrage.dev/#status)).

<table>
  <tr>
    <td width="50%"><img alt="A red sports car in the 3D viewer, with its colours and materials" src="docs/images/model-viewer.png"></td>
    <td width="50%"><img alt="A pedestrian in a suit playing a walking animation in the 3D viewer" src="docs/images/ped-animation.png"></td>
  </tr>
  <tr>
    <td width="50%"><img alt="A nav mesh shown in 3D, coloured by kind of ground" src="docs/images/nav-mesh.png"></td>
    <td width="50%"><img alt="The texture window with the markings of an ambulance" src="docs/images/textures.png"></td>
  </tr>
  <tr>
    <td width="50%"><img alt="The asset explorer with pictures of GTA V's vehicles" src="docs/images/assets-vehicles.png"></td>
    <td width="50%"><img alt="ModHub with cards for packages, DLC packs, ASI mods and your changes" src="docs/images/modhub.png"></td>
  </tr>
</table>

More screenshots and all features: **[openrage.dev](https://openrage.dev/)**

## Status

| Game | Archives | Formats |
|---|---|---|
| **GTA V** (Legacy & Enhanced) | ✅ read and edit (mods folder, with undo) | ✅ textures (also inside models) · models · audio (sounds replaced, added and deleted, from WAV files or OpenIV `.oac` exports; not streamed audio) · animations · audio data (`.rel`) · metadata · text · collisions · paths · maps in 3D · cutscenes · scripts · asset explorer · `.oiv` packages (install, create) · new archives and DLC packs · ASI mods (manager, Proton fix on Linux) · ◐ model import from OBJ with compressed textures and detail levels (`.ydr`, `.yft`, `.ydd`, preview; explorer via the OBJ tools plugin) · ◐ maps and other metadata (`.ymap`, `.ytyp`, `.ymt`, …) from edited XML (command line, preview) · [what each format can do](docs/format-support-gta5.md) |
| **GTA VI** (Scarlett build, preview) | ◐ read-only RPF9: the table of contents is read with the game's own executable (one build); without it, a recovery view. Names of models and clips are known, of some other types not | ◐ models with skeletons (their ray-tracing structures, `.#bdr`, `.#bft` and `.#bdd`, open the model they belong to) · clip dictionaries (`.#cd`) and animation dictionaries (`.#ad`) · texture pools (`.ttpf`) and dictionaries (`.#td`; no volumes) · collisions (`.#bn`) · navigation meshes (`.#nv`) · maps in 3D · metadata, maps and text tables as XML (`.#mt`, `.#map`, `.#typ`, `.#ldbmt`, `.#ascd` and others) · height map and mask tiles as pictures (`.#hdat`, `.#msk`) · lists of what motion, rig, filter and particle dictionaries and scripts hold (`.#pm`, `.#mmd`, `.#rd`, `.#fd`, `.#pt`, `.#script` and others) · scripts with their code listing, and as C-like code with the GTA VI script decompiler plugin · audio · videos |
| **Red Dead Redemption 2** | ✅ read, with keys from your own game; file names are collected on first use · ◐ edit (Lenny's Mod Loader `lml/replace` folder, with undo; nested archives rewritten; not yet tried in the game) | ✅ textures (view, replace, add, remove) · ◐ models with moving parts and cloth · texts · metadata ([what can be edited](docs/format-support-rdr2.md)) · audio · animations on fitting models · ped outfits · particles · the map in 3D |
| **GTA IV** (Complete Edition) | ✅ read (IMG3, RPF2, RPF3), key from your own `GTAIV.exe` | ◐ textures · models · collisions · animations · text · scripts · maps in 3D · asset explorer · cutscenes (played with their cast, camera, subtitles and particle effects) · particle effect lists (`.wpfl`) · path nodes and navigation meshes as text · editing `.img`, `.rpf`, placement files, loose files, textures (`.wtd`, inside `.wdr`), path nodes and navigation meshes, and on the command line the meshes of models and collisions (from OBJ), sounds (from WAV), animations and effects (as text) (not tried in the game yet) (update folder, or the game files with originals kept) · [details](docs/format-support-gta4.md) |

**Plugins** (API 0.3, preview): sandboxed WebAssembly plugins add file types, previews (text, tree, table, image, 3D model), tool windows of their own (Tools menu), export and batch actions with access to the game's models and textures, and changes to game files through the `mods` folder (with undo), for every game. ✅ explorer (file list, preview, context menu, Settings → Plugins) and command line (`openrage plugin`), four example plugins and a GTA VI script decompiler included (OBJ export and import, a number and hash converter among them; sources and SDK in [openrage-plugins](https://github.com/openRAGE-org/openrage-plugins)) · the decompiler (preview, a window that switches between the C-like code and OpenRAGE's own listing, export of whole archives) · plugin packages (`.orp`) with install/uninstall in the explorer and the CLI · models into game formats (`build-model`) · ✅ openFormats: OpenIV's text formats (`.odr`, `.oft`, `.odd`, `.otd` with `.mesh`, `.skel`, DDS; `.oac` with WAV files) exported and imported back (preview). [Writing plugins](https://openrage.dev/plugins/)

## Installation

Download the [latest release](https://github.com/Two-Play/openRAGE/releases/latest) for Linux (AppImage, Flatpak or `.tar.gz`), Windows (`.zip`) or macOS (Apple silicon, `.tar.gz`, preview) and start `openrage-gui`. On first start it finds your game and sets up the keys, and later it tells you about new versions (the AppImage and the archives update themselves). Step by step: **[Getting started](https://openrage.dev/getting-started/)**; for GTA VI see [GTA VI](https://openrage.dev/gta-vi/).

To build from source (Rust, pinned in `rust-toolchain.toml`; on Linux also the fontconfig, xkbcommon, Wayland and ALSA development packages; more in [Development](https://openrage.dev/development/)):

```sh
git clone https://github.com/Two-Play/openRAGE.git && cd openRAGE
cargo build --release      # target/release/openrage-gui and target/release/openrage
```

## Documentation

- [Getting started](https://openrage.dev/getting-started/): download, setting up your game, coming from OpenIV
- [Explorer and search](https://openrage.dev/guide/): the window, asset explorer, ModHub, keyboard, search, settings
- [Viewing files](https://openrage.dev/viewers/): what each format shows and exports
- [Modding](https://openrage.dev/modding/): edit mode, editing archives, textures and sounds, undo, `.oiv` packages, DLC packs, the `mods` folder
- [GTA V](https://openrage.dev/gta-v/), [GTA VI](https://openrage.dev/gta-vi/), [GTA IV](https://openrage.dev/gta-iv/) and [Red Dead Redemption 2](https://openrage.dev/rdr2/): setup and what works per game
- [Command line](https://openrage.dev/cli/): every `openrage` command
- [Writing plugins](https://openrage.dev/plugins/): sandboxed WebAssembly plugins, SDK and API
- [Development](https://openrage.dev/development/): building from source, build environment, releases, project layout

When reporting a problem with the explorer, attach its log (**Help → Open log**); [docs/logging.md](docs/logging.md) says where it is kept and what it contains.

The website has its own repository, [openRAGE-org/website](https://github.com/openRAGE-org/website), and is built from Markdown.

## Community

Questions, ideas, or want to show what you made? Join us on **Fluxer**: **[fluxer.gg/rqEWlEQm](https://fluxer.gg/rqEWlEQm)**

New to Fluxer? Open the link and create a free account.

Found a bug or have a feature request? [Open an issue](https://github.com/Two-Play/openrage/issues/new/choose). Want to contribute code? See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

GPL-3.0-only, except `crates/rage-tfit2` (the RDR2 archive cipher, ported from an AGPL-3.0 project), which is AGPL-3.0-only, and the plugin interface and test plugin (`crates/openrage-plugins/wit`, `plugins/`), which are MIT OR Apache-2.0 so that plugins may use any licence (as are the SDK and the example plugins in [openRAGE-org/openrage-plugins](https://github.com/openRAGE-org/openrage-plugins)). See [LICENSE](LICENSE) and [NOTICE.md](NOTICE.md) for third-party attributions, and [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md) for the licenses of all third-party crates in the programs (generated from `Cargo.lock`, checked in CI). The same is in the app under **Help → About OpenRAGE**, via `openrage licenses` and on the [licenses page](https://openrage.dev/licenses/).

Grand Theft Auto, Red Dead Redemption, RAGE and Rockstar Games are trademarks of Take-Two Interactive Software, Inc.
