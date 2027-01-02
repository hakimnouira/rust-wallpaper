<div align="center">

# 🎬 RustWallpaper

### *Ultra-Low Overhead, Multi-Monitor Windows Live Wallpaper Engine written in pure Rust.*

[![Rust](https://img.shields.io/badge/Rust-1.89%2B-orange.svg?style=for-the-badge&logo=rust)](https://www.rust-lang.org)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%2F%2011%20x64-0078D6.svg?style=for-the-badge&logo=windows)](https://microsoft.com/windows)
[![Engine](https://img.shields.io/badge/Engine-MPV%20%2B%20GPU%20Decoders-purple.svg?style=for-the-badge)](https://mpv.io)
[![UI](https://img.shields.io/badge/GUI-egui%200.29%20%2B%20OpenGL-blueviolet.svg?style=for-the-badge)](https://github.com/emilk/egui)
[![IPC](https://img.shields.io/badge/IPC-Win32%20Named%20Pipes-success.svg?style=for-the-badge)]()
[![License](https://img.shields.io/badge/License-MIT%20%2F%20Apache--2.0-blue.svg?style=for-the-badge)](LICENSE)

<br/>

**RustWallpaper** is a high-performance Windows desktop wallpaper engine built from the ground up in Rust. It re-parents hardware-accelerated video streams directly behind Windows desktop icons using native Win32 `WorkerW` / `Progman` hooks—including full **Windows 11 24H2/25H2 Raised Desktop** support—and applies static images natively via Windows `IDesktopWallpaper` (`0 MB` daemon RAM, `0%` GPU). It delivers butter-smooth 60+ FPS video playback with minimal RAM (`11.96 MB` daemon / `39.12 MB` `--tray` UI), a lean **9-tab control panel** (`Overview`, `Library`, `Browse`, `Monitors`, `Widgets`, `Windhawk`, `Extension`, `Appearance`, `Settings`), a **studio-grade `tiny-skia` + `resvg` vector widget engine** with **13 declarative scene packs** and **non-blocking background preview workers**, a **paginated Windhawk Mods browser** (`Ctrl+9`) ranked like windhawk.net, **macOS Desktop Layout Mode**, and a **v1.5.4** browser companion extension with **VisualSkins & GitHub widget pack import**.

[Home Page](https://hakimnouira.github.io/rust-wallpaper/) • [Installation Guide](INSTALLATION.md) • [Web Install Page](https://hakimnouira.github.io/rust-wallpaper/install.html) • [Latest Release](https://github.com/hakimnouira/rust-wallpaper/releases/latest) • [Features](#-key-features) • [Screenshots](#-screenshots) • [Architecture](#-architecture) • [Quick Start](#-quick-start) • [Browser Extension](#-browser-companion-extension) • [Building](#-building-from-source)

---

</div>

## 🖼️ Screenshots

<div align="center">

### Minimalist Command Library, Per-Monitor Assignment & Active Displays
![RustWallpaper Library](docs/screenshots/02_library.png)

</div>

<br/>

| ◈ Engine Overview & Diagnostics | ▣ Per-Monitor Wallpaper Picker & Topology |
|:---:|:---:|
| ![Overview](docs/screenshots/01_overview.png) | ![Monitors](docs/screenshots/04_monitors.png) |

| 🕒 37 Native Desktop Widgets & Eww Studio | 🌐 Zero-RAM Browse Site Launcher |
|:---:|:---:|
| ![Widgets](docs/screenshots/07_widgets.png) | ![Browse](docs/screenshots/03_browse.png) |

| 🎨 Live UI Theming & Appearance | ⚙️ Resource Usage, Memory Trim & Settings |
|:---:|:---:|
| ![Appearance](docs/screenshots/05_appearance.png) | ![Settings](docs/screenshots/06_settings.png) |

---

## ✨ Key Features

### 🖥️ Native Win32 Desktop Re-Parenting (Windows 10 & 11 24H2/25H2)
- Hooks seamlessly behind Windows desktop icons via `WorkerW` / `Progman` message pump injection, including **Windows 11 24H2/25H2 Raised Desktop** (`SHELLDLL_DefView` under `Progman`) support.
- Preserves full icon interactivity, desktop selection rectangles, context menus, and multi-monitor coordinates.
- Automatic recovery when Windows Explorer restarts or monitor resolutions change.

### 🎨 Studio-Grade Widget Engine, Scene Gallery & Windhawk Mods (`v2.1.0`)
- **Vector Rendering with `tiny-skia` + `resvg` + Bundled OFL Fonts:** Native widgets and declarative scenes render through [studio_gfx.rs](crates/wallpaper-windows/src/studio_gfx.rs) and [eww_renderer.rs](crates/wallpaper-windows/src/eww_renderer.rs) with bundled **Inter**, **Inter Display**, and **JetBrains Mono** weights, embedded **Lucide SVG icons** (zero missing-glyph boxes), 4px concentric grid snapping, soft drop shadows, **Off / Acrylic / Mica** backdrop modes, wallpaper auto-theming, adaptive ink contrast, and clipped ambient glow.
- **13 Built-In Scene Packs & Responsive Scene Gallery:** Full desktop layouts inspired by **Tokyo Night**, **Axarva**, **adi1090x Nord**, **Noctalia**, **Material**, **Atrium Glass**, **Yasb**, **Studio Glass**, and **DeskGlaze**, stored as editable JSON specs in [`crates/wallpaper-core/assets/scenes/`](crates/wallpaper-core/assets/scenes). The Scene Gallery renders in a responsive vertical-card grid with search, tag chips, static-RAM badges (`≈ XX MB`), truncated titles, and live composite previews.
- **Interactive Desktop Widgets (Even When Locked):** Native interactive controls, sliders, media buttons, and declarative `action` regions respond to clicks while locked (dragging/resizing stay locked, empty space stays click-through), with `IDC_HAND` hover cursors, hover glow, and press feedback over cached bitmaps.
- **Lag-Free Async Previews:** Dedicated **`widget-preview-worker`** and **`scene-preview-worker`** background threads share a single `Arc<OverlayFonts>` instance; off-screen widget cards and Mac bar/dock previews are viewport-culled so opening the **Widgets** tab (`Ctrl+5`) is instant, custom widget file timestamps are cached (5s), and desktop shortcut scanning runs in the background.
- **Windhawk Mods Browser (`Ctrl+9`):**
  - Fetches and caches the live official catalog (`https://mods.windhawk.net/catalog.json`, 1,150+ mods) asynchronously on tab open.
  - **Paginated to 30 mods per page** (`« First`, `‹ Prev`, page numbers, `Next ›`, `Last »`), with instant search, category chips, and `Installed only` filtering.
  - **Ranked like windhawk.net:** Defaults to **`Windhawk Rank (Downloads × ★)`** (`defaultSorting`), plus **`Most Downloaded`**, **`Top Rated (★)`**, **`Trending`**, **`Recently Updated`**, and **`Name (A–Z)`** with `#rank` badges on every card.
  - **Rich Preview Modal:** Click any mod card (or **Preview**) to lazily load its `// ==WindhawkModReadme==` markdown and up to 4 HTTPS preview screenshots (resized and texture-capped for low RAM), alongside metadata, targets, architectures, and links.
  - **Safe Official Install Bridge:** Detects Windhawk across `HKLM`, `WOW6432Node`, and `HKCU`, plus `windhawk://` URI registration. Supports 1-click **Install / Upgrade to Windhawk 2.0** (downloads official `ramensoftware/windhawk` 2.x setup), direct **`windhawk-cli.exe`** install/enable/disable/remove with UAC prompts on Windhawk 2.0+, **`windhawk://mods/<id>`** opening when registered, and clipboard-copy + launch fallback on Windhawk 1.7.3.
- **Automatic Library Deduplication & Clean Title Truncation:** Importing an already-known file reuses its existing library entry without duplicates (preserving favorites and upgrading bare numeric stems to descriptive titles), legacy duplicates are merged automatically on startup, and long web-scraped titles are cleanly ellipsized with full-title hover tooltips.
- **Per-Monitor Customization (`Monitor 1` vs `Monitor 2`):** Assign completely different wallpapers to each screen via the **Assign Target** pill bar and **`M1`/`M2` hover pills** in Library, or pick directly from the inline **Wallpaper** dropdown and mini-preview on every display card in **Monitors**.
- **Wallpaper-Audio-Free Widgets:** The **Audio Visualizer** uses Windows WASAPI process-tree exclusion (`PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE`) and **Media Now Playing** filters out embedded `mpv.exe` / daemon sessions — so widgets react only to your music/browser/game audio, never wallpaper loops.
- **Zero-RAM `Browse` Site Launcher:** Dedicated **Browse** tab listing verified extension-ready sources (**DesktopHut**, **MotionBGs**, **MyLiveWallpapers**, **MoeWalls**, **Wallhaven**, **Pixabay**, and **VSThemes Icon Packs**) — opens your default browser (or isolated extension browser) with **0 MB** embedded WebView overhead.
- **Fast Cold Boot & Safe Storage Cleanup:** Parallel daemon boot, lazy disk/network/GPU telemetry, and immediate `--tray` working-set trim (`8.72 MB` daemon / `31.42 MB` `--tray` UI), plus 1-click **Clean Temp & Orphaned Files** in Settings to purge unreferenced downloads, orphaned thumbnails, stale streams, and old logs without touching active library wallpapers.
- **37 Native Floating Widgets with Live Previews & `Rust Native` / `HTML+CSS` Toggle:**
  - **Core Suite (17):** `Clock & Date`, `System Monitor`, `Weather`, `Uptime & Battery` (enriched with ETA, charge rate watts, and battery saver status), **Apple Music-style `Media Now Playing`** (adaptive album-art glow, click-to-seek, vector transport icons, animated equalizer, expanded/compact pill modes), `Audio Visualizer`, `Mini Calendar`, `Quick Notes & To-Do`, `Pomodoro Timer`, `Drives & Network`, `Greeting`, `Quick Search`, `Stocks Ticker`, `Custom JSON API` (with Eww-style `| round` / `| upper` / `| pct` pipes), `Service Monitor`, `RSS / News Feed`, and `Calendar Events (iCal)`.
  - **Open-Source Inspired Suite (+20):**
    - **Eww / Tokyo / Axarva / adi1090x:** `Circular Rings`, `Live Graph`, `Bento Dashboard`, **`Tokyo 2×2 Radial`**, **`Axarva Sliders`**, **`Arin Dock Bar`**, plus **3 full multi-panel dashboards** (**`Full Tokyo Dashboard`**, **`Full Axarva Sidebar`**, **`Full Nord Dashboard`**).
    - **DeskGlaze:** `Habit Gauges`, `Dynamic Island`, **`DeskGlaze Glass Clock`**, and **`DeskGlaze Workbench`**.
    - **Way-Edges:** `Volume Slider`, `Mic Volume Slider`, `Brightness Slider` (WMI), and **`Quick Actions`** (`LOCK`, `MUTE`, `SNIP`, `ICONS`).
    - **Zebar:** `Audio Devices` (endpoint volume/mute & default switcher), `Keyboard Layout` (also shown as a pill in the macOS Top Bar), and `Virtual Desktops`.
  - **Live Pixel-Accurate Previews & Responsive UI:** Every card shows a cached `PREVIEW` / `LIVE` render inside a bounded left-aligned box (no horizontal clipping on narrow windows), with an **`Eww`** category filter tab and a scrollable **Overview** page.
  - **Eww Layout / CSS Studio & Engine Switcher:** Toggle **`Rust Native (Low RAM)`** vs **`HTML / CSS (Web)`**, edit colors, `border-radius`, borders, `leaf_corners`, spacing, fonts, and live `{tokens}` in `%LOCALAPPDATA%\RustWallpaper\custom_widgets\<id>.json`, or export standalone HTML5/CSS3 widgets (`backdrop-filter: blur`, Flexbox, SVG rings) to `%LOCALAPPDATA%\RustWallpaper\html_widgets\`.
  - **Imported Widget Packs (VisualSkins & GitHub):** Safe ZIP extractor supporting Rainmeter **`.rmskin`** (incl. footer + `RMSKIN.ini`), **Zebar `zpack.json`**, **HTML/CSS bundles**, and **GitHub repo archives** (single-root stripping, strict zip-slip & size/count caps), managed in the **Widgets** tab (`Import Archive…`, `Open`, `Apply as Web Wallpaper`, `Delete`).
- **Desktop Infrastructure & Recovery:** DWM compositor pacing (`pace.rs`), curve-based edge/hover motion (`edge_motion.rs`), Win32 `SHAppBarMessage` work-area reservation (`app_bar.rs`), on-demand Windows Core Audio control with 25 ms debouncing (`system_audio.rs`), desktop icon position snapshot/restore, and offline recovery (`wallpaper-cli restore`).
- **Complete macOS Desktop Layout Mode (Top Dock + 60 FPS Animations):** Floating **Top-mounted macOS Glass Dock** (real extracted Windows icons, 60 FPS parabolic neighbor wave magnification, click-bounce, tooltip fade, cubic slide-in, and switchable Top/Bottom position), **macOS Top Menu Bar** (live active window title, `RustWallpaper` & `Icons` pills, CPU/RAM, Battery & Clock), automatic bottom Windows Taskbar hide with **guaranteed safe auto-restore on exit**, and fullscreen auto-hide.
- **Custom App Group Desktop Widgets:** Create unlimited named floating desktop folders (Fences / macOS App Library style) with live corner drag-resize & scroll-zoom, hover highlight, launch pulse animation, real extracted icons, custom icon overrides, `2–6` columns, **1-Click Import Desktop Shortcuts**, and 16px snap-to-grid.
- **Desktop & Widget Icon Customizer + VSThemes Icon Pack Import:** Swap Windows System Icons (`This PC`, `Recycle Bin`, `User Folder` with 1-click **Restore Windows Defaults**) and `.lnk` desktop shortcuts with `.png`/`.jpg`/`.ico`, built-in **128×128 Squircle Icon Packs** (`MacOsGlass`, `MinimalWhite`, `NeonDark`), or imported **VSThemes / `.zip` / `.rar` / `.7z` Icon Packs** (smart auto-match, 24-per-page lazy-loaded gallery picker, and backup-backed restore), plus Explorer icon size presets (`Small` / `Medium` / `Large`).
- **Low-RAM Trim, Live Resource Monitor & Clean Quit with Auto-Restore:** Live **Resource Usage & Memory Control** in Settings (Daemon RAM, UI RAM, Active Players RAM, GPU Textures) with 1-click **Trim RAM Now** (`K32EmptyWorkingSet`), zero-idle daemon tick optimization, GPU texture eviction when minimized to Tray, and **Clean Quit** (clicking `X`, Tray Quit, or Settings Quit cleanly shuts down both UI and daemon and automatically restores hidden Desktop Icons and Windows Taskbar).
- **7 Switchable Theme Presets & Per-Widget Designer:** Choose between **Frosted Glass**, **Editorial Minimal**, **Neon HUD**, **Tokyo Night**, **Axarva Velvet**, **Adi Paper**, and **DeskGlaze Paper** (with 1-click **Apply Palette**), plus per-widget **Customize Style (Eww Designer)** overrides (corner radius `0–32 px`, border width `0–4 px`, custom background hex, custom title, `0.50×–2.50×` scale, opacity, accent color, and `16px` snap-to-grid), global **Light/Dark** mode, **Lock All / Unlock All**, and **Smart Clock Auto-Hide**.

### ⚡ Native OpenGL 3.3 4K Scene Engine & Ultra-Low Resource Usage
- **Zero-Browser 4K Scene Renderer (`rust-gl-scene`):** Compiled `scene.pkg` 4K wallpapers run directly inside an in-process pure-Rust OpenGL 3.3 (`glow` + Win32 `wgl`) engine — cutting multi-monitor wallpaper renderer RAM from **913 MB** (2× Chromium kiosk processes) down to **230.5 MB** (**74.8% reduction**) with **0** background browser processes and **~0.17% CPU** when paused (`Condvar` sleep).
- **Hardware Acceleration (DXVA2 / D3D11VA):** Offloads 100% of video decoding to your GPU, keeping CPU usage near 0%.
- Supports all modern formats: **4K `.pkg` Scenes, MP4, WebM, MKV, AVI, MOV, and animated GIFs**.

### 🙈 Hide Desktop Icons & 🚀 Start on Windows Boot
- **Hide Icons on Desktop (`Alt + H`):** 1-click toggle in the top bar, Widgets tab, Settings, and System Tray — with optional **Auto-hide when wallpaper is active** and **Safe auto-restore on exit**.
- **Complete Start on Boot:** Launches silently in the Windows System Tray (`--tray`) with configurable **Startup Delay (`0–30s`)** and a built-in checkbox in `RustWallpaper-Setup.exe`.

### 🎛️ Wallpaper Engine-Style Performance Controls
- **Framerate Limiter:** Cap rendering at `15 FPS (Battery Saver)`, `24 FPS (Cinematic)`, `30 FPS (Balanced)`, `45 FPS`, `60 FPS (Ultra)`, or `Uncapped (Native)`.
- **Demuxer RAM Cache:** Allocate `32 MB (Low RAM)`, `64 MB (Standard)`, `128 MB (High Perf)`, or `256 MB (Ultra Seek)` for instant loop restarts without disk hits.
- **Video Scaling Filters:** Choose between `Bilinear (Low CPU)`, `Spline36 (Balanced / Sharp)`, or `EWA Lanczos (High Quality)`.
- **Intelligent Fullscreen Automation:** Auto-pauses video playback when 3D games or full-screen applications are focused, freeing up 100% GPU/CPU power.
- **System Event Awareness:** Automatically pauses on Windows Lock (`Win+L`), display sleep, or system suspend.

### 🌐 Browser Companion Extension v1.5.4 (Chrome, Edge, Brave)
- **VisualSkins & GitHub Widget Pack Import:** Detects direct `.rmskin` downloads on **VisualSkins** (`visualskins.com/skin/*`, reading `href` directly to avoid ad overlays) and `.rmskin`/`.zip` release assets or widget repos (**Rainmeter**, **Zebar**, `zpack.json`, `desktop-widget`) on **GitHub**, forwarding them to auth-gated `/api/widget-pack` endpoints. Completed With auto-import turned on in the popup (it is off by default), completed `.rmskin` downloads are imported via `chrome.downloads.onChanged`.
- **Full-Quality 4K/HD Direct Capture + Browser Fallback:** Extracts real 4K/HD download links on **MotionBGs** (`/dl/4k/`, `/dl/hd/`) and **MyLiveWallpapers** (`data-downloadurl` desktop `.zip` / mobile `.mp4`), plus DesktopHut-style **"Set in RustWallpaper"** buttons on **Pixabay** and **Wallhaven** detail pages, with automatic browser-download fallback and optional auto-import (off by default) for `.zip` and `.mp4`/`.webm` downloads from trusted wallpaper hosts.
- **Automatic Wallpaper & Icon Pack Import + Optional Cleanup:** When you download a live wallpaper `.zip`/`.mp4` (DesktopHut, MotionBGs, MyLiveWallpapers, MoeWalls, Pixabay) or an icon pack archive (`.zip`/`.rar`/`.7z` from VSThemes, icon-icons, Icons8, Flaticon, DeviantArt), the extension automatically detects the download or offers a 1-click **Import Icon Pack to RustWallpaper** button, imports it locally, and optionally deletes the source archive after import.
- **Page Media Scanner & 1-Click Buttons:** Detects videos, animated GIFs, `.zip`/`.mp4` wallpaper downloads, and HD images across **DesktopHut, MotionBGs, MyLiveWallpapers, MoeWalls, Wallhaven, Pixabay, TikTok, Instagram, Reddit, and YouTube**.
- **Toolbar Playback Controls:** Pause/Resume, Mute/Unmute, Next Wallpaper, and target monitor selection (`All` / `Primary`) directly from the extension popup.
- **Localhost Loopback & Privacy:** Communicates strictly on-device with `127.0.0.1:24242` ([Privacy Policy](https://hakimnouira.github.io/rust-wallpaper/privacy.html)) and ships with a ready-to-submit [Chrome Web Store kit](CHROMEWEBSTORE.md).

### 🔄 Rotation Playlists & Global Hotkeys
- **Auto-Cycle Playlists:** Automatically rotates desktop wallpapers on configurable intervals (`1m`, `5m`, `15m`, `30m`, `1h`).
- **Global Hotkeys:**
  - `Alt + W` — Instantly skip to the Next Wallpaper.
  - `Alt + M` — Master Audio Mute toggle.
- **Independent Audio:** Per-monitor volume controls and global master volume sliders.

---

## 🏛️ Architecture

RustWallpaper follows a strictly decoupled, service-oriented client/server architecture connected by versioned Win32 Named Pipes:

```mermaid
graph TD
    subgraph Browser["Browser Integration"]
        Ext["Chrome / Brave Extension"] -->|"HTTP REST API :24242"| WebBridge["Web API Bridge"]
    end

    subgraph Client["Client Application"]
        UI["wallpaper-ui.exe<br/>Modern egui GUI Panel"] <-->|"Named Pipe IPC"| Pipe["Named Pipe: rust-wallpaper-ipc"]
        Tray["System Tray Icon<br/>Global Hotkeys"] --> UI
    end

    subgraph Engine["Background Engine"]
        WebBridge --> Daemon
        Pipe <--> Daemon["wallpaper-daemon.exe<br/>Runtime Supervisor"]
        Daemon --> DB[("SQLite Library<br/>library.db")]
        Daemon --> EvWatcher["Win32 Event Listener<br/>Lock / Sleep / Fullscreen"]
        Daemon --> Topology["Monitor Lifecycle Manager"]
        Topology --> Host["Desktop Host<br/>WorkerW / Progman Hooks"]
        Topology --> MPV["MPV Video Players<br/>Child Subprocesses / IPC"]
    end

    Host -.-> Screen(("Desktop Background"))
    MPV -.-> Screen
```

### Workspace Crates

| Crate / App | Type | Description |
|:---|:---:|:---|
| [`wallpaper-daemon`](apps/wallpaper-daemon) | Binary | Core background supervisor, Win32 window re-parenting, monitor lifecycle, scene actions (`scene_actions.rs`), and IPC server. |
| [`wallpaper-ui`](apps/wallpaper-ui) | Binary | Hardware-accelerated egui control panel (9 tabs incl. `Widgets` & `Windhawk`), async preview workers, and system tray integration. |
| [`wallpaper-installer`](apps/wallpaper-installer) | Binary | High-speed, dependency-free Win32 setup wizard with clean uninstall support. |
| [`wallpaper-cli`](apps/wallpaper-cli) | Binary | Lightweight CLI including offline emergency recovery (`wallpaper-cli restore`). |
| [`wallpaper-core`](crates/wallpaper-core) | Library | Domain models, SQLite database, telemetry, 13 scene JSON packs (`assets/scenes/`), Eww layout/HTML engine (`eww_layout.rs`), Windhawk catalog & README parser (`windhawk.rs`), and widget/icon pack importers (`widget_packs.rs`). |
| [`wallpaper-windows`](crates/wallpaper-windows) | Library | Win32 bindings, `WorkerW` discovery, `studio_gfx.rs` (`tiny-skia` + `resvg` vector renderer), bundled OFL fonts (`assets/fonts/`), `eww_renderer.rs`, Windhawk install/CLI bridge (`windhawk.rs`), AppBar (`app_bar.rs`), Core Audio (`system_audio.rs`), brightness/virtual-desktop helpers, compositor pacing (`pace.rs`), and MPV supervision. |
| [`wallpaper-protocol`](crates/wallpaper-protocol) | Library | Zero-overhead, versioned request/response contract over Win32 Named Pipes. |
| [`extensions/chrome`](extensions/chrome) | Extension | Chromium Manifest V3 companion extension for one-click web video capturing. |

---

## 🚀 Quick Start

### Option 1: One-Click Windows Installer (Recommended)

1. Download `RustWallpaper-<version>-Setup.exe` from the [latest release](https://github.com/hakimnouira/rust-wallpaper/releases/latest).
2. Double-click the installer, choose your installation directory (defaults to `%LOCALAPPDATA%\Programs\RustWallpaper`), and finish the setup wizard (automatically installs MPV, FFmpeg, and the unpacked browser extension (load it yourself from your browser’s extensions page)).
3. Launch **Rust Wallpaper** from your Start Menu or Desktop shortcut!

### Option 2: Portable Mode

Download `RustWallpaper-<version>-windows-x64.zip` from the same page, extract it anywhere and run `RustWallpaper.exe` directly without modifying Start Menu shortcuts.

---

## 🌐 Browser Companion Extension

The **v1.5.4** companion extension (`extensions/chrome/`) enables one-click wallpaper capture, **VisualSkins `.rmskin` & GitHub widget pack import**, optional auto-import of live-wallpaper & icon pack archives (off by default), active-tab media scanning, and desktop playback controls from **Brave, Chrome, Edge, Opera, and Vivaldi**.

### Setup Options in Brave, Chrome, or Edge

1. **Isolated Profile Launch / Auto-Configure:** Open **RustWallpaper → Extension** and click **`🚀 Launch Isolated Profile`** (runs a clean browser profile with the extension preloaded) or **`⚡ Auto-Configure Shortcuts`**.
2. **2-Click Load Unpacked:** Open `chrome://extensions` (`brave://extensions` or `edge://extensions`), enable **Developer mode**, click **Load unpacked**, and select `%LOCALAPPDATA%\RustWallpaper\extension` (or `dist\extension\unpacked\`).
3. **Chrome Web Store Submission Kit:** Ready-to-publish store listing, permissions justifications, store graphics (`extensions/store-assets/`), and clean CWS ZIP packager (`--cws-zip`) are documented in [`CHROMEWEBSTORE.md`](CHROMEWEBSTORE.md) and [`docs/privacy.html`](docs/privacy.html).

---

## 🛠️ Building from Source

### Prerequisites

- **Rust:** Stable toolchain 1.89+ (`rustup default stable`)
- **Windows:** Windows 10 or 11 (64-bit)
- **C++ Build Tools:** Visual Studio C++ Build Tools or MinGW-w64
- **MPV Binaries:** Extract `mpv.exe` and `mpv-2.dll` to `%USERPROFILE%\.mpv` or beside the binaries.

### Compilation

```powershell
# Clone the repository
git clone https://github.com/hakimnouira/rust-wallpaper.git
cd rust-wallpaper

# Compile in release mode with Link-Time Optimization (LTO)
cargo build --release --workspace

# Run daemon and UI
cargo run --release -p wallpaper-daemon
cargo run --release -p wallpaper-ui
```

### Automated Production Build & Packaging

To compile optimized binaries, strip symbols, bundle MPV, package the browser extension, and generate the setup executable:

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\build-production.ps1
```

All distribution artifacts are written to `dist/`.

---

## ⌨️ Keyboard Shortcuts & Controls

| Shortcut | Action | Scope |
|:---:|:---|:---:|
| <kbd>Ctrl</kbd> + <kbd>1</kbd>–<kbd>9</kbd> | Switch pages (`1` Overview, `2` Library, `3` Browse, `4` Monitors, `5` Widgets, `6` Extension, `7` Appearance, `8` Settings, `9` Windhawk) | Active UI Window |
| <kbd>Ctrl</kbd> + <kbd>K</kbd> | Focus **Command Search / Paste Video URL** bar | Active UI Window |
| <kbd>Alt</kbd> + <kbd>W</kbd> | Skip to **Next Wallpaper** in rotation | Global (System-wide) |
| <kbd>Alt</kbd> + <kbd>M</kbd> | Toggle **Master Audio Mute** | Global (System-wide) |
| <kbd>Esc</kbd> | Close control panel to System Tray | Active UI Window |
| <kbd>F5</kbd> | Refresh library & re-scan monitors | Active UI Window |

---

## ⚙️ Configuration & Data Storage

RustWallpaper stores persistent state in standards-compliant Windows directories:

- **Database & Settings:** `%LOCALAPPDATA%\RustWallpaper\library.db` (SQLite)
- **Thumbnails Cache:** `%LOCALAPPDATA%\RustWallpaper\thumbnails\`
- **Daily Diagnostic Logs:** `%LOCALAPPDATA%\RustWallpaper\logs\daemon.YYYY-MM-DD.log`
- **Companion Extension:** `%LOCALAPPDATA%\RustWallpaper\extension\`
- **Custom Eww / HTML Widgets:** `%LOCALAPPDATA%\RustWallpaper\custom_widgets\` and `html_widgets\`
- **Imported Widget Packs:** `%LOCALAPPDATA%\RustWallpaper\imported_widgets\`

---

## 📄 License

This project is dual-licensed under either of:

- **MIT License** ([LICENSE-MIT](LICENSE-MIT) or [http://opensource.org/licenses/MIT](http://opensource.org/licenses/MIT))
- **Apache License, Version 2.0** ([LICENSE-APACHE](LICENSE-APACHE) or [http://www.apache.org/licenses/LICENSE-2.0](http://www.apache.org/licenses/LICENSE-2.0))

at your option.

---

<div align="center">
<sub>Crafted with ❤️ in Rust for Windows enthusiasts.</sub>
</div>

## Privacy

If a weather widget is enabled without a city, the app sends a request to `get.geojs.io`, which sees your IP address, to estimate your location. Set a city to avoid this.
