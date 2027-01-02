//! System telemetry sampling (CPU, RAM, GPU, Disk, Network, Uptime, Battery, and Weather).
//!
//! `TelemetrySampler::sample` is non-blocking: slow probes (Windows GPU utilization
//! and Open-Meteo weather HTTP fetches) run on background worker threads and update
//! shared cached state.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, Instant};
use sysinfo::{
    Components, CpuRefreshKind, Disks, MemoryRefreshKind, Networks, RefreshKind, System,
};

const WEATHER_CACHE_TTL: Duration = Duration::from_secs(15 * 60);
const STOCKS_CACHE_TTL: Duration = Duration::from_secs(5 * 60);
const SERVICES_CACHE_TTL: Duration = Duration::from_secs(30);
const RSS_CACHE_TTL: Duration = Duration::from_secs(10 * 60);
const ICAL_CACHE_TTL: Duration = Duration::from_secs(15 * 60);
const GPU_POLL_INTERVAL: Duration = Duration::from_secs(2);
const BYTES_PER_GIB: f64 = 1024.0 * 1024.0 * 1024.0;
const MAX_CUSTOM_API_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct StockQuote {
    pub symbol: String,
    pub price: Option<f64>,
    pub change_pct: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct CustomApiMetric {
    pub label: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ServiceStatus {
    pub name: String,
    pub url: String,
    pub up: bool,
    pub status_code: Option<u16>,
    pub latency_ms: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct WeatherStats {
    pub temp_c: f32,
    pub condition: String,
    pub city: String,
    pub is_day: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct DriveUsage {
    pub mount: String,
    pub label: String,
    pub used_gb: f32,
    pub total_gb: f32,
    pub pct: f32,
    /// Drive media kind: `"SSD"`, `"HDD"` or `"Unknown"`.
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub removable: bool,
    #[serde(default)]
    pub fs: String,
    #[serde(default)]
    pub used_bytes: u64,
    #[serde(default)]
    pub total_bytes: u64,
}

/// Snapshot of a Windows Core Audio endpoint, carried in telemetry for widgets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct AudioDeviceSnapshot {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub is_playback: bool,
    #[serde(default)]
    pub volume_pct: u8,
    #[serde(default)]
    pub is_muted: bool,
    #[serde(default)]
    pub is_default: bool,
}

/// Formats a byte count for drive capacity displays using either SI (GB = 1e9) or
/// IEC (GiB = 2^30) units, matching `df -H` vs `df -h` conventions.
pub fn format_capacity_bytes(bytes: u64, si: bool) -> String {
    let (divisor, suffix) = if si {
        (1_000_000_000.0, "GB")
    } else {
        (1_073_741_824.0, "GiB")
    };
    let value = bytes as f64 / divisor;
    if value >= 100.0 {
        format!("{value:.0} {suffix}")
    } else {
        format!("{value:.1} {suffix}")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct MediaNowPlaying {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub is_playing: bool,
    pub app_name: String,
    #[serde(default)]
    pub position_secs: u64,
    #[serde(default)]
    pub duration_secs: u64,
    #[serde(default)]
    pub dominant_rgb: Option<[u8; 3]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct SystemStats {
    pub cpu_usage_pct: f32,
    pub cpu_brand: String,
    pub cpu_cores: usize,
    pub ram_used_gb: f32,
    pub ram_total_gb: f32,
    pub ram_pct: f32,
    pub gpu_usage_pct: Option<f32>,
    pub disk_used_gb: f32,
    pub disk_total_gb: f32,
    pub disk_pct: f32,
    pub net_down_kbps: f32,
    pub net_up_kbps: f32,
    pub uptime_secs: u64,
    pub battery_pct: Option<u8>,
    pub on_battery: Option<bool>,
    #[serde(default)]
    pub battery_time_remaining_secs: Option<u32>,
    #[serde(default)]
    pub battery_full_time_secs: Option<u32>,
    #[serde(default)]
    pub battery_saver: Option<bool>,
    #[serde(default)]
    pub battery_charge_rate_mw: Option<i32>,
    #[serde(default)]
    pub keyboard_layout: Option<String>,
    pub weather: Option<WeatherStats>,
    #[serde(default)]
    pub drives: Vec<DriveUsage>,
    #[serde(default)]
    pub net_down_history: Vec<f32>,
    #[serde(default)]
    pub net_up_history: Vec<f32>,
    #[serde(default)]
    pub cpu_history: Vec<f32>,
    #[serde(default)]
    pub ram_history: Vec<f32>,
    #[serde(default)]
    pub volume_pct: Option<u8>,
    #[serde(default)]
    pub volume_muted: Option<bool>,
    #[serde(default)]
    pub mic_volume_pct: Option<u8>,
    #[serde(default)]
    pub mic_muted: Option<bool>,
    #[serde(default)]
    pub audio_devices: Vec<AudioDeviceSnapshot>,
    #[serde(default)]
    pub brightness_pct: Option<u8>,
    /// 0-based index of the active Windows virtual desktop.
    #[serde(default)]
    pub virtual_desktop_index: Option<u8>,
    #[serde(default)]
    pub virtual_desktop_count: Option<u8>,
    #[serde(default)]
    pub media: Option<MediaNowPlaying>,
    #[serde(default)]
    pub audio_bars: Vec<f32>,
    #[serde(default)]
    pub active_window_title: String,
    #[serde(default)]
    pub cpu_temp_c: Option<f32>,
    #[serde(default)]
    pub stocks: Vec<StockQuote>,
    #[serde(default)]
    pub custom_api_label: String,
    #[serde(default)]
    pub custom_api_values: Vec<CustomApiMetric>,
    #[serde(default)]
    pub service_statuses: Vec<ServiceStatus>,
    #[serde(default)]
    pub rss_headlines: Vec<String>,
    #[serde(default)]
    pub calendar_events: Vec<(String, String)>,
}

#[derive(Debug, Default)]
struct ExtraWidgetCache {
    stocks: Vec<StockQuote>,
    last_stocks_fetch: Option<Instant>,
    last_stocks_key: String,
    custom_api_label: String,
    custom_api_values: Vec<CustomApiMetric>,
    last_custom_api_fetch: Option<Instant>,
    last_custom_api_key: String,
    service_statuses: Vec<ServiceStatus>,
    last_services_fetch: Option<Instant>,
    last_services_key: String,
    rss_headlines: Vec<String>,
    last_rss_fetch: Option<Instant>,
    last_rss_key: String,
    calendar_events: Vec<(String, String)>,
    last_ical_fetch: Option<Instant>,
    last_ical_key: String,
}

#[derive(Debug, Default)]
struct WeatherCache {
    stats: Option<WeatherStats>,
    last_fetch: Option<Instant>,
    last_city_query: Option<String>,
}

/// Non-blocking system telemetry sampler.
pub struct TelemetrySampler {
    sys: System,
    disks: Disks,
    networks: Networks,
    last_net_sample: Instant,
    last_disk_sample: Option<Instant>,
    networks_initialized: bool,
    gpu_usage: Arc<Mutex<Option<f32>>>,
    gpu_polling: Arc<AtomicBool>,
    last_gpu_trigger: Option<Instant>,
    weather_cache: Arc<Mutex<WeatherCache>>,
    weather_fetching: Arc<AtomicBool>,
    preferred_city: Option<String>,
    net_down_history: Vec<f32>,
    net_up_history: Vec<f32>,
    cpu_history: Vec<f32>,
    ram_history: Vec<f32>,
    components: Components,
    last_temp_sample: Option<Instant>,
    cpu_temp_c: Option<f32>,
    extra_cache: Arc<Mutex<ExtraWidgetCache>>,
    stocks_fetching: Arc<AtomicBool>,
    custom_api_fetching: Arc<AtomicBool>,
    services_fetching: Arc<AtomicBool>,
    rss_fetching: Arc<AtomicBool>,
    ical_fetching: Arc<AtomicBool>,
}

impl Default for TelemetrySampler {
    fn default() -> Self {
        Self::new()
    }
}

impl TelemetrySampler {
    pub fn new() -> Self {
        let refresh = RefreshKind::nothing()
            .with_cpu(CpuRefreshKind::everything())
            .with_memory(MemoryRefreshKind::everything());
        let sys = System::new_with_specifics(refresh);
        let disks = Disks::new();
        let networks = Networks::new();
        let now = Instant::now();

        Self {
            sys,
            disks,
            networks,
            last_net_sample: now,
            last_disk_sample: None,
            networks_initialized: false,
            gpu_usage: Arc::new(Mutex::new(None)),
            gpu_polling: Arc::new(AtomicBool::new(false)),
            last_gpu_trigger: None,
            weather_cache: Arc::new(Mutex::new(WeatherCache::default())),
            weather_fetching: Arc::new(AtomicBool::new(false)),
            preferred_city: None,
            net_down_history: Vec::with_capacity(24),
            net_up_history: Vec::with_capacity(24),
            cpu_history: Vec::with_capacity(24),
            ram_history: Vec::with_capacity(24),
            components: Components::new(),
            last_temp_sample: None,
            cpu_temp_c: None,
            extra_cache: Arc::new(Mutex::new(ExtraWidgetCache::default())),
            stocks_fetching: Arc::new(AtomicBool::new(false)),
            custom_api_fetching: Arc::new(AtomicBool::new(false)),
            services_fetching: Arc::new(AtomicBool::new(false)),
            rss_fetching: Arc::new(AtomicBool::new(false)),
            ical_fetching: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Triggers background fetches for optional Tier-1 desktop widgets (Stocks, Custom API,
    /// Service Monitor) only when those widgets are enabled, and attaches cached results to `stats`.
    pub fn enrich_with_extra_widgets(
        &mut self,
        stats: &mut SystemStats,
        widgets: &crate::widgets::WidgetOverlaySettings,
    ) {
        let now = Instant::now();

        if let Some(stocks_cfg) = widgets.get(crate::widgets::DesktopWidgetKind::StocksTicker) {
            if stocks_cfg.enabled && !stocks_cfg.stocks_symbols.is_empty() {
                let key = stocks_cfg.stocks_symbols.join(",");
                let needs_fetch = self.extra_cache.lock().ok().is_some_and(|c| {
                    c.last_stocks_key != key
                        || c.last_stocks_fetch
                            .is_none_or(|t| now.duration_since(t) >= STOCKS_CACHE_TTL)
                });
                if needs_fetch && !self.stocks_fetching.swap(true, Ordering::SeqCst) {
                    let symbols = stocks_cfg.stocks_symbols.clone();
                    let cache = Arc::clone(&self.extra_cache);
                    let flag = Arc::clone(&self.stocks_fetching);
                    let _ = std::thread::Builder::new()
                        .name("rw-stocks-fetch".into())
                        .spawn(move || {
                            let quotes = fetch_stocks_blocking(&symbols);
                            if let Ok(mut c) = cache.lock() {
                                c.stocks = quotes;
                                c.last_stocks_fetch = Some(Instant::now());
                                c.last_stocks_key = key;
                            }
                            flag.store(false, Ordering::SeqCst);
                        });
                }
                if let Ok(c) = self.extra_cache.lock() {
                    stats.stocks = c.stocks.clone();
                }
            }
        }

        if let Some(api_cfg) = widgets.get(crate::widgets::DesktopWidgetKind::CustomApi) {
            if api_cfg.enabled && !api_cfg.custom_api_url.trim().is_empty() {
                let url = api_cfg.custom_api_url.trim().to_string();
                let fields = api_cfg.custom_api_fields.clone();
                let label = api_cfg.custom_api_label.clone();
                let ttl =
                    Duration::from_secs(api_cfg.custom_api_refresh_secs.clamp(5, 3600) as u64);
                let key = format!("{url}|{label}|{}", fields.len());
                let needs_fetch = self.extra_cache.lock().ok().is_some_and(|c| {
                    c.last_custom_api_key != key
                        || c.last_custom_api_fetch
                            .is_none_or(|t| now.duration_since(t) >= ttl)
                });
                if needs_fetch && !self.custom_api_fetching.swap(true, Ordering::SeqCst) {
                    let cache = Arc::clone(&self.extra_cache);
                    let flag = Arc::clone(&self.custom_api_fetching);
                    let label_clone = label.clone();
                    let _ = std::thread::Builder::new()
                        .name("rw-customapi-fetch".into())
                        .spawn(move || {
                            let values = fetch_custom_api_blocking(&url, &fields);
                            if let Ok(mut c) = cache.lock() {
                                c.custom_api_label = label_clone;
                                c.custom_api_values = values;
                                c.last_custom_api_fetch = Some(Instant::now());
                                c.last_custom_api_key = key;
                            }
                            flag.store(false, Ordering::SeqCst);
                        });
                }
                if let Ok(c) = self.extra_cache.lock() {
                    stats.custom_api_label = if c.custom_api_label.is_empty() {
                        label
                    } else {
                        c.custom_api_label.clone()
                    };
                    stats.custom_api_values = c.custom_api_values.clone();
                }
            }
        }

        if let Some(svc_cfg) = widgets.get(crate::widgets::DesktopWidgetKind::ServiceMonitor) {
            if svc_cfg.enabled && !svc_cfg.monitored_services.is_empty() {
                let key = svc_cfg
                    .monitored_services
                    .iter()
                    .map(|s| format!("{}={}", s.name, s.url))
                    .collect::<Vec<_>>()
                    .join("|");
                let needs_fetch = self.extra_cache.lock().ok().is_some_and(|c| {
                    c.last_services_key != key
                        || c.last_services_fetch
                            .is_none_or(|t| now.duration_since(t) >= SERVICES_CACHE_TTL)
                });
                if needs_fetch && !self.services_fetching.swap(true, Ordering::SeqCst) {
                    let services = svc_cfg.monitored_services.clone();
                    let cache = Arc::clone(&self.extra_cache);
                    let flag = Arc::clone(&self.services_fetching);
                    let _ = std::thread::Builder::new()
                        .name("rw-svc-monitor".into())
                        .spawn(move || {
                            let statuses = check_services_blocking(&services);
                            if let Ok(mut c) = cache.lock() {
                                c.service_statuses = statuses;
                                c.last_services_fetch = Some(Instant::now());
                                c.last_services_key = key;
                            }
                            flag.store(false, Ordering::SeqCst);
                        });
                }
                if let Ok(c) = self.extra_cache.lock() {
                    stats.service_statuses = c.service_statuses.clone();
                }
            }
        }

        if let Some(rss_cfg) = widgets.get(crate::widgets::DesktopWidgetKind::RssFeed) {
            if rss_cfg.enabled && !rss_cfg.rss_feed_url.trim().is_empty() {
                let url = rss_cfg.rss_feed_url.trim().to_string();
                let needs_fetch = self.extra_cache.lock().ok().is_some_and(|c| {
                    c.last_rss_key != url
                        || c.last_rss_fetch
                            .is_none_or(|t| now.duration_since(t) >= RSS_CACHE_TTL)
                });
                if needs_fetch && !self.rss_fetching.swap(true, Ordering::SeqCst) {
                    let cache = Arc::clone(&self.extra_cache);
                    let flag = Arc::clone(&self.rss_fetching);
                    let _ = std::thread::Builder::new()
                        .name("rw-rss-fetch".into())
                        .spawn(move || {
                            let titles = fetch_text_limited(&url)
                                .map(|xml| crate::widgets::parse_rss_titles(&xml, 5))
                                .unwrap_or_default();
                            if let Ok(mut c) = cache.lock() {
                                c.rss_headlines = titles;
                                c.last_rss_fetch = Some(Instant::now());
                                c.last_rss_key = url;
                            }
                            flag.store(false, Ordering::SeqCst);
                        });
                }
                if let Ok(c) = self.extra_cache.lock() {
                    stats.rss_headlines = c.rss_headlines.clone();
                }
            }
        }

        if let Some(ical_cfg) = widgets.get(crate::widgets::DesktopWidgetKind::CalendarEvents) {
            if ical_cfg.enabled && !ical_cfg.ical_url.trim().is_empty() {
                let url = ical_cfg.ical_url.trim().to_string();
                let needs_fetch = self.extra_cache.lock().ok().is_some_and(|c| {
                    c.last_ical_key != url
                        || c.last_ical_fetch
                            .is_none_or(|t| now.duration_since(t) >= ICAL_CACHE_TTL)
                });
                if needs_fetch && !self.ical_fetching.swap(true, Ordering::SeqCst) {
                    let cache = Arc::clone(&self.extra_cache);
                    let flag = Arc::clone(&self.ical_fetching);
                    let _ = std::thread::Builder::new()
                        .name("rw-ical-fetch".into())
                        .spawn(move || {
                            let events = fetch_text_limited(&url)
                                .map(|ics| crate::widgets::parse_ical_events(&ics, 5))
                                .unwrap_or_default();
                            if let Ok(mut c) = cache.lock() {
                                c.calendar_events = events;
                                c.last_ical_fetch = Some(Instant::now());
                                c.last_ical_key = url;
                            }
                            flag.store(false, Ordering::SeqCst);
                        });
                }
                if let Ok(c) = self.extra_cache.lock() {
                    stats.calendar_events = c.calendar_events.clone();
                }
            }
        }
    }

    /// Sets the preferred city for weather lookup (`None` or empty uses IP geolocation).
    pub fn set_weather_city(&mut self, city: Option<String>) {
        let normalized = city.map(|c| c.trim().to_string()).filter(|c| !c.is_empty());
        if self.preferred_city != normalized {
            self.preferred_city = normalized;
            if let Ok(mut cache) = self.weather_cache.lock() {
                cache.last_fetch = None;
            }
        }
    }

    /// Samples current system telemetry without blocking on network or GPU subprocesses.
    pub fn sample(&mut self) -> SystemStats {
        self.sample_with_options(true, true)
    }

    /// Samples current system telemetry, optionally skipping GPU probe and Weather HTTP fetches
    /// when no active widget requires them.
    pub fn sample_with_options(&mut self, poll_gpu: bool, fetch_weather: bool) -> SystemStats {
        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory();

        let now = Instant::now();
        if self
            .last_disk_sample
            .is_none_or(|t| now.duration_since(t) >= Duration::from_secs(5))
        {
            self.disks.refresh(true);
            self.last_disk_sample = Some(now);
        }

        if !self.networks_initialized {
            self.networks.refresh(true);
            self.networks_initialized = true;
        } else {
            self.networks.refresh(true);
        }
        let net_dt = now
            .duration_since(self.last_net_sample)
            .as_secs_f32()
            .max(0.05);
        self.last_net_sample = now;

        let mut rx_bytes: u64 = 0;
        let mut tx_bytes: u64 = 0;
        for (_iface, data) in &self.networks {
            rx_bytes = rx_bytes.saturating_add(data.received());
            tx_bytes = tx_bytes.saturating_add(data.transmitted());
        }
        let net_down_kbps = (rx_bytes as f32 / net_dt) / 1024.0;
        let net_up_kbps = (tx_bytes as f32 / net_dt) / 1024.0;

        let cpu_usage_pct = self.sys.global_cpu_usage().clamp(0.0, 100.0);
        let cpu_cores = self.sys.cpus().len().max(1);
        let cpu_brand = self
            .sys
            .cpus()
            .first()
            .map(|c| c.brand().trim().to_string())
            .filter(|b| !b.is_empty())
            .unwrap_or_else(|| "CPU".to_string());

        let ram_total_bytes = self.sys.total_memory();
        let ram_used_bytes = self.sys.used_memory();
        let ram_total_gb = (ram_total_bytes as f64 / BYTES_PER_GIB) as f32;
        let ram_used_gb = (ram_used_bytes as f64 / BYTES_PER_GIB) as f32;
        let ram_pct = if ram_total_bytes > 0 {
            ((ram_used_bytes as f64 / ram_total_bytes as f64) * 100.0) as f32
        } else {
            0.0
        };

        if self
            .last_temp_sample
            .is_none_or(|t| now.duration_since(t) >= Duration::from_secs(5))
        {
            self.components.refresh(true);
            self.cpu_temp_c = self
                .components
                .iter()
                .filter(|c| {
                    let l = c.label().to_ascii_lowercase();
                    l.contains("cpu")
                        || l.contains("package")
                        || l.contains("tctl")
                        || l.contains("core")
                })
                .filter_map(|c| c.temperature())
                .filter(|t| t.is_finite() && *t > 0.0 && *t < 150.0)
                .reduce(f32::max);
            self.last_temp_sample = Some(now);
        }

        let (disk_used_gb, disk_total_gb, disk_pct, drives) = summarize_disks(&self.disks);
        let uptime_secs = System::uptime();
        let bat = query_battery_status();

        if self.net_down_history.len() >= 24 {
            self.net_down_history.remove(0);
        }
        self.net_down_history.push(net_down_kbps);
        if self.net_up_history.len() >= 24 {
            self.net_up_history.remove(0);
        }
        self.net_up_history.push(net_up_kbps);
        if self.cpu_history.len() >= 24 {
            self.cpu_history.remove(0);
        }
        self.cpu_history.push(cpu_usage_pct);
        if self.ram_history.len() >= 24 {
            self.ram_history.remove(0);
        }
        self.ram_history.push(ram_pct.clamp(0.0, 100.0));

        if poll_gpu {
            self.maybe_trigger_gpu_poll(now);
        }
        let gpu_usage_pct = if poll_gpu {
            self.gpu_usage.lock().ok().and_then(|g| *g)
        } else {
            None
        };

        if fetch_weather {
            self.maybe_trigger_weather_fetch(now);
        }
        let weather = if fetch_weather {
            self.weather_cache.lock().ok().and_then(|c| c.stats.clone())
        } else {
            None
        };

        SystemStats {
            cpu_usage_pct,
            cpu_brand,
            cpu_cores,
            ram_used_gb,
            ram_total_gb,
            ram_pct: ram_pct.clamp(0.0, 100.0),
            gpu_usage_pct,
            disk_used_gb,
            disk_total_gb,
            disk_pct: disk_pct.clamp(0.0, 100.0),
            net_down_kbps,
            net_up_kbps,
            uptime_secs,
            battery_pct: bat.pct,
            on_battery: bat.on_battery,
            battery_time_remaining_secs: bat.time_remaining_secs,
            battery_full_time_secs: bat.full_time_secs,
            battery_saver: bat.saver,
            battery_charge_rate_mw: bat.charge_rate_mw,
            keyboard_layout: None,
            weather,
            drives,
            net_down_history: self.net_down_history.clone(),
            net_up_history: self.net_up_history.clone(),
            cpu_history: self.cpu_history.clone(),
            ram_history: self.ram_history.clone(),
            volume_pct: None,
            volume_muted: None,
            mic_volume_pct: None,
            mic_muted: None,
            audio_devices: Vec::new(),
            brightness_pct: None,
            virtual_desktop_index: None,
            virtual_desktop_count: None,
            media: None,
            audio_bars: Vec::new(),
            active_window_title: String::new(),
            cpu_temp_c: self.cpu_temp_c,
            stocks: Vec::new(),
            custom_api_label: String::new(),
            custom_api_values: Vec::new(),
            service_statuses: Vec::new(),
            rss_headlines: Vec::new(),
            calendar_events: Vec::new(),
        }
    }

    fn maybe_trigger_gpu_poll(&mut self, now: Instant) {
        let should_poll = self
            .last_gpu_trigger
            .map(|t| now.duration_since(t) >= GPU_POLL_INTERVAL)
            .unwrap_or(true);
        if !should_poll {
            return;
        }
        if self
            .gpu_polling
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        self.last_gpu_trigger = Some(now);
        let gpu_usage = Arc::clone(&self.gpu_usage);
        let gpu_polling = Arc::clone(&self.gpu_polling);
        std::thread::Builder::new()
            .name("telemetry-gpu".to_string())
            .spawn(move || {
                let pct = probe_gpu_utilization();
                if let Ok(mut guard) = gpu_usage.lock() {
                    *guard = pct;
                }
                gpu_polling.store(false, Ordering::SeqCst);
            })
            .ok();
    }

    fn maybe_trigger_weather_fetch(&self, now: Instant) {
        let needs_fetch = if let Ok(cache) = self.weather_cache.lock() {
            let city_changed = cache.last_city_query != self.preferred_city;
            let expired = cache
                .last_fetch
                .map(|t| now.duration_since(t) >= WEATHER_CACHE_TTL)
                .unwrap_or(true);
            city_changed || expired
        } else {
            false
        };

        if !needs_fetch {
            return;
        }
        if self
            .weather_fetching
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }

        let city_query = self.preferred_city.clone();
        let cache = Arc::clone(&self.weather_cache);
        let fetching = Arc::clone(&self.weather_fetching);
        std::thread::Builder::new()
            .name("telemetry-weather".to_string())
            .spawn(move || {
                let fetched = fetch_weather_blocking(city_query.as_deref());
                if let Ok(mut guard) = cache.lock() {
                    guard.last_fetch = Some(Instant::now());
                    guard.last_city_query = city_query;
                    if let Some(stats) = fetched {
                        guard.stats = Some(stats);
                    }
                }
                fetching.store(false, Ordering::SeqCst);
            })
            .ok();
    }
}

fn summarize_disks(disks: &Disks) -> (f32, f32, f32, Vec<DriveUsage>) {
    let mut seen_mounts = HashSet::new();
    let mut total: u64 = 0;
    let mut available: u64 = 0;
    let mut drives = Vec::new();

    for disk in disks {
        let mount = disk.mount_point().to_string_lossy().to_string();
        if !seen_mounts.insert(mount.clone()) {
            continue;
        }
        let disk_total = disk.total_space();
        if disk_total == 0 {
            continue;
        }
        let disk_avail = disk.available_space().min(disk_total);
        let disk_used = disk_total.saturating_sub(disk_avail);
        total = total.saturating_add(disk_total);
        available = available.saturating_add(disk_avail);
        let label = disk.name().to_string_lossy().trim().to_string();
        let kind = match disk.kind() {
            sysinfo::DiskKind::SSD => "SSD".to_string(),
            sysinfo::DiskKind::HDD => "HDD".to_string(),
            sysinfo::DiskKind::Unknown(_) => "Unknown".to_string(),
        };
        let fs = disk.file_system().to_string_lossy().trim().to_string();
        drives.push(DriveUsage {
            mount,
            label,
            used_gb: (disk_used as f64 / BYTES_PER_GIB) as f32,
            total_gb: (disk_total as f64 / BYTES_PER_GIB) as f32,
            pct: ((disk_used as f64 / disk_total as f64) * 100.0) as f32,
            kind,
            removable: disk.is_removable(),
            fs,
            used_bytes: disk_used,
            total_bytes: disk_total,
        });
    }

    drives.sort_by(|a, b| a.mount.cmp(&b.mount));
    drives.truncate(4);

    let used = total.saturating_sub(available);
    let total_gb = (total as f64 / BYTES_PER_GIB) as f32;
    let used_gb = (used as f64 / BYTES_PER_GIB) as f32;
    let pct = if total > 0 {
        ((used as f64 / total as f64) * 100.0) as f32
    } else {
        0.0
    };
    (used_gb, total_gb, pct, drives)
}

#[derive(Debug, Clone, Copy, Default)]
struct BatteryDetails {
    pct: Option<u8>,
    on_battery: Option<bool>,
    time_remaining_secs: Option<u32>,
    full_time_secs: Option<u32>,
    saver: Option<bool>,
    charge_rate_mw: Option<i32>,
}

/// Formats a duration in seconds as compact hours/minutes (e.g. `2h 15m` or `42m`).
pub fn format_duration_hm(secs: u32) -> String {
    let total_mins = secs / 60;
    let hrs = total_mins / 60;
    let mins = total_mins % 60;
    if hrs > 0 {
        format!("{hrs}h {mins:02}m")
    } else {
        format!("{mins}m")
    }
}

#[cfg(windows)]
fn query_battery_status() -> BatteryDetails {
    use windows::Win32::System::Power::{
        CallNtPowerInformation, GetSystemPowerStatus, SystemBatteryState, SYSTEM_BATTERY_STATE,
        SYSTEM_POWER_STATUS,
    };

    let mut status = SYSTEM_POWER_STATUS::default();
    let ok = unsafe { GetSystemPowerStatus(&mut status) }.is_ok();
    if !ok || (status.BatteryFlag & 128) != 0 {
        return BatteryDetails::default();
    }

    let pct = if status.BatteryLifePercent <= 100 {
        Some(status.BatteryLifePercent)
    } else {
        None
    };
    let on_battery = match status.ACLineStatus {
        0 => Some(true),
        1 => Some(false),
        _ => None,
    };
    // Win32 sets BatteryLifeTime / BatteryFullLifeTime to u32::MAX when unknown or on AC.
    let mut time_remaining_secs = (status.BatteryLifeTime != u32::MAX
        && status.BatteryLifeTime > 0)
        .then_some(status.BatteryLifeTime);
    let full_time_secs = (status.BatteryFullLifeTime != u32::MAX && status.BatteryFullLifeTime > 0)
        .then_some(status.BatteryFullLifeTime);
    let saver = Some((status.SystemStatusFlag & 1) != 0);

    // Enrich with rate (mW) and estimated time via CallNtPowerInformation (zero extra deps).
    let mut charge_rate_mw = None;
    let mut state = SYSTEM_BATTERY_STATE::default();
    let nt_status = unsafe {
        CallNtPowerInformation(
            SystemBatteryState,
            None,
            0,
            Some((&mut state as *mut SYSTEM_BATTERY_STATE).cast()),
            std::mem::size_of::<SYSTEM_BATTERY_STATE>() as u32,
        )
    };
    if nt_status.0 == 0 && bool::from(state.BatteryPresent) {
        let rate = state.Rate as i32;
        if rate != 0 && rate != i32::MIN {
            charge_rate_mw = Some(rate);
        }
        if time_remaining_secs.is_none()
            && state.EstimatedTime != u32::MAX
            && state.EstimatedTime > 0
        {
            time_remaining_secs = Some(state.EstimatedTime);
        }
    }

    BatteryDetails {
        pct,
        on_battery,
        time_remaining_secs,
        full_time_secs,
        saver,
        charge_rate_mw,
    }
}

#[cfg(not(windows))]
fn query_battery_status() -> BatteryDetails {
    BatteryDetails::default()
}

#[cfg(windows)]
fn probe_gpu_utilization() -> Option<f32> {
    use std::os::windows::process::CommandExt;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, OnceLock};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const STARTUP_QUIET_SECS: u64 = 20;
    const GPU_CACHE_TTL_SECS: u64 = 15;

    static START_TIME: OnceLock<Instant> = OnceLock::new();
    let started = *START_TIME.get_or_init(Instant::now);
    // Avoid spawning GPU helper subprocesses during the Windows logon measurement window.
    if started.elapsed() < Duration::from_secs(STARTUP_QUIET_SECS) {
        return None;
    }

    type GpuCacheEntry = (Instant, Option<f32>);
    static GPU_CACHE: OnceLock<Mutex<Option<GpuCacheEntry>>> = OnceLock::new();
    let cache = GPU_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock() {
        if let Some((at, val)) = *guard {
            if at.elapsed() < Duration::from_secs(GPU_CACHE_TTL_SECS) {
                return val;
            }
        }
    }

    static NVIDIA_SMI_AVAILABLE: AtomicBool = AtomicBool::new(true);
    let mut result: Option<f32> = None;

    // Fast path: NVIDIA SMI if available (cached false on AMD/Intel systems after first miss).
    if NVIDIA_SMI_AVAILABLE.load(Ordering::Relaxed) {
        match std::process::Command::new(crate::system_tool("nvidia-smi"))
            .args([
                "--query-gpu=utilization.gpu",
                "--format=csv,noheader,nounits",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        {
            Ok(output) if output.status.success() => {
                let text = String::from_utf8_lossy(&output.stdout);
                if let Some(first_line) = text.lines().next() {
                    if let Ok(val) = first_line.trim().parse::<f32>() {
                        result = Some(val.clamp(0.0, 100.0));
                    }
                }
            }
            _ => {
                NVIDIA_SMI_AVAILABLE.store(false, Ordering::Relaxed);
            }
        }
    }

    // Fallback: Windows PDH counter via typeperf (throttled to once every 15s).
    if result.is_none() {
        if let Ok(output) = std::process::Command::new(crate::system_tool("typeperf"))
            .args([
                r"\GPU Engine(*engtype_3D)\Utilization Percentage",
                "-sc",
                "1",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        {
            if output.status.success() {
                let text = String::from_utf8_lossy(&output.stdout);
                if let Some(pct) = parse_typeperf_gpu_output(&text) {
                    result = Some(pct);
                }
            }
        }
    }

    if let Ok(mut guard) = cache.lock() {
        *guard = Some((Instant::now(), result));
    }
    result
}

#[cfg(not(windows))]
fn probe_gpu_utilization() -> Option<f32> {
    None
}

fn parse_typeperf_gpu_output(text: &str) -> Option<f32> {
    // typeperf CSV prints header line, then data line(s) starting with quoted timestamp
    for line in text.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('"') {
            continue;
        }
        let mut fields = trimmed.split(',');
        let first = fields.next()?.trim_matches('"');
        // Skip header row "(PDH-CSV 4.0)..."
        if first.starts_with("(PDH-CSV") {
            continue;
        }
        let mut sum = 0.0f32;
        let mut any = false;
        for field in fields {
            let clean = field.trim().trim_matches('"');
            if let Ok(val) = clean.parse::<f32>() {
                if val.is_finite() && val >= 0.0 {
                    sum += val;
                    any = true;
                }
            }
        }
        if any {
            return Some(sum.clamp(0.0, 100.0));
        }
    }
    None
}

fn fetch_weather_blocking(preferred_city: Option<&str>) -> Option<WeatherStats> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(4))
        .timeout_read(Duration::from_secs(6))
        .build();

    let (lat, lon, city) = if let Some(query) = preferred_city.filter(|s| !s.trim().is_empty()) {
        resolve_city_coords(&agent, query.trim())?
    } else {
        resolve_ip_geo(&agent)?
    };

    let forecast_url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat:.4}&longitude={lon:.4}&current=temperature_2m,weather_code,is_day"
    );
    let body: serde_json::Value = agent.get(&forecast_url).call().ok()?.into_json().ok()?;
    parse_open_meteo_forecast(&body, &city)
}

fn resolve_ip_geo(agent: &ureq::Agent) -> Option<(f64, f64, String)> {
    let body: serde_json::Value = agent
        .get("https://get.geojs.io/v1/ip/geo.json")
        .call()
        .ok()?
        .into_json()
        .ok()?;
    parse_geojs_response(&body)
}

fn resolve_city_coords(agent: &ureq::Agent, city: &str) -> Option<(f64, f64, String)> {
    let encoded = url::form_urlencoded::byte_serialize(city.as_bytes()).collect::<String>();
    let url = format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={encoded}&count=1&language=en&format=json"
    );
    let body: serde_json::Value = agent.get(&url).call().ok()?.into_json().ok()?;
    parse_open_meteo_geocoding(&body)
}

fn parse_geojs_response(val: &serde_json::Value) -> Option<(f64, f64, String)> {
    let lat = val.get("latitude").and_then(|v| {
        v.as_str()
            .and_then(|s| s.parse::<f64>().ok())
            .or_else(|| v.as_f64())
    })?;
    let lon = val.get("longitude").and_then(|v| {
        v.as_str()
            .and_then(|s| s.parse::<f64>().ok())
            .or_else(|| v.as_f64())
    })?;
    let city = val
        .get("city")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| val.get("country").and_then(|v| v.as_str()))
        .unwrap_or("Local")
        .to_string();
    Some((lat, lon, city))
}

fn parse_open_meteo_geocoding(val: &serde_json::Value) -> Option<(f64, f64, String)> {
    let first = val.get("results")?.as_array()?.first()?;
    let lat = first.get("latitude")?.as_f64()?;
    let lon = first.get("longitude")?.as_f64()?;
    let city = first
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("Unknown")
        .to_string();
    Some((lat, lon, city))
}

fn parse_open_meteo_forecast(val: &serde_json::Value, city: &str) -> Option<WeatherStats> {
    let current = val.get("current")?;
    let temp_c = current.get("temperature_2m")?.as_f64()? as f32;
    let code = current
        .get("weather_code")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let is_day = current.get("is_day").and_then(|v| v.as_u64()).unwrap_or(1) != 0;

    Some(WeatherStats {
        temp_c,
        condition: wmo_weather_condition(code).to_string(),
        city: city.to_string(),
        is_day,
    })
}

/// Maps WMO weather interpretation codes (Open-Meteo) to concise labels.
pub fn wmo_weather_condition(code: u64) -> &'static str {
    match code {
        0 => "Clear",
        1 | 2 => "Partly Cloudy",
        3 => "Overcast",
        45 | 48 => "Fog",
        51 | 53 | 55 | 56 | 57 => "Drizzle",
        61 | 63 | 65 | 66 | 67 => "Rain",
        71 | 73 | 75 | 77 => "Snow",
        80..=82 => "Showers",
        85 | 86 => "Snow Showers",
        95 | 96 | 99 => "Thunderstorm",
        _ => "Cloudy",
    }
}

fn fetch_stocks_blocking(symbols: &[String]) -> Vec<StockQuote> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(4))
        .timeout_read(Duration::from_secs(5))
        .build();
    symbols
        .iter()
        .take(6)
        .filter_map(|raw| {
            let sym = raw.trim().to_ascii_uppercase();
            if sym.is_empty() {
                return None;
            }
            let encoded = url::form_urlencoded::byte_serialize(sym.as_bytes()).collect::<String>();
            let endpoint = format!(
                "https://query1.finance.yahoo.com/v8/finance/chart/{encoded}?interval=1d&range=2d"
            );
            let body: Option<serde_json::Value> = agent
                .get(&endpoint)
                .set("User-Agent", "RustWallpaper/2.1")
                .call()
                .ok()
                .and_then(|r| r.into_json().ok());
            let meta = body
                .as_ref()
                .and_then(|v| v.get("chart"))
                .and_then(|v| v.get("result"))
                .and_then(|v| v.get(0))
                .and_then(|v| v.get("meta"));
            let price = meta
                .and_then(|m| m.get("regularMarketPrice"))
                .and_then(|v| v.as_f64());
            let prev = meta
                .and_then(|m| {
                    m.get("chartPreviousClose")
                        .or_else(|| m.get("previousClose"))
                })
                .and_then(|v| v.as_f64());
            let change_pct = match (price, prev) {
                (Some(p), Some(pr)) if pr.abs() > 1e-9 => Some(((p - pr) / pr) * 100.0),
                _ => None,
            };
            Some(StockQuote {
                symbol: sym,
                price,
                change_pct,
            })
        })
        .collect()
}

fn fetch_custom_api_blocking(
    raw_url: &str,
    fields: &[crate::widgets::CustomApiField],
) -> Vec<CustomApiMetric> {
    if !(raw_url.starts_with("http://") || raw_url.starts_with("https://")) {
        return vec![CustomApiMetric {
            label: "Error".to_string(),
            value: "URL must be http(s)".to_string(),
        }];
    }
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(4))
        .timeout_read(Duration::from_secs(5))
        .redirects(3)
        .build();
    let resp = match agent.get(raw_url).call() {
        Ok(r) => r,
        Err(_) => {
            return vec![CustomApiMetric {
                label: "Status".to_string(),
                value: "Unreachable".to_string(),
            }];
        }
    };
    use std::io::Read;
    let mut buf = Vec::new();
    let mut limited = resp.into_reader().take((MAX_CUSTOM_API_BYTES + 1) as u64);
    if limited.read_to_end(&mut buf).is_err() || buf.len() > MAX_CUSTOM_API_BYTES {
        return vec![CustomApiMetric {
            label: "Error".to_string(),
            value: "Response too large".to_string(),
        }];
    }
    let json: serde_json::Value = match serde_json::from_slice(&buf) {
        Ok(v) => v,
        Err(_) => {
            return vec![CustomApiMetric {
                label: "Error".to_string(),
                value: "Invalid JSON".to_string(),
            }];
        }
    };
    fields
        .iter()
        .take(6)
        .map(|f| {
            let extracted = crate::widgets::extract_json_path(&json, &f.json_path)
                .unwrap_or_else(|| "—".into());
            let val = if f.suffix.is_empty() || extracted == "—" {
                extracted
            } else {
                format!("{extracted}{}", f.suffix)
            };
            CustomApiMetric {
                label: f.label.clone(),
                value: val,
            }
        })
        .collect()
}

fn check_services_blocking(services: &[crate::widgets::MonitoredService]) -> Vec<ServiceStatus> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(3))
        .timeout_read(Duration::from_secs(3))
        .redirects(3)
        .build();
    services
        .iter()
        .take(6)
        .filter(|s| !s.name.trim().is_empty() && !s.url.trim().is_empty())
        .map(|s| {
            let url = s.url.trim().to_string();
            let started = Instant::now();
            match agent.get(&url).call() {
                Ok(resp) => {
                    let code = resp.status();
                    ServiceStatus {
                        name: s.name.clone(),
                        url,
                        up: code < 400,
                        status_code: Some(code),
                        latency_ms: started.elapsed().as_millis().min(9999) as u32,
                    }
                }
                Err(ureq::Error::Status(code, _)) => ServiceStatus {
                    name: s.name.clone(),
                    url,
                    up: false,
                    status_code: Some(code),
                    latency_ms: started.elapsed().as_millis().min(9999) as u32,
                },
                Err(_) => ServiceStatus {
                    name: s.name.clone(),
                    url,
                    up: false,
                    status_code: None,
                    latency_ms: started.elapsed().as_millis().min(9999) as u32,
                },
            }
        })
        .collect()
}

fn fetch_text_limited(raw_url: &str) -> Option<String> {
    if !(raw_url.starts_with("http://") || raw_url.starts_with("https://")) {
        return None;
    }
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(4))
        .timeout_read(Duration::from_secs(5))
        .redirects(3)
        .build();
    let resp = agent.get(raw_url).call().ok()?;
    use std::io::Read;
    let mut buf = Vec::new();
    let mut limited = resp.into_reader().take((MAX_CUSTOM_API_BYTES + 1) as u64);
    if limited.read_to_end(&mut buf).is_err() || buf.len() > MAX_CUSTOM_API_BYTES {
        return None;
    }
    String::from_utf8(buf).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_stats_serde_roundtrip() {
        let stats = SystemStats {
            cpu_usage_pct: 23.5,
            cpu_brand: "Test CPU".to_string(),
            cpu_cores: 8,
            ram_used_gb: 8.2,
            ram_total_gb: 16.0,
            ram_pct: 51.25,
            gpu_usage_pct: Some(14.0),
            disk_used_gb: 120.0,
            disk_total_gb: 500.0,
            disk_pct: 24.0,
            net_down_kbps: 102.4,
            net_up_kbps: 12.8,
            uptime_secs: 3600,
            battery_pct: Some(85),
            on_battery: Some(false),
            weather: Some(WeatherStats {
                temp_c: 21.5,
                condition: "Clear".to_string(),
                city: "London".to_string(),
                is_day: true,
            }),
            ..Default::default()
        };

        let json = serde_json::to_string(&stats).expect("serialize");
        let parsed: SystemStats = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(stats, parsed);
    }

    #[test]
    fn format_duration_hm_formats_compactly() {
        assert_eq!(format_duration_hm(0), "0m");
        assert_eq!(format_duration_hm(45 * 60), "45m");
        assert_eq!(format_duration_hm(2 * 3600 + 15 * 60), "2h 15m");
        assert_eq!(format_duration_hm(3600 + 5 * 60 + 59), "1h 05m");
    }

    #[test]
    fn sampler_returns_valid_metrics() {
        let mut sampler = TelemetrySampler::new();
        let stats = sampler.sample();
        assert!(stats.cpu_cores >= 1);
        assert!(stats.ram_total_gb > 0.0);
        assert!(stats.cpu_usage_pct.is_finite());
        assert!(stats.ram_pct >= 0.0 && stats.ram_pct <= 100.0);
        assert!(stats.net_down_kbps.is_finite() && stats.net_down_kbps >= 0.0);
        assert!(stats.net_up_kbps.is_finite() && stats.net_up_kbps >= 0.0);
    }

    #[test]
    fn parse_geojs_and_open_meteo_payloads() {
        let geo = serde_json::json!({
            "latitude": "51.5074",
            "longitude": "-0.1278",
            "city": "London"
        });
        let (lat, lon, city) = parse_geojs_response(&geo).expect("geo");
        assert!((lat - 51.5074).abs() < 1e-4);
        assert!((lon + 0.1278).abs() < 1e-4);
        assert_eq!(city, "London");

        let geocoding = serde_json::json!({
            "results": [{ "name": "Tokyo", "latitude": 35.6895, "longitude": 139.6917 }]
        });
        let (tlat, tlon, tcity) = parse_open_meteo_geocoding(&geocoding).expect("geocoding");
        assert!((tlat - 35.6895).abs() < 1e-4);
        assert!((tlon - 139.6917).abs() < 1e-4);
        assert_eq!(tcity, "Tokyo");

        let forecast = serde_json::json!({
            "current": {
                "temperature_2m": 18.4,
                "weather_code": 2,
                "is_day": 1
            }
        });
        let w = parse_open_meteo_forecast(&forecast, "Tokyo").expect("forecast");
        assert!((w.temp_c - 18.4).abs() < 1e-4);
        assert_eq!(w.condition, "Partly Cloudy");
        assert_eq!(w.city, "Tokyo");
        assert!(w.is_day);
    }

    #[test]
    fn parse_typeperf_gpu_csv() {
        let sample = "\"(PDH-CSV 4.0) (UTC)(0)\",\"\\\\PC\\GPU Engine(pid_1_engtype_3D)\\Utilization Percentage\"\n\"12/09/2026 07:50:00.000\",\"12.500000\",\"4.250000\"\n";
        let pct = parse_typeperf_gpu_output(sample).expect("gpu pct");
        assert!((pct - 16.75).abs() < 1e-3);
    }

    #[test]
    fn capacity_formatter_switches_between_iec_and_si() {
        let bytes = 1_000_000_000_000u64; // 1 TB decimal = 0.909 TiB
        assert_eq!(format_capacity_bytes(bytes, true), "1000 GB");
        assert_eq!(format_capacity_bytes(bytes, false), "931 GiB");
        assert_eq!(format_capacity_bytes(512_000_000_000, true), "512 GB");
        assert_eq!(format_capacity_bytes(512_000_000_000, false), "477 GiB");
    }

    #[test]
    fn audio_device_snapshot_round_trips_through_json() {
        let snap = AudioDeviceSnapshot {
            id: "render-1".to_string(),
            name: "Speakers".to_string(),
            is_playback: true,
            volume_pct: 42,
            is_muted: false,
            is_default: true,
        };
        let json = serde_json::to_string(&snap).expect("serialize");
        let back: AudioDeviceSnapshot = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, snap);
        // Old telemetry payloads without the new fields still deserialize.
        let legacy = r#"{"name":"Headset"}"#;
        let parsed: AudioDeviceSnapshot = serde_json::from_str(legacy).expect("legacy");
        assert_eq!(parsed.name, "Headset");
        assert!(!parsed.is_playback);
    }
}
