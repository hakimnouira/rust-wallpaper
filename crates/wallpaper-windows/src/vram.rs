//! Delay-loaded PDH GPU local VRAM usage monitor.
//!
//! Dynamically loads `pdh.dll` only on the first real query (mirroring Wallpaper Engine's
//! delay-load pattern so runs without a VRAM budget pay zero DLL/init cost) and uses
//! `PdhAddEnglishCounterW` so the `\GPU Local Adapter Memory(*)\Local Usage` counter
//! resolves reliably on every Windows display language.

/// Pure threshold check shared across platforms and unit tests.
pub fn is_vram_over_budget(used_bytes: u64, budget_mb: u32) -> bool {
    budget_mb > 0 && used_bytes > (budget_mb as u64).saturating_mul(1024 * 1024)
}

#[cfg(windows)]
mod platform {
    use std::ffi::c_void;
    use std::ptr;
    use tracing::debug;
    use windows::core::{s, w, PCSTR, PCWSTR};
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    type PdhStatus = u32;
    type PdhHQuery = isize;
    type PdhHCounter = isize;

    const ERROR_SUCCESS: PdhStatus = 0;
    const PDH_MORE_DATA: PdhStatus = 0x8000_07D2;
    const PDH_FMT_LARGE: u32 = 0x0000_0400;

    #[repr(C)]
    #[derive(Clone, Copy)]
    union PdhFmtValueUnion {
        large_value: i64,
        double_value: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct PdhFmtCounterValue {
        c_status: u32,
        _pad: u32,
        value: PdhFmtValueUnion,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct PdhFmtCounterValueItemW {
        sz_name: *mut u16,
        fmt_value: PdhFmtCounterValue,
    }

    type FnPdhOpenQueryW =
        unsafe extern "system" fn(PCWSTR, usize, *mut PdhHQuery) -> PdhStatus;
    type FnPdhAddEnglishCounterW =
        unsafe extern "system" fn(PdhHQuery, PCWSTR, usize, *mut PdhHCounter) -> PdhStatus;
    type FnPdhCollectQueryData = unsafe extern "system" fn(PdhHQuery) -> PdhStatus;
    type FnPdhGetFormattedCounterArrayW = unsafe extern "system" fn(
        PdhHCounter,
        u32,
        *mut u32,
        *mut u32,
        *mut PdhFmtCounterValueItemW,
    ) -> PdhStatus;
    type FnPdhCloseQuery = unsafe extern "system" fn(PdhHQuery) -> PdhStatus;

    struct PdhApi {
        _module: HMODULE,
        open_query: FnPdhOpenQueryW,
        add_english_counter: FnPdhAddEnglishCounterW,
        collect_query_data: FnPdhCollectQueryData,
        get_formatted_array: FnPdhGetFormattedCounterArrayW,
        close_query: FnPdhCloseQuery,
    }

    // Function pointers from loaded system DLL `pdh.dll` are safe to send across threads.
    unsafe impl Send for PdhApi {}

    impl PdhApi {
        unsafe fn load() -> Option<Self> {
            let module = LoadLibraryW(w!("pdh.dll")).ok()?;
            let load_sym = |name: PCSTR| -> Option<*const c_void> {
                GetProcAddress(module, name).map(|f| f as *const c_void)
            };
            let open_query = std::mem::transmute::<*const c_void, FnPdhOpenQueryW>(load_sym(s!(
                "PdhOpenQueryW"
            ))?);
            let add_english_counter =
                std::mem::transmute::<*const c_void, FnPdhAddEnglishCounterW>(load_sym(s!(
                    "PdhAddEnglishCounterW"
                ))?);
            let collect_query_data =
                std::mem::transmute::<*const c_void, FnPdhCollectQueryData>(load_sym(s!(
                    "PdhCollectQueryData"
                ))?);
            let get_formatted_array =
                std::mem::transmute::<*const c_void, FnPdhGetFormattedCounterArrayW>(load_sym(s!(
                    "PdhGetFormattedCounterArrayW"
                ))?);
            let close_query = std::mem::transmute::<*const c_void, FnPdhCloseQuery>(load_sym(s!(
                "PdhCloseQuery"
            ))?);
            Some(Self {
                _module: module,
                open_query,
                add_english_counter,
                collect_query_data,
                get_formatted_array,
                close_query,
            })
        }
    }

    /// Lazily initialized Windows PDH watcher for `\GPU Local Adapter Memory(*)\Local Usage`.
    pub struct GpuVramMonitor {
        api: Option<PdhApi>,
        query: PdhHQuery,
        counter: PdhHCounter,
        init_attempted: bool,
        buf: Vec<u8>,
    }

    impl Default for GpuVramMonitor {
        fn default() -> Self {
            Self::new()
        }
    }

    impl GpuVramMonitor {
        /// Creates an inert monitor; `pdh.dll` is not loaded until [`sample_bytes`] is called.
        pub fn new() -> Self {
            Self {
                api: None,
                query: 0,
                counter: 0,
                init_attempted: false,
                buf: Vec::new(),
            }
        }

        fn ensure_init(&mut self) -> bool {
            if self.init_attempted {
                return self.query != 0 && self.api.is_some();
            }
            self.init_attempted = true;
            unsafe {
                let Some(api) = PdhApi::load() else {
                    debug!("pdh.dll unavailable; falling back to estimated VRAM checks");
                    return false;
                };
                let mut query: PdhHQuery = 0;
                if (api.open_query)(PCWSTR::null(), 0, &mut query) != ERROR_SUCCESS || query == 0 {
                    debug!("PdhOpenQueryW failed; falling back to estimated VRAM checks");
                    return false;
                }
                let mut counter: PdhHCounter = 0;
                let path = w!(r"\GPU Local Adapter Memory(*)\Local Usage");
                let status = (api.add_english_counter)(query, path, 0, &mut counter);
                if status != ERROR_SUCCESS || counter == 0 {
                    debug!(status, "PdhAddEnglishCounterW for GPU VRAM failed");
                    let _ = (api.close_query)(query);
                    return false;
                }
                // Prime the query once (safe for both single-sample and rate counters).
                let _ = (api.collect_query_data)(query);
                self.api = Some(api);
                self.query = query;
                self.counter = counter;
                true
            }
        }

        /// Returns the highest per-adapter local GPU memory usage in bytes, or `None` if unavailable.
        pub fn sample_bytes(&mut self) -> Option<u64> {
            if !self.ensure_init() {
                return None;
            }
            let api = self.api.as_ref()?;
            unsafe {
                if (api.collect_query_data)(self.query) != ERROR_SUCCESS {
                    return None;
                }
                let mut buf_size: u32 = 0;
                let mut item_count: u32 = 0;
                let status = (api.get_formatted_array)(
                    self.counter,
                    PDH_FMT_LARGE,
                    &mut buf_size,
                    &mut item_count,
                    ptr::null_mut(),
                );
                if (status != PDH_MORE_DATA && status != ERROR_SUCCESS) || buf_size == 0 {
                    return None;
                }
                let needed = buf_size as usize;
                if self.buf.len() < needed {
                    self.buf.resize(needed, 0);
                }
                let status = (api.get_formatted_array)(
                    self.counter,
                    PDH_FMT_LARGE,
                    &mut buf_size,
                    &mut item_count,
                    self.buf.as_mut_ptr() as *mut PdhFmtCounterValueItemW,
                );
                if status != ERROR_SUCCESS || item_count == 0 {
                    return None;
                }
                let items = std::slice::from_raw_parts(
                    self.buf.as_ptr() as *const PdhFmtCounterValueItemW,
                    item_count as usize,
                );
                let mut max_usage: u64 = 0;
                let mut seen_valid = false;
                for item in items {
                    if item.fmt_value.c_status == ERROR_SUCCESS {
                        let v = item.fmt_value.value.large_value;
                        if v >= 0 {
                            max_usage = max_usage.max(v as u64);
                            seen_valid = true;
                        }
                    }
                }
                if seen_valid {
                    Some(max_usage)
                } else {
                    None
                }
            }
        }
    }

    impl Drop for GpuVramMonitor {
        fn drop(&mut self) {
            if self.query != 0 {
                if let Some(api) = self.api.as_ref() {
                    unsafe {
                        let _ = (api.close_query)(self.query);
                    }
                }
                self.query = 0;
            }
        }
    }
}

#[cfg(not(windows))]
mod platform {
    #[derive(Debug, Default)]
    pub struct GpuVramMonitor;
    impl GpuVramMonitor {
        pub fn new() -> Self {
            Self
        }
        pub fn sample_bytes(&mut self) -> Option<u64> {
            None
        }
    }
}

pub use platform::GpuVramMonitor;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vram_budget_threshold_check() {
        let one_gb = 1024u64 * 1024 * 1024;
        assert!(!is_vram_over_budget(one_gb, 0));
        assert!(!is_vram_over_budget(one_gb, 1024));
        assert!(is_vram_over_budget(one_gb + 1, 1024));
    }

    #[test]
    fn live_vram_monitor_is_safe_and_non_panicking() {
        let mut mon = GpuVramMonitor::new();
        // Calling sample_bytes must never panic even on headless/CI GPUs.
        let _ = mon.sample_bytes();
    }
}
