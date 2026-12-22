//! Devices and streams: microphone -> engine -> virtual microphone, and the monitor.

use crate::{
    config::Config,
    engine::{Controls, Engine, MAX_BLOCK},
    link::link,
};
use cpal::{
    BufferSize, Device, ErrorKind, Host, Stream, StreamConfig, SupportedBufferSize,
    SupportedStreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::sync::{Arc, atomic::Ordering::Relaxed};

/// Audio runs while this value exists.
pub struct Running {
    _streams: Vec<Stream>,
    pub input: String,
    pub output: String,
    /// Problems that do not stop the voice, for example a missing sound file.
    pub warnings: Vec<String>,
}

#[cfg(test)]
impl Running {
    /// Audio without streams, for tests of the code that starts and stops it.
    pub fn without_streams(warnings: Vec<String>) -> Self {
        Self {
            _streams: Vec::new(),
            input: "Mic".into(),
            output: "Virtual".into(),
            warnings,
        }
    }
}

fn name(device: &Device) -> String {
    match device.description() {
        Ok(description) => description.name().to_string(),
        Err(_) => "unknown device".into(),
    }
}

fn find(host: &Host, wanted: &str, input: bool) -> Result<Device, String> {
    let kind = if input { "microphone" } else { "output" };
    if wanted == "default" {
        return if input {
            host.default_input_device()
        } else {
            host.default_output_device()
        }
        .ok_or_else(|| format!("No default {kind}"));
    }
    let devices = host.devices().map_err(|e| e.to_string())?;
    devices
        .filter(|d| {
            if input {
                d.supports_input()
            } else {
                d.supports_output()
            }
        })
        .find(|d| name(d).eq_ignore_ascii_case(wanted))
        .ok_or_else(|| {
            let help = if wanted.to_lowercase().starts_with("blackhole") {
                " (install it: brew install blackhole-2ch)"
            } else {
                ""
            };
            format!("No {kind} \"{wanted}\"{help}")
        })
}

fn stream_config(supported: &SupportedStreamConfig, frames: u32) -> StreamConfig {
    let mut config: StreamConfig = supported.config();
    config.buffer_size = match supported.buffer_size() {
        SupportedBufferSize::Range { min, max } => BufferSize::Fixed(frames.clamp(*min, *max)),
        SupportedBufferSize::Unknown => BufferSize::Default,
    };
    config
}

/// Finds the microphone and the output, without opening them.
fn find_devices(host: &Host, config: &Config) -> Result<(Device, Device), String> {
    let input = find(host, &config.audio.input, true)?;
    let output = find(host, &config.audio.output, false)?;
    let input_name = name(&input);
    if input_name == name(&output) {
        return Err(format!(
            "\"{input_name}\" is both the microphone and the output: set audio.input to your real microphone"
        ));
    }
    Ok((input, output))
}

/// Reports if `start` would find its devices.
pub fn check(host: &Host, config: &Config) -> Result<(), String> {
    find_devices(host, config).map(|_| ())
}

/// Starts all streams. Without `with_mic`, only the sound effects play and the microphone
/// stays closed. `failed` runs when a device stops, for example when it is unplugged.
pub fn start(
    host: &Host,
    config: &Config,
    controls: Arc<Controls>,
    with_mic: bool,
    failed: impl Fn(String) + Clone + Send + 'static,
) -> Result<Running, String> {
    let frames = config.audio.buffer_frames;
    let (input, output) = find_devices(host, config)?;
    let (input_name, output_name) = (name(&input), name(&output));

    let input_supported = input
        .default_input_config()
        .map_err(|e| format!("{input_name}: {e}"))?;
    let output_supported = output
        .default_output_config()
        .map_err(|e| format!("{output_name}: {e}"))?;
    let input_config = stream_config(&input_supported, frames);
    let output_config = stream_config(&output_supported, frames);
    let rate = output_config.sample_rate as f32;

    let (mut engine, mut warnings) = Engine::new(config, controls.clone(), rate);

    let on_error = |device: String| {
        let failed = failed.clone();
        move |error: cpal::Error| match error.kind() {
            // The stream continues after these.
            ErrorKind::Xrun | ErrorKind::RealtimeDenied | ErrorKind::DeviceChanged => {
                eprintln!("{device}: {error}");
            }
            _ => failed(format!("{device}: {error}")),
        }
    };

    let mut streams = Vec::new();

    // The monitor is optional: without it, the meeting still hears everything.
    let mut monitor_sender = None;
    match start_monitor(host, config, rate, on_error("Monitor".into())) {
        Ok((stream, sender)) => {
            streams.push(stream);
            monitor_sender = Some(sender);
        }
        Err(e) => warnings.push(format!("You will not hear yourself: {e}")),
    }

    let input_rate = input_config.sample_rate as f32;
    let (mut mic_sender, mut mic) = link(input_rate, rate, frames as usize);
    let channels = input_config.channels as usize;
    if with_mic {
        streams.push(
            input
                .build_input_stream(
                    input_config,
                    move |data: &[f32], _: &_| {
                        let mut alive = false;
                        for frame in data.chunks_exact(channels) {
                            let sample = frame.iter().sum::<f32>() / channels as f32;
                            alive |= sample != 0.0;
                            mic_sender.push(sample);
                        }
                        if alive {
                            controls.mic_alive.store(true, Relaxed);
                        }
                    },
                    on_error(input_name.clone()),
                    None,
                )
                .map_err(|e| format!("{input_name}: {e}"))?,
        );
    }

    let channels = output_config.channels as usize;
    let mut voice = [0.0f32; MAX_BLOCK];
    let mut monitor = [0.0f32; MAX_BLOCK];
    streams.push(
        output
            .build_output_stream(
                output_config,
                move |data: &mut [f32], _: &_| {
                    for part in data.chunks_mut(MAX_BLOCK * channels) {
                        let count = part.len() / channels;
                        let voice = &mut voice[..count];
                        let monitor = &mut monitor[..count];
                        mic.fill(voice);
                        engine.process(voice, monitor);
                        for (frame, sample) in part.chunks_exact_mut(channels).zip(voice) {
                            frame.fill(*sample);
                        }
                        if let Some(sender) = &mut monitor_sender {
                            monitor.iter().for_each(|s| sender.push(*s));
                        }
                    }
                },
                on_error(output_name.clone()),
                None,
            )
            .map_err(|e| format!("{output_name}: {e}"))?,
    );

    for stream in &streams {
        stream.play().map_err(|e| e.to_string())?;
    }
    Ok(Running {
        _streams: streams,
        input: input_name,
        output: output_name,
        warnings,
    })
}

fn start_monitor(
    host: &Host,
    config: &Config,
    engine_rate: f32,
    on_error: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<(Stream, crate::link::Sender), String> {
    let device = find(host, &config.monitor.device, false)?;
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let frames = config.audio.buffer_frames;
    let stream_config = stream_config(&supported, frames);
    let channels = stream_config.channels as usize;
    let rate = stream_config.sample_rate as f32;
    let (sender, mut receiver) = link(engine_rate, rate, frames as usize);
    let mut mono = [0.0f32; MAX_BLOCK];
    let stream = device
        .build_output_stream(
            stream_config,
            move |data: &mut [f32], _: &_| {
                for part in data.chunks_mut(MAX_BLOCK * channels) {
                    let mono = &mut mono[..part.len() / channels];
                    receiver.fill(mono);
                    for (frame, sample) in part.chunks_exact_mut(channels).zip(mono) {
                        frame.fill(*sample);
                    }
                }
            },
            on_error,
            None,
        )
        .map_err(|e| format!("{}: {e}", name(&device)))?;
    Ok((stream, sender))
}

/// Text list of all devices, for the `devices` command.
pub fn list(host: &Host) -> Result<String, String> {
    let default_input = host.default_input_device().map(|d| name(&d));
    let default_output = host.default_output_device().map(|d| name(&d));
    let mut lines = Vec::new();
    for device in host.devices().map_err(|e| e.to_string())? {
        let name = name(&device);
        let mark = |default: &Option<String>| {
            if default.as_ref() == Some(&name) {
                " (default)"
            } else {
                ""
            }
        };
        if device.supports_input() {
            lines.push(format!("input   {name}{}", mark(&default_input)));
        }
        if device.supports_output() {
            lines.push(format!("output  {name}{}", mark(&default_output)));
        }
    }
    lines.sort();
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests;
