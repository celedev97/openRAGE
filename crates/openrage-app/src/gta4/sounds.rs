//! New audio for GTA IV's sounds: banks (`resident.rpf`, speech, …) and
//! streams (radio, cutscenes, ambience) from WAV files.

use anyhow::{Context, Result, bail};
use rage_formats::ivaud::SoundFile;

use crate::audio::replace::hashes_of_name;

/// A sound file with new audio.
#[derive(Debug, Clone)]
pub struct NewSounds {
    pub data: Vec<u8>,
    /// What changed, a line each.
    pub changes: Vec<String>,
    /// What else to know.
    pub notes: Vec<String>,
}

/// Gives sounds of the file `name` the audio of WAV files (name, content). A
/// stream takes one WAV; those for a bank are named after its sounds, as
/// they are exported, except a single one for its only sound.
pub fn replace(name: &str, original: &[u8], wavs: &[(String, Vec<u8>)]) -> Result<NewSounds> {
    let mut file = SoundFile::for_writing(original).with_context(|| format!("cannot change {name}"))?;
    let mut out = NewSounds { data: Vec::new(), changes: Vec::new(), notes: Vec::new() };
    if file.is_stream() {
        let [(wav, data)] = wavs else { bail!("{name} is one streamed sound: give it one WAV file") };
        let pcm = rage_formats::wav::read_wav(data).with_context(|| format!("cannot read {wav}"))?;
        let before = file.sounds[0].duration_secs();
        if file.replace_stream(&pcm).with_context(|| format!("cannot use {wav}"))? {
            out.notes.push("markers (track times, talk-over times) behind the new end were moved to it".into());
        }
        out.changes.push(line(name, wav, before, &file.sounds[0]));
    } else {
        replace_in_bank(name, &mut file, wavs, &mut out)?;
    }
    out.data = file.write()?;
    anyhow::ensure!(SoundFile::parse(&out.data)? == file, "the written file does not read back the same");
    if !file.is_stream() && out.data.len() > original.len() {
        out.notes.push(format!(
            "the file grew from {} to {} bytes: the game loads banks into memory of a fixed size; if sounds are \
             missing or it crashes, raise the bank's Size in pc/audio/config/waveslots.xml",
            original.len(),
            out.data.len()
        ));
    }
    Ok(out)
}

fn line(what: &str, wav: &str, before: f32, s: &rage_formats::ivaud::Sound) -> String {
    format!("{what} ← {wav}: {before:.1} s → {:.1} s, {} Hz, {}", s.duration_secs(), s.rate, s.codec_name())
}

fn replace_in_bank(name: &str, file: &mut SoundFile, wavs: &[(String, Vec<u8>)], out: &mut NewSounds) -> Result<()> {
    let mut done: Vec<u32> = Vec::new();
    for (wav, data) in wavs {
        let has = |hash: &u32| file.sounds.iter().any(|s| s.hash == *hash);
        let (by_hex, by_name) = hashes_of_name(wav);
        let only = (file.sounds.len() == 1 && wavs.len() == 1).then(|| file.sounds[0].hash);
        let hash = by_hex.filter(has).or_else(|| Some(by_name).filter(has)).or(only).with_context(|| {
            let example = file.sounds.first().map_or(0, |s| s.hash);
            format!("{wav} is not named after a sound of {name} (for example {example:08x}.wav)")
        })?;
        if done.contains(&hash) {
            bail!("two WAV files would replace sound {hash:08x}");
        }
        done.push(hash);
        let find = |file: &SoundFile| file.sounds.iter().find(|s| s.hash == hash).cloned();
        let before = find(file).map_or(0.0, |s| s.duration_secs());
        let pcm = rage_formats::wav::read_wav(data).with_context(|| format!("cannot read {wav}"))?;
        file.replace(hash, &pcm).with_context(|| format!("cannot use {wav}"))?;
        if let Some(s) = find(file) {
            out.changes.push(line(&format!("{hash:08x}"), wav, before, &s));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rage_formats::awc::Pcm;

    /// A bank with the sounds 0xAB (PCM) and joaat("siren").
    fn bank(count: u32) -> Vec<u8> {
        let hashes = [0xAB, rage_core::hash::joaat("siren")];
        let mut d = vec![0u8; 0x800 * (1 + count as usize)];
        let mut put = |at: usize, v: u32| d[at..at + 4].copy_from_slice(&v.to_le_bytes());
        let infos = 0x1C + 16 * count as usize;
        for (at, v) in [(0x00, 0x1C), (0x08, infos as u32 + 0x20 * count), (0x10, count), (0x18, 0x800)] {
            put(at, v);
        }
        for (i, hash) in hashes.into_iter().enumerate().take(count as usize) {
            put(0x1C + i * 16, i as u32 * 0x20);
            put(0x24 + i * 16, hash);
            put(0x28 + i * 16, 0x20);
            let at = infos + i * 0x20;
            for (k, v) in [i as u32 * 0x800, 0, hash, 8, 4, u32::MAX, 16_000, 1].into_iter().enumerate() {
                put(at + k * 4, v);
            }
        }
        d
    }

    fn wav(name: &str, channels: u16, samples: usize) -> (String, Vec<u8>) {
        let pcm = Pcm { sample_rate: 16_000, channels, samples: vec![7; samples] };
        (name.into(), pcm.to_wav())
    }

    #[test]
    fn wavs_go_to_the_sounds_they_are_named_after() {
        let new = replace("doors", &bank(2), &[wav("SIREN.wav", 1, 2000), wav("doors_000000ab.wav", 1, 5)]).unwrap();
        assert_eq!(new.changes.len(), 2);
        assert!(new.changes[0].contains("SIREN.wav: 0.0 s → 0.1 s, 16000 Hz, PCM"), "{:?}", new.changes);
        assert!(new.notes[0].contains("waveslots.xml"));
        let back = SoundFile::parse(&new.data).unwrap();
        assert_eq!(back.sounds.iter().map(|s| s.samples).collect::<Vec<_>>(), [5, 2000]);
    }

    #[test]
    fn what_does_not_fit_is_refused() {
        let refused =
            |count, wavs: &[(String, Vec<u8>)]| format!("{:#}", replace("doors", &bank(count), wavs).unwrap_err());
        assert!(refused(2, &[wav("other.wav", 1, 5)]).contains("for example 000000ab.wav"));
        assert!(refused(2, &[wav("ab.wav", 1, 5), wav("000000ab.wav", 1, 5)]).contains("ab.wav is not named"));
        assert!(refused(2, &[wav("siren.wav", 1, 5), wav("siren.WAV", 1, 5)]).contains("two WAV files"));
        assert!(refused(1, &[wav("other.wav", 2, 4)]).contains("mono"));
        assert!(replace("doors", &bank(1), &[wav("other.wav", 1, 4)]).unwrap().notes.is_empty());
        assert!(replace("x", b"no sound", &[]).is_err());
    }
}
