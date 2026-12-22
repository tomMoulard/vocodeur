use super::Block;
use crate::config::{EchoConfig, ReverbConfig};

pub struct Echo {
    line: Vec<f32>,
    position: usize,
    feedback: f32,
    mix: f32,
}

impl Echo {
    pub fn new(c: &EchoConfig, sample_rate: f32) -> Self {
        Self {
            line: vec![0.0; (c.delay_ms * 0.001 * sample_rate) as usize + 1],
            position: 0,
            feedback: c.feedback,
            mix: c.mix,
        }
    }
}

impl Block for Echo {
    fn process(&mut self, buffer: &mut [f32]) {
        for x in buffer {
            let slot = &mut self.line[self.position];
            let wet = *slot;
            *slot = *x + wet * self.feedback;
            self.position = (self.position + 1) % self.line.len();
            *x += wet * self.mix;
        }
    }

    fn reset(&mut self) {
        self.line.fill(0.0);
    }
}

struct Comb {
    line: Vec<f32>,
    position: usize,
    memory: f32,
}

struct Allpass {
    line: Vec<f32>,
    position: usize,
}

/// Freeverb: eight parallel combs, then four allpasses in series.
pub struct Reverb {
    combs: Vec<Comb>,
    allpasses: Vec<Allpass>,
    feedback: f32,
    damp: f32,
    mix: f32,
}

impl Reverb {
    pub fn new(c: &ReverbConfig, sample_rate: f32) -> Self {
        let line = |n: usize| vec![0.0; (n as f32 * sample_rate / 44_100.0) as usize + 1];
        Self {
            combs: [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617]
                .map(|n| Comb {
                    line: line(n),
                    position: 0,
                    memory: 0.0,
                })
                .into(),
            allpasses: [556, 441, 341, 225]
                .map(|n| Allpass {
                    line: line(n),
                    position: 0,
                })
                .into(),
            feedback: 0.7 + 0.28 * c.size,
            damp: c.damp * 0.4,
            mix: c.mix,
        }
    }
}

impl Block for Reverb {
    fn process(&mut self, buffer: &mut [f32]) {
        // Long rooms add up more energy, so the input level goes down with the feedback.
        let input_gain = 0.09 * (1.0 - self.feedback * self.feedback).sqrt();
        for x in buffer {
            let input = *x * input_gain;
            let mut wet = 0.0;
            for comb in &mut self.combs {
                let slot = &mut comb.line[comb.position];
                let y = *slot;
                comb.memory = y + (comb.memory - y) * self.damp;
                *slot = input + comb.memory * self.feedback;
                comb.position = (comb.position + 1) % comb.line.len();
                wet += y;
            }
            for allpass in &mut self.allpasses {
                let slot = &mut allpass.line[allpass.position];
                let delayed = *slot;
                *slot = wet + delayed * 0.5;
                allpass.position = (allpass.position + 1) % allpass.line.len();
                wet = delayed - wet;
            }
            *x += (wet - *x) * self.mix;
        }
    }

    fn reset(&mut self) {
        for comb in &mut self.combs {
            comb.line.fill(0.0);
            comb.memory = 0.0;
        }
        for allpass in &mut self.allpasses {
            allpass.line.fill(0.0);
        }
    }
}

#[cfg(test)]
mod tests;
