use super::*;

fn process(pid: i32, records: bool, devices: &[&str]) -> Process {
    Process {
        pid: Some(pid),
        records,
        devices: devices.iter().map(|d| d.to_string()).collect(),
    }
}

fn recorded(processes: Vec<Process>) -> bool {
    other_records(processes.into_iter(), 1, "BlackHole 2ch")
}

#[test]
fn another_process_that_records_the_device_counts() {
    assert!(recorded(vec![
        process(2, true, &["Webcam"]),
        process(3, true, &["Webcam", "blackhole 2ch"]),
    ]));
}

#[test]
fn other_devices_players_and_vocodeur_itself_do_not_count() {
    assert!(!recorded(vec![]));
    assert!(!recorded(vec![process(2, true, &["Webcam"])]));
    assert!(!recorded(vec![process(2, false, &["BlackHole 2ch"])]));
    assert!(!recorded(vec![process(1, true, &["BlackHole 2ch"])]));
}

#[test]
fn macos_answers_the_queries() {
    assert_eq!(is_recorded("no such device"), Some(false));
    let system = kAudioObjectSystemObject as AudioObjectID;
    let devices = list(
        system,
        kAudioHardwarePropertyDevices,
        kAudioObjectPropertyScopeGlobal,
    );
    for device in devices.unwrap() {
        assert!(name(device).is_some_and(|n| !n.is_empty()));
    }
}

#[test]
fn an_object_that_does_not_exist_gives_no_value() {
    let missing = AudioObjectID::MAX;
    let process = super::process(missing);
    assert!(process.pid.is_none() && !process.records && process.devices.is_empty());
    assert!(name(missing).is_none());
}
