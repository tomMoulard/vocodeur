//! The configuration file: its structure, default values and validation.

use global_hotkey::hotkey::HotKey;
use serde::Deserialize;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    str::FromStr,
};

pub const DEFAULT: &str = include_str!("../assets/default.toml");

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub app: App,
    pub audio: Audio,
    pub monitor: Monitor,
    #[serde(rename = "effect")]
    pub effects: Vec<Effect>,
    #[serde(rename = "sound")]
    pub sounds: Vec<Sound>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct App {
    pub start_at_login: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Audio {
    pub input: String,
    pub output: String,
    pub buffer_frames: u32,
}

impl Default for Audio {
    fn default() -> Self {
        Self {
            input: "default".into(),
            output: "BlackHole 2ch".into(),
            buffer_frames: 256,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Monitor {
    pub device: String,
    pub voice: bool,
    pub sounds: bool,
    pub volume: f32,
}

impl Default for Monitor {
    fn default() -> Self {
        Self {
            device: "default".into(),
            voice: false,
            sounds: true,
            volume: 0.5,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Effect {
    pub name: String,
    pub key: Option<Key>,
    /// The effect is on when the program starts.
    #[serde(default)]
    pub start_on: bool,
    pub chain: Vec<BlockConfig>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sound {
    pub name: String,
    pub key: Option<Key>,
    /// An audio file. A relative path starts at the directory of the configuration file.
    pub file: Option<PathBuf>,
    /// A sound that the program makes itself.
    pub builtin: Option<String>,
    #[serde(default = "one")]
    pub volume: f32,
}

fn one() -> f32 {
    1.0
}

/// A keyboard shortcut, with the text from the file for display.
#[derive(Debug, Clone, Deserialize)]
#[serde(try_from = "String")]
pub struct Key {
    pub hotkey: HotKey,
    pub text: String,
}

impl TryFrom<String> for Key {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        let hotkey = HotKey::from_str(&text).map_err(|e| format!("invalid key \"{text}\": {e}"))?;
        Ok(Self { hotkey, text })
    }
}

/// Declares the parameters of a block: numbers with a default and a range, then others.
macro_rules! block_config {
    ($name:ident {
        $($field:ident = $default:literal, $low:literal ..= $high:literal;)*
        $(@ $other:ident : $type:ty = $value:expr;)*
    }) => {
        #[derive(Debug, Clone, Deserialize)]
        #[serde(default, deny_unknown_fields)]
        pub struct $name {
            $(pub $field: f32,)*
            $(pub $other: $type,)*
        }

        impl Default for $name {
            fn default() -> Self {
                Self { $($field: $default,)* $($other: $value,)* }
            }
        }

        impl $name {
            fn validate(&self) -> Result<(), String> {
                $(if !($low..=$high).contains(&self.$field) {
                    return Err(format!(
                        "{} is {}, but it must be between {} and {}",
                        stringify!($field), self.$field, $low, $high
                    ));
                })*
                Ok(())
            }
        }
    };
}

block_config!(PitchConfig {
    semitones = 0.0, -24.0 ..= 24.0;
    formant = 0.0, -12.0 ..= 12.0;
    @layers: Vec<f32> = Vec::new();
});
block_config!(AutotuneConfig {
    strength = 1.0, 0.0 ..= 1.0;
    speed_ms = 10.0, 0.0 ..= 1000.0;
    @key: PitchClass = PitchClass(0);
    @scale: Scale = Scale::Chromatic;
});
block_config!(RobotConfig {
    hz = 100.0, 40.0 ..= 500.0;
    formant = 0.0, -12.0 ..= 12.0;
});
block_config!(VocoderConfig {
    bands = 20.0, 4.0 ..= 40.0;
    noise = 0.1, 0.0 ..= 1.0;
    @notes: Vec<Note> = vec![Note(45), Note(52), Note(57), Note(61)];
});
block_config!(RingModConfig {
    hz = 60.0, 0.1 ..= 5000.0;
    mix = 1.0, 0.0 ..= 1.0;
});
block_config!(TremoloConfig {
    hz = 6.0, 0.1 ..= 200.0;
    depth = 0.7, 0.0 ..= 1.0;
});
block_config!(ChorusConfig {
    delay_ms = 18.0, 0.5 ..= 100.0;
    depth_ms = 4.0, 0.0 ..= 50.0;
    hz = 0.8, 0.01 ..= 20.0;
    feedback = 0.0, -0.95 ..= 0.95;
    mix = 0.5, 0.0 ..= 1.0;
});
block_config!(EchoConfig {
    delay_ms = 280.0, 1.0 ..= 3000.0;
    feedback = 0.4, 0.0 ..= 0.95;
    mix = 0.5, 0.0 ..= 1.0;
});
block_config!(ReverbConfig {
    size = 0.6, 0.0 ..= 1.0;
    damp = 0.4, 0.0 ..= 1.0;
    mix = 0.35, 0.0 ..= 1.0;
});
block_config!(DistortionConfig {
    drive_db = 18.0, 0.0 ..= 60.0;
    mix = 1.0, 0.0 ..= 1.0;
});
block_config!(NormalizeConfig {
    target_db = -18.0, -40.0 ..= -6.0;
    max_gain_db = 24.0, 0.0 ..= 40.0;
    gate_db = -50.0, -90.0 ..= -20.0;
    speed_ms = 200.0, 10.0 ..= 5000.0;
});
block_config!(GainConfig {
    db = 0.0, -60.0 ..= 30.0;
});
block_config!(FilterConfig {
    hz = 1000.0, 20.0 ..= 20000.0;
});

macro_rules! block_types {
    ($($variant:ident($config:ident) = $name:literal,)*) => {
        #[derive(Debug, Clone, Deserialize)]
        #[serde(tag = "type")]
        pub enum BlockConfig {
            $(#[serde(rename = $name)] $variant($config),)*
        }

        impl BlockConfig {
            #[cfg(test)]
            pub const TYPES: &[&str] = &[$($name),*];

            fn validate(&self) -> Result<(), String> {
                match self {
                    $(Self::$variant(c) => c.validate().map_err(|e| format!("{}: {e}", $name)),)*
                }
            }
        }
    };
}

block_types! {
    Pitch(PitchConfig) = "pitch",
    Autotune(AutotuneConfig) = "autotune",
    Robot(RobotConfig) = "robot",
    Vocoder(VocoderConfig) = "vocoder",
    RingMod(RingModConfig) = "ring_mod",
    Tremolo(TremoloConfig) = "tremolo",
    Chorus(ChorusConfig) = "chorus",
    Echo(EchoConfig) = "echo",
    Reverb(ReverbConfig) = "reverb",
    Distortion(DistortionConfig) = "distortion",
    Normalize(NormalizeConfig) = "normalize",
    Gain(GainConfig) = "gain",
    Highpass(FilterConfig) = "highpass",
    Lowpass(FilterConfig) = "lowpass",
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scale {
    Chromatic,
    Major,
    Minor,
    Pentatonic,
}

impl Scale {
    /// Which of the 12 semitones (C = 0) belong to this scale in this key.
    pub fn notes(self, key: PitchClass) -> [bool; 12] {
        let steps: &[u8] = match self {
            Scale::Chromatic => &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
            Scale::Major => &[0, 2, 4, 5, 7, 9, 11],
            Scale::Minor => &[0, 2, 3, 5, 7, 8, 10],
            Scale::Pentatonic => &[0, 2, 4, 7, 9],
        };
        let mut notes = [false; 12];
        for step in steps {
            notes[((key.0 + step) % 12) as usize] = true;
        }
        notes
    }
}

/// A note name without an octave, for example "F#".
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(try_from = "String")]
pub struct PitchClass(u8);

/// A note with an octave, for example "A2", as a MIDI number.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(try_from = "String")]
pub struct Note(i32);

impl Note {
    pub fn hz(self) -> f32 {
        440.0 * 2f32.powf((self.0 - 69) as f32 / 12.0)
    }
}

/// Returns the semitone above C and the text after the note name.
fn parse_note_name(text: &str) -> Option<(i32, &str)> {
    let base = match text.chars().next()?.to_ascii_uppercase() {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let rest = &text[1..];
    Some(if let Some(rest) = rest.strip_prefix('#') {
        (base + 1, rest)
    } else if let Some(rest) = rest.strip_prefix('b') {
        (base - 1, rest)
    } else {
        (base, rest)
    })
}

impl FromStr for PitchClass {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        match parse_note_name(text) {
            Some((semitone, "")) => Ok(Self(semitone.rem_euclid(12) as u8)),
            _ => Err(format!("invalid key \"{text}\", write for example \"F#\"")),
        }
    }
}

impl FromStr for Note {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        parse_note_name(text)
            .and_then(|(semitone, octave)| Some((semitone, octave.parse::<i32>().ok()?)))
            .filter(|(_, octave)| (0..=7).contains(octave))
            .map(|(semitone, octave)| Self((octave + 1) * 12 + semitone))
            .ok_or_else(|| format!("invalid note \"{text}\", write for example \"A2\""))
    }
}

macro_rules! try_from_string {
    ($($type:ident),*) => {$(
        impl TryFrom<String> for $type {
            type Error = String;
            fn try_from(text: String) -> Result<Self, String> {
                text.parse()
            }
        }
    )*};
}
try_from_string!(PitchClass, Note);

impl Config {
    pub fn default_path() -> Result<PathBuf, String> {
        let home = std::env::var_os("HOME").ok_or("the HOME variable is not set")?;
        Ok(PathBuf::from(home).join(".config/vocodeur/config.toml"))
    }

    /// Reads the file. If it does not exist, creates it with the default content.
    pub fn load(path: &Path) -> Result<Self, String> {
        let context = |e: std::io::Error| format!("{}: {e}", path.display());
        if !path.exists() {
            if let Some(directory) = path.parent() {
                fs::create_dir_all(directory).map_err(context)?;
            }
            fs::write(path, DEFAULT).map_err(context)?;
        }
        let text = fs::read_to_string(path).map_err(context)?;
        let mut config = Self::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let directory = path.parent().unwrap_or(Path::new("."));
        for sound in &mut config.sounds {
            if let Some(file) = &mut sound.file {
                *file = directory.join(&*file);
            }
        }
        Ok(config)
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let config: Self = toml::from_str(text).map_err(|e| e.to_string())?;
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<(), String> {
        if !(32..=4096).contains(&self.audio.buffer_frames) {
            return Err("audio.buffer_frames must be between 32 and 4096".into());
        }
        if !(0.0..=2.0).contains(&self.monitor.volume) {
            return Err("monitor.volume must be between 0 and 2".into());
        }
        for effect in &self.effects {
            let context = |e| format!("effect \"{}\": {e}", effect.name);
            if effect.chain.is_empty() {
                return Err(context("the chain is empty".into()));
            }
            for block in &effect.chain {
                block.validate().map_err(context)?;
                if let BlockConfig::Pitch(c) = block
                    && (c.layers.len() > 4 || c.layers.iter().any(|s| s.abs() > 24.0))
                {
                    return Err(context(
                        "pitch: layers accepts 4 values at most, between -24 and 24".into(),
                    ));
                }
                if let BlockConfig::Vocoder(c) = block
                    && c.notes.len() > 8
                {
                    return Err(context("vocoder: notes accepts 8 values at most".into()));
                }
            }
        }
        for sound in &self.sounds {
            if sound.file.is_some() == sound.builtin.is_some() {
                return Err(format!(
                    "sound \"{}\": write either file or builtin",
                    sound.name
                ));
            }
            if !(0.0..=4.0).contains(&sound.volume) {
                return Err(format!(
                    "sound \"{}\": volume must be between 0 and 4",
                    sound.name
                ));
            }
        }
        let mut used = HashMap::new();
        for (name, key) in self.keys() {
            if let Some(other) = used.insert(key.hotkey.id(), name) {
                return Err(format!(
                    "\"{other}\" and \"{name}\" use the same key {}",
                    key.text
                ));
            }
        }
        Ok(())
    }

    /// All the shortcuts, with the name of their effect or sound.
    pub fn keys(&self) -> impl Iterator<Item = (&str, &Key)> {
        let effects = self.effects.iter().map(|e| (e.name.as_str(), &e.key));
        let sounds = self.sounds.iter().map(|s| (s.name.as_str(), &s.key));
        effects
            .chain(sounds)
            .filter_map(|(name, key)| Some((name, key.as_ref()?)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(text: &str) -> String {
        Config::parse(text).unwrap_err()
    }

    #[test]
    fn default_file_is_valid_and_has_every_requested_effect() {
        let config = Config::parse(DEFAULT).unwrap();
        for name in [
            "Autotune",
            "Chipmunk",
            "Demonic",
            "Monster",
            "Alien",
            "Ghost",
            "Robot",
            "Vocodeur",
            "Normalize",
            "Reverb",
        ] {
            let effect = config.effects.iter().find(|e| e.name == name);
            assert!(effect.is_some_and(|e| e.key.is_some()), "{name}");
        }
        assert!(config.sounds.iter().all(|s| s.key.is_some()));
    }

    #[test]
    fn mistakes_give_an_error_that_names_the_problem() {
        let effect = |block: &str| format!("[[effect]]\nname = \"X\"\nchain = [{block}]");
        assert!(error("[audio]\nouput = \"x\"").contains("ouput"));
        assert!(error(&effect("{ type = \"pitch\", semitone = 3 }")).contains("semitone"));
        assert!(error(&effect("{ type = \"pich\" }")).contains("pich"));
        assert!(error(&effect("{ type = \"reverb\", mix = 3.0 }")).contains("mix is 3"));
        assert!(error(&effect("{ type = \"vocoder\", notes = [\"H2\"] }")).contains("H2"));
        assert!(error(&effect("")).contains("empty"));
        assert!(error("[[sound]]\nname = \"S\"").contains("either file or builtin"));
    }

    #[test]
    fn the_same_key_twice_is_refused_even_if_written_differently() {
        let text = r#"
            [[effect]]
            name = "One"
            key = "ctrl+alt+1"
            chain = [{ type = "robot" }]
            [[sound]]
            name = "Two"
            key = "alt+ctrl+Digit1"
            builtin = "ding"
        "#;
        assert!(error(text).contains("\"One\" and \"Two\""));
    }

    #[test]
    fn notes_have_the_correct_frequency() {
        let hz = |n: &str| n.parse::<Note>().unwrap().hz();
        assert_eq!(hz("A4"), 440.0);
        assert!((hz("C4") - 261.63).abs() < 0.01);
        assert_eq!(hz("Bb2"), hz("A#2"));
    }
}
