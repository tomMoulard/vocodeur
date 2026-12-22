use super::{Block, hermite};
use crate::config::{ChorusConfig, RingModConfig, TremoloConfig};
use std::f32::consts::TAU;

/// Sine oscillator.
struct Lfo {
    phase: f32,
    step: f32,
}

impl Lfo {
    fn new(hz: f32, sample_rate: f32) -> Self {
        Self {
            phase: 0.0,
            step: hz / sample_rate,
        }
    }

    fn next(&mut self) -> f32 {
        self.phase = (self.phase + self.step).fract();
        (self.phase * TAU).sin()
    }
}

pub struct RingMod {
    lfo: Lfo,
    mix: f32,
}

impl RingMod {
    pub fn new(c: &RingModConfig, sample_rate: f32) -> Self {
        Self {
            lfo: Lfo::new(c.hz, sample_rate),
            mix: c.mix,
        }
    }
}

impl Block for RingMod {
    fn process(&mut self, buffer: &mut [f32]) {
        for x in buffer {
            // 1.4 compensates the loudness that a multiplication by a sine removes.
            let wet = *x * self.lfo.next() * 1.4;
            *x += (wet - *x) * self.mix;
        }
    }

    fn reset(&mut self) {
        self.lfo.phase = 0.0;
    }
}

pub struct Tremolo {
    lfo: Lfo,
    depth: f32,
}

impl Tremolo {
    pub fn new(c: &TremoloConfig, sample_rate: f32) -> Self {
        Self {
            lfo: Lfo::new(c.hz, sample_rate),
            depth: c.depth,
        }
    }
}

impl Block for Tremolo {
    fn process(&mut self, buffer: &mut [f32]) {
        for x in buffer {
            *x *= 1.0 - self.depth * (0.5 + 0.5 * self.lfo.next());
        }
    }

    fn reset(&mut self) {
        self.lfo.phase = 0.0;
    }
}

/// Delay with a moving read position. Short delays with feedback give a flanger.
pub struct Chorus {
    line: Vec<f32>,
    write: usize,
    lfo: Lfo,
    center: f32,
    depth: f32,
    feedback: f32,
    mix: f32,
}

impl Chorus {
    pub fn new(c: &ChorusConfig, sample_rate: f32) -> Self {
        let samples = |ms: f32| ms * 0.001 * sample_rate;
        // The interpolation reads one sample after the position and two before it.
        let depth = samples(c.depth_ms);
        let center = samples(c.delay_ms).max(depth + 3.0);
        Self {
            line: vec![0.0; ((center + depth) as usize + 8).next_power_of_two()],
            write: 0,
            lfo: Lfo::new(c.hz, sample_rate),
            center,
            depth,
            feedback: c.feedback,
            mix: c.mix,
        }
    }
}

impl Block for Chorus {
    fn process(&mut self, buffer: &mut [f32]) {
        let mask = self.line.len() - 1;
        for x in buffer {
            let delay = self.center + self.depth * self.lfo.next();
            let position = (self.write + self.line.len()) as f32 - delay;
            let base = position as usize;
            let at = |i: usize| self.line[i & mask];
            let wet = hermite(
                [at(base - 1), at(base), at(base + 1), at(base + 2)],
                position.fract(),
            );
            self.line[self.write] = *x + wet * self.feedback;
            self.write = (self.write + 1) & mask;
            *x += (wet - *x) * self.mix;
        }
    }

    fn reset(&mut self) {
        self.line.fill(0.0);
        self.lfo.phase = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;

    #[test]
    fn ring_mod_moves_a_tone_to_the_sum_and_difference() {
        let config = RingModConfig {
            hz: 100.0,
            mix: 1.0,
        };
        let tone = (0..48_000).map(|i| (TAU * 1000.0 * i as f32 / SR).sin());
        let out = run(&mut RingMod::new(&config, SR), tone.collect());
        assert!(level_at(&out, 1000.0) < 0.02);
        assert!(level_at(&out, 900.0) > 0.6 && level_at(&out, 1100.0) > 0.6);
    }
}
