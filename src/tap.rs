//! Listens to the audio as it plays, for the ASCII visualizer.
//!
//! Splits the signal into rough low / mid / high bands with two one-pole
//! filters and publishes their recent peak levels. Cheap enough to run on
//! every sample.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use rodio::source::SeekError;
use rodio::{ChannelCount, Sample, SampleRate, Source};

#[derive(Default)]
pub struct Levels {
    bands: [AtomicU32; 3],
}

impl Levels {
    pub fn get(&self) -> [f32; 3] {
        [0, 1, 2].map(|i| f32::from_bits(self.bands[i].load(Ordering::Relaxed)))
    }
    pub fn clear(&self) {
        for b in &self.bands {
            b.store(0f32.to_bits(), Ordering::Relaxed);
        }
    }
}

pub struct Tap<S> {
    inner: S,
    levels: Arc<Levels>,
    lp_slow: f32,
    lp_fast: f32,
    peak: [f32; 3],
    n: u32,
}

impl<S: Source> Tap<S> {
    pub fn new(inner: S, levels: Arc<Levels>) -> Self {
        Self { inner, levels, lp_slow: 0.0, lp_fast: 0.0, peak: [0.0; 3], n: 0 }
    }
}

impl<S: Source> Iterator for Tap<S> {
    type Item = Sample;

    #[inline]
    fn next(&mut self) -> Option<Sample> {
        let s = self.inner.next()?;
        let x = s as f32;
        // ~150 Hz and ~2 kHz corners at 44.1/48 kHz.
        self.lp_slow += 0.02 * (x - self.lp_slow);
        self.lp_fast += 0.25 * (x - self.lp_fast);
        let low = self.lp_slow.abs();
        let mid = (self.lp_fast - self.lp_slow).abs();
        let high = (x - self.lp_fast).abs();
        self.peak[0] = self.peak[0].max(low);
        self.peak[1] = self.peak[1].max(mid);
        self.peak[2] = self.peak[2].max(high);
        self.n += 1;
        if self.n >= 2048 {
            for i in 0..3 {
                self.levels.bands[i].store(self.peak[i].to_bits(), Ordering::Relaxed);
            }
            self.peak = [0.0; 3];
            self.n = 0;
        }
        Some(s)
    }
}

impl<S: Source> Source for Tap<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.inner.current_span_len()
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
        self.inner.try_seek(pos)
    }
}
