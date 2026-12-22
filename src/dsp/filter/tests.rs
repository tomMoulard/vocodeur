use super::*;
use crate::dsp::testing::*;

#[test]
fn filters_keep_one_side_and_remove_the_other() {
    let mut signal = voice(100.0, 0.5);
    for (x, y) in signal.iter_mut().zip(voice(3000.0, 0.5)) {
        *x += y;
    }
    let low = run(&mut Filter::lowpass(500.0, SR), signal.clone());
    assert!(level_at(&low, 100.0) > 0.15 && level_at(&low, 3000.0) < 0.005);
    let high = run(&mut Filter::highpass(1500.0, SR), signal);
    assert!(level_at(&high, 100.0) < 0.005 && level_at(&high, 3000.0) > 0.15);
}
