//! `openrage verify --audio` for GTA IV: banks and streams of sounds.

use super::*;
use rage_formats::ivaud::{self, SoundFile};

check_stats! {
    SoundStats {
        banks: usize,
        streams: usize,
        sounds: usize,
        seconds: usize,
        /// Sounds in a codec that is not read.
        unread: usize,
        /// Files that cannot be written.
        refused: usize,
    }
}

fn check_sounds(a: &Gta4Archive, id: Gta4EntryId, p: &str, s: &mut SoundStats) {
    if a.audio_hash_of(id).is_none() {
        return;
    }
    if let Err(e) = a.read(id).map_err(anyhow::Error::from).and_then(|d| check_sound_file(&d, p, s)) {
        s.errors.push(format!("{p}: {e:#}"));
    }
}

fn check_sound_file(d: &[u8], p: &str, s: &mut SoundStats) -> Result<()> {
    if ivaud::is_stream(d) {
        s.streams += 1;
        s.seconds += ivaud::decode(d)?.duration_secs() as usize;
    } else {
        s.banks += 1;
        let file = SoundFile::parse(d)?;
        s.sounds += file.sounds.len();
        for sound in &file.sounds {
            match sound.decode() {
                // The last sample of an odd number is not stored.
                Ok(samples) if samples.len().abs_diff(sound.samples as usize) <= 1 => {
                    s.seconds += sound.duration_secs() as usize
                }
                Ok(_) => bail!("sound {:08x} has another length than it says", sound.hash),
                Err(_) => s.unread += 1,
            }
        }
    }
    if let Err(e) = SoundFile::for_writing(d) {
        s.refused += 1;
        eprintln!("refused {p}: {e}");
    }
    Ok(())
}

/// Decodes every GTA IV sound and writes every sound file anew, which must give the same bytes.
pub(crate) fn cmd_verify_gta4_sounds(game_dir: &Path, within: &str) -> Result<()> {
    let (starts, open_errors) = gta4_starts(game_dir, within)?;
    let started = Instant::now();
    let (t, errors) = check_gta4_entries(&starts, open_errors, not_dir, check_sounds);
    print_failures(&errors, 50);
    outln!(
        "{} banks ({} sounds, {} in a codec that is not read) and {} streams, {} h of audio; written anew byte for \
         byte, except {} refused; {} errors ({:.1}s)",
        t.banks,
        t.sounds,
        t.unread,
        t.streams,
        t.seconds / 3600,
        t.refused,
        errors.len(),
        started.elapsed().as_secs_f32()
    );
    fail_on_errors(&errors)
}
