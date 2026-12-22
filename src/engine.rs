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
mod tests;
