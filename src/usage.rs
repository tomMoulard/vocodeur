//! Finds out if another application records from a device.
//!
//! macOS lists every process that uses audio, with the devices it uses. This needs no
//! permission and does not open any device.

use objc2_core_audio::*;
use objc2_core_foundation::{CFRetained, CFString};
use std::{
    ffi::c_void,
    mem::MaybeUninit,
    ptr::{NonNull, null},
};

/// A process that uses audio.
struct Process {
    pid: Option<i32>,
    records: bool,
    /// All devices of the process that have an input.
    devices: Vec<String>,
}

/// Returns `None` if macOS does not have the process list (before version 14.2).
pub fn is_recorded(device: &str) -> Option<bool> {
    let ids = list(
        kAudioObjectSystemObject as AudioObjectID,
        kAudioHardwarePropertyProcessObjectList,
        kAudioObjectPropertyScopeGlobal,
    )?;
    Some(other_records(
        ids.into_iter().map(process),
        std::process::id() as i32,
        device,
    ))
}

fn other_records(mut processes: impl Iterator<Item = Process>, own_pid: i32, device: &str) -> bool {
    processes.any(|p| {
        p.records
            && p.pid != Some(own_pid)
            && p.devices.iter().any(|d| d.eq_ignore_ascii_case(device))
    })
}

/// A process can end between two calls. Its properties then fail, and it does not record.
fn process(id: AudioObjectID) -> Process {
    let scope = kAudioObjectPropertyScopeInput;
    let devices = list(id, kAudioProcessPropertyDevices, scope).unwrap_or_default();
    Process {
        pid: read(id, kAudioProcessPropertyPID),
        records: read::<u32>(id, kAudioProcessPropertyIsRunningInput) == Some(1),
        devices: devices.into_iter().filter_map(name).collect(),
    }
}

fn address(selector: u32, scope: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: scope,
        mElement: kAudioObjectPropertyElementMain,
    }
}

/// Reads one value. `T` must be the type that CoreAudio documents for the property.
fn read<T: Copy>(object: AudioObjectID, selector: u32) -> Option<T> {
    let address = address(selector, kAudioObjectPropertyScopeGlobal);
    let mut size = size_of::<T>() as u32;
    let mut value = MaybeUninit::<T>::uninit();
    // SAFETY: all pointers are valid for the call, and `size` is the size of `value`.
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&address),
            0,
            null(),
            NonNull::from(&mut size),
            NonNull::from(&mut value).cast::<c_void>(),
        )
    };
    // SAFETY: CoreAudio wrote the complete value.
    (status == 0 && size as usize == size_of::<T>()).then(|| unsafe { value.assume_init() })
}

/// Reads a list of audio objects.
fn list(object: AudioObjectID, selector: u32, scope: u32) -> Option<Vec<AudioObjectID>> {
    let address = address(selector, scope);
    let mut size = 0u32;
    // SAFETY: all pointers are valid for the call.
    let status = unsafe {
        AudioObjectGetPropertyDataSize(
            object,
            NonNull::from(&address),
            0,
            null(),
            NonNull::from(&mut size),
        )
    };
    if status != 0 {
        return None;
    }
    let mut ids = vec![0 as AudioObjectID; size as usize / size_of::<AudioObjectID>()];
    if ids.is_empty() {
        return Some(ids);
    }
    // SAFETY: `size` is the size of the buffer of `ids`.
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&address),
            0,
            null(),
            NonNull::from(&mut size),
            NonNull::from(ids.as_mut_slice()).cast::<c_void>(),
        )
    };
    // The list can be shorter than announced.
    ids.truncate(size as usize / size_of::<AudioObjectID>());
    (status == 0).then_some(ids)
}

fn name(device: AudioObjectID) -> Option<String> {
    let text = read::<*mut CFString>(device, kAudioObjectPropertyName)?;
    // SAFETY: the caller owns the string that this property returns.
    let text = unsafe { CFRetained::from_raw(NonNull::new(text)?) };
    Some(text.to_string())
}

#[cfg(test)]
mod tests;
