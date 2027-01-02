//! Wallpaper daemon. RuntimeSupervisor is the single orchestration path for
//! monitor assignments, player health, system events and playback reconciliation.

use anyhow::Context;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};
use tracing::{info, warn};
use wallpaper_core::health::HealthPolicy;
use wallpaper_core::monitors::{
    Assignment, MonitorLifecycle, MonitorRegistry, SqliteAssignmentStore,
};
use wallpaper_core::registration::RegistrationReport;
use wallpaper_core::runtime::{parse_control_command, resolve_device, RuntimeEvent, RuntimeState};
use wallpaper_core::supervisor::RuntimeSupervisor;
use wallpaper_core::{
    HardwareAcceleration, PerformanceProfile, PlaybackConfig, PlaybackPolicy, WallpaperLibrary,
};
use wallpaper_windows::{
    enumerate_monitor_details, ControlCommand, FullscreenTracker, ListenerPoll,
    SystemEventListener, WallpaperManager,
};

pub mod logging;

#[cfg(windows)]
mod ipc;
#[cfg(windows)]
pub(crate) mod ipc_commands;
#[cfg(windows)]
mod ipc_security;
pub mod metadata;
pub mod pipeline;
mod scene_actions;
#[cfg(windows)]
pub mod web_api;

static RUNNING: AtomicBool = AtomicBool::new(true);

pub fn request_shutdown() {
    RUNNING.store(false, Ordering::SeqCst);
}

#[cfg(windows)]
unsafe extern "system" fn ctrl_handler(_: u32) -> windows::Win32::Foundation::BOOL {
    RUNNING.store(false, Ordering::SeqCst);
    windows::Win32::Foundation::BOOL(1)
}

fn parse_cli_args() -> (Option<Duration>, Option<PerformanceProfile>) {
    let args: Vec<String> = std::env::args().collect();
    let mut duration = None;
    let mut profile = None;
    for i in 1..args.len() {
        if (args[i] == "--duration" || args[i] == "--timeout") && i + 1 < args.len() {
            if let Ok(secs) = args[i + 1].parse::<u64>() {
                duration = Some(Duration::from_secs(secs));
            }
        }
        if args[i] == "--once" {
            duration = Some(Duration::from_secs(3));
        }
        if args[i] == "--profile" && i + 1 < args.len() {
            profile = PerformanceProfile::parse(&args[i + 1]);
            if profile.is_none() {
                eprintln!(
                    "unknown profile '{}'; expected eco, balanced or performance",
                    args[i + 1]
                );
            }
        }
    }
    (duration, profile)
}

#[cfg(windows)]
fn enable_per_monitor_dpi_awareness() {
    use windows::core::{s, w};
    use windows::Win32::Foundation::BOOL;
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

    unsafe {
        if let Ok(user32) = GetModuleHandleW(w!("user32.dll")) {
            if let Some(proc_addr) = GetProcAddress(user32, s!("SetProcessDpiAwarenessContext")) {
                let set_dpi_ctx: unsafe extern "system" fn(isize) -> BOOL =
                    std::mem::transmute(proc_addr);
                const DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2: isize = -4;
                if set_dpi_ctx(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).as_bool() {
                    info!("Enabled Per-Monitor DPI Awareness v2");
                } else {
                    let err = windows::core::Error::from_win32();
                    warn!(%err, "SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2) returned false");
                }
            }
        }
    }
}

pub fn run_daemon() -> anyhow::Result<()> {
    let (duration_limit, requested_profile) = parse_cli_args();
    run_daemon_with_options(duration_limit, requested_profile, None)
}

pub fn run_daemon_with_options(
    duration_limit: Option<Duration>,
    requested_profile: Option<PerformanceProfile>,
    external_running: Option<std::sync::Arc<AtomicBool>>,
) -> anyhow::Result<()> {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .try_init();

    info!("Rust Wallpaper daemon starting");
    info!(?requested_profile, "RuntimeSupervisor orchestration active");

    #[cfg(windows)]
    {
        let _daemon_guard = match wallpaper_windows::SingleInstanceGuard::acquire_daemon() {
            Ok(Some(guard)) => guard,
            Ok(None) => {
                info!("Wallpaper daemon is already running; exiting duplicate instance");
                return Ok(());
            }
            Err(err) => {
                warn!(%err, "Could not acquire daemon single-instance mutex; continuing");
                // Fall through without guard only on unexpected OS error
                return Err(err.into());
            }
        };
        enable_per_monitor_dpi_awareness();
        unsafe {
            let _ =
                windows::Win32::System::Console::SetConsoleCtrlHandler(Some(ctrl_handler), true);
        }

        let local_app_data = std::env::var_os("LOCALAPPDATA")
            .context("LOCALAPPDATA is not set; cannot locate the Rust Wallpaper data directory")?;
        let app_data_dir = PathBuf::from(local_app_data).join("RustWallpaper");
        std::fs::create_dir_all(&app_data_dir).with_context(|| {
            format!(
                "failed to create application data directory '{}'",
                app_data_dir.display()
            )
        })?;
        let db_path = app_data_dir.join("library.db");
        info!(database = %db_path.display(), "Using persistent application database");
        if !db_path.exists() && PathBuf::from("library.db").is_file() {
            std::fs::copy("library.db", &db_path)
                .context("failed to migrate legacy working-directory library database")?;
        }
        let library = WallpaperLibrary::open(&db_path)
            .context("failed to open or create SQLite wallpaper library")?;

        let thumbnails_dir = app_data_dir.join("thumbnails");
        std::fs::create_dir_all(&thumbnails_dir).with_context(|| {
            format!(
                "failed to create thumbnails directory '{}'",
                thumbnails_dir.display()
            )
        })?;
        let pipeline = pipeline::ExtractionPipeline::start(library.clone(), thumbnails_dir.clone());
        let saved_profile = library
            .get_setting("performance_profile")?
            .and_then(|value| PerformanceProfile::parse(&value));
        let profile = requested_profile.or(saved_profile).unwrap_or_default();
        if requested_profile.is_some() {
            let profile_name = match profile {
                PerformanceProfile::Eco => "eco",
                PerformanceProfile::Balanced => "balanced",
                PerformanceProfile::Performance => "performance",
                PerformanceProfile::Custom => "custom",
            };
            library.set_setting("performance_profile", profile_name)?;
        }

        let existing_wallpapers = library.list().unwrap_or_default();
        let mut library_count = existing_wallpapers.len();

        let demo_config = PlaybackConfig {
            loop_playback: true,
            mute: true,
            volume: 80,
            hardware_acceleration: HardwareAcceleration::Auto,
            ..Default::default()
        };

        let mut fallback_path = existing_wallpapers
            .first()
            .map(|w| PathBuf::from(w.source()))
            .filter(|p| p.is_file());

        // Import bundled demo assets only on first run when the library is empty.
        if existing_wallpapers.is_empty() {
            let nature_mp4 = std::fs::canonicalize("assets/wallpapers/sample-nature.mp4")
                .ok()
                .or_else(|| {
                    let p = PathBuf::from("assets/wallpapers/sample-nature.mp4");
                    if p.is_file() {
                        Some(p)
                    } else {
                        None
                    }
                });
            let abstract_webm = std::fs::canonicalize("assets/wallpapers/sample-abstract.webm")
                .ok()
                .or_else(|| {
                    let p = PathBuf::from("assets/wallpapers/sample-abstract.webm");
                    if p.is_file() {
                        Some(p)
                    } else {
                        None
                    }
                });

            if let Some(ref path) = nature_mp4 {
                if library
                    .import_video(
                        path,
                        Some("Nature Test Video (MP4)"),
                        Some(demo_config.clone()),
                    )
                    .is_ok()
                {
                    library_count += 1;
                }
            }
            if let Some(ref path) = abstract_webm {
                if library
                    .import_video(
                        path,
                        Some("Abstract Test Video (WebM)"),
                        Some(demo_config.clone()),
                    )
                    .is_ok()
                {
                    library_count += 1;
                }
            }
            fallback_path = nature_mp4.or(abstract_webm);
        }
        info!(count = library_count, "Wallpaper library loaded");

        let fallback = fallback_path.map(|path| Assignment {
            video_path: path,
            config: demo_config,
        });

        let assignment_store = SqliteAssignmentStore::open(&db_path)
            .context("failed to initialize persistent monitor assignments")?;
        let registry = MonitorRegistry::new(Box::new(assignment_store), fallback);
        let lifecycle = MonitorLifecycle::new(registry);
        let playback_settings = ipc_commands::load_playback_settings(&library);
        let mut runtime_state = RuntimeState::new(PlaybackPolicy::for_profile(profile));
        runtime_state.set_playback_settings(playback_settings);
        if let Some((on_battery, _)) = wallpaper_windows::query_power_status() {
            runtime_state.apply_event(
                RuntimeEvent::PowerSourceChanged { on_battery },
                Instant::now(),
            );
        }
        let mut runtime = RuntimeSupervisor::new(runtime_state, lifecycle, HealthPolicy::default());
        let (target_fps, ram_budget_mb, quality) =
            ipc_commands::load_performance_settings(&library);
        runtime.lifecycle.registry_mut().apply_playback_defaults(
            target_fps,
            ram_budget_mb,
            quality,
        );

        let mut manager =
            WallpaperManager::init().context("failed to initialize desktop wallpaper manager")?;
        let diag = &manager.host().diagnostics;
        info!(
            selected_host = format_args!("0x{:X}", diag.selected_host_hwnd),
            kind = ?diag.host_kind,
            host_rect = ?diag.host_rect,
            workerw_count = diag.workerw_windows.len(),
            attached_windows = manager.window_count(),
            "Desktop host ready"
        );

        let initial_details =
            enumerate_monitor_details().context("failed to enumerate monitor identities")?;
        let mut daemon_cache = ipc_commands::DaemonCache::load(&library);
        daemon_cache.set_monitors_from_details(&initial_details);
        let initial = initial_details
            .into_iter()
            .map(|m| m.into_descriptor())
            .collect();
        let now = Instant::now();
        let daemon_started_at = now;
        let mut safe_mode_stability_cleared = false;
        let safe_mode_active = safe_mode::begin_session(&app_data_dir);
        let initial_eco = profile == PerformanceProfile::Eco;
        wallpaper_windows::set_process_below_normal_priority(initial_eco);
        wallpaper_windows::set_process_eco_qos(initial_eco);
        let mut last_eco_priority: Option<bool> = Some(initial_eco);

        if safe_mode_active {
            warn!(
                "Safe Mode active after repeated rapid unclean exits; skipping automatic wallpaper startup so you can pick a safe wallpaper."
            );
        } else {
            let initial_report = runtime.sync_topology(initial, &mut manager, now);
            for (device, error) in &initial_report.start_failures {
                warn!(%device, %error, "Initial wallpaper assignment failed; lifecycle will retry");
            }
            if daemon_cache.accessibility.quick_pause_all {
                manager.pause_all();
            }
        }
        manager.apply_accessibility_overrides(
            daemon_cache.accessibility.reduced_motion,
            daemon_cache.accessibility.lower_contrast,
            daemon_cache.accessibility.motion_intensity,
        );

        let mut listener = start_listener_with_retry();
        let mut last_listener_report = listener.as_ref().map(|l| l.registration_report());
        if let Some(report) = &last_listener_report {
            log_registration_report(report);
        }
        let mut next_listener_attempt = Instant::now() + LISTENER_RETRY;
        let mut tracker = FullscreenTracker::new();
        let mut vram_monitor = wallpaper_windows::GpuVramMonitor::new();
        let control_rx = spawn_control_reader();
        let mut widgets_config = wallpaper_core::WidgetOverlaySettings::load();
        let media_monitor = wallpaper_windows::MediaSessionMonitor::new();
        let audio_capture = wallpaper_windows::AudioVisualizerCapture::new();
        media_monitor.set_enabled(
            widgets_config
                .get(wallpaper_core::DesktopWidgetKind::MediaPlayer)
                .is_some_and(|w| w.enabled),
        );
        audio_capture.set_enabled(
            daemon_cache.audio_visualizer_enabled
                || widgets_config
                    .get(wallpaper_core::DesktopWidgetKind::AudioVisualizer)
                    .is_some_and(|w| w.enabled),
        );
        desktop_recovery::recover_on_startup(
            &app_data_dir,
            &desktop_recovery::WindowsDesktopStateOps,
        );
        let mut icon_policy = ipc_commands::DesktopIconPolicy::load(&library);
        if icon_policy.auto_hide_when_active && !manager.player_statuses().is_empty() {
            if let Ok(hid_by_us) = desktop_recovery::hide_icons_tracked(
                &app_data_dir,
                &desktop_recovery::WindowsDesktopStateOps,
            ) {
                if hid_by_us {
                    icon_policy.daemon_hid_icons = true;
                }
            }
        }
        let mut telemetry_sampler = wallpaper_core::TelemetrySampler::new();
        let initial_city = widgets_config
            .widgets
            .iter()
            .find(|w| w.kind == wallpaper_core::DesktopWidgetKind::Weather)
            .map(|w| w.weather_city.trim().to_string())
            .filter(|s| !s.is_empty());
        telemetry_sampler.set_weather_city(initial_city);
        let initial_shell_active = widgets_config.widgets.iter().any(|w| w.enabled)
            || widgets_config.mac_top_bar.enabled
            || widgets_config.mac_dock.enabled;
        let initial_needs_gpu = widgets_config
            .get(wallpaper_core::DesktopWidgetKind::SystemMonitor)
            .is_some_and(|w| w.enabled);
        let initial_needs_weather = widgets_config
            .get(wallpaper_core::DesktopWidgetKind::Weather)
            .is_some_and(|w| w.enabled)
            || widgets_config.mac_top_bar.enabled;
        let initial_stats = if initial_shell_active {
            telemetry_sampler.sample_with_options(initial_needs_gpu, initial_needs_weather)
        } else {
            wallpaper_core::SystemStats::default()
        };
        let shared_stats = std::sync::Arc::new(std::sync::RwLock::new(initial_stats.clone()));
        let mut widget_overlay = wallpaper_windows::WidgetOverlayManager::new();
        let mut desktop_shell = wallpaper_windows::DesktopShellManager::new();
        ipc_commands::sync_widgets_with_scene_clock(
            &widgets_config,
            manager.active_scene_has_clock(),
            &mut widget_overlay,
            &initial_stats,
        );
        desktop_recovery::sync_taskbar_tracked(
            &app_data_dir,
            widgets_config.mac_dock.enabled && widgets_config.mac_dock.hide_windows_taskbar,
            &desktop_recovery::WindowsDesktopStateOps,
        );
        desktop_shell.sync(&widgets_config, &initial_stats, false);

        let (ipc_tx, ipc_rx) = ipc::start();
        web_api::start(ipc_tx.clone(), web_api::DEFAULT_PORT, shared_stats.clone());
        // Keep startup responsive: scan disk and queue stale thumbnail work only after IPC is serving.
        pipeline::ExtractionPipeline::start_recovery(
            library.clone(),
            pipeline.clone(),
            thumbnails_dir,
        );
        info!(pipe = ipc::PIPE_NAME, "Named-pipe IPC server started");
        info!(
            port = web_api::DEFAULT_PORT,
            "Local Web API HTTP bridge started on 127.0.0.1"
        );
        info!("Commands: pause [DISPLAYn] | resume [DISPLAYn] | assign DISPLAYn <video path> | unassign DISPLAYn | profile <eco|balanced|performance> | status | quit");

        if let Some(dur) = duration_limit {
            info!(
                duration_secs = dur.as_secs(),
                "Daemon running for scheduled duration"
            );
        } else {
            info!("Daemon running. Press Ctrl+C to terminate cleanly");
        }

        let start_time = Instant::now();
        let mut known_monitors: Vec<String> = daemon_cache
            .monitors
            .iter()
            .map(|m| m.device_name.clone())
            .collect();
        let mut last_poll = Instant::now() - Duration::from_secs(1);
        let mut last_health = Instant::now();
        let mut last_refresh = Instant::now();
        let mut last_telemetry = Instant::now();
        let mut last_widget_tick = Instant::now();
        let mut last_viz_tick = Instant::now();
        let mut last_reconcile = Instant::now();
        let mut last_rotation = Instant::now();
        // Last wallpaper whose blurred backdrop was published to widget scenes.
        let mut last_backdrop_id: Option<String> = None;
        let mut backdrop_source_cache: Option<(String, Option<wallpaper_core::Wallpaper>)> = None;
        let mut last_backdrop_tick = Instant::now() - Duration::from_secs(10);
        let mut active_benchmark: Option<ipc_commands::ActiveBenchmark> = None;
        let mut automation_engine = wallpaper_core::AutomationEngine::new();
        let mut last_automation_tick = Instant::now();
        let mut last_foreground_process = String::new();
        let mut last_topology_signature = String::new();
        let mut last_effective_mute: std::collections::HashMap<String, bool> =
            std::collections::HashMap::new();
        let mut per_monitor_adaptive: std::collections::HashMap<
            String,
            wallpaper_core::AdaptiveResourceController,
        > = std::collections::HashMap::new();
        let mut last_adaptive_tick = Instant::now();
        let mut startup_trimmed = false;

        while RUNNING.load(Ordering::SeqCst)
            && external_running
                .as_ref()
                .map(|f| f.load(Ordering::SeqCst))
                .unwrap_or(true)
        {
            if !manager.pump_messages() {
                break;
            }
            widget_overlay.pump_messages();
            desktop_shell.pump_messages();
            if let Ok(stats_guard) = shared_stats.read() {
                desktop_shell.tick_animations(&widgets_config, &stats_guard);
            }
            let moved_widgets = widget_overlay.take_moved_positions();
            let moved_groups = desktop_shell.take_moved_groups();
            let resized_widgets = widget_overlay.take_resized_scales();
            let resized_groups = desktop_shell.take_resized_groups();
            if !moved_widgets.is_empty()
                || !moved_groups.is_empty()
                || !resized_widgets.is_empty()
                || !resized_groups.is_empty()
            {
                for (kind, x, y) in moved_widgets {
                    if let Some(w) = widgets_config.widgets.iter_mut().find(|w| w.kind == kind) {
                        w.x = x;
                        w.y = y;
                    }
                }
                for (gid, x, y) in moved_groups {
                    if let Some(g) = widgets_config.app_groups.iter_mut().find(|g| g.id == gid) {
                        g.x = x;
                        g.y = y;
                    }
                }
                let mut resized_any_widget = false;
                for (kind, scale) in resized_widgets {
                    if let Some(w) = widgets_config.widgets.iter_mut().find(|w| w.kind == kind) {
                        w.scale = scale.clamp(0.5, 2.5);
                        resized_any_widget = true;
                    }
                }
                let mut resized_any_group = false;
                for (gid, scale) in resized_groups {
                    if let Some(g) = widgets_config.app_groups.iter_mut().find(|g| g.id == gid) {
                        g.scale = scale.clamp(0.5, 2.5);
                        resized_any_group = true;
                    }
                }
                if let Err(err) = widgets_config.save() {
                    warn!(%err, "Failed to save dragged/resized widget geometry");
                }
                if resized_any_widget {
                    let stats = shared_stats.read().map(|s| s.clone()).unwrap_or_default();
                    let media_snap = media_monitor.snapshot();
                    ipc_commands::sync_widgets_with_scene_clock_media(
                        &widgets_config,
                        manager.active_scene_has_clock(),
                        &mut widget_overlay,
                        &stats,
                        media_snap.art_rgba.as_ref(),
                    );
                }
                if resized_any_group {
                    let stats = shared_stats.read().map(|s| s.clone()).unwrap_or_default();
                    let any_fs = runtime
                        .runtime
                        .status(&known_monitors)
                        .iter()
                        .any(|s| s.suspended);
                    desktop_shell.sync(&widgets_config, &stats, any_fs);
                }
            }
            for shell_act in desktop_shell.poll_shell_actions() {
                match shell_act {
                    wallpaper_windows::ShellAction::Launch(target) => {
                        let _ = wallpaper_windows::launch_shortcut(&target);
                    }
                    wallpaper_windows::ShellAction::ToggleDesktopIcons => {
                        let cur = wallpaper_windows::are_desktop_icons_hidden();
                        if cur {
                            if desktop_recovery::show_icons_tracked(
                                &app_data_dir,
                                &desktop_recovery::WindowsDesktopStateOps,
                            )
                            .is_ok()
                            {
                                icon_policy.daemon_hid_icons = false;
                            }
                        } else if let Ok(hid_by_us) = desktop_recovery::hide_icons_tracked(
                            &app_data_dir,
                            &desktop_recovery::WindowsDesktopStateOps,
                        ) {
                            icon_policy.daemon_hid_icons = hid_by_us;
                        }
                    }
                    wallpaper_windows::ShellAction::ShowMainWindow => {
                        let _ = wallpaper_windows::focus_existing_ui_window();
                    }
                }
            }
            let interactions = widget_overlay.poll_interactions();
            if !interactions.is_empty() {
                let mut cfg_dirty = false;
                for act in interactions {
                    match act {
                        wallpaper_windows::widget_overlay::WidgetInteraction::SceneAction(action) => {
                            // The action handler must not borrow the daemon state
                            // mutably, so `next_wallpaper` only records its pick here
                            // and the apply happens right after.
                            let is_next = action.trim().eq_ignore_ascii_case("next_wallpaper");
                            let pick = is_next.then_some(()).and_then(|_| {
                                library.list().ok().and_then(|items| {
                                    let ready: Vec<_> =
                                        items.into_iter().filter(|w| w.metadata.is_ready()).collect();
                                    if ready.is_empty() {
                                        return None;
                                    }
                                    let seed = std::time::SystemTime::now()
                                        .duration_since(std::time::UNIX_EPOCH)
                                        .map(|d| d.subsec_nanos() as usize)
                                        .unwrap_or(0);
                                    Some(ready[seed % ready.len()].id)
                                })
                            });
                                                        scene_actions::execute_scene_action(
                                &action,
                                scene_actions::SceneActionCtx {
                                    media: &media_monitor,
                                    next_wallpaper: pick
                                        .is_some()
                                        .then(|| Box::new(|| {}) as Box<dyn FnOnce()>),
                                },
                            );
                            if let Some(id) = pick {
                                if let Err((code, msg)) = ipc_commands::apply_wallpaper_by_id(
                                    id,
                                    None,
                                    &library,
                                    &mut runtime,
                                    &mut manager,
                                    &known_monitors,
                                    Instant::now(),
                                    &mut active_benchmark,
                                ) {
                                    tracing::warn!(?code, %msg, "next_wallpaper scene action failed");
                                }
                            }
                        }
                        wallpaper_windows::widget_overlay::WidgetInteraction::MediaPrev => {
                            media_monitor.send_command("prev");
                        }
                        wallpaper_windows::widget_overlay::WidgetInteraction::MediaPlayPause => {
                            media_monitor.send_command("play_pause");
                        }
                        wallpaper_windows::widget_overlay::WidgetInteraction::MediaNext => {
                            media_monitor.send_command("next");
                        }
                        wallpaper_windows::widget_overlay::WidgetInteraction::MediaSeekPct(pct) => {
                            let dur = shared_stats
                                .read()
                                .ok()
                                .and_then(|s| s.media.as_ref().map(|m| m.duration_secs))
                                .unwrap_or(0);
                            if dur > 0 {
                                let target_s =
                                    ((pct.clamp(0.0, 1.0)) * (dur as f32)).round() as u64;
                                media_monitor.send_command(&format!("seek:{target_s}"));
                            }
                        }
                        wallpaper_windows::widget_overlay::WidgetInteraction::PomodoroToggle => {
                            if let Some(p) = widgets_config
                                .get_mut(wallpaper_core::DesktopWidgetKind::PomodoroTimer)
                            {
                                p.pomodoro_running = !p.pomodoro_running;
                                cfg_dirty = true;
                            }
                        }
                        wallpaper_windows::widget_overlay::WidgetInteraction::PomodoroReset => {
                            if let Some(p) = widgets_config
                                .get_mut(wallpaper_core::DesktopWidgetKind::PomodoroTimer)
                            {
                                p.pomodoro_running = false;
                                p.pomodoro_is_break = false;
                                p.pomodoro_remaining_secs = p.pomodoro_work_mins.max(1) * 60;
                                cfg_dirty = true;
                            }
                        }
                        wallpaper_windows::widget_overlay::WidgetInteraction::TodoToggle(idx) => {
                            if let Some(q) = widgets_config
                                .get_mut(wallpaper_core::DesktopWidgetKind::QuickNotes)
                            {
                                if let Some(item) = q.todos.get_mut(idx) {
                                    item.done = !item.done;
                                    cfg_dirty = true;
                                }
                            }
                        }
                        wallpaper_windows::widget_overlay::WidgetInteraction::StocksToggleMode => {
                            if let Some(s) = widgets_config
                                .get_mut(wallpaper_core::DesktopWidgetKind::StocksTicker)
                            {
                                s.stocks_show_percent = !s.stocks_show_percent;
                                cfg_dirty = true;
                            }
                        }
                        wallpaper_windows::widget_overlay::WidgetInteraction::QuickSearchOpen => {
                            if let Some(q) =
                                widgets_config.get(wallpaper_core::DesktopWidgetKind::QuickSearch)
                            {
                                let url =
                                    wallpaper_core::widgets::build_search_url(&q.search_engine, "");
                                let _ = std::process::Command::new(wallpaper_windows::system_tool("explorer.exe")).arg(url).spawn();
                            }
                        }
                        wallpaper_windows::widget_overlay::WidgetInteraction::HabitIncrement(idx) => {
                            if let Some(h) =
                                widgets_config.get_mut(wallpaper_core::DesktopWidgetKind::HabitRings)
                            {
                                if idx < 3 {
                                    let step = [10u8, 5, 20][idx];
                                    let cur = h.habit_values[idx];
                                    h.habit_values[idx] = if cur >= 100 {
                                        0
                                    } else {
                                        cur.saturating_add(step).min(100)
                                    };
                                    cfg_dirty = true;
                                }
                            }
                        }
                        wallpaper_windows::widget_overlay::WidgetInteraction::AudioToggleMute => {
                            if let Ok((_, muted)) = wallpaper_windows::get_default_volume() {
                                let _ = wallpaper_windows::set_default_mute(!muted);
                            }
                        }
                        wallpaper_windows::widget_overlay::WidgetInteraction::AudioSetVolumePct(pct) => {
                            let target = (pct.clamp(0.0, 1.0) * 100.0).round() as u8;
                            let _ = wallpaper_windows::set_default_volume(target);
                        }
                        wallpaper_windows::widget_overlay::WidgetInteraction::AudioSelectDevice(device_id) => {
                            let _ = wallpaper_windows::set_default_device(&device_id, true);
                        }
                        wallpaper_windows::widget_overlay::WidgetInteraction::MicToggleMute => {
                            if let Ok((_, muted)) = wallpaper_windows::get_default_volume_for(false) {
                                let _ = wallpaper_windows::set_default_mute_for(false, !muted);
                            }
                        }
                        wallpaper_windows::widget_overlay::WidgetInteraction::MicSetVolumePct(pct) => {
                            let target = (pct.clamp(0.0, 1.0) * 100.0).round() as u8;
                            let _ = wallpaper_windows::set_default_volume_for(false, target);
                        }
                        wallpaper_windows::widget_overlay::WidgetInteraction::BrightnessSetPct(pct) => {
                            let target = (pct.clamp(0.0, 1.0) * 100.0).round() as u8;
                            let _ = wallpaper_windows::set_brightness(target);
                        }
                        wallpaper_windows::widget_overlay::WidgetInteraction::IslandToggleExpand => {
                            if let Some(i) = widgets_config
                                .get_mut(wallpaper_core::DesktopWidgetKind::DynamicIsland)
                            {
                                i.island_expanded = !i.island_expanded;
                                cfg_dirty = true;
                            }
                        }
                        wallpaper_windows::widget_overlay::WidgetInteraction::VirtualDesktopSelect(idx) => {
                            let _ = wallpaper_windows::select_virtual_desktop(idx);
                        }
                        wallpaper_windows::widget_overlay::WidgetInteraction::QuickAction(idx) => {
                            match idx {
                                0 => {
                                    let _ = std::process::Command::new(wallpaper_windows::system_tool("rundll32.exe"))
                                        .args(["user32.dll,LockWorkStation"])
                                        .spawn();
                                }
                                1 => {
                                    if let Ok((_, muted)) = wallpaper_windows::get_default_volume() {
                                        let _ = wallpaper_windows::set_default_mute(!muted);
                                    }
                                }
                                2 => {
                                    let _ = std::process::Command::new(wallpaper_windows::system_tool("explorer.exe"))
                                        .arg("ms-screenclip:")
                                        .spawn();
                                }
                                3 => {
                                    let cur = wallpaper_windows::are_desktop_icons_hidden();
                                    if cur {
                                        if desktop_recovery::show_icons_tracked(
                                            &app_data_dir,
                                            &desktop_recovery::WindowsDesktopStateOps,
                                        )
                                        .is_ok()
                                        {
                                            icon_policy.daemon_hid_icons = false;
                                        }
                                    } else if let Ok(hid_by_us) =
                                        desktop_recovery::hide_icons_tracked(
                                            &app_data_dir,
                                            &desktop_recovery::WindowsDesktopStateOps,
                                        )
                                    {
                                        icon_policy.daemon_hid_icons = hid_by_us;
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
                if cfg_dirty {
                    let _ = widgets_config.save();
                    let stats = shared_stats.read().map(|s| s.clone()).unwrap_or_default();
                    let media_snap = media_monitor.snapshot();
                    ipc_commands::sync_widgets_with_scene_clock_media(
                        &widgets_config,
                        manager.active_scene_has_clock(),
                        &mut widget_overlay,
                        &stats,
                        media_snap.art_rgba.as_ref(),
                    );
                }
            }
            let now = Instant::now();

            while let Ok(cmd) = control_rx.try_recv() {
                let registration_report = listener.as_ref().map(|l| l.registration_report());
                handle_control(
                    cmd,
                    &mut runtime,
                    &mut manager,
                    &known_monitors,
                    now,
                    registration_report.as_ref(),
                );
            }

            while let Ok(pending) = ipc_rx.try_recv() {
                let response = ipc_commands::dispatch_ipc(
                    pending.request,
                    &library,
                    &pipeline,
                    &mut runtime,
                    &mut manager,
                    &known_monitors,
                    now,
                    &mut active_benchmark,
                    &mut daemon_cache,
                    &mut widgets_config,
                    &mut widget_overlay,
                    &shared_stats,
                    &mut telemetry_sampler,
                    &media_monitor,
                    &audio_capture,
                    &mut icon_policy,
                    &mut desktop_shell,
                );
                let _ = pending.reply.send(response);
            }

            if !RUNNING.load(Ordering::SeqCst)
                || !external_running
                    .as_ref()
                    .map(|f| f.load(Ordering::SeqCst))
                    .unwrap_or(true)
            {
                break;
            }

            // 10-second initial peak RAM and CPU benchmark for wallpapers
            if let Some(ref mut bench) = active_benchmark {
                if bench.started_at.elapsed() < Duration::from_secs(10) {
                    if bench.last_sample.elapsed() >= Duration::from_millis(500) {
                        bench.last_sample = Instant::now();
                        let ram = manager.get_player_memory(&bench.device);
                        let cpu = manager.sample_player_cpu(&bench.device);
                        if ram > bench.peak_ram_bytes {
                            bench.peak_ram_bytes = ram;
                        }
                        if cpu > bench.peak_cpu_percent {
                            bench.peak_cpu_percent = cpu;
                        }
                    }
                } else {
                    let peak_ram_mb =
                        (bench.peak_ram_bytes as f64 / (1024.0 * 1024.0)).round() as u32;
                    let peak_cpu = (bench.peak_cpu_percent * 10.0).round() / 10.0;
                    let _ = library.update_benchmark(bench.wallpaper_id, peak_ram_mb, peak_cpu);
                    info!(
                        wallpaper_id = %bench.wallpaper_id,
                        peak_ram_mb,
                        peak_cpu,
                        "10-second initial wallpaper benchmark completed. Profiling stopped to save system resources."
                    );
                    active_benchmark = None;
                }
            }

            // Lightweight two-profile comparison (warmup + multi-repeat; stops automatically)
            if let Some(mut cmp) = daemon_cache.active_comparison.take() {
                if cmp.current.last_sample.elapsed() >= Duration::from_millis(250) {
                    let fps = manager.sample_player_fps(&cmp.device);
                    let cpu = manager.sample_player_cpu(&cmp.device) as f32;
                    let ram = manager.get_player_memory(&cmp.device);
                    cmp.current.record(fps, cpu, ram, now);
                }
                if cmp.current.started_at.elapsed() >= Duration::from_secs(cmp.duration_secs) {
                    if cmp.current_repeat < cmp.repeats {
                        cmp.current_repeat += 1;
                        let active_profile = if cmp.phase == 0 {
                            cmp.current.profile
                        } else {
                            cmp.profile_b
                        };
                        let ext_perf = ipc_commands::load_extended_performance_settings(&library);
                        let (fps_k, scale_k, qual_k, cache_k) =
                            ipc_commands::comparison_profile_knobs(
                                active_profile,
                                cmp.mode,
                                ext_perf,
                            );
                        let start_t = Instant::now();
                        if let Ok(Some(wp)) = library.get(cmp.wallpaper_id) {
                            let mut cfg = wp.config.clone();
                            cfg.target_fps = fps_k;
                            cfg.ram_budget_mb = cache_k;
                            cfg.quality = qual_k;
                            let _ = runtime.assign_user(
                                &cmp.device,
                                Assignment {
                                    video_path: PathBuf::from(&wp.metadata.source),
                                    config: cfg,
                                },
                                &mut manager,
                                now,
                            );
                        }
                        manager.apply_player_performance(&cmp.device, fps_k, scale_k, cache_k);
                        let startup_ms = start_t.elapsed().as_millis() as u64;
                        cmp.current.begin_repeat(startup_ms, now);
                        daemon_cache.last_comparison =
                            Some(wallpaper_protocol::ProfileComparisonResult {
                                wallpaper_id: cmp.wallpaper_id,
                                monitor: cmp.device.clone(),
                                profile_a: cmp.sample_a.clone(),
                                profile_b: None,
                                in_progress: true,
                                status_text: format!(
                                    "Measuring {:?} ({}/2, pass {}/{})…",
                                    active_profile,
                                    cmp.phase + 1,
                                    cmp.current_repeat,
                                    cmp.repeats
                                ),
                                mode: cmp.mode,
                            });
                        daemon_cache.active_comparison = Some(cmp);
                    } else {
                        let finished = cmp.current.finish(cmp.duration_secs, cmp.repeats);
                        if cmp.phase == 0 {
                            cmp.sample_a = Some(finished);
                            cmp.phase = 1;
                            cmp.current_repeat = 1;
                            runtime.runtime.set_profile(cmp.profile_b);
                            let ext_perf =
                                ipc_commands::load_extended_performance_settings(&library);
                            let (fps_b, scale_b, qual_b, cache_b) =
                                ipc_commands::comparison_profile_knobs(
                                    cmp.profile_b,
                                    cmp.mode,
                                    ext_perf,
                                );
                            let start_t = Instant::now();
                            if let Ok(Some(wp)) = library.get(cmp.wallpaper_id) {
                                let mut cfg = wp.config.clone();
                                cfg.target_fps = fps_b;
                                cfg.ram_budget_mb = cache_b;
                                cfg.quality = qual_b;
                                let _ = runtime.assign_user(
                                    &cmp.device,
                                    Assignment {
                                        video_path: PathBuf::from(&wp.metadata.source),
                                        config: cfg,
                                    },
                                    &mut manager,
                                    now,
                                );
                            }
                            manager.apply_player_performance(&cmp.device, fps_b, scale_b, cache_b);
                            let startup_ms = start_t.elapsed().as_millis() as u64;
                            cmp.current = ipc_commands::ProfileSampleAccumulator::new(
                                cmp.profile_b,
                                startup_ms,
                                cmp.warmup_secs,
                                now,
                            );
                            daemon_cache.last_comparison =
                                Some(wallpaper_protocol::ProfileComparisonResult {
                                    wallpaper_id: cmp.wallpaper_id,
                                    monitor: cmp.device.clone(),
                                    profile_a: cmp.sample_a.clone(),
                                    profile_b: None,
                                    in_progress: true,
                                    status_text: format!(
                                        "Measuring {:?} (2/2, pass 1/{}, {}s warmup + {}s)…",
                                        cmp.profile_b,
                                        cmp.repeats,
                                        cmp.warmup_secs,
                                        cmp.duration_secs - cmp.warmup_secs
                                    ),
                                    mode: cmp.mode,
                                });
                            daemon_cache.active_comparison = Some(cmp);
                        } else {
                            // Restore original profile & settings and stop profiling completely
                            runtime.runtime.set_profile(cmp.original_profile);
                            let ext_perf =
                                ipc_commands::load_extended_performance_settings(&library);
                            let restore_scale = ipc_commands::effective_scene_render_scale(
                                cmp.original_profile,
                                ext_perf.scene_render_scale,
                                ext_perf.quality,
                            );
                            if let Ok(Some(wp)) = library.get(cmp.wallpaper_id) {
                                let mut cfg = wp.config.clone();
                                cfg.target_fps = ext_perf.target_fps;
                                cfg.ram_budget_mb = ext_perf.ram_budget_mb;
                                cfg.quality = ext_perf.quality;
                                let _ = runtime.assign_user(
                                    &cmp.device,
                                    Assignment {
                                        video_path: PathBuf::from(&wp.metadata.source),
                                        config: cfg,
                                    },
                                    &mut manager,
                                    now,
                                );
                            }
                            manager.apply_player_performance(
                                &cmp.device,
                                ext_perf.target_fps,
                                restore_scale,
                                ext_perf.ram_budget_mb,
                            );
                            daemon_cache.last_comparison =
                                Some(wallpaper_protocol::ProfileComparisonResult {
                                    wallpaper_id: cmp.wallpaper_id,
                                    monitor: cmp.device.clone(),
                                    profile_a: cmp.sample_a.clone(),
                                    profile_b: Some(finished),
                                    in_progress: false,
                                    status_text: "Comparison complete (profiling stopped).".into(),
                                    mode: cmp.mode,
                                });
                            // active_comparison intentionally stays None
                        }
                    }
                } else {
                    daemon_cache.active_comparison = Some(cmp);
                }
            }

            // Per-monitor adaptive resource mode, shared RAM budget, & optional GPU budget (1s cadence)
            if daemon_cache.active_comparison.is_none()
                && now.saturating_duration_since(last_adaptive_tick) >= Duration::from_secs(1)
            {
                last_adaptive_tick = now;
                if !safe_mode_stability_cleared
                    && now.saturating_duration_since(daemon_started_at) >= Duration::from_secs(60)
                {
                    safe_mode::mark_stable(&app_data_dir);
                    safe_mode_stability_cleared = true;
                }
                let ext_perf = ipc_commands::load_extended_performance_settings(&library);
                let profile = runtime.runtime.policy().profile;
                let is_eco = profile == PerformanceProfile::Eco;
                if last_eco_priority != Some(is_eco) {
                    wallpaper_windows::set_process_below_normal_priority(is_eco);
                    wallpaper_windows::set_process_eco_qos(is_eco);
                    last_eco_priority = Some(is_eco);
                }
                let base_scale = ipc_commands::effective_scene_render_scale(
                    profile,
                    ext_perf.scene_render_scale,
                    ext_perf.quality,
                );
                let base_fps =
                    if profile == PerformanceProfile::Eco && ext_perf.target_fps.is_none() {
                        Some(30)
                    } else {
                        ext_perf.target_fps
                    };

                let usages = manager.player_ram_usages();
                let total_player_ram_mb: u64 =
                    usages.iter().map(|u| u.measured_ram_mb as u64).sum();
                let ram_over_budget = ext_perf
                    .total_ram_budget_mb
                    .is_some_and(|budget| budget > 0 && total_player_ram_mb > budget as u64);

                let allocated_caches = wallpaper_core::allocate_mpv_cache_budgets_mb(
                    ext_perf.ram_budget_mb,
                    ext_perf.total_ram_budget_mb,
                    &usages,
                );
                if ram_over_budget {
                    manager.trim_all_players_working_set();
                }

                // Optional estimated GPU VRAM budget check across active monitors
                let est_total_gpu_bytes: u64 = known_monitors
                    .iter()
                    .map(|dev| {
                        let tex = manager.get_player_estimated_texture_bytes(dev);
                        let is_scene = manager.is_scene_player(dev);
                        let scale = manager.get_player_render_scale(dev).unwrap_or(base_scale);
                        let fb = manager
                            .get_player_surface_size(dev)
                            .map(|(w, h)| {
                                wallpaper_core::estimate_framebuffer_bytes(w, h, scale, is_scene)
                            })
                            .unwrap_or(0);
                        tex.saturating_add(fb)
                    })
                    .sum();
                // Real PDH GPU local VRAM usage when configured (lazy-loads pdh.dll on first use),
                // falling back gracefully to the estimated active-monitor VRAM total if unavailable.
                let (observed_gpu_bytes, gpu_source_label) = match ext_perf.gpu_vram_budget_mb {
                    Some(mb) if mb > 0 => match vram_monitor.sample_bytes() {
                        Some(real_bytes) => (real_bytes, "PDH GPU VRAM budget exceeded"),
                        None => (est_total_gpu_bytes, "Estimated GPU VRAM budget exceeded"),
                    },
                    _ => (est_total_gpu_bytes, "Estimated GPU VRAM budget exceeded"),
                };
                let gpu_over_budget = ext_perf.gpu_vram_budget_mb.is_some_and(|mb| {
                    wallpaper_windows::is_vram_over_budget(observed_gpu_bytes, mb)
                });

                let adaptive_enabled = runtime.runtime.playback_settings().adaptive_resource_mode;
                if adaptive_enabled || gpu_over_budget || ram_over_budget {
                    let on_battery = wallpaper_windows::query_power_status()
                        .map(|(b, _)| b)
                        .unwrap_or(false);
                    let observations = tracker.probe().observations;
                    let mut any_throttled = false;
                    let mut summary_reason: Option<String> = None;
                    let mut min_eff_fps = base_fps;
                    let mut min_eff_scale = base_scale;

                    for dev in &known_monitors {
                        let per_dev_cache = allocated_caches
                            .iter()
                            .find(|(d, _)| d == dev)
                            .and_then(|(_, b)| *b);
                        if adaptive_enabled {
                            let ctrl = per_monitor_adaptive.entry(dev.clone()).or_default();
                            let fg_busy = observations.iter().any(|o| {
                                o.device == *dev
                                    && matches!(
                                        o.kind,
                                        wallpaper_core::ForegroundKind::Maximized
                                            | wallpaper_core::ForegroundKind::BorderlessFullscreen
                                            | wallpaper_core::ForegroundKind::ExclusiveFullscreen
                                    )
                            });
                            let measured_fps = manager.sample_player_fps(dev);
                            let decision = ctrl.evaluate(
                                wallpaper_core::AdaptiveInput {
                                    on_battery,
                                    foreground_busy: fg_busy,
                                    measured_fps,
                                    base_fps_cap: base_fps,
                                    base_render_scale: base_scale,
                                    ram_over_budget,
                                    gpu_over_budget,
                                },
                                now,
                            );
                            manager.apply_player_performance(
                                dev,
                                decision.effective_fps_cap,
                                decision.effective_render_scale,
                                per_dev_cache,
                            );
                            if decision.throttled {
                                any_throttled = true;
                                if summary_reason.is_none() {
                                    summary_reason = decision.reason.clone();
                                }
                            }
                            if let Some(f) = decision.effective_fps_cap {
                                min_eff_fps = Some(min_eff_fps.map_or(f, |m| m.min(f)));
                            }
                            min_eff_scale = min_eff_scale.min(decision.effective_render_scale);
                            daemon_cache.adaptive_per_monitor.insert(
                                dev.clone(),
                                ipc_commands::AdaptiveStatusSnapshot {
                                    active: decision.throttled,
                                    reason: decision.reason,
                                    effective_fps_cap: decision.effective_fps_cap,
                                    effective_render_scale: decision.effective_render_scale,
                                },
                            );
                        } else {
                            // GPU-conscious / RAM-budget enforcement even when full adaptive mode is off
                            let eff_scale = if gpu_over_budget {
                                base_scale.min(0.65)
                            } else {
                                base_scale
                            };
                            manager.apply_player_performance(
                                dev,
                                base_fps,
                                eff_scale,
                                per_dev_cache,
                            );
                            min_eff_scale = min_eff_scale.min(eff_scale);
                            if gpu_over_budget {
                                any_throttled = true;
                                summary_reason = Some(gpu_source_label.into());
                            }
                            daemon_cache.adaptive_per_monitor.insert(
                                dev.clone(),
                                ipc_commands::AdaptiveStatusSnapshot {
                                    active: gpu_over_budget,
                                    reason: if gpu_over_budget {
                                        Some(gpu_source_label.into())
                                    } else {
                                        None
                                    },
                                    effective_fps_cap: base_fps,
                                    effective_render_scale: eff_scale,
                                },
                            );
                        }
                    }

                    daemon_cache.adaptive_status = ipc_commands::AdaptiveStatusSnapshot {
                        active: any_throttled,
                        reason: summary_reason,
                        effective_fps_cap: min_eff_fps,
                        effective_render_scale: min_eff_scale,
                    };
                } else {
                    if daemon_cache.adaptive_status.active {
                        for ctrl in per_monitor_adaptive.values_mut() {
                            ctrl.reset();
                        }
                    }
                    for dev in &known_monitors {
                        let per_dev_cache = allocated_caches
                            .iter()
                            .find(|(d, _)| d == dev)
                            .and_then(|(_, b)| *b);
                        manager.apply_player_performance(dev, base_fps, base_scale, per_dev_cache);
                    }
                    daemon_cache.adaptive_per_monitor.clear();
                    daemon_cache.adaptive_status = ipc_commands::AdaptiveStatusSnapshot {
                        active: false,
                        reason: None,
                        effective_fps_cap: base_fps,
                        effective_render_scale: base_scale,
                    };
                }
            }

            let mut listener_died = false;
            if let Some(l) = &listener {
                loop {
                    match l.poll() {
                        ListenerPoll::Event(evt) => {
                            runtime.runtime.apply_event(evt.into(), now);
                        }
                        ListenerPoll::Empty => break,
                        ListenerPoll::Disconnected => {
                            listener_died = true;
                            break;
                        }
                    }
                }
            }
            if listener_died {
                warn!("System event listener thread exited; scheduling restart");
                listener = None;
                last_listener_report = None;
                next_listener_attempt = now;
            }
            if listener.is_none() && now >= next_listener_attempt {
                match SystemEventListener::start() {
                    Ok(l) => {
                        info!("System event listener restarted");
                        let report = l.registration_report();
                        log_registration_report(&report);
                        last_listener_report = Some(report);
                        listener = Some(l);
                        next_listener_attempt = now + LISTENER_RETRY;
                    }
                    Err(e) => {
                        warn!(%e, "System event listener restart failed");
                        next_listener_attempt = now + LISTENER_RETRY;
                    }
                }
            }

            if let Some(l) = &listener {
                let report = l.registration_report();
                if last_listener_report.as_ref() != Some(&report) {
                    log_registration_report(&report);
                    last_listener_report = Some(report);
                }
            }

            let work = runtime.runtime.take_pending_work(now);
            if work.recover_explorer {
                info!("Recovering desktop host after Explorer restart");
                if let Err(e) = manager.force_recover_explorer() {
                    warn!(%e, "Explorer recovery failed");
                } else if let Ok(monitors) = enumerate_monitor_details() {
                    let report = runtime.sync_topology(
                        monitors.into_iter().map(|m| m.into_descriptor()).collect(),
                        &mut manager,
                        now,
                    );
                    for (device, error) in report.start_failures {
                        warn!(%device, %error, "Wallpaper restoration failed after Explorer recovery");
                    }
                }
            }
            if work.refresh_topology {
                info!("Display topology settled; refreshing monitor lifecycle");
                if let Err(e) = manager.refresh() {
                    warn!(%e, "Wallpaper manager refresh failed");
                }
                sync_monitors(
                    &mut runtime,
                    &mut manager,
                    &mut known_monitors,
                    &mut daemon_cache,
                    now,
                );
            }

            // React immediately when SetWinEventHook reports a foreground/minimize/resize event,
            // while retaining the periodic fallback poll for shell edge cases.
            if tracker.take_dirty()
                || now.saturating_duration_since(last_poll) >= runtime.runtime.poll_interval()
            {
                last_poll = now;
                let probe = tracker.probe();
                last_foreground_process = probe.foreground.process_name;
                runtime
                    .runtime
                    .observe_foreground(&known_monitors, &probe.observations, now);
            }

            // Refresh the topology independently of notifications. This also recovers from
            // missed WM_DISPLAYCHANGE events and updates stable hardware identities.
            if now.saturating_duration_since(last_refresh) >= TOPOLOGY_POLL {
                last_refresh = now;
                if let Err(e) = manager.refresh() {
                    warn!(%e, "Error refreshing wallpaper manager");
                }
                sync_monitors(
                    &mut runtime,
                    &mut manager,
                    &mut known_monitors,
                    &mut daemon_cache,
                    now,
                );
            }

            if now.saturating_duration_since(last_health) >= HEALTH_TICK {
                last_health = now;
                manager.check_and_recover_players();
                if runtime.probe_due(now) {
                    let probes = manager.probe_players();
                    runtime.record_probes(&probes, now);
                }
                let health = runtime.update_health(&mut manager, now);
                for h in health {
                    if !h.status.is_healthy() {
                        warn!(
                            device = %h.device,
                            status = ?h.status,
                            unverified = ?h.unverified(),
                            "Wallpaper player health"
                        );
                    }
                }
            }

            if now.saturating_duration_since(last_reconcile) >= RECONCILE_HEARTBEAT {
                runtime.reconcile(&mut manager, now);
                last_reconcile = now;
            }

            if now.saturating_duration_since(last_rotation) >= Duration::from_secs(1) {
                last_rotation = now;
                ipc_commands::tick_rotation(
                    &library,
                    &mut runtime,
                    &mut manager,
                    &known_monitors,
                    now,
                    &mut daemon_cache,
                    &mut active_benchmark,
                );
            }

            // Feed the live wallpaper to the frosted cards of the desktop scenes.
            // Only runs when a backdrop-capable scene is enabled and only does
            // real work when the active wallpaper changed (thumbnail, blurred once).
            if last_backdrop_tick.elapsed() >= Duration::from_secs(2) {
                last_backdrop_tick = Instant::now();
                refresh_scene_backdrop(
                    &library,
                    &runtime,
                    &widgets_config,
                    &mut last_backdrop_id,
                    &mut backdrop_source_cache,
                );
            }

            // Flexible automation rules (5s cadence with per-rule cooldowns)
            if !daemon_cache.automation_rules.is_empty()
                && now.saturating_duration_since(last_automation_tick) >= Duration::from_secs(5)
            {
                last_automation_tick = now;
                let local_hour = wallpaper_core::current_local_hour();
                let on_battery = wallpaper_windows::query_power_status()
                    .map(|(b, _)| b)
                    .unwrap_or(false);
                if let Some(fired) = automation_engine.evaluate(
                    &daemon_cache.automation_rules,
                    local_hour as u8,
                    on_battery,
                    &last_foreground_process,
                    now,
                ) {
                    daemon_cache.active_automation_rule = Some(fired.explanation.clone());
                    info!(rule = %fired.rule_name, explanation = %fired.explanation, "Automation rule fired");
                    match fired.action {
                        wallpaper_core::AutomationAction::SetProfile { profile } => {
                            runtime.runtime.set_profile(profile);
                            let ext_perf =
                                ipc_commands::load_extended_performance_settings(&library);
                            let scale = ipc_commands::effective_scene_render_scale(
                                profile,
                                ext_perf.scene_render_scale,
                                ext_perf.quality,
                            );
                            for dev in &known_monitors {
                                manager.apply_player_performance(
                                    dev,
                                    ext_perf.target_fps,
                                    scale,
                                    ext_perf.ram_budget_mb,
                                );
                            }
                        }
                        wallpaper_core::AutomationAction::ApplyPlaylist {
                            playlist_id,
                            monitor,
                        } => {
                            daemon_cache.active_playlist_id = Some(playlist_id.clone());
                            daemon_cache.active_playlist_index = 0;
                            if let Ok(playlists) = library.list_playlists() {
                                if let Some(pl) = playlists.iter().find(|p| p.id == playlist_id) {
                                    if let Some(&first_wp_id) = pl.wallpaper_ids.first() {
                                        if let Ok(Some(wp)) = library.get(first_wp_id) {
                                            let targets: Vec<String> = match monitor.as_deref() {
                                                Some(m) => known_monitors
                                                    .iter()
                                                    .filter(|d| *d == m || d.ends_with(m))
                                                    .cloned()
                                                    .collect(),
                                                None => known_monitors.clone(),
                                            };
                                            for dev in targets {
                                                let _ = runtime.assign_user(
                                                    &dev,
                                                    Assignment {
                                                        video_path: PathBuf::from(
                                                            &wp.metadata.source,
                                                        ),
                                                        config: wp.config.clone(),
                                                    },
                                                    &mut manager,
                                                    now,
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        wallpaper_core::AutomationAction::QuietMode { mute, target_fps } => {
                            for dev in &known_monitors {
                                let _ = manager.set_mute_monitor(dev, mute);
                                if let Some(fps) = target_fps {
                                    manager.apply_player_performance(dev, Some(fps), 0.75, None);
                                }
                            }
                        }
                    }
                }

                // Per-wallpaper audio rules (mute on battery or when specified apps are active)
                if let Ok(wps) = library.list() {
                    for dev in &known_monitors {
                        if let Some(src) = ipc_commands::assigned_source(&runtime, dev) {
                            if let Some(wp) = wps.iter().find(|w| {
                                w.metadata
                                    .source
                                    .eq_ignore_ascii_case(&src.to_string_lossy())
                            }) {
                                if wp.config.mute_on_battery || !wp.config.mute_when_apps.is_empty()
                                {
                                    let want_mute = wp
                                        .config
                                        .effective_muted(on_battery, &last_foreground_process);
                                    if last_effective_mute.get(dev).copied() != Some(want_mute) {
                                        let _ = manager.set_mute_monitor(dev, want_mute);
                                        last_effective_mute.insert(dev.clone(), want_mute);
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Auto-apply matching monitor layout profile when topology changes (dock/undock)
            if !daemon_cache.active_topology_signature.is_empty()
                && daemon_cache.active_topology_signature != last_topology_signature
            {
                last_topology_signature = daemon_cache.active_topology_signature.clone();
                if let Some(profile) = wallpaper_core::find_matching_profile(
                    &daemon_cache.layout_profiles,
                    &last_topology_signature,
                )
                .cloned()
                {
                    if let Ok(wps) = library.list() {
                        for mon in &daemon_cache.monitors {
                            if let Some(&wp_id) = profile.monitor_assignments.get(&mon.id) {
                                if let Some(wp) = wps.iter().find(|w| w.id == wp_id) {
                                    let _ = runtime.assign_user(
                                        &mon.device_name,
                                        Assignment {
                                            video_path: PathBuf::from(&wp.metadata.source),
                                            config: wp.config.clone(),
                                        },
                                        &mut manager,
                                        now,
                                    );
                                }
                            }
                        }
                        info!(profile = %profile.name, "Auto-applied monitor layout profile on topology change");
                    }
                }
            }

            let any_widget_enabled = widgets_config.widgets.iter().any(|w| w.enabled);
            let shell_active = any_widget_enabled
                || widgets_config.mac_top_bar.enabled
                || widgets_config.mac_dock.enabled;

            if now.saturating_duration_since(last_widget_tick) >= Duration::from_secs(1) {
                last_widget_tick = now;
                if let Some(p) =
                    widgets_config.get_mut(wallpaper_core::DesktopWidgetKind::PomodoroTimer)
                {
                    if p.enabled && p.pomodoro_running {
                        if p.pomodoro_remaining_secs > 1 {
                            p.pomodoro_remaining_secs -= 1;
                        } else {
                            p.pomodoro_is_break = !p.pomodoro_is_break;
                            p.pomodoro_remaining_secs = if p.pomodoro_is_break {
                                p.pomodoro_break_mins.max(1) * 60
                            } else {
                                p.pomodoro_work_mins.max(1) * 60
                            };
                        }
                        if p.pomodoro_remaining_secs % 15 == 0 {
                            let _ = widgets_config.save();
                        }
                    }
                }
                let (stats, media_art) = if shell_active {
                    let poll_gpu = widgets_config
                        .get(wallpaper_core::DesktopWidgetKind::SystemMonitor)
                        .is_some_and(|w| w.enabled);
                    let fetch_weather = widgets_config
                        .get(wallpaper_core::DesktopWidgetKind::Weather)
                        .is_some_and(|w| w.enabled)
                        || widgets_config.mac_top_bar.enabled;
                    let mut stats = telemetry_sampler.sample_with_options(poll_gpu, fetch_weather);
                    telemetry_sampler.enrich_with_extra_widgets(&mut stats, &widgets_config);
                    let media_snap = if widgets_config
                        .get(wallpaper_core::DesktopWidgetKind::MediaPlayer)
                        .is_some_and(|w| w.enabled)
                    {
                        media_monitor.snapshot()
                    } else {
                        Default::default()
                    };
                    stats.media = media_snap.info;
                    if audio_capture.is_enabled() {
                        stats.audio_bars = audio_capture.bars();
                    }
                    if widgets_config.mac_top_bar.enabled {
                        stats.active_window_title = wallpaper_windows::query_active_window_title();
                        stats.keyboard_layout = wallpaper_windows::query_active_keyboard_layout();
                    }
                    if widgets_config
                        .get(wallpaper_core::DesktopWidgetKind::AudioSlider)
                        .is_some_and(|w| w.enabled)
                        || widgets_config
                            .get(wallpaper_core::DesktopWidgetKind::QuickActions)
                            .is_some_and(|w| w.enabled)
                        || widgets_config
                            .get(wallpaper_core::DesktopWidgetKind::TokyoSystray)
                            .is_some_and(|w| w.enabled)
                        || widgets_config
                            .get(wallpaper_core::DesktopWidgetKind::AxarvaSliders)
                            .is_some_and(|w| w.enabled)
                        || widgets_config
                            .get(wallpaper_core::DesktopWidgetKind::AdiArinBar)
                            .is_some_and(|w| w.enabled)
                        || widgets_config
                            .get(wallpaper_core::DesktopWidgetKind::TokyoDashboard)
                            .is_some_and(|w| w.enabled)
                        || widgets_config
                            .get(wallpaper_core::DesktopWidgetKind::AxarvaSidebar)
                            .is_some_and(|w| w.enabled)
                        || widgets_config
                            .get(wallpaper_core::DesktopWidgetKind::AdiNordDashboard)
                            .is_some_and(|w| w.enabled)
                    {
                        if let Ok((pct, muted)) = wallpaper_windows::get_default_volume() {
                            stats.volume_pct = Some(pct);
                            stats.volume_muted = Some(muted);
                        }
                    }
                    let want_audio_devices = widgets_config
                        .get(wallpaper_core::DesktopWidgetKind::AudioDevices)
                        .is_some_and(|w| w.enabled);
                    let want_mic = widgets_config
                        .get(wallpaper_core::DesktopWidgetKind::MicSlider)
                        .is_some_and(|w| w.enabled);
                    if want_audio_devices || want_mic {
                        if let Ok(devices) = wallpaper_windows::list_audio_devices() {
                            stats.audio_devices = devices
                                .into_iter()
                                .map(|d| wallpaper_core::telemetry::AudioDeviceSnapshot {
                                    id: d.id,
                                    name: d.name,
                                    is_playback: d.is_playback,
                                    volume_pct: d.volume_pct,
                                    is_muted: d.is_muted,
                                    is_default: d.is_default,
                                })
                                .collect();
                        }
                    }
                    if want_mic {
                        if let Ok((pct, muted)) = wallpaper_windows::get_default_volume_for(false) {
                            stats.mic_volume_pct = Some(pct);
                            stats.mic_muted = Some(muted);
                        }
                    }
                    if widgets_config
                        .get(wallpaper_core::DesktopWidgetKind::KeyboardLayout)
                        .is_some_and(|w| w.enabled)
                        && stats.keyboard_layout.is_none()
                    {
                        stats.keyboard_layout = wallpaper_windows::query_active_keyboard_layout();
                    }
                    if widgets_config
                        .get(wallpaper_core::DesktopWidgetKind::BrightnessSlider)
                        .is_some_and(|w| w.enabled)
                        || widgets_config
                            .get(wallpaper_core::DesktopWidgetKind::TokyoSystray)
                            .is_some_and(|w| w.enabled)
                        || widgets_config
                            .get(wallpaper_core::DesktopWidgetKind::AxarvaSliders)
                            .is_some_and(|w| w.enabled)
                        || widgets_config
                            .get(wallpaper_core::DesktopWidgetKind::TokyoDashboard)
                            .is_some_and(|w| w.enabled)
                        || widgets_config
                            .get(wallpaper_core::DesktopWidgetKind::AxarvaSidebar)
                            .is_some_and(|w| w.enabled)
                        || widgets_config
                            .get(wallpaper_core::DesktopWidgetKind::AdiNordDashboard)
                            .is_some_and(|w| w.enabled)
                    {
                        if let Ok(level) = wallpaper_windows::get_brightness() {
                            stats.brightness_pct = Some(level);
                        }
                    }
                    if widgets_config
                        .get(wallpaper_core::DesktopWidgetKind::VirtualDesktop)
                        .is_some_and(|w| w.enabled)
                        || widgets_config
                            .get(wallpaper_core::DesktopWidgetKind::AdiArinBar)
                            .is_some_and(|w| w.enabled)
                        || widgets_config
                            .get(wallpaper_core::DesktopWidgetKind::TokyoDashboard)
                            .is_some_and(|w| w.enabled)
                        || widgets_config
                            .get(wallpaper_core::DesktopWidgetKind::AxarvaSidebar)
                            .is_some_and(|w| w.enabled)
                        || widgets_config
                            .get(wallpaper_core::DesktopWidgetKind::AdiNordDashboard)
                            .is_some_and(|w| w.enabled)
                    {
                        if let Some(vd) = wallpaper_windows::query_virtual_desktop() {
                            stats.virtual_desktop_index = Some(vd.index);
                            stats.virtual_desktop_count = Some(vd.count);
                        }
                    }
                    if let Ok(mut guard) = shared_stats.write() {
                        *guard = stats.clone();
                    }
                    (stats, media_snap.art_rgba)
                } else {
                    let stats = shared_stats.read().map(|s| s.clone()).unwrap_or_default();
                    (stats, None)
                };
                ipc_commands::sync_widgets_with_scene_clock_media(
                    &widgets_config,
                    manager.active_scene_has_clock(),
                    &mut widget_overlay,
                    &stats,
                    media_art.as_ref(),
                );
                let any_fs = runtime
                    .runtime
                    .status(&known_monitors)
                    .iter()
                    .any(|s| s.suspended);
                desktop_shell.sync(&widgets_config, &stats, any_fs);
            } else if audio_capture.is_enabled()
                && now.saturating_duration_since(last_viz_tick) >= Duration::from_millis(33)
            {
                last_viz_tick = now;
                let bars = audio_capture.bars();
                let bands = audio_capture.latest_bands();
                manager.push_audio_bands(bands);
                if daemon_cache.audio_visualizer_enabled {
                    daemon_cache.audio_bands = bands
                        .iter()
                        .map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
                        .collect();
                } else {
                    daemon_cache.audio_bands.clear();
                }
                if let Ok(mut guard) = shared_stats.write() {
                    guard.audio_bars = bars;
                    widget_overlay.update_single_widget(
                        &widgets_config,
                        wallpaper_core::DesktopWidgetKind::AudioVisualizer,
                        &guard,
                    );
                }
            }

            if !startup_trimmed && start_time.elapsed() >= Duration::from_secs(5) {
                startup_trimmed = true;
                wallpaper_windows::trim_process_working_set();
            }

            if now.saturating_duration_since(last_telemetry) >= Duration::from_secs(10) {
                last_telemetry = now;
                // Keep the daemon loop non-blocking: detailed MPV telemetry performs several
                // synchronous IPC requests. The fast status snapshot uses cached process data.
                for (device, decoder, state, memory_bytes) in manager.player_statuses() {
                    let reasons: Vec<&str> = runtime
                        .runtime
                        .suspension()
                        .active_reasons_for(&device)
                        .into_iter()
                        .map(|r| r.as_str())
                        .collect();
                    tracing::debug!(
                        device = %device,
                        active_decoder = %decoder,
                        state = ?state,
                        suspension_reasons = ?reasons,
                        memory_mb = memory_bytes / (1024 * 1024),
                        "Player status"
                    );
                }
            }

            if duration_limit.is_some_and(|d| start_time.elapsed() >= d) {
                info!("Scheduled run duration reached; shutting down");
                break;
            }
            // Most work is event-driven: pace shell animations directly against the DWM
            // compositor clock (`DCompositionWaitForCompositorClock` with 40 ms cap);
            // 25 ms when Audio Visualizer is active, 100 ms when quiet, 50 ms otherwise.
            if desktop_shell.is_animating() {
                wallpaper_windows::wait_compositor_tick();
            } else {
                let sleep_ms = if audio_capture.is_enabled() {
                    25
                } else if !shell_active {
                    100
                } else {
                    50
                };
                std::thread::sleep(Duration::from_millis(sleep_ms));
            }
        }

        info!("Shutting down daemon");
        widget_overlay.destroy_all();
        desktop_shell.destroy_all();
        desktop_recovery::restore_on_clean_shutdown(
            &app_data_dir,
            icon_policy.restore_on_exit,
            &desktop_recovery::WindowsDesktopStateOps,
        );
        safe_mode::mark_clean_exit(&app_data_dir);
        drop(listener);
        drop(manager);
        wallpaper_windows::web_player::cleanup_stale_web_profiles();
        info!("Clean shutdown complete");
    }

    #[cfg(not(windows))]
    {
        warn!("Native Windows wallpaper desktop integration is only supported on Windows.");
    }
    Ok(())
}

#[cfg(windows)]
const LISTENER_RETRY: Duration = Duration::from_secs(2);
#[cfg(windows)]
const TOPOLOGY_POLL: Duration = Duration::from_secs(10);
#[cfg(windows)]
const HEALTH_TICK: Duration = Duration::from_millis(500);
#[cfg(windows)]
const RECONCILE_HEARTBEAT: Duration = Duration::from_millis(250);

#[cfg(windows)]
fn start_listener_with_retry() -> Option<SystemEventListener> {
    match SystemEventListener::start() {
        Ok(listener) => {
            info!("System event listener started");
            Some(listener)
        }
        Err(e) => {
            warn!(%e, "System event listener unavailable; retrying");
            None
        }
    }
}

#[cfg(windows)]
fn sync_monitors(
    runtime: &mut RuntimeSupervisor,
    manager: &mut WallpaperManager,
    known: &mut Vec<String>,
    daemon_cache: &mut ipc_commands::DaemonCache,
    now: Instant,
) {
    match enumerate_monitor_details() {
        Ok(monitors) if !monitors.is_empty() => {
            *known = monitors
                .iter()
                .map(|m| m.info.device_name.clone())
                .collect();
            daemon_cache.set_monitors_from_details(&monitors);
            let tuples: Vec<(String, u32, u32)> = daemon_cache
                .monitors
                .iter()
                .map(|m| (m.id.clone(), m.width, m.height))
                .collect();
            daemon_cache.active_topology_signature =
                wallpaper_core::compute_topology_signature(&tuples);
            let report = runtime.sync_topology(
                monitors.into_iter().map(|m| m.into_descriptor()).collect(),
                manager,
                now,
            );
            for (device, error) in report.start_failures {
                warn!(%device, %error, "Wallpaper assignment could not be started; retry budget exhausted");
            }
        }
        Ok(_) => warn!("Monitor enumeration returned no displays; retaining previous topology"),
        Err(e) => warn!(%e, "Monitor enumeration failed; retaining previous topology"),
    }
}

#[cfg(windows)]
fn log_registration_report(report: &RegistrationReport) {
    info!(coverage = ?report.coverage(), "Windows event registration coverage");
    for diagnostic in report.diagnostics() {
        warn!(%diagnostic, "Windows event source not fully registered");
    }
}

#[cfg(windows)]
fn spawn_control_reader() -> Receiver<ControlCommand> {
    let (tx, rx) = channel();
    let _ = std::thread::Builder::new()
        .name("console-control".to_string())
        .spawn(move || {
            let stdin = std::io::stdin();
            let mut line = String::new();
            loop {
                line.clear();
                match stdin.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) if line.trim().is_empty() => {}
                    Ok(_) => match parse_control_command(&line) {
                        Ok(cmd) => {
                            if tx.send(cmd).is_err() {
                                break;
                            }
                        }
                        Err(e) => eprintln!("command error: {e}"),
                    },
                }
            }
        });
    rx
}

#[cfg(windows)]
fn handle_control(
    cmd: ControlCommand,
    runtime: &mut RuntimeSupervisor,
    manager: &mut WallpaperManager,
    known: &[String],
    now: Instant,
    registration_report: Option<&RegistrationReport>,
) {
    let resolve = |name: &str| {
        resolve_device(name, known)
            .ok_or_else(|| format!("unknown monitor '{name}' (known: {known:?})"))
    };

    match cmd {
        ControlCommand::Pause { device } => match device {
            Some(name) => match resolve(&name) {
                Ok(device) => {
                    runtime.runtime.set_user_paused(Some(&device), true);
                }
                Err(e) => warn!("{e}"),
            },
            None => {
                runtime.runtime.set_user_paused(None, true);
            }
        },
        ControlCommand::Resume { device } => match device {
            Some(name) => match resolve(&name) {
                Ok(device) => {
                    runtime.runtime.set_user_paused(Some(&device), false);
                }
                Err(e) => warn!("{e}"),
            },
            None => {
                runtime.runtime.set_user_paused(None, false);
            }
        },
        ControlCommand::SetProfile(profile) => runtime.runtime.set_profile(profile),
        ControlCommand::Assign { device, path } => match resolve(&device) {
            Ok(device) => {
                let path = PathBuf::from(path);
                if !path.is_file() {
                    warn!(path = %path.display(), "Assignment rejected: file does not exist");
                } else {
                    match runtime.assign_user(&device, Assignment::new(path), manager, now) {
                        Ok(()) => info!(%device, "Persistent wallpaper assignment applied"),
                        Err(e) => {
                            warn!(%device, %e, "Assignment applied in memory but persistence failed")
                        }
                    }
                }
            }
            Err(e) => warn!("{e}"),
        },
        ControlCommand::Unassign { device } => match resolve(&device) {
            Ok(device) => match runtime.unassign_user(&device, manager, now) {
                Ok(()) => info!(%device, "User assignment removed; default policy restored"),
                Err(e) => {
                    warn!(%device, %e, "Unassignment applied in memory but persistence failed")
                }
            },
            Err(e) => warn!("{e}"),
        },
        ControlCommand::Status => {
            for m in runtime.runtime.status(known) {
                info!(
                    device = %m.device,
                    suspended = m.suspended,
                    reasons = ?m.reasons.iter().map(|r| r.as_str()).collect::<Vec<_>>(),
                    "Runtime status"
                );
            }
            for h in runtime.health() {
                info!(device = %h.device, health = ?h.status, unverified = ?h.unverified(), "Player health");
            }
            for device in runtime.lifecycle.wanted_devices() {
                info!(%device, "Monitor has an assigned wallpaper");
            }
            if let Some(report) = registration_report {
                info!(coverage = ?report.coverage(), "Windows event registration coverage");
                for diagnostic in report.diagnostics() {
                    warn!(%diagnostic, "Windows event source not fully registered");
                }
            } else {
                warn!("Windows event listener is unavailable");
            }
        }
        ControlCommand::Quit => {
            info!("Quit requested");
            RUNNING.store(false, Ordering::SeqCst);
        }
    }
}

pub(crate) mod safe_mode {
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    const SENTINEL_FILE: &str = "safe_mode_state.json";
    const RAPID_CRASH_WINDOW_SECS: u64 = 300;
    const SAFE_MODE_THRESHOLD: u32 = 2;

    #[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
    struct SafeModeState {
        in_progress: bool,
        last_start_unix: u64,
        consecutive_unclean: u32,
    }

    fn sentinel_path(app_data_dir: &Path) -> PathBuf {
        app_data_dir.join(SENTINEL_FILE)
    }

    fn now_unix_secs() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }

    fn load_state(app_data_dir: &Path) -> SafeModeState {
        std::fs::read_to_string(sentinel_path(app_data_dir))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    fn save_state(app_data_dir: &Path, state: &SafeModeState) {
        let _ = std::fs::create_dir_all(app_data_dir);
        if let Ok(json) = serde_json::to_string(state) {
            let _ = std::fs::write(sentinel_path(app_data_dir), json);
        }
    }

    /// Records a daemon startup and returns `true` if Safe Mode should activate
    /// (2+ consecutive unclean exits within a 5-minute window).
    pub fn begin_session(app_data_dir: &Path) -> bool {
        begin_session_at(app_data_dir, now_unix_secs())
    }

    fn begin_session_at(app_data_dir: &Path, now_unix: u64) -> bool {
        let prev = load_state(app_data_dir);
        let rapid_unclean = prev.in_progress
            && now_unix.saturating_sub(prev.last_start_unix) <= RAPID_CRASH_WINDOW_SECS;
        let consecutive_unclean = if rapid_unclean {
            prev.consecutive_unclean.saturating_add(1)
        } else {
            0
        };
        let next = SafeModeState {
            in_progress: true,
            last_start_unix: now_unix,
            consecutive_unclean,
        };
        save_state(app_data_dir, &next);
        consecutive_unclean >= SAFE_MODE_THRESHOLD
    }

    /// Clears the rapid-crash counter once the daemon has stayed healthy (e.g. 60s).
    pub fn mark_stable(app_data_dir: &Path) {
        let mut state = load_state(app_data_dir);
        if state.consecutive_unclean != 0 {
            state.consecutive_unclean = 0;
            save_state(app_data_dir, &state);
        }
    }

    /// Marks a clean shutdown so the next startup never counts as a crash.
    pub fn mark_clean_exit(app_data_dir: &Path) {
        let state = SafeModeState {
            in_progress: false,
            last_start_unix: now_unix_secs(),
            consecutive_unclean: 0,
        };
        save_state(app_data_dir, &state);
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn temp_dir(tag: &str) -> PathBuf {
            let dir = std::env::temp_dir().join(format!(
                "rw-safemode-{tag}-{}",
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            dir
        }

        #[test]
        fn activates_only_after_two_rapid_unclean_starts() {
            let dir = temp_dir("two-strikes");
            assert!(!begin_session_at(&dir, 1_000)); // fresh start
            assert!(!begin_session_at(&dir, 1_020)); // 1st unclean exit
            assert!(begin_session_at(&dir, 1_040)); // 2nd rapid unclean exit -> Safe Mode
            mark_clean_exit(&dir);
            assert!(!begin_session_at(&dir, 1_060)); // clean reset
            let _ = std::fs::remove_dir_all(&dir);
        }

        #[test]
        fn stale_unclean_start_resets_counter() {
            let dir = temp_dir("stale");
            assert!(!begin_session_at(&dir, 1_000));
            assert!(!begin_session_at(&dir, 1_010));
            assert!(!begin_session_at(&dir, 1_010 + RAPID_CRASH_WINDOW_SECS + 5));
            let _ = std::fs::remove_dir_all(&dir);
        }

        #[test]
        fn stability_clears_consecutive_counter() {
            let dir = temp_dir("stable");
            assert!(!begin_session_at(&dir, 1_000));
            assert!(!begin_session_at(&dir, 1_020));
            mark_stable(&dir);
            assert!(!begin_session_at(&dir, 1_040));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

pub(crate) mod desktop_recovery {
    use serde::{Deserialize, Serialize};
    use std::path::{Path, PathBuf};
    use tracing::{info, warn};

    pub const RECOVERY_FILE_NAME: &str = "desktop_state_recovery.json";

    #[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
    pub struct DesktopStateRecovery {
        pub icons_were_visible: bool,
        pub taskbar_was_visible: bool,
        #[serde(default)]
        pub icons_changed: bool,
        #[serde(default)]
        pub taskbar_changed: bool,
        pub pid: u32,
        pub dirty: bool,
    }

    pub trait DesktopStateOps {
        fn are_icons_hidden(&self) -> bool;
        fn set_icons_hidden(&self, hidden: bool) -> Result<(), String>;
        fn is_taskbar_hidden(&self) -> bool;
        fn set_taskbar_hidden(&self, hidden: bool);
    }

    #[cfg(windows)]
    pub struct WindowsDesktopStateOps;

    #[cfg(windows)]
    impl DesktopStateOps for WindowsDesktopStateOps {
        fn are_icons_hidden(&self) -> bool {
            wallpaper_windows::are_desktop_icons_hidden()
        }

        fn set_icons_hidden(&self, hidden: bool) -> Result<(), String> {
            wallpaper_windows::set_desktop_icons_hidden(hidden)
        }

        fn is_taskbar_hidden(&self) -> bool {
            use windows::core::w;
            use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, IsWindowVisible};
            unsafe {
                if let Ok(tray) = FindWindowW(w!("Shell_TrayWnd"), None) {
                    if !tray.0.is_null() {
                        return !IsWindowVisible(tray).as_bool();
                    }
                }
            }
            false
        }

        fn set_taskbar_hidden(&self, hidden: bool) {
            wallpaper_windows::set_windows_taskbar_hidden(hidden);
        }
    }

    pub fn recovery_path(app_data_dir: &Path) -> PathBuf {
        app_data_dir.join(RECOVERY_FILE_NAME)
    }

    pub fn load_state(app_data_dir: &Path) -> Option<DesktopStateRecovery> {
        let path = recovery_path(app_data_dir);
        let raw = std::fs::read_to_string(path).ok()?;
        serde_json::from_str(&raw).ok()
    }

    pub fn save_state(app_data_dir: &Path, state: &DesktopStateRecovery) {
        let path = recovery_path(app_data_dir);
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(state) {
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, &json).is_ok() {
                if std::fs::rename(&tmp, &path).is_err() {
                    let _ = std::fs::write(&path, &json);
                    let _ = std::fs::remove_file(&tmp);
                }
            } else {
                let _ = std::fs::write(&path, &json);
            }
        }
    }

    pub fn clear_marker(app_data_dir: &Path) {
        let state = DesktopStateRecovery {
            icons_were_visible: false,
            taskbar_was_visible: false,
            icons_changed: false,
            taskbar_changed: false,
            pid: std::process::id(),
            dirty: false,
        };
        save_state(app_data_dir, &state);
    }

    /// Persists recovery state BEFORE hiding icons. Returns `true` if icons were
    /// previously visible (so RustWallpaper owns hiding them), `false` if they
    /// were already hidden by the user.
    pub fn record_before_hiding_icons(app_data_dir: &Path, ops: &dyn DesktopStateOps) -> bool {
        if ops.are_icons_hidden() {
            return false;
        }
        let mut state = load_state(app_data_dir).unwrap_or_default();
        state.icons_were_visible = true;
        state.icons_changed = true;
        state.pid = std::process::id();
        state.dirty = true;
        save_state(app_data_dir, &state);
        true
    }

    pub fn record_icons_restored(app_data_dir: &Path) {
        if let Some(mut state) = load_state(app_data_dir) {
            state.icons_changed = false;
            state.icons_were_visible = false;
            state.dirty = state.taskbar_changed;
            state.pid = std::process::id();
            save_state(app_data_dir, &state);
        }
    }

    /// Hides desktop icons while recording recovery state beforehand.
    /// Returns `Ok(true)` if RustWallpaper hid previously visible icons,
    /// `Ok(false)` if icons were already hidden by the user.
    pub fn hide_icons_tracked(
        app_data_dir: &Path,
        ops: &dyn DesktopStateOps,
    ) -> Result<bool, String> {
        let took_ownership = record_before_hiding_icons(app_data_dir, ops);
        if !took_ownership {
            return Ok(false);
        }
        if let Err(err) = ops.set_icons_hidden(true) {
            record_icons_restored(app_data_dir);
            return Err(err);
        }
        Ok(true)
    }

    /// Shows desktop icons and clears icon-hidden state from the recovery marker.
    pub fn show_icons_tracked(
        app_data_dir: &Path,
        ops: &dyn DesktopStateOps,
    ) -> Result<(), String> {
        ops.set_icons_hidden(false)?;
        record_icons_restored(app_data_dir);
        Ok(())
    }

    /// Records taskbar recovery state before `DesktopShellManager` hides/restores it.
    pub fn sync_taskbar_tracked(app_data_dir: &Path, want_hide: bool, ops: &dyn DesktopStateOps) {
        if want_hide {
            if !ops.is_taskbar_hidden() {
                let mut state = load_state(app_data_dir).unwrap_or_default();
                state.taskbar_was_visible = true;
                state.taskbar_changed = true;
                state.pid = std::process::id();
                state.dirty = true;
                save_state(app_data_dir, &state);
            }
        } else if let Some(mut state) = load_state(app_data_dir) {
            if state.taskbar_changed {
                state.taskbar_changed = false;
                state.taskbar_was_visible = false;
                state.dirty = state.icons_changed;
                state.pid = std::process::id();
                save_state(app_data_dir, &state);
            }
        }
    }

    /// On daemon startup, restores ONLY desktop state that a prior crashed/killed
    /// RustWallpaper instance had changed, then clears the marker.
    pub fn recover_on_startup(app_data_dir: &Path, ops: &dyn DesktopStateOps) {
        let Some(state) = load_state(app_data_dir) else {
            return;
        };
        if !state.dirty {
            return;
        }
        info!(
            prior_pid = state.pid,
            icons_changed = state.icons_changed,
            taskbar_changed = state.taskbar_changed,
            "Recovering desktop state from dirty marker after prior abrupt termination"
        );
        if state.icons_changed && state.icons_were_visible {
            if let Err(err) = ops.set_icons_hidden(false) {
                warn!(%err, "Failed to restore desktop icons during crash recovery");
            }
        }
        if state.taskbar_changed && state.taskbar_was_visible {
            ops.set_taskbar_hidden(false);
        }
        clear_marker(app_data_dir);
    }

    /// On clean shutdown, restores any desktop state changed by RustWallpaper
    /// (respecting `restore_icons_on_exit` for icons) and clears the marker.
    pub fn restore_on_clean_shutdown(
        app_data_dir: &Path,
        restore_icons_on_exit: bool,
        ops: &dyn DesktopStateOps,
    ) {
        if let Some(state) = load_state(app_data_dir) {
            if state.dirty {
                if restore_icons_on_exit && state.icons_changed && state.icons_were_visible {
                    let _ = ops.set_icons_hidden(false);
                }
                if state.taskbar_changed && state.taskbar_was_visible {
                    ops.set_taskbar_hidden(false);
                }
            }
        }
        clear_marker(app_data_dir);
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::cell::Cell;
        use std::time::{SystemTime, UNIX_EPOCH};

        struct MockDesktopOps {
            icons_hidden: Cell<bool>,
            taskbar_hidden: Cell<bool>,
            set_icons_calls: Cell<usize>,
            set_taskbar_calls: Cell<usize>,
        }

        impl MockDesktopOps {
            fn new(icons_hidden: bool, taskbar_hidden: bool) -> Self {
                Self {
                    icons_hidden: Cell::new(icons_hidden),
                    taskbar_hidden: Cell::new(taskbar_hidden),
                    set_icons_calls: Cell::new(0),
                    set_taskbar_calls: Cell::new(0),
                }
            }
        }

        impl DesktopStateOps for MockDesktopOps {
            fn are_icons_hidden(&self) -> bool {
                self.icons_hidden.get()
            }

            fn set_icons_hidden(&self, hidden: bool) -> Result<(), String> {
                self.set_icons_calls.set(self.set_icons_calls.get() + 1);
                self.icons_hidden.set(hidden);
                Ok(())
            }

            fn is_taskbar_hidden(&self) -> bool {
                self.taskbar_hidden.get()
            }

            fn set_taskbar_hidden(&self, hidden: bool) {
                self.set_taskbar_calls.set(self.set_taskbar_calls.get() + 1);
                self.taskbar_hidden.set(hidden);
            }
        }

        fn temp_dir(tag: &str) -> PathBuf {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!("rw-desktop-recovery-{tag}-{nanos}"));
            std::fs::create_dir_all(&dir).unwrap();
            dir
        }

        #[test]
        fn clean_shutdown_restores_icons_and_clears_dirty_marker() {
            let dir = temp_dir("clean");
            let ops = MockDesktopOps::new(false, false);

            let hid = hide_icons_tracked(&dir, &ops).unwrap();
            assert!(hid);
            assert!(ops.are_icons_hidden());

            let marker = load_state(&dir).unwrap();
            assert!(marker.dirty);
            assert!(marker.icons_were_visible);
            assert!(marker.icons_changed);

            restore_on_clean_shutdown(&dir, true, &ops);
            assert!(!ops.are_icons_hidden());
            let marker_after = load_state(&dir).unwrap();
            assert!(!marker_after.dirty);
            assert!(!marker_after.icons_changed);

            let _ = std::fs::remove_dir_all(&dir);
        }

        #[test]
        fn dirty_crash_recovery_restores_icons_and_taskbar_when_daemon_hid_them() {
            let dir = temp_dir("crash");
            let ops = MockDesktopOps::new(false, false);

            // Simulate daemon hiding both icons and taskbar, then crashing (no clean shutdown)
            assert!(hide_icons_tracked(&dir, &ops).unwrap());
            sync_taskbar_tracked(&dir, true, &ops);
            ops.set_taskbar_hidden(true);
            assert!(ops.are_icons_hidden());
            assert!(ops.is_taskbar_hidden());

            // Simulate new daemon starting up after crash
            recover_on_startup(&dir, &ops);
            assert!(!ops.are_icons_hidden(), "icons should be restored");
            assert!(!ops.is_taskbar_hidden(), "taskbar should be restored");
            let marker = load_state(&dir).unwrap();
            assert!(!marker.dirty);

            let _ = std::fs::remove_dir_all(&dir);
        }

        #[test]
        fn noop_when_user_already_had_icons_hidden() {
            let dir = temp_dir("user-hidden");
            // User already hid icons & taskbar before daemon started
            let ops = MockDesktopOps::new(true, true);

            let hid = hide_icons_tracked(&dir, &ops).unwrap();
            assert!(!hid, "daemon must not claim ownership of user-hidden icons");
            sync_taskbar_tracked(&dir, true, &ops);
            assert_eq!(ops.set_icons_calls.get(), 0);
            assert_eq!(ops.set_taskbar_calls.get(), 0);

            // Clean shutdown and startup recovery must leave user-hidden icons/taskbar alone
            restore_on_clean_shutdown(&dir, true, &ops);
            assert!(ops.are_icons_hidden());
            assert!(ops.is_taskbar_hidden());
            assert_eq!(ops.set_icons_calls.get(), 0);
            assert_eq!(ops.set_taskbar_calls.get(), 0);

            // Even if a dirty marker exists with icons_were_visible=false, recovery is a no-op
            save_state(
                &dir,
                &DesktopStateRecovery {
                    icons_were_visible: false,
                    taskbar_was_visible: false,
                    icons_changed: false,
                    taskbar_changed: false,
                    pid: 9999,
                    dirty: true,
                },
            );
            recover_on_startup(&dir, &ops);
            assert!(ops.are_icons_hidden());
            assert!(ops.is_taskbar_hidden());
            assert_eq!(ops.set_icons_calls.get(), 0);
            assert_eq!(ops.set_taskbar_calls.get(), 0);
            assert!(!load_state(&dir).unwrap().dirty);

            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

/// Publishes the blurred backdrop of the currently playing wallpaper to the
/// desktop scene widgets. Cheap when nothing changed: it only lists the
/// (cached) library and compares ids.
#[allow(clippy::too_many_arguments)]
fn refresh_scene_backdrop(
    library: &wallpaper_core::WallpaperLibrary,
    runtime: &RuntimeSupervisor,
    widgets: &wallpaper_core::WidgetOverlaySettings,
    last_id: &mut Option<String>,
    source_cache: &mut Option<(String, Option<wallpaper_core::Wallpaper>)>,
) {
    use wallpaper_windows::widget_overlay::BackdropStyle;

    let wanted: Vec<BackdropStyle> = wallpaper_core::widgets::DesktopWidgetKind::ALL
        .iter()
        .filter(|k| widgets.get(**k).is_some_and(|c| c.enabled))
        .filter_map(|k| wallpaper_windows::widget_overlay::backdrop_style_for(*k))
        .collect();
    if wanted.is_empty() {
        if last_id.take().is_some() {
            for style in [BackdropStyle::Dark, BackdropStyle::Acrylic] {
                wallpaper_windows::widget_overlay::set_widget_backdrop(style, 0, None);
            }
        }
        return;
    }

    // Cheap: the registry already knows the desired video per monitor.
    let source = runtime
        .lifecycle
        .registry()
        .assigned_video_paths()
        .into_iter()
        .next()
        .map(|p| p.to_string_lossy().to_string());
    // Library lookups hit the DB, so only resolve when the source changed.
    if source_cache
        .as_ref()
        .map(|(src, _)| Some(src) != source.as_ref())
        .unwrap_or(true)
    {
        let resolved = source.as_deref().and_then(|src| {
            library
                .list()
                .ok()?
                .into_iter()
                .find(|w| w.metadata.source.eq_ignore_ascii_case(src))
        });
        *source_cache = Some((source.clone().unwrap_or_default(), resolved));
    }
    let current = source_cache.as_ref().and_then(|(_, w)| w.clone());
    let key_id = current.as_ref().map(|w| w.id.to_string());
    if key_id == *last_id && current.is_some() {
        return;
    }
    *last_id = key_id.clone();
    let Some(wp) = current else {
        for style in wanted {
            wallpaper_windows::widget_overlay::set_widget_backdrop(style, 0, None);
        }
        return;
    };
    // Prefer the library thumbnail (small, instant); fall back to the source
    // file only when it is a still image.
    let thumb = wp
        .metadata
        .thumbnail_path
        .as_ref()
        .map(std::path::PathBuf::from)
        .filter(|p| p.exists());
    let is_still = {
        let ext = std::path::Path::new(&wp.metadata.source)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        matches!(
            ext.as_str(),
            "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif"
        )
    };
    let img_path =
        thumb.or_else(|| is_still.then(|| std::path::PathBuf::from(&wp.metadata.source)));
    let image = img_path.and_then(|p| image::open(p).ok());
    let mut key = std::collections::hash_map::DefaultHasher::new();
    use std::hash::{Hash, Hasher};
    wp.id.to_string().hash(&mut key);
    wp.metadata.source_mtime.hash(&mut key);
    let key = key.finish();
    for style in wanted {
        let tex = image.as_ref().map(|img| {
            wallpaper_core::backdrop::BackdropTexture::from_image(
                img,
                match style {
                    BackdropStyle::Dark => wallpaper_core::backdrop::BackdropSettings::DARK,
                    BackdropStyle::Acrylic => wallpaper_core::backdrop::BackdropSettings::ACRYLIC,
                },
            )
        });
        wallpaper_windows::widget_overlay::set_widget_backdrop(style, key, tex);
    }
}
