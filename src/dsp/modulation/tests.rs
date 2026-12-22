use super::*;
use crate::dsp::testing::*;

#[test]
fn ring_mod_moves_a_tone_to_the_sum_and_difference() {
    let config = RingModConfig {
        hz: 100.0,
        mix: 1.0,
    };
    let tone = (0..48_000).map(|i| (TAU * 1000.0 * i as f32 / SR).sin());
    let out = run(&mut RingMod::new(&config, SR), tone.collect());
    assert!(level_at(&out, 1000.0) < 0.02);
    assert!(level_at(&out, 900.0) > 0.6 && level_at(&out, 1100.0) > 0.6);
}
