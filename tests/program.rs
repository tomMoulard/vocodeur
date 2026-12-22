//! Starts the real program, as a user does. No test opens a real microphone: the
//! configurations name an output that does not exist.

use std::{
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

const PROGRAM: &str = env!("CARGO_BIN_EXE_vocodeur");
const CONFIG: &str = r#"
[app]
start_at_login = true
[audio]
output = "Vocodeur test: no such device"
[[effect]]
name = "Robot & Co"
key = "ctrl+alt+shift+cmd+F18"
chain = [{ type = "robot" }]
[[sound]]
name = "Ding"
builtin = "ding"
"#;

/// A home directory for one test. The end of the test deletes it.
struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("vocodeur-{name}-{}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn write(&self, name: &str, text: &str) -> String {
        let path = self.0.join(name);
        fs::write(&path, text).unwrap();
        path.to_str().unwrap().into()
    }

    fn command(&self, program: impl AsRef<Path>, arguments: &[&str]) -> Command {
        let mut command = Command::new(program.as_ref());
        command.args(arguments).env("HOME", &self.0);
        command
    }

    fn run(&self, arguments: &[&str]) -> Output {
        self.command(PROGRAM, arguments).output().unwrap()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into()
}

#[test]
fn first_check_creates_a_valid_configuration() {
    let home = Home::new("check");
    let out = home.run(&["check"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(text(&out.stdout).contains("12 effects, 5 sounds"));
    assert!(home.0.join(".config/vocodeur/config.toml").exists());
}

#[test]
fn check_reports_mistakes() {
    let home = Home::new("mistakes");
    let broken = home.write("broken.toml", "[audio]\nouput = 1");
    let sound = home.write(
        "sound.toml",
        "[[sound]]\nname = \"Gone\"\nfile = \"gone.wav\"",
    );
    for (config, problem) in [(broken, "ouput"), (sound, "gone.wav")] {
        let out = home.run(&["check", "--config", &config]);
        assert_eq!(out.status.code(), Some(1));
        let error = text(&out.stderr);
        assert!(
            error.starts_with("error: ") && error.contains(problem),
            "{error}"
        );
    }
}

#[test]
fn devices_lists_without_an_error() {
    let out = Home::new("devices").run(&["devices"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
}

#[test]
fn render_writes_the_effect_and_the_sound() {
    let home = Home::new("render");
    let config = home.write("config.toml", CONFIG);
    let input = home.0.join("in.wav");
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 16_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(&input, spec).unwrap();
    (0..16_000).for_each(|_| writer.write_sample(0i16).unwrap());
    writer.finalize().unwrap();
    let (input, output) = (input.to_str().unwrap(), home.0.join("out.wav"));
    let output = output.to_str().unwrap();

    let render = |options: &[&str]| {
        let mut arguments = vec!["render", "--config", &config, input, output];
        arguments.extend(options);
        home.run(&arguments)
    };
    let out = render(&["-e", "robot & co", "-s", "ding"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let samples: Vec<i16> = hound::WavReader::open(output)
        .unwrap()
        .into_samples()
        .map(Result::unwrap)
        .collect();
    assert_eq!(samples.len(), 40_000);
    assert!(samples.iter().any(|s| s.abs() > 3000), "no ding");

    assert!(text(&render(&["-e", "none"]).stderr).contains("no effect \"none\""));
    assert!(text(&render(&["-s", "none"]).stderr).contains("no sound \"none\""));
}

/// Starts the menu bar application, waits for its first status, then asks it to stop.
fn start_and_stop(home: &Home, program: &Path) {
    let config = home.write("config.toml", CONFIG);
    let mut child = home
        .command(program, &["--config", &config])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut status = String::new();
    let stdout = child.stdout.take().unwrap();
    BufReader::new(stdout).read_line(&mut status).unwrap();
    // Let the event loop run a few times.
    std::thread::sleep(std::time::Duration::from_millis(600));
    let kill = Command::new("kill").arg(child.id().to_string()).status();
    assert!(kill.unwrap().success());
    assert!(child.wait().unwrap().success(), "not a clean exit");
    assert!(status.contains("no such device"), "{status}");
}

#[test]
fn the_application_starts_and_stops_cleanly() {
    let home = Home::new("run");
    start_and_stop(&home, Path::new(PROGRAM));
    assert!(
        !home.0.join("Library/LaunchAgents").exists(),
        "a development build changed the login"
    );
}

#[test]
fn the_installed_application_starts_at_login() {
    let home = Home::new("bundle");
    // macOS gives the real path of a running program, without links.
    let bundle = home.0.canonicalize().unwrap().join("Vocodeur.app");
    let program = bundle.join("Contents/MacOS/vocodeur");
    fs::create_dir_all(program.parent().unwrap()).unwrap();
    fs::copy(PROGRAM, &program).unwrap();
    start_and_stop(&home, &program);
    let agent = home.0.join("Library/LaunchAgents/dev.vocodeur.app.plist");
    let content = fs::read_to_string(agent).unwrap();
    assert!(content.contains(bundle.to_str().unwrap()), "{content}");
}
