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

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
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
    for folder in ["scenes", "streams", "widgets", "downloads"] {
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

/// Deterministic pause/resume & GPU throttling shim injected into local `/web/` wallpaper pages.
///
/// Mirrors Wallpaper Engine's `___STAHP` design: monkey-patches `requestAnimationFrame`,
/// `setInterval`, `setTimeout`, `AudioContext` (via `WeakRef`), and `devicePixelRatio`,
/// pauses CSS animations and `<video>`/`<audio>` tags, throttles FPS & resolution scale to cut GPU
/// load, and polls `/web/__rw_pause_poll.js` via a self-removing `<script>` tag so `connect-src 'none'`
/// CSP stays completely intact.
pub const WEB_PAUSE_SHIM_JS: &str = r#"(function(){
if(window.___RW_STAHP){return;}
window.___RW_STAHP=true;
var state={isPaused:false},pending={raf:[],int:[],tim:[]},maxQueue=1000;
var pausedCSS=[],pausedMedia=[],allAudioCtx=[],pausedAudioCtx=[];
var nativeDpr=Number(window.devicePixelRatio)||1;
var perf={maxFps:0,renderScale:1,lastRafTs:0,activeFrameTs:0};
try{
  Object.defineProperty(window,'devicePixelRatio',{
    configurable:true,
    get:function(){
      return perf.renderScale<0.99?Math.max(0.5,nativeDpr*perf.renderScale):nativeDpr;
    }
  });
}catch(_){}
function resetPending(){pending={raf:[],int:[],tim:[]};}
document.addEventListener('DOMContentLoaded',function(){
  try{
    var s=document.createElement('style');
    s.type='text/css';
    s.textContent='.rwPausePseudoAll *{animation-play-state:paused !important}.rwPausePseudoAll *:before,.rwPausePseudoAll *:after{animation-play-state:paused !important}';
    (document.head||document.documentElement).appendChild(s);
  }catch(_){}
});
var RAF=window.requestAnimationFrame.bind(window);
var CRAF=window.cancelAnimationFrame.bind(window);
var INT=window.setInterval.bind(window);
var CINT=window.clearInterval.bind(window);
var TIM=window.setTimeout.bind(window);
var CTIM=window.clearTimeout.bind(window);
var ATX=window.AudioContext;
if(ATX){
  window.AudioContext=function(){
    var a=new ATX();
    if(window.WeakRef){allAudioCtx.push(new WeakRef(a));}
    return a;
  };
  window.AudioContext.prototype=ATX.prototype;
}
window.requestAnimationFrame=function(fn){
  if(typeof fn!=='function'){return RAF(fn);}
  if(state.isPaused){
    if(pending.raf.length<maxQueue){var e={h:{},fn:fn};pending.raf.push(e);return e.h;}
    return 0;
  }
  if(perf.maxFps>0){
    var wrap={cancelled:false,frameId:0};
    wrap.frameId=RAF(function step(ts){
      if(wrap.cancelled){return;}
      if(state.isPaused){
        if(pending.raf.length<maxQueue){pending.raf.push({h:wrap,fn:fn});}
        return;
      }
      var minMs=(1000/perf.maxFps)-1.5;
      if(perf.lastRafTs&&ts!==perf.activeFrameTs&&(ts-perf.lastRafTs)<minMs){
        wrap.frameId=RAF(step);
        return;
      }
      perf.lastRafTs=ts;
      perf.activeFrameTs=ts;
      fn(ts);
    });
    return wrap;
  }
  return RAF(fn);
};
window.cancelAnimationFrame=function(h){
  if(h&&typeof h==='object'){h.cancelled=true;CRAF(h.frameId||0);}else{CRAF(h);}
  pending.raf=pending.raf.filter(function(e){return e.h!==h;});
};
window.setInterval=function(fn,d){
  if(!state.isPaused){
    return typeof fn==='function'?INT(function(){if(!state.isPaused){fn();}},d):INT(fn,d);
  }
  if(pending.int.length<maxQueue){var e={h:{},fn:fn,d:d};pending.int.push(e);return e.h;}
};
window.clearInterval=function(h){
  CINT(h&&h.timerId!=null?h.timerId:h);
  pending.int=pending.int.filter(function(e){return e.h!==h;});
};
window.setTimeout=function(fn,d){
  if(!state.isPaused){return TIM(fn,d);}
  if(pending.tim.length<maxQueue){var e={h:{},fn:fn,d:d};pending.tim.push(e);return e.h;}
};
window.clearTimeout=function(h){
  CTIM(h&&h.timerId!=null?h.timerId:h);
  pending.tim=pending.tim.filter(function(e){return e.h!==h;});
};
window.___rwSetPerf=function(maxFps,renderScale){
  var nextFps=Number(maxFps)>0?Math.max(1,Math.round(Number(maxFps))):0;
  var nextScale=Number(renderScale)>0?Math.max(0.5,Math.min(1,Number(renderScale))):1;
  var fpsChanged=nextFps!==perf.maxFps;
  perf.maxFps=nextFps;
  if(fpsChanged&&window.wallpaperPropertyListener&&typeof window.wallpaperPropertyListener.applyUserProperties==='function'){
    try{window.wallpaperPropertyListener.applyUserProperties({fps:{value:nextFps>0?nextFps:60}});}catch(_){}
  }
  if(Math.abs(nextScale-perf.renderScale)>0.02){
    perf.renderScale=nextScale;
    try{window.dispatchEvent(new Event('resize'));}catch(_){}
  }
};
window.___rwSetPaused=function(p){
  p=!!p;
  if(p===state.isPaused){return;}
  if(p){
    state.isPaused=true;
    document.documentElement.classList.add('rwPausePseudoAll');
    var defAnim='none 0s ease 0s 1 normal none running';
    var items=document.getElementsByTagName('*');
    for(var i=0;i<items.length;++i){
      try{
        var cs=getComputedStyle(items[i]);
        if(cs.animation&&cs.animation!==defAnim){
          pausedCSS.push({e:items[i],v:items[i].style.animationPlayState});
          items[i].style.animationPlayState='paused';
        }
      }catch(_){}
    }
    var media=document.querySelectorAll('video,audio');
    for(i=0;i<media.length;++i){
      if(!media[i].paused){pausedMedia.push(media[i]);try{media[i].pause();}catch(_){}}
    }
    if(window.WeakRef){
      allAudioCtx=allAudioCtx.filter(function(r){return r.deref();});
      pausedAudioCtx=allAudioCtx.filter(function(r){return r.deref().state==='running';});
      pausedAudioCtx.forEach(function(r){try{r.deref().suspend();}catch(_){}});
    }
  }else{
    document.documentElement.classList.remove('rwPausePseudoAll');
    pausedCSS.forEach(function(o){try{o.e.style.animationPlayState=o.v;}catch(_){}});
    pausedCSS=[];
    pausedMedia.forEach(function(m){try{m.play();}catch(_){}});
    pausedMedia=[];
    pausedAudioCtx.forEach(function(r){var a=r.deref();if(a){try{a.resume();}catch(_){}}});
    pausedAudioCtx=[];
    state.isPaused=false;
    var old=pending;resetPending();
    old.raf.forEach(function(e){e.h.frameId=window.requestAnimationFrame(e.fn);});
    old.int.forEach(function(e){e.h.timerId=window.setInterval(e.fn,e.d);});
    old.tim.forEach(function(e){e.h.timerId=window.setTimeout(e.fn,e.d);});
  }
};
var rwId='';
try{var qs=new URLSearchParams(location.search);rwId=qs.get('rw_id')||'';}catch(_){}
var pollUrl='http://127.0.0.1:24242/web/__rw_pause_poll.js'+(rwId?'?id='+encodeURIComponent(rwId):'');
INT(function(){
  try{
    var sc=document.createElement('script');
    sc.src=pollUrl+(rwId?'&':'?')+'_='+Date.now();
    sc.async=true;
    sc.onload=sc.onerror=function(){if(sc.parentNode){sc.parentNode.removeChild(sc);}};
    (document.head||document.documentElement).appendChild(sc);
  }catch(_){}
},450);
})();
"#;

#[derive(Debug, Clone, Copy)]
struct WebPlayerControlState {
    paused: bool,
    max_fps: u32,
    render_scale: f32,
}

impl Default for WebPlayerControlState {
    fn default() -> Self {
        Self {
            paused: false,
            max_fps: 0,
            render_scale: 1.0,
        }
    }
}

static WEB_PLAYER_STATES: OnceLock<Mutex<HashMap<String, WebPlayerControlState>>> = OnceLock::new();
static WEB_GLOBAL_PAUSED: AtomicBool = AtomicBool::new(false);

fn player_states() -> &'static Mutex<HashMap<String, WebPlayerControlState>> {
    WEB_PLAYER_STATES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Updates the pause state for a specific web player ID (used by `/web/__rw_pause_poll.js`).
pub fn set_web_player_paused(player_id: &str, paused: bool) {
    if let Ok(mut map) = player_states().lock() {
        map.entry(player_id.to_string()).or_default().paused = paused;
    }
}

/// Updates the FPS cap (`None` = uncapped) and render scale (`0.5..=1.0`) for a web player ID.
pub fn set_web_player_performance(player_id: &str, fps_cap: Option<u32>, render_scale: f32) {
    if let Ok(mut map) = player_states().lock() {
        let entry = map.entry(player_id.to_string()).or_default();
        entry.max_fps = fps_cap.unwrap_or(0);
        entry.render_scale = render_scale.clamp(0.5, 1.0);
    }
}

/// Returns `(paused, max_fps, render_scale)` for `/web/__rw_pause_poll.js`.
pub fn get_web_player_control_state(player_id: Option<&str>) -> (bool, u32, f32) {
    let global_paused = WEB_GLOBAL_PAUSED.load(Ordering::Relaxed);
    let Some(id) = player_id.filter(|s| !s.is_empty()) else {
        return (global_paused, 0, 1.0);
    };
    let st = player_states()
        .lock()
        .ok()
        .and_then(|map| map.get(id).copied())
        .unwrap_or_default();
    (global_paused || st.paused, st.max_fps, st.render_scale)
}

/// Returns whether a web player should currently freeze its JS/RAF/CSS/media execution.
pub fn is_web_player_paused(player_id: Option<&str>) -> bool {
    get_web_player_control_state(player_id).0
}

fn remove_web_player_paused(player_id: &str) {
    if let Ok(mut map) = player_states().lock() {
        map.remove(player_id);
    }
}

/// Injects the external `/web/__rw_pause.js` script tag into an HTML document right after
/// `<head>` (so it wraps `requestAnimationFrame`/`setInterval` before page scripts run).
pub fn inject_web_pause_shim(html_bytes: &[u8]) -> Vec<u8> {
    let tag = b"<script src=\"http://127.0.0.1:24242/web/__rw_pause.js\"></script>";
    let html = String::from_utf8_lossy(html_bytes);
    if html.contains("/web/__rw_pause.js") {
        return html_bytes.to_vec();
    }
    let lower = html.to_ascii_lowercase();
    if let Some(pos) = lower.find("<head") {
        if let Some(gt_rel) = lower[pos..].find('>') {
            let insert_at = pos + gt_rel + 1;
            let mut out = Vec::with_capacity(html_bytes.len() + tag.len());
            out.extend_from_slice(&html_bytes[..insert_at]);
            out.extend_from_slice(tag);
            out.extend_from_slice(&html_bytes[insert_at..]);
            return out;
        }
    }
    let mut out = Vec::with_capacity(html_bytes.len() + tag.len());
    out.extend_from_slice(tag);
    out.extend_from_slice(html_bytes);
    out
}

/// Attaches `rw_id=<id>` to local daemon `/web/` URLs for independent per-monitor pause polling.
fn attach_player_id_query(url: &str, player_id: &str) -> String {
    if !url.starts_with("http://127.0.0.1:24242/web/") || url.contains("rw_id=") {
        return url.to_string();
    }
    let sep = if url.contains('?') { '&' } else { '?' };
    format!("{url}{sep}rw_id={player_id}")
}

/// Supervised web wallpaper instance running an HTML5/WebGL/Shader surface.
pub struct WebPlayer {
    player_id: String,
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
        let player_id = uuid::Uuid::new_v4().simple().to_string();
        let url = attach_player_id_query(&resolve_web_url(source), &player_id);
        set_web_player_paused(&player_id, false);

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
            .arg("--disable-default-apps")
            .arg("--disable-crash-reporter")
            .arg("--disable-breakpad")
            .arg("--renderer-process-limit=1")
            .arg("--js-flags=--max-old-space-size=64")
            .arg("--disable-background-networking")
            .arg("--disable-site-isolation-trials")
            .arg("--disable-back-forward-cache")
            .arg("--disable-extensions")
            .arg("--disable-pdf-extension")
            .arg("--disable-bundled-ppapi-flash")
            .arg("--disable-plugins-discovery")
            .arg("--disable-background-timer-throttling")
            .arg("--disable-backgrounding-occluded-windows")
            .arg("--disable-renderer-backgrounding")
            .arg("--disable-background-media-suspend")
            .arg("--suppress-message-center-popups")
            .arg("--metrics-recording-only")
            .arg("--no-service-autorun")
            .arg("--autoplay-policy=no-user-gesture-required")
            .arg("--use-fake-ui-for-media-stream")
            .arg("--allow-file-access-from-files")
            .arg("--disable-pinch")
            .arg("--disable-session-crashed-bubble")
            .arg(format!("--window-size={},{}", width, height))
            .arg("--window-position=0,0");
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
                crate::fullscreen::register_ignored_wallpaper_hwnd(chwnd.0 as isize);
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
            player_id,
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

    /// Updates FPS cap and render scale (`0.5..=1.0`) for this web wallpaper via the injected shim.
    pub fn update_performance(&self, fps_cap: Option<u32>, render_scale: f32) {
        set_web_player_performance(&self.player_id, fps_cap, render_scale);
    }

    /// Pauses web rendering by freezing JS/RAF/CSS/media via the pause shim and hiding the window.
    pub fn pause(&mut self) {
        self.is_paused.store(true, Ordering::SeqCst);
        set_web_player_paused(&self.player_id, true);
        #[cfg(windows)]
        if let Some(hwnd) = self.child_hwnd {
            unsafe {
                let _ = ShowWindow(HWND(hwnd as _), SW_HIDE);
            }
        }
    }

    /// Resumes web rendering by restoring window visibility and unfreezing the pause shim.
    pub fn resume(&mut self, width: u32, height: u32) {
        self.is_paused.store(false, Ordering::SeqCst);
        set_web_player_paused(&self.player_id, false);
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
        remove_web_player_paused(&self.player_id);
        #[cfg(windows)]
        if let Some(hwnd_raw) = self.child_hwnd.take() {
            crate::fullscreen::unregister_ignored_wallpaper_hwnd(hwnd_raw);
        }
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
        matches!(self.child.try_wait(), Ok(None))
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

/// Locates `ffmpeg.exe` bundled alongside `mpv.exe` (or on `PATH`).
pub fn find_ffmpeg_executable() -> Option<PathBuf> {
    if let Ok(mpv) = crate::mpv::find_mpv_executable() {
        if let Some(dir) = mpv.parent() {
            let candidate = dir.join("ffmpeg.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join("bin").join("mpv").join("ffmpeg.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|p| p.join("ffmpeg.exe"))
            .find(|p| p.is_file())
    })
}

/// Option A helper: bakes any local web wallpaper (`index.html`) into a looping H.264
/// `rw_baked.mp4` using headless Chromium + bundled `ffmpeg.exe` (`gdigrab` + `libx264`),
/// so future playback runs inside `mpv.exe` (`d3d11va`) with zero Chromium RAM overhead.
pub fn bake_web_scene_to_mp4(
    index_html: &Path,
    duration_secs: u32,
    width: u32,
    height: u32,
) -> Result<PathBuf, String> {
    let dir = index_html
        .parent()
        .ok_or_else(|| "web scene missing parent directory".to_string())?;
    let out_mp4 = dir.join("rw_baked.mp4");
    let ffmpeg = find_ffmpeg_executable()
        .ok_or_else(|| "ffmpeg.exe not found next to mpv.exe or on PATH".to_string())?;
    let browser = find_web_browser_executable()
        .ok_or_else(|| "No Chromium-based browser found to bake web scene".to_string())?;

    let dur = duration_secs.clamp(3, 60);
    let url = resolve_web_url(&index_html.to_string_lossy());
    let data_dir = std::env::temp_dir().join(format!("rw_bake_{}", uuid::Uuid::new_v4()));
    let _ = std::fs::create_dir_all(&data_dir);
    seed_kiosk_profile(&data_dir);

    let mut chrome_cmd = Command::new(&browser);
    chrome_cmd
        .arg(format!("--app={url}"))
        .arg(format!("--user-data-dir={}", data_dir.to_string_lossy()))
        .arg("--no-first-run")
        .arg("--disable-gpu-sandbox")
        .arg("--autoplay-policy=no-user-gesture-required")
        .arg(format!(
            "--window-size={},{}",
            width.max(640),
            height.max(360)
        ))
        .arg("--window-position=0,0");
    let mut chrome = chrome_cmd
        .spawn()
        .map_err(|e| format!("failed to launch browser for baking: {e}"))?;

    // Allow shaders and assets to finish compiling before recording.
    std::thread::sleep(Duration::from_secs(4));

    let status = Command::new(&ffmpeg)
        .args([
            "-y",
            "-f",
            "gdigrab",
            "-framerate",
            "30",
            "-t",
            &dur.to_string(),
            "-video_size",
            &format!("{}x{}", width.max(640), height.max(360)),
            "-i",
            "desktop",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "20",
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
        ])
        .arg(&out_mp4)
        .status();

    let _ = chrome.kill();
    let _ = chrome.wait();
    let _ = std::fs::remove_dir_all(&data_dir);

    match status {
        Ok(s) if s.success() && out_mp4.is_file() => Ok(out_mp4),
        Ok(s) => Err(format!("ffmpeg exited with status {s}")),
        Err(e) => Err(format!("failed to run ffmpeg: {e}")),
    }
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
        assert_eq!(
            resolve_web_url(
                r"C:\Users\hakim\AppData\Local\RustWallpaper\downloads\zip_1\index.html"
            ),
            "http://127.0.0.1:24242/web/downloads/zip_1/index.html"
        );
    }

    #[test]
    fn web_player_performance_registry_clamps_and_stores_caps() {
        let id = "unit_test_perf_player";
        set_web_player_performance(id, Some(30), 0.75);
        assert_eq!(get_web_player_control_state(Some(id)), (false, 30, 0.75));
        set_web_player_performance(id, None, 0.2);
        assert_eq!(get_web_player_control_state(Some(id)), (false, 0, 0.5));
        remove_web_player_paused(id);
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

    #[test]
    fn pause_shim_injection_is_idempotent_and_placed_in_head() {
        let html = b"<!doctype html><html><head><title>X</title></head><body></body></html>";
        let injected = inject_web_pause_shim(html);
        let text = String::from_utf8(injected.clone()).unwrap();
        assert!(text.contains("<head><script src=\"http://127.0.0.1:24242/web/__rw_pause.js\"></script><title>X</title>"));
        assert_eq!(inject_web_pause_shim(&injected), injected);

        let no_head = b"<div>no head</div>";
        let prepended = String::from_utf8(inject_web_pause_shim(no_head)).unwrap();
        assert!(prepended
            .starts_with("<script src=\"http://127.0.0.1:24242/web/__rw_pause.js\"></script>"));
    }

    #[test]
    fn attach_player_id_only_targets_local_web_routes() {
        assert_eq!(
            attach_player_id_query("http://127.0.0.1:24242/web/scenes/a/index.html", "abc123"),
            "http://127.0.0.1:24242/web/scenes/a/index.html?rw_id=abc123"
        );
        assert_eq!(
            attach_player_id_query("https://example.com/scene.html", "abc123"),
            "https://example.com/scene.html"
        );
        assert_eq!(
            attach_player_id_query(
                "http://127.0.0.1:24242/web/scenes/a/index.html?rw_id=keep",
                "abc123"
            ),
            "http://127.0.0.1:24242/web/scenes/a/index.html?rw_id=keep"
        );
    }

    #[test]
    fn per_player_pause_registry_tracks_and_cleans_up() {
        let id = "unit_test_pause_registry_player";
        assert!(!is_web_player_paused(Some(id)));
        set_web_player_paused(id, true);
        assert!(is_web_player_paused(Some(id)));
        set_web_player_paused(id, false);
        assert!(!is_web_player_paused(Some(id)));
        set_web_player_paused(id, true);
        remove_web_player_paused(id);
        assert!(!is_web_player_paused(Some(id)));
    }
}
