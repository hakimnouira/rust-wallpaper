use super::*;
use std::collections::{HashMap, HashSet};
use std::sync::{mpsc, Mutex, OnceLock};
use wallpaper_core::windhawk::{
    categorize_mod, fetch_catalog, fetch_mod_readme, fetch_preview_image_bytes,
    format_updated_date, load_cached_catalog, mod_page_url, mod_source_url, sort_mods, ModReadme,
    ModReadmeBlock, WindhawkCategory, WindhawkMod, WindhawkSort, WINDHAWK_HOME_URL,
};

const MODS_PER_PAGE: usize = 30;
const MAX_PREVIEW_IMAGES_PER_MOD: usize = 4;
const MAX_CACHED_TEXTURES: usize = 24;

enum WindhawkMsg {
    CatalogLoaded(Result<Vec<WindhawkMod>, String>),
    StatusRefreshed(wallpaper_windows::windhawk::WindhawkStatus),
    ActionDone {
        result: Result<String, String>,
        status: wallpaper_windows::windhawk::WindhawkStatus,
    },
    ReadmeLoaded {
        mod_id: String,
        result: Result<ModReadme, String>,
    },
    ImageLoaded {
        url: String,
        image: Result<egui::ColorImage, String>,
    },
}

struct WindhawkTabState {
    initialized: bool,
    loading_catalog: bool,
    busy_action: Option<String>,
    status_line: String,
    mods: Vec<WindhawkMod>,
    install_status: wallpaper_windows::windhawk::WindhawkStatus,
    search: String,
    category: WindhawkCategory,
    sort: WindhawkSort,
    installed_only: bool,
    page: usize,
    selected_mod_id: Option<String>,
    selected_rank: usize,
    readme_cache: HashMap<String, Result<ModReadme, String>>,
    readme_inflight: HashSet<String>,
    image_textures: HashMap<String, Result<egui::TextureHandle, String>>,
    image_order: Vec<String>,
    image_inflight: HashSet<String>,
    rx: Option<mpsc::Receiver<WindhawkMsg>>,
    tx: Option<mpsc::Sender<WindhawkMsg>>,
}

impl WindhawkTabState {
    fn new() -> Self {
        Self {
            initialized: false,
            loading_catalog: false,
            busy_action: None,
            status_line: String::new(),
            mods: Vec::new(),
            install_status: wallpaper_windows::windhawk::WindhawkStatus::default(),
            search: String::new(),
            category: WindhawkCategory::All,
            sort: WindhawkSort::WindhawkRank,
            installed_only: false,
            page: 0,
            selected_mod_id: None,
            selected_rank: 0,
            readme_cache: HashMap::new(),
            readme_inflight: HashSet::new(),
            image_textures: HashMap::new(),
            image_order: Vec::new(),
            image_inflight: HashSet::new(),
            rx: None,
            tx: None,
        }
    }

    fn ensure_channel(&mut self) -> mpsc::Sender<WindhawkMsg> {
        if let Some(tx) = &self.tx {
            return tx.clone();
        }
        let (tx, rx) = mpsc::channel();
        self.tx = Some(tx.clone());
        self.rx = Some(rx);
        tx
    }

    fn start_refresh_catalog(&mut self, ctx: egui::Context) {
        if self.loading_catalog {
            return;
        }
        self.loading_catalog = true;
        self.status_line = "Fetching official Windhawk mod catalog…".into();
        let tx = self.ensure_channel();
        std::thread::Builder::new()
            .name("windhawk-catalog".into())
            .spawn(move || {
                let res = fetch_catalog();
                let _ = tx.send(WindhawkMsg::CatalogLoaded(res));
                ctx.request_repaint();
            })
            .ok();
    }

    fn start_refresh_status(&mut self, ctx: egui::Context) {
        let tx = self.ensure_channel();
        std::thread::Builder::new()
            .name("windhawk-status".into())
            .spawn(move || {
                let st = wallpaper_windows::windhawk::detect_windhawk();
                let _ = tx.send(WindhawkMsg::StatusRefreshed(st));
                ctx.request_repaint();
            })
            .ok();
    }

    fn start_upgrade_to_v2(&mut self, ctx: egui::Context) {
        if self.busy_action.is_some() {
            return;
        }
        self.busy_action = Some("upgrade:windhawk2".into());
        self.status_line =
            "Downloading official Windhawk 2.0 installer from GitHub (ramensoftware/windhawk)…".into();
        let tx = self.ensure_channel();
        std::thread::Builder::new()
            .name("windhawk-upgrade".into())
            .spawn(move || {
                let result = wallpaper_windows::windhawk::download_and_launch_windhawk_2_installer();
                let updated = wallpaper_windows::windhawk::detect_windhawk();
                let _ = tx.send(WindhawkMsg::ActionDone {
                    result,
                    status: updated,
                });
                ctx.request_repaint();
            })
            .ok();
    }

    fn start_mod_action(&mut self, mod_id: String, action: &'static str, ctx: egui::Context) {
        if self.busy_action.is_some() {
            return;
        }
        self.busy_action = Some(format!("{action}:{mod_id}"));
        self.status_line = format!("Running '{action}' for {mod_id} (approve UAC if prompted)…");
        let status = self.install_status.clone();
        let tx = self.ensure_channel();
        std::thread::Builder::new()
            .name("windhawk-mod-op".into())
            .spawn(move || {
                let result = if action == "install" {
                    wallpaper_windows::windhawk::install_mod(&status, &mod_id)
                } else {
                    wallpaper_windows::windhawk::manage_mod(&status, action, &mod_id)
                };
                let updated = wallpaper_windows::windhawk::detect_windhawk();
                let _ = tx.send(WindhawkMsg::ActionDone {
                    result,
                    status: updated,
                });
                ctx.request_repaint();
            })
            .ok();
    }

    fn open_preview(&mut self, mod_id: String, rank: usize, ctx: egui::Context) {
        self.selected_mod_id = Some(mod_id.clone());
        self.selected_rank = rank;
        if self.readme_cache.contains_key(&mod_id) || self.readme_inflight.contains(&mod_id) {
            return;
        }
        self.readme_inflight.insert(mod_id.clone());
        let tx = self.ensure_channel();
        std::thread::Builder::new()
            .name("windhawk-readme".into())
            .spawn(move || {
                let result = fetch_mod_readme(&mod_id);
                let _ = tx.send(WindhawkMsg::ReadmeLoaded { mod_id, result });
                ctx.request_repaint();
            })
            .ok();
    }

    fn ensure_image_loading(&mut self, url: &str, ctx: egui::Context) {
        if !is_static_preview_image(url) {
            return;
        }
        if self.image_textures.contains_key(url) || self.image_inflight.contains(url) {
            return;
        }
        self.image_inflight.insert(url.to_string());
        let url_owned = url.to_string();
        let tx = self.ensure_channel();
        std::thread::Builder::new()
            .name("windhawk-img".into())
            .spawn(move || {
                let decoded = fetch_preview_image_bytes(&url_owned).and_then(|bytes| {
                    let img = image::load_from_memory(&bytes)
                        .map_err(|e| format!("Invalid image: {e}"))?;
                    let resized = if img.width() > 680 || img.height() > 420 {
                        img.resize(680, 420, image::imageops::FilterType::Triangle)
                    } else {
                        img
                    };
                    let rgba = resized.to_rgba8();
                    let size = [rgba.width() as usize, rgba.height() as usize];
                    Ok(egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
                });
                let _ = tx.send(WindhawkMsg::ImageLoaded {
                    url: url_owned,
                    image: decoded,
                });
                ctx.request_repaint();
            })
            .ok();
    }

    fn drain_messages(&mut self, ctx: &egui::Context) {
        let mut msgs = Vec::new();
        if let Some(rx) = &self.rx {
            while let Ok(m) = rx.try_recv() {
                msgs.push(m);
            }
        }
        for msg in msgs {
            match msg {
                WindhawkMsg::CatalogLoaded(Ok(mut mods)) => {
                    sort_mods(&mut mods, self.sort);
                    self.status_line =
                        format!("Loaded {} mods from mods.windhawk.net.", mods.len());
                    self.mods = mods;
                    self.loading_catalog = false;
                }
                WindhawkMsg::CatalogLoaded(Err(err)) => {
                    self.status_line = format!("Catalog fetch failed: {err}");
                    self.loading_catalog = false;
                }
                WindhawkMsg::StatusRefreshed(st) => {
                    self.install_status = st;
                }
                WindhawkMsg::ActionDone { result, status } => {
                    self.install_status = status;
                    self.busy_action = None;
                    match result {
                        Ok(ok) => self.status_line = ok,
                        Err(err) => self.status_line = format!("Action failed: {err}"),
                    }
                }
                WindhawkMsg::ReadmeLoaded { mod_id, result } => {
                    self.readme_inflight.remove(&mod_id);
                    if let Ok(ref readme) = result {
                        // Prefetch the first few static preview screenshots lazily.
                        for url in readme
                            .image_urls
                            .iter()
                            .filter(|u| is_static_preview_image(u))
                            .take(MAX_PREVIEW_IMAGES_PER_MOD)
                        {
                            self.ensure_image_loading(url, ctx.clone());
                        }
                    }
                    self.readme_cache.insert(mod_id, result);
                }
                WindhawkMsg::ImageLoaded { url, image } => {
                    self.image_inflight.remove(&url);
                    let entry = image.map(|img| {
                        ctx.load_texture(
                            format!("wh_prev_{url}"),
                            img,
                            egui::TextureOptions::LINEAR,
                        )
                    });
                    self.image_textures.insert(url.clone(), entry);
                    self.image_order.push(url);
                    while self.image_order.len() > MAX_CACHED_TEXTURES {
                        let oldest = self.image_order.remove(0);
                        self.image_textures.remove(&oldest);
                    }
                }
            }
        }
    }
}

fn tab_state() -> &'static Mutex<WindhawkTabState> {
    static STATE: OnceLock<Mutex<WindhawkTabState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(WindhawkTabState::new()))
}

fn is_static_preview_image(url: &str) -> bool {
    let base = url
        .split('?')
        .next()
        .unwrap_or(url)
        .to_ascii_lowercase();
    base.ends_with(".png")
        || base.ends_with(".jpg")
        || base.ends_with(".jpeg")
        || base.ends_with(".webp")
}

fn format_users(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

fn open_url_in_browser(url: &str) {
    if url.starts_with("https://") || url.starts_with("http://") {
        let _ = std::process::Command::new("cmd.exe")
            .args(["/C", "start", "", url])
            .spawn();
    }
}

fn render_pagination_bar(
    ui: &mut egui::Ui,
    page: &mut usize,
    total_pages: usize,
    start_idx: usize,
    end_idx: usize,
    total_items: usize,
    accent: egui::Color32,
) {
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(*page > 0, egui::Button::new("« First"))
            .clicked()
        {
            *page = 0;
        }
        if ui
            .add_enabled(*page > 0, egui::Button::new("‹ Prev"))
            .clicked()
        {
            *page = page.saturating_sub(1);
        }

        let max_page = total_pages.saturating_sub(1);
        let win_start = page.saturating_sub(2);
        let win_end = (win_start + 4).min(max_page);
        let win_start = win_end.saturating_sub(4);
        if win_start > 0 {
            ui.small("…");
        }
        for p in win_start..=win_end {
            let active = p == *page;
            let btn = egui::Button::new(format!("{}", p + 1)).fill(if active {
                accent.gamma_multiply(0.45)
            } else {
                egui::Color32::TRANSPARENT
            });
            if ui.add(btn).clicked() {
                *page = p;
            }
        }
        if win_end < max_page {
            ui.small("…");
        }

        if ui
            .add_enabled(*page + 1 < total_pages, egui::Button::new("Next ›"))
            .clicked()
        {
            *page = (*page + 1).min(max_page);
        }
        if ui
            .add_enabled(*page + 1 < total_pages, egui::Button::new("Last »"))
            .clicked()
        {
            *page = max_page;
        }
        ui.add_space(8.0);
        ui.small(format!(
            "Page {} of {}  ·  Showing {}–{} of {} mods",
            *page + 1,
            total_pages,
            start_idx + 1,
            end_idx,
            total_items
        ));
    });
}

impl DesktopApp {
    pub(super) fn render_windhawk(&mut self, ui: &mut egui::Ui) {
        let Ok(mut state) = tab_state().lock() else {
            ui.label("Unable to lock Windhawk state.");
            return;
        };
        if !state.initialized {
            state.initialized = true;
            if let Some(mut cached) = load_cached_catalog() {
                sort_mods(&mut cached, state.sort);
                state.status_line = format!("Loaded {} cached mods.", cached.len());
                state.mods = cached;
            }
            state.start_refresh_status(ui.ctx().clone());
            state.start_refresh_catalog(ui.ctx().clone());
        }
        state.drain_messages(ui.ctx());
        if state.loading_catalog
            || state.busy_action.is_some()
            || !state.readme_inflight.is_empty()
            || !state.image_inflight.is_empty()
        {
            ui.ctx().request_repaint_after(Duration::from_millis(120));
        }

        let accent = accent_color(&self.theme);
        let dark = self.theme.dark_mode;

        // Header
        ui.horizontal_wrapped(|ui| {
            ui.vertical(|ui| {
                ui.heading("Windhawk Mods");
                ui.small(
                    "Ranked like windhawk.net (Downloads × ★). 30 mods per page — click any mod to preview screenshots & README.",
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Refresh Catalog").clicked() {
                    state.start_refresh_catalog(ui.ctx().clone());
                }
                if ui.button("Refresh Installed").clicked() {
                    state.start_refresh_status(ui.ctx().clone());
                }
                if state.install_status.installed && ui.button("Open Windhawk").clicked() {
                    if let Err(e) =
                        wallpaper_windows::windhawk::open_windhawk_app(&state.install_status)
                    {
                        state.status_line = e;
                    }
                }
            });
        });

        ui.add_space(6.0);

        // Installation banner explaining install capability clearly
        let mut pending_upgrade_v2 = false;
        if !state.install_status.installed {
            ui_kit::banner(
                ui,
                ui_kit::Status::Warn,
                "Windhawk is not installed on this PC — one-time setup required",
                "Install Windhawk 2.0 for direct 1-click mod install (windhawk-cli.exe + windhawk://mods/<id>), or install stable v1.7 via winget.",
                &self.theme,
            );
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        state.busy_action.is_none(),
                        egui::Button::new("Install Windhawk 2.0 (Direct Mod Install)")
                            .fill(accent.gamma_multiply(0.45)),
                    )
                    .clicked()
                {
                    pending_upgrade_v2 = true;
                }
                if ui.button("Install Stable 1.7 (winget)").clicked() {
                    match wallpaper_windows::windhawk::launch_windhawk_winget_install() {
                        Ok(()) => {
                            state.status_line =
                                "Opened winget installer window (approve UAC). Click 'Refresh Installed' after setup finishes."
                                    .into();
                        }
                        Err(e) => state.status_line = e,
                    }
                }
                if ui.button("Open windhawk.net ↗").clicked() {
                    open_url_in_browser(WINDHAWK_HOME_URL);
                }
            });
        } else {
            let ver = state
                .install_status
                .version
                .as_deref()
                .unwrap_or("detected");
            let has_cli_now = state.install_status.cli_path.is_some();
            let has_uri_now = state.install_status.uri_registered;
            let (status_kind, mode_note, detail_note) = if has_cli_now {
                (
                    ui_kit::Status::Ok,
                    "CLI ready (1-click install)",
                    "Installing or modifying a mod invokes the official windhawk-cli.exe with standard Windows UAC confirmation.",
                )
            } else if has_uri_now {
                (
                    ui_kit::Status::Ok,
                    "URI ready (windhawk://mods/<id>)",
                    "Clicking 'Install in Windhawk' opens the mod directly inside Windhawk.",
                )
            } else {
                (
                    ui_kit::Status::Warn,
                    "Windhawk 1.x detected (no CLI or windhawk:// URI)",
                    "Windhawk 1.7.3 cannot open or install mods from external apps. Upgrade to official Windhawk 2.0 for direct 1-click install & windhawk://mods/<id>, or click 'Open in Windhawk' to launch Windhawk with the mod name copied to your clipboard.",
                )
            };
            ui_kit::banner(
                ui,
                status_kind,
                &format!(
                    "Windhawk {ver} · {} installed mods · {mode_note}",
                    state.install_status.installed_mods.len()
                ),
                detail_note,
                &self.theme,
            );
            if !has_cli_now && !has_uri_now {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(
                            state.busy_action.is_none(),
                            egui::Button::new("Upgrade to Windhawk 2.0 (Direct Mod Install)")
                                .fill(accent.gamma_multiply(0.45)),
                        )
                        .clicked()
                    {
                        pending_upgrade_v2 = true;
                    }
                    ui.small("Official ramensoftware/windhawk 2.0 beta (adds windhawk-cli.exe & windhawk://)");
                });
            }
        }

        if !state.status_line.is_empty() {
            ui.add_space(4.0);
            ui.small(&state.status_line);
        }

        ui.add_space(6.0);

        // Search, Sort & Filter Toolbar
        let mut resort = false;
        let mut reset_page = false;
        ui.horizontal_wrapped(|ui| {
            let search_resp = ui.add(
                egui::TextEdit::singleline(&mut state.search)
                    .hint_text("Search mods (e.g. taskbar, blur, start menu)…")
                    .desired_width(260.0),
            );
            if search_resp.changed() {
                reset_page = true;
            }
            egui::ComboBox::from_id_salt("windhawk_sort")
                .selected_text(format!("Sort: {}", state.sort.label()))
                .show_ui(ui, |ui| {
                    for s in WindhawkSort::ALL {
                        if ui.selectable_label(state.sort == s, s.label()).clicked() {
                            state.sort = s;
                            resort = true;
                            reset_page = true;
                        }
                    }
                });
            if ui
                .checkbox(&mut state.installed_only, "Installed only")
                .changed()
            {
                reset_page = true;
            }
        });
        if resort {
            let s = state.sort;
            sort_mods(&mut state.mods, s);
        }
        ui.horizontal_wrapped(|ui| {
            for cat in WindhawkCategory::ALL {
                if ui
                    .selectable_label(state.category == cat, cat.label())
                    .clicked()
                {
                    state.category = cat;
                    reset_page = true;
                }
            }
        });
        if reset_page {
            state.page = 0;
        }

        ui.add_space(6.0);

        // Filtered mod list (preserves active sort rank order)
        let q = state.search.trim().to_ascii_lowercase();
        let cat = state.category;
        let inst_only = state.installed_only;
        let filtered: Vec<(usize, usize)> = state
            .mods
            .iter()
            .enumerate()
            .filter(|(_, m)| {
                if inst_only && !state.install_status.installed_mods.contains_key(&m.id) {
                    return false;
                }
                if cat != WindhawkCategory::All && categorize_mod(m) != cat {
                    return false;
                }
                if q.is_empty() {
                    return true;
                }
                m.name.to_ascii_lowercase().contains(&q)
                    || m.id.to_ascii_lowercase().contains(&q)
                    || m.description.to_ascii_lowercase().contains(&q)
                    || m.author.to_ascii_lowercase().contains(&q)
                    || m.include
                        .iter()
                        .any(|inc| inc.to_ascii_lowercase().contains(&q))
            })
            .map(|(rank_idx, _)| (rank_idx, rank_idx + 1))
            .collect();

        let total_items = filtered.len();
        let total_pages = total_items.div_ceil(MODS_PER_PAGE).max(1);
        if state.page >= total_pages {
            state.page = total_pages - 1;
        }
        let start_idx = state.page * MODS_PER_PAGE;
        let end_idx = (start_idx + MODS_PER_PAGE).min(total_items);
        let page_slice = if start_idx < end_idx {
            &filtered[start_idx..end_idx]
        } else {
            &[]
        };

        if total_items > 0 {
            render_pagination_bar(
                ui,
                &mut state.page,
                total_pages,
                start_idx,
                end_idx,
                total_items,
                accent,
            );
            ui.add_space(4.0);
        } else {
            ui.small(format!("Showing 0 of {} mods", state.mods.len()));
            ui.add_space(4.0);
        }

        let mut pending_action: Option<(String, &'static str)> = None;
        let mut pending_preview: Option<(String, usize)> = None;
        let mut pending_open_mod: Option<(String, String)> = None;
        let mut pending_notice: Option<String> = None;
        let has_cli = state.install_status.cli_path.is_some();
        let has_uri = state.install_status.uri_registered;
        let has_windhawk = state.install_status.installed;
        let can_cli = has_cli && state.busy_action.is_none();

        let page_id = state.page;
        egui::ScrollArea::vertical()
            .id_salt(("windhawk_grid_scroll", page_id))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let avail_w = ui.available_width().max(240.0);
                ui.set_max_width(avail_w);
                if page_slice.is_empty() {
                    if state.loading_catalog {
                        ui.label("Loading mods from mods.windhawk.net…");
                    } else {
                        ui.label("No Windhawk mods match your filter.");
                    }
                    return;
                }
                let gap = 10.0_f32;
                let cols = ((avail_w + gap) / 310.0).floor().clamp(1.0, 3.0) as usize;
                let card_w = ((avail_w - gap * (cols as f32 - 1.0)) / cols as f32 - 20.0)
                    .clamp(220.0, 420.0);

                for row in page_slice.chunks(cols) {
                    ui.horizontal_top(|ui| {
                        for &(idx, rank) in row {
                            let m = &state.mods[idx];
                            let installed_state =
                                state.install_status.installed_mods.get(&m.id).copied();
                            let card_resp = egui::Frame::none()
                                .inner_margin(egui::Margin::same(10.0))
                                .rounding(egui::Rounding::same(10.0))
                                .fill(if dark {
                                    egui::Color32::from_rgb(24, 27, 36)
                                } else {
                                    egui::Color32::from_rgb(244, 246, 250)
                                })
                                .stroke(egui::Stroke::new(
                                    if installed_state.is_some() {
                                        1.5_f32
                                    } else {
                                        1.0
                                    },
                                    if installed_state.is_some() {
                                        accent
                                    } else {
                                        egui::Color32::from_rgba_unmultiplied(148, 163, 184, 52)
                                    },
                                ))
                                .show(ui, |ui| {
                                    ui.vertical(|ui| {
                                        ui.set_width(card_w);
                                        ui.set_max_width(card_w);
                                        // Top row: rank badge + clickable title + installed dot
                                        let header_resp = ui.horizontal(|ui| {
                                            ui.label(
                                                egui::RichText::new(format!("#{rank}"))
                                                    .small()
                                                    .strong()
                                                    .color(accent),
                                            );
                                            if let Some(enabled) = installed_state {
                                                ui.colored_label(
                                                    if enabled {
                                                        egui::Color32::from_rgb(74, 222, 128)
                                                    } else {
                                                        egui::Color32::from_rgb(251, 191, 36)
                                                    },
                                                    if enabled { "●" } else { "○" },
                                                )
                                                .on_hover_text(if enabled {
                                                    "Installed & enabled"
                                                } else {
                                                    "Installed (disabled)"
                                                });
                                            }
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(&m.name).strong(),
                                                )
                                                .truncate()
                                                .sense(egui::Sense::click()),
                                            )
                                        });
                                        if header_resp
                                            .inner
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text("Click to open preview")
                                            .clicked()
                                        {
                                            pending_preview = Some((m.id.clone(), rank));
                                        }

                                        let mut meta = format!("v{} · {}", m.version, m.author);
                                        if m.users > 0 {
                                            meta.push_str(&format!(
                                                " · {} dl",
                                                format_users(m.users)
                                            ));
                                        }
                                        if let Some(r) = m.rating {
                                            if r > 0.0 {
                                                meta.push_str(&format!(" · ★ {:.0}/10", r));
                                            }
                                        }
                                        ui.small(meta);
                                        ui.add_space(4.0);
                                        let desc_resp = ui
                                            .add(
                                                egui::Label::new(
                                                    egui::RichText::new(&m.description).size(11.5),
                                                )
                                                .wrap()
                                                .sense(egui::Sense::click()),
                                            )
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text("Click to open preview");
                                        if desc_resp.clicked() {
                                            pending_preview = Some((m.id.clone(), rank));
                                        }
                                        if !m.include.is_empty() {
                                            ui.add_space(3.0);
                                            let targets = m
                                                .include
                                                .iter()
                                                .take(3)
                                                .cloned()
                                                .collect::<Vec<_>>()
                                                .join(", ");
                                            ui.small(format!("Targets: {targets}"));
                                        }
                                        ui.add_space(6.0);
                                        ui.horizontal_wrapped(|ui| {
                                            if ui.small_button("Preview").clicked() {
                                                pending_preview = Some((m.id.clone(), rank));
                                            }
                                            if let Some(enabled) = installed_state {
                                                if has_cli {
                                                    let toggle =
                                                        if enabled { "disable" } else { "enable" };
                                                    let lbl =
                                                        if enabled { "Disable" } else { "Enable" };
                                                    if ui
                                                        .add_enabled(
                                                            can_cli,
                                                            egui::Button::new(lbl),
                                                        )
                                                        .clicked()
                                                    {
                                                        pending_action =
                                                            Some((m.id.clone(), toggle));
                                                    }
                                                    if ui
                                                        .add_enabled(
                                                            can_cli,
                                                            egui::Button::new("Remove"),
                                                        )
                                                        .clicked()
                                                    {
                                                        pending_action =
                                                            Some((m.id.clone(), "remove"));
                                                    }
                                                } else if ui.button("Open in Windhawk").clicked() {
                                                    pending_open_mod =
                                                        Some((m.id.clone(), m.name.clone()));
                                                }
                                            } else if has_cli {
                                                if ui
                                                    .add_enabled(
                                                        can_cli,
                                                        egui::Button::new("Install")
                                                            .fill(accent.gamma_multiply(0.35)),
                                                    )
                                                    .clicked()
                                                {
                                                    pending_action =
                                                        Some((m.id.clone(), "install"));
                                                }
                                                if has_uri && ui.small_button("Open ↗").clicked() {
                                                    pending_open_mod =
                                                        Some((m.id.clone(), m.name.clone()));
                                                }
                                            } else if has_windhawk {
                                                let lbl = if has_uri {
                                                    "Install in Windhawk"
                                                } else {
                                                    "Open in Windhawk"
                                                };
                                                let tip = if has_uri {
                                                    "Opens windhawk://mods/<id> straight inside Windhawk"
                                                } else {
                                                    "Opens Windhawk and copies the mod name to your clipboard (upgrade to Windhawk 2.0 above for 1-click install)"
                                                };
                                                if ui
                                                    .add(
                                                        egui::Button::new(lbl)
                                                            .fill(accent.gamma_multiply(0.35)),
                                                    )
                                                    .on_hover_text(tip)
                                                    .clicked()
                                                {
                                                    pending_open_mod =
                                                        Some((m.id.clone(), m.name.clone()));
                                                }
                                            } else if ui
                                                .add(
                                                    egui::Button::new("Install")
                                                        .fill(accent.gamma_multiply(0.2)),
                                                )
                                                .on_hover_text(
                                                    "Install Windhawk 2.0 above first to enable direct mod installs",
                                                )
                                                .clicked()
                                            {
                                                pending_notice = Some(
                                                    "Install Windhawk 2.0 using the button in the banner above, then click 'Refresh Installed'."
                                                        .into(),
                                                );
                                                pending_preview = Some((m.id.clone(), rank));
                                            }
                                            if ui.small_button("Web ↗").clicked() {
                                                open_url_in_browser(&mod_page_url(&m.id));
                                            }
                                        });
                                    });
                                });
                            if card_resp.response.clicked() {
                                pending_preview = Some((m.id.clone(), rank));
                            }
                        }
                    });
                    ui.add_space(8.0);
                }

                if total_pages > 1 {
                    ui.add_space(4.0);
                    render_pagination_bar(
                        ui,
                        &mut state.page,
                        total_pages,
                        start_idx,
                        end_idx,
                        total_items,
                        accent,
                    );
                }
            });

        if let Some(msg) = pending_notice {
            state.status_line = msg;
        }
        if let Some((id, name)) = pending_open_mod {
            if has_uri {
                if let Err(e) = wallpaper_windows::windhawk::open_mod_in_windhawk(&id) {
                    state.status_line = e;
                } else {
                    state.status_line = format!("Opened windhawk://mods/{id} in Windhawk.");
                }
            } else {
                ui.ctx().copy_text(name.clone());
                match wallpaper_windows::windhawk::open_windhawk_app(&state.install_status) {
                    Ok(()) => {
                        state.status_line = format!(
                            "Opened Windhawk and copied \"{name}\" — paste it into Explore to install (or upgrade to Windhawk 2.0 above for 1-click install)."
                        );
                    }
                    Err(e) => state.status_line = e,
                }
            }
        }
        if let Some((mod_id, action)) = pending_action {
            state.start_mod_action(mod_id, action, ui.ctx().clone());
        }
        if let Some((mod_id, rank)) = pending_preview {
            state.open_preview(mod_id, rank, ui.ctx().clone());
        }

        // Mod Preview Modal Window (like windhawk.net)
        let mut close_preview = false;
        let mut modal_action: Option<(String, &'static str)> = None;
        let mut modal_open_mod: Option<(String, String)> = None;
        let mut modal_upgrade_v2 = false;
        if let Some(sel_id) = state.selected_mod_id.clone() {
            if let Some(m) = state.mods.iter().find(|x| x.id == sel_id).cloned() {
                let rank = state.selected_rank;
                let installed_state = state.install_status.installed_mods.get(&m.id).copied();
                let mut open = true;
                egui::Window::new(format!("#{rank}  {}  —  Windhawk Preview", m.name))
                    .open(&mut open)
                    .collapsible(false)
                    .resizable(true)
                    .default_size(egui::vec2(760.0, 560.0))
                    .show(ui.ctx(), |ui| {
                        // Metadata strip
                        let mut stats = vec![
                            format!("by {}", m.author),
                            format!("v{}", m.version),
                            format!("{} downloads", format_users(m.users)),
                            format!("Updated {}", format_updated_date(m.updated_ms)),
                        ];
                        if let Some(r) = m.rating {
                            if r > 0.0 {
                                if m.rating_users > 0 {
                                    stats.push(format!("★ {:.1}/10 ({} votes)", r, m.rating_users));
                                } else {
                                    stats.push(format!("★ {:.1}/10", r));
                                }
                            }
                        }
                        ui.small(stats.join("  ·  "));
                        if !m.include.is_empty() {
                            ui.small(format!("Targets: {}", m.include.join(", ")));
                        }
                        if !m.architecture.is_empty() {
                            ui.small(format!("Arch: {}", m.architecture.join(", ")));
                        }
                        ui.add_space(6.0);
                        // Action bar
                        ui.horizontal_wrapped(|ui| {
                            if let Some(enabled) = installed_state {
                                if has_cli {
                                    let toggle = if enabled { "disable" } else { "enable" };
                                    let lbl = if enabled { "Disable" } else { "Enable" };
                                    if ui.add_enabled(can_cli, egui::Button::new(lbl)).clicked() {
                                        modal_action = Some((m.id.clone(), toggle));
                                    }
                                    if ui
                                        .add_enabled(can_cli, egui::Button::new("Remove"))
                                        .clicked()
                                    {
                                        modal_action = Some((m.id.clone(), "remove"));
                                    }
                                } else if ui.button("Open in Windhawk").clicked() {
                                    modal_open_mod = Some((m.id.clone(), m.name.clone()));
                                }
                            } else if has_cli {
                                if ui
                                    .add_enabled(
                                        can_cli,
                                        egui::Button::new("Install Mod")
                                            .fill(accent.gamma_multiply(0.45)),
                                    )
                                    .clicked()
                                {
                                    modal_action = Some((m.id.clone(), "install"));
                                }
                                if has_uri && ui.button("Open in Windhawk").clicked() {
                                    modal_open_mod = Some((m.id.clone(), m.name.clone()));
                                }
                            } else if has_windhawk {
                                let lbl = if has_uri {
                                    "Install in Windhawk"
                                } else {
                                    "Open Windhawk & Copy Name"
                                };
                                if ui
                                    .add(
                                        egui::Button::new(lbl).fill(accent.gamma_multiply(0.45)),
                                    )
                                    .clicked()
                                {
                                    modal_open_mod = Some((m.id.clone(), m.name.clone()));
                                }
                                if !has_uri
                                    && ui
                                        .add_enabled(
                                            state.busy_action.is_none(),
                                            egui::Button::new("Upgrade to Windhawk 2.0"),
                                        )
                                        .clicked()
                                {
                                    modal_upgrade_v2 = true;
                                }
                            } else if ui
                                .add_enabled(
                                    state.busy_action.is_none(),
                                    egui::Button::new("Install Windhawk 2.0")
                                        .fill(accent.gamma_multiply(0.45)),
                                )
                                .clicked()
                            {
                                modal_upgrade_v2 = true;
                            }
                            if ui.button("Open on windhawk.net ↗").clicked() {
                                open_url_in_browser(&mod_page_url(&m.id));
                            }
                            if ui.button("View Source (.wh.cpp) ↗").clicked() {
                                open_url_in_browser(&mod_source_url(&m.id));
                            }
                        });
                        if !has_windhawk {
                            ui.small(
                                "Install Windhawk 2.0 once to enable 1-click mod installs directly from this catalog.",
                            );
                        } else if !has_cli && !has_uri {
                            ui.small(
                                "Windhawk 1.7.3 has no CLI or windhawk:// URI. 'Open Windhawk & Copy Name' launches Windhawk so you can paste into Explore, or upgrade to Windhawk 2.0 for direct 1-click install.",
                            );
                        } else if !has_cli {
                            ui.small(
                                "Clicking 'Install in Windhawk' opens windhawk://mods/<id> straight inside Windhawk.",
                            );
                        }
                        ui.separator();

                        egui::ScrollArea::vertical()
                            .id_salt(("windhawk_preview_scroll", m.id.as_str()))
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.label(egui::RichText::new(&m.description).size(13.0));
                                ui.add_space(6.0);
                                let mut pending_img_urls: Vec<String> = Vec::new();
                                let mut seen_static_imgs = 0usize;
                                match state.readme_cache.get(&m.id) {
                                    None => {
                                        ui.horizontal(|ui| {
                                            ui.spinner();
                                            ui.small("Loading README & preview images from GitHub…");
                                        });
                                    }
                                    Some(Err(err)) => {
                                        ui.small(format!("Could not load README preview: {err}"));
                                    }
                                    Some(Ok(readme)) => {
                                        for block in &readme.blocks {
                                            match block {
                                                ModReadmeBlock::Heading { level, text } => {
                                                    ui.add_space(6.0);
                                                    let sz = match level {
                                                        1 => 16.5,
                                                        2 => 14.5,
                                                        _ => 13.0,
                                                    };
                                                    ui.label(
                                                        egui::RichText::new(text)
                                                            .size(sz)
                                                            .strong(),
                                                    );
                                                }
                                                ModReadmeBlock::Paragraph(text) => {
                                                    ui.add(egui::Label::new(text).wrap());
                                                }
                                                ModReadmeBlock::Bullet(text) => {
                                                    ui.horizontal_top(|ui| {
                                                        ui.label("•");
                                                        ui.add(egui::Label::new(text).wrap());
                                                    });
                                                }
                                                ModReadmeBlock::Code(code) => {
                                                    egui::Frame::none()
                                                        .fill(if dark {
                                                            egui::Color32::from_rgb(16, 18, 25)
                                                        } else {
                                                            egui::Color32::from_rgb(232, 236, 242)
                                                        })
                                                        .inner_margin(egui::Margin::same(8.0))
                                                        .rounding(egui::Rounding::same(6.0))
                                                        .show(ui, |ui| {
                                                            ui.add(
                                                                egui::Label::new(
                                                                    egui::RichText::new(code)
                                                                        .monospace()
                                                                        .size(11.0),
                                                                )
                                                                .wrap(),
                                                            );
                                                        });
                                                }
                                                ModReadmeBlock::Image { alt, url } => {
                                                    let label = if alt.is_empty() {
                                                        "Preview image"
                                                    } else {
                                                        alt.as_str()
                                                    };
                                                    if !is_static_preview_image(url) {
                                                        if ui
                                                            .small_button(format!(
                                                                "Open animated preview: {label} ↗"
                                                            ))
                                                            .clicked()
                                                        {
                                                            open_url_in_browser(url);
                                                        }
                                                    } else {
                                                        seen_static_imgs += 1;
                                                        match state.image_textures.get(url) {
                                                            Some(Ok(tex)) => {
                                                                let max_w = ui
                                                                    .available_width()
                                                                    .clamp(160.0, 660.0);
                                                                let [tw, th] = tex.size();
                                                                let scale = (max_w
                                                                    / tw.max(1) as f32)
                                                                    .min(1.0);
                                                                let sz = egui::vec2(
                                                                    tw as f32 * scale,
                                                                    th as f32 * scale,
                                                                );
                                                                let resp = ui.add(
                                                                    egui::Image::new((
                                                                        tex.id(),
                                                                        sz,
                                                                    ))
                                                                    .rounding(8.0)
                                                                    .sense(egui::Sense::click()),
                                                                );
                                                                if resp
                                                                    .on_hover_cursor(
                                                                        egui::CursorIcon::PointingHand,
                                                                    )
                                                                    .on_hover_text(
                                                                        "Click to open full image in browser",
                                                                    )
                                                                    .clicked()
                                                                {
                                                                    open_url_in_browser(url);
                                                                }
                                                                if !alt.is_empty() {
                                                                    ui.small(alt);
                                                                }
                                                                ui.add_space(4.0);
                                                            }
                                                            Some(Err(_)) => {
                                                                if ui
                                                                    .small_button(format!(
                                                                        "Open preview: {label} ↗"
                                                                    ))
                                                                    .clicked()
                                                                {
                                                                    open_url_in_browser(url);
                                                                }
                                                            }
                                                            None => {
                                                                if seen_static_imgs
                                                                    <= MAX_PREVIEW_IMAGES_PER_MOD
                                                                {
                                                                    pending_img_urls.push(url.clone());
                                                                    ui.horizontal(|ui| {
                                                                        ui.spinner();
                                                                        ui.small(format!(
                                                                            "Loading preview: {label}…"
                                                                        ));
                                                                    });
                                                                } else if ui
                                                                    .small_button(format!(
                                                                        "View preview: {label} ↗"
                                                                    ))
                                                                    .clicked()
                                                                {
                                                                    open_url_in_browser(url);
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                for u in pending_img_urls {
                                    state.ensure_image_loading(&u, ui.ctx().clone());
                                }
                            });
                    });
                if !open {
                    close_preview = true;
                }
            } else {
                close_preview = true;
            }
        }
        if close_preview {
            state.selected_mod_id = None;
        }
        if pending_upgrade_v2 || modal_upgrade_v2 {
            state.start_upgrade_to_v2(ui.ctx().clone());
        }
        if let Some((id, name)) = modal_open_mod {
            if has_uri {
                if let Err(e) = wallpaper_windows::windhawk::open_mod_in_windhawk(&id) {
                    state.status_line = e;
                } else {
                    state.status_line = format!("Opened windhawk://mods/{id} in Windhawk.");
                }
            } else {
                ui.ctx().copy_text(name.clone());
                match wallpaper_windows::windhawk::open_windhawk_app(&state.install_status) {
                    Ok(()) => {
                        state.status_line = format!(
                            "Opened Windhawk and copied \"{name}\" — paste it into Explore to install (or upgrade to Windhawk 2.0 for 1-click install)."
                        );
                    }
                    Err(e) => state.status_line = e,
                }
            }
        }
        if let Some((mod_id, action)) = modal_action {
            state.start_mod_action(mod_id, action, ui.ctx().clone());
        }
    }
}
