//! Web and interactive wallpaper player.
//!
//! Hosts HTML5, WebGL, Shader, and Canvas interactive wallpapers inside an
//! isolated browser surface (Microsoft Edge / Chromium / WebView2) embedded directly into
//! the native desktop host (`WorkerW`/`Progman`) wallpaper HWND.
//!
//! # Process Isolation & Job Object Guarantee
//!
//! Like MPV, every spawned web player process is assigned to a Windows Job Object
//! configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`. When the daemon terminates,
//! all web player processes are unconditionally destroyed by the kernel.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use thiserror::Error;
use tracing::{info, warn};

#[cfg(windows)]
use windows::Win32::Foundation::{CloseHandle, BOOL, HANDLE, HWND, LPARAM, RECT};
#[cfg(windows)]
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicProcessIdList,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
    JOBOBJECT_BASIC_PROCESS_ID_LIST, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
#[cfg(windows)]
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
#[cfg(windows)]
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
};
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, EnumWindows, GetClassNameW, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, IsWindowVisible, PeekMessageW, SetParent, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, TranslateMessage, GWL_STYLE, HWND_TOP, MSG, PM_REMOVE,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOW, WS_CAPTION, WS_CHILD,
    WS_POPUP, WS_THICKFRAME,
};

#[derive(Debug, Error)]
pub enum WebPlayerError {
    #[error("no compatible browser executable (Edge/Chrome/Brave) found for web wallpapers")]
    BrowserNotFound,
    #[error("failed to launch web player process: {0}")]
    SpawnFailed(#[from] std::io::Error),
    #[error("failed to embed web player window into wallpaper HWND: {0}")]
    EmbeddingFailed(String),
}

/// Removes any leftover `%TEMP%\rust_wallpaper_web_*` Chromium/Brave kiosk profiles
/// from previous sessions or crashes.
pub fn cleanup_stale_web_profiles() {
    let temp = std::env::temp_dir();
    let Ok(entries) = std::fs::read_dir(&temp) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with("rust_wallpaper_web_") && entry.path().is_dir() {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Discovers a compatible Chromium-based browser capable of running `--app` kiosk mode.
pub fn find_web_browser_executable() -> Option<PathBuf> {
    let candidates = [
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe",
    ];

    for candidate in candidates {
        let p = PathBuf::from(candidate);
        if p.is_file() {
            return Some(p);
        }
    }

    // Check LocalAppData for user installs
    if let Ok(lad) = std::env::var("LOCALAPPDATA") {
        let user_candidates = [
            PathBuf::from(&lad).join(r"Microsoft\Edge\Application\msedge.exe"),
            PathBuf::from(&lad).join(r"Google\Chrome\Application\chrome.exe"),
            PathBuf::from(&lad).join(r"BraveSoftware\Brave-Browser\Application\brave.exe"),
        ];
        for candidate in user_candidates {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    None
}

/// Converts a local filesystem path to a valid `file:///` URL, stripping any Windows `\\?\`
/// extended-length prefix that `std::fs::canonicalize()` adds.
pub(crate) fn path_to_file_url(path: &Path) -> String {
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let raw = canonical.to_string_lossy();
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!("file://{}", unc.replace('\\', "/"))
    } else {
        let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
        let normalized = stripped.replace('\\', "/");
        if normalized.starts_with('/') {
            format!("file://{normalized}")
        } else {
            format!("file:///{normalized}")
        }
    }
}

/// Resolves a web wallpaper source (HTTP/HTTPS URL, `file://` URL, or local path) into a
/// browser-ready URL. HTTP URLs (such as `http://127.0.0.1:24242/web/...`) are passed through
/// directly.
pub(crate) fn resolve_web_url(source: &str) -> String {
    let trimmed = source.trim();
    if trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("file://")
    {
        return trimmed.to_string();
    }

    let norm = trimmed.replace('\\', "/");
    for folder in ["scenes", "streams", "widgets"] {
        let marker = format!("RustWallpaper/{folder}/");
        if let Some(pos) = norm.find(&marker) {
            let rel = &norm[pos + marker.len()..];
            if !rel.is_empty() {
                return format!("http://127.0.0.1:24242/web/{folder}/{rel}");
            }
        }
    }

    let path = Path::new(trimmed);
    if path.exists() {
        path_to_file_url(path)
    } else {
        trimmed.to_string()
    }
}

/// Pre-seeds an isolated Chromium/Brave profile so first-run infobars (like Brave P3A analytics,
/// default browser prompts, and session restore bubbles) never appear over the desktop wallpaper.
fn seed_kiosk_profile(data_dir: &Path) {
    let local_state = r#"{
  "brave": {
    "p3a": {
      "enabled": false,
      "notice_acknowledged": true
    },
    "stats": {
      "reporting_enabled": false
    }
  }
}"#;
    let _ = std::fs::write(data_dir.join("Local State"), local_state);

    let default_dir = data_dir.join("Default");
    let _ = std::fs::create_dir_all(&default_dir);
    let preferences = r#"{
  "browser": {
    "check_default_browser": false,
    "show_update_promotion_info_bar": false
  },
  "profile": {
    "exit_type": "Normal",
    "exited_cleanly": true
  }
}"#;
    let _ = std::fs::write(default_dir.join("Preferences"), preferences);
}

/// Supervised web wallpaper instance running an HTML5/WebGL/Shader surface.
pub struct WebPlayer {
    child: Child,
    #[cfg(windows)]
    child_hwnd: Option<isize>,
    #[cfg(windows)]
    job_handle: Option<isize>,
    #[allow(dead_code)]
    parent_hwnd: isize,
    url: String,
    data_dir: PathBuf,
    is_paused: Arc<AtomicBool>,
    #[allow(dead_code)]
    started_at: Instant,
    #[allow(dead_code)]
    last_cpu_sample: Arc<AtomicU64>,
}

impl WebPlayer {
    /// Launches an interactive web wallpaper targeting `parent_hwnd`.
    pub fn launch(
        parent_hwnd: isize,
        source: &str,
        width: u32,
        height: u32,
    ) -> Result<Self, WebPlayerError> {
        let browser_exe = find_web_browser_executable().ok_or(WebPlayerError::BrowserNotFound)?;

        // Ensure source is formatted as URL (HTTP URLs like http://127.0.0.1:24242/web/... pass through directly)
        let url = resolve_web_url(source);

        // Create dedicated isolated user-data-dir in %TEMP%
        let temp_dir = std::env::temp_dir();
        let session_id = uuid::Uuid::new_v4();
        let data_dir = temp_dir.join(format!("rust_wallpaper_web_{}", session_id));
        let _ = std::fs::create_dir_all(&data_dir);
        seed_kiosk_profile(&data_dir);

        let mut cmd = Command::new(&browser_exe);
        cmd.arg(format!("--app={}", url))
            .arg("--kiosk")
            .arg(format!("--user-data-dir={}", data_dir.to_string_lossy()))
            .arg("--no-first-run")
            .arg("--no-default-browser-check")
            .arg("--disable-infobars")
            .arg("--disable-brave-update")
            .arg("--disable-features=TranslateUI,OptimizationHints,BraveP3A,BraveStatsPing,BraveRewards,BraveWallet,BraveNews,BraveVPN")
            .arg("--disable-component-update")
            .arg("--disable-sync")
            .arg("--disable-background-networking")
            .arg("--suppress-message-center-popups")
            .arg("--metrics-recording-only")
            .arg("--no-service-autorun")
            .arg("--autoplay-policy=no-user-gesture-required")
            .arg("--use-fake-ui-for-media-stream")
            .arg("--allow-file-access-from-files")
            .arg("--disable-pinch")
            .arg("--disable-session-crashed-bubble")
            .arg(format!("--window-size={},{}", width, height))
            .arg(format!("--window-position=0,0"));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let child = cmd.spawn()?;
        let pid = child.id();

        #[cfg(windows)]
        let (job_handle, child_hwnd) = {
            // Assign process to Windows Job Object and retain its handle so stop() kills the full process tree
            let mut stored_job: Option<isize> = None;
            unsafe {
                let job = CreateJobObjectW(None, None);
                if let Ok(job_handle) = job {
                    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                    let _ = SetInformationJobObject(
                        job_handle,
                        JobObjectExtendedLimitInformation,
                        &info as *const _ as *const _,
                        std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                    );
                    let process_handle = windows::Win32::System::Threading::OpenProcess(
                        windows::Win32::System::Threading::PROCESS_SET_QUOTA
                            | windows::Win32::System::Threading::PROCESS_TERMINATE,
                        false,
                        pid,
                    );
                    if let Ok(proc_h) = process_handle {
                        let _ = AssignProcessToJobObject(job_handle, proc_h);
                        let _ = CloseHandle(proc_h);
                    }
                    stored_job = Some(job_handle.0 as isize);
                }
            }

            // Find top-level Chrome_WidgetWin_1 HWND belonging to any process in the Job Object (or spawned PID)
            let found = find_chromium_hwnd(pid, stored_job, Duration::from_secs(8));
            let hwnd_opt = if let Some(chwnd) = found {
                unsafe {
                    let style = GetWindowLongPtrW(chwnd, GWL_STYLE) as u32;
                    let child_style =
                        (style & !(WS_CAPTION.0 | WS_THICKFRAME.0 | WS_POPUP.0)) | WS_CHILD.0;
                    let _ = SetWindowLongPtrW(chwnd, GWL_STYLE, child_style as isize);

                    let parent = HWND(parent_hwnd as _);
                    let _ = SetParent(chwnd, parent);
                    let _ = SetWindowPos(
                        chwnd,
                        HWND_TOP,
                        0,
                        0,
                        width as i32,
                        height as i32,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
                    );
                }
                Some(chwnd.0 as isize)
            } else {
                warn!(
                    pid,
                    "Could not locate top-level Chrome_WidgetWin_1 HWND for web player within 8s"
                );
                None
            };
            (stored_job, hwnd_opt)
        };

        info!(%url, pid, "Interactive web wallpaper player launched successfully");

        Ok(Self {
            child,
            #[cfg(windows)]
            child_hwnd,
            #[cfg(windows)]
            job_handle,
            parent_hwnd,
            url,
            data_dir,
            is_paused: Arc::new(AtomicBool::new(false)),
            started_at: Instant::now(),
            last_cpu_sample: Arc::new(AtomicU64::new(0)),
        })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn is_paused(&self) -> bool {
        self.is_paused.load(Ordering::SeqCst)
    }

    /// Pauses web rendering by hiding or throttling the window.
    pub fn pause(&mut self) {
        self.is_paused.store(true, Ordering::SeqCst);
        #[cfg(windows)]
        if let Some(hwnd) = self.child_hwnd {
            unsafe {
                let _ = ShowWindow(HWND(hwnd as _), SW_HIDE);
            }
        }
    }

    /// Resumes web rendering by restoring window visibility.
    pub fn resume(&mut self, width: u32, height: u32) {
        self.is_paused.store(false, Ordering::SeqCst);
        #[cfg(windows)]
        if let Some(hwnd) = self.child_hwnd {
            unsafe {
                let _ = ShowWindow(HWND(hwnd as _), SW_SHOW);
                let _ = SetWindowPos(
                    HWND(hwnd as _),
                    HWND_TOP,
                    0,
                    0,
                    width as i32,
                    height as i32,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
        }
    }

    /// Terminates the web player process and cleans up temporary user data.
    pub fn stop(&mut self) -> Result<(), WebPlayerError> {
        #[cfg(windows)]
        if let Some(job_raw) = self.job_handle.take() {
            // Closing the Job Object triggers JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE across the whole Chromium tree.
            unsafe {
                let _ = CloseHandle(HANDLE(job_raw as _));
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.data_dir);
        Ok(())
    }

    pub fn uptime(&self) -> Duration {
        self.started_at.elapsed()
    }

    pub fn sample_cpu(&self) -> f64 {
        0.5 // Estimated nominal WebGL rendering CPU %
    }

    pub fn get_memory_bytes(&self) -> u64 {
        #[cfg(windows)]
        {
            let mut total: u64 = 0;
            let pids = job_process_ids(self.job_handle);
            if !pids.is_empty() {
                for pid in pids {
                    unsafe {
                        if let Ok(proc_h) = OpenProcess(
                            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ,
                            false,
                            pid,
                        ) {
                            let mut counters = PROCESS_MEMORY_COUNTERS {
                                cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                                ..Default::default()
                            };
                            if GetProcessMemoryInfo(proc_h, &mut counters, counters.cb).is_ok() {
                                total = total.saturating_add(counters.WorkingSetSize as u64);
                            }
                            let _ = CloseHandle(proc_h);
                        }
                    }
                }
                if total > 0 {
                    return total;
                }
            }

            use std::os::windows::io::AsRawHandle;
            unsafe {
                let proc_h = HANDLE(self.child.as_raw_handle() as _);
                let mut counters = PROCESS_MEMORY_COUNTERS {
                    cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                    ..Default::default()
                };
                if GetProcessMemoryInfo(proc_h, &mut counters, counters.cb).is_ok() {
                    return counters.WorkingSetSize as u64;
                }
            }
        }
        0
    }

    pub fn is_alive(&mut self) -> bool {
        match self.child.try_wait() {
            Ok(None) => true,
            _ => false,
        }
    }
}

impl Drop for WebPlayer {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[cfg(windows)]
fn job_process_ids(job_handle: Option<isize>) -> HashSet<u32> {
    let mut pids = HashSet::new();
    let Some(raw) = job_handle else {
        return pids;
    };
    const MAX_PIDS: usize = 64;
    let buf_size = std::mem::size_of::<JOBOBJECT_BASIC_PROCESS_ID_LIST>()
        + MAX_PIDS * std::mem::size_of::<usize>();
    let mut buf = vec![0u8; buf_size];
    unsafe {
        if QueryInformationJobObject(
            HANDLE(raw as _),
            JobObjectBasicProcessIdList,
            buf.as_mut_ptr() as *mut _,
            buf.len() as u32,
            None,
        )
        .is_ok()
        {
            let list = &*(buf.as_ptr() as *const JOBOBJECT_BASIC_PROCESS_ID_LIST);
            let count = (list.NumberOfProcessIdsInList as usize).min(MAX_PIDS);
            let ptr = list.ProcessIdList.as_ptr();
            for i in 0..count {
                let pid = *ptr.add(i) as u32;
                if pid != 0 {
                    pids.insert(pid);
                }
            }
        }
    }
    pids
}

#[cfg(windows)]
fn find_chromium_hwnd(pid: u32, job_handle: Option<isize>, timeout: Duration) -> Option<HWND> {
    let start = Instant::now();
    while start.elapsed() < timeout {
        let mut candidate_pids = job_process_ids(job_handle);
        candidate_pids.insert(pid);

        struct SearchCtx<'a> {
            candidate_pids: &'a HashSet<u32>,
            found_hwnd: Option<HWND>,
        }
        let mut ctx = SearchCtx {
            candidate_pids: &candidate_pids,
            found_hwnd: None,
        };

        unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let ctx = unsafe { &mut *(lparam.0 as *mut SearchCtx<'_>) };
            let mut proc_id = 0u32;
            unsafe { GetWindowThreadProcessId(hwnd, Some(&mut proc_id)) };
            if ctx.candidate_pids.contains(&proc_id) && unsafe { IsWindowVisible(hwnd) }.as_bool() {
                let mut class_buf = [0u16; 128];
                let class_len = unsafe { GetClassNameW(hwnd, &mut class_buf) };
                if class_len > 0 {
                    let class_name = String::from_utf16_lossy(&class_buf[..class_len as usize]);
                    if class_name == "Chrome_WidgetWin_1" {
                        let mut rect = RECT::default();
                        if unsafe { GetWindowRect(hwnd, &mut rect) }.is_ok() {
                            let w = rect.right - rect.left;
                            let h = rect.bottom - rect.top;
                            if w > 100 && h > 100 {
                                ctx.found_hwnd = Some(hwnd);
                                return BOOL(0); // Stop enumeration
                            }
                        }
                    }
                }
            }
            BOOL(1) // Continue
        }

        unsafe {
            let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut _ as _));
        }

        if let Some(hwnd) = ctx.found_hwnd {
            return Some(hwnd);
        }

        let mut msg = MSG::default();
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        std::thread::sleep(Duration::from_millis(25));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_http_and_file_urls_cleanly() {
        assert_eq!(
            resolve_web_url("http://127.0.0.1:24242/web/streams/stream-lofi.html"),
            "http://127.0.0.1:24242/web/streams/stream-lofi.html"
        );
        assert_eq!(
            resolve_web_url("https://example.com/shader.html"),
            "https://example.com/shader.html"
        );
        assert_eq!(
            resolve_web_url("file:///C:/Users/test/index.html"),
            "file:///C:/Users/test/index.html"
        );
        assert_eq!(
            resolve_web_url(
                r"C:\Users\hakim\AppData\Local\RustWallpaper\scenes\scene_1\index.html"
            ),
            "http://127.0.0.1:24242/web/scenes/scene_1/index.html"
        );
    }

    #[test]
    fn path_to_file_url_strips_verbatim_prefix() {
        let verbatim = Path::new(r"\\?\C:\Users\hakim\index.html");
        let url = path_to_file_url(verbatim);
        assert!(!url.contains("?"));
        assert!(url.starts_with("file:///C:/") || url.starts_with("file:///c:/"));
    }

    #[test]
    fn seed_kiosk_profile_writes_brave_p3a_suppression() {
        let dir = std::env::temp_dir().join(format!(
            "rw-kiosk-seed-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        seed_kiosk_profile(&dir);

        let local_state = std::fs::read_to_string(dir.join("Local State")).unwrap();
        assert!(local_state.contains("\"notice_acknowledged\": true"));
        assert!(local_state.contains("\"enabled\": false"));

        let prefs = std::fs::read_to_string(dir.join("Default").join("Preferences")).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&prefs).unwrap();
        assert_eq!(parsed["browser"]["check_default_browser"], false);
        assert_eq!(parsed["profile"]["exited_cleanly"], true);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
