//! Everything that happens to the sound between the decoder and the speakers:
//!
//! - **Even out songs**: YouTube measures each song's loudness; louder songs
//!   come down and quiet ones up a little, so the volume stays steady.
//! - **Fades**, used for crossfading between songs.
//! - **Equalizer**: five bands with presets.
//! - **Skip silence**: long silent stretches are skipped over.
//! - **Levels** for the ASCII visualizer.
//!
//! One `Fx` wraps each playing song. Settings live in [`FxGlobal`] and are
//! read live, so changing them in Settings takes effect immediately.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use rodio::source::SeekError;
use rodio::{ChannelCount, Sample, SampleRate, Source};

/// Equalizer presets: gains in dB at 60 Hz, 230 Hz, 910 Hz, 3.6 kHz, 14 kHz.
pub const EQ_PRESETS: &[(&str, [f32; 5])] = &[
    ("flat", [0.0, 0.0, 0.0, 0.0, 0.0]),
    ("bass boost", [6.0, 3.5, 0.0, 0.0, 0.0]),
    ("bass + treble", [5.0, 2.0, -1.5, 2.0, 5.0]),
    ("vocals", [-2.0, -1.0, 3.0, 3.0, 1.0]),
    ("treble", [0.0, 0.0, 0.0, 3.0, 6.0]),
    ("warm", [3.0, 2.0, 0.0, -2.0, -4.0]),
];
const EQ_FREQS: [f32; 5] = [60.0, 230.0, 910.0, 3600.0, 14000.0];

/// Settings shared by every playing song.
#[derive(Default)]
pub struct FxGlobal {
    pub normalize: AtomicBool,
    pub skip_silence: AtomicBool,
    pub eq_preset: AtomicUsize,
    /// Bumped whenever the EQ changes, so filters are recalculated.
    eq_version: AtomicUsize,
    bands: [AtomicU32; 3],
}

impl FxGlobal {
    pub fn set_eq(&self, preset: usize) {
        self.eq_preset.store(preset.min(EQ_PRESETS.len() - 1), Ordering::Relaxed);
        self.eq_version.fetch_add(1, Ordering::Relaxed);
    }
    /// low / mid / high levels for the visualizer
    pub fn levels(&self) -> [f32; 3] {
        [0, 1, 2].map(|i| f32::from_bits(self.bands[i].load(Ordering::Relaxed)))
    }
    pub fn clear_levels(&self) {
        for b in &self.bands {
            b.store(0f32.to_bits(), Ordering::Relaxed);
        }
    }
}

/// Controls for one playing song (its fade, and how much silence it skipped).
#[derive(Default)]
pub struct FxCtl {
    /// Target gain (f32 bits) and how far to move toward it per second.
    target: AtomicU32,
    rate: AtomicU32,
    /// Gain the song starts at (0 for a fade-in).
    start: AtomicU32,
    /// Microseconds of silence skipped so far (so the clock stays right).
    skipped_us: AtomicU64,
}

impl FxCtl {
    pub fn new(start_gain: f32) -> Arc<Self> {
        let c = Self::default();
        c.target.store(start_gain.to_bits(), Ordering::Relaxed);
        c.start.store(start_gain.to_bits(), Ordering::Relaxed);
        c.rate.store(1000f32.to_bits(), Ordering::Relaxed);
        Arc::new(c)
    }
    /// Fade to `gain` over `secs`.
    pub fn fade_to(&self, gain: f32, secs: f32) {
        self.rate.store((1.0 / secs.max(0.01)).to_bits(), Ordering::Relaxed);
        self.target.store(gain.to_bits(), Ordering::Relaxed);
    }
    pub fn skipped(&self) -> Duration {
        Duration::from_micros(self.skipped_us.load(Ordering::Relaxed))
    }
}

#[derive(Clone, Copy, Default)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl Biquad {
    /// RBJ peaking EQ.
    fn peaking(freq: f32, db: f32, q: f32, rate: f32) -> Self {
        let a = 10f32.powf(db / 40.0);
        let w0 = std::f32::consts::TAU * (freq / rate).min(0.49);
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * q);
        let a0 = 1.0 + alpha / a;
        Self {
            b0: (1.0 + alpha * a) / a0,
            b1: (-2.0 * cos) / a0,
            b2: (1.0 - alpha * a) / a0,
            a1: (-2.0 * cos) / a0,
            a2: (1.0 - alpha / a) / a0,
        }
    }
}

const MAX_CH: usize = 8;

pub struct Fx<S> {
    inner: S,
    global: Arc<FxGlobal>,
    ctl: Arc<FxCtl>,
    loudness_gain: f32,
    gain: f32,
    channels: usize,
    rate: f32,
    // equalizer
    eq_version: usize,
    eq_on: bool,
    filters: [Biquad; 5],
    state: [[[f32; 4]; 5]; MAX_CH], // x1 x2 y1 y2 per band per channel
    ch: usize,
    // skip silence: one frame buffered at a time
    frame: [f32; MAX_CH],
    frame_len: usize,
    frame_pos: usize,
    quiet_frames: u64,
    // visualizer
    lp_slow: f32,
    lp_fast: f32,
    peak: [f32; 3],
    n: u32,
}

impl<S: Source> Fx<S> {
    pub fn new(inner: S, global: Arc<FxGlobal>, ctl: Arc<FxCtl>, loudness_db: Option<f64>) -> Self {
        let channels = (inner.channels().get() as usize).clamp(1, MAX_CH);
        let rate = inner.sample_rate().get() as f32;
        // Louder songs come down, quiet ones up a little, within limits.
        let loudness_gain = loudness_db.map_or(1.0, |db| 10f32.powf(-db as f32 / 20.0).clamp(0.18, 1.4));
        let gain = f32::from_bits(ctl.start.load(Ordering::Relaxed));
        let mut fx = Self {
            inner,
            global,
            ctl,
            loudness_gain,
            gain,
            channels,
            rate,
            eq_version: usize::MAX,
            eq_on: false,
            filters: [Biquad::default(); 5],
            state: [[[0.0; 4]; 5]; MAX_CH],
            ch: 0,
            frame: [0.0; MAX_CH],
            frame_len: 0,
            frame_pos: 0,
            quiet_frames: 0,
            lp_slow: 0.0,
            lp_fast: 0.0,
            peak: [0.0; 3],
            n: 0,
        };
        fx.update_eq();
        fx
    }

    fn update_eq(&mut self) {
        let v = self.global.eq_version.load(Ordering::Relaxed);
        if v == self.eq_version {
            return;
        }
        self.eq_version = v;
        let gains = EQ_PRESETS[self.global.eq_preset.load(Ordering::Relaxed).min(EQ_PRESETS.len() - 1)].1;
        self.eq_on = gains.iter().any(|g| g.abs() > 0.01);
        for (i, f) in self.filters.iter_mut().enumerate() {
            *f = Biquad::peaking(EQ_FREQS[i], gains[i], 1.0, self.rate);
        }
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let c = self.ch;
        self.ch = (self.ch + 1) % self.channels;
        let mut y = x;
        if self.eq_on {
            for (b, f) in self.filters.iter().enumerate() {
                let s = &mut self.state[c][b];
                let out = f.b0 * y + f.b1 * s[0] + f.b2 * s[1] - f.a1 * s[2] - f.a2 * s[3];
                s[1] = s[0];
                s[0] = y;
                s[3] = s[2];
                s[2] = out;
                y = out;
            }
        }
        // fades: move toward the target gain
        let target = f32::from_bits(self.ctl.target.load(Ordering::Relaxed));
        if (self.gain - target).abs() > 1e-4 {
            let step = f32::from_bits(self.ctl.rate.load(Ordering::Relaxed)) / (self.rate * self.channels as f32);
            self.gain = if self.gain < target { (self.gain + step).min(target) } else { (self.gain - step).max(target) };
        }
        let norm = if self.global.normalize.load(Ordering::Relaxed) { self.loudness_gain } else { 1.0 };
        y *= self.gain * norm;
        // soft limit so EQ boosts never clip harshly
        if y.abs() > 0.95 {
            y = y.signum() * (0.95 + (y.abs() - 0.95).tanh() * 0.05);
        }
        // visualizer bands
        self.lp_slow += 0.02 * (y - self.lp_slow);
        self.lp_fast += 0.25 * (y - self.lp_fast);
        self.peak[0] = self.peak[0].max(self.lp_slow.abs());
        self.peak[1] = self.peak[1].max((self.lp_fast - self.lp_slow).abs());
        self.peak[2] = self.peak[2].max((y - self.lp_fast).abs());
        self.n += 1;
        if self.n >= 2048 {
            for i in 0..3 {
                self.global.bands[i].store(self.peak[i].to_bits(), Ordering::Relaxed);
            }
            self.peak = [0.0; 3];
            self.n = 0;
            self.update_eq();
        }
        y
    }

    /// Read one whole frame (one sample per channel) from the decoder.
    fn read_frame(&mut self) -> bool {
        for i in 0..self.channels {
            match self.inner.next() {
                Some(s) => self.frame[i] = s as f32,
                None => {
                    self.frame_len = 0;
                    return false;
                }
            }
        }
        self.frame_len = self.channels;
        self.frame_pos = 0;
        true
    }
}

impl<S: Source> Iterator for Fx<S> {
    type Item = Sample;

    #[inline]
    fn next(&mut self) -> Option<Sample> {
        if !self.global.skip_silence.load(Ordering::Relaxed) || self.channels == 0 {
            if self.frame_pos < self.frame_len {
                // finish a frame left over from skip-silence mode
                let x = self.frame[self.frame_pos];
                self.frame_pos += 1;
                return Some(self.process(x) as Sample);
            }
            let x = self.inner.next()? as f32;
            return Some(self.process(x) as Sample);
        }
        if self.frame_pos >= self.frame_len {
            // Skip silence: after 0.4 s of near-silence, drop silent frames
            // until the sound comes back.
            const QUIET: f32 = 0.0035; // about -49 dB
            let grace = (self.rate * 0.4) as u64;
            loop {
                if !self.read_frame() {
                    return None;
                }
                let quiet = self.frame[..self.channels].iter().all(|s| s.abs() < QUIET);
                if !quiet {
                    self.quiet_frames = 0;
                    break;
                }
                self.quiet_frames += 1;
                if self.quiet_frames <= grace {
                    break;
                }
                let us = (1_000_000.0 / self.rate) as u64;
                self.ctl.skipped_us.fetch_add(us, Ordering::Relaxed);
            }
        }
        let x = self.frame[self.frame_pos];
        self.frame_pos += 1;
        Some(self.process(x) as Sample)
    }
}

impl<S: Source> Source for Fx<S> {
    fn current_span_len(&self) -> Option<usize> {
        // We may drop frames, so don't promise span lengths.
        None
    }
    fn channels(&self) -> ChannelCount {
        self.inner.channels()
    }
    fn sample_rate(&self) -> SampleRate {
        self.inner.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }
    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        self.frame_len = 0;
        self.frame_pos = 0;
        self.quiet_frames = 0;
        self.ctl.skipped_us.store(0, Ordering::Relaxed);
        self.inner.try_seek(pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::buffer::SamplesBuffer;
    use std::num::NonZero;

    fn buf(samples: Vec<f32>) -> SamplesBuffer {
        SamplesBuffer::new(NonZero::new(1).unwrap(), NonZero::new(1000).unwrap(), samples)
    }

    #[test]
    fn normalizes_and_fades() {
        let g = Arc::new(FxGlobal::default());
        g.normalize.store(true, Ordering::Relaxed);
        let ctl = FxCtl::new(1.0);
        // +6 dB loud song comes down by half
        let out: Vec<f32> = Fx::new(buf(vec![0.5; 10]), g.clone(), ctl, Some(6.0206)).collect();
        assert!((out[0] - 0.25).abs() < 0.01, "{}", out[0]);
        // fade in from 0 to 1 over 1 s at 1 kHz mono: halfway after 500 samples
        let ctl = FxCtl::new(0.0);
        ctl.fade_to(1.0, 1.0);
        let out: Vec<f32> = Fx::new(buf(vec![0.5; 1000]), g, ctl, None).collect();
        assert!(out[0] < 0.01 && (out[499] - 0.25).abs() < 0.02 && out[999] > 0.49);
    }

    #[test]
    fn skips_long_silence_and_counts_it() {
        let g = Arc::new(FxGlobal::default());
        g.skip_silence.store(true, Ordering::Relaxed);
        let ctl = FxCtl::new(1.0);
        let mut v = vec![0.5; 100];
        v.extend(vec![0.0; 2000]); // 2 s of silence
        v.extend(vec![0.5; 100]);
        let out: Vec<f32> = Fx::new(buf(v), g, ctl.clone(), None).collect();
        // 0.4 s grace kept, the other 1.6 s dropped
        assert_eq!(out.len(), 100 + 400 + 100);
        assert!((ctl.skipped().as_secs_f32() - 1.6).abs() < 0.01);
    }

    #[test]
    fn eq_boosts_bass_only() {
        let g = Arc::new(FxGlobal::default());
        g.set_eq(1); // bass boost
        let rate = 44100.0;
        let tone = |f: f32| -> Vec<f32> { (0..44100).map(|i| 0.1 * (std::f32::consts::TAU * f * i as f32 / rate).sin()).collect() };
        let rms = |v: &[f32]| (v[20000..].iter().map(|x| x * x).sum::<f32>() / (v.len() - 20000) as f32).sqrt();
        let run = |f: f32| {
            let b = SamplesBuffer::new(NonZero::new(1).unwrap(), NonZero::new(44100).unwrap(), tone(f));
            let out: Vec<f32> = Fx::new(b, g.clone(), FxCtl::new(1.0), None).collect();
            rms(&out) / rms(&tone(f))
        };
        assert!(run(60.0) > 1.6, "bass not boosted");
        assert!((run(8000.0) - 1.0).abs() < 0.1, "treble changed");
    }
}
