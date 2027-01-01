//! Lightweight Windows Core Audio endpoint inspection and volume/mute control.
//!
//! Adapted from Zebar's `providers/audio/audio_provider.rs` without spawning a
//! permanent COM listener thread: callers invoke query/set functions on demand,
//! and [`AudioChangeDebouncer`] provides the same 25 ms batching delay so rapid
//! volume slider updates do not spam overlay redraws.

use std::time::{Duration, Instant};

/// Batch delay matching Zebar's `audio_provider.rs` debounce window.
pub const AUDIO_BATCH_DELAY: Duration = Duration::from_millis(25);

/// Snapshot of a single active Windows audio endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioDeviceInfo {
    pub id: String,
    pub name: String,
    pub is_playback: bool,
    pub volume_pct: u8,
    pub is_muted: bool,
    pub is_default: bool,
}

/// Coalesces rapid audio volume/mute events into at most one emission per `delay`.
#[derive(Debug)]
pub struct AudioChangeDebouncer {
    delay: Duration,
    last_emit: Option<Instant>,
    pending: bool,
}

impl AudioChangeDebouncer {
    pub fn new(delay: Duration) -> Self {
        Self {
            delay,
            last_emit: None,
            pending: false,
        }
    }

    pub fn with_default_delay() -> Self {
        Self::new(AUDIO_BATCH_DELAY)
    }

    /// Records an incoming change. Returns `true` if the caller should emit immediately.
    pub fn on_event(&mut self, now: Instant) -> bool {
        match self.last_emit {
            None => {
                self.last_emit = Some(now);
                self.pending = false;
                true
            }
            Some(prev) if now.duration_since(prev) >= self.delay => {
                self.last_emit = Some(now);
                self.pending = false;
                true
            }
            Some(_) => {
                self.pending = true;
                false
            }
        }
    }

    /// Flushes a queued change once `delay` has elapsed. Returns `true` when emitted.
    pub fn poll_flush(&mut self, now: Instant) -> bool {
        if self.pending
            && self
                .last_emit
                .is_none_or(|p| now.duration_since(p) >= self.delay)
        {
            self.last_emit = Some(now);
            self.pending = false;
            true
        } else {
            false
        }
    }

    pub fn has_pending(&self) -> bool {
        self.pending
    }
}

#[cfg(windows)]
#[allow(non_snake_case)]
mod imp {
    use super::AudioDeviceInfo;
    use windows::core::{Interface, GUID, HSTRING};
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        eAll, eCapture, eMultimedia, eRender, IMMDevice, IMMDeviceEnumerator, IMMEndpoint,
        MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
        STGM_READ,
    };

    /// `CLSID_PolicyConfigClient` — undocumented but present since Windows 7.
    const CLSID_POLICY_CONFIG_CLIENT: GUID =
        GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

    /// Minimal `IPolicyConfig` surface (only `SetDefaultEndpoint` is used). The full
    /// vtable must be declared in order so the slot index matches the COM object.
    /// Method names intentionally mirror the COM vtable casing (PascalCase).
    #[windows::core::interface("f8679f50-850a-41cf-9c72-430f290290c8")]
    unsafe trait IPolicyConfig: windows::core::IUnknown {
        unsafe fn GetMixFormat(
            &self,
            device_id: *const u16,
            format: *mut *mut core::ffi::c_void,
        ) -> windows::core::HRESULT;
        unsafe fn GetDeviceFormat(
            &self,
            device_id: *const u16,
            default: i32,
            format: *mut *mut core::ffi::c_void,
        ) -> windows::core::HRESULT;
        unsafe fn ResetDeviceFormat(&self, device_id: *const u16) -> windows::core::HRESULT;
        unsafe fn SetDeviceFormat(
            &self,
            device_id: *const u16,
            endpoint: *mut core::ffi::c_void,
            mix: *mut core::ffi::c_void,
        ) -> windows::core::HRESULT;
        unsafe fn GetProcessingPeriod(
            &self,
            device_id: *const u16,
            default: i32,
            min: *mut i64,
            max: *mut i64,
        ) -> windows::core::HRESULT;
        unsafe fn SetProcessingPeriod(
            &self,
            device_id: *const u16,
            period: *const i64,
        ) -> windows::core::HRESULT;
        unsafe fn GetShareMode(
            &self,
            device_id: *const u16,
            mode: *mut i32,
        ) -> windows::core::HRESULT;
        unsafe fn SetShareMode(
            &self,
            device_id: *const u16,
            mode: *const i32,
        ) -> windows::core::HRESULT;
        unsafe fn GetPropertyValue(
            &self,
            device_id: *const u16,
            key: *const GUID,
            value: *mut core::ffi::c_void,
        ) -> windows::core::HRESULT;
        unsafe fn SetPropertyValue(
            &self,
            device_id: *const u16,
            key: *const GUID,
            value: *const core::ffi::c_void,
        ) -> windows::core::HRESULT;
        unsafe fn SetDefaultEndpoint(
            &self,
            device_id: *const u16,
            role: i32,
        ) -> windows::core::HRESULT;
        unsafe fn SetEndpointVisibility(
            &self,
            device_id: *const u16,
            visible: i32,
        ) -> windows::core::HRESULT;
    }

    struct ComScope {
        should_uninit: bool,
    }

    impl ComScope {
        fn init() -> Self {
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            // S_OK (0) and S_FALSE (1) require balanced CoUninitialize.
            Self {
                should_uninit: hr.is_ok(),
            }
        }
    }

    impl Drop for ComScope {
        fn drop(&mut self) {
            if self.should_uninit {
                unsafe { CoUninitialize() };
            }
        }
    }

    fn enumerator() -> Result<IMMDeviceEnumerator, String> {
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
            .map_err(|e| format!("MMDeviceEnumerator failed: {e}"))
    }

    fn default_id(enumerator: &IMMDeviceEnumerator, playback: bool) -> Option<String> {
        let flow = if playback { eRender } else { eCapture };
        let dev = unsafe { enumerator.GetDefaultAudioEndpoint(flow, eMultimedia) }.ok()?;
        unsafe { dev.GetId().ok()?.to_string().ok() }
    }

    fn device_name(dev: &IMMDevice) -> String {
        let Ok(store) = (unsafe { dev.OpenPropertyStore(STGM_READ) }) else {
            return "Audio Device".to_string();
        };
        unsafe { store.GetValue(&PKEY_Device_FriendlyName) }
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "Audio Device".to_string())
    }

    fn read_endpoint_volume(dev: &IMMDevice) -> Result<(IAudioEndpointVolume, u8, bool), String> {
        let vol = unsafe { dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }
            .map_err(|e| format!("Activate IAudioEndpointVolume failed: {e}"))?;
        let level = unsafe { vol.GetMasterVolumeLevelScalar() }
            .map_err(|e| format!("GetMasterVolumeLevelScalar failed: {e}"))?;
        let muted = unsafe { vol.GetMute() }
            .map(|b| b.as_bool())
            .unwrap_or(false);
        let pct = (level.clamp(0.0, 1.0) * 100.0).round() as u8;
        Ok((vol, pct, muted))
    }

    fn target_device(
        enumerator: &IMMDeviceEnumerator,
        device_id: Option<&str>,
        playback: bool,
    ) -> Result<IMMDevice, String> {
        if let Some(id) = device_id {
            unsafe { enumerator.GetDevice(&HSTRING::from(id)) }
                .map_err(|e| format!("Audio device not found: {e}"))
        } else {
            let flow = if playback { eRender } else { eCapture };
            unsafe { enumerator.GetDefaultAudioEndpoint(flow, eMultimedia) }
                .map_err(|e| format!("No default audio endpoint: {e}"))
        }
    }

    pub fn list_audio_devices() -> Result<Vec<AudioDeviceInfo>, String> {
        let _com = ComScope::init();
        let en = enumerator()?;
        let def_play = default_id(&en, true);
        let def_rec = default_id(&en, false);

        let col = unsafe { en.EnumAudioEndpoints(eAll, DEVICE_STATE_ACTIVE) }
            .map_err(|e| format!("EnumAudioEndpoints failed: {e}"))?;
        let count = unsafe { col.GetCount() }.unwrap_or(0);
        let mut out = Vec::with_capacity(count as usize);

        for i in 0..count {
            let Ok(dev) = (unsafe { col.Item(i) }) else {
                continue;
            };
            let Ok(id) = (unsafe { dev.GetId().and_then(|p| p.to_string().map_err(Into::into)) })
            else {
                continue;
            };
            let is_playback = dev
                .cast::<IMMEndpoint>()
                .and_then(|ep| unsafe { ep.GetDataFlow() })
                .map(|flow| flow != eCapture)
                .unwrap_or(true);
            let Ok((_, volume_pct, is_muted)) = read_endpoint_volume(&dev) else {
                continue;
            };
            let is_default = if is_playback {
                def_play.as_deref() == Some(id.as_str())
            } else {
                def_rec.as_deref() == Some(id.as_str())
            };
            out.push(AudioDeviceInfo {
                id,
                name: device_name(&dev),
                is_playback,
                volume_pct,
                is_muted,
                is_default,
            });
        }

        Ok(out)
    }

    pub fn get_default_volume_for(playback: bool) -> Result<(u8, bool), String> {
        let _com = ComScope::init();
        let en = enumerator()?;
        let dev = target_device(&en, None, playback)?;
        let (_, pct, muted) = read_endpoint_volume(&dev)?;
        Ok((pct, muted))
    }

    pub fn set_device_volume_for(
        device_id: Option<&str>,
        playback: bool,
        pct: u8,
    ) -> Result<(), String> {
        let _com = ComScope::init();
        let en = enumerator()?;
        let dev = target_device(&en, device_id, playback)?;
        let (vol, _, _) = read_endpoint_volume(&dev)?;
        let scalar = (pct.min(100) as f32) / 100.0;
        unsafe { vol.SetMasterVolumeLevelScalar(scalar, &GUID::zeroed()) }
            .map_err(|e| format!("SetMasterVolumeLevelScalar failed: {e}"))
    }

    pub fn set_device_mute_for(
        device_id: Option<&str>,
        playback: bool,
        muted: bool,
    ) -> Result<(), String> {
        let _com = ComScope::init();
        let en = enumerator()?;
        let dev = target_device(&en, device_id, playback)?;
        let (vol, _, _) = read_endpoint_volume(&dev)?;
        unsafe { vol.SetMute(muted, &GUID::zeroed()) }.map_err(|e| format!("SetMute failed: {e}"))
    }

    /// Switches the system default endpoint for the console, multimedia and
    /// communications roles using the (undocumented but stable) `IPolicyConfig` COM interface.
    pub fn set_default_device(device_id: &str, playback: bool) -> Result<(), String> {
        let _com = ComScope::init();
        let policy: IPolicyConfig =
            unsafe { CoCreateInstance(&CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_ALL) }
                .map_err(|e| format!("PolicyConfig client unavailable: {e}"))?;
        // Confirm the endpoint exists and matches the requested data flow before switching.
        let en = enumerator()?;
        let dev = unsafe { en.GetDevice(&HSTRING::from(device_id)) }
            .map_err(|e| format!("Audio device not found: {e}"))?;
        let is_playback = dev
            .cast::<IMMEndpoint>()
            .and_then(|ep| unsafe { ep.GetDataFlow() })
            .map(|flow| flow != eCapture)
            .unwrap_or(true);
        if is_playback != playback {
            return Err("Audio device data flow mismatch".to_string());
        }

        let wide: Vec<u16> = device_id.encode_utf16().chain(std::iter::once(0)).collect();
        for role in [0i32, 1, 2] {
            let hr = unsafe { policy.SetDefaultEndpoint(wide.as_ptr(), role) };
            if hr.is_err() {
                return Err(format!("SetDefaultEndpoint(role={role}) failed: {hr:?}"));
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
pub fn list_audio_devices() -> Result<Vec<AudioDeviceInfo>, String> {
    imp::list_audio_devices()
}

#[cfg(not(windows))]
pub fn list_audio_devices() -> Result<Vec<AudioDeviceInfo>, String> {
    Ok(Vec::new())
}

#[cfg(windows)]
pub fn get_default_volume() -> Result<(u8, bool), String> {
    imp::get_default_volume_for(true)
}

#[cfg(not(windows))]
pub fn get_default_volume() -> Result<(u8, bool), String> {
    Err("Audio control is only supported on Windows".to_string())
}

#[cfg(windows)]
pub fn set_default_volume(pct: u8) -> Result<(), String> {
    imp::set_device_volume_for(None, true, pct)
}

#[cfg(not(windows))]
pub fn set_default_volume(_pct: u8) -> Result<(), String> {
    Err("Audio control is only supported on Windows".to_string())
}

#[cfg(windows)]
pub fn set_default_mute(muted: bool) -> Result<(), String> {
    imp::set_device_mute_for(None, true, muted)
}

#[cfg(not(windows))]
pub fn set_default_mute(_muted: bool) -> Result<(), String> {
    Err("Audio control is only supported on Windows".to_string())
}

#[cfg(windows)]
pub fn set_device_volume(device_id: &str, pct: u8) -> Result<(), String> {
    imp::set_device_volume_for(Some(device_id), true, pct)
}

#[cfg(not(windows))]
pub fn set_device_volume(_device_id: &str, _pct: u8) -> Result<(), String> {
    Err("Audio control is only supported on Windows".to_string())
}

#[cfg(windows)]
pub fn set_device_mute(device_id: &str, muted: bool) -> Result<(), String> {
    imp::set_device_mute_for(Some(device_id), true, muted)
}

#[cfg(not(windows))]
pub fn set_device_mute(_device_id: &str, _muted: bool) -> Result<(), String> {
    Err("Audio control is only supported on Windows".to_string())
}

/// Default playback (`true`) or recording (`false`) endpoint volume + mute state.
#[cfg(windows)]
pub fn get_default_volume_for(playback: bool) -> Result<(u8, bool), String> {
    imp::get_default_volume_for(playback)
}

#[cfg(not(windows))]
pub fn get_default_volume_for(_playback: bool) -> Result<(u8, bool), String> {
    Err("Audio control is only supported on Windows".to_string())
}

/// Sets the default playback (`true`) or recording (`false`) endpoint volume.
#[cfg(windows)]
pub fn set_default_volume_for(playback: bool, pct: u8) -> Result<(), String> {
    imp::set_device_volume_for(None, playback, pct)
}

#[cfg(not(windows))]
pub fn set_default_volume_for(_playback: bool, _pct: u8) -> Result<(), String> {
    Err("Audio control is only supported on Windows".to_string())
}

/// Sets mute on the default playback (`true`) or recording (`false`) endpoint.
#[cfg(windows)]
pub fn set_default_mute_for(playback: bool, muted: bool) -> Result<(), String> {
    imp::set_device_mute_for(None, playback, muted)
}

#[cfg(not(windows))]
pub fn set_default_mute_for(_playback: bool, _muted: bool) -> Result<(), String> {
    Err("Audio control is only supported on Windows".to_string())
}

/// Switches the Windows default endpoint (all roles) to `device_id`.
#[cfg(windows)]
pub fn set_default_device(device_id: &str, playback: bool) -> Result<(), String> {
    imp::set_default_device(device_id, playback)
}

#[cfg(not(windows))]
pub fn set_default_device(_device_id: &str, _playback: bool) -> Result<(), String> {
    Err("Audio control is only supported on Windows".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debouncer_coalesces_events_within_25ms_window() {
        let t0 = Instant::now();
        let mut debouncer = AudioChangeDebouncer::with_default_delay();

        assert!(debouncer.on_event(t0));
        assert!(!debouncer.has_pending());

        // Rapid drag events inside 25 ms window queue instead of emitting immediately.
        assert!(!debouncer.on_event(t0 + Duration::from_millis(5)));
        assert!(!debouncer.on_event(t0 + Duration::from_millis(12)));
        assert!(debouncer.has_pending());
        assert!(!debouncer.poll_flush(t0 + Duration::from_millis(20)));

        // Flush succeeds once the full 25 ms delay elapses.
        assert!(debouncer.poll_flush(t0 + Duration::from_millis(25)));
        assert!(!debouncer.has_pending());
        assert!(!debouncer.poll_flush(t0 + Duration::from_millis(50)));
    }

    #[cfg(windows)]
    #[test]
    fn enumerates_endpoints_and_rejects_flow_mismatch() {
        // Run on a dedicated thread so COM apartment state is fully isolated from the other
        // tests (which may initialize COM with a different model in parallel).
        std::thread::spawn(|| {
            let devices = list_audio_devices().expect("list audio devices");
            // Every snapshot should carry a non-empty id and a sane volume level.
            for dev in &devices {
                assert!(!dev.id.is_empty());
                assert!(dev.volume_pct <= 100);
            }
            // Mismatched data flow must be rejected before touching COM state.
            if let Some(capture) = devices.iter().find(|d| !d.is_playback) {
                assert!(set_default_device(&capture.id, true).is_err());
            }
            // An unknown endpoint id must fail cleanly rather than crash.
            assert!(set_default_device("not-a-real-endpoint-id", true).is_err());
        })
        .join()
        .expect("audio enumeration thread panicked");
    }

    /// Exercises the `IPolicyConfig::SetDefaultEndpoint` vtable layout by re-selecting the
    /// endpoint that is already the system default. Re-selecting the current default is a
    /// no-op for the audio graph, but `SetDefaultEndpoint` still raises device-change
    /// notifications, so this test is opt-in (`--ignored`) to avoid racing with the other
    /// tests that read the endpoint enumerator in parallel.
    #[cfg(windows)]
    #[test]
    #[ignore = "fires Core Audio device-change notifications; run with --ignored"]
    fn reassigns_current_default_device() {
        let devices = list_audio_devices().expect("list audio devices");
        if let Some(default_playback) = devices.iter().find(|d| d.is_playback && d.is_default) {
            set_default_device(&default_playback.id, true)
                .expect("re-selecting the current default playback device should succeed");
            let after = list_audio_devices().expect("list after switch");
            assert!(after
                .iter()
                .any(|d| d.id == default_playback.id && d.is_default));
        }
    }
}
