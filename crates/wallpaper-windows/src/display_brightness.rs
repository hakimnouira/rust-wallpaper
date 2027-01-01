//! Display brightness query/control through WMI's `ROOT\WMI` namespace.
//!
//! Uses `WmiMonitorBrightness` (read) and `WmiMonitorBrightnessMethods.WmiSetBrightness`
//! (write), mirroring Way-Edges' backlight slider behaviour. Only internal panels
//! (laptops, tablets, all-in-ones) expose these classes; desktops return an error and
//! callers fall back gracefully.
//!
//! WMI calls are comparatively slow (tens of milliseconds, more on first connect), so
//! [`BrightnessPoller`] performs them on a dedicated low-frequency thread and exposes the
//! latest reading through a cheap mutex snapshot for the daemon loop.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Poll cadence for the background brightness reader.
pub const BRIGHTNESS_POLL_INTERVAL: Duration = Duration::from_secs(2);

/// Formats a brightness level for widget display (e.g. `72%`).
pub fn format_brightness_pct(pct: u8) -> String {
    format!("{}%", pct.min(100))
}

/// Maps a normalized `0.0..=1.0` slider position to a 0..=100 brightness percentage.
pub fn brightness_from_slider(t: f32) -> u8 {
    (t.clamp(0.0, 1.0) * 100.0).round() as u8
}

/// Background WMI brightness reader. Spawns a single thread on first enable and idles
/// (without polling WMI) while disabled.
#[derive(Debug)]
pub struct BrightnessPoller {
    latest: Arc<Mutex<Option<u8>>>,
    wanted: Arc<AtomicBool>,
    started: bool,
}

impl Default for BrightnessPoller {
    fn default() -> Self {
        Self::new()
    }
}

impl BrightnessPoller {
    pub fn new() -> Self {
        Self {
            latest: Arc::new(Mutex::new(None)),
            wanted: Arc::new(AtomicBool::new(false)),
            started: false,
        }
    }

    /// Enables/disables background polling, spawning the reader thread on first enable.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.wanted.store(enabled, Ordering::Relaxed);
        if enabled && !self.started {
            self.started = true;
            let latest = Arc::clone(&self.latest);
            let wanted = Arc::clone(&self.wanted);
            let _ = std::thread::Builder::new()
                .name("rw-brightness".to_string())
                .spawn(move || loop {
                    if wanted.load(Ordering::Relaxed) {
                        match get_brightness() {
                            Ok(level) => {
                                if let Ok(mut guard) = latest.lock() {
                                    *guard = Some(level);
                                }
                            }
                            Err(_) => {
                                // Unsupported display: remember the negative result once so
                                // the UI can show "Not supported" without hammering WMI.
                                if let Ok(mut guard) = latest.lock() {
                                    if guard.is_none() {
                                        *guard = Some(u8::MAX);
                                    }
                                }
                            }
                        }
                    }
                    std::thread::sleep(BRIGHTNESS_POLL_INTERVAL);
                });
        }
    }

    /// Returns the latest polled brightness (`None` while unsupported or not yet sampled).
    pub fn latest(&self) -> Option<u8> {
        self.latest
            .lock()
            .ok()
            .and_then(|g| *g)
            .filter(|v| *v <= 100)
    }

    /// Updates the cached value immediately after a successful write.
    pub fn set_cached(&self, level: u8) {
        if let Ok(mut guard) = self.latest.lock() {
            *guard = Some(level.min(100));
        }
    }
}

#[cfg(windows)]
mod imp {
    use windows::core::w;
    use windows::core::{BSTR, GUID, VARIANT};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_DEFAULT, RPC_C_IMP_LEVEL_IMPERSONATE,
    };
    use windows::Win32::System::Wmi::{
        IWbemClassObject, IWbemLocator, IWbemServices, WBEM_FLAG_FORWARD_ONLY,
        WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_GENERIC_FLAG_TYPE, WBEM_INFINITE,
    };

    /// `CLSID_WbemLocator` — the windows crate does not expose this coclass constant.
    const CLSID_WBEM_LOCATOR: GUID = GUID::from_u128(0x4590f811_1d3a_11d0_891f_00aa004b2e24);
    const RPC_C_AUTHN_WINNT: u32 = 10;
    const WMI_NAMESPACE: &str = "ROOT\\WMI";

    struct ComScope {
        should_uninit: bool,
    }

    impl ComScope {
        fn init() -> Self {
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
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

    fn connect() -> Result<IWbemServices, String> {
        let locator: IWbemLocator =
            unsafe { CoCreateInstance(&CLSID_WBEM_LOCATOR, None, CLSCTX_INPROC_SERVER) }
                .map_err(|e| format!("WbemLocator failed: {e}"))?;
        let empty = BSTR::new();
        let services: IWbemServices = unsafe {
            locator.ConnectServer(
                &BSTR::from(WMI_NAMESPACE),
                &empty,
                &empty,
                &empty,
                0,
                &empty,
                None,
            )
        }
        .map_err(|e| format!("WMI ConnectServer failed: {e}"))?;
        unsafe {
            CoSetProxyBlanket(
                &services,
                RPC_C_AUTHN_WINNT,
                0,
                None,
                RPC_C_AUTHN_LEVEL_DEFAULT,
                RPC_C_IMP_LEVEL_IMPERSONATE,
                None,
                EOAC_NONE,
            )
        }
        .map_err(|e| format!("CoSetProxyBlanket failed: {e}"))?;
        Ok(services)
    }

    pub fn get_brightness() -> Result<u8, String> {
        let _com = ComScope::init();
        let services = connect()?;
        let flags =
            WBEM_GENERIC_FLAG_TYPE(WBEM_FLAG_FORWARD_ONLY.0 | WBEM_FLAG_RETURN_IMMEDIATELY.0);
        let enumerator = unsafe {
            services.ExecQuery(
                &BSTR::from("WQL"),
                &BSTR::from("SELECT CurrentBrightness FROM WmiMonitorBrightness"),
                flags,
                None,
            )
        }
        .map_err(|e| format!("WMI brightness query failed: {e}"))?;

        let mut objects = [None::<IWbemClassObject>];
        let mut returned = 0u32;
        let _ = unsafe { enumerator.Next(WBEM_INFINITE, &mut objects, &mut returned) };
        let Some(obj) = objects[0].as_ref() else {
            return Err("No WmiMonitorBrightness instance found".to_string());
        };
        let mut value = VARIANT::new();
        unsafe { obj.Get(w!("CurrentBrightness"), 0, &mut value, None, None) }
            .map_err(|e| format!("Read CurrentBrightness failed: {e}"))?;
        let level = i32::try_from(&value)
            .map_err(|e| format!("Unexpected CurrentBrightness variant: {e}"))?;
        Ok(level.clamp(0, 100) as u8)
    }

    pub fn set_brightness(pct: u8) -> Result<(), String> {
        let _com = ComScope::init();
        let services = connect()?;
        let level = i32::from(pct.min(100));
        unsafe {
            let mut class: Option<IWbemClassObject> = None;
            services
                .GetObject(
                    &BSTR::from("WmiMonitorBrightnessMethods"),
                    WBEM_GENERIC_FLAG_TYPE(0),
                    None,
                    Some(&mut class as *mut Option<IWbemClassObject>),
                    None,
                )
                .map_err(|e| format!("WMI GetObject failed: {e}"))?;
            let class = class.ok_or_else(|| "WmiMonitorBrightnessMethods not found".to_string())?;
            let in_params = class
                .SpawnInstance(0)
                .map_err(|e| format!("SpawnInstance failed: {e}"))?;
            let timeout = VARIANT::from(0i32);
            let brightness = VARIANT::from(level);
            in_params
                .Put(w!("Timeout"), 0, &timeout, 0)
                .map_err(|e| format!("Set Timeout param failed: {e}"))?;
            in_params
                .Put(w!("Brightness"), 0, &brightness, 0)
                .map_err(|e| format!("Set Brightness param failed: {e}"))?;
            services
                .ExecMethod(
                    &BSTR::from("WmiMonitorBrightnessMethods"),
                    &BSTR::from("WmiSetBrightness"),
                    WBEM_GENERIC_FLAG_TYPE(0),
                    None,
                    &in_params,
                    None,
                    None,
                )
                .map_err(|e| format!("WmiSetBrightness failed: {e}"))?;
        }
        Ok(())
    }
}

#[cfg(windows)]
pub fn get_brightness() -> Result<u8, String> {
    imp::get_brightness()
}

#[cfg(not(windows))]
pub fn get_brightness() -> Result<u8, String> {
    Err("Display brightness is only supported on Windows".to_string())
}

#[cfg(windows)]
pub fn set_brightness(pct: u8) -> Result<(), String> {
    imp::set_brightness(pct)
}

#[cfg(not(windows))]
pub fn set_brightness(_pct: u8) -> Result<(), String> {
    Err("Display brightness is only supported on Windows".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_and_formatter_clamp_to_valid_range() {
        assert_eq!(brightness_from_slider(0.0), 0);
        assert_eq!(brightness_from_slider(0.5), 50);
        assert_eq!(brightness_from_slider(1.4), 100);
        assert_eq!(brightness_from_slider(-0.2), 0);
        assert_eq!(format_brightness_pct(140), "100%");
        assert_eq!(format_brightness_pct(37), "37%");
    }

    #[test]
    fn poller_starts_disabled_and_reports_no_value() {
        let mut poller = BrightnessPoller::new();
        poller.set_enabled(false);
        assert_eq!(poller.latest(), None);
        poller.set_cached(64);
        assert_eq!(poller.latest(), Some(64));
        poller.set_cached(200);
        assert_eq!(poller.latest(), Some(100));
    }
}
