# Fuzzing the file parsers

OpenRAGE reads game files that come from anywhere: downloaded mods, damaged
archives, other tools' output. Whatever bytes these files hold, a parser may
return an error, but it must never panic, hang or run out of memory. These
fuzz targets throw generated inputs at the parsers to find the cases where
they do.

They use [cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz) (libFuzzer) and
need a nightly toolchain. This folder is a workspace of its own: `cargo test`
in the main workspace does not build it.

## Setup

```bash
rustup toolchain install nightly --profile minimal
cargo +nightly install cargo-fuzz --locked
```

## Targets

| Target | What it reads |
|---|---|
| `rpf7` | GTA V archives: table of contents, entry data, nested archives |
| `gta4_archive` | GTA IV archives: IMG3, RPF2, RPF3 |
| `rpf8` | RDR2 archives and standalone RSC8 resources |
| `rsc_file` | Compressed resource files (RSC7, RSC5) and DDS textures |
| `resource` | Every parser that reads resource pages: textures (and their pixel decoding), models, collision, animation, scripts, metadata, map paths, for GTA IV, GTA V and RDR2 |
| `byte_formats` | Formats read straight from bytes: GXT/GXT2 text, PSO/RBF/PSIN metadata, AWC audio, IVAUD, Bink, masks, height maps, scripts |

`resource` and `byte_formats` cover many parsers each: the first byte of an
input picks the parser. `resource` builds the resource from raw pages instead
of a compressed file, so mutations land in the structures the parsers read
rather than in a deflate stream. The layout is described at
`openrage_fuzz::resource` in `src/lib.rs`.

The archive readers open files by path, so their targets write each input to
a scratch file first (in `/dev/shm` where there is one).

## Running

From this folder:

```bash
cargo +nightly fuzz run -O rpf7 corpus/rpf7 seeds/rpf7 -- -max_len=65536 -rss_limit_mb=4096 -timeout=10
```

`corpus/<target>` is where libFuzzer keeps the inputs it finds interesting; it
is not checked in. `seeds/<target>` holds small valid files to start from.
Add `-max_total_time=600` to stop after ten minutes, and `-jobs=8 -workers=8`
to use more cores. List the targets with `cargo +nightly fuzz list`.

The options matter: the seeds are bigger than libFuzzer's default 4 KiB limit,
and the parsers may legitimately use more than the default 2 GiB of memory on
a huge declared size (`rage_rpf::MAX_UNPACKED`, `rage_resource::MAX_PAGES`).

## When it finds something

A crash stops the run and saves the input to `artifacts/<target>/crash-…`.
Replay it, with the stack trace:

```bash
cargo +nightly fuzz run -O rpf7 artifacts/rpf7/crash-…
```

Shrink it before writing a test:

```bash
cargo +nightly fuzz tmin -O rpf7 artifacts/rpf7/crash-…
```

Then fix the parser and add the minimised input as a regression test in the
crate's own tests (a byte array in the test is fine when it is small).

## Seeds

`seeds/` is made by `examples/seeds.rs` from OpenRAGE's own writers. Rerun it
after a writer changes:

```bash
cargo +nightly run --example seeds
```

Never add real game files to `seeds/`: they are not ours to distribute.

## CI

The CI job `fuzz` builds every target and replays its seeds (`-runs=0`). It
does not fuzz: it checks that the targets still compile against the current
APIs and that the seeds pass, with the same answer on every run.
