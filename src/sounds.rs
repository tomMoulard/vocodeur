//! Sound effects: audio files, and sounds that the program makes itself.

use crate::{
    config,
    dsp::{Noise, hermite},
};
use std::{f32::consts::TAU, fs::File, path::Path};
use symphonia::core::{
    codecs::audio::AudioDecoderOptions,
    errors::Error,
    formats::{FormatOptions, TrackType, probe::Hint},
    io::MediaSourceStream,
    meta::MetadataOptions,
};

pub fn load(sound: &config::Sound, sample_rate: f32) -> Result<Vec<f32>, String> {
    let mut samples = match (&sound.file, &sound.builtin) {
        (Some(file), _) => {
            let (samples, rate) = decode(file)?;
            resample(&samples, rate, sample_rate)
        }
        (_, Some(name)) => {
            builtin(name, sample_rate).ok_or_else(|| format!("no builtin sound \"{name}\""))?
        }
        _ => return Err("no file and no builtin".into()),
    };
    samples.iter_mut().for_each(|s| *s *= sound.volume);
    Ok(samples)
}

/// Reads an audio file as mono samples with their sample rate.
pub fn decode(path: &Path) -> Result<(Vec<f32>, f32), String> {
    let context = |e: String| format!("{}: {e}", path.display());
    let file = File::open(path).map_err(|e| context(e.to_string()))?;
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(extension);
    }
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            stream,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| context(e.to_string()))?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| context("no audio in this file".into()))?;
    let track_id = track.id;
    let parameters = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or_else(|| context("unknown audio format".into()))?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(parameters, &AudioDecoderOptions::default())
        .map_err(|e| context(e.to_string()))?;

    let mut mono = Vec::new();
    let mut rate = 0.0;
    let mut interleaved: Vec<f32> = Vec::new();
    while let Some(packet) = format.next_packet().map_err(|e| context(e.to_string()))? {
        if packet.track_id != track_id {
            continue;
        }
        let audio = match decoder.decode(&packet) {
            Ok(audio) => audio,
            // One damaged packet is not a reason to refuse the file.
            Err(Error::DecodeError(_)) => continue,
            Err(e) => return Err(context(e.to_string())),
        };
        rate = audio.spec().rate() as f32;
        let channels = audio.num_planes().max(1);
        audio.copy_to_vec_interleaved(&mut interleaved);
        mono.extend(
            interleaved
                .chunks_exact(channels)
                .map(|frame| frame.iter().sum::<f32>() / channels as f32),
        );
    }
    if mono.is_empty() {
        return Err(context("no audio in this file".into()));
    }
    Ok((mono, rate))
}

pub fn resample(input: &[f32], from: f32, to: f32) -> Vec<f32> {
    if from == to {
        return input.to_vec();
    }
    let step = from as f64 / to as f64;
    let at = |i: isize| input.get(i as usize).copied().unwrap_or(0.0);
    (0..(input.len() as f64 / step) as usize)
        .map(|i| {
            let position = i as f64 * step;
            let base = position as isize;
            hermite(
                [at(base - 1), at(base), at(base + 1), at(base + 2)],
                position.fract() as f32,
            )
        })
        .collect()
}

fn builtin(name: &str, sample_rate: f32) -> Option<Vec<f32>> {
    let render = |seconds: f32, sample: &mut dyn FnMut(f32) -> f32| {
        (0..(seconds * sample_rate) as usize)
            .map(|i| sample(i as f32 / sample_rate))
            .collect()
    };
    let mut noise = Noise::new();
    // Adds one harmonic series. The phase continues when the pitch moves.
    let mut brass = {
        let mut phase = 0.0f32;
        move |hz: f32, harmonics: i32| {
            phase = (phase + hz / sample_rate).fract();
            (1..=harmonics)
                .map(|h| (TAU * phase * h as f32).sin() / h as f32)
                .sum::<f32>()
        }
    };
    Some(match name {
        "airhorn" => {
            // Three blasts: two short, one long.
            let blasts = [(0.0, 0.14), (0.2, 0.14), (0.4, 0.9)];
            render(1.4, &mut |t| {
                let level: f32 = blasts
                    .iter()
                    .map(|&(start, length)| envelope(t - start, 0.008, length, 0.05))
                    .sum();
                let tone = brass(470.0, 14) + brass(591.0, 1) * 0.6;
                (tone * 2.5).tanh() * 0.5 * level
            })
        }
        "sad_trombone" => {
            let notes = [
                (0.0, 0.3, 233.1),
                (0.35, 0.3, 220.0),
                (0.7, 0.3, 207.7),
                (1.05, 1.2, 196.0),
            ];
            render(2.6, &mut |t| {
                let &(start, length, hz) =
                    notes.iter().rev().find(|n| t >= n.0).unwrap_or(&notes[0]);
                let age = t - start;
                let last = length > 1.0;
                let wobble = if last {
                    (TAU * 5.5 * age).sin() * 0.03
                } else {
                    0.0
                };
                let fall = if last { age * 0.04 } else { 0.0 };
                brass(hz * (1.0 + wobble - fall), 9) * 0.35 * envelope(age, 0.03, length, 0.12)
            })
        }
        "rimshot" => render(1.6, &mut |t| {
            let drum = |start: f32, hz: f32| {
                let age = t - start;
                if age < 0.0 {
                    return 0.0;
                }
                // The pitch of a drum falls quickly after the hit.
                (TAU * (hz * age - hz * 0.02 * (-age * 30.0).exp())).sin() * (-age * 14.0).exp()
            };
            let snare = |start: f32, n: f32| {
                let age = t - start;
                if age < 0.0 {
                    0.0
                } else {
                    n * (-age * 22.0).exp()
                }
            };
            let n = noise.next();
            let cymbal = if t < 0.52 {
                0.0
            } else {
                n * (-(t - 0.52) * 4.5).exp()
            };
            0.6 * drum(0.0, 190.0)
                + 0.35 * snare(0.0, n)
                + 0.7 * drum(0.2, 130.0)
                + 0.7 * drum(0.52, 80.0)
                + 0.35 * cymbal
        }),
        "crickets" => render(3.5, &mut |t| {
            // Chirps of three pulses, two times per second.
            let chirp = t % 0.55;
            let pulse = envelope(chirp % 0.05, 0.006, 0.022, 0.01);
            let on = if chirp < 0.15 { pulse } else { 0.0 };
            ((TAU * 4300.0 * t).sin() + 0.4 * (TAU * 4420.0 * t).sin()) * 0.25 * on
        }),
        "ding" => render(1.8, &mut |t| {
            [(1.0, 1.0, 3.0), (2.76, 0.4, 6.0), (5.4, 0.2, 10.0)]
                .iter()
                .map(|(ratio, level, decay)| {
                    level * (TAU * 1318.5 * ratio * t).sin() * (-t * decay).exp()
                })
                .sum::<f32>()
                * 0.4
                * envelope(t, 0.002, 1.5, 0.2)
        }),
        _ => return None,
    })
}

/// Rises in `attack` seconds, stays until `length`, then falls in `release` seconds.
fn envelope(t: f32, attack: f32, length: f32, release: f32) -> f32 {
    if t < 0.0 {
        0.0
    } else {
        (t / attack).min(1.0) * (1.0 - (t - length) / release).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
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
}
