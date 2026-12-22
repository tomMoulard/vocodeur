use super::*;
use std::fs;

const CONFIG: &str = r#"
    [audio]
    output = "Virtual"
    [monitor]
    sounds = true
    [[effect]]
    name = "Robot"
    key = "ctrl+alt+1"
    chain = [{ type = "robot" }]
    [[effect]]
    name = "Hall"
    key = "ctrl+alt+2"
    chain = [{ type = "reverb" }]
    [[effect]]
    name = "Echo"
    start_on = true
    chain = [{ type = "echo" }]
    [[sound]]
    name = "Ding"
    key = "ctrl+alt+3"
    builtin = "ding"
"#;

/// A Mac where the test decides what happens. It records what the controller did.
struct Fake {
    now: Instant,
    recorded: Option<bool>,
    device_error: Option<String>,
    start_error: Option<String>,
    warnings: Vec<String>,
    taken_key: Option<HotKey>,
    login_error: Option<String>,
    editor_error: Option<String>,
    /// `with_mic` of each audio start.
    starts: Vec<bool>,
    keys: Vec<HotKey>,
    menu: Vec<Item>,
    status: String,
    title: String,
    checked: Vec<bool>,
}

impl System for Fake {
    fn now(&self) -> Instant {
        self.now
    }
    fn is_recorded(&self, device: &str) -> Option<bool> {
        assert_eq!(device, "Virtual");
        self.recorded
    }
    fn check_audio(&self, _: &Config) -> Result<(), String> {
        self.device_error.clone().map_or(Ok(()), Err)
    }
    fn start_audio(
        &mut self,
        _: &Config,
        _: Arc<Controls>,
        with_mic: bool,
        start: u32,
    ) -> Result<Running, String> {
        self.starts.push(with_mic);
        assert_eq!(start as usize, self.starts.len());
        match &self.start_error {
            Some(e) => Err(e.clone()),
            None => Ok(Running::without_streams(self.warnings.clone())),
        }
    }
    fn register_key(&mut self, key: HotKey) -> Result<(), String> {
        if self.taken_key == Some(key) {
            return Err("already used".into());
        }
        self.keys.push(key);
        Ok(())
    }
    fn unregister_key(&mut self, key: HotKey) {
        self.keys.retain(|k| *k != key);
    }
    fn start_at_login(&self, _: bool) -> Result<(), String> {
        self.login_error.clone().map_or(Ok(()), Err)
    }
    fn open_editor(&self, _: &Path) -> Result<(), String> {
        self.editor_error.clone().map_or(Ok(()), Err)
    }
    fn set_menu(&mut self, items: &[Item]) {
        self.menu = items.to_vec();
        self.checked.clear();
    }
    fn set_status(&mut self, text: &str) {
        self.status = text.into();
    }
    fn set_title(&mut self, text: &str) {
        self.title = text.into();
    }
    fn set_effect_checked(&mut self, effect: usize, on: bool) {
        self.checked
            .resize(self.checked.len().max(effect + 1), false);
        self.checked[effect] = on;
    }
}

fn fake() -> Fake {
    Fake {
        now: Instant::now(),
        recorded: Some(false),
        device_error: None,
        start_error: None,
        warnings: Vec::new(),
        taken_key: None,
        login_error: None,
        editor_error: None,
        starts: Vec::new(),
        keys: Vec::new(),
        menu: Vec::new(),
        status: String::new(),
        title: String::new(),
        checked: Vec::new(),
    }
}

fn controller(system: Fake) -> Controller<Fake> {
    let config = Config::parse(CONFIG).unwrap();
    Controller::new("/none/config.toml".into(), config, system)
}

impl Controller<Fake> {
    fn wait(&mut self, seconds: f32) {
        self.system.now += Duration::from_secs_f32(seconds);
        self.tick();
    }

    fn microphone_is_open(&self) -> bool {
        self.audio.is_some() && self.system.starts.last() == Some(&true)
    }

    fn press(&mut self, key: &str, pressed: bool) {
        let key: HotKey = key.parse().unwrap();
        self.on_key(key.id(), pressed);
    }

    fn active(&self) -> Vec<bool> {
        self.controls
            .effects
            .iter()
            .map(|e| e.load(Relaxed))
            .collect()
    }

    fn problems(&self) -> String {
        let text = |item: &Item| match item {
            Item::Info(text) if text.starts_with('⚠') => Some(text.clone()),
            _ => None,
        };
        let lines: Vec<_> = self.system.menu.iter().filter_map(text).collect();
        lines.join("\n")
    }
}

// The microphone: these rules protect the privacy of the user.

#[test]
fn microphone_stays_closed_until_an_application_listens() {
    let mut c = controller(fake());
    for _ in 0..100 {
        c.wait(1.0);
    }
    assert!(c.audio.is_none() && c.system.starts.is_empty());
    assert_eq!(
        c.system.status,
        "Microphone off: no application uses Virtual"
    );

    c.system.recorded = Some(true);
    c.wait(0.25);
    assert!(c.microphone_is_open());
    c.controls.mic_alive.store(true, Relaxed);
    c.wait(0.25);
    assert_eq!(c.system.status, "Mic → Virtual");
    c.wait(60.0);
    assert_eq!(
        c.system.starts,
        [true],
        "the audio restarted without a reason"
    );
}

#[test]
fn microphone_closes_after_the_application_stops() {
    let mut c = controller(Fake {
        recorded: Some(true),
        ..fake()
    });
    assert!(c.microphone_is_open());
    c.system.recorded = Some(false);
    c.wait(1.0);
    assert!(
        c.microphone_is_open(),
        "a short pause must not cut the voice"
    );
    c.wait(1.5);
    assert!(c.audio.is_none());
}

#[test]
fn a_short_pause_does_not_restart_the_audio() {
    let mut c = controller(Fake {
        recorded: Some(true),
        ..fake()
    });
    for recorded in [false, true, false, true] {
        c.system.recorded = Some(recorded);
        c.wait(1.5);
    }
    assert_eq!(c.system.starts, [true]);
}

#[test]
fn hear_my_voice_opens_the_microphone() {
    let mut c = controller(fake());
    c.on_menu("monitor_voice");
    assert!(c.microphone_is_open());
    c.on_menu("monitor_voice");
    c.wait(2.5);
    assert!(c.audio.is_none());
}

#[test]
fn an_old_macos_keeps_the_microphone_open() {
    let c = controller(Fake {
        recorded: None,
        ..fake()
    });
    assert!(c.microphone_is_open());
}

#[test]
fn a_sound_outside_a_meeting_does_not_open_the_microphone() {
    let mut c = controller(fake());
    c.press("ctrl+alt+3", true);
    c.press("ctrl+alt+3", false);
    assert_eq!(c.system.starts, [false]);
    assert_eq!(c.controls.sounds[0].load(Relaxed), 1);
    c.wait(0.25);
    assert_eq!(c.system.status, "Microphone off: playing a sound");
    c.wait(31.0);
    assert!(c.audio.is_none());
}

#[test]
fn a_meeting_that_starts_during_a_sound_gets_the_microphone() {
    let mut c = controller(fake());
    c.on_menu("sound:0");
    c.system.recorded = Some(true);
    c.wait(0.25);
    assert_eq!(c.system.starts, [false, true]);
    c.on_menu("sound:0");
    assert_eq!(c.system.starts, [false, true], "a sound cut the voice");
}

#[test]
fn a_silent_microphone_gives_a_warning() {
    let mut c = controller(Fake {
        recorded: Some(true),
        ..fake()
    });
    c.wait(3.0);
    assert!(!c.system.status.contains('⚠'));
    c.wait(2.0);
    assert!(c.system.status.contains("Privacy"));
    assert!(c.system.title.starts_with('⚠'));
}

// Errors and recovery.

#[test]
fn a_missing_device_gives_an_error_until_it_appears() {
    let mut c = controller(Fake {
        device_error: Some("No output".into()),
        ..fake()
    });
    assert_eq!(c.system.status, "⚠ No output");
    c.system.device_error = None;
    c.wait(1.0);
    assert_eq!(c.system.status, "⚠ No output");
    c.wait(1.5);
    assert!(c.system.status.starts_with("Microphone off"));
}

#[test]
fn a_failed_start_is_tried_again_every_two_seconds() {
    let mut c = controller(Fake {
        recorded: Some(true),
        start_error: Some("busy".into()),
        ..fake()
    });
    assert_eq!(c.system.status, "⚠ busy");
    c.wait(1.0);
    assert_eq!(c.system.starts.len(), 1);
    c.wait(1.5);
    assert_eq!(c.system.starts.len(), 2);
    c.system.start_error = None;
    c.wait(2.5);
    assert!(c.microphone_is_open());
}

#[test]
fn an_unplugged_device_restarts_but_an_old_error_does_not() {
    let mut c = controller(Fake {
        recorded: Some(true),
        ..fake()
    });
    c.on_audio_failed(1, "unplugged".into());
    assert!(c.audio.is_none());
    assert_eq!(c.system.status, "⚠ unplugged");
    c.wait(2.5);
    assert_eq!(c.system.starts.len(), 2);
    c.on_audio_failed(1, "late error of the first start".into());
    assert!(c.audio.is_some());
}

#[test]
fn the_menu_lists_all_problems() {
    let c = controller(Fake {
        recorded: Some(true),
        taken_key: Some("ctrl+alt+2".parse().unwrap()),
        login_error: Some("login failed".into()),
        warnings: vec!["first line\n\nsecond line".into()],
        ..fake()
    });
    let expected = "⚠ login failed\n\
        ⚠ The key ctrl+alt+2 does not work (Hall): already used\n\
        ⚠ first line\n⚠ second line";
    assert_eq!(c.problems(), expected);
}

// Effects.

#[test]
fn effects_are_on_while_their_keys_are_down() {
    let mut c = controller(fake());
    c.on_menu("clear");
    assert_eq!(c.system.title, "");
    c.press("ctrl+alt+2", true);
    c.press("ctrl+alt+1", true);
    assert_eq!(c.active(), [true, true, false]);
    assert_eq!(c.system.title, "Robot + Hall");
    assert_eq!(c.system.checked, [true, true, false]);
    c.press("ctrl+alt+2", false);
    assert_eq!(c.active(), [true, false, false]);
    c.press("ctrl+alt+9", true);
    assert_eq!(c.active(), [true, false, false]);
}

#[test]
fn a_click_keeps_an_effect_on_after_its_key() {
    let mut c = controller(fake());
    assert_eq!(c.active(), [false, false, true], "start_on is ignored");
    c.on_menu("effect:0");
    c.press("ctrl+alt+1", true);
    c.press("ctrl+alt+1", false);
    assert_eq!(c.active(), [true, false, true]);
    c.on_menu("effect:0");
    assert_eq!(c.active(), [false, false, true]);
    c.on_menu("clear");
    assert_eq!(c.active(), [false; 3]);
}

// Menu.

#[test]
fn the_menu_shows_effects_and_sounds_with_their_keys() {
    let c = controller(fake());
    let menu = &c.system.menu;
    assert_eq!(menu[0], Item::Status(c.system.status.clone()));
    let effect = |id: &str, text: &str| Item::Effect {
        id: id.into(),
        text: text.into(),
    };
    assert!(menu.contains(&effect("effect:0", "Robot    ctrl+alt+1")));
    assert!(menu.contains(&effect("effect:2", "Echo")));
    assert!(menu.contains(&Item::Submenu {
        text: "Sound effects".into(),
        items: vec![Item::Action {
            id: "sound:0".into(),
            text: "Ding    ctrl+alt+3".into(),
        }],
    }));
    let check = |id: &str, text: &str, on| Item::Check {
        id: id.into(),
        text: text.into(),
        on,
    };
    assert!(menu.contains(&check("monitor_voice", "Hear my voice", false)));
    assert!(menu.contains(&check("monitor_sounds", "Hear sound effects", true)));
}

#[test]
fn menu_actions_do_what_they_say() {
    let mut c = controller(fake());
    c.on_menu("stop");
    assert_eq!(c.controls.stops.load(Relaxed), 1);
    c.on_menu("monitor_sounds");
    assert!(!c.controls.monitor_sounds.load(Relaxed));
    for unknown in ["", "other", "effect:99", "effect:x", "sound:99"] {
        assert!(!c.on_menu(unknown));
    }
    assert!(!c.on_menu("open"));
    assert_eq!(c.problems(), "");
    c.system.editor_error = Some("no editor".into());
    c.on_menu("open");
    assert!(c.problems().contains("no editor"));
}

#[test]
fn quit_closes_the_microphone() {
    let mut c = controller(Fake {
        recorded: Some(true),
        ..fake()
    });
    assert!(c.on_menu("quit"));
    assert!(c.audio.is_none());
}

#[test]
fn reload_uses_the_new_file_and_refuses_a_broken_one() {
    let path = std::env::temp_dir().join(format!("vocodeur-reload-{}.toml", std::process::id()));
    fs::write(&path, CONFIG.replace("ctrl+alt+1", "ctrl+alt+8")).unwrap();
    let mut c = controller(fake());
    c.path = path.clone();
    c.press("ctrl+alt+1", true);
    assert!(c.active()[0]);

    c.on_menu("reload");
    assert_eq!(c.active(), [false, false, true], "a held key stays stuck");
    assert_eq!(c.system.keys.len(), 3);
    c.press("ctrl+alt+8", true);
    assert!(c.active()[0]);

    fs::write(&path, "[audio]\nwrong = 1").unwrap();
    c.on_menu("reload");
    fs::remove_file(&path).unwrap();
    assert!(c.problems().contains("Configuration not loaded"));
    assert!(c.problems().contains("wrong"));
    assert!(c.active()[0], "the old configuration must stay active");
}
