use super::{Block, Noise, filter::Biquad, smoothing};
use crate::config::VocoderConfig;

/// Channel vocoder: the voice shapes a synthesizer chord, or noise for a whisper.
pub struct Vocoder {
    bands: Vec<Band>,
    /// (phase, step) of one sawtooth per note.
    oscillators: Vec<(f32, f32)>,
    noise_source: Noise,
    noise: f32,
    attack: f32,
    release: f32,
}

struct Band {
    voice: [Biquad; 2],
    carrier: [Biquad; 2],
    voice_level: f32,
    carrier_level: f32,
}

impl Vocoder {
    pub fn new(c: &VocoderConfig, sample_rate: f32) -> Self {
        let count = c.bands as usize;
        let (low, high) = (100.0f32, 8000f32.min(sample_rate * 0.42));
        let spacing = (high / low).powf(1.0 / (count - 1) as f32);
        let q = 1.3 / (spacing.sqrt() - 1.0 / spacing.sqrt());
        Self {
            bands: (0..count)
                .map(|i| {
                    let filter = Biquad::bandpass(low * spacing.powi(i as i32), q, sample_rate);
                    Band {
                        voice: [filter.clone(), filter.clone()],
                        carrier: [filter.clone(), filter],
                        voice_level: 0.0,
                        carrier_level: 0.0,
                    }
                })
                .collect(),
            oscillators: c
                .notes
                .iter()
                .map(|n| (0.0, n.hz() / sample_rate))
                .collect(),
            noise_source: Noise::new(),
            noise: if c.notes.is_empty() { 1.0 } else { c.noise },
            attack: smoothing(3.0, sample_rate),
            release: smoothing(18.0, sample_rate),
        }
    }

    fn carrier(&mut self) -> f32 {
        let count = self.oscillators.len().max(1) as f32;
        let mut tone = 0.0;
        for (phase, step) in &mut self.oscillators {
            *phase = (*phase + *step).fract();
            // PolyBLEP rounds the jump of the sawtooth, which removes most aliasing.
            let blep = if *phase < *step {
                let t = *phase / *step;
                2.0 * t - t * t - 1.0
            } else if *phase > 1.0 - *step {
                let t = (*phase - 1.0) / *step;
                t * t + 2.0 * t + 1.0
            } else {
                0.0
            };
            tone += 2.0 * *phase - 1.0 - blep;
        }
        tone / count.sqrt() * (1.0 - self.noise) + self.noise_source.next() * self.noise
    }
}

impl Block for Vocoder {
    fn process(&mut self, buffer: &mut [f32]) {
        for x in buffer {
            let carrier = self.carrier();
            let mut sum = 0.0;
            for band in &mut self.bands {
                let v = band.voice[0].next(*x);
                let v = band.voice[1].next(v).abs();
                let step = if v > band.voice_level {
                    self.attack
                } else {
                    self.release
                };
                band.voice_level += (v - band.voice_level) * step;

                let c = band.carrier[0].next(carrier);
                let c = band.carrier[1].next(c);
                band.carrier_level += (c.abs() - band.carrier_level) * self.release;
                // Dividing by the carrier level gives each band the level of the voice.
                sum += c / band.carrier_level.max(0.005) * band.voice_level;
            }
            *x = sum;
        }
    }

    fn reset(&mut self) {
        for band in &mut self.bands {
            band.voice.iter_mut().for_each(Biquad::reset);
            band.carrier.iter_mut().for_each(Biquad::reset);
            band.voice_level = 0.0;
            band.carrier_level = 0.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;

    #[test]
    fn voice_plays_the_configured_note() {
        let config = VocoderConfig {
            notes: vec!["A2".parse().unwrap()],
            noise: 0.0,
            ..Default::default()
        };
        let input = voice(173.0, 1.0);
        let before = rms(&input);
        let out = run(&mut Vocoder::new(&config, SR), input);
        let out = &out[12_000..];
        assert!(level_at(out, 220.0) > 5.0 * level_at(out, 173.0));
        let ratio = rms(out) / before;
        assert!((0.4..2.5).contains(&ratio), "loudness ratio {ratio}");
    }

    #[test]
    fn silence_stays_silent() {
        let out = run(
            &mut Vocoder::new(&VocoderConfig::default(), SR),
            vec![0.0; 9600],
        );
        assert!(rms(&out) < 1e-6);
    }
}
