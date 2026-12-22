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
