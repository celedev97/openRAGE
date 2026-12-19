//! `gta6-names`: a list of paths for naming GTA VI's archive entries, and how
//! many entries have a name.

use std::path::Path;

use anyhow::{Context, Result, bail};
use openrage_app::config::Config;
use openrage_app::gta6::names::{self, Named};

use crate::{Rows, json};

pub(crate) struct Gta6NamesOpts<'a> {
    pub list: Option<&'a Path>,
    pub download: bool,
    pub no_list: bool,
    pub count: bool,
    pub only: Option<&'a str>,
}

pub(crate) fn cmd_gta6_names(cfg: &mut Config, game_dir: Option<&Path>, opts: &Gta6NamesOpts) -> Result<()> {
    let changed = change_list(cfg, opts)?;
    if opts.count {
        return count(cfg, gta6_dir(game_dir)?, opts.only);
    }
    if !changed {
        show_list(cfg);
    }
    Ok(())
}

/// Downloads, sets or forgets the list; whether one of them was asked for.
fn change_list(cfg: &mut Config, opts: &Gta6NamesOpts) -> Result<bool> {
    if opts.download {
        outln!("{}", names::DOWNLOAD_NOTICE);
        let path = names::download_list(&mut show_progress())?;
        remember_list(cfg, &path)?;
    } else if let Some(list) = opts.list {
        remember_list(cfg, list)?;
    } else if opts.no_list {
        cfg.gta6_names = None;
        cfg.save()?;
        outln!("The name list is no longer used.");
    } else {
        return Ok(false);
    }
    Ok(true)
}

/// Writes how far a download is to stderr, when that is a terminal.
fn show_progress() -> impl FnMut(u64, Option<u64>) {
    use std::io::IsTerminal;
    let terminal = std::io::stderr().is_terminal();
    let mut shown = None;
    move |done, total| {
        let Some(total) = total.filter(|t| *t > 0 && terminal) else { return };
        let percent = done * 100 / total;
        if shown != Some(percent) {
            shown = Some(percent);
            eprint!("\r{percent:>3} %");
            if done >= total {
                eprint!("\r      \r");
            }
        }
    }
}

fn gta6_dir(game_dir: Option<&Path>) -> Result<&Path> {
    let game_dir = game_dir.context("no game directory configured; pass --game <DIR>")?;
    if !(openrage_app::detect::game_of(game_dir, &["gta6"]) == Some(openrage_app::batch::Game::Gta6)) {
        bail!("{} is not a GTA VI folder", game_dir.display());
    }
    Ok(game_dir)
}

fn show_list(cfg: &Config) {
    match names::list_path(cfg) {
        Some(path) => outln!("Name list: {}", path.display()),
        None => outln!("No name list is used; add one with --list <FILE>."),
    }
}

fn remember_list(cfg: &mut Config, list: &Path) -> Result<()> {
    let list = std::path::absolute(list).unwrap_or_else(|_| list.to_path_buf());
    let added = names::use_list(Some(&list))?;
    cfg.gta6_names = Some(list.clone());
    cfg.save()?;
    outln!("Using {}: {added} names to try.", list.display());
    if std::env::var_os(names::LIST_ENV).is_some() {
        outln!("Note: {} is set and takes the place of this list.", names::LIST_ENV);
    }
    Ok(())
}

/// Counts without the list, then with it (when there is one).
fn count(cfg: &Config, game_dir: &Path, only: Option<&str>) -> Result<()> {
    names::use_list(None)?;
    let own = names::count_named(game_dir, only);
    let listed = match names::list_path(cfg) {
        Some(path) => {
            names::use_list(Some(&path))?;
            Some(names::count_named(game_dir, only))
        }
        None => None,
    };
    if own.is_empty() {
        bail!("no GTA VI archives found");
    }
    print_counts(&own, listed.as_deref());
    Ok(())
}

fn percent(named: usize, total: usize) -> f64 {
    if total == 0 { 100.0 } else { named as f64 * 100.0 / total as f64 }
}

fn print_counts(own: &[Named], listed: Option<&[Named]>) {
    let mut rows = Rows::start();
    let mut sum = Named { archive: "all".into(), ..Named::default() };
    let mut sum_listed = Named::default();
    for (i, o) in own.iter().enumerate() {
        let l = listed.and_then(|l| l.get(i));
        sum.named += o.named;
        sum.total += o.total;
        sum.unread += o.unread;
        sum_listed.named += l.map_or(0, |l| l.named);
        rows.row(|| line(o, l), value(o, l));
    }
    let total_listed = listed.map(|_| Named { total: sum.total, ..sum_listed.clone() });
    rows.row(|| line(&sum, total_listed.as_ref()), value(&sum, total_listed.as_ref()));
    rows.finish();
    if !json() && sum.unread > 0 {
        outln!("{} archives could not be read (not counted).", sum.unread);
    }
}

fn line(own: &Named, listed: Option<&Named>) -> String {
    let mut text = format!(
        "{:<56} {:>8} of {:>8} named ({:5.1} %)",
        own.archive,
        own.named,
        own.total,
        percent(own.named, own.total)
    );
    if let Some(l) = listed {
        text.push_str(&format!(
            "   with list {:>8} ({:5.1} %, +{})",
            l.named,
            percent(l.named, own.total),
            l.named.saturating_sub(own.named)
        ));
    }
    text
}

fn value(own: &Named, listed: Option<&Named>) -> serde_json::Value {
    serde_json::json!({
        "archive": own.archive,
        "named": own.named,
        "total": own.total,
        "unread": own.unread,
        "named_with_list": listed.map(|l| l.named),
    })
}
