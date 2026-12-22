use super::*;
use crate::config::Scale;
use crate::dsp::testing::*;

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
