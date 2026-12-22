use super::{Block, db_to_gain, smoothing};
use crate::config::{DistortionConfig, GainConfig, NormalizeConfig};

/// Transparent below 0.8, then bends so that the result never goes over 1.0.
pub fn soft_limit(x: f32) -> f32 {
    const KNEE: f32 = 0.8;
    let level = x.abs();
    if level <= KNEE {
        x
    } else {
        (KNEE + (1.0 - KNEE) * ((level - KNEE) / (1.0 - KNEE)).tanh()).copysign(x)
    }
}

pub struct Gain(f32);

impl Gain {
    pub fn new(c: &GainConfig) -> Self {
        Self(db_to_gain(c.db))
    }
}

impl Block for Gain {
    fn process(&mut self, buffer: &mut [f32]) {
        buffer.iter_mut().for_each(|x| *x *= self.0);
    }

    fn reset(&mut self) {}
}

pub struct Distortion {
    drive: f32,
    makeup: f32,
    mix: f32,
}

impl Distortion {
    pub fn new(c: &DistortionConfig) -> Self {
        let drive = db_to_gain(c.drive_db);
        // Keep speech at a typical level of 0.15 equally loud for every drive value.
        Self {
            drive,
            makeup: 0.15 / (0.15 * drive).tanh(),
            mix: c.mix,
        }
    }
}

impl Block for Distortion {
    fn process(&mut self, buffer: &mut [f32]) {
        for x in buffer {
            let wet = (*x * self.drive).tanh() * self.makeup;
            *x += (wet - *x) * self.mix;
        }
    }

    fn reset(&mut self) {}
}

/// Automatic volume: brings speech to a constant level and does not amplify pauses.
pub struct Normalize {
    target: f32,
    max_gain: f32,
    gate: f32,
    level_step: f32,
    rise_step: f32,
    fall_step: f32,
    power: f32,
    gain: f32,
}

impl Normalize {
    pub fn new(c: &NormalizeConfig, sample_rate: f32) -> Self {
        Self {
            target: db_to_gain(c.target_db),
            max_gain: db_to_gain(c.max_gain_db),
            gate: db_to_gain(c.gate_db),
            level_step: smoothing(50.0, sample_rate),
            rise_step: smoothing(c.speed_ms, sample_rate),
            // Fast, so that the first syllable after a pause is not too loud.
            fall_step: smoothing(c.speed_ms * 0.05, sample_rate),
            power: 0.0,
            gain: 1.0,
        }
    }
}

impl Block for Normalize {
    fn process(&mut self, buffer: &mut [f32]) {
        for x in buffer {
            self.power += (*x * *x - self.power) * self.level_step;
            let level = self.power.sqrt();
            // Below the gate the gain returns to 1, so room noise stays quiet.
            let wanted = if level > self.gate {
                (self.target / level).min(self.max_gain)
            } else {
                1.0
            };
            let step = if wanted > self.gain {
                self.rise_step
            } else {
                self.fall_step
            };
            self.gain += (wanted - self.gain) * step;
            *x = soft_limit(*x * self.gain);
        }
    }

    fn reset(&mut self) {
        self.power = 0.0;
        self.gain = 1.0;
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;

    #[test]
    fn normalize_brings_quiet_and_loud_voices_to_the_same_level() {
        let config = NormalizeConfig::default();
        for scale in [0.1, 1.0, 3.0] {
            let input = voice(150.0, 3.0).iter().map(|x| x * scale).collect();
            let out = run(&mut Normalize::new(&config, SR), input);
            let db = 20.0 * rms(&out[96_000..]).log10();
            assert!((db - config.target_db).abs() < 1.5, "{scale}: {db} dB");
        }
    }

    #[test]
    fn normalize_does_not_amplify_room_noise() {
        let input: Vec<f32> = voice(150.0, 2.0).iter().map(|x| x * 0.003).collect();
        let before = rms(&input);
        let out = run(&mut Normalize::new(&NormalizeConfig::default(), SR), input);
        assert!(rms(&out) < before * 1.1);
    }

    #[test]
    fn soft_limit_never_exceeds_full_scale() {
        for x in [-50.0, -1.0, 0.5, 0.9, 1.0, 50.0] {
            assert!(soft_limit(x).abs() <= 1.0);
        }
        assert_eq!(soft_limit(0.5), 0.5);
    }
}
