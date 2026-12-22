//! The mixer: applies the active effects to the voice and adds the sound effects.

use crate::{
    config::Config,
    dsp::{self, Block, soft_limit},
    sounds,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
};

pub const MAX_BLOCK: usize = 512;
/// Fade time when an effect starts or stops.
const FADE_SECONDS: f32 = 0.012;
/// An effect that stopped continues until its tail (reverb, echo) is quiet this long.
const QUIET_SECONDS: f32 = 1.0;
const QUIET_LEVEL: f32 = 1e-4;

/// State that the menu and the keyboard change while the audio thread reads it.
pub struct Controls {
    pub effects: Vec<AtomicBool>,
    /// Number of times that each sound was started.
    pub sounds: Vec<AtomicU32>,
    /// Number of times that all sounds were stopped.
    pub stops: AtomicU32,
    pub monitor_voice: AtomicBool,
    pub monitor_sounds: AtomicBool,
    /// Set when the microphone sends something else than digital silence.
    pub mic_alive: AtomicBool,
}

impl Controls {
    pub fn new(config: &Config) -> Self {
        Self {
            effects: config
                .effects
                .iter()
                .map(|e| AtomicBool::new(e.start_on))
                .collect(),
            sounds: config.sounds.iter().map(|_| AtomicU32::new(0)).collect(),
            stops: AtomicU32::new(0),
            monitor_voice: AtomicBool::new(config.monitor.voice),
            monitor_sounds: AtomicBool::new(config.monitor.sounds),
            mic_alive: AtomicBool::new(false),
        }
    }
}

struct Effect {
    chain: Vec<Box<dyn Block>>,
    /// Part of the voice that goes through the effect, 0 to 1.
    send: f32,
    quiet_samples: usize,
    awake: bool,
}

struct Player {
    samples: Vec<f32>,
    position: usize,
    started: u32,
}

pub struct Engine {
    controls: Arc<Controls>,
    effects: Vec<Effect>,
    players: Vec<Player>,
    stops: u32,
    fade_step: f32,
    quiet_limit: usize,
    monitor_volume: f32,
    wet: [f32; MAX_BLOCK],
    sound_mix: [f32; MAX_BLOCK],
}

impl Engine {
    /// Also returns one message per sound that could not load. These sounds stay silent.
    pub fn new(config: &Config, controls: Arc<Controls>, sample_rate: f32) -> (Self, Vec<String>) {
        let mut problems = Vec::new();
        let engine = Self {
            effects: config
                .effects
                .iter()
                .map(|e| Effect {
                    chain: e.chain.iter().map(|b| dsp::build(b, sample_rate)).collect(),
                    send: 0.0,
                    quiet_samples: 0,
                    awake: false,
                })
                .collect(),
            players: config
                .sounds
                .iter()
                .zip(&controls.sounds)
                .map(|(sound, started)| Player {
                    samples: sounds::load(sound, sample_rate).unwrap_or_else(|e| {
                        problems.push(format!("Sound \"{}\": {e}", sound.name));
                        Vec::new()
                    }),
                    position: usize::MAX,
                    started: started.load(Relaxed),
                })
                .collect(),
            stops: controls.stops.load(Relaxed),
            fade_step: 1.0 / (FADE_SECONDS * sample_rate),
            quiet_limit: (QUIET_SECONDS * sample_rate) as usize,
            monitor_volume: config.monitor.volume,
            wet: [0.0; MAX_BLOCK],
            sound_mix: [0.0; MAX_BLOCK],
            controls,
        };
        (engine, problems)
    }

    /// `voice` holds the microphone and receives the mix for the meeting. `monitor`
    /// receives what the user hears. Both have the same length, `MAX_BLOCK` at most.
    pub fn process(&mut self, voice: &mut [f32], monitor: &mut [f32]) {
        for (effect, active) in self.effects.iter_mut().zip(&self.controls.effects) {
            effect.process(
                voice,
                &mut self.wet[..voice.len()],
                active.load(Relaxed),
                self.fade_step,
                self.quiet_limit,
            );
        }

        let sound_mix = &mut self.sound_mix[..voice.len()];
        sound_mix.fill(0.0);
        let stops = self.controls.stops.load(Relaxed);
        for (player, started) in self.players.iter_mut().zip(&self.controls.sounds) {
            if stops != self.stops {
                player.position = usize::MAX;
            }
            let started = started.load(Relaxed);
            if started != player.started {
                player.started = started;
                player.position = 0;
            }
            let rest = player.samples.get(player.position..).unwrap_or(&[]);
            for (out, sample) in sound_mix.iter_mut().zip(rest) {
                *out += sample;
            }
            player.position = player.position.saturating_add(voice.len());
        }
        self.stops = stops;

        let volume = |on: &AtomicBool| {
            if on.load(Relaxed) {
                self.monitor_volume
            } else {
                0.0
            }
        };
        let voice_volume = volume(&self.controls.monitor_voice);
        let sound_volume = volume(&self.controls.monitor_sounds);
        for ((voice, sound), monitor) in voice.iter_mut().zip(sound_mix).zip(monitor) {
            *monitor = soft_limit(*voice * voice_volume + *sound * sound_volume);
            *voice = soft_limit(*voice + *sound);
        }
    }
}

impl Effect {
    /// The effect fades its input, not its output. So the last word and the reverb tail
    /// continue after the user releases the key.
    fn process(
        &mut self,
        voice: &mut [f32],
        wet: &mut [f32],
        active: bool,
        fade_step: f32,
        quiet_limit: usize,
    ) {
        if active {
            self.awake = true;
            self.quiet_samples = 0;
        } else if !self.awake {
            return;
        }
        let target = if active { 1.0 } else { 0.0 };
        for (voice, wet) in voice.iter_mut().zip(wet.iter_mut()) {
            self.send += (target - self.send).clamp(-fade_step, fade_step);
            *wet = *voice * self.send;
            *voice -= *wet;
        }
        for block in &mut self.chain {
            block.process(wet);
        }
        let mut peak = 0.0f32;
        for (voice, wet) in voice.iter_mut().zip(wet.iter()) {
            // A damaged sample must never reach the meeting.
            let wet = if wet.is_finite() { *wet } else { 0.0 };
            *voice += wet;
            peak = peak.max(wet.abs());
        }
        if !active && self.send == 0.0 {
            self.quiet_samples = if peak < QUIET_LEVEL {
                self.quiet_samples + voice.len()
            } else {
                0
            };
            if self.quiet_samples > quiet_limit {
                self.chain.iter_mut().for_each(|b| b.reset());
                self.awake = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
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
}
