use super::*;
use crate::{config::Config, dsp::testing::rms};

#[test]
fn every_default_sound_is_audible_and_does_not_clip() {
    for sound in Config::parse(config::DEFAULT).unwrap().sounds {
        for rate in [24_000.0, 48_000.0] {
            let samples = load(&sound, rate).unwrap();
            assert!(rms(&samples) > 0.01, "{} is silent", sound.name);
            assert!(
                samples.iter().all(|s| s.abs() <= 1.2),
                "{} clips",
                sound.name
            );
            let end = samples.last().unwrap().abs();
            assert!(end < 0.01, "{} ends with a click: {end}", sound.name);
        }
    }
}

#[test]
fn stereo_wav_file_becomes_mono_at_the_wanted_rate() {
    let path = std::env::temp_dir().join(format!("vocodeur-{}.wav", std::process::id()));
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: 24_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(&path, spec).unwrap();
    for _ in 0..24_000 {
        writer.write_sample(16_384i16).unwrap();
        writer.write_sample(0i16).unwrap();
    }
    writer.finalize().unwrap();
    let sound = config::Sound {
        name: "test".into(),
        key: None,
        file: Some(path.clone()),
        builtin: None,
        volume: 2.0,
    };
    let samples = load(&sound, 48_000.0);
    std::fs::remove_file(&path).unwrap();
    let samples = samples.unwrap();
    assert_eq!(samples.len(), 48_000);
    assert!((samples[24_000] - 0.5).abs() < 0.01);
}

#[test]
fn missing_file_gives_an_error_with_its_path() {
    assert!(
        decode(Path::new("/no/such.wav"))
            .unwrap_err()
            .contains("/no/such.wav")
    );
}

#[test]
fn files_without_usable_audio_give_an_error() {
    let path = std::env::temp_dir().join(format!("vocodeur-bad-{}.wav", std::process::id()));
    std::fs::write(&path, "this is not audio").unwrap();
    let text = decode(&path);
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 48_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let writer = hound::WavWriter::create(&path, spec).unwrap();
    writer.finalize().unwrap();
    let empty = decode(&path);
    std::fs::remove_file(&path).unwrap();
    assert!(text.unwrap_err().contains("vocodeur-bad"));
    assert!(empty.unwrap_err().contains("vocodeur-bad"));
}

#[test]
fn a_sound_needs_a_known_source() {
    let mut sound = config::Sound {
        name: "test".into(),
        key: None,
        file: None,
        builtin: Some("kazoo".into()),
        volume: 1.0,
    };
    assert!(load(&sound, 48_000.0).unwrap_err().contains("kazoo"));
    sound.builtin = None;
    assert!(load(&sound, 48_000.0).is_err());
}
