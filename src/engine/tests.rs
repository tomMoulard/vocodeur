use super::*;
use crate::dsp::testing::{SR, level_at, rms, voice};

const CONFIG: &str = r#"
    [monitor]
    volume = 1.0
    [[effect]]
    name = "Quiet"
    chain = [{ type = "gain", db = -20 }]
    [[effect]]
    name = "Ring"
    chain = [{ type = "ring_mod", hz = 100 }]
    [[effect]]
    name = "Hall"
    chain = [{ type = "reverb" }]
    [[sound]]
    name = "Ding"
    builtin = "ding"
"#;

struct Bench {
    engine: Engine,
    controls: Arc<Controls>,
}

impl Bench {
    fn new() -> Self {
        let config = Config::parse(CONFIG).unwrap();
        let controls = Arc::new(Controls::new(&config));
        let (engine, problems) = Engine::new(&config, controls.clone(), SR);
        assert!(problems.is_empty());
        Self { engine, controls }
    }

    /// Returns the meeting mix and the monitor mix.
    fn run(&mut self, mut input: Vec<f32>) -> (Vec<f32>, Vec<f32>) {
        let mut monitor = vec![0.0; input.len()];
        for (a, b) in input.chunks_mut(256).zip(monitor.chunks_mut(256)) {
            self.engine.process(a, b);
        }
        (input, monitor)
    }

    fn hold(&self, effect: usize, on: bool) {
        self.controls.effects[effect].store(on, Relaxed);
    }
}

#[test]
fn without_effect_the_voice_does_not_change() {
    let input = voice(150.0, 0.2);
    let (out, monitor) = Bench::new().run(input.clone());
    assert_eq!(out, input);
    assert_eq!(rms(&monitor), 0.0);
}

#[test]
fn effect_applies_only_while_held() {
    let mut bench = Bench::new();
    let input = voice(150.0, 0.5);
    bench.hold(0, true);
    let (held, _) = bench.run(input.clone());
    assert!((rms(&held[4800..]) / rms(&input[4800..]) - 0.1).abs() < 0.01);
    bench.hold(0, false);
    let (released, _) = bench.run(input.clone());
    assert_eq!(released[4800..], input[4800..]);
}

#[test]
fn held_effects_chain() {
    let mut bench = Bench::new();
    bench.hold(0, true);
    bench.hold(1, true);
    let (out, _) = bench.run(voice(1000.0, 1.0));
    let out = &out[9600..];
    // The ring modulator moves 1000 Hz to 900 Hz, and the gain makes it quiet.
    let level = level_at(out, 900.0);
    assert!((0.008..0.02).contains(&level), "{level}");
    assert!(level_at(out, 1000.0) < 0.001);
}

#[test]
fn press_and_release_do_not_click() {
    let mut bench = Bench::new();
    let input: Vec<f32> = voice(150.0, 0.5);
    let step = |x: &[f32]| {
        x.windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f32::max)
    };
    let natural = step(&input);
    let mut out = Vec::new();
    for (i, chunk) in input.chunks(2400).enumerate() {
        bench.hold(0, i % 2 == 1);
        out.extend(bench.run(chunk.to_vec()).0);
    }
    assert!(step(&out) < natural * 1.2);
}

#[test]
fn reverb_tail_continues_after_release_then_the_effect_sleeps() {
    let mut bench = Bench::new();
    bench.hold(2, true);
    bench.run(voice(150.0, 0.5));
    bench.hold(2, false);
    let (tail, _) = bench.run(vec![0.0; 9600]);
    assert!(rms(&tail[2400..]) > 0.001);
    bench.run(vec![0.0; 10 * SR as usize]);
    assert!(!bench.engine.effects[2].awake);
}

#[test]
fn sound_goes_to_the_meeting_and_to_the_monitor() {
    let mut bench = Bench::new();
    bench.controls.sounds[0].fetch_add(1, Relaxed);
    let (out, monitor) = bench.run(vec![0.0; 9600]);
    assert!(rms(&out) > 0.05 && rms(&monitor) > 0.05);

    bench.controls.monitor_sounds.store(false, Relaxed);
    let (out, monitor) = bench.run(vec![0.0; 9600]);
    assert!(rms(&out) > 0.02 && rms(&monitor) == 0.0);

    bench.controls.stops.fetch_add(1, Relaxed);
    assert_eq!(rms(&bench.run(vec![0.0; 9600]).0), 0.0);
}

#[test]
fn voice_goes_to_the_monitor_only_on_request() {
    let mut bench = Bench::new();
    bench.controls.monitor_voice.store(true, Relaxed);
    let (out, monitor) = bench.run(voice(150.0, 0.2));
    assert_eq!(out, monitor);
}

#[test]
fn a_sound_that_does_not_load_is_reported_and_stays_silent() {
    let config = Config::parse("[[sound]]\nname = \"Gone\"\nfile = \"/no/such.wav\"").unwrap();
    let controls = Arc::new(Controls::new(&config));
    let (mut engine, problems) = Engine::new(&config, controls.clone(), SR);
    assert!(problems.len() == 1 && problems[0].starts_with("Sound \"Gone\": "));
    controls.sounds[0].fetch_add(1, Relaxed);
    let (mut out, mut monitor) = ([0.0; 256], [0.0; 256]);
    engine.process(&mut out, &mut monitor);
    assert_eq!(out, [0.0; 256]);
}
