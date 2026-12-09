# RustWallpaper Companion - Browser Extension (v1.1.0)

The **RustWallpaper Companion** (Manifest V3) sends animated live wallpapers, HTML5 web videos (MP4, WebM), GIFs, and HD images from your browser directly to your **RustWallpaper** desktop engine in one click.

---

## Features

- **Detected Media Scanner**: Automatically lists videos, Pinterest pins, Steam Workshop previews, OpenGraph/JSON-LD streams, and HD images on the current tab with one-click **Apply** or **Save**.
- **Floating Hover Badges**: Offers a `Set as Wallpaper` button over web videos, HD images, Pinterest pins, Steam Workshop items, TikTok, Instagram Reels, and Reddit posts — with global and per-site toggles in the popup.
- **Quick Playback Controls**: Pause, Resume, Mute, Unmute, Next Wallpaper, and Target Monitor selection directly from the popup.
- **Context Menu Integration**: Right-click any video, image, or link and choose:
  - `RustWallpaper: Set as Live Wallpaper` -> `Apply to Desktop Wallpaper`
  - `RustWallpaper: Set as Live Wallpaper` -> `Apply to Primary Monitor Only`
  - `RustWallpaper: Set as Live Wallpaper` -> `Save to Library Only`
- **Recent Wallpapers**: View and re-apply up to 20 recent wallpapers, or clear history at any time.
- **Toast & Badge Feedback**: Bottom-right in-page status toast notifications plus toolbar `OFF` badge when the desktop daemon is offline.

---

## How to Install (Google Chrome, Microsoft Edge, Brave, Opera)

1. Open your browser's extensions management page (`chrome://extensions`, `edge://extensions`, or `brave://extensions`).
2. Enable **Developer mode**.
3. Click **Load unpacked** and select:
   ```text
   <repo-root>\extensions\chrome
   ```
   (or from the distribution folder `dist\extension\unpacked`)

---

## Packaging

- **Chrome Web Store ZIP** (strips `"key"` and packs only runtime files):
  ```powershell
  python scripts/package-extension.py --cws-zip dist/RustWallpaper-ChromeWebStore-1.1.0.zip
  ```
- **Signed CRX3** (uses `RUST_WALLPAPER_EXTENSION_KEY`, `%APPDATA%\RustWallpaper\keys\chrome-extension.pem`, or `extensions/chrome.pem`):
  ```powershell
  python scripts/package-extension.py
  ```

---

## How It Works

1. **RustWallpaper Desktop Engine** runs a loopback HTTP server strictly on `127.0.0.1:24242` with Bearer token authentication.
2. Triggering **Apply** or **Save** sends the media URL to `/api/wallpaper` (or playback commands to `/api/action`).
3. All processing happens locally on your machine with zero external telemetry or cloud dependencies.
