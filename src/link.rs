//! Moves audio from one device to another.
//!
//! Two devices never run at exactly the same speed, and they can have different sample
//! rates. The receiver resamples, and adjusts its speed to keep the queue at a fixed length.

use crate::dsp::hermite;

/// Speed correction limit. 0.5% is a pitch change of 9 cents, which nobody notices.
const MAX_CORRECTION: f64 = 0.005;

pub fn link(source_rate: f32, target_rate: f32, block_frames: usize) -> (Sender, Receiver) {
    let capacity = source_rate as usize;
    let (producer, consumer) = rtrb::RingBuffer::new(capacity);
    let blocks = (block_frames as f64 * 2.5).max(source_rate as f64 * 0.004);
    let receiver = Receiver {
        queue: consumer,
        ratio: source_rate as f64 / target_rate as f64,
        target: blocks,
        max_target: capacity as f64 * 0.4,
        average: blocks,
        position: 0.0,
        history: [0.0; 4],
        running: false,
    };
    (Sender(producer), receiver)
}

pub struct Sender(rtrb::Producer<f32>);

impl Sender {
    /// Drops the sample if the receiver does not read.
    pub fn push(&mut self, sample: f32) {
        let _ = self.0.push(sample);
    }
}

pub struct Receiver {
    queue: rtrb::Consumer<f32>,
    ratio: f64,
    /// Wanted number of samples in the queue.
    target: f64,
    max_target: f64,
    average: f64,
    position: f64,
    history: [f32; 4],
    running: bool,
}

impl Receiver {
    pub fn fill(&mut self, out: &mut [f32]) {
        let mut available = self.queue.slots() as f64;
        if !self.running {
            if available < self.target {
                out.fill(0.0);
                return;
            }
            self.running = true;
            self.average = self.target;
        }
        // Far too much audio is waiting, for example after a pause: jump to the present.
        if available > self.target * 4.0 + 1024.0 {
            for _ in 0..(available - self.target) as usize {
                let _ = self.queue.pop();
            }
            available = self.target;
            self.average = self.target;
        }
        self.average += (available - self.average) * 0.02;
        let error = (self.average - self.target) / self.target;
        let step = self.ratio * (1.0 + (error * 0.01).clamp(-MAX_CORRECTION, MAX_CORRECTION));

        for i in 0..out.len() {
            self.position += step;
            while self.position >= 1.0 {
                let Ok(sample) = self.queue.pop() else {
                    // Too late: play silence, then restart with a longer queue.
                    out[i..].fill(0.0);
                    self.running = false;
                    self.position = 0.0;
                    self.history = [0.0; 4];
                    self.target = (self.target * 1.25).min(self.max_target);
                    return;
                };
                self.history.rotate_left(1);
                self.history[3] = sample;
                self.position -= 1.0;
            }
            out[i] = hermite(self.history, self.position as f32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::testing::{SR, level_at, voice};

    /// Runs both sides for `seconds`. `drift` is the speed error of the source clock.
    fn simulate(source_rate: f32, drift: f64, seconds: usize) -> (Vec<f32>, Receiver) {
        let (mut sender, mut receiver) = link(source_rate, SR, 256);
        let mut sent = 0.0f64;
        let mut out = vec![0.0; seconds * SR as usize];
        let mut index = 0u64;
        for chunk in out.chunks_mut(256) {
            sent += 256.0 * source_rate as f64 / SR as f64 * (1.0 + drift);
            while sent >= 1.0 {
                let t = index as f64 / source_rate as f64;
                sender.push((std::f64::consts::TAU * 200.0 * t).sin() as f32);
                index += 1;
                sent -= 1.0;
            }
            receiver.fill(chunk);
        }
        (out, receiver)
    }

    #[test]
    fn different_sample_rates_keep_the_pitch() {
        for rate in [16_000.0, 24_000.0, 44_100.0, 48_000.0, 96_000.0] {
            let (out, _) = simulate(rate, 0.0, 2);
            let level = level_at(&out[48_000..57_600], 200.0);
            assert!((0.9..1.1).contains(&level), "{rate}: {level}");
        }
    }

    #[test]
    fn clock_drift_does_not_make_gaps_or_delay() {
        for drift in [-0.0005, 0.0005] {
            let (out, receiver) = simulate(48_000.0, drift, 60);
            // A gap is a series of zeros: a 200 Hz tone never has three in a row.
            let gaps = out[4800..].windows(3).filter(|w| *w == [0.0; 3]).count();
            assert_eq!(gaps, 0, "drift {drift}");
            assert!(receiver.average < receiver.target * 2.0, "delay grows");
        }
    }

    #[test]
    fn receiver_recovers_after_the_source_stops() {
        let (mut sender, mut receiver) = link(SR, SR, 256);
        let mut chunk = [0.0; 256];
        for block in voice(150.0, 1.0).chunks(256) {
            block.iter().for_each(|s| sender.push(*s));
            receiver.fill(&mut chunk);
        }
        for _ in 0..20 {
            receiver.fill(&mut chunk);
        }
        assert_eq!(chunk, [0.0; 256]);
        for block in voice(150.0, 1.0).chunks(256) {
            block.iter().for_each(|s| sender.push(*s));
            receiver.fill(&mut chunk);
        }
        assert!(chunk.iter().any(|s| s.abs() > 0.05));
    }
}
