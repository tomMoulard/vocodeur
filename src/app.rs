//! Connects the controller to macOS: event loop, icon, menu and global shortcuts.

use crate::{
    audio::{self, Running},
    config::Config,
    controller::{Controller, Item, System},
    engine::Controls,
    login, usage,
};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use signal_hook::{
    consts::{SIGINT, SIGTERM},
    iterator::Signals,
};
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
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

enum UserEvent {
    Key(GlobalHotKeyEvent),
    Menu(MenuEvent),
    AudioFailed(u32, String),
    /// The system or the terminal asks the program to stop.
    Terminate,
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
    let proxy = event_loop.create_proxy();
    let mut signals = Signals::new([SIGINT, SIGTERM]).map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        for _ in signals.forever() {
            let _ = proxy.send_event(UserEvent::Terminate);
        }
    });

    let hotkeys = GlobalHotKeyManager::new().map_err(|e| e.to_string())?;
    let mut start = Some((path, config, hotkeys, event_loop.create_proxy()));
    let mut controller: Option<Controller<Mac>> = None;

    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::WaitUntil(Instant::now() + TICK);
        // The icon must not exist before the event loop runs.
        if let Event::NewEvents(StartCause::Init) = event
            && let Some((path, config, hotkeys, proxy)) = start.take()
        {
            match Mac::new(hotkeys, proxy) {
                Ok(mac) => controller = Some(Controller::new(path, config, mac)),
                Err(e) => {
                    eprintln!("The menu bar icon failed: {e}");
                    *flow = ControlFlow::ExitWithCode(1);
                }
            }
            return;
        }
        let Some(controller) = &mut controller else {
            return;
        };
        match event {
            Event::NewEvents(_) => controller.tick(),
            Event::UserEvent(UserEvent::Key(e)) => {
                controller.on_key(e.id(), e.state() == HotKeyState::Pressed);
            }
            Event::UserEvent(UserEvent::Menu(e)) => {
                if controller.on_menu(e.id().as_ref()) {
                    *flow = ControlFlow::Exit;
                }
            }
            Event::UserEvent(UserEvent::AudioFailed(start, e)) => {
                controller.on_audio_failed(start, e);
            }
            Event::UserEvent(UserEvent::Terminate) => {
                controller.stop();
                *flow = ControlFlow::Exit;
            }
            _ => {}
        }
    })
}

struct Mac {
    hotkeys: GlobalHotKeyManager,
    proxy: EventLoopProxy<UserEvent>,
    tray: TrayIcon,
    /// Items of the current menu that change while the program runs.
    status: Option<MenuItem>,
    effects: Vec<CheckMenuItem>,
}

impl Mac {
    fn new(hotkeys: GlobalHotKeyManager, proxy: EventLoopProxy<UserEvent>) -> Result<Self, String> {
        let icon =
            Icon::from_rgba(icon_pixels(), ICON_SIZE, ICON_SIZE).map_err(|e| e.to_string())?;
        let tray = TrayIconBuilder::new()
            .with_icon_templated(icon)
            .with_tooltip("Vocodeur")
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            hotkeys,
            proxy,
            tray,
            status: None,
            effects: Vec::new(),
        })
    }

    fn item(&mut self, item: &Item) -> Box<dyn IsMenuItem> {
        match item {
            Item::Line => Box::new(PredefinedMenuItem::separator()),
            Item::Info(text) => Box::new(MenuItem::new(menu_text(text), false, None)),
            Item::Status(text) => {
                let item = MenuItem::new(menu_text(text), false, None);
                self.status = Some(item.clone());
                Box::new(item)
            }
            Item::Action { id, text } => {
                Box::new(MenuItem::with_id(id, menu_text(text), true, None))
            }
            Item::Effect { id, text } => {
                let item = CheckMenuItem::with_id(id, menu_text(text), true, false, None);
                self.effects.push(item.clone());
                Box::new(item)
            }
            Item::Check { id, text, on } => {
                Box::new(CheckMenuItem::with_id(id, menu_text(text), true, *on, None))
            }
            Item::Submenu { text, items } => {
                let menu = Submenu::new(menu_text(text), true);
                for item in items {
                    log_error(menu.append(self.item(item).as_ref()));
                }
                Box::new(menu)
            }
        }
    }
}

fn log_error<E: std::fmt::Display>(result: Result<(), E>) {
    if let Err(e) = result {
        eprintln!("{e}");
    }
}

impl System for Mac {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn is_recorded(&self, device: &str) -> Option<bool> {
        usage::is_recorded(device)
    }

    fn check_audio(&self, config: &Config) -> Result<(), String> {
        audio::check(&cpal::default_host(), config)
    }

    fn start_audio(
        &mut self,
        config: &Config,
        controls: Arc<Controls>,
        with_mic: bool,
        start: u32,
    ) -> Result<Running, String> {
        let proxy = self.proxy.clone();
        let failed = move |e: String| {
            let _ = proxy.send_event(UserEvent::AudioFailed(start, e));
        };
        audio::start(&cpal::default_host(), config, controls, with_mic, failed)
    }

    fn register_key(&mut self, key: HotKey) -> Result<(), String> {
        self.hotkeys.register(key).map_err(|e| e.to_string())
    }

    fn unregister_key(&mut self, key: HotKey) {
        log_error(self.hotkeys.unregister(key));
    }

    fn start_at_login(&self, enabled: bool) -> Result<(), String> {
        login::apply(enabled)
    }

    fn open_editor(&self, file: &Path) -> Result<(), String> {
        // -t opens the default text editor, even if no application owns .toml.
        let child = Command::new("open").arg("-t").arg(file).spawn();
        child.map(|_| ()).map_err(|e| e.to_string())
    }

    fn set_menu(&mut self, items: &[Item]) {
        self.effects.clear();
        let menu = Menu::new();
        for item in items {
            log_error(menu.append(self.item(item).as_ref()));
        }
        self.tray.set_menu(Some(Box::new(menu)));
    }

    fn set_status(&mut self, text: &str) {
        if let Some(item) = &self.status {
            item.set_text(menu_text(text));
        }
    }

    fn set_title(&mut self, text: &str) {
        self.tray.set_title(Some(text));
    }

    fn set_effect_checked(&mut self, effect: usize, on: bool) {
        if let Some(item) = self.effects.get(effect) {
            item.set_checked(on);
        }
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
