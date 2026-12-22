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

#[test]
fn receiver_jumps_to_the_present_after_a_long_wait() {
    let (mut sender, mut receiver) = link(SR, SR, 256);
    (0..40_000).for_each(|i| sender.push(i as f32));
    let mut out = [0.0; 256];
    receiver.fill(&mut out);
    // The oldest samples are gone, and the delay is short again.
    assert!(out[10] > 38_000.0, "{}", out[10]);
    assert!((receiver.queue.slots() as f64) < receiver.target);
}
