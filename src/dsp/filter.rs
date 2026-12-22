use super::Block;
use std::f32::consts::{FRAC_1_SQRT_2, TAU};

/// Second-order filter (RBJ cookbook formulas, transposed direct form II).
#[derive(Clone)]
pub struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [f32; 2],
}

impl Biquad {
    fn new(b: [f32; 3], a: [f32; 3]) -> Self {
        Self {
            b: b.map(|v| v / a[0]),
            a: [a[1] / a[0], a[2] / a[0]],
            z: [0.0; 2],
        }
    }

    /// Returns (cos, alpha). Keeps the frequency below Nyquist for slow devices.
    fn angle(hz: f32, q: f32, sample_rate: f32) -> (f32, f32) {
        let w = TAU * hz.min(sample_rate * 0.45) / sample_rate;
        (w.cos(), w.sin() / (2.0 * q))
    }

    pub fn lowpass(hz: f32, q: f32, sample_rate: f32) -> Self {
        let (c, alpha) = Self::angle(hz, q, sample_rate);
        let b = (1.0 - c) / 2.0;
        Self::new([b, 2.0 * b, b], [1.0 + alpha, -2.0 * c, 1.0 - alpha])
    }

    pub fn highpass(hz: f32, q: f32, sample_rate: f32) -> Self {
        let (c, alpha) = Self::angle(hz, q, sample_rate);
        let b = (1.0 + c) / 2.0;
        Self::new([b, -2.0 * b, b], [1.0 + alpha, -2.0 * c, 1.0 - alpha])
    }

    pub fn bandpass(hz: f32, q: f32, sample_rate: f32) -> Self {
        let (c, alpha) = Self::angle(hz, q, sample_rate);
        Self::new([alpha, 0.0, -alpha], [1.0 + alpha, -2.0 * c, 1.0 - alpha])
    }

    pub fn next(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }

    pub fn reset(&mut self) {
        self.z = [0.0; 2];
    }
}

/// Two biquads in series: 24 dB per octave.
pub struct Filter([Biquad; 2]);

impl Filter {
    pub fn lowpass(hz: f32, sample_rate: f32) -> Self {
        let stage = Biquad::lowpass(hz, FRAC_1_SQRT_2, sample_rate);
        Self([stage.clone(), stage])
    }

    pub fn highpass(hz: f32, sample_rate: f32) -> Self {
        let stage = Biquad::highpass(hz, FRAC_1_SQRT_2, sample_rate);
        Self([stage.clone(), stage])
    }
}

impl Block for Filter {
    fn process(&mut self, buffer: &mut [f32]) {
        for x in buffer {
            *x = self.0[0].next(*x);
            *x = self.0[1].next(*x);
        }
    }

    fn reset(&mut self) {
        self.0.iter_mut().for_each(Biquad::reset);
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;

    #[test]
    fn filters_keep_one_side_and_remove_the_other() {
        let mut signal = voice(100.0, 0.5);
        for (x, y) in signal.iter_mut().zip(voice(3000.0, 0.5)) {
            *x += y;
        }
        let low = run(&mut Filter::lowpass(500.0, SR), signal.clone());
        assert!(level_at(&low, 100.0) > 0.15 && level_at(&low, 3000.0) < 0.005);
        let high = run(&mut Filter::highpass(1500.0, SR), signal);
        assert!(level_at(&high, 100.0) < 0.005 && level_at(&high, 3000.0) > 0.15);
    }
}
