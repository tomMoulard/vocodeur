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
pub mod testing {
    use super::*;
    use std::f32::consts::TAU;

    pub const SR: f32 = 48_000.0;

    /// Voice-like test signal: a sum of harmonics with a falling spectrum.
    pub fn voice(hz: f32, seconds: f32) -> Vec<f32> {
        (0..(seconds * SR) as usize)
            .map(|i| {
                let t = i as f32 / SR;
                (1..=12)
                    .map(|h| (TAU * hz * h as f32 * t).sin() / h as f32)
                    .sum::<f32>()
                    * 0.2
            })
            .collect()
    }

    pub fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    /// Strength of one frequency (Goertzel style correlation).
    pub fn level_at(x: &[f32], hz: f32) -> f32 {
        let (mut re, mut im) = (0.0f64, 0.0f64);
        for (i, v) in x.iter().enumerate() {
            let p = std::f64::consts::TAU * hz as f64 * i as f64 / SR as f64;
            re += *v as f64 * p.cos();
            im += *v as f64 * p.sin();
        }
        (2.0 * (re * re + im * im).sqrt() / x.len() as f64) as f32
    }

    pub fn run(block: &mut dyn Block, mut x: Vec<f32>) -> Vec<f32> {
        for chunk in x.chunks_mut(256) {
            block.process(chunk);
        }
        x
    }

    #[test]
    fn every_block_is_stable_and_resets_to_silence() {
        for name in BlockConfig::TYPES {
            let config: BlockConfig = toml::from_str(&format!("type = \"{name}\"")).unwrap();
            for sr in [16_000.0, 24_000.0, 44_100.0, 48_000.0, 96_000.0] {
                let mut block = build(&config, sr);
                let mut noise = Noise::new();
                let mut input = voice(140.0, 0.5);
                input.extend((0..12_000).map(|_| noise.next()));
                let out = run(block.as_mut(), input);
                assert!(
                    out.iter().all(|v| v.is_finite() && v.abs() < 20.0),
                    "{name} at {sr} Hz is unstable"
                );
                assert!(rms(&out) > 0.001, "{name} at {sr} Hz is silent");

                block.reset();
                let out = run(block.as_mut(), vec![0.0; 24_000]);
                assert!(rms(&out) < 1e-4, "{name} at {sr} Hz leaks after reset");
            }
        }
    }
}
