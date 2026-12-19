//! Sample rate conversion for new audio: windowed-sinc interpolation, low-passed when the rate goes down.

use super::Pcm;

/// Taps on each side of the centre at the output rate's own cutoff (more when the rate goes down).
const LOBES: f64 = 16.0;

impl Pcm {
    /// The audio as mono: the channels' average (as is when it already is mono).
    pub fn mixed_to_mono(&self) -> Pcm {
        let channels = usize::from(self.channels);
        if channels <= 1 {
            return self.clone();
        }
        let mix = |frame: &[i16]| {
            let sum: i32 = frame.iter().map(|&s| i32::from(s)).sum();
            (f64::from(sum) / channels as f64).round() as i16
        };
        Pcm {
            sample_rate: self.sample_rate,
            channels: 1,
            samples: self.samples.chunks_exact(channels).map(mix).collect(),
        }
    }

    /// The audio at another sample rate (mono or interleaved: each channel on its own).
    pub fn resampled(&self, rate: u32) -> Pcm {
        let channels = usize::from(self.channels.max(1));
        if rate == self.sample_rate || self.sample_rate == 0 || rate == 0 || self.samples.is_empty() {
            return self.clone();
        }
        let frames = self.samples.len() / channels;
        let ratio = f64::from(self.sample_rate) / f64::from(rate);
        let out_frames = (frames as f64 / ratio).round() as usize;
        // Below the new Nyquist frequency only: the kernel gets wider by 1/cutoff.
        let cutoff = (1.0 / ratio).min(1.0);
        let half = (LOBES / cutoff).ceil() as isize;
        let mut samples = Vec::with_capacity(out_frames * channels);
        let mut taps: Vec<(isize, f64)> = Vec::new();
        for i in 0..out_frames {
            let at = i as f64 * ratio;
            let centre = at.floor() as isize;
            taps.clear();
            taps.extend((centre - half + 1..=centre + half).filter(|&j| j >= 0 && (j as usize) < frames).map(|j| {
                let d = j as f64 - at;
                (j, cutoff * sinc(cutoff * d) * hann(d / half as f64))
            }));
            let sum: f64 = taps.iter().map(|(_, w)| w).sum();
            for c in 0..channels {
                let value: f64 =
                    taps.iter().map(|&(j, w)| w * f64::from(self.samples[j as usize * channels + c])).sum();
                let value = if sum.abs() > 1e-9 { value / sum } else { 0.0 };
                samples.push(value.round().clamp(-32768.0, 32767.0) as i16);
            }
        }
        Pcm { sample_rate: rate, channels: self.channels, samples }
    }
}

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-12 { 1.0 } else { (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x) }
}

/// A Hann window over -1..1.
fn hann(x: f64) -> f64 {
    if x.abs() >= 1.0 { 0.0 } else { 0.5 * (1.0 + (std::f64::consts::PI * x).cos()) }
}
