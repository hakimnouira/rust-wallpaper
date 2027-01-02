#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Native desktop control panel for Rust Wallpaper.
//!
//! The UI is deliberately a protocol client: it never creates wallpaper windows,
//! starts MPV, or mutates daemon runtime state directly.

#[cfg(windows)]
mod tray;

#[cfg(windows)]
mod desktop {
    mod appearance;
    mod browse;
    mod extension;
    mod icons;
    mod library;
    mod monitors;
    mod overview;
    mod settings;
    mod theme;
    mod ui_kit;
    mod widgets;
    mod windhawk;
    use eframe::egui;
    use std::collections::{HashMap, HashSet};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{mpsc, Arc, Mutex};
    use std::time::{Duration, Instant};
    use theme::{
        accent_color, badge_fill, card_frame, chip_fill, chip_stroke, danger_color, monitor_fill,
        muted_color, primary_text, secondary_text, soft_accent, subtle_frame, success_color,
        warning_color, UiPrefs, UiTheme,
    };
    use tokio::runtime::Builder;
    use tokio::time::timeout;
    use wallpaper_core::{
        FullscreenPauseMode, LibraryQuery, PerformanceProfile, PlaybackSettings, ResolutionFilter,
        SortDirection, SortKey, Wallpaper, WallpaperId,
    };
    use wallpaper_protocol::client::IpcClient;
    use wallpaper_protocol::{Command, MonitorInfo, PlayerStatusInfo, RequestEnvelope, Response};

    #[derive(Default, Clone)]
    struct Snapshot {
        connected: bool,
        last_error: Option<String>,
        monitors: Vec<MonitorInfo>,
        wallpapers: Vec<Wallpaper>,
        playlists: Vec<wallpaper_core::WallpaperPlaylist>,
        players: Vec<PlayerStatusInfo>,
        profile: PerformanceProfile,
        playback_settings: PlaybackSettings,
        target_fps: Option<u32>,
        ram_budget_mb: Option<u32>,
        quality: wallpaper_core::VideoQuality,
        extension_status: ExtensionStatusSnapshot,
        active_playlist_id: Option<String>,
        auto_cycle_enabled: bool,
        auto_cycle_interval_secs: u64,
        auto_cycle_shuffle: bool,
        widgets_config: wallpaper_core::WidgetOverlaySettings,
        system_stats: wallpaper_core::SystemStats,
        desktop_icons_hidden: bool,
        desktop_icons_auto_hide: bool,
        desktop_icons_restore_on_exit: bool,
        daemon_ram_bytes: u64,
        total_ram_budget_mb: Option<u32>,
        scene_render_scale: Option<f32>,
        adaptive_active: bool,
        adaptive_reason: Option<String>,
        effective_fps_cap: Option<u32>,
        effective_render_scale: f32,
        gpu_vram_budget_mb: Option<u32>,
        profile_comparison: Option<wallpaper_protocol::ProfileComparisonResult>,
        automation_rules: Vec<wallpaper_core::AutomationRule>,
        active_automation_rule: Option<String>,
        layout_profiles: Vec<wallpaper_core::MonitorLayoutProfile>,
        active_topology_signature: String,
        transition: wallpaper_core::WallpaperTransition,
        transition_duration_ms: u32,
        accessibility: wallpaper_core::AccessibilitySettings,
        health_issues: Vec<wallpaper_protocol::WallpaperHealthIssue>,
        health_issue_count: usize,
        exported_setup_json: Option<String>,
        pending_import_preview: Option<wallpaper_core::ImportPreview>,
        setup_restore_notice: Option<String>,
        last_cleanup_notice: Option<String>,
        audio_visualizer_enabled: bool,
        auto_accent_sync: bool,
        active_accent_rgb: Option<[u8; 3]>,
        audio_bands: Vec<u8>,
        last_updated: Option<Instant>,
    }

    #[derive(Default, Clone, PartialEq)]
    struct ExtensionStatusSnapshot {
        registered: bool,
        crx_available: bool,
        crx_path: Option<String>,
        unpacked_available: bool,
        browsers: Vec<BrowserStatusEntry>,
        extension_id: String,
        version: String,
        fetched: bool,
    }

    #[derive(Default, Clone, PartialEq)]
    struct BrowserStatusEntry {
        name: String,
        installed: bool,
        registered: bool,
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Page {
        Overview,
        Library,
        Browse,
        Monitors,
        Widgets,
        Windhawk,
        Appearance,
        Extension,
        Settings,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub(crate) enum LibrarySubtab {
        #[default]
        Wallpapers,
        Playlists,
        SceneCreator,
        Health,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub(crate) enum FilterOrientation {
        #[default]
        All,
        Horizontal,
        Vertical,
    }

    enum DownloadMessage {
        Progress {
            status: String,
        },
        Complete {
            id: String,
            path: std::path::PathBuf,
            title: String,
        },
        Failed {
            id: String,
            error: String,
        },
    }

    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub(crate) enum UpdateUiState {
        #[default]
        Idle,
        Checking {
            manual: bool,
        },
        UpToDate,
        UpdateAvailable,
        Downloading,
        Installing,
        Error,
    }

    enum UpdateMessage {
        CheckSucceeded {
            manual: bool,
            result: wallpaper_core::updater::UpdateCheckResult,
        },
        CheckFailed {
            manual: bool,
            error: String,
        },
        DownloadReadyToInstall {
            installer_path: std::path::PathBuf,
        },
        DownloadFailed {
            error: String,
        },
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    enum ViewMode {
        #[default]
        Grid,
        List,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    enum ThumbnailScale {
        Small,
        #[default]
        Medium,
        Large,
    }

    fn format_duration(secs: f64) -> String {
        let total = secs.round() as u64;
        let m = total / 60;
        let s = total % 60;
        format!("{:02}:{:02}", m, s)
    }

    #[allow(dead_code)]
    fn format_file_size(bytes: u64) -> String {
        if bytes >= 1024 * 1024 * 1024 {
            format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
        } else if bytes >= 1024 * 1024 {
            format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
        } else if bytes >= 1024 {
            format!("{:.1} KB", bytes as f64 / 1024.0)
        } else {
            format!("{bytes} B")
        }
    }

    struct ThumbnailRequest {
        path: std::path::PathBuf,
        #[allow(dead_code)]
        frame_requested: u64,
    }

    struct DecodedThumbnail {
        path: std::path::PathBuf,
        image: egui::ColorImage,
        byte_size: usize,
    }

    enum ThumbnailDecodeResult {
        Ready(DecodedThumbnail),
        Failed(std::path::PathBuf),
    }

    struct CachedTexture {
        handle: egui::TextureHandle,
        byte_size: usize,
        last_accessed_frame: u64,
    }

    const MAX_TEXTURE_CACHE_BYTES: usize = 16 * 1024 * 1024; // 16 MB
    const TARGET_TEXTURE_CACHE_BYTES: usize = 12 * 1024 * 1024; // 12 MB low watermark

    pub(crate) fn compact_wallpaper_title(raw: &str, max_chars: usize) -> String {
        let collapsed: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        let trimmed = collapsed.trim();
        let cleaned = [" | ", " – Free ", " - Free "]
            .iter()
            .filter_map(|sep| trimmed.split(sep).next())
            .map(str::trim)
            .find(|prefix| prefix.chars().count() >= 8 && prefix.len() < trimmed.len())
            .unwrap_or(trimmed);
        if max_chars == 0 {
            return String::new();
        }
        let count = cleaned.chars().count();
        if count <= max_chars {
            cleaned.to_string()
        } else if max_chars == 1 {
            "…".to_string()
        } else {
            let mut out: String = cleaned.chars().take(max_chars - 1).collect();
            while out.ends_with(' ') {
                out.pop();
            }
            out.push('…');
            out
        }
    }

    pub(crate) fn compact_source_filename(source: &str, max_chars: usize) -> String {
        let file = std::path::Path::new(source)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(source);
        compact_wallpaper_title(file, max_chars)
    }

    struct ScreenshotRunner {
        out_dir: std::path::PathBuf,
        started_at: Instant,
        step_idx: usize,
        frames_on_step: u32,
        waiting_event: bool,
    }

    impl ScreenshotRunner {
        const STEPS: &'static [(Page, &'static str)] = &[
            (Page::Overview, "01_overview.png"),
            (Page::Library, "02_library.png"),
            (Page::Browse, "03_browse.png"),
            (Page::Monitors, "04_monitors.png"),
            (Page::Appearance, "05_appearance.png"),
            (Page::Settings, "06_settings.png"),
            (Page::Widgets, "07_widgets.png"),
        ];

        fn new(out_dir: std::path::PathBuf) -> Self {
            let _ = std::fs::create_dir_all(&out_dir);
            Self {
                out_dir,
                started_at: Instant::now(),
                step_idx: 0,
                frames_on_step: 0,
                waiting_event: false,
            }
        }
    }

    struct DesktopApp {
        snapshot: Arc<Mutex<Arc<Snapshot>>>,
        commands: mpsc::Sender<Command>,
        page: Page,
        theme: UiTheme,
        selected_monitor: Option<String>,
        selected_wallpaper: Option<WallpaperId>,
        selected_wallpapers: HashSet<WallpaperId>,
        volumes: HashMap<String, u32>,
        query: LibraryQuery,
        cached_filter_key: Option<(Option<Instant>, LibraryQuery, FilterOrientation)>,
        cached_filtered_indices: Vec<usize>,
        view_mode: ViewMode,
        thumb_scale: ThumbnailScale,
        notice: String,
        textures: HashMap<std::path::PathBuf, CachedTexture>,
        current_cache_bytes: usize,
        visible_thumbnails: HashSet<std::path::PathBuf>,
        in_flight_thumbnails: HashSet<std::path::PathBuf>,
        failed_thumbnails: HashSet<std::path::PathBuf>,
        thumb_req_tx: mpsc::SyncSender<ThumbnailRequest>,
        thumb_res_rx: mpsc::Receiver<ThumbnailDecodeResult>,
        frame_counter: u64,
        download_tx: mpsc::Sender<DownloadMessage>,
        download_rx: mpsc::Receiver<DownloadMessage>,
        pending_apply_source: Option<String>,
        pending_delete_wallpaper: Option<(WallpaperId, String)>,
        tray_rx: crate::tray::TrayReceiver,
        tray_icon: Option<crate::tray::TrayIcon>,
        last_tray_state: Option<(bool, bool, PerformanceProfile, bool, bool)>,
        quitting: bool,
        quit_after: Option<Instant>,
        window_visible: bool,
        visibility_flag: Arc<AtomicBool>,
        shutdown_flag: Arc<AtomicBool>,
        restore_icons_on_exit_flag: Arc<AtomicBool>,
        autostart_enabled: bool,
        autostart_delay_secs: u32,
        direct_url_input: String,
        pending_apply_download_id: Option<String>,
        auto_cycle_enabled: bool,
        auto_cycle_interval_secs: u64,
        auto_cycle_shuffle: bool,
        auto_cycle_index: usize,
        rotation_dirty_until: Option<Instant>,
        last_synced_snapshot_at: Option<Instant>,
        last_seen_cleanup_notice: Option<String>,
        master_volume: u32,
        master_muted: bool,
        pub(crate) active_playlist_id: Option<String>,
        pub(crate) active_playlist_index: usize,
        pub(crate) library_subtab: LibrarySubtab,
        pub(crate) new_playlist_name: String,
        pub(crate) new_playlist_interval_mins: u32,
        pub(crate) new_playlist_shuffle: bool,
        pub(crate) new_playlist_time_slot: wallpaper_core::ScheduleTimeSlot,
        pub(crate) filter_orientation: FilterOrientation,
        pub(crate) hotkey_next_char: String,
        pub(crate) hotkey_pause_char: String,
        pub(crate) hotkey_mute_char: String,
        pub(crate) hotkey_icons_char: String,
        pub(crate) hotkey_profile_char: String,
        pub(crate) org_tags_draft: String,
        pub(crate) org_collection_draft: String,
        pub(crate) org_editing_id: Option<WallpaperId>,
        pub(crate) bulk_tag_draft: String,
        pub(crate) bulk_collection_draft: String,
        pub(crate) scene_creator_spec: wallpaper_core::SceneCreatorSpec,
        pub(crate) audio_rules_editing_id: Option<WallpaperId>,
        pub(crate) audio_volume_draft: u32,
        pub(crate) audio_mute_draft: bool,
        pub(crate) audio_mute_battery_draft: bool,
        pub(crate) audio_mute_apps_draft: String,
        pub(crate) new_layout_profile_name: String,
        pub(crate) new_layout_profile_auto: bool,
        pub(crate) new_app_rule_process: String,
        pub(crate) browse_category: browse::BrowseCategory,
        pub(crate) browse_use_isolated: bool,
        pub(crate) compare_wallpaper_id: Option<WallpaperId>,
        pub(crate) compare_profile_a: PerformanceProfile,
        pub(crate) compare_profile_b: PerformanceProfile,
        pub(crate) compare_duration_secs: u64,
        pub(crate) compare_mode: wallpaper_protocol::ComparisonMode,
        pub(crate) compare_warmup_secs: u64,
        pub(crate) compare_repeats: u32,
        pub(crate) grading_editing_id: Option<WallpaperId>,
        pub(crate) grade_brightness: i32,
        pub(crate) grade_contrast: i32,
        pub(crate) grade_saturation: i32,
        pub(crate) grade_gamma: i32,
        pub(crate) trim_a_text: String,
        pub(crate) trim_b_text: String,
        auto_accent_base_theme: Option<UiTheme>,
        last_auto_accent_rgb: Option<[u8; 3]>,
        screenshot_runner: Option<ScreenshotRunner>,
        pub(crate) update_status: UpdateUiState,
        update_tx: mpsc::Sender<UpdateMessage>,
        update_rx: mpsc::Receiver<UpdateMessage>,
        pub(crate) update_checking: bool,
        pub(crate) update_downloading: bool,
        pub(crate) update_error: Option<String>,
        pub(crate) i18n: wallpaper_core::Translator,
        pub(crate) update_result: Option<wallpaper_core::updater::UpdateCheckResult>,
        /// Open/closed state of the collapsible Settings groups.
        ///
        /// Shared via `Rc` so the collapsible renderer can read and update the
        /// state without holding a borrow of the whole app.
        pub(crate) settings_sections:
            std::rc::Rc<std::cell::RefCell<std::collections::HashMap<String, bool>>>,
        /// Currently selected Settings group (empty = show every group).
        pub(crate) settings_filter: String,
        /// Free-text filter applied to Settings group titles.
        pub(crate) settings_search: String,
        /// Active category filter on the Widgets page (empty = show every category).
        pub(crate) widgets_filter: String,
        /// Tracks the last `notice` string turned into a floating toast.
        last_notice_seen: String,
        /// Active floating toast `(message, status, shown_at)`.
        toast: Option<(String, ui_kit::Status, Instant)>,
    }

    impl DesktopApp {
        #[allow(clippy::too_many_arguments)]
        fn new(
            snapshot: Arc<Mutex<Arc<Snapshot>>>,
            commands: mpsc::Sender<Command>,
            tray_rx: crate::tray::TrayReceiver,
            tray_icon: Option<crate::tray::TrayIcon>,
            theme: UiTheme,
            prefs: UiPrefs,
            visibility_flag: Arc<AtomicBool>,
            shutdown_flag: Arc<AtomicBool>,
            restore_icons_on_exit_flag: Arc<AtomicBool>,
            capture_screenshots: Option<std::path::PathBuf>,
        ) -> Self {
            let (download_tx, download_rx) = mpsc::channel();
            let (update_tx, update_rx) = mpsc::channel();

            // A single decoder limits peak CPU and memory while browsing large libraries.
            let (thumb_req_tx, thumb_req_rx) = mpsc::sync_channel::<ThumbnailRequest>(32);
            let (thumb_res_tx, thumb_res_rx) = mpsc::channel::<ThumbnailDecodeResult>();
            let thumb_req_rx = Arc::new(Mutex::new(thumb_req_rx));

            for i in 0..1 {
                let req_rx = thumb_req_rx.clone();
                let res_tx = thumb_res_tx.clone();
                std::thread::Builder::new()
                    .name(format!("thumbnail-worker-{i}"))
                    .spawn(move || {
                        loop {
                            let req = {
                                let rx = match req_rx.lock() {
                                    Ok(guard) => guard,
                                    Err(_) => break,
                                };
                                match rx.recv() {
                                    Ok(r) => r,
                                    Err(_) => break, // Channel closed
                                }
                            };

                            let decoded = std::fs::read(&req.path)
                                .ok()
                                .and_then(|bytes| image::load_from_memory(&bytes).ok());

                            if let Some(img) = decoded {
                                // Downsample large preview images to max 320x240 to conserve GPU memory
                                let thumb = if img.width() > 320 || img.height() > 240 {
                                    img.thumbnail(320, 240)
                                } else {
                                    img
                                };
                                let rgba = thumb.to_rgba8();
                                let size = [rgba.width() as usize, rgba.height() as usize];
                                let byte_size = size[0] * size[1] * 4;
                                let pixels = rgba.into_raw();
                                let color_image =
                                    egui::ColorImage::from_rgba_unmultiplied(size, &pixels);
                                let _ =
                                    res_tx.send(ThumbnailDecodeResult::Ready(DecodedThumbnail {
                                        path: req.path,
                                        image: color_image,
                                        byte_size,
                                    }));
                            } else {
                                let _ = res_tx.send(ThumbnailDecodeResult::Failed(req.path));
                            }
                        }
                    })
                    .expect("failed to spawn thumbnail worker thread");
            }

            // Remove the registry entries and browser policies that earlier versions
            // wrote without asking. The extension is now installed only by the user.
            #[cfg(windows)]
            std::thread::Builder::new()
                .name("ext-cleanup".into())
                .spawn(|| {
                    std::thread::sleep(Duration::from_secs(4));
                    wallpaper_windows::unregister_browser_extension();
                })
                .ok();

            #[cfg(windows)]
            if !visibility_flag.load(Ordering::Relaxed) {
                wallpaper_windows::trim_process_working_set();
            }

            let mut app = Self {
                snapshot,
                commands,
                page: Page::Library,
                theme,
                selected_monitor: None,
                selected_wallpaper: None,
                selected_wallpapers: HashSet::new(),
                volumes: HashMap::new(),
                query: LibraryQuery::default(),
                cached_filter_key: None,
                cached_filtered_indices: Vec::new(),
                view_mode: if prefs.view_mode_list {
                    ViewMode::List
                } else {
                    ViewMode::Grid
                },
                thumb_scale: match prefs.thumb_scale {
                    0 => ThumbnailScale::Small,
                    2 => ThumbnailScale::Large,
                    _ => ThumbnailScale::Medium,
                },
                notice: String::new(),
                textures: HashMap::new(),
                current_cache_bytes: 0,
                visible_thumbnails: HashSet::new(),
                in_flight_thumbnails: HashSet::new(),
                failed_thumbnails: HashSet::new(),
                thumb_req_tx,
                thumb_res_rx,
                frame_counter: 0,
                download_tx,
                download_rx,
                pending_apply_source: None,
                pending_delete_wallpaper: None,
                tray_rx,
                tray_icon,
                last_tray_state: None,
                quitting: false,
                quit_after: None,
                window_visible: visibility_flag.load(Ordering::Relaxed),
                visibility_flag,
                shutdown_flag,
                restore_icons_on_exit_flag,
                #[cfg(windows)]
                autostart_enabled: wallpaper_windows::is_autostart_enabled(),
                #[cfg(not(windows))]
                autostart_enabled: false,
                #[cfg(windows)]
                autostart_delay_secs: wallpaper_windows::get_autostart_delay_secs(),
                #[cfg(not(windows))]
                autostart_delay_secs: 0,
                direct_url_input: String::new(),
                pending_apply_download_id: None,
                auto_cycle_enabled: false,
                auto_cycle_interval_secs: 900,
                auto_cycle_shuffle: true,
                auto_cycle_index: 0,
                rotation_dirty_until: None,
                last_synced_snapshot_at: None,
                last_seen_cleanup_notice: None,
                master_volume: prefs.master_volume,
                master_muted: prefs.master_muted,
                active_playlist_id: None,
                active_playlist_index: 0,
                library_subtab: LibrarySubtab::Wallpapers,
                new_playlist_name: "My Playlist".into(),
                new_playlist_interval_mins: 30,
                new_playlist_shuffle: false,
                new_playlist_time_slot: wallpaper_core::ScheduleTimeSlot::AllDay,
                filter_orientation: FilterOrientation::All,
                hotkey_next_char: prefs.hotkey_next_char,
                hotkey_pause_char: prefs.hotkey_pause_char,
                hotkey_mute_char: prefs.hotkey_mute_char,
                hotkey_icons_char: prefs.hotkey_icons_char,
                hotkey_profile_char: prefs.hotkey_profile_char,
                org_tags_draft: String::new(),
                org_collection_draft: String::new(),
                org_editing_id: None,
                bulk_tag_draft: String::new(),
                bulk_collection_draft: String::new(),
                scene_creator_spec: wallpaper_core::SceneCreatorSpec::default(),
                audio_rules_editing_id: None,
                audio_volume_draft: 100,
                audio_mute_draft: true,
                audio_mute_battery_draft: false,
                audio_mute_apps_draft: String::new(),
                new_layout_profile_name: "Desk Setup".into(),
                new_layout_profile_auto: true,
                new_app_rule_process: String::new(),
                browse_category: browse::BrowseCategory::All,
                browse_use_isolated: false,
                compare_wallpaper_id: None,
                compare_profile_a: PerformanceProfile::Eco,
                compare_profile_b: PerformanceProfile::Performance,
                compare_duration_secs: 5,
                compare_mode: wallpaper_protocol::ComparisonMode::RenderQuality,
                compare_warmup_secs: 1,
                compare_repeats: 2,
                grading_editing_id: None,
                grade_brightness: 0,
                grade_contrast: 0,
                grade_saturation: 0,
                grade_gamma: 0,
                trim_a_text: String::new(),
                trim_b_text: String::new(),
                auto_accent_base_theme: None,
                last_auto_accent_rgb: None,
                screenshot_runner: capture_screenshots.map(ScreenshotRunner::new),
                update_status: UpdateUiState::Idle,
                update_tx,
                update_rx,
                update_checking: false,
                update_downloading: false,
                update_error: None,
                update_result: None,
                i18n: wallpaper_core::Translator::new(
                    &prefs.language,
                    wallpaper_core::Translator::default_search_dirs(),
                ),
                settings_sections: std::rc::Rc::new(std::cell::RefCell::new(
                    std::collections::HashMap::new(),
                )),
                settings_filter: String::new(),
                settings_search: String::new(),
                widgets_filter: String::new(),
                last_notice_seen: String::new(),
                toast: None,
            };
            app.start_update_check(false);
            app
        }

        pub(crate) fn start_update_check(&mut self, manual: bool) {
            if self.update_checking || self.update_downloading {
                return;
            }
            self.update_checking = true;
            self.update_status = UpdateUiState::Checking { manual };
            if manual {
                self.update_error = None;
                self.notice = "Checking for updates…".into();
            }
            let tx = self.update_tx.clone();
            std::thread::Builder::new()
                .name("update-check".into())
                .spawn(move || {
                    match wallpaper_core::updater::check_github_release(
                        wallpaper_core::updater::DEFAULT_GITHUB_REPO,
                        env!("CARGO_PKG_VERSION"),
                    ) {
                        Ok(result) => {
                            let _ = tx.send(UpdateMessage::CheckSucceeded { manual, result });
                        }
                        Err(error) => {
                            let _ = tx.send(UpdateMessage::CheckFailed { manual, error });
                        }
                    }
                })
                .ok();
        }

        pub(crate) fn start_update_download_and_install(&mut self, asset_url: String) {
            if self.update_downloading {
                return;
            }
            if !wallpaper_core::updater::in_app_updates_enabled() {
                wallpaper_windows::open_web_url(wallpaper_core::updater::RELEASES_PAGE_URL);
                self.notice = "Opened the release page to download the update.".into();
                return;
            }
            if !wallpaper_core::updater::is_allowed_update_url(&asset_url) {
                self.update_status = UpdateUiState::Error;
                self.update_error = Some("Refusing update download from disallowed URL.".into());
                return;
            }
            self.update_downloading = true;
            self.update_error = None;
            self.update_status = UpdateUiState::Downloading;
            self.notice = "Downloading update installer…".into();
            let tx = self.update_tx.clone();
            std::thread::Builder::new()
                .name("update-download".into())
                .spawn(move || {
                    let dest_path = std::env::temp_dir()
                        .join(format!(
                            "RustWallpaper-Update-{}",
                            uuid::Uuid::new_v4().simple()
                        ))
                        .join("RustWallpaper-Setup.exe");
                    match wallpaper_core::updater::download_update_asset(&asset_url, &dest_path) {
                        Ok(_) => {
                            let _ = tx.send(UpdateMessage::DownloadReadyToInstall {
                                installer_path: dest_path,
                            });
                        }
                        Err(error) => {
                            let _ = tx.send(UpdateMessage::DownloadFailed { error });
                        }
                    }
                })
                .ok();
        }

        fn tick_screenshot_runner(&mut self, ctx: &egui::Context, snapshot: &Snapshot) {
            let Some(ref mut runner) = self.screenshot_runner else {
                return;
            };
            ctx.request_repaint_after(Duration::from_millis(33));

            if runner.step_idx >= ScreenshotRunner::STEPS.len() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }

            let ready = (snapshot.connected && !snapshot.wallpapers.is_empty())
                || runner.started_at.elapsed() >= Duration::from_secs(6);
            if !ready {
                return;
            }

            let (target_page, filename) = ScreenshotRunner::STEPS[runner.step_idx];
            if self.page != target_page {
                self.page = target_page;
                runner.frames_on_step = 0;
                runner.waiting_event = false;
                return;
            }

            if runner.waiting_event {
                let captured = ctx.input(|i| {
                    i.raw.events.iter().find_map(|ev| {
                        if let egui::Event::Screenshot { image, .. } = ev {
                            Some(image.clone())
                        } else {
                            None
                        }
                    })
                });
                if let Some(color_img) = captured {
                    let [w, h] = color_img.size;
                    let rgba: Vec<u8> =
                        color_img.pixels.iter().flat_map(|c| c.to_array()).collect();
                    if let Some(buf) = image::RgbaImage::from_raw(w as u32, h as u32, rgba) {
                        let out_path = runner.out_dir.join(filename);
                        let _ = buf.save_with_format(&out_path, image::ImageFormat::Png);
                    }
                    runner.waiting_event = false;
                    runner.frames_on_step = 0;
                    runner.step_idx += 1;
                    if runner.step_idx < ScreenshotRunner::STEPS.len() {
                        self.page = ScreenshotRunner::STEPS[runner.step_idx].0;
                    } else {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
                return;
            }

            runner.frames_on_step += 1;
            if runner.frames_on_step >= 25 {
                runner.waiting_event = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
            }
        }

        pub(crate) fn filtered_wallpaper_indices(&mut self, snapshot: &Snapshot) -> &[usize] {
            let needs_rebuild = match &self.cached_filter_key {
                Some((ts, q, orient)) => {
                    *ts != snapshot.last_updated
                        || *q != self.query
                        || *orient != self.filter_orientation
                }
                None => true,
            };
            if needs_rebuild {
                let mut matched = self.query.apply(&snapshot.wallpapers);
                matched.retain(|wp| match self.filter_orientation {
                    FilterOrientation::All => true,
                    FilterOrientation::Horizontal => wp.is_effective_horizontal(),
                    FilterOrientation::Vertical => wp.is_effective_vertical(),
                });
                let mut indices = Vec::with_capacity(matched.len());
                for wp in matched {
                    if let Some(pos) = snapshot.wallpapers.iter().position(|w| w.id == wp.id) {
                        indices.push(pos);
                    }
                }
                self.cached_filtered_indices = indices;
                self.cached_filter_key = Some((
                    snapshot.last_updated,
                    self.query.clone(),
                    self.filter_orientation,
                ));
            }
            &self.cached_filtered_indices
        }

        pub(crate) fn save_prefs(&self) {
            let prefs = UiPrefs {
                hotkey_next_char: self.hotkey_next_char.clone(),
                hotkey_pause_char: self.hotkey_pause_char.clone(),
                hotkey_mute_char: self.hotkey_mute_char.clone(),
                hotkey_icons_char: self.hotkey_icons_char.clone(),
                hotkey_profile_char: self.hotkey_profile_char.clone(),
                language: self.i18n.current_code().to_string(),
                view_mode_list: self.view_mode == ViewMode::List,
                thumb_scale: match self.thumb_scale {
                    ThumbnailScale::Small => 0,
                    ThumbnailScale::Medium => 1,
                    ThumbnailScale::Large => 2,
                },
                master_volume: self.master_volume,
                master_muted: self.master_muted,
            };
            prefs.save();
        }

        fn cycle_next_wallpaper(&mut self, snapshot: &Snapshot) {
            let ready_wallpapers: Vec<_> = snapshot
                .wallpapers
                .iter()
                .filter(|w| w.metadata.is_ready())
                .collect();
            if ready_wallpapers.is_empty() {
                self.notice = "No ready wallpapers in library to rotate.".into();
                return;
            }

            let next_wp = if self.auto_cycle_shuffle {
                let nanos = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos() as usize;
                let idx = (nanos ^ (self.frame_counter as usize)) % ready_wallpapers.len();
                ready_wallpapers[idx]
            } else {
                self.auto_cycle_index = (self.auto_cycle_index + 1) % ready_wallpapers.len();
                ready_wallpapers[self.auto_cycle_index]
            };

            let title = next_wp.title().to_string();
            self.selected_wallpaper = Some(next_wp.id);
            self.send(
                Command::ApplyWallpaper {
                    wallpaper_id: next_wp.id,
                    monitor: self.selected_monitor.clone(),
                },
                &format!("Rotated to wallpaper: '{title}'"),
            );
        }

        pub(crate) fn cycle_playlist_wallpaper(&mut self, snapshot: &Snapshot) {
            // Check if there is a playlist explicitly scheduled for the current hour
            let scheduled_pl = snapshot.playlists.iter().find(|p| {
                p.time_slot != wallpaper_core::ScheduleTimeSlot::AllDay
                    && p.time_slot.is_active_now()
            });

            let playlist = if let Some(scheduled) = scheduled_pl {
                self.active_playlist_id = Some(scheduled.id.clone());
                scheduled.clone()
            } else {
                match self
                    .active_playlist_id
                    .as_ref()
                    .and_then(|id| snapshot.playlists.iter().find(|p| &p.id == id))
                {
                    Some(p) => p.clone(),
                    None => {
                        self.active_playlist_id = None;
                        return;
                    }
                }
            };

            if playlist.wallpaper_ids.is_empty() {
                self.notice = format!("Playlist '{}' has no wallpapers.", playlist.name);
                return;
            }

            let next_wp_id = if playlist.shuffle {
                let nanos = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos() as usize;
                let idx = (nanos ^ (self.frame_counter as usize)) % playlist.wallpaper_ids.len();
                playlist.wallpaper_ids[idx]
            } else {
                self.active_playlist_index =
                    (self.active_playlist_index + 1) % playlist.wallpaper_ids.len();
                playlist.wallpaper_ids[self.active_playlist_index]
            };

            let title = snapshot
                .wallpapers
                .iter()
                .find(|w| w.id == next_wp_id)
                .map(|w| w.title().to_string())
                .unwrap_or_else(|| "wallpaper".to_string());

            self.selected_wallpaper = Some(next_wp_id);
            self.send(
                Command::ApplyWallpaper {
                    wallpaper_id: next_wp_id,
                    monitor: self.selected_monitor.clone(),
                },
                &format!("Playlist '{}' switched to: '{title}'", playlist.name),
            );
        }

        fn draw_brand_mark(ui: &mut egui::Ui, accent: egui::Color32, dark: bool) -> egui::Response {
            let size = egui::vec2(22.0, 22.0);
            let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
            let p = ui.painter();
            let c = rect.center();
            let r = 8.0;
            let pts = vec![
                egui::pos2(c.x, c.y - r),
                egui::pos2(c.x + r, c.y),
                egui::pos2(c.x, c.y + r),
                egui::pos2(c.x - r, c.y),
            ];
            p.add(egui::Shape::convex_polygon(pts, accent, egui::Stroke::NONE));
            let inner = 3.5;
            let inner_pts = vec![
                egui::pos2(c.x, c.y - inner),
                egui::pos2(c.x + inner, c.y),
                egui::pos2(c.x, c.y + inner),
                egui::pos2(c.x - inner, c.y),
            ];
            p.add(egui::Shape::convex_polygon(
                inner_pts,
                if dark {
                    egui::Color32::from_rgb(10, 11, 14)
                } else {
                    egui::Color32::from_rgb(236, 241, 247)
                },
                egui::Stroke::NONE,
            ));
            resp
        }

        /// Renders one navigation pill with clean spacing between icon and label.
        fn nav_tab_with_icon(
            &self,
            ui: &mut egui::Ui,
            page: Page,
            label: &str,
            icon: Option<icons::Icon>,
            shortcut_hint: &str,
        ) -> bool {
            let active = self.page == page;
            let accent = accent_color(&self.theme);
            let icon_color = if active {
                accent
            } else {
                secondary_text(&self.theme)
            };
            let text_color = if active {
                primary_text(&self.theme)
            } else {
                secondary_text(&self.theme)
            };

            let font_id = egui::FontId::proportional(12.5);
            let galley = ui
                .painter()
                .layout_no_wrap(label.to_string(), font_id, text_color);
            let icon_slot = if icon.is_some() { 15.0 + 6.0 } else { 0.0 };
            let pad_x = 11.0;
            let size = egui::vec2(pad_x * 2.0 + icon_slot + galley.size().x, 30.0);
            let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
            let resp = resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(format!("{label} ({shortcut_hint})"));
            let painter = ui.painter();
            let fill = if active {
                soft_accent(&self.theme)
            } else if resp.hovered() {
                egui::Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 18)
            } else {
                egui::Color32::TRANSPARENT
            };
            painter.rect_filled(rect, egui::Rounding::same(8.0), fill);
            if active {
                painter.rect_stroke(
                    rect,
                    egui::Rounding::same(8.0),
                    egui::Stroke::new(1.0_f32, accent),
                );
            }
            let mut x = rect.left() + pad_x;
            if let Some(icon) = icon {
                let icon_rect = egui::Rect::from_min_size(
                    egui::pos2(x, rect.center().y - 7.5),
                    egui::vec2(15.0, 15.0),
                );
                icons::paint_icon(painter, icon_rect, icon, icon_color);
                x += 15.0 + 6.0;
            }
            let text_pos = egui::pos2(x, rect.center().y - galley.size().y * 0.5);
            painter.galley(text_pos, galley.clone(), text_color);
            // Subtle faux-bold pass on the active tab label.
            if active {
                painter.galley(
                    egui::pos2(text_pos.x + 0.35, text_pos.y),
                    galley,
                    text_color,
                );
            }
            resp.clicked()
        }

        /// Renders all primary navigation tabs horizontally; used inside `horizontal` or `horizontal_wrapped`.
        fn render_nav_tabs(&mut self, ui: &mut egui::Ui) {
            let tabs = [
                (
                    Page::Overview,
                    self.i18n.t("nav.overview"),
                    icons::Icon::Grid,
                    "Ctrl+1",
                ),
                (
                    Page::Library,
                    self.i18n.t("nav.library"),
                    icons::Icon::Layers,
                    "Ctrl+2",
                ),
                (
                    Page::Browse,
                    self.i18n.t("nav.browse"),
                    icons::Icon::Globe,
                    "Ctrl+3",
                ),
                (
                    Page::Monitors,
                    self.i18n.t("nav.monitors"),
                    icons::Icon::Monitor,
                    "Ctrl+4",
                ),
                (
                    Page::Widgets,
                    self.i18n.t("nav.widgets"),
                    icons::Icon::Window,
                    "Ctrl+5",
                ),
                (Page::Windhawk, "Windhawk", icons::Icon::Puzzle, "Ctrl+9"),
                (
                    Page::Extension,
                    self.i18n.t("nav.extension"),
                    icons::Icon::Puzzle,
                    "Ctrl+6",
                ),
                (
                    Page::Appearance,
                    self.i18n.t("nav.appearance"),
                    icons::Icon::Palette,
                    "Ctrl+7",
                ),
                (
                    Page::Settings,
                    self.i18n.t("nav.settings"),
                    icons::Icon::Settings,
                    "Ctrl+8",
                ),
            ];
            for (page, label, icon, shortcut) in tabs {
                if self.nav_tab_with_icon(ui, page, label, Some(icon), shortcut) {
                    self.page = page;
                }
            }
        }

        /// Top-bar action rendered with reserved space for a vector icon + label.
        fn topbar_action(
            &self,
            ui: &mut egui::Ui,
            icon: icons::Icon,
            label: &str,
            tooltip: &str,
            active: bool,
        ) -> egui::Response {
            let accent = accent_color(&self.theme);
            let color = if active {
                accent
            } else {
                primary_text(&self.theme)
            };
            let font_id = egui::FontId::proportional(11.5);
            let galley = ui
                .painter()
                .layout_no_wrap(label.to_string(), font_id, color);
            let pad_x = 9.0;
            let icon_w = 13.0;
            let gap = 5.0;
            let size = egui::vec2(pad_x * 2.0 + icon_w + gap + galley.size().x, 28.0);
            let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            let fill = if active {
                soft_accent(&self.theme)
            } else if resp.hovered() {
                egui::Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 18)
            } else {
                egui::Color32::TRANSPARENT
            };
            let stroke_color = if active || resp.hovered() {
                accent
            } else {
                chip_stroke(&self.theme, false)
            };
            let painter = ui.painter();
            painter.rect_filled(rect, egui::Rounding::same(7.0), fill);
            painter.rect_stroke(
                rect,
                egui::Rounding::same(7.0),
                egui::Stroke::new(1.0_f32, stroke_color),
            );
            let icon_rect = egui::Rect::from_min_size(
                egui::pos2(rect.left() + pad_x, rect.center().y - icon_w * 0.5),
                egui::vec2(icon_w, icon_w),
            );
            icons::paint_icon(painter, icon_rect, icon, color);
            painter.galley(
                egui::pos2(
                    rect.left() + pad_x + icon_w + gap,
                    rect.center().y - galley.size().y * 0.5,
                ),
                galley,
                color,
            );
            resp.on_hover_text(tooltip)
        }

        /// Renders right-aligned top bar actions (Tray, Boot, Icons, Status, Update, Import, Search).
        #[allow(clippy::too_many_arguments)]
        fn render_topbar_actions(
            &mut self,
            ui: &mut egui::Ui,
            ctx: &egui::Context,
            snapshot: &Snapshot,
            playing_count: usize,
            search_id: egui::Id,
            accent: egui::Color32,
            dark: bool,
            search_width: f32,
        ) {
            // Minimize to Tray
            if self
                .topbar_action(
                    ui,
                    icons::Icon::ArrowDown,
                    self.i18n.t("topbar.tray"),
                    "Minimize to Windows system tray",
                    false,
                )
                .clicked()
            {
                self.window_visible = false;
                self.visibility_flag.store(false, Ordering::SeqCst);
                self.textures.clear();
                self.current_cache_bytes = 0;
                self.visible_thumbnails.clear();
                self.cached_filtered_indices.clear();
                self.cached_filter_key = None;
                widgets::clear_icon_pack_preview_textures();
                #[cfg(windows)]
                {
                    wallpaper_windows::clear_icon_cache();
                    wallpaper_windows::trim_process_working_set();
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            }

            // Quick Toggle: Start on Boot
            let boot_lbl = if self.autostart_enabled {
                "Boot: On"
            } else {
                "Boot: Off"
            };
            if self
                .topbar_action(
                    ui,
                    icons::Icon::Power,
                    boot_lbl,
                    "Toggle Start on Windows Boot (--tray)",
                    self.autostart_enabled,
                )
                .clicked()
            {
                let next = !self.autostart_enabled;
                self.autostart_enabled = next;
                #[cfg(windows)]
                {
                    let _ = wallpaper_windows::set_autostart_with_options(
                        next,
                        self.autostart_delay_secs,
                    );
                }
                self.notice = if next {
                    "Start on Windows Boot enabled.".into()
                } else {
                    "Start on Windows Boot disabled.".into()
                };
            }

            // Quick Toggle: Hide/Show Desktop Icons
            let icons_lbl = if snapshot.desktop_icons_hidden {
                self.i18n.t("topbar.show_icons")
            } else {
                self.i18n.t("topbar.hide_icons")
            };
            if self
                .topbar_action(
                    ui,
                    icons::Icon::Monitor,
                    icons_lbl,
                    "Toggle Windows Desktop Icons (Alt+H)",
                    snapshot.desktop_icons_hidden,
                )
                .clicked()
            {
                let next = !snapshot.desktop_icons_hidden;
                self.send(
                    Command::SetDesktopIconsHidden { hidden: next },
                    if next {
                        "Hiding desktop icons…"
                    } else {
                        "Showing desktop icons…"
                    },
                );
            }

            // Live Status Pill
            let (status_kind, status_text) = if snapshot.connected {
                if playing_count > 0 {
                    (ui_kit::Status::Ok, format!("{playing_count} Active"))
                } else {
                    (ui_kit::Status::Warn, "Paused".to_string())
                }
            } else {
                (ui_kit::Status::Error, "Offline".to_string())
            };
            ui_kit::status_pill(ui, status_kind, &status_text, &self.theme);

            // One-click Software Update Pill
            if let Some((version, setup_url)) = self
                .update_result
                .as_ref()
                .filter(|r| r.update_available)
                .map(|r| (r.latest.version.clone(), r.latest.setup_asset_url.clone()))
            {
                let is_installing = self.update_status == UpdateUiState::Installing;
                let busy = self.update_downloading || is_installing;
                let pill_label = if self.update_downloading {
                    "Downloading update…".to_string()
                } else if is_installing {
                    "Installing update…".to_string()
                } else if setup_url.is_some() {
                    format!("Update to v{version}")
                } else {
                    format!("Update v{version} available")
                };
                let hover = if setup_url.is_some() {
                    "Click to download and install this update automatically"
                } else {
                    "Open Settings to view and install this update"
                };
                if ui
                    .add_enabled(
                        !busy,
                        egui::Button::new(
                            egui::RichText::new(pill_label)
                                .size(11.5)
                                .strong()
                                .color(accent),
                        )
                        .fill(soft_accent(&self.theme))
                        .stroke(egui::Stroke::new(1.0_f32, accent))
                        .rounding(egui::Rounding::same(14.0))
                        .min_size(egui::vec2(0.0, 26.0)),
                    )
                    .on_hover_text(hover)
                    .clicked()
                {
                    if let Some(asset_url) = setup_url {
                        self.start_update_download_and_install(asset_url);
                    } else {
                        self.page = Page::Settings;
                    }
                }
            }

            // + Import button (custom layout so the upload icon never overlaps text)
            let import_resp = {
                let enabled = snapshot.connected;
                let lbl = self.i18n.t("topbar.import");
                let lbl = lbl.trim_start_matches('+').trim();
                let fg = if enabled {
                    accent
                } else {
                    secondary_text(&self.theme)
                };
                let font_id = egui::FontId::proportional(12.0);
                let galley = ui.painter().layout_no_wrap(lbl.to_string(), font_id, fg);
                let pad_x = 10.0;
                let icon_w = 13.0;
                let gap = 5.0;
                let size = egui::vec2(pad_x * 2.0 + icon_w + gap + galley.size().x, 28.0);
                let sense = if enabled {
                    egui::Sense::click()
                } else {
                    egui::Sense::hover()
                };
                let (rect, mut resp) = ui.allocate_exact_size(size, sense);
                if enabled {
                    resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                }
                let alpha = if !enabled {
                    12
                } else if resp.hovered() {
                    46
                } else {
                    28
                };
                let painter = ui.painter();
                painter.rect_filled(
                    rect,
                    egui::Rounding::same(7.0),
                    egui::Color32::from_rgba_unmultiplied(
                        accent.r(),
                        accent.g(),
                        accent.b(),
                        alpha,
                    ),
                );
                painter.rect_stroke(
                    rect,
                    egui::Rounding::same(7.0),
                    egui::Stroke::new(
                        1.0_f32,
                        if enabled {
                            accent
                        } else {
                            chip_stroke(&self.theme, false)
                        },
                    ),
                );
                let icon_rect = egui::Rect::from_min_size(
                    egui::pos2(rect.left() + pad_x, rect.center().y - icon_w * 0.5),
                    egui::vec2(icon_w, icon_w),
                );
                icons::paint_icon(painter, icon_rect, icons::Icon::ArrowUp, fg);
                painter.galley(
                    egui::pos2(
                        rect.left() + pad_x + icon_w + gap,
                        rect.center().y - galley.size().y * 0.5,
                    ),
                    galley,
                    fg,
                );
                resp
            };
            if import_resp
                .on_hover_text("Import local video, image, or HTML5 wallpapers")
                .clicked()
            {
                if let Some(paths) = rfd::FileDialog::new()
                    .add_filter(
                        "Media, Web & ZIP Wallpapers",
                        &[
                            "mp4", "webm", "mkv", "mov", "gif", "jpg", "jpeg", "png", "webp",
                            "bmp", "html", "htm", "zip",
                        ],
                    )
                    .pick_files()
                {
                    let count = paths.len();
                    if count == 1 {
                        let path_str = paths[0].display().to_string();
                        let _ = self
                            .commands
                            .send(Command::PreviewImport { path: path_str });
                        self.notice = "Inspecting wallpaper before import…".into();
                        self.page = Page::Library;
                    } else if count > 1 {
                        for p in paths {
                            let path_str = p.display().to_string();
                            let _ = self.commands.send(Command::ImportWallpaper {
                                path: path_str,
                                title: None,
                                replace_existing: false,
                            });
                        }
                        self.notice = format!("Queued {count} wallpapers for import…");
                        self.page = Page::Library;
                    }
                }
            }

            // Command Search / URL Bar (Ctrl+K) — forced LTR inside RTL top bar.
            egui::Frame::none()
                .fill(if dark {
                    egui::Color32::from_rgb(18, 20, 28)
                } else {
                    egui::Color32::from_rgb(226, 233, 242)
                })
                .stroke(egui::Stroke::new(1.0_f32, chip_stroke(&self.theme, false)))
                .rounding(egui::Rounding::same(8.0))
                .inner_margin(egui::Margin::symmetric(10.0, 4.0))
                .show(ui, |ui| {
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        icons::draw_icon(
                            ui,
                            icons::Icon::Search,
                            13.0,
                            secondary_text(&self.theme),
                        );
                        ui.add_space(4.0);
                        let input_w = (ui.available_width() - 56.0).max(search_width.min(180.0));
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut self.query.search)
                                .id(search_id)
                                .frame(false)
                                .desired_width(input_w)
                                .hint_text("Search library or paste URL…"),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui_kit::badge(ui, "Ctrl+K", &self.theme);
                        });
                        if resp.changed()
                            && !self.query.search.trim().is_empty()
                            && !self.query.search.trim().starts_with("http://")
                            && !self.query.search.trim().starts_with("https://")
                        {
                            self.page = Page::Library;
                        }
                        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            let trimmed = self.query.search.trim().to_string();
                            if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
                                self.direct_url_input = trimmed;
                                self.query.search.clear();
                                self.page = Page::Library;
                                self.start_direct_url_download(true);
                            } else if !trimmed.is_empty() {
                                self.page = Page::Library;
                            }
                        }
                    });
                });
        }

        fn send(&mut self, command: Command, message: &str) {
            match self.commands.send(command) {
                Ok(()) => self.notice = message.into(),
                Err(error) => self.notice = format!("Could not queue command: {error}"),
            }
        }

        fn prune_texture_cache(&mut self) {
            if self.current_cache_bytes > MAX_TEXTURE_CACHE_BYTES || self.textures.len() > 300 {
                let mut entries: Vec<(std::path::PathBuf, u64, usize)> = self
                    .textures
                    .iter()
                    .map(|(p, c)| (p.clone(), c.last_accessed_frame, c.byte_size))
                    .collect();
                // Oldest accessed first
                entries.sort_by_key(|(_, frame, _)| *frame);

                for (path, _, byte_size) in entries {
                    if self.current_cache_bytes <= TARGET_TEXTURE_CACHE_BYTES
                        && self.textures.len() <= 150
                    {
                        break;
                    }
                    if !self.visible_thumbnails.contains(&path)
                        && self.textures.remove(&path).is_some()
                    {
                        self.current_cache_bytes =
                            self.current_cache_bytes.saturating_sub(byte_size);
                    }
                }
            }
        }

        fn get_or_load_texture(&mut self, path: &std::path::Path) -> Option<egui::TextureId> {
            self.visible_thumbnails.insert(path.to_path_buf());

            if let Some(cached) = self.textures.get_mut(path) {
                cached.last_accessed_frame = self.frame_counter;
                return Some(cached.handle.id());
            }

            if !self.in_flight_thumbnails.contains(path)
                && !self.failed_thumbnails.contains(path)
                && self.in_flight_thumbnails.len() < 8
                && path.is_file()
                && self
                    .thumb_req_tx
                    .try_send(ThumbnailRequest {
                        path: path.to_path_buf(),
                        frame_requested: self.frame_counter,
                    })
                    .is_ok()
            {
                self.in_flight_thumbnails.insert(path.to_path_buf());
            }

            None
        }

        pub(super) fn start_direct_url_download(&mut self, auto_apply: bool) {
            let raw_url = self.direct_url_input.trim().to_string();
            if raw_url.is_empty() {
                return;
            }
            if !raw_url.starts_with("http://") && !raw_url.starts_with("https://") {
                self.notice = "Error: URL must start with http:// or https://".to_string();
                return;
            }

            let url = raw_url;
            let id = format!("url-{}", uuid::Uuid::new_v4());

            if auto_apply {
                self.pending_apply_download_id = Some(id.clone());
            }

            self.notice = "Connecting & resolving media…".into();
            let tx = self.download_tx.clone();
            let id_clone = id.clone();
            let cancelled = Arc::new(AtomicBool::new(false));

            std::thread::spawn(move || {
                let _ = tx.send(DownloadMessage::Progress {
                    status: "Resolving media from page…".into(),
                });

                let resolved = wallpaper_core::resolve_web_media_info(&url);
                let media_url = resolved.media_url;
                let display_title = resolved.title.unwrap_or_else(|| {
                    media_url
                        .split('?')
                        .next()
                        .and_then(|u| u.split('/').rfind(|s| !s.is_empty()))
                        .map(|s| {
                            s.rsplit_once('.')
                                .map(|(base, _)| base)
                                .unwrap_or(s)
                                .replace(['_', '-'], " ")
                        })
                        .unwrap_or_else(|| "Web Wallpaper".into())
                });

                let local_app_data = std::env::var_os("LOCALAPPDATA").unwrap_or_default();
                let downloads_dir = std::path::PathBuf::from(local_app_data)
                    .join("RustWallpaper")
                    .join("downloads");
                let _ = std::fs::create_dir_all(&downloads_dir);

                let temp_dest = downloads_dir.join(format!("{id_clone}.download"));

                let _ = tx.send(DownloadMessage::Progress {
                    status: format!("Downloading '{display_title}'…"),
                });

                let mut last_reported = 0u64;
                match wallpaper_core::download_online_file_cancellable(
                    &media_url,
                    &temp_dest,
                    &cancelled,
                    2 * 1024 * 1024 * 1024,
                    |received, total| {
                        if received.saturating_sub(last_reported) >= 1024 * 1024
                            || total == Some(received)
                        {
                            last_reported = received;
                            let status = total.map_or_else(
                                || format!("Downloading… {} bytes", received),
                                |total| format!("Downloading… {} / {} bytes", received, total),
                            );
                            let _ = tx.send(DownloadMessage::Progress { status });
                        }
                    },
                ) {
                    Ok(_) => {
                        let is_html = if let Ok(mut f) = std::fs::File::open(&temp_dest) {
                            let mut buf = [0u8; 128];
                            if let Ok(n) = std::io::Read::read(&mut f, &mut buf) {
                                let s = String::from_utf8_lossy(&buf[..n]).to_lowercase();
                                s.contains("<!doctype")
                                    || s.contains("<html")
                                    || s.contains("<body")
                                    || s.contains("<head")
                            } else {
                                false
                            }
                        } else {
                            false
                        };

                        if is_html {
                            let _ = std::fs::remove_file(&temp_dest);
                            let _ = tx.send(DownloadMessage::Failed {
                                id: id_clone,
                                error:
                                    "Downloaded content is a web page HTML document, not a media file."
                                        .into(),
                            });
                            return;
                        }

                        let detected_ext =
                            wallpaper_core::detect_media_extension_from_magic_bytes(&temp_dest)
                                .unwrap_or("mp4");
                        let final_dest = downloads_dir.join(format!("{id_clone}.{detected_ext}"));
                        let _ = std::fs::rename(&temp_dest, &final_dest);

                        let _ = tx.send(DownloadMessage::Complete {
                            id: id_clone,
                            path: final_dest,
                            title: display_title,
                        });
                    }
                    Err(e) => {
                        let _ = std::fs::remove_file(&temp_dest);
                        let _ = tx.send(DownloadMessage::Failed {
                            id: id_clone,
                            error: e.to_string(),
                        });
                    }
                }
            });
        }
    }

    impl eframe::App for DesktopApp {
        fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
            self.frame_counter = self.frame_counter.wrapping_add(1);
            self.visible_thumbnails.clear();

            let minimized = ctx
                .input(|input| input.viewport().minimized)
                .unwrap_or(false);
            let active = self.window_visible && !minimized;
            self.visibility_flag.store(active, Ordering::Relaxed);
            // Hidden tray mode only needs occasional refreshes; input and tray
            // actions still wake egui immediately.
            ctx.request_repaint_after(if active {
                Duration::from_secs(1)
            } else {
                Duration::from_secs(30)
            });

            let snapshot: Arc<Snapshot> = self
                .snapshot
                .lock()
                .map(|state| Arc::clone(&state))
                .unwrap_or_default();

            if snapshot.connected {
                self.restore_icons_on_exit_flag
                    .store(snapshot.desktop_icons_restore_on_exit, Ordering::Relaxed);
            }

            // Sync daemon-persisted rotation state into UI when refreshed
            if snapshot.last_updated != self.last_synced_snapshot_at {
                self.last_synced_snapshot_at = snapshot.last_updated;
                let dirty = self
                    .rotation_dirty_until
                    .is_some_and(|until| Instant::now() < until);
                if !dirty && snapshot.connected {
                    self.active_playlist_id = snapshot.active_playlist_id.clone();
                    self.auto_cycle_enabled = snapshot.auto_cycle_enabled;
                    if snapshot.auto_cycle_interval_secs >= 10 {
                        self.auto_cycle_interval_secs = snapshot.auto_cycle_interval_secs;
                    }
                    self.auto_cycle_shuffle = snapshot.auto_cycle_shuffle;
                }
            }

            // Surface daemon storage cleanup results into the status notice
            if snapshot.last_cleanup_notice.is_some()
                && snapshot.last_cleanup_notice != self.last_seen_cleanup_notice
            {
                self.last_seen_cleanup_notice = snapshot.last_cleanup_notice.clone();
                if let Some(ref msg) = snapshot.last_cleanup_notice {
                    self.notice = msg.clone();
                }
            }

            // Dynamically tint theme accent color when Auto-Accent UI Theme Sync is enabled.
            if snapshot.auto_accent_sync {
                if let Some([r, g, b]) = snapshot.active_accent_rgb {
                    let base = self
                        .auto_accent_base_theme
                        .get_or_insert_with(|| self.theme.clone())
                        .clone();
                    if self.last_auto_accent_rgb != Some([r, g, b]) {
                        let (_, bg, dark) = base.colors();
                        self.theme.preset = theme::ThemePreset::Custom;
                        self.theme.accent = format!("#{r:02X}{g:02X}{b:02X}");
                        self.theme.background =
                            format!("#{:02X}{:02X}{:02X}", bg.r(), bg.g(), bg.b());
                        self.theme.dark_mode = dark;
                        self.theme.apply(ctx);
                        self.last_auto_accent_rgb = Some([r, g, b]);
                    }
                } else if let Some(base) = self.auto_accent_base_theme.take() {
                    self.theme = base;
                    self.theme.apply(ctx);
                    self.last_auto_accent_rgb = None;
                }
            } else if let Some(base) = self.auto_accent_base_theme.take() {
                self.theme = base;
                self.theme.apply(ctx);
                self.last_auto_accent_rgb = None;
            }

            // Keep tray menu labels & profile checkmarks in sync with runtime state
            let any_paused = snapshot.players.iter().any(|p| p.suspended);
            let cur_tray_state = (
                any_paused,
                self.master_muted,
                snapshot.profile,
                snapshot.desktop_icons_hidden,
                self.autostart_enabled,
            );
            if self.last_tray_state != Some(cur_tray_state) {
                if let Some(ref tray) = self.tray_icon {
                    tray.update_state(
                        cur_tray_state.0,
                        cur_tray_state.1,
                        cur_tray_state.2,
                        cur_tray_state.3,
                        cur_tray_state.4,
                    );
                }
                self.last_tray_state = Some(cur_tray_state);
            }

            while let Ok(action) = self.tray_rx.try_recv() {
                match action {
                    crate::tray::TrayAction::Show => {
                        self.window_visible = true;
                        self.visibility_flag.store(true, Ordering::Relaxed);
                        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    }
                    crate::tray::TrayAction::NextWallpaper => {
                        self.cycle_next_wallpaper(&snapshot);
                    }
                    crate::tray::TrayAction::TogglePause => {
                        if any_paused {
                            self.send(Command::Resume { monitor: None }, "Resumed playback…");
                        } else {
                            self.send(Command::Pause { monitor: None }, "Paused playback…");
                        }
                    }
                    crate::tray::TrayAction::ToggleMute => {
                        self.master_muted = !self.master_muted;
                        let muted = self.master_muted;
                        self.save_prefs();
                        self.send(
                            Command::SetMute {
                                monitor: None,
                                muted,
                            },
                            if muted {
                                "Muted all audio…"
                            } else {
                                "Unmuted all audio…"
                            },
                        );
                    }
                    crate::tray::TrayAction::ToggleDesktopIcons => {
                        let next = !snapshot.desktop_icons_hidden;
                        self.send(
                            Command::SetDesktopIconsHidden { hidden: next },
                            if next {
                                "Hiding desktop icons…"
                            } else {
                                "Showing desktop icons…"
                            },
                        );
                    }
                    crate::tray::TrayAction::ToggleAutostart => {
                        let next = !self.autostart_enabled;
                        self.autostart_enabled = next;
                        #[cfg(windows)]
                        {
                            let _ = wallpaper_windows::set_autostart_with_options(
                                next,
                                self.autostart_delay_secs,
                            );
                        }
                        self.notice = if next {
                            "Start on Windows Boot enabled.".into()
                        } else {
                            "Start on Windows Boot disabled.".into()
                        };
                    }
                    crate::tray::TrayAction::SetProfile(profile) => {
                        self.send(
                            Command::SetProfile { profile },
                            &format!("Performance profile switched to {profile:?}"),
                        );
                    }
                    crate::tray::TrayAction::CycleProfile => {
                        let current = self
                            .snapshot
                            .lock()
                            .ok()
                            .map(|s| s.profile)
                            .unwrap_or_default();
                        let next = match current {
                            PerformanceProfile::Eco => PerformanceProfile::Balanced,
                            PerformanceProfile::Balanced => PerformanceProfile::Performance,
                            PerformanceProfile::Performance => PerformanceProfile::Custom,
                            PerformanceProfile::Custom => PerformanceProfile::Eco,
                        };
                        self.send(
                            Command::SetProfile { profile: next },
                            &format!("Performance profile switched to {next:?}"),
                        );
                    }
                    crate::tray::TrayAction::Quit => {
                        if !self.quitting {
                            self.quitting = true;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                            let tray = self.tray_icon.take();
                            let restore = self.restore_icons_on_exit_flag.load(Ordering::Relaxed);
                            initiate_full_shutdown(&self.shutdown_flag, tray, restore);
                        }
                    }
                }
            }

            if self.quitting {
                if self
                    .quit_after
                    .is_some_and(|deadline| Instant::now() >= deadline)
                {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                } else {
                    ctx.request_repaint_after(Duration::from_millis(100));
                }
            }

            // Clicking the window X button cleanly quits both the UI and the daemon.
            if ctx.input(|input| input.viewport().close_requested()) && !self.quitting {
                self.quitting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                let tray = self.tray_icon.take();
                let restore = self.restore_icons_on_exit_flag.load(Ordering::Relaxed);
                initiate_full_shutdown(&self.shutdown_flag, tray, restore);
            }

            // Drain background direct-URL download progress/completions
            let mut download_events = false;
            while let Ok(msg) = self.download_rx.try_recv() {
                download_events = true;
                match msg {
                    DownloadMessage::Progress { status } => {
                        self.notice = status;
                    }
                    DownloadMessage::Complete { id, path, title } => {
                        if self.pending_apply_download_id.as_deref() == Some(id.as_str()) {
                            self.pending_apply_source = Some(path.to_string_lossy().to_string());
                            self.pending_apply_download_id = None;
                        }
                        self.send(
                            Command::ImportWallpaper {
                                path: path.to_string_lossy().to_string(),
                                title: Some(title),
                                replace_existing: false,
                            },
                            "Downloaded wallpaper imported to library",
                        );
                    }
                    DownloadMessage::Failed { id, error } => {
                        if self.pending_apply_download_id.as_deref() == Some(id.as_str()) {
                            self.pending_apply_download_id = None;
                            self.pending_apply_source = None;
                        }
                        self.notice = format!("Download failed: {error}");
                    }
                }
            }
            if download_events {
                ctx.request_repaint();
            }

            // Drain background software update checks and downloads
            let mut update_events = false;
            while let Ok(msg) = self.update_rx.try_recv() {
                update_events = true;
                match msg {
                    UpdateMessage::CheckSucceeded { manual, result } => {
                        self.update_checking = false;
                        self.update_error = None;
                        let available = result.update_available;
                        let version = result.latest.version.clone();
                        self.update_result = Some(result);
                        self.update_status = if available {
                            UpdateUiState::UpdateAvailable
                        } else {
                            UpdateUiState::UpToDate
                        };
                        if manual {
                            self.notice = if available {
                                format!("Update v{version} is available.")
                            } else {
                                format!("You are up to date (v{}).", env!("CARGO_PKG_VERSION"))
                            };
                        }
                    }
                    UpdateMessage::CheckFailed { manual, error } => {
                        self.update_checking = false;
                        if manual {
                            self.update_error = Some(error.clone());
                            self.update_status = UpdateUiState::Error;
                            self.notice = format!("Update check failed: {error}");
                        } else {
                            self.update_status = UpdateUiState::Idle;
                        }
                    }
                    UpdateMessage::DownloadReadyToInstall { installer_path } => {
                        self.update_downloading = false;
                        self.update_status = UpdateUiState::Installing;
                        let install_dir = std::env::current_exe()
                            .ok()
                            .and_then(|p| p.parent().map(|d| d.to_path_buf()));
                        let spawn_res = if let Some(install_dir) = install_dir {
                            std::process::Command::new(&installer_path)
                                .arg("--update")
                                .arg(&install_dir)
                                .arg("--auto-update")
                                .spawn()
                        } else {
                            Err(std::io::Error::other(
                                "Could not determine current install directory",
                            ))
                        };
                        match spawn_res {
                            Ok(_) => {
                                self.quitting = true;
                                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                                let tray = self.tray_icon.take();
                                let restore =
                                    self.restore_icons_on_exit_flag.load(Ordering::Relaxed);
                                initiate_full_shutdown(&self.shutdown_flag, tray, restore);
                            }
                            Err(e) => {
                                self.update_status = UpdateUiState::Error;
                                let msg = format!("Failed to launch update installer: {e}");
                                self.update_error = Some(msg.clone());
                                self.notice = msg;
                            }
                        }
                    }
                    UpdateMessage::DownloadFailed { error } => {
                        self.update_downloading = false;
                        self.update_status = UpdateUiState::Error;
                        self.update_error = Some(error.clone());
                        self.notice = format!("Update download failed: {error}");
                    }
                }
            }
            if update_events {
                ctx.request_repaint();
            }

            // Drain completed asynchronous thumbnail decodes and upload to GPU
            while let Ok(res) = self.thumb_res_rx.try_recv() {
                match res {
                    ThumbnailDecodeResult::Ready(decoded) => {
                        self.in_flight_thumbnails.remove(&decoded.path);
                        self.failed_thumbnails.remove(&decoded.path);
                        let handle = ctx.load_texture(
                            decoded.path.to_string_lossy(),
                            decoded.image,
                            egui::TextureOptions::LINEAR,
                        );
                        self.current_cache_bytes += decoded.byte_size;
                        self.textures.insert(
                            decoded.path,
                            CachedTexture {
                                handle,
                                byte_size: decoded.byte_size,
                                last_accessed_frame: self.frame_counter,
                            },
                        );
                        ctx.request_repaint();
                    }
                    ThumbnailDecodeResult::Failed(path) => {
                        self.in_flight_thumbnails.remove(&path);
                        if self.failed_thumbnails.len() < 1024 {
                            self.failed_thumbnails.insert(path);
                        }
                    }
                }
            }

            // Handle OS drag-and-drop import into library
            let (has_hover_files, dropped_files) =
                ctx.input(|i| (!i.raw.hovered_files.is_empty(), i.raw.dropped_files.clone()));
            if !dropped_files.is_empty() && snapshot.connected {
                let mut imported = 0usize;
                let mut last_imported_path: Option<String> = None;
                for file in dropped_files {
                    if let Some(path) = file.path {
                        let ext = path
                            .extension()
                            .and_then(|e| e.to_str())
                            .map(|s| s.to_ascii_lowercase())
                            .unwrap_or_default();
                        if matches!(
                            ext.as_str(),
                            "mp4"
                                | "webm"
                                | "mkv"
                                | "mov"
                                | "gif"
                                | "jpg"
                                | "jpeg"
                                | "png"
                                | "webp"
                                | "bmp"
                                | "html"
                                | "htm"
                        ) {
                            let path_str = path.to_string_lossy().to_string();
                            let _ = self.commands.send(Command::ImportWallpaper {
                                path: path_str.clone(),
                                title: None,
                                replace_existing: false,
                            });
                            last_imported_path = Some(path_str);
                            imported += 1;
                        }
                    }
                }
                if imported > 0 {
                    self.page = Page::Library;
                    self.library_subtab = LibrarySubtab::Wallpapers;
                    if imported == 1 {
                        self.pending_apply_source = last_imported_path;
                        self.notice = "Importing and applying dropped wallpaper…".into();
                    } else {
                        self.notice =
                            format!("Importing {imported} dropped wallpapers into library…");
                    }
                } else {
                    self.notice =
                        "Dropped files did not match supported video, image, or HTML formats."
                            .into();
                }
            }

            // Auto-apply newly imported wallpaper if requested
            if let Some(src) = self.pending_apply_source.clone() {
                if let Some(wp) = snapshot.wallpapers.iter().find(|w| {
                    w.source().eq_ignore_ascii_case(&src)
                        || std::path::Path::new(w.source()) == std::path::Path::new(&src)
                }) {
                    self.send(
                        Command::ApplyWallpaper {
                            wallpaper_id: wp.id,
                            monitor: self.selected_monitor.clone(),
                        },
                        &format!("Applied '{}' as wallpaper", wp.title()),
                    );
                    self.pending_apply_source = None;
                    self.pending_apply_download_id = None;
                }
            }
            // Top Navigation & Command Bar (Option 3: Minimalist Command)
            let search_id = egui::Id::new("global_command_search");
            if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::K)) {
                ctx.memory_mut(|m| m.request_focus(search_id));
            }
            // Ctrl+1..8 jump straight to a page; Ctrl+0 returns to Overview.
            let shortcut_page = ctx.input(|i| {
                if !i.modifiers.command || i.modifiers.shift {
                    return None;
                }
                let pages = [
                    (egui::Key::Num1, Page::Overview),
                    (egui::Key::Num2, Page::Library),
                    (egui::Key::Num3, Page::Browse),
                    (egui::Key::Num4, Page::Monitors),
                    (egui::Key::Num5, Page::Widgets),
                    (egui::Key::Num6, Page::Extension),
                    (egui::Key::Num7, Page::Appearance),
                    (egui::Key::Num8, Page::Settings),
                    (egui::Key::Num9, Page::Windhawk),
                    (egui::Key::Num0, Page::Overview),
                ];
                pages
                    .iter()
                    .find(|(key, _)| i.key_pressed(*key))
                    .map(|(_, page)| *page)
            });
            if let Some(page) = shortcut_page {
                self.page = page;
            }

            let dark = self.theme.colors().2;
            let accent = accent_color(&self.theme);
            let playing_count = snapshot
                .players
                .iter()
                .filter(|p| {
                    matches!(p.state, wallpaper_core::PlaybackState::Playing) && !p.suspended
                })
                .count();

            egui::TopBottomPanel::top("topbar")
                .frame(
                    egui::Frame::none()
                        .fill(if dark {
                            egui::Color32::from_rgb(10, 11, 14)
                        } else {
                            egui::Color32::from_rgb(236, 241, 247)
                        })
                        .stroke(egui::Stroke::new(
                            1.0_f32,
                            if dark {
                                egui::Color32::from_rgb(29, 33, 45)
                            } else {
                                egui::Color32::from_rgb(186, 198, 214)
                            },
                        ))
                        .inner_margin(egui::Margin::symmetric(18.0, 10.0)),
                )
                .show(ctx, |ui| {
                    let avail_w = ui.available_width();
                    if avail_w >= 1520.0 {
                        ui.horizontal(|ui| {
                            if Self::draw_brand_mark(ui, accent, dark)
                                .on_hover_text("Go to Overview")
                                .clicked()
                            {
                                self.page = Page::Overview;
                            }
                            ui.add_space(6.0);
                            self.render_nav_tabs(ui);
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    self.render_topbar_actions(
                                        ui,
                                        ctx,
                                        &snapshot,
                                        playing_count,
                                        search_id,
                                        accent,
                                        dark,
                                        210.0,
                                    );
                                },
                            );
                        });
                    } else {
                        // Two-tier responsive top bar at default/compact window widths so right-side
                        // command controls never overlap or hide the Settings tab.
                        let search_w = (avail_w * 0.19).clamp(130.0, 210.0);
                        ui.horizontal(|ui| {
                            if Self::draw_brand_mark(ui, accent, dark)
                                .on_hover_text("Go to Overview")
                                .clicked()
                            {
                                self.page = Page::Overview;
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    self.render_topbar_actions(
                                        ui,
                                        ctx,
                                        &snapshot,
                                        playing_count,
                                        search_id,
                                        accent,
                                        dark,
                                        search_w,
                                    );
                                },
                            );
                        });
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            self.render_nav_tabs(ui);
                        });
                    }
                });

            if self.page != Page::Widgets {
                widgets::clear_icon_pack_preview_textures();
            }

            egui::CentralPanel::default().show(ctx, |ui| match self.page {
                Page::Overview => self.render_overview(ui, &snapshot),
                Page::Library => self.render_library(ui, &snapshot),
                Page::Browse => self.render_browse(ui, &snapshot),
                Page::Monitors => self.render_monitors(ui, &snapshot),
                Page::Widgets => self.render_widgets(ui, &snapshot),
                Page::Windhawk => self.render_windhawk(ui),
                Page::Appearance => self.render_appearance(ui, &snapshot),
                Page::Extension => self.render_extension(ui, &snapshot),
                Page::Settings => self.render_settings(ui, &snapshot),
            });

            egui::TopBottomPanel::bottom("statusbar")
                .frame(
                    egui::Frame::none()
                        .fill(if dark {
                            egui::Color32::from_rgb(10, 11, 14)
                        } else {
                            egui::Color32::from_rgb(226, 233, 242)
                        })
                        .stroke(egui::Stroke::new(
                            1.0_f32,
                            if dark {
                                egui::Color32::from_rgb(29, 33, 45)
                            } else {
                                egui::Color32::from_rgb(186, 198, 214)
                            },
                        ))
                        .inner_margin(egui::Margin::symmetric(18.0, 6.0)),
                )
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        let total_ram_mb: u64 = snapshot
                            .players
                            .iter()
                            .map(|p| p.memory_bytes / (1024 * 1024))
                            .sum();
                        let active_renderer = snapshot
                            .players
                            .first()
                            .map(|p| {
                                if !p.renderer.is_empty() {
                                    p.renderer.as_str()
                                } else if !p.active_decoder.is_empty() {
                                    p.active_decoder.as_str()
                                } else {
                                    "auto"
                                }
                            })
                            .unwrap_or("idle");
                        let left_msg = if !self.notice.is_empty() {
                            self.notice.clone()
                        } else if snapshot.connected {
                            format!(
                                "{playing_count} active · {} displays · {} wallpapers · {total_ram_mb} MB RAM · {active_renderer}",
                                snapshot.monitors.len(),
                                snapshot.wallpapers.len()
                            )
                        } else {
                            "Waiting for wallpaper daemon…".to_string()
                        };
                        ui.small(left_msg);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.small(format!(
                                "Alt+{} Next  ·  Alt+{} Pause  ·  Alt+{} Mute  ·  Alt+{} Icons  ·  Alt+{} Profile  ·  Ctrl+K Search",
                                self.hotkey_next_char,
                                self.hotkey_pause_char,
                                self.hotkey_mute_char,
                                self.hotkey_icons_char,
                                self.hotkey_profile_char,
                            ));
                        });
                    });
                });

            if let Some(json) = snapshot.exported_setup_json.clone() {
                if let Ok(mut state) = self.snapshot.lock() {
                    let mut next = (**state).clone();
                    next.exported_setup_json = None;
                    *state = Arc::new(next);
                }
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name("rustwallpaper-setup.json")
                    .add_filter("Setup Backup JSON", &["json"])
                    .save_file()
                {
                    match std::fs::write(&path, json.as_bytes()) {
                        Ok(()) => {
                            self.notice = format!("Setup exported to {}", path.display());
                        }
                        Err(err) => {
                            self.notice = format!("Failed to write setup export: {err}");
                        }
                    }
                }
            }
            if let Some(msg) = snapshot.setup_restore_notice.clone() {
                if let Ok(mut state) = self.snapshot.lock() {
                    let mut next = (**state).clone();
                    next.setup_restore_notice = None;
                    *state = Arc::new(next);
                }
                self.notice = msg;
            }

            // Keep GPU texture memory bounded and retain only thumbnails used by this frame.
            self.prune_texture_cache();

            // Promote any new `self.notice` into a floating toast notification.
            if self.notice != self.last_notice_seen {
                self.last_notice_seen = self.notice.clone();
                let trimmed = self.notice.trim();
                if !trimmed.is_empty() {
                    let lower = trimmed.to_lowercase();
                    let status = if lower.contains("error")
                        || lower.contains("failed")
                        || lower.contains("could not")
                        || lower.contains("disconnected")
                    {
                        ui_kit::Status::Error
                    } else if lower.contains("warn")
                        || lower.contains("paused")
                        || lower.contains("no ready")
                        || lower.contains("throttl")
                    {
                        ui_kit::Status::Warn
                    } else {
                        ui_kit::Status::Ok
                    };
                    self.toast = Some((trimmed.to_string(), status, Instant::now()));
                }
            }
            if self.screenshot_runner.is_none() {
                if let Some((msg, status, mut shown_at)) = self.toast.take() {
                    let (dismissed, hovered) = ui_kit::toast(ctx, status, &msg, &self.theme);
                    if hovered {
                        // Pause auto-dismiss while the user is reading/hovering the toast.
                        shown_at = Instant::now();
                    }
                    if !dismissed && shown_at.elapsed() < Duration::from_secs(4) {
                        self.toast = Some((msg, status, shown_at));
                        ctx.request_repaint_after(Duration::from_millis(250));
                    }
                }
            }

            self.tick_screenshot_runner(ctx, &snapshot);

            // Drag-and-drop overlay indicator
            if has_hover_files {
                let screen_rect = ctx.screen_rect();
                let painter = ctx.layer_painter(egui::LayerId::new(
                    egui::Order::Foreground,
                    egui::Id::new("drop_files_overlay"),
                ));
                painter.rect_filled(
                    screen_rect,
                    0.0,
                    egui::Color32::from_rgba_unmultiplied(15, 23, 42, 185),
                );
                let box_rect =
                    egui::Rect::from_center_size(screen_rect.center(), egui::vec2(460.0, 140.0));
                painter.rect(
                    box_rect,
                    egui::Rounding::same(12.0),
                    if dark {
                        egui::Color32::from_rgb(22, 30, 46)
                    } else {
                        egui::Color32::from_rgb(245, 248, 252)
                    },
                    egui::Stroke::new(2.0_f32, accent_color(&self.theme)),
                );
                painter.text(
                    box_rect.center() - egui::vec2(0.0, 14.0),
                    egui::Align2::CENTER_CENTER,
                    "📂 Drop files to import into Wallpaper Library",
                    egui::FontId::proportional(18.0),
                    primary_text(&self.theme),
                );
                painter.text(
                    box_rect.center() + egui::vec2(0.0, 16.0),
                    egui::Align2::CENTER_CENTER,
                    "Supports MP4, WebM, MKV, MOV, GIF, images, and HTML5 widgets",
                    egui::FontId::proportional(12.5),
                    secondary_text(&self.theme),
                );
            }
        }
    }

    async fn send(client: &mut IpcClient, command: Command) -> Result<Response, String> {
        let request = RequestEnvelope::new(command);
        match timeout(Duration::from_secs(5), client.request(&request)).await {
            Ok(Ok(response)) => Ok(response.result),
            Ok(Err(error)) => Err(error.to_string()),
            Err(_) => Err("daemon request timed out".into()),
        }
    }

    fn ensure_daemon_started() {
        static DAEMON_SPAWN_STARTED: AtomicBool = AtomicBool::new(false);
        if DAEMON_SPAWN_STARTED.swap(true, Ordering::SeqCst) {
            return;
        }
        #[cfg(windows)]
        {
            if let Ok(exe) = std::env::current_exe() {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x08000000;
                const DETACHED_PROCESS: u32 = 0x00000008;

                if let Some(parent) = exe.parent() {
                    let daemon_exe = parent.join("wallpaper-daemon.exe");
                    if daemon_exe.is_file()
                        && std::process::Command::new(&daemon_exe)
                            .creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS)
                            .spawn()
                            .is_ok()
                    {
                        return;
                    }
                }

                // Single-exe mode: spawn current exe with --daemon detached
                if std::process::Command::new(&exe)
                    .arg("--daemon")
                    .creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS)
                    .spawn()
                    .is_ok()
                {
                    return;
                }
            }
        }
        // Fallback: spawn the embedded daemon in background thread
        std::thread::Builder::new()
            .name("embedded-daemon".into())
            .spawn(|| {
                let _ = wallpaper_daemon::run_daemon();
            })
            .ok();
    }

    pub(super) fn initiate_full_shutdown(
        shutdown_flag: &Arc<AtomicBool>,
        tray_icon: Option<crate::tray::TrayIcon>,
        restore_desktop_on_exit: bool,
    ) -> ! {
        static SHUTTING_DOWN: AtomicBool = AtomicBool::new(false);
        shutdown_flag.store(true, Ordering::SeqCst);
        if SHUTTING_DOWN.swap(true, Ordering::SeqCst) {
            // Another thread is already performing the synchronous daemon quit.
            loop {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        drop(tray_icon);
        if let Ok(rt) = Builder::new_current_thread().enable_all().build() {
            rt.block_on(async {
                let _ = timeout(Duration::from_millis(1200), async {
                    if let Ok(mut client) = IpcClient::connect().await {
                        let req = RequestEnvelope::new(Command::Quit);
                        let _ = client.request(&req).await;
                    }
                })
                .await;
            });
        }
        if restore_desktop_on_exit {
            std::thread::sleep(Duration::from_millis(250));
            #[cfg(windows)]
            {
                let _ = wallpaper_windows::set_desktop_icons_hidden(false);
                wallpaper_windows::set_windows_taskbar_hidden(false);
            }
        }
        std::process::exit(0);
    }

    fn spawn_worker(
        snapshot: Arc<Mutex<Arc<Snapshot>>>,
        visibility: Arc<AtomicBool>,
        shutdown_flag: Arc<AtomicBool>,
    ) -> mpsc::Sender<Command> {
        let (tx, rx) = mpsc::channel::<Command>();
        std::thread::Builder::new()
            .name("wallpaper-ui-ipc".into())
            .spawn(move || {
                let runtime = match Builder::new_current_thread().enable_all().build() {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        if let Ok(mut state) = snapshot.lock() {
                            let mut next = (**state).clone();
                            next.last_error = Some(error.to_string());
                            *state = Arc::new(next);
                        }
                        return;
                    }
                };
                runtime.block_on(async move {
                    let mut client: Option<IpcClient> = None;
                    let mut next_refresh = Instant::now();
                    let mut attempted_autostart = false;
                    let mut was_active = true;
                    let start_at = Instant::now();
                    loop {
                        if shutdown_flag.load(Ordering::SeqCst) {
                            break;
                        }
                        let active = visibility.load(Ordering::Relaxed);
                        if active && !was_active {
                            next_refresh = Instant::now();
                        }
                        was_active = active;
                        if client.is_none() {
                            match IpcClient::connect().await {
                                Ok(connection) => {
                                    client = Some(connection);
                                    if let Ok(mut state) = snapshot.lock() {
                                        let mut next = (**state).clone();
                                        next.connected = true;
                                        next.last_error = None;
                                        *state = Arc::new(next);
                                    }
                                    next_refresh = Instant::now();
                                }
                                Err(error) => {
                                    if shutdown_flag.load(Ordering::SeqCst) {
                                        break;
                                    }
                                    if !attempted_autostart {
                                        attempted_autostart = true;
                                        ensure_daemon_started();
                                        tokio::time::sleep(Duration::from_millis(80)).await;
                                        continue;
                                    }
                                    if let Ok(mut state) = snapshot.lock() {
                                        let mut next = (**state).clone();
                                        next.connected = false;
                                        next.last_error = Some(error.to_string());
                                        *state = Arc::new(next);
                                    }
                                    let sleep_dur = if start_at.elapsed() < Duration::from_secs(3) {
                                        Duration::from_millis(80)
                                    } else if active {
                                        Duration::from_secs(1)
                                    } else {
                                        Duration::from_secs(5)
                                    };
                                    tokio::time::sleep(sleep_dur).await;
                                    continue;
                                }
                            }
                        }
                        if let Some(connection) = client.as_mut() {
                            let mut disconnected = false;
                            let mut had_commands = false;
                            while let Ok(command) = rx.try_recv() {
                                had_commands = true;
                                match send(connection, command).await {
                                    Ok(Response::Error { message, .. }) => {
                                        if let Ok(mut state) = snapshot.lock() {
                                            let mut next = (**state).clone();
                                            next.last_error = Some(message);
                                            *state = Arc::new(next);
                                        }
                                    }
                                    Ok(Response::StorageCleaned {
                                        files_removed,
                                        dirs_removed,
                                        bytes_freed,
                                    }) => {
                                        let msg = if files_removed == 0 && dirs_removed == 0 {
                                            "Storage is already clean (0 orphaned files found).".to_string()
                                        } else {
                                            format!(
                                                "Cleaned {files_removed} files & {dirs_removed} folders ({} freed).",
                                                format_file_size(bytes_freed)
                                            )
                                        };
                                        if let Ok(mut state) = snapshot.lock() {
                                            let mut next = (**state).clone();
                                            next.last_cleanup_notice = Some(msg);
                                            *state = Arc::new(next);
                                        }
                                    }
                                    Ok(Response::SetupExported { json }) => {
                                        if let Ok(mut state) = snapshot.lock() {
                                            let mut next = (**state).clone();
                                            next.exported_setup_json = Some(json);
                                            *state = Arc::new(next);
                                        }
                                    }
                                    Ok(Response::SetupRestored {
                                        playlists_restored,
                                        assignments_restored,
                                        rules_restored,
                                        warnings,
                                    }) => {
                                        let mut msg = format!(
                                            "Restored {playlists_restored} playlists, {assignments_restored} monitor assignments, {rules_restored} automation rules."
                                        );
                                        if !warnings.is_empty() {
                                            msg.push_str(&format!(" ({} warnings)", warnings.len()));
                                        }
                                        if let Ok(mut state) = snapshot.lock() {
                                            let mut next = (**state).clone();
                                            next.setup_restore_notice = Some(msg);
                                            *state = Arc::new(next);
                                        }
                                    }
                                    Ok(Response::AutomationRules(rules)) => {
                                        if let Ok(mut state) = snapshot.lock() {
                                            let mut next = (**state).clone();
                                            next.automation_rules = rules;
                                            *state = Arc::new(next);
                                        }
                                    }
                                    Ok(Response::ImportPreview(preview)) => {
                                        if let Ok(mut state) = snapshot.lock() {
                                            let mut next = (**state).clone();
                                            next.pending_import_preview = Some(preview);
                                            *state = Arc::new(next);
                                        }
                                    }
                                    Ok(Response::LayoutProfiles(profiles)) => {
                                        if let Ok(mut state) = snapshot.lock() {
                                            let mut next = (**state).clone();
                                            next.layout_profiles = profiles;
                                            *state = Arc::new(next);
                                        }
                                    }
                                    Ok(Response::HealthIssues(issues)) => {
                                        if let Ok(mut state) = snapshot.lock() {
                                            let mut next = (**state).clone();
                                            next.health_issue_count = issues.len();
                                            next.health_issues = issues;
                                            *state = Arc::new(next);
                                        }
                                    }
                                    Ok(Response::PackExported { path, bytes }) => {
                                        if let Ok(mut state) = snapshot.lock() {
                                            let mut next = (**state).clone();
                                            next.setup_restore_notice = Some(format!(
                                                "Exported wallpaper pack to {path} ({}).",
                                                format_file_size(bytes)
                                            ));
                                            *state = Arc::new(next);
                                        }
                                    }
                                    Ok(Response::BulkUpdated { updated, deleted }) => {
                                        if let Ok(mut state) = snapshot.lock() {
                                            let mut next = (**state).clone();
                                            next.setup_restore_notice = Some(format!(
                                                "Bulk update complete: {updated} updated, {deleted} deleted."
                                            ));
                                            *state = Arc::new(next);
                                        }
                                    }
                                    Ok(Response::DiagnosticsExported { path, bytes }) => {
                                        if let Ok(mut state) = snapshot.lock() {
                                            let mut next = (**state).clone();
                                            next.setup_restore_notice = Some(format!(
                                                "Exported diagnostics bundle to {path} ({}).",
                                                format_file_size(bytes)
                                            ));
                                            *state = Arc::new(next);
                                        }
                                    }
                                    Ok(Response::DesktopIconsState {
                                        hidden,
                                        auto_hide_when_active,
                                        restore_on_exit,
                                    }) => {
                                        if let Ok(mut state) = snapshot.lock() {
                                            let mut next = (**state).clone();
                                            next.desktop_icons_hidden = hidden;
                                            next.desktop_icons_auto_hide = auto_hide_when_active;
                                            next.desktop_icons_restore_on_exit = restore_on_exit;
                                            *state = Arc::new(next);
                                        }
                                    }
                                    Ok(_) => {}
                                    Err(error) => {
                                        if let Ok(mut state) = snapshot.lock() {
                                            let mut next = (**state).clone();
                                            next.last_error = Some(error);
                                            *state = Arc::new(next);
                                        }
                                        disconnected = true;
                                        break;
                                    }
                                }
                            }
                            if had_commands && !disconnected {
                                // Refresh dashboard right after mutating commands for instant feedback.
                                next_refresh = Instant::now();
                            }
                            if !disconnected && Instant::now() >= next_refresh {
                                match send(connection, Command::GetDashboardSnapshot).await {
                                    Ok(Response::DashboardSnapshot(dash)) => {
                                        let new_snap = Snapshot {
                                            connected: true,
                                            last_error: None,
                                            monitors: dash.monitors,
                                            wallpapers: dash.wallpapers,
                                            playlists: dash.playlists,
                                            players: dash.players,
                                            profile: dash.profile,
                                            playback_settings: dash.playback_settings,
                                            target_fps: dash.target_fps,
                                            ram_budget_mb: dash.ram_budget_mb,
                                            quality: dash.quality,
                                            extension_status: ExtensionStatusSnapshot {
                                                registered: dash.extension_registered,
                                                crx_available: dash.extension_crx_available,
                                                crx_path: dash.extension_crx_path,
                                                unpacked_available: dash
                                                    .extension_unpacked_available,
                                                browsers: dash
                                                    .extension_browsers
                                                    .into_iter()
                                                    .map(|b| BrowserStatusEntry {
                                                        name: b.name,
                                                        installed: b.exe_path.is_some(),
                                                        registered: b.registered,
                                                    })
                                                    .collect(),
                                                extension_id: dash.extension_id,
                                                version: dash.extension_version,
                                                fetched: true,
                                            },
                                            active_playlist_id: dash.active_playlist_id,
                                            auto_cycle_enabled: dash.auto_cycle_enabled,
                                            auto_cycle_interval_secs: dash.auto_cycle_interval_secs,
                                            auto_cycle_shuffle: dash.auto_cycle_shuffle,
                                            widgets_config: dash.widgets_config,
                                            system_stats: dash.system_stats,
                                            desktop_icons_hidden: dash.desktop_icons_hidden,
                                            desktop_icons_auto_hide: dash.desktop_icons_auto_hide,
                                            desktop_icons_restore_on_exit: dash
                                                .desktop_icons_restore_on_exit,
                                            daemon_ram_bytes: dash.daemon_ram_bytes,
                                            total_ram_budget_mb: dash.total_ram_budget_mb,
                                            scene_render_scale: dash.scene_render_scale,
                                            adaptive_active: dash.adaptive_active,
                                            adaptive_reason: dash.adaptive_reason,
                                            effective_fps_cap: dash.effective_fps_cap,
                                            effective_render_scale: dash.effective_render_scale,
                                            gpu_vram_budget_mb: dash.gpu_vram_budget_mb,
                                            profile_comparison: dash.profile_comparison,
                                            automation_rules: dash.automation_rules,
                                            active_automation_rule: dash.active_automation_rule,
                                            layout_profiles: dash.layout_profiles,
                                            active_topology_signature: dash
                                                .active_topology_signature,
                                            transition: dash.transition,
                                            transition_duration_ms: dash.transition_duration_ms,
                                            accessibility: dash.accessibility,
                                            health_issues: snapshot
                                                .lock()
                                                .ok()
                                                .map(|s| s.health_issues.clone())
                                                .unwrap_or_default(),
                                            health_issue_count: dash.health_issue_count,
                                            exported_setup_json: snapshot
                                                .lock()
                                                .ok()
                                                .and_then(|s| s.exported_setup_json.clone()),
                                            pending_import_preview: snapshot
                                                .lock()
                                                .ok()
                                                .and_then(|s| s.pending_import_preview.clone()),
                                            setup_restore_notice: snapshot
                                                .lock()
                                                .ok()
                                                .and_then(|s| s.setup_restore_notice.clone()),
                                            last_cleanup_notice: snapshot
                                                .lock()
                                                .ok()
                                                .and_then(|s| s.last_cleanup_notice.clone()),
                                            audio_visualizer_enabled: dash.audio_visualizer_enabled,
                                            auto_accent_sync: dash.auto_accent_sync,
                                            active_accent_rgb: dash.active_accent_rgb,
                                            audio_bands: dash.audio_bands,
                                            last_updated: Some(Instant::now()),
                                        };
                                        if let Ok(mut state) = snapshot.lock() {
                                            *state = Arc::new(new_snap);
                                        }
                                    }
                                    Ok(Response::Error { message, .. }) => {
                                        if let Ok(mut state) = snapshot.lock() {
                                            let mut next = (**state).clone();
                                            next.last_error = Some(message);
                                            *state = Arc::new(next);
                                        }
                                    }
                                    Ok(Response::StorageCleaned {
                                        files_removed,
                                        dirs_removed,
                                        bytes_freed,
                                    }) => {
                                        let msg = if files_removed == 0 && dirs_removed == 0 {
                                            "Storage is already clean (0 orphaned files found).".to_string()
                                        } else {
                                            format!(
                                                "Cleaned {files_removed} files & {dirs_removed} folders ({} freed).",
                                                format_file_size(bytes_freed)
                                            )
                                        };
                                        if let Ok(mut state) = snapshot.lock() {
                                            let mut next = (**state).clone();
                                            next.last_cleanup_notice = Some(msg);
                                            *state = Arc::new(next);
                                        }
                                    }
                                    Ok(Response::SetupExported { json }) => {
                                        if let Ok(mut state) = snapshot.lock() {
                                            let mut next = (**state).clone();
                                            next.exported_setup_json = Some(json);
                                            *state = Arc::new(next);
                                        }
                                    }
                                    Ok(Response::SetupRestored {
                                        playlists_restored,
                                        assignments_restored,
                                        rules_restored,
                                        warnings,
                                    }) => {
                                        let mut msg = format!(
                                            "Restored {playlists_restored} playlists, {assignments_restored} monitor assignments, {rules_restored} automation rules."
                                        );
                                        if !warnings.is_empty() {
                                            msg.push_str(&format!(" ({} warnings)", warnings.len()));
                                        }
                                        if let Ok(mut state) = snapshot.lock() {
                                            let mut next = (**state).clone();
                                            next.setup_restore_notice = Some(msg);
                                            *state = Arc::new(next);
                                        }
                                    }
                                    Ok(Response::AutomationRules(rules)) => {
                                        if let Ok(mut state) = snapshot.lock() {
                                            let mut next = (**state).clone();
                                            next.automation_rules = rules;
                                            *state = Arc::new(next);
                                        }
                                    }
                                    Ok(Response::ImportPreview(preview)) => {
                                        if let Ok(mut state) = snapshot.lock() {
                                            let mut next = (**state).clone();
                                            next.pending_import_preview = Some(preview);
                                            *state = Arc::new(next);
                                        }
                                    }
                                    Ok(Response::LayoutProfiles(profiles)) => {
                                        if let Ok(mut state) = snapshot.lock() {
                                            let mut next = (**state).clone();
                                            next.layout_profiles = profiles;
                                            *state = Arc::new(next);
                                        }
                                    }
                                    Ok(Response::HealthIssues(issues)) => {
                                        if let Ok(mut state) = snapshot.lock() {
                                            let mut next = (**state).clone();
                                            next.health_issue_count = issues.len();
                                            next.health_issues = issues;
                                            *state = Arc::new(next);
                                        }
                                    }
                                    Ok(Response::PackExported { path, bytes }) => {
                                        if let Ok(mut state) = snapshot.lock() {
                                            let mut next = (**state).clone();
                                            next.setup_restore_notice = Some(format!(
                                                "Exported wallpaper pack to {path} ({}).",
                                                format_file_size(bytes)
                                            ));
                                            *state = Arc::new(next);
                                        }
                                    }
                                    Ok(Response::BulkUpdated { updated, deleted }) => {
                                        if let Ok(mut state) = snapshot.lock() {
                                            let mut next = (**state).clone();
                                            next.setup_restore_notice = Some(format!(
                                                "Bulk update complete: {updated} updated, {deleted} deleted."
                                            ));
                                            *state = Arc::new(next);
                                        }
                                    }
                                    Ok(Response::DiagnosticsExported { path, bytes }) => {
                                        if let Ok(mut state) = snapshot.lock() {
                                            let mut next = (**state).clone();
                                            next.setup_restore_notice = Some(format!(
                                                "Exported diagnostics bundle to {path} ({}).",
                                                format_file_size(bytes)
                                            ));
                                            *state = Arc::new(next);
                                        }
                                    }
                                    Ok(Response::DesktopIconsState {
                                        hidden,
                                        auto_hide_when_active,
                                        restore_on_exit,
                                    }) => {
                                        if let Ok(mut state) = snapshot.lock() {
                                            let mut next = (**state).clone();
                                            next.desktop_icons_hidden = hidden;
                                            next.desktop_icons_auto_hide = auto_hide_when_active;
                                            next.desktop_icons_restore_on_exit = restore_on_exit;
                                            *state = Arc::new(next);
                                        }
                                    }
                                    Ok(_) => {}
                                    Err(error) => {
                                        if let Ok(mut state) = snapshot.lock() {
                                            let mut next = (**state).clone();
                                            next.last_error = Some(error);
                                            *state = Arc::new(next);
                                        }
                                        disconnected = true;
                                    }
                                }
                                if !disconnected {
                                    next_refresh = Instant::now()
                                        + if active {
                                            Duration::from_secs(2)
                                        } else {
                                            Duration::from_secs(30)
                                        };
                                }
                            }
                            if disconnected {
                                client = None;
                                if let Ok(mut state) = snapshot.lock() {
                                    let mut next = (**state).clone();
                                    next.connected = false;
                                    *state = Arc::new(next);
                                }
                            }
                        }
                        if shutdown_flag.load(Ordering::SeqCst) {
                            break;
                        }
                        tokio::time::sleep(if active {
                            Duration::from_millis(40)
                        } else {
                            Duration::from_millis(250)
                        })
                        .await;
                    }
                });
            })
            .expect("failed to start UI IPC worker");
        tx
    }

    fn configure_fonts(ctx: &egui::Context, language: &str) {
        let mut fonts = egui::FontDefinitions::default();
        // Always load Segoe UI (Latin + Arabic, ~1 MB); lazy-load heavy CJK fonts
        // (~10-20 MB each) only when the active UI language requires them.
        let lang = language.to_ascii_lowercase();
        let mut font_candidates: Vec<(&str, &str)> =
            vec![("segoeui", "C:\\Windows\\Fonts\\segoeui.ttf")];
        if lang.starts_with("zh") {
            font_candidates.push(("msyh", "C:\\Windows\\Fonts\\msyh.ttc"));
            font_candidates.push(("simhei", "C:\\Windows\\Fonts\\simhei.ttf"));
        } else if lang.starts_with("ja") {
            font_candidates.push(("yugothic", "C:\\Windows\\Fonts\\YuGothR.ttc"));
        }

        for (name, path) in font_candidates {
            if let Ok(font_data) = std::fs::read(path) {
                fonts
                    .font_data
                    .insert(name.to_string(), egui::FontData::from_owned(font_data));
                fonts
                    .families
                    .entry(egui::FontFamily::Proportional)
                    .or_default()
                    .push(name.to_string());
                fonts
                    .families
                    .entry(egui::FontFamily::Monospace)
                    .or_default()
                    .push(name.to_string());
            }
        }

        ctx.set_fonts(fonts);
    }

    pub fn run(
        start_hidden: bool,
        capture_screenshots: Option<std::path::PathBuf>,
    ) -> eframe::Result<()> {
        wallpaper_daemon::logging::init("ui", true);
        let screenshot_mode = capture_screenshots.is_some();
        tracing::info!(start_hidden, screenshot_mode, "Rust Wallpaper UI starting");
        let theme = UiTheme::load();
        let prefs = UiPrefs::load();
        let snapshot = Arc::new(Mutex::new(Arc::new(Snapshot::default())));
        let visibility = Arc::new(AtomicBool::new(!start_hidden));
        let shutdown_flag = Arc::new(AtomicBool::new(false));
        let restore_icons_on_exit_flag = Arc::new(AtomicBool::new(true));
        // Start daemon immediately in parallel with tray/UI initialization for fastest boot.
        std::thread::Builder::new()
            .name("daemon-early-boot".into())
            .spawn(|| {
                ensure_daemon_started();
            })
            .ok();
        let commands = spawn_worker(snapshot.clone(), visibility.clone(), shutdown_flag.clone());
        let (tray_tx, tray_rx) = mpsc::channel();

        let icon_data = image::load_from_memory(include_bytes!("../../../assets/icon.png"))
            .ok()
            .map(|img| {
                let rgba = img.to_rgba8();
                let (width, height) = rgba.dimensions();
                egui::IconData {
                    rgba: rgba.into_raw(),
                    width,
                    height,
                }
            });

        let mut viewport = egui::ViewportBuilder::default()
            .with_inner_size(if screenshot_mode {
                [1280.0, 800.0]
            } else {
                [1180.0, 760.0]
            })
            .with_min_inner_size([860.0, 560.0])
            // Start fully on the primary monitor; a saved/resized position can
            // otherwise leave the panel partly off-screen after a restart.
            .with_position([60.0, 60.0])
            .with_title("Rust Wallpaper")
            .with_visible(!start_hidden || screenshot_mode);

        if let Some(icon) = icon_data {
            viewport = viewport.with_icon(icon);
        }

        let options = eframe::NativeOptions {
            viewport,
            ..Default::default()
        };
        let result = eframe::run_native(
            "Rust Wallpaper",
            options,
            Box::new(move |cc| {
                configure_fonts(&cc.egui_ctx, &prefs.language);
                theme.apply(&cc.egui_ctx);
                let tray_shutdown_flag = shutdown_flag.clone();
                let tray_quit_flag = shutdown_flag.clone();
                let tray_restore_flag = restore_icons_on_exit_flag.clone();
                let app_restore_flag = restore_icons_on_exit_flag.clone();
                let tray_icon = if screenshot_mode {
                    None
                } else {
                    crate::tray::TrayIcon::start(
                        cc.egui_ctx.clone(),
                        tray_tx,
                        tray_shutdown_flag,
                        Arc::new(move || {
                            let restore = tray_restore_flag.load(Ordering::Relaxed);
                            initiate_full_shutdown(&tray_quit_flag, None, restore);
                        }),
                        &prefs.hotkey_next_char,
                        &prefs.hotkey_pause_char,
                        &prefs.hotkey_mute_char,
                        &prefs.hotkey_icons_char,
                        &prefs.hotkey_profile_char,
                    )
                    .map_err(|error| {
                        tracing::warn!(%error, "Could not create notification-area icon");
                        error
                    })
                    .ok()
                };
                Ok(Box::new(DesktopApp::new(
                    snapshot,
                    commands,
                    tray_rx,
                    tray_icon,
                    theme,
                    prefs,
                    visibility,
                    shutdown_flag,
                    app_restore_flag,
                    capture_screenshots,
                )))
            }),
        );
        if let Err(error) = &result {
            tracing::error!(%error, "Rust Wallpaper UI event loop failed");
        } else {
            tracing::info!("Rust Wallpaper UI event loop exited");
        }
        result
    }
}

#[cfg(windows)]
fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args
        .iter()
        .any(|a| a == "--daemon" || a == "--headless" || a == "-d")
    {
        // The daemon itself owns the single-instance lock, so embedded and
        // standalone daemon launches use exactly the same guard.
        if let Err(e) = wallpaper_daemon::run_daemon() {
            eprintln!("Daemon error: {e}");
        }
        return Ok(());
    }

    if args.iter().any(|a| a == "--unregister-extension") {
        wallpaper_windows::unregister_browser_extension();
        println!("Browser extension successfully unregistered from Chrome, Edge, and Brave.");
        return Ok(());
    }

    // A normal UI launch starts the daemon and the tray icon together.
    if args.iter().any(|a| a == "--version" || a == "-v") {
        println!(
            "Rust Wallpaper v{} (production release)",
            env!("CARGO_PKG_VERSION")
        );
        return Ok(());
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("Rust Wallpaper - Next-Generation Live Video Wallpaper Engine");
        println!();
        println!("Usage: RustWallpaper.exe [OPTIONS]");
        println!();
        println!("Options:");
        println!("  (no args)      Launch the interactive UI control panel");
        println!("  --tray         Start hidden in the Windows notification area");
        println!("  --daemon, -d   Run wallpaper engine daemon in background/headless mode");
        println!("  --version, -v  Print version information");
        println!("  --help, -h     Print this help message");
        return Ok(());
    }
    let capture_screenshots = args
        .iter()
        .position(|a| a == "--capture-screenshots")
        .and_then(|pos| args.get(pos + 1))
        .map(std::path::PathBuf::from);

    let _ui_guard = if capture_screenshots.is_some() {
        None
    } else {
        match wallpaper_windows::SingleInstanceGuard::acquire_ui() {
            Ok(Some(guard)) => Some(guard),
            Ok(None) => {
                if !wallpaper_windows::focus_existing_ui_window() {
                    eprintln!(
                        "Rust Wallpaper is already running, but its window could not be found."
                    );
                }
                return Ok(());
            }
            Err(error) => {
                eprintln!("Could not acquire the UI single-instance lock: {error}");
                return Ok(());
            }
        }
    };
    let start_hidden = args
        .iter()
        .any(|arg| arg == "--tray" || arg == "--minimized")
        && capture_screenshots.is_none();
    if let Some(pos) = args.iter().position(|arg| arg == "--startup-delay") {
        if let Some(secs) = args.get(pos + 1).and_then(|s| s.parse::<u64>().ok()) {
            let clamped = secs.min(30);
            if clamped > 0 {
                std::thread::sleep(std::time::Duration::from_secs(clamped));
            }
        }
    }
    desktop::run(start_hidden, capture_screenshots)
}

#[cfg(all(windows, test))]
mod ui_helper_tests {
    #[test]
    fn compact_wallpaper_title_strips_seo_and_truncates_unicode() {
        let seo = "Peeking Black Cat (Interactive) Live Wallpaper – Free Animated Desktop Background | Live Wallpapers for PC: 25,915+ Free 4K";
        assert_eq!(
            super::desktop::compact_wallpaper_title(seo, 28),
            "Peeking Black Cat (Interact…"
        );
        assert_eq!(
            super::desktop::compact_wallpaper_title("Short Title", 28),
            "Short Title"
        );
        assert_eq!(
            super::desktop::compact_wallpaper_title("Midnight Lady Carlotta - Wuthering Waves", 22),
            "Midnight Lady Carlott…"
        );
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("wallpaper-ui is currently a Windows desktop application.");
}
