//! The menu bar application: icon, menu and global keyboard shortcuts.

use crate::{
    audio::{self, Running},
    config::{Config, Key},
    engine::Controls,
    login, usage,
};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use std::{
    path::PathBuf,
    process::Command,
    sync::{Arc, atomic::Ordering::Relaxed},
    time::{Duration, Instant},
};
use tao::{
    event::{Event, StartCause},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    platform::macos::{ActivationPolicy, EventLoopExtMacOS},
};
use tray_icon::{
    Icon, TrayIcon, TrayIconBuilder,
    menu::{CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu},
};

const TICK: Duration = Duration::from_millis(250);
const RETRY: Duration = Duration::from_secs(2);
/// Applications close and open the microphone again when they change a setting.
const MIC_GRACE: Duration = Duration::from_secs(2);
/// Time that the output stays open after a sound effect outside a meeting.
const PREVIEW: Duration = Duration::from_secs(30);
const SILENT_MIC: Duration = Duration::from_secs(4);

enum UserEvent {
    Key(GlobalHotKeyEvent),
    Menu(MenuEvent),
    /// A stream stopped. The number identifies the audio start that it belongs to.
    AudioFailed(u32, String),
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
#[derive(Clone, Copy, PartialEq)]
enum Need {
    Nothing,
    /// The user plays a sound effect and no application listens.
    Sounds,
    /// An application records the virtual microphone, or the user listens to their voice.
    Voice,
}

pub fn run(path: PathBuf) -> Result<(), String> {
    let config = Config::load(&path)?;
    let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    event_loop.set_activation_policy(ActivationPolicy::Accessory);

    let proxy = event_loop.create_proxy();
    GlobalHotKeyEvent::set_event_handler(Some(move |e| {
        let _ = proxy.send_event(UserEvent::Key(e));
    }));
    let proxy = event_loop.create_proxy();
    MenuEvent::set_event_handler(Some(Arc::new(move |e| {
        let _ = proxy.send_event(UserEvent::Menu(e));
    })));

    let hotkeys = GlobalHotKeyManager::new().map_err(|e| e.to_string())?;
    let mut app = App::new(path, config, hotkeys, event_loop.create_proxy());

    event_loop.run(move |event, _, flow| {
        match event {
            Event::NewEvents(StartCause::Init) => {
                if let Err(e) = app.show() {
                    eprintln!("The menu bar icon failed: {e}");
                    *flow = ControlFlow::Exit;
                    return;
                }
            }
            Event::NewEvents(_) => app.tick(),
            Event::UserEvent(UserEvent::Key(e)) => app.on_key(e),
            Event::UserEvent(UserEvent::Menu(e)) => {
                if app.on_menu(e.id().as_ref()) {
                    // Exit skips destructors, so stop the audio here.
                    app.audio = None;
                    *flow = ControlFlow::Exit;
                    return;
                }
            }
            Event::UserEvent(UserEvent::AudioFailed(start, e)) => app.on_audio_failed(start, e),
            _ => {}
        }
        *flow = ControlFlow::WaitUntil(Instant::now() + TICK);
    })
}

struct App {
    path: PathBuf,
    config: Config,
    controls: Arc<Controls>,
    switches: Vec<Switch>,
    hotkeys: GlobalHotKeyManager,
    registered: Vec<(HotKey, Target)>,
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
    proxy: EventLoopProxy<UserEvent>,
    tray: Option<TrayIcon>,
    view: View,
}

/// Menu items that change while the program runs.
#[derive(Default)]
struct View {
    status: Option<MenuItem>,
    effects: Vec<CheckMenuItem>,
    title: String,
    status_text: String,
}

impl App {
    fn new(
        path: PathBuf,
        config: Config,
        hotkeys: GlobalHotKeyManager,
        proxy: EventLoopProxy<UserEvent>,
    ) -> Self {
        Self {
            path,
            controls: Arc::new(Controls::new(&config)),
            switches: Vec::new(),
            config,
            hotkeys,
            registered: Vec::new(),
            key_problems: Vec::new(),
            login_problem: None,
            reload_problem: None,
            audio: None,
            mode: Need::Nothing,
            voice_needed_at: Instant::now(),
            preview_until: None,
            audio_error: String::new(),
            audio_since: Instant::now(),
            starts: 0,
            proxy,
            tray: None,
            view: View::default(),
        }
    }

    fn show(&mut self) -> Result<(), String> {
        let icon =
            Icon::from_rgba(icon_pixels(), ICON_SIZE, ICON_SIZE).map_err(|e| e.to_string())?;
        self.tray = Some(
            TrayIconBuilder::new()
                .with_icon_templated(icon)
                .with_tooltip("Vocodeur")
                .build()
                .map_err(|e| e.to_string())?,
        );
        self.apply_config();
        Ok(())
    }

    /// Starts everything that depends on the configuration.
    fn apply_config(&mut self) {
        self.audio = None;
        self.controls = Arc::new(Controls::new(&self.config));
        self.switches = self
            .config
            .effects
            .iter()
            .map(|e| Switch {
                held: false,
                latched: e.start_on,
            })
            .collect();
        self.register_keys();
        self.login_problem = login::apply(self.config.app.start_at_login).err();
        if let Some(e) = &self.login_problem {
            eprintln!("{e}");
        }
        self.mode = Need::Nothing;
        self.preview_until = None;
        self.audio_error.clear();
        self.update_audio();
        self.build_menu();
    }

    fn register_keys(&mut self) {
        for (hotkey, _) in self.registered.drain(..) {
            let _ = self.hotkeys.unregister(hotkey);
        }
        self.key_problems.clear();
        let effects = self.config.effects.iter().enumerate();
        let sounds = self.config.sounds.iter().enumerate();
        let keys = effects
            .map(|(i, e)| (Target::Effect(i), &e.name, &e.key))
            .chain(sounds.map(|(i, s)| (Target::Sound(i), &s.name, &s.key)));
        for (target, name, key) in keys {
            let Some(key) = key else { continue };
            match self.hotkeys.register(key.hotkey) {
                Ok(()) => self.registered.push((key.hotkey, target)),
                Err(e) => {
                    eprintln!("{name}: {e}");
                    self.key_problems
                        .push(format!("Another application uses {} ({name})", key.text));
                }
            }
        }
    }

    fn need(&self) -> Need {
        // An old macOS cannot tell who listens, so there the microphone stays open.
        let recorded = usage::is_recorded(&self.config.audio.output).unwrap_or(true);
        if recorded || self.controls.monitor_voice.load(Relaxed) {
            Need::Voice
        } else if self.preview_until.is_some_and(|t| Instant::now() < t) {
            Need::Sounds
        } else {
            Need::Nothing
        }
    }

    /// Opens or closes the devices when the need changes, and tries again after an error.
    fn update_audio(&mut self) {
        let mut need = self.need();
        if need == Need::Voice {
            self.voice_needed_at = Instant::now();
        } else if self.mode == Need::Voice && self.voice_needed_at.elapsed() < MIC_GRACE {
            need = Need::Voice;
        }
        let changed = need != self.mode;
        if !changed && self.audio.is_some() {
            return;
        }
        let retry = self.audio_since.elapsed() > RETRY;
        self.mode = need;
        if need != Need::Nothing {
            if changed || retry {
                self.start_audio();
                self.build_menu();
            }
        } else if changed || retry {
            // Drop the streams: this turns off the microphone indicator of macOS.
            self.audio = None;
            self.audio_since = Instant::now();
            self.audio_error = audio::check(&self.config).err().unwrap_or_default();
            if changed {
                self.build_menu();
            }
        }
    }

    fn start_audio(&mut self) {
        self.audio = None;
        self.starts += 1;
        self.audio_since = Instant::now();
        self.controls.mic_alive.store(false, Relaxed);
        let (proxy, start) = (self.proxy.clone(), self.starts);
        let failed = move |e: String| {
            let _ = proxy.send_event(UserEvent::AudioFailed(start, e));
        };
        match audio::start(
            &self.config,
            self.controls.clone(),
            self.mode == Need::Voice,
            failed,
        ) {
            Ok(running) => {
                running.warnings.iter().for_each(|w| eprintln!("{w}"));
                self.audio = Some(running);
                self.audio_error.clear();
            }
            Err(e) => {
                if e != self.audio_error {
                    eprintln!("{e}");
                }
                self.audio_error = e;
            }
        }
    }

    fn on_audio_failed(&mut self, start: u32, error: String) {
        if start == self.starts && self.audio.is_some() {
            eprintln!("{error}");
            self.audio = None;
            self.audio_error = error;
            self.audio_since = Instant::now();
            self.refresh();
        }
    }

    fn tick(&mut self) {
        self.update_audio();
        self.refresh();
    }

    fn on_key(&mut self, event: GlobalHotKeyEvent) {
        let Some((_, target)) = self.registered.iter().find(|(k, _)| k.id() == event.id()) else {
            return;
        };
        let pressed = event.state() == HotKeyState::Pressed;
        match *target {
            Target::Effect(i) => {
                self.switches[i].held = pressed;
                self.refresh();
            }
            Target::Sound(i) if pressed => self.play(i),
            Target::Sound(_) => {}
        }
    }

    fn play(&mut self, sound: usize) {
        if self.mode != Need::Voice {
            self.preview_until = Some(Instant::now() + PREVIEW);
            self.update_audio();
        }
        self.controls.sounds[sound].fetch_add(1, Relaxed);
    }

    /// Returns true when the user quits.
    fn on_menu(&mut self, id: &str) -> bool {
        let toggle = |flag: &std::sync::atomic::AtomicBool| {
            flag.fetch_xor(true, Relaxed);
        };
        match id.split_once(':') {
            Some(("effect", i)) => {
                if let Some(switch) = i.parse().ok().and_then(|i: usize| self.switches.get_mut(i)) {
                    switch.latched = !switch.latched;
                }
            }
            Some(("sound", i)) => {
                if let Some(i) = i.parse().ok().filter(|i| *i < self.config.sounds.len()) {
                    self.play(i);
                }
            }
            _ => match id {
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
                    // -t opens the default text editor, even if no application owns .toml.
                    if let Err(e) = Command::new("open").arg("-t").arg(&self.path).spawn() {
                        eprintln!("open: {e}");
                    }
                }
                "reload" => self.reload(),
                "quit" => return true,
                _ => {}
            },
        }
        self.refresh();
        false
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
                eprintln!("{e}");
                self.reload_problem = Some(format!("Configuration not loaded: {e}"));
                self.build_menu();
            }
        }
    }

    fn status(&self) -> String {
        match &self.audio {
            None if !self.audio_error.is_empty() => format!("⚠ {}", self.audio_error),
            None => format!(
                "Microphone off: no application uses {}",
                self.config.audio.output
            ),
            Some(_) if self.mode == Need::Sounds => "Microphone off: playing a sound".into(),
            Some(_)
                if !self.controls.mic_alive.load(Relaxed)
                    && self.audio_since.elapsed() > SILENT_MIC =>
            {
                "⚠ No sound from the microphone: allow it in System Settings > Privacy".into()
            }
            Some(audio) => format!("{} → {}", audio.input, audio.output),
        }
    }

    /// Sends the switches to the audio thread and updates the icon and the menu.
    fn refresh(&mut self) {
        let mut names = Vec::new();
        for (i, switch) in self.switches.iter().enumerate() {
            let active = switch.held || switch.latched;
            self.controls.effects[i].store(active, Relaxed);
            if active {
                names.push(self.config.effects[i].name.as_str());
            }
            if let Some(item) = self.view.effects.get(i) {
                item.set_checked(active);
            }
        }
        let mut title = names.join(" + ");
        let status = self.status();
        if status.starts_with('⚠') {
            title = format!("⚠ {title}");
        }
        if title != self.view.title {
            if let Some(tray) = &self.tray {
                tray.set_title(Some(&title));
            }
            self.view.title = title;
        }
        if status != self.view.status_text {
            println!("{status}");
            if let Some(item) = &self.view.status {
                item.set_text(menu_text(&status));
            }
            self.view.status_text = status;
        }
    }

    fn build_menu(&mut self) {
        match self.try_build_menu() {
            Ok(menu) => {
                if let Some(tray) = &self.tray {
                    tray.set_menu(Some(Box::new(menu)));
                }
            }
            Err(e) => eprintln!("The menu failed: {e}"),
        }
        self.refresh();
    }

    fn try_build_menu(&mut self) -> Result<Menu, tray_icon::menu::Error> {
        let info = |text: &str| MenuItem::new(menu_text(text), false, None);
        let action = |id: &str, text: &str| MenuItem::with_id(id, menu_text(text), true, None);
        let label = |name: &str, key: &Option<Key>| match key {
            Some(key) => menu_text(&format!("{name}    {}", key.text)),
            None => menu_text(name),
        };
        let line = PredefinedMenuItem::separator;

        let menu = Menu::new();
        let status = info(&self.status());
        menu.append(&status)?;
        let audio_warnings = self.audio.iter().flat_map(|a| &a.warnings);
        for problem in self
            .reload_problem
            .iter()
            .chain(&self.login_problem)
            .chain(&self.key_problems)
            .chain(audio_warnings)
        {
            for part in problem.lines().filter(|l| !l.trim().is_empty()) {
                menu.append(&info(&format!("⚠ {part}")))?;
            }
        }

        menu.append_items(&[
            &line(),
            &info("Effects (hold the key, or click to keep on)"),
        ])?;
        let effects: Vec<_> = self
            .config
            .effects
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let text = label(&e.name, &e.key);
                CheckMenuItem::with_id(format!("effect:{i}"), text, true, false, None)
            })
            .collect();
        for item in &effects {
            menu.append(item as &dyn IsMenuItem)?;
        }
        menu.append(&action("clear", "Clear all effects"))?;

        let sounds = Submenu::new("Sound effects", true);
        for (i, sound) in self.config.sounds.iter().enumerate() {
            sounds.append(&MenuItem::with_id(
                format!("sound:{i}"),
                label(&sound.name, &sound.key),
                true,
                None,
            ))?;
        }
        menu.append_items(&[
            &line(),
            &sounds,
            &action("stop", "Stop all sounds"),
            &line(),
        ])?;

        let check =
            |id: &str, text: &str, on: bool| CheckMenuItem::with_id(id, text, true, on, None);
        menu.append_items(&[
            &check(
                "monitor_voice",
                "Hear my voice",
                self.controls.monitor_voice.load(Relaxed),
            ),
            &check(
                "monitor_sounds",
                "Hear sound effects",
                self.controls.monitor_sounds.load(Relaxed),
            ),
            &line(),
            &action("open", "Open configuration"),
            &action("reload", "Reload configuration"),
            &line(),
            &action("quit", "Quit Vocodeur"),
        ])?;

        self.view.status = Some(status);
        self.view.effects = effects;
        self.view.status_text.clear();
        Ok(menu)
    }
}

/// In a menu, "&" marks a shortcut letter, so a real one must be written twice.
fn menu_text(text: &str) -> String {
    text.replace('&', "&&")
}

const ICON_SIZE: u32 = 36;

/// Draws a sound wave: seven vertical bars with round ends. macOS colors it.
fn icon_pixels() -> Vec<u8> {
    const HEIGHTS: [f32; 7] = [6.0, 14.0, 24.0, 32.0, 20.0, 28.0, 10.0];
    let size = ICON_SIZE as usize;
    let mut pixels = vec![0; size * size * 4];
    for y in 0..size {
        for x in 0..size {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let coverage = HEIGHTS
                .iter()
                .enumerate()
                .map(|(i, height)| {
                    let dx = px - (3.0 + i as f32 * 5.0);
                    let dy = ((py - 18.0).abs() - (height / 2.0 - 1.5)).max(0.0);
                    (2.0 - dx.hypot(dy)).clamp(0.0, 1.0)
                })
                .fold(0.0, f32::max);
            pixels[(y * size + x) * 4 + 3] = (coverage * 255.0) as u8;
        }
    }
    pixels
}
