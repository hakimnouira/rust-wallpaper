//! Native pure-Rust OpenGL 3.3 (`glow` + Win32 `wgl`) 4K Scene Wallpaper Renderer.
//!
//! Renders compiled `scene.pkg` bundles directly inside an in-process Win32 child
//! `HWND` (`WS_CHILD | WS_VISIBLE | WS_DISABLED`, `CS_OWNDC`) with zero browser processes,
//! zero-CPU/GPU `Condvar` sleep when paused, FBO render-scaling, GLSL 330 effects,
//! 2D GPU particle emitters, `ab_glyph` 4K live Clock/Date/Weekday rendering, and
//! optional audio-only `mpv --no-video` playback for embedded scene audio.

use crate::mpv::find_mpv_executable;
use chrono::{Datelike, Local, Timelike};
use glow::HasContext;
use std::collections::HashMap;
use std::ffi::CString;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Condvar, Mutex, OnceLock,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use wallpaper_core::{
    CompiledEffect, CompiledObject, CompiledParticle, CompiledSceneBundle, SceneUserSettings,
};
use windows::core::{s, PCSTR};
use windows::Win32::Foundation::{
    CloseHandle, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{GetDC, ReleaseDC, ScreenToClient, HDC};
use windows::Win32::Graphics::OpenGL::{
    wglCreateContext, wglDeleteContext, wglGetProcAddress, wglMakeCurrent, ChoosePixelFormat,
    SetPixelFormat, SwapBuffers, HGLRC, PFD_DOUBLEBUFFER, PFD_DRAW_TO_WINDOW, PFD_MAIN_PLANE,
    PFD_SUPPORT_OPENGL, PFD_TYPE_RGBA, PIXELFORMATDESCRIPTOR,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, SetEvent, WaitForMultipleObjects, CREATE_NO_WINDOW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExA, DefWindowProcA, DestroyWindow, GetCursorPos, MoveWindow, RegisterClassExA,
    SetWindowPos, ShowWindow, CS_HREDRAW, CS_OWNDC, CS_VREDRAW, HWND_BOTTOM, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, WNDCLASSEXA, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS,
    WS_DISABLED, WS_POPUP, WS_VISIBLE,
};

// High-resolution waitable timer bindings (avoids extra crate features; Win10 1803+).
#[link(name = "kernel32")]
extern "system" {
    fn CreateWaitableTimerExW(
        lp_timer_attributes: *const core::ffi::c_void,
        lp_timer_name: *const u16,
        dw_flags: u32,
        dw_desired_access: u32,
    ) -> HANDLE;
    fn SetWaitableTimer(
        h_timer: HANDLE,
        lp_due_time: *const i64,
        l_period: i32,
        pfn_completion_routine: *const core::ffi::c_void,
        lp_arg_to_completion_routine: *const core::ffi::c_void,
        f_resume: i32,
    ) -> i32;
}
const CREATE_WAITABLE_TIMER_HIGH_RESOLUTION: u32 = 0x0000_0002;
const TIMER_ALL_ACCESS: u32 = 0x001F_0003;

/// Per-render-thread waitable timer for sub-millisecond frame pacing on AC power.
/// Relaxes automatically to `Condvar::wait_timeout` when running on laptop battery.
struct HighResFramePacer {
    timer: HANDLE,
    is_high_res: bool,
}

impl HighResFramePacer {
    fn new() -> Self {
        unsafe {
            let hr = CreateWaitableTimerExW(
                core::ptr::null(),
                core::ptr::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            );
            if !hr.is_invalid() && hr.0 as isize != 0 {
                return Self {
                    timer: hr,
                    is_high_res: true,
                };
            }
            let std_t =
                CreateWaitableTimerExW(core::ptr::null(), core::ptr::null(), 0, TIMER_ALL_ACCESS);
            Self {
                timer: std_t,
                is_high_res: false,
            }
        }
    }

    fn wait(&self, rem: Duration, wake_event: HANDLE) -> bool {
        if self.timer.is_invalid() || self.timer.0 as isize == 0 {
            return false;
        }
        // Negative relative due time in 100-ns intervals (minimum 1 unit = 100 ns).
        let due_100ns = -((rem.as_nanos() / 100).max(1) as i64);
        let timeout_ms = rem.as_millis().saturating_add(50).min(u32::MAX as u128) as u32;
        unsafe {
            if SetWaitableTimer(
                self.timer,
                &due_100ns,
                0,
                core::ptr::null(),
                core::ptr::null(),
                0,
            ) == 0
            {
                return false;
            }
            let handles = [wake_event, self.timer];
            let _ = WaitForMultipleObjects(&handles, false, timeout_ms);
            true
        }
    }
}

impl Drop for HighResFramePacer {
    fn drop(&mut self) {
        if !self.timer.is_invalid() && self.timer.0 as isize != 0 {
            unsafe {
                let _ = CloseHandle(self.timer);
            }
        }
    }
}

const SCENE_GL_CLASS: PCSTR = s!("RustWallpaperSceneGL");
static REGISTER_GL_CLASS: OnceLock<Result<(), String>> = OnceLock::new();

fn ensure_gl_window_class() -> Result<(), String> {
    REGISTER_GL_CLASS
        .get_or_init(|| unsafe {
            let hmodule = GetModuleHandleA(None).map_err(|e| e.to_string())?;
            let wc = WNDCLASSEXA {
                cbSize: std::mem::size_of::<WNDCLASSEXA>() as u32,
                style: CS_OWNDC | CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(scene_gl_wndproc),
                hInstance: HINSTANCE(hmodule.0),
                lpszClassName: SCENE_GL_CLASS,
                ..Default::default()
            };
            if RegisterClassExA(&wc) == 0 {
                return Err("RegisterClassExA failed for RustWallpaperSceneGL".into());
            }
            Ok(())
        })
        .clone()
}

unsafe extern "system" fn scene_gl_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcA(hwnd, msg, wparam, lparam)
}

#[derive(Debug, Clone)]
pub struct SceneRuntimeState {
    pub paused: bool,
    pub muted: bool,
    pub volume: f32,
    pub fps_cap: Option<u32>,
    pub render_scale: f32,
    pub settings: SceneUserSettings,
    pub fade_level: f32,
    pub reduced_motion: bool,
    pub lower_contrast: bool,
    pub motion_intensity: f32,
    pub audio_bands: [f32; 16],
    pub resize: Option<(u32, u32)>,
    pub stop: bool,
}

#[derive(Debug)]
pub struct SceneRuntimeControl {
    pub state: Mutex<SceneRuntimeState>,
    pub wake: Condvar,
    /// Auto-reset Win32 event signaled alongside `wake` to interrupt high-res frame waits.
    wake_event: isize,
    pub measured_fps_x100: std::sync::atomic::AtomicU32,
    pub estimated_texture_bytes: std::sync::atomic::AtomicU64,
}

impl SceneRuntimeControl {
    pub fn new(
        muted: bool,
        volume: f32,
        fps_cap: Option<u32>,
        render_scale: f32,
        settings: SceneUserSettings,
    ) -> Self {
        let wake_event = unsafe {
            CreateEventW(None, false, false, None)
                .map(|h| h.0 as isize)
                .unwrap_or(0)
        };
        Self {
            state: Mutex::new(SceneRuntimeState {
                paused: false,
                muted,
                volume: volume.clamp(0.0, 1.0),
                fps_cap,
                render_scale: render_scale.clamp(0.5, 1.0),
                settings,
                fade_level: 1.0,
                reduced_motion: false,
                lower_contrast: false,
                motion_intensity: 1.0,
                audio_bands: [0.0; 16],
                resize: None,
                stop: false,
            }),
            wake: Condvar::new(),
            wake_event,
            measured_fps_x100: std::sync::atomic::AtomicU32::new(0),
            estimated_texture_bytes: std::sync::atomic::AtomicU64::new(0),
        }
    }

    #[inline]
    fn signal_wake(&self) {
        self.wake.notify_all();
        if self.wake_event != 0 {
            unsafe {
                let _ = SetEvent(HANDLE(self.wake_event as *mut core::ffi::c_void));
            }
        }
    }

    pub fn measured_fps(&self) -> Option<f32> {
        let raw = self
            .measured_fps_x100
            .load(std::sync::atomic::Ordering::Relaxed);
        if raw == 0 {
            None
        } else {
            Some(raw as f32 / 100.0)
        }
    }

    pub fn estimated_texture_bytes(&self) -> u64 {
        self.estimated_texture_bytes
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn effective_render_scale(&self) -> f32 {
        self.state
            .lock()
            .map(|g| (g.render_scale * g.settings.render_scale).clamp(0.5, 1.0))
            .unwrap_or(1.0)
    }

    pub fn set_paused(&self, paused: bool) {
        if let Ok(mut g) = self.state.lock() {
            g.paused = paused;
            self.signal_wake();
        }
    }

    pub fn set_performance(&self, fps_cap: Option<u32>, render_scale: f32) {
        if let Ok(mut g) = self.state.lock() {
            g.fps_cap = fps_cap;
            g.render_scale = render_scale.clamp(0.5, 1.0);
            self.signal_wake();
        }
    }

    pub fn set_scene_settings(&self, settings: SceneUserSettings) {
        if let Ok(mut g) = self.state.lock() {
            g.settings = settings;
            self.signal_wake();
        }
    }

    pub fn set_fade_level(&self, alpha: f32) {
        if let Ok(mut g) = self.state.lock() {
            g.fade_level = alpha.clamp(0.0, 1.0);
            self.signal_wake();
        }
    }

    pub fn set_accessibility_overrides(
        &self,
        reduced_motion: bool,
        lower_contrast: bool,
        motion_intensity: f32,
    ) {
        if let Ok(mut g) = self.state.lock() {
            g.reduced_motion = reduced_motion;
            g.lower_contrast = lower_contrast;
            g.motion_intensity = motion_intensity.clamp(0.0, 2.0);
            self.signal_wake();
        }
    }

    pub fn set_audio_bands(&self, bands: [f32; 16]) {
        if let Ok(mut g) = self.state.lock() {
            g.audio_bands = bands;
        }
    }

    pub fn set_resize(&self, w: u32, h: u32) {
        if let Ok(mut g) = self.state.lock() {
            g.resize = Some((w.max(1), h.max(1)));
            self.signal_wake();
        }
    }

    pub fn request_stop(&self) {
        if let Ok(mut g) = self.state.lock() {
            g.stop = true;
            self.signal_wake();
        }
    }
}

impl Drop for SceneRuntimeControl {
    fn drop(&mut self) {
        if self.wake_event != 0 {
            unsafe {
                let _ = CloseHandle(HANDLE(self.wake_event as *mut core::ffi::c_void));
            }
            self.wake_event = 0;
        }
    }
}

pub struct NativeScenePlayer {
    child_hwnd_raw: isize,
    control: Arc<SceneRuntimeControl>,
    alive: Arc<AtomicBool>,
    has_clock: bool,
    audio_urls: Vec<PathBuf>,
    audio_child: Mutex<Option<SceneAudio>>,
    thread: Option<JoinHandle<()>>,
}

impl NativeScenePlayer {
    #[allow(clippy::too_many_arguments)]
    pub fn launch(
        parent_hwnd: isize,
        width: u32,
        height: u32,
        scene_dir: &Path,
        initial_muted: bool,
        initial_volume: f32,
        global_fps_cap: Option<u32>,
        global_render_scale: f32,
    ) -> Result<Self, String> {
        ensure_gl_window_class()?;

        let bundle_bytes = fs::read(scene_dir.join("scene_bundle.json"))
            .map_err(|e| format!("Failed to read scene_bundle.json: {e}"))?;
        let mut bundle: CompiledSceneBundle = serde_json::from_slice(&bundle_bytes)
            .map_err(|e| format!("Invalid scene_bundle.json: {e}"))?;
        for obj in &mut bundle.objects {
            if obj.kind == "text" && obj.text_binding.is_none() {
                obj.text_binding = wallpaper_core::classify_text_binding(
                    obj.text_script.as_deref(),
                    obj.text_value.as_deref(),
                    &obj.name,
                );
            }
        }
        let has_clock = bundle.has_clock
            || bundle.objects.iter().any(|o| {
                o.visible
                    && o.text_binding
                        .as_deref()
                        .is_some_and(|b| b.starts_with("time_"))
            });
        bundle.has_clock = has_clock;
        let settings = SceneUserSettings::load_from_scene_dir(scene_dir);
        let audio_urls: Vec<PathBuf> = bundle
            .audio
            .iter()
            .map(|a| scene_dir.join(&a.url))
            .filter(|p| p.is_file())
            .collect();

        let control = Arc::new(SceneRuntimeControl::new(
            initial_muted,
            initial_volume,
            global_fps_cap,
            global_render_scale,
            settings,
        ));
        let alive = Arc::new(AtomicBool::new(true));
        let (init_tx, init_rx) = std::sync::mpsc::channel::<Result<(), String>>();

        let scene_dir_owned = scene_dir.to_path_buf();
        let control_clone = Arc::clone(&control);
        let alive_clone = Arc::clone(&alive);

        let child_hwnd_raw = unsafe {
            let hmodule = GetModuleHandleA(None).map_err(|e| e.to_string())?;
            let child_hwnd = CreateWindowExA(
                Default::default(),
                SCENE_GL_CLASS,
                s!("RWSceneGLViewport"),
                WS_CHILD | WS_VISIBLE | WS_DISABLED | WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
                0,
                0,
                width.max(1) as i32,
                height.max(1) as i32,
                HWND(parent_hwnd as *mut std::ffi::c_void),
                None,
                HINSTANCE(hmodule.0),
                None,
            )
            .map_err(|e| format!("Failed to create RustWallpaperSceneGL child HWND: {e}"))?;

            let _ = SetWindowPos(
                child_hwnd,
                HWND_BOTTOM,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            child_hwnd.0 as isize
        };

        let handle = match thread::Builder::new()
            .name("rw-scene-gl".into())
            .spawn(move || {
                let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run_gl_render_loop(
                        child_hwnd_raw,
                        width.max(1),
                        height.max(1),
                        &scene_dir_owned,
                        bundle,
                        control_clone,
                        &init_tx,
                    )
                }));
                match res {
                    Ok(Ok(())) => {}
                    Ok(Err(err)) => {
                        let _ = init_tx.send(Err(err));
                    }
                    Err(payload) => {
                        let msg = if let Some(s) = payload.downcast_ref::<&str>() {
                            (*s).to_string()
                        } else if let Some(s) = payload.downcast_ref::<String>() {
                            s.clone()
                        } else {
                            "unknown panic".to_string()
                        };
                        let _ =
                            init_tx.send(Err(format!("OpenGL 3.3 scene renderer panicked: {msg}")));
                    }
                }
                alive_clone.store(false, Ordering::SeqCst);
            }) {
            Ok(h) => h,
            Err(e) => {
                unsafe {
                    let _ = DestroyWindow(HWND(child_hwnd_raw as *mut std::ffi::c_void));
                }
                return Err(format!("Failed to spawn GL render thread: {e}"));
            }
        };

        match init_rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                control.request_stop();
                let _ = handle.join();
                unsafe {
                    let _ = DestroyWindow(HWND(child_hwnd_raw as *mut std::ffi::c_void));
                }
                return Err(e);
            }
            Err(_) => {
                control.request_stop();
                let _ = handle.join();
                unsafe {
                    let _ = DestroyWindow(HWND(child_hwnd_raw as *mut std::ffi::c_void));
                }
                return Err("Timed out initializing OpenGL 3.3 scene renderer".into());
            }
        }

        let player = Self {
            child_hwnd_raw,
            control,
            alive,
            has_clock,
            audio_urls,
            audio_child: Mutex::new(None),
            thread: Some(handle),
        };
        player.sync_audio();
        Ok(player)
    }

    pub fn has_clock(&self) -> bool {
        self.has_clock
    }

    pub fn is_paused(&self) -> bool {
        self.control.state.lock().map(|g| g.paused).unwrap_or(false)
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    pub fn pause(&self) {
        self.control.set_paused(true);
        self.stop_audio();
    }

    pub fn resume(&self) {
        self.control.set_paused(false);
        self.sync_audio();
    }

    pub fn set_muted(&self, muted: bool) {
        if let Ok(mut g) = self.control.state.lock() {
            g.muted = muted;
        }
        self.sync_audio();
    }

    pub fn set_volume(&self, volume: f32) {
        if let Ok(mut g) = self.control.state.lock() {
            g.volume = volume.clamp(0.0, 1.0);
        }
        self.sync_audio();
    }

    pub fn resize(&self, width: u32, height: u32) {
        if self.child_hwnd_raw != 0 {
            unsafe {
                let _ = MoveWindow(
                    HWND(self.child_hwnd_raw as *mut std::ffi::c_void),
                    0,
                    0,
                    width.max(1) as i32,
                    height.max(1) as i32,
                    false,
                );
            }
        }
        self.control.set_resize(width, height);
    }

    pub fn update_performance(&self, fps_cap: Option<u32>, render_scale: f32) {
        self.control.set_performance(fps_cap, render_scale);
    }

    pub fn update_scene_settings(&self, settings: SceneUserSettings) {
        self.control.set_scene_settings(settings);
    }

    pub fn set_fade_level(&self, alpha: f32) {
        self.control.set_fade_level(alpha);
    }

    pub fn set_accessibility_overrides(
        &self,
        reduced_motion: bool,
        lower_contrast: bool,
        motion_intensity: f32,
    ) {
        self.control
            .set_accessibility_overrides(reduced_motion, lower_contrast, motion_intensity);
    }

    pub fn set_audio_bands(&self, bands: [f32; 16]) {
        self.control.set_audio_bands(bands);
    }

    pub fn measured_fps(&self) -> Option<f32> {
        self.control.measured_fps()
    }

    pub fn estimated_texture_bytes(&self) -> u64 {
        self.control.estimated_texture_bytes()
    }

    pub fn effective_render_scale(&self) -> f32 {
        self.control.effective_render_scale()
    }

    pub fn memory_bytes(&self) -> u64 {
        // In-process renderer shares the daemon working set; report actual process WSS
        // only once at manager level or return current process working set slice.
        unsafe {
            let mut pmc = PROCESS_MEMORY_COUNTERS {
                cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                ..Default::default()
            };
            if GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb).is_ok() {
                return pmc.WorkingSetSize as u64;
            }
        }
        0
    }

    pub fn stop(&mut self) {
        self.control.request_stop();
        self.stop_audio();
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
        if self.child_hwnd_raw != 0 {
            unsafe {
                let hwnd = HWND(self.child_hwnd_raw as *mut std::ffi::c_void);
                let _ = ShowWindow(hwnd, SW_HIDE);
                let _ = DestroyWindow(hwnd);
            }
            self.child_hwnd_raw = 0;
        }
    }

    fn stop_audio(&self) {
        if let Ok(mut guard) = self.audio_child.lock() {
            if let Some(audio) = guard.take() {
                audio.kill();
            }
        }
    }

    fn sync_audio(&self) {
        let Some(track) = self.audio_urls.first() else {
            return;
        };
        let (paused, muted, volume) = match self.control.state.lock() {
            Ok(g) => (g.paused, g.muted, g.volume),
            Err(_) => return,
        };
        if paused || muted || volume <= 0.01 {
            self.stop_audio();
            return;
        }
        let percent = (volume * 100.0).round() as i32;
        let Ok(mut guard) = self.audio_child.lock() else {
            return;
        };
        if let Some(audio) = guard.as_mut() {
            if matches!(audio.child.try_wait(), Ok(None)) {
                // Change the volume in place so the track does not start over.
                if audio.volume == percent {
                    return;
                }
                if send_ipc(&audio.pipe, &volume_command(percent)).is_ok() {
                    audio.volume = percent;
                    return;
                }
            }
        }
        // Not running, or it did not accept the command: (re)start it.
        if let Some(old) = guard.take() {
            old.kill();
        }
        let Ok(mpv_exe) = find_mpv_executable() else {
            return;
        };
        static NEXT_PIPE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let pipe = format!(
            r"\\.\pipe\rustwallpaper-scene-audio-{}-{}",
            std::process::id(),
            NEXT_PIPE.fetch_add(1, Ordering::Relaxed)
        );
        if let Ok(child) = Command::new(mpv_exe)
            .args(audio_args(&pipe, percent))
            .arg("--")
            .arg(track)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()
        {
            *guard = Some(SceneAudio {
                child,
                pipe,
                volume: percent,
            });
        }
    }
}

/// The mpv process playing a scene's audio track.
struct SceneAudio {
    child: Child,
    pipe: String,
    volume: i32,
}

impl SceneAudio {
    fn kill(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// mpv options for scene audio. User config and scripts are never loaded.
fn audio_args(pipe: &str, percent: i32) -> [String; 7] {
    [
        "--no-config".into(),
        "--load-scripts=no".into(),
        "--no-video".into(),
        "--no-terminal".into(),
        "--loop-file=inf".into(),
        format!("--volume={percent}"),
        format!("--input-ipc-server={pipe}"),
    ]
}

fn volume_command(percent: i32) -> String {
    format!("{{\"command\":[\"set_property\",\"volume\",{percent}]}}\n")
}

fn send_ipc(pipe: &str, command: &str) -> std::io::Result<()> {
    std::io::Write::write_all(
        &mut fs::OpenOptions::new().read(true).write(true).open(pipe)?,
        command.as_bytes(),
    )
}

impl Drop for NativeScenePlayer {
    fn drop(&mut self) {
        self.stop();
    }
}

pub type ScenePlayer = NativeScenePlayer;

// --- WGL OpenGL 3.3 Core Context Bootstrap ---

type WglCreateContextAttribsArb = unsafe extern "system" fn(HDC, HGLRC, *const i32) -> HGLRC;
type WglSwapIntervalExt = unsafe extern "system" fn(i32) -> i32;

const WGL_CONTEXT_MAJOR_VERSION_ARB: i32 = 0x2091;
const WGL_CONTEXT_MINOR_VERSION_ARB: i32 = 0x2092;
const WGL_CONTEXT_PROFILE_MASK_ARB: i32 = 0x9126;
const WGL_CONTEXT_CORE_PROFILE_BIT_ARB: i32 = 0x0000_0001;

fn set_standard_pixel_format(hdc: HDC) -> Result<(), String> {
    let pfd = PIXELFORMATDESCRIPTOR {
        nSize: std::mem::size_of::<PIXELFORMATDESCRIPTOR>() as u16,
        nVersion: 1,
        dwFlags: PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER,
        iPixelType: PFD_TYPE_RGBA,
        cColorBits: 32,
        cAlphaBits: 8,
        cDepthBits: 0,
        cStencilBits: 0,
        iLayerType: PFD_MAIN_PLANE.0 as u8,
        ..Default::default()
    };
    unsafe {
        let fmt = ChoosePixelFormat(hdc, &pfd);
        if fmt == 0 {
            return Err("ChoosePixelFormat failed".into());
        }
        SetPixelFormat(hdc, fmt, &pfd).map_err(|e| format!("SetPixelFormat failed: {e}"))?;
    }
    Ok(())
}

unsafe fn create_wgl_33_context(
    real_hdc: HDC,
) -> Result<(HGLRC, Option<WglSwapIntervalExt>), String> {
    let hmodule = GetModuleHandleA(None).map_err(|e| e.to_string())?;
    let dummy_hwnd = CreateWindowExA(
        Default::default(),
        s!("STATIC"),
        s!("RWGLDummy"),
        WS_POPUP,
        0,
        0,
        1,
        1,
        None,
        None,
        HINSTANCE(hmodule.0),
        None,
    )
    .map_err(|e| format!("Dummy HWND failed: {e}"))?;

    let dummy_hdc = GetDC(dummy_hwnd);
    if set_standard_pixel_format(dummy_hdc).is_err() {
        let _ = ReleaseDC(dummy_hwnd, dummy_hdc);
        let _ = DestroyWindow(dummy_hwnd);
        return Err("Dummy SetPixelFormat failed".into());
    }
    let dummy_rc = wglCreateContext(dummy_hdc).map_err(|e| {
        let _ = ReleaseDC(dummy_hwnd, dummy_hdc);
        let _ = DestroyWindow(dummy_hwnd);
        format!("Dummy wglCreateContext failed: {e}")
    })?;
    let _ = wglMakeCurrent(dummy_hdc, dummy_rc);

    let create_attribs_ptr = wglGetProcAddress(s!("wglCreateContextAttribsARB"));
    let swap_interval_ptr = wglGetProcAddress(s!("wglSwapIntervalEXT"));

    let _ = wglMakeCurrent(HDC::default(), HGLRC::default());
    let _ = wglDeleteContext(dummy_rc);
    let _ = ReleaseDC(dummy_hwnd, dummy_hdc);
    let _ = DestroyWindow(dummy_hwnd);

    set_standard_pixel_format(real_hdc)?;

    let swap_interval: Option<WglSwapIntervalExt> =
        swap_interval_ptr.map(|p| std::mem::transmute(p));

    let real_rc = if let Some(ptr) = create_attribs_ptr {
        let create_attribs: WglCreateContextAttribsArb = std::mem::transmute(ptr);
        let attribs = [
            WGL_CONTEXT_MAJOR_VERSION_ARB,
            3,
            WGL_CONTEXT_MINOR_VERSION_ARB,
            3,
            WGL_CONTEXT_PROFILE_MASK_ARB,
            WGL_CONTEXT_CORE_PROFILE_BIT_ARB,
            0,
        ];
        let rc = create_attribs(real_hdc, HGLRC::default(), attribs.as_ptr());
        if rc.is_invalid() {
            wglCreateContext(real_hdc)
                .map_err(|e| format!("wglCreateContext fallback failed: {e}"))?
        } else {
            rc
        }
    } else {
        wglCreateContext(real_hdc).map_err(|e| format!("wglCreateContext failed: {e}"))?
    };

    wglMakeCurrent(real_hdc, real_rc).map_err(|e| format!("wglMakeCurrent failed: {e}"))?;
    if let Some(set_swap) = swap_interval {
        let _ = set_swap(0);
    }
    Ok((real_rc, swap_interval))
}

/// Filters out OpenGL WGL sentinel error return values (`0`, `1`, `2`, `3`, `-1`).
fn is_valid_wgl_proc(ptr: usize) -> bool {
    !matches!(ptr, 0 | 1 | 2 | 3 | usize::MAX)
}

unsafe fn resolve_gl_proc(
    opengl32: windows::Win32::Foundation::HMODULE,
    name: &str,
) -> *const std::ffi::c_void {
    let Ok(cstr) = CString::new(name) else {
        return std::ptr::null();
    };
    if let Some(p) = wglGetProcAddress(PCSTR(cstr.as_ptr() as *const u8)) {
        let addr = p as usize;
        if is_valid_wgl_proc(addr) {
            return p as *const std::ffi::c_void;
        }
    }
    if let Some(p) = GetProcAddress(opengl32, PCSTR(cstr.as_ptr() as *const u8)) {
        let addr = p as usize;
        if is_valid_wgl_proc(addr) {
            return p as *const std::ffi::c_void;
        }
    }
    std::ptr::null()
}

unsafe fn load_glow_context() -> Result<glow::Context, String> {
    let opengl32 = GetModuleHandleA(s!("opengl32.dll"))
        .or_else(|_| windows::Win32::System::LibraryLoader::LoadLibraryA(s!("opengl32.dll")))
        .map_err(|e| format!("opengl32.dll load failed: {e}"))?;

    const REQUIRED_GL33: &[&str] = &[
        "glCreateProgram",
        "glCreateShader",
        "glShaderSource",
        "glCompileShader",
        "glAttachShader",
        "glLinkProgram",
        "glUseProgram",
        "glGenVertexArrays",
        "glBindVertexArray",
        "glGenBuffers",
        "glBindBuffer",
        "glBufferData",
        "glEnableVertexAttribArray",
        "glVertexAttribPointer",
        "glGetUniformLocation",
    ];
    for &proc_name in REQUIRED_GL33 {
        if resolve_gl_proc(opengl32, proc_name).is_null() {
            return Err(format!(
                "OpenGL 3.3+ is unavailable on this GPU/driver (missing {proc_name}). Update graphics drivers or enable browser fallback for this scene."
            ));
        }
    }

    let gl = glow::Context::from_loader_function(|name| resolve_gl_proc(opengl32, name));
    let ver = gl.version();
    if (ver.major, ver.minor) < (3, 3) {
        return Err(format!(
            "OpenGL 3.3+ required for native scene rendering, got OpenGL {}.{}",
            ver.major, ver.minor
        ));
    }
    Ok(gl)
}

// --- GLSL 330 Shaders ---

const QUAD_VERT_330: &str = r#"#version 330 core
layout(location = 0) in vec2 a_pos;
layout(location = 1) in vec2 a_uv;
uniform vec4 u_rect;
uniform float u_angle;
uniform vec2 u_scene;
uniform vec2 u_cover;
uniform vec2 u_parallax;
out vec2 v_uv;
void main() {
    vec2 centered = (a_pos - 0.5) * u_rect.zw;
    float c = cos(u_angle);
    float s = sin(u_angle);
    vec2 rot = vec2(centered.x * c - centered.y * s, centered.x * s + centered.y * c);
    vec2 world = u_rect.xy + u_rect.zw * 0.5 + rot + u_parallax;
    vec2 ndc = (world / u_scene) * 2.0 - 1.0;
    ndc *= u_cover;
    gl_Position = vec4(ndc, 0.0, 1.0);
    v_uv = a_uv;
}
"#;

const QUAD_FRAG_330: &str = r#"#version 330 core
in vec2 v_uv;
uniform sampler2D u_tex0;
uniform vec3 u_color;
uniform float u_alpha;
uniform float u_saturation;
uniform float u_contrast;
uniform float u_fade;
uniform float u_audio_energy;
out vec4 outColor;
vec4 apply_post(vec4 col) {
    float luma = dot(col.rgb, vec3(0.2126, 0.7152, 0.0722));
    vec3 rgb = mix(vec3(luma), col.rgb, u_saturation);
    vec3 contrasted = (rgb - 0.5) * u_contrast + 0.5;
    rgb = mix(rgb, contrasted, clamp(col.a, 0.0, 1.0));
    rgb *= 1.0 + u_audio_energy * 0.14;
    rgb = clamp(rgb, 0.0, 2.0) * u_fade;
    return vec4(rgb, col.a * u_fade);
}
void main() {
    vec4 c = texture(u_tex0, v_uv);
    outColor = apply_post(vec4(c.rgb * u_color, c.a * u_alpha));
}
"#;

const SCROLL_FRAG_330: &str = r#"#version 330 core
in vec2 v_uv;
uniform sampler2D u_tex0;
uniform vec3 u_color;
uniform float u_alpha;
uniform float u_time;
uniform vec2 u_scrollVel;
uniform float u_saturation;
uniform float u_contrast;
uniform float u_fade;
uniform float u_audio_energy;
out vec4 outColor;
vec4 apply_post(vec4 col) {
    float luma = dot(col.rgb, vec3(0.2126, 0.7152, 0.0722));
    vec3 rgb = mix(vec3(luma), col.rgb, u_saturation);
    vec3 contrasted = (rgb - 0.5) * u_contrast + 0.5;
    rgb = mix(rgb, contrasted, clamp(col.a, 0.0, 1.0));
    rgb *= 1.0 + u_audio_energy * 0.14;
    rgb = clamp(rgb, 0.0, 2.0) * u_fade;
    return vec4(rgb, col.a * u_fade);
}
void main() {
    vec2 uv = fract(v_uv + u_scrollVel * u_time);
    vec4 c = texture(u_tex0, uv);
    outColor = apply_post(vec4(c.rgb * u_color, c.a * u_alpha));
}
"#;

const WATERWAVES_FRAG_330: &str = r#"#version 330 core
in vec2 v_uv;
uniform sampler2D u_tex0;
uniform vec3 u_color;
uniform float u_alpha;
uniform float u_time;
uniform float u_speed;
uniform float u_strength;
uniform float u_scale;
uniform float u_saturation;
uniform float u_contrast;
uniform float u_fade;
uniform float u_audio_energy;
out vec4 outColor;
vec4 apply_post(vec4 col) {
    float luma = dot(col.rgb, vec3(0.2126, 0.7152, 0.0722));
    vec3 rgb = mix(vec3(luma), col.rgb, u_saturation);
    vec3 contrasted = (rgb - 0.5) * u_contrast + 0.5;
    rgb = mix(rgb, contrasted, clamp(col.a, 0.0, 1.0));
    rgb *= 1.0 + u_audio_energy * 0.14;
    rgb = clamp(rgb, 0.0, 2.0) * u_fade;
    return vec4(rgb, col.a * u_fade);
}
void main() {
    float waveX = sin(v_uv.y * 28.0 * u_scale + u_time * u_speed * 2.2) * 0.004 * u_strength;
    float waveY = cos(v_uv.x * 22.0 * u_scale + u_time * u_speed * 1.7) * 0.003 * u_strength;
    vec2 uv = clamp(v_uv + vec2(waveX, waveY), 0.001, 0.999);
    vec4 c = texture(u_tex0, uv);
    outColor = apply_post(vec4(c.rgb * u_color, c.a * u_alpha));
}
"#;

const SHAKE_FRAG_330: &str = r#"#version 330 core
in vec2 v_uv;
uniform sampler2D u_tex0;
uniform vec3 u_color;
uniform float u_alpha;
uniform float u_time;
uniform float u_speed;
uniform float u_strength;
uniform float u_saturation;
uniform float u_contrast;
uniform float u_fade;
uniform float u_audio_energy;
out vec4 outColor;
vec4 apply_post(vec4 col) {
    float luma = dot(col.rgb, vec3(0.2126, 0.7152, 0.0722));
    vec3 rgb = mix(vec3(luma), col.rgb, u_saturation);
    vec3 contrasted = (rgb - 0.5) * u_contrast + 0.5;
    rgb = mix(rgb, contrasted, clamp(col.a, 0.0, 1.0));
    rgb *= 1.0 + u_audio_energy * 0.14;
    rgb = clamp(rgb, 0.0, 2.0) * u_fade;
    return vec4(rgb, col.a * u_fade);
}
void main() {
    float sway = sin(u_time * u_speed * 1.8 + v_uv.y * 6.0) * 0.006 * u_strength * (1.0 - v_uv.y);
    vec2 uv = clamp(v_uv + vec2(sway, 0.0), 0.001, 0.999);
    vec4 c = texture(u_tex0, uv);
    outColor = apply_post(vec4(c.rgb * u_color, c.a * u_alpha));
}
"#;

const PULSE_FRAG_330: &str = r#"#version 330 core
in vec2 v_uv;
uniform sampler2D u_tex0;
uniform vec3 u_color;
uniform float u_alpha;
uniform float u_time;
uniform float u_speed;
uniform float u_strength;
uniform float u_saturation;
uniform float u_contrast;
uniform float u_fade;
uniform float u_audio_energy;
out vec4 outColor;
vec4 apply_post(vec4 col) {
    float luma = dot(col.rgb, vec3(0.2126, 0.7152, 0.0722));
    vec3 rgb = mix(vec3(luma), col.rgb, u_saturation);
    vec3 contrasted = (rgb - 0.5) * u_contrast + 0.5;
    rgb = mix(rgb, contrasted, clamp(col.a, 0.0, 1.0));
    rgb *= 1.0 + u_audio_energy * 0.14;
    rgb = clamp(rgb, 0.0, 2.0) * u_fade;
    return vec4(rgb, col.a * u_fade);
}
void main() {
    float p = 0.72 + 0.28 * sin(u_time * u_speed * 2.5);
    float mul = mix(1.0, p, clamp(u_strength, 0.0, 1.5));
    vec4 c = texture(u_tex0, v_uv);
    outColor = apply_post(vec4(c.rgb * u_color * mul, c.a * u_alpha));
}
"#;

const WATERRIPPLE_FRAG_330: &str = r#"#version 330 core
in vec2 v_uv;
uniform sampler2D u_tex0;
uniform sampler2D u_mask;
uniform sampler2D u_normal;
uniform float u_hasMask;
uniform float u_time;
uniform float u_speed;
uniform float u_scale;
uniform float u_strength;
uniform float u_ratio;
uniform float u_scrollSpeed;
uniform float u_direction;
uniform vec2 u_res0;
uniform vec3 u_color;
uniform float u_alpha;
uniform float u_saturation;
uniform float u_contrast;
uniform float u_fade;
uniform float u_audio_energy;
out vec4 outColor;
vec2 rot2(vec2 v, float a) {
    float c = cos(a), s = sin(a);
    return vec2(v.x * c - v.y * s, v.x * s + v.y * c);
}
vec4 apply_post(vec4 col) {
    float luma = dot(col.rgb, vec3(0.2126, 0.7152, 0.0722));
    vec3 rgb = mix(vec3(luma), col.rgb, u_saturation);
    vec3 contrasted = (rgb - 0.5) * u_contrast + 0.5;
    rgb = mix(rgb, contrasted, clamp(col.a, 0.0, 1.0));
    rgb *= 1.0 + u_audio_energy * 0.14;
    rgb = clamp(rgb, 0.0, 2.0) * u_fade;
    return vec4(rgb, col.a * u_fade);
}
void main() {
    float mask = u_hasMask > 0.5 ? texture(u_mask, v_uv).r : 1.0;
    vec2 scroll = rot2(vec2(0.0, 1.0), u_direction) * u_scrollSpeed * u_scrollSpeed * u_time;
    vec2 uv1 = v_uv + u_time * u_speed * u_speed + scroll;
    vec2 uv2 = v_uv * 1.333 - u_time * u_speed * u_speed + scroll;
    float aspect = u_res0.x / max(1.0, u_res0.y);
    uv1 = vec2(uv1.x * aspect * u_scale, uv1.y * u_scale * u_ratio);
    uv2 = vec2(uv2.x * aspect * u_scale, uv2.y * u_scale * u_ratio);
    vec3 n1 = texture(u_normal, uv1).xyz * 2.0 - 1.0;
    vec3 n2 = texture(u_normal, uv2).xyz * 2.0 - 1.0;
    vec2 normalXY = normalize(vec3(n1.xy + n2.xy, max(0.01, n1.z))).xy;
    vec2 dispUV = clamp(v_uv + normalXY * u_strength * u_strength * mask, 0.001, 0.999);
    vec4 c = texture(u_tex0, dispUV);
    outColor = apply_post(vec4(c.rgb * u_color, c.a * u_alpha));
}
"#;

const TEXT_FX_FRAG_330: &str = r#"#version 330 core
in vec2 v_uv;
uniform sampler2D u_tex0;
uniform vec3 u_color;
uniform float u_alpha;
uniform float u_hasGrad;
uniform vec3 u_gradStart;
uniform vec3 u_gradEnd;
uniform float u_gradAngle;
uniform float u_gradScale;
uniform float u_gradOffset;
uniform float u_gradOpacity;
uniform float u_hasFade;
uniform float u_fadeAngle;
uniform float u_fadeStart;
uniform float u_fadeEnd;
uniform float u_startAlpha;
uniform float u_endAlpha;
uniform float u_saturation;
uniform float u_contrast;
uniform float u_fade;
uniform float u_audio_energy;
out vec4 outColor;
vec4 apply_post(vec4 col) {
    float luma = dot(col.rgb, vec3(0.2126, 0.7152, 0.0722));
    vec3 rgb = mix(vec3(luma), col.rgb, u_saturation);
    vec3 contrasted = (rgb - 0.5) * u_contrast + 0.5;
    rgb = mix(rgb, contrasted, clamp(col.a, 0.0, 1.0));
    rgb *= 1.0 + u_audio_energy * 0.14;
    rgb = clamp(rgb, 0.0, 2.0) * u_fade;
    return vec4(rgb, col.a * u_fade);
}
void main() {
    vec4 c = texture(u_tex0, v_uv);
    c.rgb *= u_color;
    c.a *= u_alpha;
    if (u_hasGrad > 0.5) {
        float rad = u_gradAngle * 0.0174532925;
        vec2 dir = vec2(cos(rad), sin(rad));
        float t = clamp(dot(v_uv - vec2(0.5), dir) / max(0.05, u_gradScale) + u_gradOffset, 0.0, 1.0);
        vec3 gcol = mix(u_gradStart, u_gradEnd, t);
        c.rgb = mix(c.rgb, gcol, u_gradOpacity);
    }
    if (u_hasFade > 0.5) {
        float rad = u_fadeAngle * 0.0174532925;
        vec2 dir = vec2(cos(rad), sin(rad));
        float proj = dot(v_uv - vec2(0.5), dir) + 0.5;
        float t = smoothstep(min(u_fadeStart, u_fadeEnd), max(u_fadeStart, u_fadeEnd), proj);
        if (u_fadeStart > u_fadeEnd) t = 1.0 - t;
        c.a *= mix(u_startAlpha, u_endAlpha, t);
    }
    outColor = apply_post(c);
}
"#;

const LIGHTSHAFTS_FRAG_330: &str = r#"#version 330 core
in vec2 v_uv;
uniform float u_time;
uniform int u_rayMode;
uniform vec2 u_center;
uniform vec2 u_scale;
uniform vec2 u_feather;
uniform float u_radius;
uniform float u_smoothness;
uniform float u_speed;
uniform float u_intensity;
uniform float u_exponent;
uniform vec3 u_colorStart;
uniform vec3 u_colorEnd;
uniform float u_startAngle;
uniform float u_endAngle;
uniform float u_saturation;
uniform float u_contrast;
uniform float u_fade;
uniform float u_audio_energy;
out vec4 outColor;
float hash21(vec2 p) {
    p = fract(p * vec2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}
float vnoise(vec2 p) {
    vec2 i = floor(p);
    vec2 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(
        mix(hash21(i), hash21(i + vec2(1.0, 0.0)), f.x),
        mix(hash21(i + vec2(0.0, 1.0)), hash21(i + vec2(1.0, 1.0)), f.x),
        f.y
    );
}
void main() {
    float coord = 0.0;
    float dist = 0.0;
    if (u_rayMode == 0) {
        vec2 d = v_uv - u_center;
        float a = atan(d.y, d.x);
        coord = fract((a + 3.14159265) / 6.2831853);
        dist = length(d) * 2.0;
    } else {
        coord = v_uv.x;
        dist = 1.0 - v_uv.y;
    }
    float angFade = 1.0;
    if (u_rayMode != 2) {
        float s0 = smoothstep(u_startAngle, u_startAngle + u_feather.x, coord);
        float s1 = 1.0 - smoothstep(u_endAngle - u_feather.y, u_endAngle, coord);
        angFade = clamp(s0 * s1, 0.0, 1.0);
    }
    float t = u_time * u_speed * 0.25;
    float n1 = vnoise(vec2(coord * 14.0 * u_scale.x + t, t * 0.7));
    float n2 = vnoise(vec2(coord * 29.0 * u_scale.x - t * 1.3, 4.2 + t * 0.4));
    float rays = smoothstep(0.5 - u_smoothness * 0.5, 0.5 + u_smoothness * 0.5, 0.55 * n1 + 0.45 * n2);
    float radial = 1.0 - smoothstep(u_radius * 0.2, max(0.05, u_radius * u_scale.y + 0.45), dist);
    float power = pow(clamp(rays * radial * angFade, 0.0, 1.0), max(0.1, u_exponent)) * u_intensity;
    vec3 col = mix(u_colorStart, u_colorEnd, clamp(dist, 0.0, 1.0));
    float luma = dot(col, vec3(0.2126, 0.7152, 0.0722));
    col = mix(vec3(luma), col, u_saturation);
    col = clamp((col - 0.5) * u_contrast + 0.5, 0.0, 2.0);
    float eff_power = power * (1.0 + u_audio_energy * 0.14) * u_fade;
    outColor = vec4(col * eff_power, eff_power);
}
"#;

const PARTICLE_FRAG_330: &str = r#"#version 330 core
in vec2 v_uv;
uniform sampler2D u_tex0;
uniform float u_hasTex;
uniform vec3 u_color;
uniform float u_alpha;
uniform float u_saturation;
uniform float u_contrast;
uniform float u_fade;
uniform float u_audio_energy;
out vec4 outColor;
vec4 apply_post(vec4 col) {
    float luma = dot(col.rgb, vec3(0.2126, 0.7152, 0.0722));
    vec3 rgb = mix(vec3(luma), col.rgb, u_saturation);
    vec3 contrasted = (rgb - 0.5) * u_contrast + 0.5;
    rgb = mix(rgb, contrasted, clamp(col.a, 0.0, 1.0));
    rgb *= 1.0 + u_audio_energy * 0.14;
    rgb = clamp(rgb, 0.0, 2.0) * u_fade;
    return vec4(rgb, col.a * u_fade);
}
void main() {
    if (u_hasTex > 0.5) {
        vec4 c = texture(u_tex0, v_uv);
        outColor = apply_post(vec4(c.rgb * u_color, c.a * u_alpha));
    } else {
        float d = length(v_uv - vec2(0.5)) * 2.0;
        float falloff = smoothstep(1.0, 0.0, d);
        outColor = apply_post(vec4(u_color, falloff * u_alpha));
    }
}
"#;

/// Magic header for persisted OpenGL program binaries (mirrors Wallpaper Engine's `SHTC0001`).
const SHADER_CACHE_MAGIC: &[u8; 8] = b"RWSC0001";

fn fnv1a_64(parts: &[&[u8]]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for &b in *part {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        hash ^= 0xff;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn encode_shader_cache_blob(format: u32, buffer: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(16 + buffer.len());
    out.extend_from_slice(SHADER_CACHE_MAGIC);
    out.extend_from_slice(&format.to_le_bytes());
    out.extend_from_slice(&(buffer.len() as u32).to_le_bytes());
    out.extend_from_slice(buffer);
    out
}

fn decode_shader_cache_blob(bytes: &[u8]) -> Option<(u32, &[u8])> {
    if bytes.len() < 16 || &bytes[..8] != SHADER_CACHE_MAGIC {
        return None;
    }
    let format = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    let len = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]) as usize;
    let payload = bytes.get(16..16 + len)?;
    Some((format, payload))
}

fn shader_cache_path(key: u64) -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(
        PathBuf::from(base)
            .join("RustWallpaper")
            .join("cache")
            .join("shaders")
            .join(format!("{key:016x}.bin")),
    )
}

unsafe fn compile_program(
    gl: &glow::Context,
    vert_src: &str,
    frag_src: &str,
) -> Result<glow::Program, String> {
    let supports_binary = gl.get_parameter_i32(glow::NUM_PROGRAM_BINARY_FORMATS) > 0;
    let cache_key = if supports_binary {
        let renderer = gl.get_parameter_string(glow::RENDERER);
        let version = gl.get_parameter_string(glow::VERSION);
        Some(fnv1a_64(&[
            renderer.as_bytes(),
            version.as_bytes(),
            vert_src.as_bytes(),
            frag_src.as_bytes(),
        ]))
    } else {
        None
    };

    // Fast path: load pre-linked driver binary (`RWSC0001`) if valid.
    if let Some(path) = cache_key.and_then(shader_cache_path) {
        if let Ok(raw) = fs::read(&path) {
            if let Some((format, payload)) = decode_shader_cache_blob(&raw) {
                if let Ok(program) = gl.create_program() {
                    let bin = glow::ProgramBinary {
                        buffer: payload.to_vec(),
                        format,
                    };
                    gl.program_binary(program, &bin);
                    if gl.get_program_link_status(program) {
                        return Ok(program);
                    }
                    gl.delete_program(program);
                }
            }
        }
    }

    let program = gl.create_program().map_err(|e| e.to_string())?;
    let vs = gl
        .create_shader(glow::VERTEX_SHADER)
        .map_err(|e| e.to_string())?;
    gl.shader_source(vs, vert_src);
    gl.compile_shader(vs);
    if !gl.get_shader_compile_status(vs) {
        let log = gl.get_shader_info_log(vs);
        gl.delete_shader(vs);
        gl.delete_program(program);
        return Err(format!("Vertex shader compile error: {log}"));
    }

    let fs = gl
        .create_shader(glow::FRAGMENT_SHADER)
        .map_err(|e| e.to_string())?;
    gl.shader_source(fs, frag_src);
    gl.compile_shader(fs);
    if !gl.get_shader_compile_status(fs) {
        let log = gl.get_shader_info_log(fs);
        gl.delete_shader(vs);
        gl.delete_shader(fs);
        gl.delete_program(program);
        return Err(format!("Fragment shader compile error: {log}"));
    }

    gl.attach_shader(program, vs);
    gl.attach_shader(program, fs);
    gl.link_program(program);
    gl.delete_shader(vs);
    gl.delete_shader(fs);

    if !gl.get_program_link_status(program) {
        let log = gl.get_program_info_log(program);
        gl.delete_program(program);
        return Err(format!("Shader link error: {log}"));
    }

    // Best-effort persist of linked program binary for faster cold starts.
    if let Some(path) = cache_key.and_then(shader_cache_path) {
        if let Some(bin) = gl.get_program_binary(program) {
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let blob = encode_shader_cache_blob(bin.format, &bin.buffer);
            let _ = fs::write(&path, blob);
        }
    }

    Ok(program)
}

unsafe fn upload_rgba_texture(
    gl: &glow::Context,
    width: u32,
    height: u32,
    rgba: &[u8],
    wrap_repeat: bool,
) -> Result<glow::Texture, String> {
    let tex = gl.create_texture().map_err(|e| e.to_string())?;
    gl.bind_texture(glow::TEXTURE_2D, Some(tex));
    let wrap = if wrap_repeat {
        glow::REPEAT
    } else {
        glow::CLAMP_TO_EDGE
    };
    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, wrap as i32);
    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, wrap as i32);
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_MIN_FILTER,
        glow::LINEAR as i32,
    );
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_MAG_FILTER,
        glow::LINEAR as i32,
    );
    gl.tex_image_2d(
        glow::TEXTURE_2D,
        0,
        glow::RGBA8 as i32,
        width as i32,
        height as i32,
        0,
        glow::RGBA,
        glow::UNSIGNED_BYTE,
        Some(rgba),
    );
    gl.bind_texture(glow::TEXTURE_2D, None);
    Ok(tex)
}

fn load_image_texture(
    gl: &glow::Context,
    path: &Path,
    wrap_repeat: bool,
    total_tex_bytes: &mut u64,
) -> Option<glow::Texture> {
    let img = image::open(path).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    let tex = unsafe { upload_rgba_texture(gl, w, h, img.as_raw(), wrap_repeat) }.ok()?;
    *total_tex_bytes = total_tex_bytes.saturating_add((w as u64) * (h as u64) * 4);
    drop(img); // Immediately release CPU RAM after GPU upload
    Some(tex)
}

// --- Live Clock / Text Evaluation & ab_glyph Rasterization ---

pub fn evaluate_text_binding(
    binding: Option<&str>,
    fallback: Option<&str>,
    hour_12h: bool,
) -> String {
    let now = Local::now();
    match binding {
        Some("time_hhmmss") => {
            if hour_12h {
                let (_, h) = now.hour12();
                format!("{h:02}:{:02}:{:02}", now.minute(), now.second())
            } else {
                format!("{:02}:{:02}:{:02}", now.hour(), now.minute(), now.second())
            }
        }
        Some("time_hhmm") => {
            if hour_12h {
                let (_, h) = now.hour12();
                format!("{h:02}:{:02}", now.minute())
            } else {
                format!("{:02}:{:02}", now.hour(), now.minute())
            }
        }
        Some("time_hh") => {
            if hour_12h {
                let (_, h) = now.hour12();
                format!("{h:02}")
            } else {
                format!("{:02}", now.hour())
            }
        }
        Some("time_mm") => format!("{:02}", now.minute()),
        Some("time_ss") => format!("{:02}", now.second()),
        Some("weekday") => now.format("%A").to_string().to_uppercase(),
        Some("date_long") => format!("{} {} {}", now.format("%A,"), now.format("%B"), now.day()),
        Some("date") => format!("{:02} / {:02} / {}", now.month(), now.day(), now.year()),
        Some("ampm") => {
            let (is_pm, _) = now.hour12();
            if is_pm {
                "PM".into()
            } else {
                "AM".into()
            }
        }
        _ => fallback.unwrap_or("").to_string(),
    }
}

pub fn rasterize_text_bitmap(
    font: &ab_glyph::FontRef<'_>,
    text: &str,
    pointsize: f32,
    width: u32,
    height: u32,
    halign: &str,
    valign: &str,
) -> Vec<u8> {
    use ab_glyph::{Font, PxScale, ScaleFont};

    let w = width.max(16) as usize;
    let h = height.max(16) as usize;
    let mut buf = vec![0u8; w * h * 4];
    if text.trim().is_empty() {
        return buf;
    }

    let px = (pointsize * 1.45).clamp(12.0, (h as f32) * 0.92);
    let scale = PxScale::from(px);
    let scaled = font.as_scaled(scale);

    let mut glyphs = Vec::new();
    let mut pen_x = 0.0f32;
    let mut prev: Option<ab_glyph::GlyphId> = None;
    for ch in text.chars() {
        let gid = font.glyph_id(ch);
        if let Some(p) = prev {
            pen_x += scaled.kern(p, gid);
        }
        let g = gid.with_scale_and_position(scale, ab_glyph::point(pen_x, 0.0));
        pen_x += scaled.h_advance(gid);
        prev = Some(gid);
        glyphs.push(g);
    }

    let text_w = pen_x.max(1.0);
    let start_x = match halign.to_ascii_lowercase().as_str() {
        "left" => 8.0,
        "right" => (w as f32 - text_w - 8.0).max(0.0),
        _ => (w as f32 - text_w) * 0.5,
    };
    let ascent = scaled.ascent();
    let descent = scaled.descent();
    let text_h = (ascent - descent).max(1.0);
    let baseline_y = match valign.to_ascii_lowercase().as_str() {
        "top" => ascent + 4.0,
        "bottom" => h as f32 + descent - 4.0,
        _ => (h as f32 - text_h) * 0.5 + ascent,
    };

    for mut g in glyphs {
        g.position.x += start_x;
        g.position.y += baseline_y;
        if let Some(og) = font.outline_glyph(g) {
            let bounds = og.px_bounds();
            let shadow_off = (px * 0.025).round().clamp(1.0, 4.0) as i32;
            og.draw(|gx, gy, cov| {
                // Subtle drop-shadow pass for glass-like readability over bright art.
                let sx = bounds.min.x as i32 + gx as i32 + shadow_off;
                let sy = bounds.min.y as i32 + gy as i32 + shadow_off;
                if sx >= 0 && sx < w as i32 && sy >= 0 && sy < h as i32 {
                    let sidx = (sy as usize * w + sx as usize) * 4;
                    let sa = (cov.clamp(0.0, 1.0) * 115.0).round() as u8;
                    if buf[sidx + 3] < sa {
                        buf[sidx] = 0;
                        buf[sidx + 1] = 0;
                        buf[sidx + 2] = 0;
                        buf[sidx + 3] = sa;
                    }
                }
                let px_x = bounds.min.x as i32 + gx as i32;
                let px_y = bounds.min.y as i32 + gy as i32;
                if px_x >= 0 && px_x < w as i32 && px_y >= 0 && px_y < h as i32 {
                    let idx = (px_y as usize * w + px_x as usize) * 4;
                    let a = (cov.clamp(0.0, 1.0) * 255.0).round() as u8;
                    if a > 0 {
                        let inv = 1.0 - (a as f32 / 255.0);
                        buf[idx] = (255.0 * (a as f32 / 255.0) + buf[idx] as f32 * inv)
                            .round()
                            .clamp(0.0, 255.0) as u8;
                        buf[idx + 1] = (255.0 * (a as f32 / 255.0) + buf[idx + 1] as f32 * inv)
                            .round()
                            .clamp(0.0, 255.0) as u8;
                        buf[idx + 2] = (255.0 * (a as f32 / 255.0) + buf[idx + 2] as f32 * inv)
                            .round()
                            .clamp(0.0, 255.0) as u8;
                        buf[idx + 3] = buf[idx + 3].max(a);
                    }
                }
            });
        }
    }
    buf
}

fn load_font_bytes_map(scene_dir: &Path, bundle: &CompiledSceneBundle) -> HashMap<String, Vec<u8>> {
    let mut map = HashMap::new();
    for f in &bundle.fonts {
        if let Ok(bytes) = fs::read(scene_dir.join(&f.url)) {
            map.insert(f.family.clone(), bytes);
        }
    }
    // Auto-discover any TTF/OTF font bundled in `<scene_dir>/fonts/`.
    if let Ok(entries) = fs::read_dir(scene_dir.join("fonts")) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("ttf") || e.eq_ignore_ascii_case("otf"))
            {
                if let (Some(stem), Ok(bytes)) =
                    (p.file_stem().and_then(|s| s.to_str()), fs::read(&p))
                {
                    map.entry(stem.to_string()).or_insert(bytes);
                }
            }
        }
    }
    if let Ok(bold) = fs::read(r"C:\Windows\Fonts\segoeuib.ttf")
        .or_else(|_| fs::read(r"C:\Windows\Fonts\bahnschrift.ttf"))
        .or_else(|_| fs::read(r"C:\Windows\Fonts\arialbd.ttf"))
    {
        map.insert("__clock_bold__".into(), bold);
    }
    if let Ok(semi) = fs::read(r"C:\Windows\Fonts\segoeuisl.ttf")
        .or_else(|_| fs::read(r"C:\Windows\Fonts\segoeui.ttf"))
        .or_else(|_| fs::read(r"C:\Windows\Fonts\arial.ttf"))
    {
        map.insert("__clock_date__".into(), semi);
    }
    if let Ok(fallback) = fs::read(r"C:\Windows\Fonts\segoeui.ttf")
        .or_else(|_| fs::read(r"C:\Windows\Fonts\arial.ttf"))
    {
        map.insert("__fallback__".into(), fallback);
    }
    map
}

// --- 2D GPU Particle Pool ---

#[derive(Debug, Clone)]
pub struct ParticleInstance {
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    pub size: f32,
    pub age: f32,
    pub max_age: f32,
}

#[derive(Debug, Clone)]
pub struct ParticlePool {
    pub instances: Vec<ParticleInstance>,
    spawn_acc: f32,
    rng_state: u64,
}

impl ParticlePool {
    pub fn new(seed: u64) -> Self {
        Self {
            instances: Vec::with_capacity(128),
            spawn_acc: 0.0,
            rng_state: seed.max(1),
        }
    }

    fn next_f32(&mut self) -> f32 {
        let mut x = self.rng_state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng_state = x;
        ((x >> 40) as f32) / ((1u64 << 24) as f32)
    }

    pub fn step(&mut self, cfg: &CompiledParticle, dt: f32, speed_mul: f32) {
        let dt_eff = (dt * speed_mul).clamp(0.0, 0.1);
        for p in &mut self.instances {
            p.vx += cfg.gravity[0] * dt_eff;
            p.vy += cfg.gravity[1] * dt_eff;
            p.x += p.vx * dt_eff;
            p.y += p.vy * dt_eff;
            p.age += dt_eff;
        }
        self.instances.retain(|p| p.age < p.max_age);

        self.spawn_acc += cfg.rate * dt_eff;
        while self.spawn_acc >= 1.0 && self.instances.len() < 240 {
            self.spawn_acc -= 1.0;
            let rx = (self.next_f32() - 0.5) * cfg.emitter_size[0];
            let ry = (self.next_f32() - 0.5) * cfg.emitter_size[1];
            let spd = cfg.speed_min + self.next_f32() * (cfg.speed_max - cfg.speed_min);
            let ang = (self.next_f32() - 0.5) * 0.8 - std::f32::consts::FRAC_PI_2;
            let sz = cfg.size_min + self.next_f32() * (cfg.size_max - cfg.size_min);
            self.instances.push(ParticleInstance {
                x: cfg.emitter_origin[0] + rx,
                y: cfg.emitter_origin[1] + ry,
                vx: spd * ang.cos(),
                vy: spd * ang.sin(),
                size: sz,
                age: 0.0,
                max_age: cfg.lifetime.max(0.25),
            });
        }
    }
}

// --- Parameter & Transform Helpers ---

fn param_f32(eff: &CompiledEffect, key: &str, default: f32) -> f32 {
    eff.params
        .get(key)
        .and_then(|v| {
            v.as_f64()
                .map(|n| n as f32)
                .or_else(|| v.as_str().and_then(|s| s.trim().parse::<f32>().ok()))
        })
        .unwrap_or(default)
}

fn param_vec3(eff: &CompiledEffect, keys: &[&str], default: [f32; 3]) -> [f32; 3] {
    for k in keys {
        if let Some(s) = eff.params.get(*k).and_then(|v| v.as_str()) {
            let parts: Vec<f32> = s
                .split_whitespace()
                .filter_map(|p| p.parse::<f32>().ok())
                .collect();
            if parts.len() >= 3 {
                return [parts[0], parts[1], parts[2]];
            }
        }
    }
    default
}

fn resolve_world_transform(
    idx: usize,
    objects: &[CompiledObject],
    by_id: &HashMap<i64, usize>,
) -> ([f32; 2], [f32; 2], f32) {
    let mut chain = Vec::new();
    let mut cur = Some(idx);
    let mut guard = 0usize;
    while let Some(i) = cur {
        if guard > 32 {
            break;
        }
        guard += 1;
        chain.push(i);
        cur = objects[i].parent.and_then(|pid| by_id.get(&pid).copied());
    }
    let mut x = 0.0f32;
    let mut y = 0.0f32;
    let mut sx = 1.0f32;
    let mut sy = 1.0f32;
    let mut angle = 0.0f32;
    for &i in chain.iter().rev() {
        let o = &objects[i];
        x += o.origin[0] * sx;
        y += o.origin[1] * sy;
        sx *= o.scale[0];
        sy *= o.scale[1];
        angle += o.angles[2];
    }
    ([x, y], [sx, sy], angle)
}

// --- Main OpenGL 3.3 Render Loop ---

struct ShaderBank {
    quad: glow::Program,
    scroll: glow::Program,
    waterwaves: glow::Program,
    shake: glow::Program,
    pulse: glow::Program,
    waterripple: glow::Program,
    text_fx: glow::Program,
    lightshafts: glow::Program,
    particle: glow::Program,
}

impl ShaderBank {
    unsafe fn compile_all(gl: &glow::Context) -> Result<Self, String> {
        Ok(Self {
            quad: compile_program(gl, QUAD_VERT_330, QUAD_FRAG_330)?,
            scroll: compile_program(gl, QUAD_VERT_330, SCROLL_FRAG_330)?,
            waterwaves: compile_program(gl, QUAD_VERT_330, WATERWAVES_FRAG_330)?,
            shake: compile_program(gl, QUAD_VERT_330, SHAKE_FRAG_330)?,
            pulse: compile_program(gl, QUAD_VERT_330, PULSE_FRAG_330)?,
            waterripple: compile_program(gl, QUAD_VERT_330, WATERRIPPLE_FRAG_330)?,
            text_fx: compile_program(gl, QUAD_VERT_330, TEXT_FX_FRAG_330)?,
            lightshafts: compile_program(gl, QUAD_VERT_330, LIGHTSHAFTS_FRAG_330)?,
            particle: compile_program(gl, QUAD_VERT_330, PARTICLE_FRAG_330)?,
        })
    }

    unsafe fn destroy(&self, gl: &glow::Context) {
        for p in [
            self.quad,
            self.scroll,
            self.waterwaves,
            self.shake,
            self.pulse,
            self.waterripple,
            self.text_fx,
            self.lightshafts,
            self.particle,
        ] {
            gl.delete_program(p);
        }
    }
}

/// Remembers uniform locations so the driver is asked only once per shader.
struct UniformCache<P, L> {
    locations: std::cell::RefCell<HashMap<(P, &'static str), Option<L>>>,
}

impl<P: Copy + Eq + std::hash::Hash, L: Clone> UniformCache<P, L> {
    fn new() -> Self {
        Self {
            locations: Default::default(),
        }
    }

    fn get(&self, program: P, name: &'static str, query: impl FnOnce() -> Option<L>) -> Option<L> {
        self.locations
            .borrow_mut()
            .entry((program, name))
            .or_insert_with(query)
            .clone()
    }
}

type GlUniforms = UniformCache<glow::Program, glow::UniformLocation>;

unsafe fn uniform(
    gl: &glow::Context,
    cache: &GlUniforms,
    program: glow::Program,
    name: &'static str,
) -> Option<glow::UniformLocation> {
    cache.get(program, name, || gl.get_uniform_location(program, name))
}

#[allow(clippy::too_many_arguments)]
unsafe fn set_common_uniforms(
    gl: &glow::Context,
    cache: &GlUniforms,
    prog: glow::Program,
    rect: [f32; 4],
    angle: f32,
    scene: [f32; 2],
    cover: [f32; 2],
    parallax: [f32; 2],
) {
    if let Some(loc) = uniform(gl, cache, prog, "u_rect") {
        gl.uniform_4_f32(Some(&loc), rect[0], rect[1], rect[2], rect[3]);
    }
    if let Some(loc) = uniform(gl, cache, prog, "u_angle") {
        gl.uniform_1_f32(Some(&loc), angle);
    }
    if let Some(loc) = uniform(gl, cache, prog, "u_scene") {
        gl.uniform_2_f32(Some(&loc), scene[0], scene[1]);
    }
    if let Some(loc) = uniform(gl, cache, prog, "u_cover") {
        gl.uniform_2_f32(Some(&loc), cover[0], cover[1]);
    }
    if let Some(loc) = uniform(gl, cache, prog, "u_parallax") {
        gl.uniform_2_f32(Some(&loc), parallax[0], parallax[1]);
    }
}

unsafe fn set_post_uniforms(
    gl: &glow::Context,
    cache: &GlUniforms,
    prog: glow::Program,
    saturation: f32,
    contrast: f32,
    fade: f32,
    audio_energy: f32,
) {
    if let Some(loc) = uniform(gl, cache, prog, "u_saturation") {
        gl.uniform_1_f32(Some(&loc), saturation);
    }
    if let Some(loc) = uniform(gl, cache, prog, "u_contrast") {
        gl.uniform_1_f32(Some(&loc), contrast);
    }
    if let Some(loc) = uniform(gl, cache, prog, "u_fade") {
        gl.uniform_1_f32(Some(&loc), fade);
    }
    if let Some(loc) = uniform(gl, cache, prog, "u_audio_energy") {
        gl.uniform_1_f32(Some(&loc), audio_energy);
    }
}

struct ScaleFbo {
    fbo: glow::Framebuffer,
    color_tex: glow::Texture,
    width: u32,
    height: u32,
}

unsafe fn create_scale_fbo(gl: &glow::Context, w: u32, h: u32) -> Option<ScaleFbo> {
    let fbo = gl.create_framebuffer().ok()?;
    let color_tex = gl.create_texture().ok()?;
    gl.bind_texture(glow::TEXTURE_2D, Some(color_tex));
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_MIN_FILTER,
        glow::LINEAR as i32,
    );
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_MAG_FILTER,
        glow::LINEAR as i32,
    );
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_WRAP_S,
        glow::CLAMP_TO_EDGE as i32,
    );
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_WRAP_T,
        glow::CLAMP_TO_EDGE as i32,
    );
    gl.tex_image_2d(
        glow::TEXTURE_2D,
        0,
        glow::RGBA8 as i32,
        w as i32,
        h as i32,
        0,
        glow::RGBA,
        glow::UNSIGNED_BYTE,
        None,
    );
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
    gl.framebuffer_texture_2d(
        glow::FRAMEBUFFER,
        glow::COLOR_ATTACHMENT0,
        glow::TEXTURE_2D,
        Some(color_tex),
        0,
    );
    let complete = gl.check_framebuffer_status(glow::FRAMEBUFFER) == glow::FRAMEBUFFER_COMPLETE;
    gl.bind_framebuffer(glow::FRAMEBUFFER, None);
    gl.bind_texture(glow::TEXTURE_2D, None);
    if !complete {
        gl.delete_texture(color_tex);
        gl.delete_framebuffer(fbo);
        return None;
    }
    Some(ScaleFbo {
        fbo,
        color_tex,
        width: w,
        height: h,
    })
}

fn run_gl_render_loop(
    child_hwnd_raw: isize,
    mut win_w: u32,
    mut win_h: u32,
    scene_dir: &Path,
    bundle: CompiledSceneBundle,
    control: Arc<SceneRuntimeControl>,
    init_tx: &std::sync::mpsc::Sender<Result<(), String>>,
) -> Result<(), String> {
    unsafe {
        let child_hwnd = HWND(child_hwnd_raw as *mut std::ffi::c_void);
        let hdc = GetDC(child_hwnd);
        let (hglrc, _) = match create_wgl_33_context(hdc) {
            Ok(v) => v,
            Err(e) => {
                let _ = ReleaseDC(child_hwnd, hdc);
                return Err(e);
            }
        };

        let gl = match load_glow_context() {
            Ok(g) => g,
            Err(e) => {
                let _ = wglMakeCurrent(HDC::default(), HGLRC::default());
                let _ = wglDeleteContext(hglrc);
                let _ = ReleaseDC(child_hwnd, hdc);
                return Err(e);
            }
        };

        let shaders = match ShaderBank::compile_all(&gl) {
            Ok(s) => s,
            Err(e) => {
                let _ = wglMakeCurrent(HDC::default(), HGLRC::default());
                let _ = wglDeleteContext(hglrc);
                let _ = ReleaseDC(child_hwnd, hdc);
                return Err(e);
            }
        };

        // Unit quad VAO + VBO
        #[rustfmt::skip]
        let verts: [f32; 16] = [
            0.0, 0.0, 0.0, 1.0,
            1.0, 0.0, 1.0, 1.0,
            0.0, 1.0, 0.0, 0.0,
            1.0, 1.0, 1.0, 0.0,
        ];
        let vao = gl.create_vertex_array().map_err(|e| e.to_string())?;
        let vbo = gl.create_buffer().map_err(|e| e.to_string())?;
        gl.bind_vertex_array(Some(vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
        let vert_bytes =
            std::slice::from_raw_parts(verts.as_ptr() as *const u8, std::mem::size_of_val(&verts));
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, vert_bytes, glow::STATIC_DRAW);
        gl.enable_vertex_attrib_array(0);
        gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 16, 0);
        gl.enable_vertex_attrib_array(1);
        gl.vertex_attrib_pointer_f32(1, 2, glow::FLOAT, false, 16, 8);

        // Preload textures onto GPU (CPU buffers dropped immediately inside load_image_texture)
        let mut tex_map: HashMap<String, glow::Texture> = HashMap::new();
        let mut total_tex_bytes: u64 = 0;
        for obj in &bundle.objects {
            if let Some(rel) = &obj.texture {
                if !tex_map.contains_key(rel) {
                    if let Some(t) =
                        load_image_texture(&gl, &scene_dir.join(rel), false, &mut total_tex_bytes)
                    {
                        tex_map.insert(rel.clone(), t);
                    }
                }
            }
            for eff in &obj.effects {
                let repeat = eff.kind == "waterripple" || eff.kind == "scroll";
                for rel in eff.textures.iter().flatten() {
                    if !tex_map.contains_key(rel) {
                        if let Some(t) = load_image_texture(
                            &gl,
                            &scene_dir.join(rel),
                            repeat,
                            &mut total_tex_bytes,
                        ) {
                            tex_map.insert(rel.clone(), t);
                        }
                    }
                }
            }
        }
        for p in &bundle.particles {
            if let Some(rel) = &p.texture {
                if !tex_map.contains_key(rel) {
                    if let Some(t) =
                        load_image_texture(&gl, &scene_dir.join(rel), false, &mut total_tex_bytes)
                    {
                        tex_map.insert(rel.clone(), t);
                    }
                }
            }
        }
        control
            .estimated_texture_bytes
            .store(total_tex_bytes, std::sync::atomic::Ordering::Relaxed);

        let font_bytes = load_font_bytes_map(scene_dir, &bundle);
        let mut text_cache: HashMap<i64, (String, glow::Texture)> = HashMap::new();
        let mut particle_pools: Vec<ParticlePool> = bundle
            .particles
            .iter()
            .enumerate()
            .map(|(i, _)| ParticlePool::new(0x9E37_79B9_7F4A_7C15 ^ (i as u64 + 1)))
            .collect();

        let by_id: HashMap<i64, usize> = bundle
            .objects
            .iter()
            .enumerate()
            .map(|(i, o)| (o.id, i))
            .collect();

        let uniforms = GlUniforms::new();
        gl.enable(glow::BLEND);
        let _ = init_tx.send(Ok(()));

        let mut scale_fbo: Option<ScaleFbo> = None;
        let mut elapsed = 0.0f32;
        let mut last_tick = Instant::now();
        let mut fps_window_start = Instant::now();
        let mut fps_window_frames: u32 = 0;
        let mut px_smooth = [0.0f32, 0.0f32];
        let pacer = HighResFramePacer::new();
        let mut on_battery = crate::events::query_power_status()
            .map(|(b, _)| b)
            .unwrap_or(false);

        loop {
            let (
                paused,
                fps_cap,
                render_scale,
                settings,
                fade_level,
                reduced_motion,
                lower_contrast,
                motion_intensity,
                audio_bands,
                resize,
                stop,
            ) = {
                let mut g = control.state.lock().unwrap();
                while g.paused && !g.stop {
                    g = control.wake.wait(g).unwrap();
                    last_tick = Instant::now();
                }
                let r = g.resize.take();
                (
                    g.paused,
                    g.fps_cap,
                    g.render_scale,
                    g.settings.clone(),
                    g.fade_level,
                    g.reduced_motion,
                    g.lower_contrast,
                    g.motion_intensity,
                    g.audio_bands,
                    r,
                    g.stop,
                )
            };

            if stop {
                break;
            }
            if paused {
                continue;
            }

            let effective_motion = if reduced_motion {
                0.25
            } else {
                motion_intensity
            };
            let effective_saturation = settings.saturation.clamp(0.0, 2.0);
            let effective_contrast =
                (settings.contrast * if lower_contrast { 0.78 } else { 1.0 }).clamp(0.2, 2.0);
            let bass_energy = audio_bands[..6].iter().sum::<f32>() / 6.0;
            let full_energy = audio_bands.iter().sum::<f32>() / 16.0;
            let audio_energy = (bass_energy * 0.7 + full_energy * 0.3).clamp(0.0, 1.0);

            let frame_start = Instant::now();
            let raw_dt = (frame_start - last_tick).as_secs_f32().clamp(0.0, 0.1);
            last_tick = frame_start;
            elapsed += raw_dt * settings.effect_speed * effective_motion;

            if let Some((nw, nh)) = resize {
                win_w = nw.max(1);
                win_h = nh.max(1);
            }

            // Determine effective scale & fps
            let eff_scale = (render_scale * settings.render_scale).clamp(0.5, 1.0);
            let target_w = ((win_w as f32) * eff_scale).round().max(64.0) as u32;
            let target_h = ((win_h as f32) * eff_scale).round().max(64.0) as u32;

            let use_fbo = eff_scale < 0.99;
            if use_fbo {
                let need_new = scale_fbo
                    .as_ref()
                    .is_none_or(|f| f.width != target_w || f.height != target_h);
                if need_new {
                    if let Some(old) = scale_fbo.take() {
                        gl.delete_texture(old.color_tex);
                        gl.delete_framebuffer(old.fbo);
                    }
                    scale_fbo = create_scale_fbo(&gl, target_w, target_h);
                }
            }

            if let Some(f) = scale_fbo.as_ref().filter(|_| use_fbo) {
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(f.fbo));
                gl.viewport(0, 0, f.width as i32, f.height as i32);
            } else {
                gl.bind_framebuffer(glow::FRAMEBUFFER, None);
                gl.viewport(0, 0, win_w as i32, win_h as i32);
            }

            gl.clear_color(
                bundle.clear_color[0],
                bundle.clear_color[1],
                bundle.clear_color[2],
                1.0,
            );
            gl.clear(glow::COLOR_BUFFER_BIT);

            // Cover aspect ratio mapping
            let scene_w = bundle.width as f32;
            let scene_h = bundle.height as f32;
            let scene_aspect = scene_w / scene_h.max(1.0);
            let win_aspect = (win_w as f32) / (win_h as f32).max(1.0);
            let cover = if win_aspect > scene_aspect {
                [1.0f32, win_aspect / scene_aspect]
            } else {
                [scene_aspect / win_aspect, 1.0f32]
            };

            // Cursor parallax via Win32 GetCursorPos
            if bundle.parallax && settings.parallax_enabled && !reduced_motion {
                let mut pt = POINT::default();
                if GetCursorPos(&mut pt).is_ok() {
                    let _ = ScreenToClient(child_hwnd, &mut pt);
                    let nx = ((pt.x as f32) / (win_w as f32).max(1.0) - 0.5).clamp(-1.0, 1.0);
                    let ny = -((pt.y as f32) / (win_h as f32).max(1.0) - 0.5).clamp(-1.0, 1.0);
                    let amt = bundle.parallax_amount * 48.0;
                    px_smooth[0] += (nx * amt - px_smooth[0]) * 0.12;
                    px_smooth[1] += (ny * amt - px_smooth[1]) * 0.12;
                }
            } else {
                px_smooth = [0.0, 0.0];
            }

            gl.bind_vertex_array(Some(vao));

            for (idx, obj) in bundle.objects.iter().enumerate() {
                if !obj.visible || obj.alpha <= 0.001 {
                    continue;
                }
                let ([wx, wy], [sx, sy], angle) =
                    resolve_world_transform(idx, &bundle.objects, &by_id);

                if obj.blending == "additive" {
                    gl.blend_func(glow::SRC_ALPHA, glow::ONE);
                } else {
                    gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
                }

                let bloom_boost = if obj.blending == "additive" {
                    1.0 + settings.bloom_intensity
                } else {
                    1.0
                };
                let eff_color = [
                    obj.color[0] * settings.color_tint[0] * settings.brightness * bloom_boost,
                    obj.color[1] * settings.color_tint[1] * settings.brightness * bloom_boost,
                    obj.color[2] * settings.color_tint[2] * settings.brightness * bloom_boost,
                ];

                if obj.kind == "image" {
                    let Some(tex_rel) = &obj.texture else {
                        continue;
                    };
                    let Some(&tex0) = tex_map.get(tex_rel) else {
                        continue;
                    };
                    let base_sz = obj
                        .size
                        .or_else(|| obj.texture_size.map(|d| [d[0] as f32, d[1] as f32]))
                        .unwrap_or([scene_w, scene_h]);
                    let w = base_sz[0] * sx;
                    let h = base_sz[1] * sy;
                    let rect = [wx - w * 0.5, wy - h * 0.5, w, h];

                    if let Some(wr) = obj.effects.iter().find(|e| e.kind == "waterripple") {
                        gl.use_program(Some(shaders.waterripple));
                        set_common_uniforms(
                            &gl,
                            &uniforms,
                            shaders.waterripple,
                            rect,
                            angle,
                            [scene_w, scene_h],
                            cover,
                            px_smooth,
                        );
                        set_post_uniforms(
                            &gl,
                            &uniforms,
                            shaders.waterripple,
                            effective_saturation,
                            effective_contrast,
                            fade_level,
                            audio_energy,
                        );
                        gl.active_texture(glow::TEXTURE0);
                        gl.bind_texture(glow::TEXTURE_2D, Some(tex0));
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.waterripple, "u_tex0") {
                            gl.uniform_1_i32(Some(&loc), 0);
                        }
                        let mask_tex = wr
                            .textures
                            .get(1)
                            .and_then(|o| o.as_ref())
                            .and_then(|k| tex_map.get(k))
                            .copied();
                        if let Some(mt) = mask_tex {
                            gl.active_texture(glow::TEXTURE1);
                            gl.bind_texture(glow::TEXTURE_2D, Some(mt));
                            if let Some(loc) =
                                uniform(&gl, &uniforms, shaders.waterripple, "u_mask")
                            {
                                gl.uniform_1_i32(Some(&loc), 1);
                            }
                            if let Some(loc) =
                                uniform(&gl, &uniforms, shaders.waterripple, "u_hasMask")
                            {
                                gl.uniform_1_f32(Some(&loc), 1.0);
                            }
                        } else if let Some(loc) =
                            uniform(&gl, &uniforms, shaders.waterripple, "u_hasMask")
                        {
                            gl.uniform_1_f32(Some(&loc), 0.0);
                        }
                        if let Some(nt) = wr
                            .textures
                            .get(2)
                            .and_then(|o| o.as_ref())
                            .and_then(|k| tex_map.get(k))
                            .copied()
                        {
                            gl.active_texture(glow::TEXTURE2);
                            gl.bind_texture(glow::TEXTURE_2D, Some(nt));
                            if let Some(loc) =
                                uniform(&gl, &uniforms, shaders.waterripple, "u_normal")
                            {
                                gl.uniform_1_i32(Some(&loc), 2);
                            }
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.waterripple, "u_time") {
                            gl.uniform_1_f32(Some(&loc), elapsed);
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.waterripple, "u_speed") {
                            gl.uniform_1_f32(Some(&loc), param_f32(wr, "ripple_speed", 0.08));
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.waterripple, "u_scale") {
                            gl.uniform_1_f32(Some(&loc), param_f32(wr, "ripple_scale", 3.5));
                        }
                        if let Some(loc) =
                            uniform(&gl, &uniforms, shaders.waterripple, "u_strength")
                        {
                            gl.uniform_1_f32(
                                Some(&loc),
                                param_f32(wr, "ripple_strength", 0.14) * settings.effect_intensity,
                            );
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.waterripple, "u_ratio") {
                            gl.uniform_1_f32(Some(&loc), param_f32(wr, "ripple_ratio", 1.0));
                        }
                        if let Some(loc) =
                            uniform(&gl, &uniforms, shaders.waterripple, "u_scrollSpeed")
                        {
                            gl.uniform_1_f32(Some(&loc), param_f32(wr, "scroll_speed", 0.0));
                        }
                        if let Some(loc) =
                            uniform(&gl, &uniforms, shaders.waterripple, "u_direction")
                        {
                            gl.uniform_1_f32(Some(&loc), param_f32(wr, "scroll_direction", 0.0));
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.waterripple, "u_res0") {
                            let res = obj.texture_size.unwrap_or([bundle.width, bundle.height]);
                            gl.uniform_2_f32(Some(&loc), res[0] as f32, res[1] as f32);
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.waterripple, "u_color") {
                            gl.uniform_3_f32(Some(&loc), eff_color[0], eff_color[1], eff_color[2]);
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.waterripple, "u_alpha") {
                            gl.uniform_1_f32(Some(&loc), obj.alpha);
                        }
                        gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
                    } else if let Some(eff) = obj.effects.iter().find(|e| {
                        matches!(e.kind.as_str(), "waterwaves" | "shake" | "scroll" | "pulse")
                    }) {
                        let prog = match eff.kind.as_str() {
                            "waterwaves" => shaders.waterwaves,
                            "shake" => shaders.shake,
                            "scroll" => shaders.scroll,
                            _ => shaders.pulse,
                        };
                        gl.use_program(Some(prog));
                        set_common_uniforms(
                            &gl,
                            &uniforms,
                            prog,
                            rect,
                            angle,
                            [scene_w, scene_h],
                            cover,
                            px_smooth,
                        );
                        set_post_uniforms(
                            &gl,
                            &uniforms,
                            prog,
                            effective_saturation,
                            effective_contrast,
                            fade_level,
                            audio_energy,
                        );
                        gl.active_texture(glow::TEXTURE0);
                        gl.bind_texture(glow::TEXTURE_2D, Some(tex0));
                        if let Some(loc) = uniform(&gl, &uniforms, prog, "u_tex0") {
                            gl.uniform_1_i32(Some(&loc), 0);
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, prog, "u_color") {
                            gl.uniform_3_f32(Some(&loc), eff_color[0], eff_color[1], eff_color[2]);
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, prog, "u_alpha") {
                            gl.uniform_1_f32(Some(&loc), obj.alpha);
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, prog, "u_time") {
                            gl.uniform_1_f32(Some(&loc), elapsed);
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, prog, "u_speed") {
                            gl.uniform_1_f32(Some(&loc), param_f32(eff, "speed", 1.0));
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, prog, "u_strength") {
                            gl.uniform_1_f32(
                                Some(&loc),
                                param_f32(eff, "strength", 1.0) * settings.effect_intensity,
                            );
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, prog, "u_scale") {
                            gl.uniform_1_f32(Some(&loc), param_f32(eff, "scale", 1.0));
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, prog, "u_scrollVel") {
                            gl.uniform_2_f32(
                                Some(&loc),
                                param_f32(eff, "speedx", 0.05),
                                param_f32(eff, "speedy", 0.0),
                            );
                        }
                        gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
                    } else {
                        gl.use_program(Some(shaders.quad));
                        set_common_uniforms(
                            &gl,
                            &uniforms,
                            shaders.quad,
                            rect,
                            angle,
                            [scene_w, scene_h],
                            cover,
                            px_smooth,
                        );
                        set_post_uniforms(
                            &gl,
                            &uniforms,
                            shaders.quad,
                            effective_saturation,
                            effective_contrast,
                            fade_level,
                            audio_energy,
                        );
                        gl.active_texture(glow::TEXTURE0);
                        gl.bind_texture(glow::TEXTURE_2D, Some(tex0));
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.quad, "u_tex0") {
                            gl.uniform_1_i32(Some(&loc), 0);
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.quad, "u_color") {
                            gl.uniform_3_f32(Some(&loc), eff_color[0], eff_color[1], eff_color[2]);
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.quad, "u_alpha") {
                            gl.uniform_1_f32(Some(&loc), obj.alpha);
                        }
                        gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
                    }
                } else if obj.kind == "text" {
                    let text = evaluate_text_binding(
                        obj.text_binding.as_deref(),
                        obj.text_value.as_deref(),
                        settings.hour_format_12h,
                    );
                    if text.trim().is_empty() {
                        continue;
                    }
                    let box_w = obj.size.map(|s| s[0]).unwrap_or(512.0).max(64.0);
                    let box_h = obj.size.map(|s| s[1]).unwrap_or(160.0).max(48.0);
                    let need_upload = text_cache
                        .get(&obj.id)
                        .is_none_or(|(cached, _)| cached != &text);

                    if need_upload {
                        let fbytes = obj
                            .font_family
                            .as_ref()
                            .and_then(|f| font_bytes.get(f))
                            .or_else(|| font_bytes.get("__fallback__"));
                        if let Some(fb) = fbytes {
                            if let Ok(font) = ab_glyph::FontRef::try_from_slice(fb) {
                                let rw = (box_w.min(1920.0) as u32).max(64);
                                let rh = (box_h.min(720.0) as u32).max(48);
                                let rgba = rasterize_text_bitmap(
                                    &font,
                                    &text,
                                    obj.pointsize,
                                    rw,
                                    rh,
                                    &obj.horizontalalign,
                                    &obj.verticalalign,
                                );
                                if let Ok(new_tex) = upload_rgba_texture(&gl, rw, rh, &rgba, false)
                                {
                                    if let Some((_, old_tex)) =
                                        text_cache.insert(obj.id, (text, new_tex))
                                    {
                                        gl.delete_texture(old_tex);
                                    }
                                }
                            }
                        }
                    }

                    let Some((_, text_tex)) = text_cache.get(&obj.id) else {
                        continue;
                    };
                    let w = box_w * sx;
                    let h = box_h * sy;
                    let rect = [wx - w * 0.5, wy - h * 0.5, w, h];

                    gl.use_program(Some(shaders.text_fx));
                    set_common_uniforms(
                        &gl,
                        &uniforms,
                        shaders.text_fx,
                        rect,
                        angle,
                        [scene_w, scene_h],
                        cover,
                        px_smooth,
                    );
                    set_post_uniforms(
                        &gl,
                        &uniforms,
                        shaders.text_fx,
                        effective_saturation,
                        effective_contrast,
                        fade_level,
                        audio_energy,
                    );
                    gl.active_texture(glow::TEXTURE0);
                    gl.bind_texture(glow::TEXTURE_2D, Some(*text_tex));
                    if let Some(loc) = uniform(&gl, &uniforms, shaders.text_fx, "u_tex0") {
                        gl.uniform_1_i32(Some(&loc), 0);
                    }
                    if let Some(loc) = uniform(&gl, &uniforms, shaders.text_fx, "u_color") {
                        gl.uniform_3_f32(Some(&loc), obj.color[0], obj.color[1], obj.color[2]);
                    }
                    if let Some(loc) = uniform(&gl, &uniforms, shaders.text_fx, "u_alpha") {
                        gl.uniform_1_f32(Some(&loc), obj.alpha);
                    }

                    if let Some(grad) = obj.effects.iter().find(|e| e.kind == "color_gradient") {
                        let c0 = param_vec3(grad, &["起始颜色", "colorstart"], [1.0, 1.0, 1.0]);
                        let c1 = param_vec3(grad, &["结束颜色", "colorend"], [0.8, 0.9, 1.0]);
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.text_fx, "u_hasGrad") {
                            gl.uniform_1_f32(Some(&loc), 1.0);
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.text_fx, "u_gradStart") {
                            gl.uniform_3_f32(Some(&loc), c0[0], c0[1], c0[2]);
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.text_fx, "u_gradEnd") {
                            gl.uniform_3_f32(Some(&loc), c1[0], c1[1], c1[2]);
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.text_fx, "u_gradAngle") {
                            gl.uniform_1_f32(Some(&loc), param_f32(grad, "渐变角度", 90.0));
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.text_fx, "u_gradScale") {
                            gl.uniform_1_f32(Some(&loc), param_f32(grad, "渐变缩放", 1.0));
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.text_fx, "u_gradOffset")
                        {
                            gl.uniform_1_f32(Some(&loc), param_f32(grad, "中心偏移", 0.5));
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.text_fx, "u_gradOpacity")
                        {
                            gl.uniform_1_f32(Some(&loc), param_f32(grad, "效果不透明度", 1.0));
                        }
                    } else if let Some(loc) = uniform(&gl, &uniforms, shaders.text_fx, "u_hasGrad")
                    {
                        gl.uniform_1_f32(Some(&loc), 0.0);
                    }

                    if let Some(fade) = obj.effects.iter().find(|e| e.kind == "gradient_fade") {
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.text_fx, "u_hasFade") {
                            gl.uniform_1_f32(Some(&loc), 1.0);
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.text_fx, "u_fadeAngle") {
                            gl.uniform_1_f32(Some(&loc), param_f32(fade, "angle", 90.0));
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.text_fx, "u_fadeStart") {
                            gl.uniform_1_f32(Some(&loc), param_f32(fade, "fadeStart", 0.0));
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.text_fx, "u_fadeEnd") {
                            gl.uniform_1_f32(Some(&loc), param_f32(fade, "fadeEnd", 1.0));
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.text_fx, "u_startAlpha")
                        {
                            gl.uniform_1_f32(Some(&loc), param_f32(fade, "startAlpha", 1.0));
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.text_fx, "u_endAlpha") {
                            gl.uniform_1_f32(Some(&loc), param_f32(fade, "endAlpha", 0.0));
                        }
                    } else if let Some(loc) = uniform(&gl, &uniforms, shaders.text_fx, "u_hasFade")
                    {
                        gl.uniform_1_f32(Some(&loc), 0.0);
                    }
                    gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
                } else if obj.kind == "effect_quad" {
                    if let Some(ls) = obj.effects.iter().find(|e| e.kind == "lightshafts") {
                        let w = obj.size.map(|s| s[0]).unwrap_or(scene_w)
                            * if sx < 0.35 { 1.0 } else { sx };
                        let h = obj.size.map(|s| s[1]).unwrap_or(scene_h)
                            * if sy < 0.35 { 1.0 } else { sy };
                        let rect = [wx - w * 0.5, wy - h * 0.5, w, h];

                        gl.blend_func(glow::ONE, glow::ONE);
                        gl.use_program(Some(shaders.lightshafts));
                        set_common_uniforms(
                            &gl,
                            &uniforms,
                            shaders.lightshafts,
                            rect,
                            angle,
                            [scene_w, scene_h],
                            cover,
                            px_smooth,
                        );
                        set_post_uniforms(
                            &gl,
                            &uniforms,
                            shaders.lightshafts,
                            effective_saturation,
                            effective_contrast,
                            fade_level,
                            audio_energy,
                        );
                        let c0 = param_vec3(ls, &["colorastart"], [1.0, 1.0, 1.0]);
                        let c1 = param_vec3(ls, &["colorend"], [0.44, 0.89, 1.0]);
                        let ray_mode = ls.combos.get("RAYMODE").copied().unwrap_or(1) as i32;
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.lightshafts, "u_time") {
                            gl.uniform_1_f32(Some(&loc), elapsed);
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.lightshafts, "u_rayMode")
                        {
                            gl.uniform_1_i32(Some(&loc), ray_mode);
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.lightshafts, "u_center")
                        {
                            gl.uniform_2_f32(Some(&loc), 0.5, 0.5);
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.lightshafts, "u_scale") {
                            let sc = param_vec3(ls, &["rayscale"], [0.66, 1.01, 0.0]);
                            gl.uniform_2_f32(Some(&loc), sc[0], sc[1]);
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.lightshafts, "u_feather")
                        {
                            let ft = param_vec3(ls, &["rayfeather"], [0.01, 0.07, 0.0]);
                            gl.uniform_2_f32(Some(&loc), ft[0], ft[1]);
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.lightshafts, "u_radius")
                        {
                            gl.uniform_1_f32(Some(&loc), param_f32(ls, "rayradius", 0.14));
                        }
                        if let Some(loc) =
                            uniform(&gl, &uniforms, shaders.lightshafts, "u_smoothness")
                        {
                            gl.uniform_1_f32(Some(&loc), param_f32(ls, "raysmoothness", 0.6));
                        }
                        if let Some(loc) = uniform(&gl, &uniforms, shaders.lightshafts, "u_speed") {
                            gl.uniform_1_f32(Some(&loc), param_f32(ls, "rayspeed", 0.39));
                        }
                        if let Some(loc) =
                            uniform(&gl, &uniforms, shaders.lightshafts, "u_intensity")
                        {
                            gl.uniform_1_f32(
                                Some(&loc),
                                param_f32(ls, "colorwintensity", 1.0) * settings.effect_intensity,
                            );
                        }
                        if let Some(loc) =
                            uniform(&gl, &uniforms, shaders.lightshafts, "u_exponent")
                        {
                            gl.uniform_1_f32(Some(&loc), param_f32(ls, "colorwexponent", 1.12));
                        }
                        if let Some(loc) =
                            uniform(&gl, &uniforms, shaders.lightshafts, "u_colorStart")
                        {
                            gl.uniform_3_f32(Some(&loc), c0[0], c0[1], c0[2]);
                        }
                        if let Some(loc) =
                            uniform(&gl, &uniforms, shaders.lightshafts, "u_colorEnd")
                        {
                            gl.uniform_3_f32(Some(&loc), c1[0], c1[1], c1[2]);
                        }
                        if let Some(loc) =
                            uniform(&gl, &uniforms, shaders.lightshafts, "u_startAngle")
                        {
                            gl.uniform_1_f32(Some(&loc), param_f32(ls, "rayzstartangle", 0.0));
                        }
                        if let Some(loc) =
                            uniform(&gl, &uniforms, shaders.lightshafts, "u_endAngle")
                        {
                            gl.uniform_1_f32(Some(&loc), param_f32(ls, "rayzzendangle", 1.0));
                        }
                        gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
                    }
                }
            }

            // Render 2D GPU particles
            for (p_idx, p_cfg) in bundle.particles.iter().enumerate() {
                let pool = &mut particle_pools[p_idx];
                pool.step(p_cfg, raw_dt, settings.effect_speed * effective_motion);
                if pool.instances.is_empty() {
                    continue;
                }
                if p_cfg.blending == "additive" {
                    gl.blend_func(glow::SRC_ALPHA, glow::ONE);
                } else {
                    gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
                }
                gl.use_program(Some(shaders.particle));
                set_post_uniforms(
                    &gl,
                    &uniforms,
                    shaders.particle,
                    effective_saturation,
                    effective_contrast,
                    fade_level,
                    audio_energy,
                );
                let ptex = p_cfg.texture.as_ref().and_then(|k| tex_map.get(k)).copied();
                if let Some(pt) = ptex {
                    gl.active_texture(glow::TEXTURE0);
                    gl.bind_texture(glow::TEXTURE_2D, Some(pt));
                    if let Some(loc) = uniform(&gl, &uniforms, shaders.particle, "u_tex0") {
                        gl.uniform_1_i32(Some(&loc), 0);
                    }
                    if let Some(loc) = uniform(&gl, &uniforms, shaders.particle, "u_hasTex") {
                        gl.uniform_1_f32(Some(&loc), 1.0);
                    }
                } else if let Some(loc) = uniform(&gl, &uniforms, shaders.particle, "u_hasTex") {
                    gl.uniform_1_f32(Some(&loc), 0.0);
                }
                if let Some(loc) = uniform(&gl, &uniforms, shaders.particle, "u_color") {
                    gl.uniform_3_f32(Some(&loc), p_cfg.color[0], p_cfg.color[1], p_cfg.color[2]);
                }

                for inst in &pool.instances {
                    let life_t = (inst.age / inst.max_age).clamp(0.0, 1.0);
                    let fade = if life_t < 0.15 {
                        life_t / 0.15
                    } else if life_t > 0.75 {
                        (1.0 - life_t) / 0.25
                    } else {
                        1.0
                    };
                    if let Some(loc) = uniform(&gl, &uniforms, shaders.particle, "u_alpha") {
                        gl.uniform_1_f32(
                            Some(&loc),
                            p_cfg.alpha * fade * settings.effect_intensity,
                        );
                    }
                    let rect = [
                        inst.x - inst.size * 0.5,
                        inst.y - inst.size * 0.5,
                        inst.size,
                        inst.size,
                    ];
                    set_common_uniforms(
                        &gl,
                        &uniforms,
                        shaders.particle,
                        rect,
                        0.0,
                        [scene_w, scene_h],
                        cover,
                        px_smooth,
                    );
                    gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
                }
            }

            // Blit scaled FBO to default framebuffer if render_scale < 1.0
            if let Some(f) = scale_fbo.as_ref().filter(|_| use_fbo) {
                gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(f.fbo));
                gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, None);
                gl.blit_framebuffer(
                    0,
                    0,
                    f.width as i32,
                    f.height as i32,
                    0,
                    0,
                    win_w as i32,
                    win_h as i32,
                    glow::COLOR_BUFFER_BIT,
                    glow::LINEAR,
                );
                gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            }

            let _ = SwapBuffers(hdc);
            fps_window_frames = fps_window_frames.saturating_add(1);
            let fps_elapsed = fps_window_start.elapsed();
            if fps_elapsed >= Duration::from_secs(1) {
                let measured = (fps_window_frames as f64 / fps_elapsed.as_secs_f64()) as f32;
                control.measured_fps_x100.store(
                    (measured * 100.0).round().max(1.0) as u32,
                    std::sync::atomic::Ordering::Relaxed,
                );
                fps_window_frames = 0;
                fps_window_start = Instant::now();
                // Sample AC/battery once per second to relax high-res timers on laptop battery.
                on_battery = crate::events::query_power_status()
                    .map(|(b, _)| b)
                    .unwrap_or(false);
            }

            // Frame rate cap: default 30 FPS (matches Wallpaper Engine Ultra) with 10..=144 range.
            let eff_fps = settings.fps_cap.or(fps_cap).unwrap_or(30).clamp(10, 144);
            let target_dur = Duration::from_secs_f64(1.0 / eff_fps as f64);
            let spent = frame_start.elapsed();
            if spent < target_dur {
                let rem = target_dur - spent;
                let (should_wait, wake_ev) = {
                    let g = control.state.lock().unwrap();
                    (!g.stop && !g.paused, control.wake_event)
                };
                if should_wait {
                    let used_high_res = if !on_battery && pacer.is_high_res && wake_ev != 0 {
                        pacer.wait(rem, HANDLE(wake_ev as *mut core::ffi::c_void))
                    } else {
                        false
                    };
                    if !used_high_res {
                        let g = control.state.lock().unwrap();
                        if !g.stop && !g.paused {
                            let _ = control.wake.wait_timeout(g, rem).unwrap();
                        }
                    }
                }
            }
        }

        // Clean GPU teardown
        if let Some(f) = scale_fbo.take() {
            gl.delete_texture(f.color_tex);
            gl.delete_framebuffer(f.fbo);
        }
        for (_, t) in tex_map {
            gl.delete_texture(t);
        }
        for (_, (_, t)) in text_cache {
            gl.delete_texture(t);
        }
        shaders.destroy(&gl);
        gl.delete_buffer(vbo);
        gl.delete_vertex_array(vao);
        let _ = wglMakeCurrent(HDC::default(), HGLRC::default());
        let _ = wglDeleteContext(hglrc);
        let _ = ReleaseDC(child_hwnd, hdc);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_clock_and_date_bindings() {
        let hhmm = evaluate_text_binding(Some("time_hhmm"), None, false);
        assert_eq!(hhmm.len(), 5);
        assert_eq!(&hhmm[2..3], ":");

        let hhmm12 = evaluate_text_binding(Some("time_hhmm"), None, true);
        assert_eq!(hhmm12.len(), 5);

        let ampm = evaluate_text_binding(Some("ampm"), None, true);
        assert!(ampm == "AM" || ampm == "PM");

        let static_txt = evaluate_text_binding(None, Some("Porsche 911"), false);
        assert_eq!(static_txt, "Porsche 911");
    }

    #[test]
    fn wgl_proc_validator_rejects_sentinels() {
        assert!(!is_valid_wgl_proc(0));
        assert!(!is_valid_wgl_proc(1));
        assert!(!is_valid_wgl_proc(2));
        assert!(!is_valid_wgl_proc(3));
        assert!(!is_valid_wgl_proc(usize::MAX));
        assert!(is_valid_wgl_proc(0x7ff8_1234_5678));
    }

    #[test]
    fn particle_pool_spawns_and_expires() {
        let cfg = CompiledParticle {
            name: "snow".into(),
            texture: None,
            texture_size: None,
            rate: 30.0,
            lifetime: 0.5,
            speed_min: 10.0,
            speed_max: 20.0,
            gravity: [0.0, -20.0],
            size_min: 4.0,
            size_max: 8.0,
            alpha: 0.8,
            color: [1.0, 1.0, 1.0],
            blending: "translucent".into(),
            emitter_origin: [500.0, 500.0],
            emitter_size: [100.0, 100.0],
        };
        let mut pool = ParticlePool::new(42);
        for _ in 0..5 {
            pool.step(&cfg, 0.05, 1.0);
        }
        assert!(!pool.instances.is_empty());
        // Advance beyond lifetime with rate=0 check via manual aging
        let mut zero_rate = cfg.clone();
        zero_rate.rate = 0.0;
        for _ in 0..15 {
            pool.step(&zero_rate, 0.1, 1.0);
        }
        assert!(pool.instances.is_empty());
    }

    #[test]
    fn runtime_control_updates_state() {
        let ctrl =
            SceneRuntimeControl::new(false, 0.8, Some(30), 0.75, SceneUserSettings::default());
        ctrl.set_paused(true);
        ctrl.set_performance(Some(60), 1.0);
        let g = ctrl.state.lock().unwrap();
        assert!(g.paused);
        assert_eq!(g.fps_cap, Some(60));
        assert!((g.render_scale - 1.0).abs() < 1e-4);
    }

    #[test]
    fn runtime_control_updates_fade_accessibility_and_audio() {
        let ctrl =
            SceneRuntimeControl::new(false, 1.0, Some(60), 1.0, SceneUserSettings::default());
        ctrl.set_fade_level(0.42);
        ctrl.set_accessibility_overrides(true, true, 0.5);
        let mut bands = [0.0f32; 16];
        bands[0] = 0.8;
        bands[15] = 0.25;
        ctrl.set_audio_bands(bands);

        let g = ctrl.state.lock().unwrap();
        assert!((g.fade_level - 0.42).abs() < 1e-4);
        assert!(g.reduced_motion);
        assert!(g.lower_contrast);
        assert!((g.motion_intensity - 0.5).abs() < 1e-4);
        assert!((g.audio_bands[0] - 0.8).abs() < 1e-4);
        assert!((g.audio_bands[15] - 0.25).abs() < 1e-4);
    }

    #[test]
    fn rasterizes_text_with_windows_font_if_present() {
        let Ok(bytes) = fs::read(r"C:\Windows\Fonts\segoeui.ttf")
            .or_else(|_| fs::read(r"C:\Windows\Fonts\arial.ttf"))
        else {
            return;
        };
        let font = ab_glyph::FontRef::try_from_slice(&bytes).unwrap();
        let buf = rasterize_text_bitmap(&font, "12:34", 48.0, 256, 96, "center", "center");
        assert_eq!(buf.len(), 256 * 96 * 4);
        assert!(buf.iter().skip(3).step_by(4).any(|&a| a > 0));
    }

    #[test]
    fn shader_cache_blob_roundtrips_and_rejects_corrupt_data() {
        let payload = [1u8, 2, 3, 4, 5, 6];
        let encoded = encode_shader_cache_blob(0x8E22, &payload);
        let (fmt, decoded) = decode_shader_cache_blob(&encoded).expect("valid blob");
        assert_eq!(fmt, 0x8E22);
        assert_eq!(decoded, &payload);
        assert!(decode_shader_cache_blob(b"BADMAGIC12345678").is_none());
        assert!(decode_shader_cache_blob(&encoded[..encoded.len() - 1]).is_none());

        let h1 = fnv1a_64(&[b"GPU", b"4.6", b"vs", b"fs"]);
        let h2 = fnv1a_64(&[b"GPU", b"4.6", b"vs", b"fs2"]);
        assert_ne!(h1, h2);
        assert_eq!(h1, fnv1a_64(&[b"GPU", b"4.6", b"vs", b"fs"]));
    }
}

#[cfg(test)]
mod audio_and_uniform_tests {
    use super::*;

    #[test]
    fn audio_ignores_user_config_and_scripts() {
        let args = audio_args("pipe", 40);
        assert!(args.contains(&"--no-config".to_string()));
        assert!(args.contains(&"--load-scripts=no".to_string()));
        assert!(args.contains(&"--volume=40".to_string()));
    }

    #[test]
    fn uniform_location_is_queried_once_per_program_and_name() {
        let cache = UniformCache::<u32, i32>::new();
        let mut queries = 0;
        for program in [1, 1, 2] {
            cache.get(program, "u_time", || {
                queries += 1;
                None
            });
        }
        assert_eq!(queries, 2);
    }
}
