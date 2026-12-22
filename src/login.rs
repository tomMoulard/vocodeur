//! Start at login, with a launch agent: a file that tells macOS what to open at login.

use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

const FILE: &str = "dev.vocodeur.app.plist";

/// Creates or removes the launch agent. Does nothing for a program outside an application
/// bundle, so that a development build never changes the login of the user.
pub fn apply(enabled: bool) -> Result<(), String> {
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    let Some(bundle) = bundle_of(&program) else {
        return Ok(());
    };
    let home = std::env::var_os("HOME").ok_or("the HOME variable is not set")?;
    let directory = PathBuf::from(home).join("Library/LaunchAgents");
    write(&directory, bundle, enabled)
        .map_err(|e| format!("Start at login: {}: {e}", directory.display()))
}

/// The application that contains `Name.app/Contents/MacOS/program`.
fn bundle_of(program: &Path) -> Option<&Path> {
    let bundle = program.ancestors().nth(3)?;
    (program.parent()?.ends_with("Contents/MacOS") && bundle.extension()? == "app")
        .then_some(bundle)
}

fn write(directory: &Path, bundle: &Path, enabled: bool) -> std::io::Result<()> {
    let file = directory.join(FILE);
    if !enabled {
        return match fs::remove_file(file) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let content = agent(bundle);
    // macOS shows a notification for each change, so write only when needed.
    if fs::read_to_string(&file).is_ok_and(|current| current == content) {
        return Ok(());
    }
    fs::create_dir_all(directory)?;
    fs::write(file, content)
}

fn agent(bundle: &Path) -> String {
    let bundle = bundle
        .to_string_lossy()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    // "open" starts the application as a click does, with its own microphone permission.
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>dev.vocodeur.app</string>
  <key>ProgramArguments</key>
  <array>
    <string>/usr/bin/open</string>
    <string>{bundle}</string>
  </array>
  <key>RunAtLoad</key><true/>
</dict>
</plist>
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_application_bundle_starts_at_login() {
        let bundle = |p| bundle_of(Path::new(p)).map(|b| b.to_str().unwrap());
        assert_eq!(
            bundle("/Applications/Vocodeur.app/Contents/MacOS/vocodeur"),
            Some("/Applications/Vocodeur.app")
        );
        assert_eq!(bundle("/code/target/release/vocodeur"), None);
    }

    #[test]
    fn agent_file_follows_the_setting() {
        let directory = std::env::temp_dir().join(format!("vocodeur-login-{}", std::process::id()));
        let bundle = Path::new("/Applications/Me & You.app");
        write(&directory, bundle, true).unwrap();
        let content = fs::read_to_string(directory.join(FILE)).unwrap();
        assert!(content.contains("<string>/Applications/Me &amp; You.app</string>"));
        write(&directory, bundle, false).unwrap();
        assert!(!directory.join(FILE).exists());
        write(&directory, bundle, false).unwrap();
        fs::remove_dir(&directory).unwrap();
    }
}
