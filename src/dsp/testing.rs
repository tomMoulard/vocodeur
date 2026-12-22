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
