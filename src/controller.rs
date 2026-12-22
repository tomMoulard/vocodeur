//! The decisions of the application: which effects are on, when the devices are open and
//! what the menu shows. All contact with macOS goes through `System`, so tests replace it.

use crate::{
    audio::Running,
    config::{Config, Key},
    engine::Controls,
};
use global_hotkey::hotkey::HotKey;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

const RETRY: Duration = Duration::from_secs(2);
/// Applications close and open the microphone again when they change a setting.
const MIC_GRACE: Duration = Duration::from_secs(2);
/// Time that the output stays open after a sound effect outside a meeting.
const PREVIEW: Duration = Duration::from_secs(30);
const SILENT_MIC: Duration = Duration::from_secs(4);

pub trait System {
    fn now(&self) -> Instant;
    /// Does another application record from this device? `None` if macOS cannot tell.
    fn is_recorded(&self, device: &str) -> Option<bool>;
    fn check_audio(&self, config: &Config) -> Result<(), String>;
    /// A later failure must call `Controller::on_audio_failed` with the same `start`.
    fn start_audio(
        &mut self,
        config: &Config,
        controls: Arc<Controls>,
        with_mic: bool,
        start: u32,
    ) -> Result<Running, String>;
    fn register_key(&mut self, key: HotKey) -> Result<(), String>;
    fn unregister_key(&mut self, key: HotKey);
    fn start_at_login(&self, enabled: bool) -> Result<(), String>;
    fn open_editor(&self, file: &Path) -> Result<(), String>;
    fn set_menu(&mut self, items: &[Item]);
    /// Changes the text of `Item::Status` in the current menu.
    fn set_status(&mut self, text: &str);
    /// Changes the text next to the icon.
    fn set_title(&mut self, text: &str);
    fn set_effect_checked(&mut self, effect: usize, on: bool);
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Status(String),
    Info(String),
    Line,
    Action { id: String, text: String },
    Effect { id: String, text: String },
    Check { id: String, text: String, on: bool },
    Submenu { text: String, items: Vec<Item> },
}

#[derive(Clone, Copy)]
enum Target {
    Effect(usize),
    Sound(usize),
}

/// Why an effect is on: its key is down, or the user clicked it in the menu.
#[derive(Clone, Copy, Default)]
struct Switch {
    held: bool,
    latched: bool,
}

/// Which devices must be open now.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Need {
    Nothing,
    /// The user plays a sound effect and no application listens.
    Sounds,
    /// An application records the virtual microphone, or the user listens to their voice.
    Voice,
}

pub struct Controller<S: System> {
    system: S,
    path: PathBuf,
    config: Config,
    controls: Arc<Controls>,
    switches: Vec<Switch>,
    keys: Vec<(HotKey, Target)>,
    key_problems: Vec<String>,
    login_problem: Option<String>,
    reload_problem: Option<String>,
    audio: Option<Running>,
    /// What the open devices are for.
    mode: Need,
    voice_needed_at: Instant,
    preview_until: Option<Instant>,
    audio_error: String,
    audio_since: Instant,
    /// Counts the audio starts, to ignore late errors from old streams.
    starts: u32,
    title: String,
    status: String,
}

impl<S: System> Controller<S> {
    pub fn new(path: PathBuf, config: Config, system: S) -> Self {
        let now = system.now();
        let mut controller = Self {
            system,
            path,
            controls: Arc::new(Controls::new(&config)),
            switches: Vec::new(),
            config,
            keys: Vec::new(),
            key_problems: Vec::new(),
            login_problem: None,
            reload_problem: None,
            audio: None,
            mode: Need::Nothing,
            voice_needed_at: now,
            preview_until: None,
            audio_error: String::new(),
            audio_since: now,
            starts: 0,
            title: String::new(),
            status: String::new(),
        };
        controller.apply_config();
        controller
    }

    /// Starts everything that depends on the configuration.
    fn apply_config(&mut self) {
        self.audio = None;
        self.controls = Arc::new(Controls::new(&self.config));
        let switch = |on| Switch {
            held: false,
            latched: on,
        };
        self.switches = self
            .config
            .effects
            .iter()
            .map(|e| switch(e.start_on))
            .collect();
        self.register_keys();
        self.login_problem = self
            .system
            .start_at_login(self.config.app.start_at_login)
            .err();
        self.mode = Need::Nothing;
        self.preview_until = None;
        self.audio_error = self
            .system
            .check_audio(&self.config)
            .err()
            .unwrap_or_default();
        self.update_audio();
        self.build_menu();
    }

    fn register_keys(&mut self) {
        for (key, _) in self.keys.drain(..) {
            self.system.unregister_key(key);
        }
        self.key_problems.clear();
        let effects = self.config.effects.iter().enumerate();
        let sounds = self.config.sounds.iter().enumerate();
        let keys = effects
            .map(|(i, e)| (Target::Effect(i), &e.name, &e.key))
            .chain(sounds.map(|(i, s)| (Target::Sound(i), &s.name, &s.key)));
        for (target, name, key) in keys {
            let Some(key) = key else { continue };
            match self.system.register_key(key.hotkey) {
                Ok(()) => self.keys.push((key.hotkey, target)),
                Err(e) => self
                    .key_problems
                    .push(format!("The key {} does not work ({name}): {e}", key.text)),
            }
        }
    }

    fn need(&self) -> Need {
        // An old macOS cannot tell who listens, so there the microphone stays open.
        let output = &self.config.audio.output;
        let recorded = self.system.is_recorded(output).unwrap_or(true);
        if recorded || self.controls.monitor_voice.load(Relaxed) {
            Need::Voice
        } else if self.preview_until.is_some_and(|t| self.system.now() < t) {
            Need::Sounds
        } else {
            Need::Nothing
        }
    }

    /// Opens or closes the devices when the need changes, and tries again after an error.
    fn update_audio(&mut self) {
        let now = self.system.now();
        let mut need = self.need();
        if need == Need::Voice {
            self.voice_needed_at = now;
        } else if self.mode == Need::Voice && now - self.voice_needed_at < MIC_GRACE {
            need = Need::Voice;
        }
        let changed = need != self.mode;
        let retry = self.audio.is_none() && now - self.audio_since > RETRY;
        if !changed && !retry {
            return;
        }
        self.mode = need;
        self.audio_since = now;
        // Drop the streams: this turns off the microphone indicator of macOS.
        self.audio = None;
        if need == Need::Nothing {
            self.audio_error = self
                .system
                .check_audio(&self.config)
                .err()
                .unwrap_or_default();
        } else {
            self.start_audio();
        }
        if changed || self.audio.is_some() {
            self.build_menu();
        }
    }

    fn start_audio(&mut self) {
        self.starts += 1;
        self.controls.mic_alive.store(false, Relaxed);
        let with_mic = self.mode == Need::Voice;
        let controls = self.controls.clone();
        match self
            .system
            .start_audio(&self.config, controls, with_mic, self.starts)
        {
            Ok(running) => {
                self.audio = Some(running);
                self.audio_error.clear();
            }
            Err(e) => self.audio_error = e,
        }
    }

    pub fn on_audio_failed(&mut self, start: u32, error: String) {
        if start == self.starts && self.audio.is_some() {
            self.audio = None;
            self.audio_error = error;
            self.audio_since = self.system.now();
            self.refresh();
        }
    }

    /// Must run several times per second.
    pub fn tick(&mut self) {
        self.update_audio();
        self.refresh();
    }

    pub fn on_key(&mut self, id: u32, pressed: bool) {
        let target = self.keys.iter().find(|(key, _)| key.id() == id);
        match target.map(|(_, target)| *target) {
            Some(Target::Effect(i)) => {
                self.switches[i].held = pressed;
                self.refresh();
            }
            Some(Target::Sound(i)) if pressed => self.play(i),
            _ => {}
        }
    }

    fn play(&mut self, sound: usize) {
        if self.mode != Need::Voice {
            self.preview_until = Some(self.system.now() + PREVIEW);
            self.update_audio();
        }
        self.controls.sounds[sound].fetch_add(1, Relaxed);
    }

    /// Returns true when the user quits.
    pub fn on_menu(&mut self, id: &str) -> bool {
        let toggle = |flag: &AtomicBool| {
            flag.fetch_xor(true, Relaxed);
        };
        let (action, index) = match id.split_once(':') {
            Some((action, index)) => (action, index.parse().unwrap_or(usize::MAX)),
            None => (id, usize::MAX),
        };
        match action {
            "effect" => {
                if let Some(switch) = self.switches.get_mut(index) {
                    switch.latched = !switch.latched;
                }
            }
            "sound" if index < self.config.sounds.len() => self.play(index),
            "clear" => self.switches.fill(Switch::default()),
            "stop" => {
                self.controls.stops.fetch_add(1, Relaxed);
            }
            "monitor_voice" => {
                toggle(&self.controls.monitor_voice);
                self.update_audio();
            }
            "monitor_sounds" => toggle(&self.controls.monitor_sounds),
            "open" => {
                if let Err(e) = self.system.open_editor(&self.path) {
                    self.reload_problem = Some(format!("The editor did not open: {e}"));
                    self.build_menu();
                }
            }
            "reload" => self.reload(),
            "quit" => {
                self.stop();
                return true;
            }
            _ => {}
        }
        self.refresh();
        false
    }

    /// Closes the devices. The exit of the event loop does not run destructors.
    pub fn stop(&mut self) {
        self.audio = None;
    }

    /// If the new file has a mistake, the old configuration stays active.
    fn reload(&mut self) {
        match Config::load(&self.path) {
            Ok(config) => {
                self.config = config;
                self.reload_problem = None;
                self.apply_config();
            }
            Err(e) => {
                self.reload_problem = Some(format!("Configuration not loaded: {e}"));
                self.build_menu();
            }
        }
    }

    fn status_text(&self) -> String {
        let mic_silent = !self.controls.mic_alive.load(Relaxed)
            && self.system.now() - self.audio_since > SILENT_MIC;
        match &self.audio {
            None if !self.audio_error.is_empty() => format!("⚠ {}", self.audio_error),
            None => format!(
                "Microphone off: no application uses {}",
                self.config.audio.output
            ),
            Some(_) if self.mode == Need::Sounds => "Microphone off: playing a sound".into(),
            Some(_) if mic_silent => {
                "⚠ No sound from the microphone: allow it in System Settings > Privacy".into()
            }
            Some(audio) => format!("{} → {}", audio.input, audio.output),
        }
    }

    /// Sends the switches to the audio thread and updates the icon and the menu.
    fn refresh(&mut self) {
        let mut names = Vec::new();
        for (i, switch) in self.switches.iter().enumerate() {
            let on = switch.held || switch.latched;
            self.controls.effects[i].store(on, Relaxed);
            self.system.set_effect_checked(i, on);
            if on {
                names.push(self.config.effects[i].name.as_str());
            }
        }
        let mut title = names.join(" + ");
        let status = self.status_text();
        if status.starts_with('⚠') {
            title = format!("⚠ {title}");
        }
        if title != self.title {
            self.system.set_title(&title);
            self.title = title;
        }
        if status != self.status {
            println!("{status}");
            self.system.set_status(&status);
            self.status = status;
        }
    }

    fn build_menu(&mut self) {
        let items = self.menu();
        self.system.set_menu(&items);
        self.refresh();
    }

    fn menu(&self) -> Vec<Item> {
        let action = |id: &str, text: &str| Item::Action {
            id: id.into(),
            text: text.into(),
        };
        let check = |id: &str, text: &str, on: &AtomicBool| Item::Check {
            id: id.into(),
            text: text.into(),
            on: on.load(Relaxed),
        };
        let label = |name: &str, key: &Option<Key>| match key {
            Some(key) => format!("{name}    {}", key.text),
            None => name.to_string(),
        };

        let mut items = vec![Item::Status(self.status_text())];
        let problems = self
            .reload_problem
            .iter()
            .chain(&self.login_problem)
            .chain(&self.key_problems)
            .chain(self.audio.iter().flat_map(|a| &a.warnings));
        for line in problems.flat_map(|p| p.lines()) {
            if !line.trim().is_empty() {
                items.push(Item::Info(format!("⚠ {line}")));
            }
        }
        items.push(Item::Line);
        items.push(Item::Info(
            "Effects (hold the key, or click to keep on)".into(),
        ));
        for (i, effect) in self.config.effects.iter().enumerate() {
            items.push(Item::Effect {
                id: format!("effect:{i}"),
                text: label(&effect.name, &effect.key),
            });
        }
        let sounds = self.config.sounds.iter().enumerate();
        let sounds = sounds.map(|(i, s)| action(&format!("sound:{i}"), &label(&s.name, &s.key)));
        items.extend([
            action("clear", "Clear all effects"),
            Item::Line,
            Item::Submenu {
                text: "Sound effects".into(),
                items: sounds.collect(),
            },
            action("stop", "Stop all sounds"),
            Item::Line,
            check(
                "monitor_voice",
                "Hear my voice",
                &self.controls.monitor_voice,
            ),
            check(
                "monitor_sounds",
                "Hear sound effects",
                &self.controls.monitor_sounds,
            ),
            Item::Line,
            action("open", "Open configuration"),
            action("reload", "Reload configuration"),
            Item::Line,
            action("quit", "Quit Vocodeur"),
        ]);
        items
    }
}

#[cfg(test)]
mod tests;
