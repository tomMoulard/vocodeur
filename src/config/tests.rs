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

#[test]
fn values_outside_their_limits_are_refused() {
    let effect = |block: &str| format!("[[effect]]\nname = \"X\"\nchain = [{{ {block} }}]");
    let sound = "[[sound]]\nname = \"S\"\nbuiltin = \"ding\"\nvolume = 5.0";
    let notes = format!("type = \"vocoder\", notes = [{}]", "\"A2\",".repeat(9));
    for (text, problem) in [
        ("[audio]\nbuffer_frames = 8".into(), "buffer_frames"),
        ("[monitor]\nvolume = 3.0".into(), "monitor.volume"),
        (effect("type = \"pitch\", layers = [30]"), "layers"),
        (
            effect("type = \"pitch\", layers = [1, 1, 1, 1, 1]"),
            "layers",
        ),
        (effect(&notes), "notes"),
        (effect("type = \"autotune\", key = \"C2\""), "invalid key"),
        (effect("type = \"vocoder\", notes = [\"A9\"]"), "A9"),
        (sound.into(), "volume must be"),
        (
            "[[effect]]\nname = \"X\"\nkey = \"ctrl+?\"\nchain = []".into(),
            "ctrl+?",
        ),
    ] {
        let error = error(&text);
        assert!(error.contains(problem), "{text}: {error}");
    }
}

#[test]
fn scales_hold_the_correct_notes() {
    let notes = |scale: Scale, key: &str| -> Vec<usize> {
        let notes = scale.notes(key.parse().unwrap());
        (0..12).filter(|i| notes[*i]).collect()
    };
    assert_eq!(notes(Scale::Major, "D"), [1, 2, 4, 6, 7, 9, 11]);
    assert_eq!(notes(Scale::Minor, "A"), notes(Scale::Major, "C"));
    assert_eq!(notes(Scale::Pentatonic, "C"), [0, 2, 4, 7, 9]);
    assert_eq!(notes(Scale::Chromatic, "Gb").len(), 12);
}

#[test]
fn every_note_name_has_its_semitone() {
    let names = ["C2", "D2", "E2", "F2", "G2", "A2", "B2"];
    let semitones = names.map(|n| n.parse::<Note>().unwrap().0 - 36);
    assert_eq!(semitones, [0, 2, 4, 5, 7, 9, 11]);
}

#[test]
fn a_file_that_cannot_be_created_gives_its_path() {
    let error = Config::load(Path::new("/dev/null/config.toml")).unwrap_err();
    assert!(error.contains("/dev/null/config.toml"));
}
