//! Pitch effects: shift, autotune and robot.
//!
//! All three use the same method, pitch-synchronous overlap-add (PSOLA). The voice is cut
//! into grains of two pitch periods. Grains placed closer together give a higher pitch.
//! Grains played faster give a smaller throat (higher formants). The two are independent.

use super::{Block, filter::Biquad, semitones_to_ratio};
use crate::config::{AutotuneConfig, PitchConfig, RobotConfig};

const MIN_HZ: f32 = 75.0;
const MAX_HZ: f32 = 600.0;
/// Half length of a grain when the sound has no pitch, for example "s" or "f".
const UNVOICED_SECONDS: f32 = 0.005;
/// Input needed after a grain position, in periods: half a period to the nearest source
/// grain, an eighth for the alignment search, one for the grain itself.
const LOOKAHEAD: f32 = 1.625;

/// Interpolates between `p[1]` and `p[2]`.
pub fn hermite(p: [f32; 4], t: f32) -> f32 {
    let c1 = 0.5 * (p[2] - p[0]);
    let c2 = p[0] - 2.5 * p[1] + 2.0 * p[2] - 0.5 * p[3];
    let c3 = 0.5 * (p[3] - p[0]) + 1.5 * (p[1] - p[2]);
    ((c3 * t + c2) * t + c1) * t + p[1]
}

/// Finds the period of a voice with the YIN algorithm, on a signal reduced to about 12 kHz.
struct Detector {
    lowpass: Biquad,
    factor: usize,
    skip: usize,
    window: Vec<f32>,
    write: usize,
    hop: usize,
    ordered: Vec<f32>,
    difference: Vec<f32>,
    min_lag: usize,
    max_lag: usize,
}

impl Detector {
    const HOP: usize = 64;

    fn new(sample_rate: f32) -> Self {
        let factor = (sample_rate / 12_000.0).round().max(1.0) as usize;
        let rate = sample_rate / factor as f32;
        let max_lag = (rate / MIN_HZ).ceil() as usize + 1;
        let length = max_lag * 2 + 20;
        Self {
            lowpass: Biquad::lowpass(1500.0, 0.707, sample_rate),
            factor,
            skip: 0,
            window: vec![0.0; length],
            write: 0,
            hop: 0,
            ordered: vec![0.0; length],
            difference: vec![1.0; max_lag + 1],
            min_lag: (rate / MAX_HZ) as usize,
            max_lag,
        }
    }

    /// Returns a result every `HOP` reduced samples: the period in input samples, or
    /// `None` inside when the sound has no pitch.
    fn push(&mut self, x: f32) -> Option<Option<f32>> {
        let x = self.lowpass.next(x);
        self.skip += 1;
        if self.skip < self.factor {
            return None;
        }
        self.skip = 0;
        self.window[self.write] = x;
        self.write = (self.write + 1) % self.window.len();
        self.hop += 1;
        if self.hop < Self::HOP {
            return None;
        }
        self.hop = 0;
        Some(self.detect())
    }

    fn detect(&mut self) -> Option<f32> {
        let (new, old) = self.window.split_at(self.write);
        self.ordered[..old.len()].copy_from_slice(old);
        self.ordered[old.len()..].copy_from_slice(new);
        let x = &self.ordered;
        let length = x.len() - self.max_lag;

        let power = x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32;
        if power < 1e-6 {
            return None;
        }

        // Difference between the signal and its delayed copy, divided by the mean so far.
        let mut sum = 0.0;
        for lag in 1..=self.max_lag {
            let d: f32 = x[..length]
                .iter()
                .zip(&x[lag..lag + length])
                .map(|(a, b)| (a - b) * (a - b))
                .sum();
            sum += d;
            self.difference[lag] = if sum > 0.0 { d * lag as f32 / sum } else { 1.0 };
        }

        let d = &self.difference;
        let mut lag = (self.min_lag.max(2)..self.max_lag).find(|&l| d[l] < 0.2)?;
        while lag + 1 < self.max_lag && d[lag + 1] < d[lag] {
            lag += 1;
        }
        let (a, b, c) = (d[lag - 1], d[lag], d[lag + 1]);
        let curve = a - 2.0 * b + c;
        let offset = if curve > 0.0 {
            (0.5 * (a - c) / curve).clamp(-0.5, 0.5)
        } else {
            0.0
        };
        Some((lag as f32 + offset) * self.factor as f32)
    }

    fn reset(&mut self) {
        self.lowpass.reset();
        self.window.fill(0.0);
        self.hop = 0;
        self.skip = 0;
    }
}

enum Mode {
    /// Grain rate = voice pitch x ratio.
    Shift,
    /// Grain rate = nearest note of a scale.
    Tune(Tuner),
    /// Grain rate is constant.
    Fixed { spacing: f32 },
}

struct Tuner {
    /// Which of the 12 semitones (C = 0) belong to the scale.
    scale: [bool; 12],
    strength: f32,
    speed_ms: f32,
    note: Option<i32>,
    correction: f32,
}

impl Tuner {
    /// Moves the correction (in semitones) towards the nearest note of the scale.
    fn update(&mut self, hz: f32, elapsed_ms: f32) {
        let pitch = 69.0 + 12.0 * (hz / 440.0).log2();
        let distance = |n: i32| (n as f32 - pitch).abs();
        let center = pitch.round() as i32;
        let best = (center - 6..=center + 6)
            .filter(|n| self.scale[n.rem_euclid(12) as usize])
            .min_by(|a, b| distance(*a).total_cmp(&distance(*b)))
            .unwrap_or(center);
        // Stay on the current note near a boundary, otherwise the voice flutters.
        let note = match self.note {
            Some(n) if distance(n) < distance(best) + 0.2 => n,
            _ => best,
        };
        self.note = Some(note);
        let wanted = (note as f32 - pitch) * self.strength;
        let step = 1.0 - (-elapsed_ms / self.speed_ms.max(0.01)).exp();
        self.correction += (wanted - self.correction) * step;
    }
}

struct Layer {
    ratio: f32,
    /// Position of the next output grain, on the input time axis.
    next: f64,
    /// Center of the last grain taken from the input.
    source: f64,
    voiced: bool,
}

pub struct Shifter {
    mode: Mode,
    formant: f32,
    layers: Vec<Layer>,
    detector: Detector,
    sample_rate: f32,
    period: Option<f32>,
    input: Vec<f32>,
    output: Vec<f32>,
    /// Number of input samples received.
    now: i64,
    latency: i64,
}

impl Shifter {
    pub fn pitch(c: &PitchConfig, sample_rate: f32) -> Self {
        let mut ratios = vec![semitones_to_ratio(c.semitones)];
        ratios.extend(c.layers.iter().map(|s| semitones_to_ratio(*s)));
        Self::new(Mode::Shift, c.formant, &ratios, sample_rate)
    }

    pub fn autotune(c: &AutotuneConfig, sample_rate: f32) -> Self {
        let tuner = Tuner {
            scale: c.scale.notes(c.key),
            strength: c.strength,
            speed_ms: c.speed_ms,
            note: None,
            correction: 0.0,
        };
        Self::new(Mode::Tune(tuner), 0.0, &[1.0], sample_rate)
    }

    pub fn robot(c: &RobotConfig, sample_rate: f32) -> Self {
        let spacing = sample_rate / c.hz;
        Self::new(Mode::Fixed { spacing }, c.formant, &[1.0], sample_rate)
    }

    fn new(mode: Mode, formant: f32, ratios: &[f32], sample_rate: f32) -> Self {
        let formant = semitones_to_ratio(formant);
        // The detector can return a period slightly longer than the limit.
        let max_period = sample_rate / MIN_HZ + 2.0 * (sample_rate / 12_000.0).ceil();
        let latency = (max_period * (LOOKAHEAD + 1.0 / formant)).ceil() as i64 + 8;
        let size = ((latency as usize) * 4).next_power_of_two();
        let mut shifter = Self {
            mode,
            formant,
            layers: ratios
                .iter()
                .map(|&ratio| Layer {
                    ratio,
                    next: 0.0,
                    source: 0.0,
                    voiced: false,
                })
                .collect(),
            detector: Detector::new(sample_rate),
            sample_rate,
            period: None,
            input: vec![0.0; size],
            output: vec![0.0; size],
            now: 0,
            latency,
        };
        shifter.reset();
        shifter
    }

    fn update_pitch(&mut self, period: Option<f32>) {
        self.period = period;
        if let (Mode::Tune(tuner), Some(period)) = (&mut self.mode, period) {
            let elapsed = (Detector::HOP * self.detector.factor) as f32 / self.sample_rate * 1000.0;
            tuner.update(self.sample_rate / period, elapsed);
            self.layers[0].ratio = semitones_to_ratio(tuner.correction);
        }
    }

    /// Adds all the grains that have enough input.
    fn place_grains(&mut self) {
        let half = self.period.unwrap_or(UNVOICED_SECONDS * self.sample_rate);
        let mask = self.input.len() as i64 - 1;
        let input = &self.input;
        let at = |i: i64| input[(i & mask) as usize];
        let layer_gain = 1.0 / (self.layers.len() as f32).sqrt();

        for layer in &mut self.layers {
            let spacing = match self.mode {
                Mode::Fixed { spacing } => spacing,
                _ if self.period.is_some() => half / layer.ratio,
                _ => half,
            };
            while layer.next + (half * LOOKAHEAD) as f64 + 4.0 <= self.now as f64 {
                let mut center = layer.next;
                if self.period.is_some() && !layer.voiced {
                    center = peak(&at, layer.next as i64, half as i64);
                } else if self.period.is_some() {
                    let steps = ((layer.next - layer.source) / half as f64).round();
                    let distance = (steps * half as f64).round() as i64;
                    center = layer.source;
                    if steps != 0.0 {
                        center += align(&at, layer.source as i64, distance, half as i64);
                    }
                }
                layer.source = center;
                layer.voiced = self.period.is_some();

                let reach = half / self.formant;
                let gain = (spacing / reach).sqrt().min(1.5) * layer_gain;
                let first = (layer.next - reach as f64).ceil() as i64;
                let last = (layer.next + reach as f64).floor() as i64;
                for i in first..=last {
                    let offset = (i as f64 - layer.next) as f32 * self.formant;
                    let window = 0.5 + 0.5 * (std::f32::consts::PI * offset / half).cos();
                    let position = center + offset as f64;
                    let j = position.floor() as i64;
                    let fraction = (position - j as f64) as f32;
                    let sample = hermite([at(j - 1), at(j), at(j + 1), at(j + 2)], fraction);
                    self.output[(i & mask) as usize] += sample * window * gain;
                }
                layer.next += spacing as f64;
            }
        }
    }
}

/// Finds the loudest sample of the period around `center`. A grain that starts from the
/// peak keeps the energy of the voice, so the loudness does not depend on luck.
fn peak(at: &impl Fn(i64) -> f32, center: i64, period: i64) -> f64 {
    let range = center - period / 2..=center + period / 2;
    range
        .max_by(|a, b| at(*a).abs().total_cmp(&at(*b).abs()))
        .unwrap_or(center) as f64
}

/// Corrects `distance` by up to an eighth of a period, so that the input there looks most
/// like the input around `reference`. This keeps the grains in phase.
fn align(at: &impl Fn(i64) -> f32, reference: i64, distance: i64, period: i64) -> f64 {
    let error = |distance: i64| -> f32 {
        (-period / 2..period / 2)
            .step_by(2)
            .map(|i| at(reference + i) - at(reference + distance + i))
            .map(|d| d * d)
            .sum()
    };
    let range = period / 8;
    let (mut best, mut lowest) = (distance, f32::MAX);
    for candidate in distance - range..=distance + range {
        let e = error(candidate);
        if e < lowest {
            (best, lowest) = (candidate, e);
        }
    }
    // The minimum of a parabola through three points gives the fraction of a sample.
    let (before, after) = (error(best - 1), error(best + 1));
    let curve = before - 2.0 * lowest + after;
    let fraction = if curve > 0.0 {
        (0.5 * (before - after) / curve).clamp(-0.5, 0.5)
    } else {
        0.0
    };
    best as f64 + fraction as f64
}

impl Block for Shifter {
    fn process(&mut self, buffer: &mut [f32]) {
        let mask = self.input.len() as i64 - 1;
        for x in buffer {
            self.input[(self.now & mask) as usize] = *x;
            self.now += 1;
            if let Some(period) = self.detector.push(*x) {
                self.update_pitch(period);
            }
            self.place_grains();
            let slot = &mut self.output[((self.now - 1 - self.latency) & mask) as usize];
            *x = std::mem::take(slot);
        }
    }

    fn reset(&mut self) {
        self.input.fill(0.0);
        self.output.fill(0.0);
        self.detector.reset();
        self.period = None;
        // Start past zero so that every position stays positive.
        self.now = self.input.len() as i64;
        for layer in &mut self.layers {
            layer.next = self.now as f64;
            layer.voiced = false;
        }
        if let Mode::Tune(tuner) = &mut self.mode {
            tuner.note = None;
            tuner.correction = 0.0;
            self.layers[0].ratio = 1.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;
    use crate::config::Scale;

    fn measured_hz(x: &[f32]) -> f32 {
        let mut detector = Detector::new(SR);
        let mut found: Vec<f32> = x.iter().filter_map(|v| detector.push(*v)?).collect();
        assert!(!found.is_empty(), "no pitch found");
        found.sort_by(f32::total_cmp);
        SR / found[found.len() / 2]
    }

    fn assert_hz(actual: f32, expected: f32) {
        let cents = 1200.0 * (actual / expected).log2();
        assert!(
            cents.abs() < 20.0,
            "{actual} Hz instead of {expected} Hz ({cents} cents)"
        );
    }

    #[test]
    fn detector_finds_low_and_high_voices() {
        for hz in [80.0, 110.0, 200.0, 350.0, 500.0] {
            assert_hz(measured_hz(&voice(hz, 0.5)), hz);
        }
    }

    #[test]
    fn pitch_moves_by_the_configured_semitones() {
        for hz in [100.0, 180.0, 250.0] {
            for semitones in [-5.0, 4.0, 8.0] {
                let config = PitchConfig {
                    semitones,
                    ..Default::default()
                };
                let input = voice(hz, 1.0);
                let before = rms(&input);
                let out = run(&mut Shifter::pitch(&config, SR), input);
                assert_hz(
                    measured_hz(&out[9600..]),
                    hz * semitones_to_ratio(semitones),
                );
                let ratio = rms(&out[9600..]) / before;
                assert!((0.7..1.4).contains(&ratio), "loudness ratio {ratio}");
            }
        }
    }

    #[test]
    fn formant_changes_the_timbre_but_not_the_pitch() {
        let config = PitchConfig {
            semitones: 0.0,
            formant: 5.0,
            ..Default::default()
        };
        let out = run(&mut Shifter::pitch(&config, SR), voice(150.0, 1.0));
        assert_hz(measured_hz(&out[9600..]), 150.0);
    }

    #[test]
    fn no_shift_returns_the_same_voice_later() {
        let config = PitchConfig {
            semitones: 0.0,
            ..Default::default()
        };
        let mut shifter = Shifter::pitch(&config, SR);
        let latency = shifter.latency as usize;
        assert!(latency < (SR * 0.040) as usize, "{latency} samples");
        let input = voice(150.0, 1.0);
        let out = run(&mut shifter, input.clone());
        // The delay can move by up to half a period, so compare at the best offset.
        let start = 24_000;
        let residual = (-1700..1700)
            .map(|tenths| start as f32 - latency as f32 + tenths as f32 * 0.1)
            .map(|from| {
                let (base, t) = (from as usize, from.fract());
                let error: Vec<f32> = (0..2400)
                    .map(|i| {
                        let p = base + i;
                        let points = [input[p - 1], input[p], input[p + 1], input[p + 2]];
                        out[start + i] - hermite(points, t)
                    })
                    .collect();
                rms(&error)
            })
            .fold(f32::MAX, f32::min);
        assert!(residual < 0.01 * rms(&input), "residual {residual}");
    }

    #[test]
    fn autotune_corrects_to_the_scale() {
        let config = AutotuneConfig {
            scale: Scale::Major,
            key: "C".parse().unwrap(),
            strength: 1.0,
            speed_ms: 5.0,
        };
        // 40 cents above A3, then F#3, which is not in C major.
        let out = run(&mut Shifter::autotune(&config, SR), voice(225.0, 1.0));
        assert_hz(measured_hz(&out[9600..]), 220.0);
        let out = run(&mut Shifter::autotune(&config, SR), voice(187.0, 1.0));
        assert_hz(measured_hz(&out[9600..]), 196.0);
    }

    #[test]
    fn robot_speaks_on_one_note() {
        let config = RobotConfig {
            hz: 100.0,
            ..Default::default()
        };
        for hz in [130.0, 210.0] {
            let out = run(&mut Shifter::robot(&config, SR), voice(hz, 1.0));
            assert_hz(measured_hz(&out[9600..]), 100.0);
        }
    }
}
