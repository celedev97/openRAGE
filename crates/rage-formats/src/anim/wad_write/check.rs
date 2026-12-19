//! Checking the writer against the game's files.

use rage_resource::{Resource, ResourceError};

use super::channel::{Channel, Runs};
use super::{bad, read};

/// What [`check`] compared.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Checked {
    pub animations: usize,
    pub tracks: usize,
    /// Values of all frames of all tracks.
    pub values: usize,
}

impl std::ops::AddAssign for Checked {
    fn add_assign(&mut self, o: Self) {
        self.animations += o.animations;
        self.tracks += o.tracks;
        self.values += o.values;
    }
}

/// Writes the dictionary (its RSC5 header has `flags`) and reads it back:
/// as it is, then with every value encoded anew. Both must say the same as
/// the original, and its text form must change nothing. Also returns the file
/// with the values encoded anew.
pub fn check(res: &Resource, flags: u32) -> Result<(Checked, Vec<u8>), ResourceError> {
    let before = read(res)?;
    let back = |file: Vec<u8>| read(&Resource::from_rsc5(&file)?);
    if back(before.write(flags)?)? != before {
        return Err(bad("the dictionary differs after writing"));
    }
    let mut same = before.clone();
    if same.apply_text(&before.to_text()?)?.any() || same != before {
        return Err(bad("the text of the dictionary changes it"));
    }
    let mut anew = before.clone();
    let mut checked = Checked { animations: before.animations.len(), ..Default::default() };
    for a in &mut anew.animations {
        let ranges = a.block_frames();
        for track in &mut a.tracks {
            for runs in track.blocks.iter().flatten() {
                if let Channel::Runs(r) = runs
                    && Runs::encode(&r.frames()?) != *r
                {
                    return Err(bad("an event track is encoded in another way"));
                }
            }
            let values = track.values(&ranges)?;
            checked.tracks += 1;
            checked.values += values.len() * track.shape()?.width();
            track.set(&values, &ranges)?;
        }
    }
    let file = anew.write(flags)?;
    let after = read(&Resource::from_rsc5(&file)?)?;
    for (a, b) in before.animations.iter().zip(&after.animations) {
        for (x, y) in a.tracks.iter().zip(&b.tracks) {
            if x.values(&a.block_frames())? != y.values(&b.block_frames())? {
                return Err(bad(format!("{}: values differ after encoding them anew", a.name())));
            }
        }
    }
    Ok((checked, file))
}
