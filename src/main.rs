mod app;
mod audio;
mod config;
mod controller;
mod dsp;
mod engine;
mod link;
mod login;
mod sounds;
mod usage;

use clap::{Parser, Subcommand};
use config::Config;
use engine::{Controls, Engine, MAX_BLOCK};
use std::{
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{Arc, atomic::Ordering::Relaxed},
};

/// Live voice changer for meetings, with a virtual microphone and a menu bar icon.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Configuration file [default: ~/.config/vocodeur/config.toml]
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Start the menu bar application (default)
    Run,
    /// List the audio devices
    Devices,
    /// Read the configuration and report mistakes
    Check,
    /// Apply effects to an audio file, to hear them without a meeting
    Render {
        input: PathBuf,
        /// WAV file to write
        output: PathBuf,
        /// Effect name. Repeat it to chain effects.
        #[arg(short, long = "effect")]
        effects: Vec<String>,
        /// Sound effect to play at the start
        #[arg(short, long = "sound")]
        sounds: Vec<String>,
    },
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<(), String> {
    let path = match cli.config {
        Some(path) => path,
        None => Config::default_path()?,
    };
    match cli.command.unwrap_or(Command::Run) {
        Command::Run => app::run(path),
        Command::Devices => {
            println!("{}", audio::list(&cpal::default_host())?);
            Ok(())
        }
        Command::Check => {
            let config = Config::load(&path)?;
            for sound in &config.sounds {
                sounds::load(sound, 48_000.0)
                    .map_err(|e| format!("sound \"{}\": {e}", sound.name))?;
            }
            println!(
                "{}: {} effects, {} sounds",
                path.display(),
                config.effects.len(),
                config.sounds.len()
            );
            Ok(())
        }
        Command::Render {
            input,
            output,
            effects,
            sounds,
        } => render(&Config::load(&path)?, &input, &output, &effects, &sounds),
    }
}

fn render(
    config: &Config,
    input: &Path,
    output: &Path,
    effects: &[String],
    sounds: &[String],
) -> Result<(), String> {
    let (mut samples, rate) = sounds::decode(input)?;
    let controls = Arc::new(Controls::new(config));
    let (mut engine, problems) = Engine::new(config, controls.clone(), rate);
    problems.iter().for_each(|p| eprintln!("{p}"));
    for wanted in effects {
        let index = config
            .effects
            .iter()
            .position(|e| e.name.eq_ignore_ascii_case(wanted))
            .ok_or_else(|| format!("no effect \"{wanted}\" in the configuration"))?;
        controls.effects[index].store(true, Relaxed);
    }
    for wanted in sounds {
        let index = config
            .sounds
            .iter()
            .position(|s| s.name.eq_ignore_ascii_case(wanted))
            .ok_or_else(|| format!("no sound \"{wanted}\" in the configuration"))?;
        controls.sounds[index].fetch_add(1, Relaxed);
    }

    // Leave time for the end of a reverb.
    samples.resize(samples.len() + (rate * 1.5) as usize, 0.0);
    let mut monitor = [0.0; MAX_BLOCK];
    let context = |e: hound::Error| format!("{}: {e}", output.display());
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: rate as u32,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(output, spec).map_err(context)?;
    for block in samples.chunks_mut(256) {
        engine.process(block, &mut monitor[..block.len()]);
        for sample in block {
            writer
                .write_sample((*sample * i16::MAX as f32) as i16)
                .map_err(context)?;
        }
    }
    writer.finalize().map_err(context)
}
