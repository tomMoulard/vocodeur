//! Voice processing blocks. An effect is a chain of blocks.
//!
//! Every block allocates its memory in its constructor. `process` and `reset` run on the
//! audio thread, so they must never allocate, lock or wait.

mod dynamics;
mod filter;
mod modulation;
mod pitch;
mod space;
mod vocoder;

pub use dynamics::soft_limit;
pub use pitch::hermite;

use crate::config::BlockConfig;

pub trait Block: Send {
    /// Transform the buffer in place.
    fn process(&mut self, buffer: &mut [f32]);
    /// Forget all past audio, so that a new activation starts clean.
    fn reset(&mut self);
}

pub fn build(config: &BlockConfig, sample_rate: f32) -> Box<dyn Block> {
    match config {
        BlockConfig::Pitch(c) => Box::new(pitch::Shifter::pitch(c, sample_rate)),
        BlockConfig::Autotune(c) => Box::new(pitch::Shifter::autotune(c, sample_rate)),
        BlockConfig::Robot(c) => Box::new(pitch::Shifter::robot(c, sample_rate)),
        BlockConfig::Vocoder(c) => Box::new(vocoder::Vocoder::new(c, sample_rate)),
        BlockConfig::RingMod(c) => Box::new(modulation::RingMod::new(c, sample_rate)),
        BlockConfig::Tremolo(c) => Box::new(modulation::Tremolo::new(c, sample_rate)),
        BlockConfig::Chorus(c) => Box::new(modulation::Chorus::new(c, sample_rate)),
        BlockConfig::Echo(c) => Box::new(space::Echo::new(c, sample_rate)),
        BlockConfig::Reverb(c) => Box::new(space::Reverb::new(c, sample_rate)),
        BlockConfig::Distortion(c) => Box::new(dynamics::Distortion::new(c)),
        BlockConfig::Normalize(c) => Box::new(dynamics::Normalize::new(c, sample_rate)),
        BlockConfig::Gain(c) => Box::new(dynamics::Gain::new(c)),
        BlockConfig::Highpass(c) => Box::new(filter::Filter::highpass(c.hz, sample_rate)),
        BlockConfig::Lowpass(c) => Box::new(filter::Filter::lowpass(c.hz, sample_rate)),
    }
}

pub fn db_to_gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

pub fn semitones_to_ratio(semitones: f32) -> f32 {
    2f32.powf(semitones / 12.0)
}

/// Coefficient of a one-pole smoother that covers 63% of a step in `ms`.
fn smoothing(ms: f32, sample_rate: f32) -> f32 {
    1.0 - (-1.0 / (ms.max(0.01) * 0.001 * sample_rate)).exp()
}

/// Small deterministic noise source (xorshift), uniform in -1..1.
pub struct Noise(u32);

impl Noise {
    pub fn new() -> Self {
        Self(0x9E37_79B9)
    }

    pub fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

#[cfg(test)]
pub mod testing;
