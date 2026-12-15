//! `openrage` — command-line access to RAGE game archives.
#![forbid(unsafe_code)]

/// `println!` that exits quietly when stdout is closed (e.g. piped into `head`).
macro_rules! outln {
    ($($t:tt)*) => {{
        use std::io::Write as _;
        if writeln!(std::io::stdout().lock(), $($t)*).is_err() {
            std::process::exit(0);
        }
    }};
}

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand};
use openrage_app::config::Config;
use openrage_app::detect::{collect_archives, collect_rpfs};
use openrage_app::extract::{extract_entry, human_size as human};
use openrage_app::install::{self, Op};
use openrage_app::setup::{self, KeySource};
use rage_crypto::GtaVKeys;
use rage_rpf::vfs::{self, Node};
use rage_rpf::{EntryId, Rpf7};
use rayon::prelude::*;

mod cli;
mod cmd;

use cli::*;
use cmd::*;

/// `--json`: commands that support it print JSON instead of text.
static JSON: AtomicBool = AtomicBool::new(false);

pub(crate) fn json() -> bool {
    JSON.load(std::sync::atomic::Ordering::Relaxed)
}

/// The rows of a listing: lines of text, or with `--json` one JSON array that
/// is written row by row (a recursive listing of the game has millions).
pub(crate) struct Rows {
    json: bool,
    first: bool,
}

impl Rows {
    pub(crate) fn start() -> Self {
        let json = json();
        if json {
            outln!("[");
        }
        Self { json, first: true }
    }

    /// One row: `text` for the text output, `value` for JSON.
    pub(crate) fn row(&mut self, text: impl FnOnce() -> String, value: serde_json::Value) {
        if self.json {
            let sep = if self.first { "" } else { "," };
            outln!("{sep}{value}");
        } else {
            outln!("{}", text());
        }
        self.first = false;
    }

    pub(crate) fn finish(self) {
        if self.json {
            outln!("]");
        }
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    JSON.store(cli.json, std::sync::atomic::Ordering::Relaxed);
    let mut cfg = Config::load();
    let game_dir = cli.game.clone().or_else(|| cfg.game_dir.clone());

    if let Command::Keys { exe, magic, download_magic } = &cli.command {
        let game_dir = game_dir.context("no game directory given; pass --game <DIR>")?;
        let game_dir = openrage_app::gta4::normalize_dir(&game_dir);
        if openrage_app::gta4::is_gta4_dir(&game_dir) {
            cmd_gta4_keys(&game_dir)?;
            cfg.remember_game(&game_dir);
            cfg.game_dir = Some(game_dir);
            cfg.save()?;
            return Ok(());
        }
        let magic = if *download_magic {
            outln!("{}", openrage_app::setup::CODEWALKER_MAGIC_NOTICE);
            let path = openrage_app::setup::download_codewalker_magic()?;
            outln!("Saved {}.", path.display());
            Some(path)
        } else {
            magic.clone().or_else(|| cfg.magic_path.clone())
        };
        cmd_keys(&game_dir, exe.as_deref(), magic.as_deref())?;
        cfg.game_dir = Some(game_dir);
        cfg.magic_path = magic;
        cfg.save()?;
        return Ok(());
    }

    if let Command::Ttpf { path, export, from, count, max_side } = &cli.command {
        return cmd_ttpf(path, export.as_deref(), *from, *count, *max_side);
    }

    if let Command::Rpf8 { path, list, textures, models, text, meta, rebuild, audio, anims } = &cli.command {
        let checks = Checks {
            textures: *textures,
            models: *models,
            texts: *text,
            meta: *meta,
            rebuild: *rebuild,
            audio: *audio,
            anims: *anims,
        };
        return cmd_rpf8(path, *list, checks);
    }
    if let Command::Gta6Names { list, download, no_list, count, only } = &cli.command {
        let opts = Gta6NamesOpts {
            list: list.as_deref(),
            download: *download,
            no_list: *no_list,
            count: *count,
            only: only.as_deref(),
        };
        return cmd_gta6_names(&mut cfg, game_dir.as_deref(), &opts);
    }
    // Managing plugins needs no game; previews and actions use it when there is one.
    if let Command::Plugin(cmd) = &cli.command
        && (game_dir.is_none()
            || matches!(
                cmd,
                PluginCommand::List
                    | PluginCommand::Info { .. }
                    | PluginCommand::Enable { .. }
                    | PluginCommand::Disable { .. }
                    | PluginCommand::Install { .. }
                    | PluginCommand::Uninstall { .. }
                    | PluginCommand::Pack { .. }
            ))
    {
        return cmd_plugin(&mut cfg, None, cmd);
    }
    // New archives need no game; inside its folder they go into the mods folder.
    if let Command::Archive(cmd) = &cli.command {
        let game_dir = game_dir.as_deref().map(openrage_app::gta4::normalize_dir);
        return cmd_archive(game_dir.as_deref(), cmd);
    }
    // A pack written into a folder needs no game.
    if let Command::Dlc(cmd @ DlcCommand::New { out, oiv, .. }) = &cli.command
        && (out.is_some() || oiv.is_some())
    {
        let game_dir = game_dir.as_deref().map(openrage_app::gta4::normalize_dir);
        return cmd_dlc(game_dir.as_deref(), None, cmd);
    }
    // Packing a folder needs no game; with one, archives it has are not created.
    if let Command::Oiv(OivCommand::Pack { dir, out, package }) = &cli.command {
        let game_dir = game_dir.as_deref().map(openrage_app::gta4::normalize_dir);
        return cmd_oiv_pack(game_dir.as_deref(), dir, out.as_deref(), package);
    }
    if let Command::Update { check, pre } = &cli.command {
        return cmd_update(&cfg, *check, *pre);
    }
    if let Command::Licenses { text, all } = &cli.command {
        return cmd_licenses(text.as_deref(), *all);
    }
    if let Command::Rdr2Names { game, import } = &cli.command {
        return cmd_rdr2_names(game, import.as_deref());
    }
    if let Command::Rdr2Keys { game, dump, file } = &cli.command {
        return cmd_rdr2_keys(game, dump.as_deref(), file.as_deref());
    }

    let game_dir = game_dir.context("no game directory configured; run `openrage --game <DIR> keys` first")?;
    let game_dir = openrage_app::gta4::normalize_dir(&game_dir);
    let gta4 = openrage_app::gta4::is_gta4_dir(&game_dir);
    if gta4 && let Err(e) = openrage_app::gta4::register(&game_dir) {
        eprintln!("warning: GTA IV archive key: {e:#}");
    }
    let rdr2 = openrage_app::detect::is_rdr2_dir(&game_dir);
    if rdr2 {
        openrage_app::rdr2::register(&game_dir)?;
    }
    let keys = openrage_app::load_keys().unwrap_or_else(|e| {
        eprintln!("warning: {e}");
        None
    });
    // GTA VI archives are read through once to find their files; say so.
    openrage_app::rpf9::register(Arc::new(|step| {
        use std::io::IsTerminal;
        static SHOWN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(u64::MAX);
        let err = std::io::stderr();
        match step {
            Some((name, 0, _)) => {
                eprintln!("Indexing {name}: reading the whole archive once, the result is kept for next time.");
            }
            Some((_, done, total)) if err.is_terminal() && total > 0 => {
                let percent = done * 100 / total;
                if SHOWN.swap(percent, std::sync::atomic::Ordering::Relaxed) != percent {
                    eprint!("\r{percent:>3} %");
                }
            }
            None if err.is_terminal() => eprint!("\r      \r"),
            _ => {}
        }
    }));
    openrage_app::gta6::names::use_configured_list(&cfg);

    match cli.command {
        Command::Keys { .. }
        | Command::Rpf8 { .. }
        | Command::Ttpf { .. }
        | Command::Rdr2Keys { .. }
        | Command::Rdr2Names { .. }
        | Command::Gta6Names { .. }
        | Command::Update { .. }
        | Command::Archive(_)
        | Command::Licenses { .. } => {
            unreachable!()
        }
        Command::Ls { path, recursive } => cmd_ls(&game_dir, &path, recursive, keys),
        Command::Info { path } => cmd_info(&game_dir, &path, keys),
        Command::Extract { paths, out, expand_archives, format } => {
            cmd_extract_paths(&game_dir, &paths, &out, expand_archives, &format, keys)
        }
        Command::Find { pattern, r#in } => cmd_find(&game_dir, &r#in, &pattern, keys),
        Command::Verify {
            path,
            textures,
            models,
            audio,
            animations,
            meta,
            text,
            particles,
            collisions,
            paths,
            scripts,
            media,
            cutscenes,
            rebuild,
            openformats,
        } if openrage_app::detect::is_gta6_dir(&game_dir) => {
            if textures
                || models
                || audio
                || meta
                || text
                || particles
                || collisions
                || paths
                || scripts
                || media
                || cutscenes
                || rebuild
                || openformats
            {
                bail!(
                    "GTA VI verification checks archive data, or clip dictionaries with --animations; use `verify <path>` without other format or rebuild flags"
                );
            }
            if animations {
                return cmd_verify_animations(&game_dir, &path, keys);
            }
            cmd_verify(&game_dir, &path, keys)
        }
        Command::Verify { path, models: true, .. } if gta4 => cmd_verify_gta4_models(&game_dir, &path),
        Command::Verify { path, models: true, openformats: true, .. } => cmd_verify_openformats(&game_dir, &path, keys),
        Command::Verify { path, models: true, rebuild: true, .. } => cmd_verify_model_writer(&game_dir, &path, keys),
        Command::Verify { path, models: true, .. } => cmd_verify_models(&game_dir, &path, keys),
        Command::Verify { path, audio: true, .. } => cmd_verify_audio(&game_dir, &path, keys),
        Command::Verify { path, media: true, .. } => cmd_verify_media(&game_dir, &path, keys),
        Command::Verify { path, scripts: true, .. } if gta4 => cmd_verify_gta4_scripts(&game_dir, &path),
        Command::Verify { path, scripts: true, .. } => cmd_verify_scripts(&game_dir, &path, keys),
        Command::Verify { path, paths: true, .. } => cmd_verify_paths(&game_dir, &path, keys),
        Command::Verify { path, collisions: true, .. } if gta4 => cmd_verify_gta4_collisions(&game_dir, &path),
        Command::Verify { path, collisions: true, rebuild: true, .. } => {
            cmd_verify_collision_writer(&game_dir, &path, keys)
        }
        Command::Verify { path, collisions: true, .. } => cmd_verify_collisions(&game_dir, &path, keys),
        Command::Verify { path, particles: true, .. } => cmd_verify_particles(&game_dir, &path, keys),
        Command::Verify { path, text: true, .. } if gta4 => cmd_verify_gta4_text(&game_dir, &path),
        Command::Verify { path, text: true, .. } => cmd_verify_text(&game_dir, &path, keys),
        Command::Verify { path, meta: true, rebuild: true, .. } => cmd_verify_pso_rebuild(&game_dir, &path, keys),
        Command::Verify { path, meta: true, .. } => cmd_verify_meta(&game_dir, &path, keys),
        Command::Verify { path, cutscenes: true, .. } if gta4 => cmd_verify_gta4_cutscenes(&game_dir, &path),
        Command::Verify { cutscenes: true, .. } => bail!("--cutscenes checks GTA IV cutscenes; this is not GTA IV"),
        Command::Cutscene { path, models, map } => cmd_gta4_cutscene(&game_dir, &path, models, map),
        Command::Rdr2Ped { name, outfit, check, load } => cmd_rdr2_ped(&game_dir, name.as_deref(), outfit, check, load),
        Command::Verify { path, animations: true, .. } if gta4 => cmd_verify_gta4_animations(&game_dir, &path),
        Command::Verify { path, animations: true, .. } => cmd_verify_animations(&game_dir, &path, keys),
        Command::Verify { path, textures: false, models: false, rebuild: true, .. } if rdr2 => {
            cmd_verify_rdr2_rebuild(&game_dir, &path)
        }
        Command::Verify { path, textures: false, rebuild: true, .. } if gta4 => {
            cmd_verify_gta4_tables(&game_dir, &path)
        }
        Command::Verify { textures: false, rebuild: true, .. } => {
            bail!("--rebuild needs --textures or --models (or a GTA IV or RDR2 game)")
        }
        Command::Verify { path, textures: false, .. } if gta4 => cmd_verify_gta4(&game_dir, &path),
        Command::Verify { path, textures: false, .. } => cmd_verify(&game_dir, &path, keys),
        Command::Verify { path, textures: true, rebuild, .. } if gta4 => {
            cmd_verify_gta4_textures(&game_dir, &path, rebuild)
        }
        Command::Verify { path, textures: true, rebuild, .. } => cmd_verify_textures(&game_dir, &path, rebuild, keys),
        Command::Textures { path, sets, removes, save, format, size, mips, srgb, linear, .. }
            if !sets.is_empty() || !removes.is_empty() =>
        {
            let pictures =
                PictureOptions { format, size, mips, srgb: srgb.then_some(true).or(linear.then_some(false)) };
            cmd_edit_textures(
                &game_dir,
                &path,
                TextureEdits { sets: &sets, removes: &removes },
                &pictures,
                save.as_deref(),
                keys,
            )
        }
        Command::Textures { path, export, png, .. } => cmd_textures(&game_dir, &path, export.as_deref(), png, keys),
        Command::Index => cmd_index(&game_dir, keys),
        Command::Model { path, export, render, yaw, anim, outfit } => {
            let view = ModelOutput { export: export.as_deref(), render: render.as_deref(), yaw, anim: anim.as_deref() };
            cmd_model(&game_dir, &path, outfit, view, keys)
        }
        Command::Clips { path, clip } => cmd_clips(&game_dir, &path, clip.as_deref(), keys),
        Command::ExportOpenformats { path, out } => cmd_export_openformats(&game_dir, &path, &out, keys),
        Command::ImportOpenformats { path, file, out, mods } => {
            cmd_import_openformats(&game_dir, &path, &file, out.as_deref(), mods, keys)
        }
        Command::ReplaceModel { path, obj, out, mods, shader, lod, no_textures, drawable, collision } => {
            let options = ReplaceOptions {
                out: out.as_deref(),
                mods,
                shader,
                lods: &lod,
                textures: !no_textures,
                drawable: drawable.as_deref(),
                collision: collision.as_deref(),
            };
            cmd_replace_model(&game_dir, &path, &obj, options, keys)
        }
        Command::World { x, y, z, radius } => {
            let started = Instant::now();
            let world = openrage_app::world::load(&game_dir, keys.clone())?;
            outln!(
                "{} map files, {} archetypes ({:.1}s)",
                world.maps.len(),
                world.archetypes.len(),
                started.elapsed().as_secs_f32()
            );
            let near = openrage_app::world::objects_near(&world, &game_dir, keys, [x, y, z], radius);
            let mut counts: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
            for p in &near {
                *counts.entry(p.archetype.as_str()).or_default() += 1;
            }
            outln!("{} objects within {radius} m ({:.1}s):", near.len(), started.elapsed().as_secs_f32());
            for (a, n) in counts {
                outln!("  {n:>4} × {a}");
            }
            Ok(())
        }
        Command::Map { path, render, yaw, export, check } if gta4 => {
            cmd_map_gta4(&game_dir, path.as_deref(), render.as_deref(), yaw, export.as_deref(), check)
        }
        Command::Map { path, render, yaw, export, check } => {
            cmd_map(&game_dir, path.as_deref(), render.as_deref(), yaw, export.as_deref(), check, keys)
        }
        Command::Natives { file } => {
            let n = openrage_app::natives::import(&file)?;
            outln!("Imported {n} native names; script disassemblies now show them.");
            Ok(())
        }
        Command::Media { path, frames, every, wav, swf } => {
            cmd_media(&game_dir, &path, frames.as_deref(), every, wav.as_deref(), swf.as_deref(), keys)
        }
        Command::Script { path, out, strings } => cmd_script(&game_dir, &path, out.as_deref(), strings, keys),
        Command::Particles { path } => cmd_particles(&game_dir, &path, keys),
        Command::Text { path, out, import: None } => cmd_text(&game_dir, &path, out.as_deref(), keys),
        Command::Text { path, import: Some(file), .. } => cmd_import_wpl(&game_dir, &path, &file, keys),
        Command::Xml { path, out, tree } => cmd_xml(&game_dir, &path, out.as_deref(), tree, keys),
        Command::Audio { path, export, entries, find, entry } => {
            if openrage_app::audiodata::is_audio_data(&path) {
                let show = AudioDataShow::new(entries, find, entry);
                cmd_audio_data(&game_dir, &path, &show, keys)
            } else {
                cmd_audio(&game_dir, &path, export.as_deref(), keys)
            }
        }
        Command::Put { file, target } => cmd_put(&game_dir, &file, &target, keys),
        Command::Rm { path } => cmd_edit(&game_dir, &path, Op::Remove, &format!("Removed {path}"), keys),
        Command::Mv { from, to } => cmd_mv(&game_dir, &from, &to, keys),
        Command::Mkdir { path } => cmd_edit(&game_dir, &path, Op::CreateDir, &format!("Created folder {path}"), keys),
        Command::History => cmd_history(&game_dir),
        Command::Dlc(cmd) => cmd_dlc(Some(&game_dir), keys, &cmd),
        Command::Oiv(cmd) => cmd_oiv(&game_dir, cmd, keys),
        Command::Asi { cmd } => cmd_asi(&game_dir, cmd),
        Command::Plugin(cmd) => {
            let game: Arc<dyn openrage_plugins::GameFiles> =
                Arc::new(openrage_app::plugins::GameDir::new(&game_dir, keys.clone()));
            cmd_plugin(&mut cfg, Some((&game_dir, keys, game)), &cmd)
        }
        Command::Undo => cmd_undo(&game_dir),
        Command::WriteTarget { target } => cmd_write_target(&game_dir, target.as_deref()),
        Command::Originals { restore, restore_all, yes } => {
            cmd_originals(&game_dir, restore.as_deref(), restore_all, yes)
        }
        Command::Mods { changes, deep } => cmd_mods(&game_dir, changes, deep, keys),
        Command::Repack { archive, out, sets, removes } => cmd_repack(&game_dir, &archive, &out, &sets, &removes, keys),
        Command::Search { query, limit, lang } => {
            let lang = match lang.as_deref() {
                Some("all") => None,
                Some(l) => Some(l.to_ascii_lowercase()),
                None => openrage_app::game_language_from_locale().map(str::to_owned),
            };
            cmd_search(&game_dir, &query, limit, lang.as_deref(), keys)
        }
    }
}
