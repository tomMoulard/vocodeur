use super::*;
use crate::dsp::testing::*;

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
