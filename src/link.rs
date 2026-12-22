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
mod tests;
