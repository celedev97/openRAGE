//! `openrage verify`: archive data and game-specific formats.
//!
//! Every check has the same frame: the walker hands each wanted file to a
//! check of its kind on every core ([`for_each_entry_parallel`]), each worker
//! counts into its own stats, and the stats are merged, the errors sorted and
//! a summary printed.

use crate::*;

/// Stats one worker of a check keeps: counters, added up over the workers, and errors.
pub(crate) trait CheckStats: Default + Send {
    /// Adds the counters and errors of another worker.
    fn merge(&mut self, other: Self);
    /// The errors, taken out of the stats.
    fn take_errors(&mut self) -> Vec<String>;
}

/// A [`CheckStats`] whose counters all add up, with an `errors` field.
macro_rules! check_stats {
    ($(#[$meta:meta])* $name:ident { $($(#[$field_meta:meta])* $field:ident: $ty:ty),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Default)]
        struct $name {
            $($(#[$field_meta])* $field: $ty,)*
            errors: Vec<String>,
        }

        impl $crate::cmd::verify::CheckStats for $name {
            fn merge(&mut self, other: Self) {
                $(self.$field += other.$field;)*
                self.errors.extend(other.errors);
            }

            fn take_errors(&mut self) -> Vec<String> {
                std::mem::take(&mut self.errors)
            }
        }
    };
}
pub(crate) use check_stats;

mod animations;
mod archives;
mod collision;
mod formats;
mod meta;
mod model_writer;
mod parallel;
mod textures;

pub(crate) use animations::*;
pub(crate) use archives::*;
pub(crate) use collision::*;
pub(crate) use formats::*;
pub(crate) use meta::*;
pub(crate) use model_writer::*;
pub(crate) use parallel::*;
pub(crate) use textures::*;

/// The extensions of GTA V's models: drawables, fragments and drawable dictionaries.
const MODEL_EXTENSIONS: [&str; 3] = [".ydr", ".yft", ".ydd"];

/// Whether a file name ends with one of `extensions` (lower case, with the dot), in any case.
fn has_extension(name: &str, extensions: &[&str]) -> bool {
    let name = name.to_ascii_lowercase();
    extensions.iter().any(|x| name.ends_with(x))
}

/// Merges the stats of every worker; returns them and every error (those of
/// `more` too), sorted.
pub(crate) fn merge_checked<S: CheckStats>(all: Vec<S>, more: Vec<String>) -> (S, Vec<String>) {
    let mut total = S::default();
    for s in all {
        total.merge(s);
    }
    let mut errors = total.take_errors();
    errors.extend(more);
    errors.sort();
    (total, errors)
}

/// Runs `work` on every entry `wanted` accepts below the archive roots and
/// merges the stats: see [`merge_checked`].
fn check_entries<S: CheckStats>(
    starts: &[Start],
    wanted: impl Fn(&rage_rpf::Entry) -> bool + Sync,
    work: impl Fn(&Rpf7, EntryId, &str, &mut S) + Sync,
) -> (S, Vec<String>) {
    let (all, nested) = for_each_entry_parallel(starts, wanted, work);
    merge_checked(all, nested)
}

/// Reads a resource and parses it.
fn parse_resource<T, E>(
    a: &Rpf7,
    id: EntryId,
    parse: impl FnOnce(&rage_resource::Resource) -> Result<T, E>,
) -> Result<T>
where
    E: std::error::Error + Send + Sync + 'static,
{
    Ok(parse(&a.read_resource(id)?)?)
}

/// Prints the first `limit` errors, one `FAIL` line each.
pub(crate) fn print_failures(errors: &[String], limit: usize) {
    for e in errors.iter().take(limit) {
        outln!("FAIL {e}");
    }
}

/// Fails with the number of errors, if there are any.
pub(crate) fn fail_on_errors(errors: &[String]) -> Result<()> {
    if !errors.is_empty() {
        bail!("{} errors", errors.len());
    }
    Ok(())
}

/// The errors of a writer check, after its summary: the first 30, indented,
/// then fails with how many `what` failed.
fn list_failures(errors: &[String], what: &str) -> Result<()> {
    for e in errors.iter().take(30) {
        outln!("  {e}");
    }
    if errors.is_empty() { Ok(()) } else { bail!("{} {what} failed", errors.len()) }
}

/// The game `game_dir` holds, for a command that differs by game. A folder with no known game
/// is treated as GTA V (the general checks). A folder with the programs of several games is an
/// error unless `chosen` (`--use-game`) names one of them: which one to use is not guessed. `chosen`
/// must be a game the folder holds.
pub(crate) fn single_game(game_dir: &Path, chosen: Option<GameChoice>) -> Result<rage_core::game::Game> {
    use rage_core::game::{Detection, Game, Gta5Edition};
    let detection = Game::detect(game_dir);
    if let Some(want) = chosen {
        let held: Vec<&str> = detection.candidates().iter().map(|g| g.name()).collect();
        return detection.candidates().iter().copied().find(|g| g.key() == want.key()).with_context(|| {
            if held.is_empty() {
                format!("--use-game {}: {} holds no known game", want.key(), game_dir.display())
            } else {
                format!("--use-game {}: {} holds {}, not that game", want.key(), game_dir.display(), held.join(" and "))
            }
        });
    }
    match detection {
        Detection::Found(game) => Ok(game),
        Detection::Unknown => Ok(Game::Gta5(Gta5Edition::Legacy)),
        Detection::Ambiguous(games) => {
            let names: Vec<&str> = games.iter().map(|g| g.name()).collect();
            let keys: Vec<&str> = games.iter().map(|g| g.key()).collect();
            bail!(
                "{} holds the programs of {}; it is not clear which game to use. Choose one with --use-game <{}>, or move the programs of the others away",
                game_dir.display(),
                names.join(" and "),
                keys.join("|")
            )
        }
    }
}

/// Runs the check `route` names (see [`verify_route::route`]).
pub(crate) fn run_verify(
    route: verify_route::Route,
    game_dir: &Path,
    path: &str,
    rebuild: bool,
    keys: Option<Arc<GtaVKeys>>,
) -> Result<()> {
    use verify_route::Route::*;
    match route {
        Gta6Rejected => bail!(
            "GTA VI verification checks archive data, or clip dictionaries with --animations; use `verify <path>` without other format or rebuild flags"
        ),
        Gta6Animations | Animations => cmd_verify_animations(game_dir, path, keys),
        Gta6Archives | Archives => cmd_verify(game_dir, path, keys),
        Gta4ModelsRebuild => cmd_verify_gta4_models_rebuild(game_dir, path),
        Gta4Models => cmd_verify_gta4_models(game_dir, path),
        OpenFormats => cmd_verify_openformats(game_dir, path, keys),
        ModelWriter => cmd_verify_model_writer(game_dir, path, keys),
        Models => cmd_verify_models(game_dir, path, keys),
        Gta4Sounds => cmd_verify_gta4_sounds(game_dir, path),
        Audio => cmd_verify_audio(game_dir, path, keys),
        Media => cmd_verify_media(game_dir, path, keys),
        Gta4Scripts => cmd_verify_gta4_scripts(game_dir, path),
        Scripts => cmd_verify_scripts(game_dir, path, keys),
        Paths => cmd_verify_paths(game_dir, path, keys),
        Gta4CollisionsRebuild => cmd_verify_gta4_collisions_rebuild(game_dir, path),
        Gta4Collisions => cmd_verify_gta4_collisions(game_dir, path),
        CollisionWriter => cmd_verify_collision_writer(game_dir, path, keys),
        Collisions => cmd_verify_collisions(game_dir, path, keys),
        Particles => cmd_verify_particles(game_dir, path, keys),
        Gta4Text => cmd_verify_gta4_text(game_dir, path),
        Text => cmd_verify_text(game_dir, path, keys),
        MetaRebuild => cmd_verify_meta_rebuild(game_dir, path, keys),
        Meta => cmd_verify_meta(game_dir, path, keys),
        Gta4Cutscenes => cmd_verify_gta4_cutscenes(game_dir, path),
        CutscenesNotGta4 => bail!("--cutscenes checks GTA IV cutscenes; this is not GTA IV"),
        Gta4AnimationsRebuild => cmd_verify_gta4_animations_rebuild(game_dir, path),
        Gta4Animations => cmd_verify_gta4_animations(game_dir, path),
        Rdr2Rebuild => cmd_verify_rdr2_rebuild(game_dir, path),
        Gta4Tables => cmd_verify_gta4_tables(game_dir, path),
        RebuildNeedsTexturesOrModels => bail!("--rebuild needs --textures or --models (or a GTA IV or RDR2 game)"),
        Gta4Archives => cmd_verify_gta4(game_dir, path),
        Gta4Textures => cmd_verify_gta4_textures(game_dir, path, rebuild),
        Textures => cmd_verify_textures(game_dir, path, rebuild, keys),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    check_stats! {
        Counts {
            files: usize,
            seconds: f32,
        }
    }

    #[test]
    fn merged_stats_add_up_and_errors_come_sorted() {
        let a = Counts { files: 2, seconds: 1.5, errors: vec!["b.ydr: bad".into()] };
        let b = Counts { files: 1, seconds: 0.5, errors: vec!["a.ydr: bad".into()] };
        let (total, errors) = merge_checked(vec![a, b], vec!["0.rpf: does not open".into()]);
        assert_eq!((total.files, total.seconds), (3, 2.0));
        assert!(total.errors.is_empty());
        assert_eq!(errors, ["0.rpf: does not open", "a.ydr: bad", "b.ydr: bad"]);
    }

    #[test]
    fn extensions_match_in_any_case() {
        assert!(has_extension("Vehicles/ADDER.YFT", &MODEL_EXTENSIONS));
        assert!(has_extension("a.ydd", &MODEL_EXTENSIONS));
        assert!(!has_extension("a.ytd", &MODEL_EXTENSIONS));
        assert!(!has_extension("ydr", &[".ydr"]));
    }
}
