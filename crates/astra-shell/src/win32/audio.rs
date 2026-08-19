//! Per-application volume through WASAPI audio sessions.
//!
//! Every call here creates and drops its own COM objects. Sessions come and go
//! constantly, so caching them means holding references to dead processes; a
//! fresh enumeration at the bar's refresh rate is cheap enough.

use windows::core::{Interface, PCWSTR};
use windows::Win32::Media::Audio::{
    eMultimedia, eRender, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator,
    ISimpleAudioVolume, MMDeviceEnumerator,
};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

use super::process_name_of_pid;

/// One application currently playing audio.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioSession {
    /// Process id, used as the stable identity of the session.
    pub pid: u32,
    pub name: String,
    pub volume: f32,
    pub muted: bool,
}

/// Master output device volume.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MasterVolume {
    pub volume: f32,
    pub muted: bool,
}

impl Default for MasterVolume {
    fn default() -> Self {
        Self { volume: 0.0, muted: false }
    }
}

fn endpoint() -> windows::core::Result<windows::Win32::Media::Audio::IMMDevice> {
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia)
    }
}

pub fn master_volume() -> MasterVolume {
    read_master().unwrap_or_default()
}

fn read_master() -> windows::core::Result<MasterVolume> {
    unsafe {
        let volume: IAudioEndpointVolume = endpoint()?.Activate(CLSCTX_ALL, None)?;
        Ok(MasterVolume {
            volume: volume.GetMasterVolumeLevelScalar()?,
            muted: volume.GetMute()?.as_bool(),
        })
    }
}

pub fn set_master_volume(level: f32) {
    unsafe {
        let Ok(device) = endpoint() else { return };
        let Ok(volume) = device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) else { return };
        let _ = volume.SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), std::ptr::null());
    }
}

pub fn set_master_muted(muted: bool) {
    unsafe {
        let Ok(device) = endpoint() else { return };
        let Ok(volume) = device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) else { return };
        let _ = volume.SetMute(muted, std::ptr::null());
    }
}

/// Applications with an active audio session, sorted by name.
pub fn sessions() -> Vec<AudioSession> {
    let mut found = enumerate_sessions().unwrap_or_default();
    found.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    found.dedup_by_key(|session| session.pid);
    found
}

fn enumerate_sessions() -> windows::core::Result<Vec<AudioSession>> {
    unsafe {
        let manager: IAudioSessionManager2 = endpoint()?.Activate(CLSCTX_ALL, None)?;
        let list = manager.GetSessionEnumerator()?;

        let mut found = Vec::new();
        for index in 0..list.GetCount()? {
            let Ok(control) = list.GetSession(index) else { continue };
            let Ok(control) = control.cast::<IAudioSessionControl2>() else { continue };

            // IsSystemSoundsSession returns S_OK when it is, S_FALSE when it
            // is not, so the HRESULT has to be compared exactly.
            if control.IsSystemSoundsSession() == windows::Win32::Foundation::S_OK {
                continue;
            }
            let Ok(pid) = control.GetProcessId() else { continue };
            let Ok(volume) = control.cast::<ISimpleAudioVolume>() else { continue };

            found.push(AudioSession {
                pid,
                name: display_name(&control, pid),
                volume: volume.GetMasterVolume().unwrap_or(0.0),
                muted: volume.GetMute().map(|m| m.as_bool()).unwrap_or(false),
            });
        }
        Ok(found)
    }
}

fn display_name(control: &IAudioSessionControl2, pid: u32) -> String {
    unsafe {
        // Most apps leave DisplayName empty, so fall back to the process name.
        if let Ok(name) = control.GetDisplayName() {
            let text = pcwstr_to_string(name);
            if !text.trim().is_empty() {
                return text;
            }
        }
    }
    process_name_of_pid(pid)
        .map(|name| name.trim_end_matches(".exe").to_owned())
        .unwrap_or_else(|| format!("pid {pid}"))
}

unsafe fn pcwstr_to_string(text: windows::core::PWSTR) -> String {
    if text.is_null() {
        return String::new();
    }
    let value = PCWSTR(text.0).to_string().unwrap_or_default();
    windows::Win32::System::Com::CoTaskMemFree(Some(text.0 as *const _));
    value
}

pub fn set_session_volume(pid: u32, level: f32) {
    with_session(pid, |volume| unsafe {
        let _ = volume.SetMasterVolume(level.clamp(0.0, 1.0), std::ptr::null());
    });
}

pub fn set_session_muted(pid: u32, muted: bool) {
    with_session(pid, |volume| unsafe {
        let _ = volume.SetMute(muted, std::ptr::null());
    });
}

fn with_session(pid: u32, apply: impl Fn(&ISimpleAudioVolume)) {
    unsafe {
        let Ok(device) = endpoint() else { return };
        let Ok(manager) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
            return;
        };
        let Ok(list) = manager.GetSessionEnumerator() else { return };
        let Ok(count) = list.GetCount() else { return };

        for index in 0..count {
            let Ok(control) = list.GetSession(index) else { continue };
            let Ok(control) = control.cast::<IAudioSessionControl2>() else { continue };
            if control.GetProcessId().is_ok_and(|found| found == pid) {
                if let Ok(volume) = control.cast::<ISimpleAudioVolume>() {
                    apply(&volume);
                }
                return;
            }
        }
    }
}
