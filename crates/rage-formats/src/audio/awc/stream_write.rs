//! Writing multi-channel streams (music, radio, cutscenes): the audio of single channels replaced.
//!
//! A stream's layout is not rebuilt. Its blocks, headers, seek tables and the position of every channel's
//! data stay as they are; only the ADPCM units of the replaced channels are written anew. The new audio has
//! as many samples as the channel had at most: shorter audio is followed by silence. Channels that are not
//! replaced keep their bytes. As with single sounds, the result is not encrypted, which the game reads as well.

use super::*;

impl Awc {
    /// Whether the audio of this container's stream channels can be replaced, or why not.
    pub fn stream_writable(&self) -> Result<(), WriteError> {
        if self.stream_format.is_none() {
            return Err(WriteError::NotStream);
        }
        if has_rdr2_chunks(&self.streams) {
            return Err(WriteError::NotGtaV);
        }
        match self.sounds.iter().find(|s| s.codec != Codec::Adpcm) {
            Some(s) => Err(WriteError::StreamCodec { channel: s.channel.unwrap_or(0), codec: s.codec.name() }),
            None => Ok(()),
        }
    }

    /// The container with new audio for some channels of its stream: `(channel, samples)`, mono, at the
    /// channel's sample rate. The other channels stay as they are.
    pub fn with_stream_channels_replaced(&self, new: &[(usize, &[i16])]) -> Result<Vec<u8>, WriteError> {
        self.stream_writable()?;
        let blocks = self.stream_channels().map_err(|e| WriteError::Damaged(e.to_string()))?;
        let mut out = self.data.clone();
        for &(channel, pcm) in new {
            let sound = self.sounds.get(channel).ok_or(WriteError::NoChannel(channel))?;
            let max = sound.samples as usize;
            if pcm.is_empty() {
                return Err(WriteError::Empty(sound.id));
            }
            if pcm.len() > max {
                return Err(WriteError::TooLong { channel, max, got: pcm.len() });
            }
            let mut done = 0usize;
            let mut state = AdpcmState::default();
            for (data, skip, samples) in &blocks[channel] {
                let at = (data.as_ptr() as usize).wrapping_sub(self.data.as_ptr() as usize);
                if at.checked_add(data.len()).is_none_or(|end| end > out.len()) || *skip > *samples {
                    return Err(WriteError::Damaged(format!("channel {channel}: a block lies outside the file")));
                }
                // The block's first `skip` samples repeat the end of the one before.
                let first = done as isize - *skip as isize;
                let segment: Vec<i16> = (0..*samples)
                    .map(|i| usize::try_from(first + i as isize).ok().and_then(|p| pcm.get(p)).copied().unwrap_or(0))
                    .collect();
                let encoded = encode_adpcm_from(&segment, &mut state);
                if encoded.len() > data.len() {
                    return Err(WriteError::Damaged(format!("channel {channel}: a block has too little room")));
                }
                out[at..at + encoded.len()].copy_from_slice(&encoded);
                out[at + encoded.len()..at + data.len()].fill(0);
                done += samples - skip;
            }
        }
        out[6..8].copy_from_slice(&self.plain_flags().to_le_bytes());
        Ok(out)
    }
}
