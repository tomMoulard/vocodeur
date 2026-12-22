use super::*;
use crate::dsp::testing::*;

#[test]
fn echo_repeats_after_the_configured_delay() {
    let config = EchoConfig {
        delay_ms: 100.0,
        feedback: 0.5,
        mix: 1.0,
    };
    let mut click = vec![0.0; 12_000];
    click[0] = 1.0;
    let out = run(&mut Echo::new(&config, SR), click);
    let peaks: Vec<_> = (0..out.len()).filter(|&i| out[i] > 0.1).collect();
    assert_eq!(peaks, [0, 4801, 9602]);
}

#[test]
fn reverb_tail_continues_then_fades() {
    let mut input = voice(150.0, 0.5);
    input.resize(6 * SR as usize, 0.0);
    let out = run(&mut Reverb::new(&ReverbConfig::default(), SR), input);
    let early = rms(&out[26_000..31_000]);
    let late = rms(&out[280_000..]);
    assert!(early > 0.005, "no tail: {early}");
    assert!(late < early * 0.05, "tail does not fade: {late}");
}
