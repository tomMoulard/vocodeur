use super::*;
use crate::dsp::testing::*;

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
