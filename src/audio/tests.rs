//! Runs the streams on simulated devices. The test plays the role of the sound hardware:
//! it calls the callbacks itself, so nothing depends on time or on real devices.

use super::*;
use crate::dsp::testing::{level_at, rms, voice};
use cpal::{
    Data, DeviceDescription, DeviceDescriptionBuilder, DeviceId, Error, InputCallbackInfo,
    InputStreamTimestamp, OutputCallbackInfo, OutputStreamTimestamp, SampleFormat, StreamInstant,
    SupportedStreamConfigRange, platform::CustomHost,
};
use std::{
    fmt,
    hash::{Hash, Hasher},
    sync::Mutex,
    time::Duration,
};

type InputCallback = Box<dyn FnMut(&Data, &InputCallbackInfo) + Send>;
type OutputCallback = Box<dyn FnMut(&mut Data, &OutputCallbackInfo) + Send>;

#[derive(Default)]
struct Callbacks {
    input: Option<InputCallback>,
    output: Option<OutputCallback>,
    error: Option<Box<dyn FnMut(Error) + Send>>,
    config: Option<StreamConfig>,
    playing: bool,
}

#[derive(Clone)]
struct FakeDevice {
    name: &'static str,
    input_channels: u16,
    output_channels: u16,
    rate: u32,
    buffer: SupportedBufferSize,
    /// The device refuses to open, as if another program used it alone.
    busy: bool,
    callbacks: Arc<Mutex<Callbacks>>,
}

impl FakeDevice {
    fn new(name: &'static str, input_channels: u16, output_channels: u16) -> Self {
        Self {
            name,
            input_channels,
            output_channels,
            rate: 48_000,
            buffer: SupportedBufferSize::Range { min: 16, max: 4096 },
            busy: false,
            callbacks: Arc::default(),
        }
    }

    fn supported(&self, channels: u16) -> Result<SupportedStreamConfig, Error> {
        if channels == 0 {
            return Err(ErrorKind::UnsupportedConfig.into());
        }
        Ok(SupportedStreamConfig::new(
            channels,
            self.rate,
            self.buffer,
            SampleFormat::F32,
        ))
    }

    fn open(
        &self,
        config: StreamConfig,
        error: impl FnMut(Error) + Send + 'static,
        connect: impl FnOnce(&mut Callbacks),
    ) -> Result<FakeStream, Error> {
        if self.busy {
            return Err(ErrorKind::DeviceBusy.into());
        }
        let mut callbacks = self.callbacks.lock().unwrap();
        callbacks.config = Some(config);
        callbacks.error = Some(Box::new(error));
        connect(&mut callbacks);
        Ok(FakeStream(self.callbacks.clone()))
    }

    fn is_open(&self) -> bool {
        self.callbacks.lock().unwrap().playing
    }

    /// The device recorded these interleaved samples.
    fn record(&self, mut samples: Vec<f32>) {
        let time = StreamInstant::new(0, 0);
        let info = InputCallbackInfo::new(InputStreamTimestamp {
            callback: time,
            capture: time,
        });
        // SAFETY: the pointer and the length belong to `samples`, which outlives `data`.
        let data = unsafe {
            Data::from_parts(
                samples.as_mut_ptr().cast(),
                samples.len(),
                SampleFormat::F32,
            )
        };
        self.callbacks.lock().unwrap().input.as_mut().unwrap()(&data, &info);
    }

    /// The device needs these many frames. Returns interleaved samples.
    fn play(&self, frames: usize) -> Vec<f32> {
        let mut samples = vec![9.0f32; frames * self.output_channels as usize];
        let time = StreamInstant::new(0, 0);
        let info = OutputCallbackInfo::new(OutputStreamTimestamp {
            callback: time,
            playback: time,
        });
        // SAFETY: the pointer and the length belong to `samples`, which outlives `data`.
        let mut data = unsafe {
            Data::from_parts(
                samples.as_mut_ptr().cast(),
                samples.len(),
                SampleFormat::F32,
            )
        };
        self.callbacks.lock().unwrap().output.as_mut().unwrap()(&mut data, &info);
        samples
    }

    fn fail(&self, kind: ErrorKind) {
        self.callbacks.lock().unwrap().error.as_mut().unwrap()(kind.into());
    }
}

impl PartialEq for FakeDevice {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}
impl Eq for FakeDevice {}
impl Hash for FakeDevice {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.name.hash(state);
    }
}
impl fmt::Debug for FakeDevice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name)
    }
}
impl fmt::Display for FakeDevice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name)
    }
}

impl DeviceTrait for FakeDevice {
    type SupportedInputConfigs = std::iter::Empty<SupportedStreamConfigRange>;
    type SupportedOutputConfigs = std::iter::Empty<SupportedStreamConfigRange>;
    type Stream = FakeStream;

    fn description(&self) -> Result<DeviceDescription, Error> {
        if self.name.is_empty() {
            return Err(ErrorKind::DeviceNotAvailable.into());
        }
        Ok(DeviceDescriptionBuilder::new(self.name).build())
    }
    fn id(&self) -> Result<DeviceId, Error> {
        Err(ErrorKind::UnsupportedOperation.into())
    }
    fn supports_input(&self) -> bool {
        self.input_channels > 0
    }
    fn supports_output(&self) -> bool {
        self.output_channels > 0
    }
    fn supported_input_configs(&self) -> Result<Self::SupportedInputConfigs, Error> {
        Ok(std::iter::empty())
    }
    fn supported_output_configs(&self) -> Result<Self::SupportedOutputConfigs, Error> {
        Ok(std::iter::empty())
    }
    fn default_input_config(&self) -> Result<SupportedStreamConfig, Error> {
        self.supported(self.input_channels)
    }
    fn default_output_config(&self) -> Result<SupportedStreamConfig, Error> {
        self.supported(self.output_channels)
    }
    fn build_input_stream_raw<D, E>(
        &self,
        config: StreamConfig,
        _: SampleFormat,
        data: D,
        error: E,
        _: Option<Duration>,
    ) -> Result<FakeStream, Error>
    where
        D: FnMut(&Data, &InputCallbackInfo) + Send + 'static,
        E: FnMut(Error) + Send + 'static,
    {
        self.open(config, error, |c| c.input = Some(Box::new(data)))
    }
    fn build_output_stream_raw<D, E>(
        &self,
        config: StreamConfig,
        _: SampleFormat,
        data: D,
        error: E,
        _: Option<Duration>,
    ) -> Result<FakeStream, Error>
    where
        D: FnMut(&mut Data, &OutputCallbackInfo) + Send + 'static,
        E: FnMut(Error) + Send + 'static,
    {
        self.open(config, error, |c| c.output = Some(Box::new(data)))
    }
}

struct FakeStream(Arc<Mutex<Callbacks>>);

impl StreamTrait for FakeStream {
    fn play(&self) -> Result<(), Error> {
        self.0.lock().unwrap().playing = true;
        Ok(())
    }
    fn pause(&self) -> Result<(), Error> {
        Ok(())
    }
    fn now(&self) -> StreamInstant {
        StreamInstant::new(0, 0)
    }
    fn buffer_size(&self) -> Result<cpal::FrameCount, Error> {
        Ok(256)
    }
}

impl Drop for FakeStream {
    fn drop(&mut self) {
        *self.0.lock().unwrap() = Callbacks::default();
    }
}

#[derive(Clone)]
struct FakeHost {
    mic: FakeDevice,
    cable: FakeDevice,
    speakers: FakeDevice,
    defaults: bool,
}

impl HostTrait for FakeHost {
    type Device = FakeDevice;
    type Devices = std::vec::IntoIter<FakeDevice>;

    fn is_available() -> bool {
        true
    }
    fn devices(&self) -> Result<Self::Devices, Error> {
        let devices = [&self.mic, &self.cable, &self.speakers];
        Ok(devices.map(Clone::clone).to_vec().into_iter())
    }
    fn default_input_device(&self) -> Option<FakeDevice> {
        self.defaults.then(|| self.mic.clone())
    }
    fn default_output_device(&self) -> Option<FakeDevice> {
        self.defaults.then(|| self.speakers.clone())
    }
}

impl FakeHost {
    /// A stereo microphone, a virtual cable and stereo speakers.
    fn new() -> Self {
        Self {
            mic: FakeDevice::new("Mic", 2, 0),
            cable: FakeDevice::new("Cable", 2, 2),
            speakers: FakeDevice::new("Speakers", 0, 2),
            defaults: true,
        }
    }

    fn host(&self) -> Host {
        Host::from(CustomHost::from_host(self.clone()))
    }

    fn start(&self, text: &str, with_mic: bool) -> Result<Session, String> {
        let config = Config::parse(&format!("[audio]\noutput = \"cable\"\n{text}")).unwrap();
        let controls = Arc::new(Controls::new(&config));
        let failures = Arc::new(Mutex::new(Vec::new()));
        let log = failures.clone();
        let failed = move |e| log.lock().unwrap().push(e);
        let running = start(&self.host(), &config, controls.clone(), with_mic, failed)?;
        Ok(Session {
            running,
            controls,
            failures,
        })
    }

    fn error(&self, text: &str) -> String {
        self.start(text, true).err().unwrap()
    }
}

struct Session {
    running: Running,
    controls: Arc<Controls>,
    failures: Arc<Mutex<Vec<String>>>,
}

/// Sends a voice through the devices. Returns one channel of the cable and the speakers.
fn talk(host: &FakeHost, hz: f32) -> (Vec<f32>, Vec<f32>) {
    let (mut cable, mut speakers) = (Vec::new(), Vec::new());
    for block in voice(hz, 1.0).as_chunks::<256>().0 {
        // The voice is on one channel only, as with some audio interfaces.
        host.mic
            .record(block.iter().flat_map(|s| [*s, 0.0]).collect());
        for (device, out) in [(&host.cable, &mut cable), (&host.speakers, &mut speakers)] {
            for frame in device.play(256).chunks(2) {
                assert_eq!(frame[0], frame[1]);
                out.push(frame[0]);
            }
        }
    }
    (cable, speakers)
}

#[test]
fn the_voice_goes_from_the_microphone_to_the_cable_only() {
    let host = FakeHost::new();
    let session = host.start("", true).unwrap();
    assert_eq!(session.running.input, "Mic");
    assert_eq!(session.running.output, "Cable");
    assert!(session.running.warnings.is_empty());
    let (cable, speakers) = talk(&host, 200.0);
    let level = level_at(&cable[24_000..38_400], 200.0);
    assert!((0.08..0.12).contains(&level), "{level}");
    assert_eq!(rms(&speakers), 0.0);
    assert!(session.controls.mic_alive.load(Relaxed));
}

#[test]
fn an_effect_changes_what_the_cable_gets() {
    let host = FakeHost::new();
    let effect = "[[effect]]\nname = \"Ring\"\nstart_on = true\n\
        chain = [{ type = \"ring_mod\", hz = 50 }]";
    let _session = host.start(effect, true).unwrap();
    let cable = talk(&host, 200.0).0;
    let part = &cable[24_000..43_200];
    assert!(level_at(part, 150.0) > 10.0 * level_at(part, 200.0));
}

#[test]
fn the_user_hears_the_voice_on_request() {
    let host = FakeHost::new();
    let _session = host.start("[monitor]\nvoice = true", true).unwrap();
    assert!(rms(&talk(&host, 200.0).1[24_000..]) > 0.02);
}

#[test]
fn large_buffers_work() {
    let host = FakeHost::new();
    let _session = host.start("", true).unwrap();
    host.mic.record(vec![0.1; 6000]);
    let out = host.cable.play(1700);
    assert!(out.iter().all(|s| s.abs() <= 1.0) && rms(&out) > 0.05);
    assert_eq!(host.speakers.play(1700).len(), 3400);
}

#[test]
fn without_microphone_only_the_outputs_open() {
    let host = FakeHost::new();
    let session = host
        .start("[[sound]]\nname = \"Ding\"\nbuiltin = \"ding\"", false)
        .unwrap();
    assert!(!host.mic.is_open() && host.cable.is_open() && host.speakers.is_open());
    session.controls.sounds[0].fetch_add(1, Relaxed);
    assert!(rms(&host.cable.play(4800)) > 0.05);
}

#[test]
fn the_end_of_the_session_closes_all_devices() {
    let host = FakeHost::new();
    let session = host.start("", true).unwrap();
    assert!(host.mic.is_open());
    drop(session);
    assert!(!host.mic.is_open() && !host.cable.is_open() && !host.speakers.is_open());
}

#[test]
fn only_serious_errors_stop_the_audio() {
    let host = FakeHost::new();
    let session = host.start("", true).unwrap();
    host.cable.fail(ErrorKind::Xrun);
    assert!(session.failures.lock().unwrap().is_empty());
    host.mic.fail(ErrorKind::DeviceNotAvailable);
    let failures = session.failures.lock().unwrap();
    assert!(failures.len() == 1 && failures[0].starts_with("Mic: "));
}

#[test]
fn buffer_size_stays_inside_the_limits_of_the_device() {
    let mut host = FakeHost::new();
    host.mic.buffer = SupportedBufferSize::Range {
        min: 512,
        max: 1024,
    };
    host.speakers.buffer = SupportedBufferSize::Unknown;
    let _session = host.start("", true).unwrap();
    let size = |d: &FakeDevice| d.callbacks.lock().unwrap().config.unwrap().buffer_size;
    assert_eq!(size(&host.mic), BufferSize::Fixed(512));
    assert_eq!(size(&host.cable), BufferSize::Fixed(256));
    assert_eq!(size(&host.speakers), BufferSize::Default);
}

#[test]
fn problems_with_the_monitor_do_not_stop_the_voice() {
    let mut host = FakeHost::new();
    let session = host
        .start("[monitor]\ndevice = \"Headphones\"", true)
        .unwrap();
    assert!(session.running.warnings[0].contains("No output \"Headphones\""));
    drop(session);
    host.speakers.busy = true;
    let session = host.start("", true).unwrap();
    assert!(session.running.warnings[0].contains("will not hear yourself: Speakers"));
    assert!(host.mic.is_open());
}

#[test]
fn device_problems_give_clear_errors() {
    let mut host = FakeHost::new();
    let check_error = |host: &FakeHost, text: &str| {
        check(&host.host(), &Config::parse(text).unwrap()).unwrap_err()
    };
    let missing = check_error(&host, "[audio]\noutput = \"BlackHole 2ch\"");
    assert!(missing.contains("brew install"));
    let wrong = check_error(&host, "[audio]\ninput = \"Speakers\"\noutput = \"Cable\"");
    assert_eq!(wrong, "No microphone \"Speakers\"");
    let same = check_error(&host, "[audio]\ninput = \"Cable\"\noutput = \"Cable\"");
    assert!(same.contains("both the microphone and the output"));

    host.mic.busy = true;
    assert!(host.error("").starts_with("Mic: "));
    host.mic.busy = false;
    host.cable.busy = true;
    assert!(host.error("").starts_with("Cable: "));
    host.defaults = false;
    assert_eq!(host.error(""), "No default microphone");
}

#[test]
fn the_list_marks_the_default_devices() {
    let mut host = FakeHost::new();
    let expected =
        "input   Cable\ninput   Mic (default)\noutput  Cable\noutput  Speakers (default)";
    assert_eq!(list(&host.host()).unwrap(), expected);
    host.cable.name = "";
    assert!(list(&host.host()).unwrap().contains("unknown device"));
}
