# Chrome Web Store Listing — RustWallpaper Companion

> Last Updated: 2026-12-09

## Store Listing

**Extension Name**
RustWallpaper Companion

**Short Description**
Turn any web video, GIF, or HD image into a live Windows desktop wallpaper in one click with RustWallpaper.

**Detailed Description**
RustWallpaper Companion connects your browser to the RustWallpaper Windows desktop app so you can turn videos, animated GIFs, and high-resolution images from the web into live desktop wallpapers in one click.

Hover over any supported video or artwork to reveal a clean Set as Wallpaper button, or open the extension popup to scan all media on the current tab, preview detected items, and apply them to all monitors or your primary display. When you download a wallpaper ZIP package from sites like DesktopHut, RustWallpaper Companion automatically detects the finished download, extracts the video or artwork inside, and imports or applies it on your desktop. You can also save media to your local RustWallpaper library without changing your current wallpaper, paste any direct media URL, and control desktop playback (pause, resume, mute, unmute, or skip to the next wallpaper) right from the toolbar.

How to use it: Install the RustWallpaper Windows desktop app and launch it so it runs in the background. Browse Pinterest, DesktopHut, TikTok, Instagram, Reddit, Wallhaven, or any page with videos or HD images, then click the Set as Wallpaper badge, download a wallpaper ZIP, or open the RustWallpaper Companion popup to apply or save media to your desktop.

Privacy and local-only operation: RustWallpaper Companion communicates exclusively with the RustWallpaper app running on your own Windows PC (127.0.0.1:24242). It does not collect analytics, track browsing history, inject ads, or send any data to external servers.

Support and feedback: Report issues or request features at https://github.com/hakimnouira/rust-wallpaper/issues.

**Category**
Photos

**Single Purpose**
Detects videos, GIFs, and high-resolution images on web pages and sends them to the local RustWallpaper desktop app to apply as Windows wallpapers.

**Primary Language**
English

## Graphics & Assets

| Asset | Dimensions | Status | Filename |
|-------|-----------|--------|----------|
| Store Icon [REQUIRED] | 128×128 PNG | ✅ Ready | `extensions/chrome/icons/icon-128.png` |
| Screenshot 1 [REQUIRED] | 1280×800 PNG | ✅ Ready | `extensions/store-assets/screenshot-1-popup-scanner-1280x800.png` |
| Screenshot 2 [RECOMMENDED] | 1280×800 PNG | ✅ Ready | `extensions/store-assets/screenshot-2-hover-apply-1280x800.png` |
| Screenshot 3 [RECOMMENDED] | 1280×800 PNG | ✅ Ready | `extensions/store-assets/screenshot-3-desktop-companion-1280x800.png` |
| Small Promo Tile [RECOMMENDED] | 440×280 PNG | ✅ Ready | `extensions/store-assets/promo-small-440x280.png` |

### Screenshot Notes
- `screenshot-1-popup-scanner-1280x800.png`: Shows the v1.1.0 popup scanning a live page for videos, GIFs, and HD images with one-click Apply/Save buttons and quick playback controls.
- `screenshot-2-hover-apply-1280x800.png`: Demonstrates the in-page hover "Set as Wallpaper" badge and bottom-right confirmation toast on a media gallery page.
- `screenshot-3-desktop-companion-1280x800.png`: Highlights the browser-to-desktop workflow showing a web video applied as a live Windows desktop wallpaper via the local RustWallpaper engine.

## Permissions Justification

| Permission | Type | Justification |
|------------|------|---------------|
| `contextMenus` | permissions | Adds right-click menu options ("Apply to Desktop Wallpaper", "Apply to Primary Monitor", and "Save to Library Only") on videos, images, and links. |
| `notifications` | permissions | Displays confirmation or error notifications when a wallpaper is applied or saved from a right-click context menu action. |
| `storage` | permissions | Saves user preferences (hover badge toggle, per-site disable list, target monitor) and the last 20 applied wallpaper entries locally in the browser. |
| `alarms` | permissions | Periodically checks whether the local RustWallpaper desktop app is online on `127.0.0.1:24242` and updates the toolbar badge accordingly. |
| `activeTab` | permissions | Reads the active tab's URL and triggers an on-demand media scan when the user opens the extension popup and clicks Scan/Rescan. |
| `webRequest` | permissions | Detects direct video stream URLs (such as MP4/WebM/HLS streams) loaded by media players on the active tab so they appear in the popup scanner. |
| `downloads` | permissions | Detects when a user completes a wallpaper `.zip` download (such as a DesktopHut live wallpaper archive) and notifies the local RustWallpaper app on `127.0.0.1:24242` to extract and import the wallpaper automatically. |
| `http://127.0.0.1:24242/*` | host_permissions | Sends user-selected media URLs and playback control commands (pause, resume, mute, next) strictly to the local RustWallpaper desktop app running on the user's own PC. |
| `<all_urls>` | host_permissions | Allows the optional on-page hover "Set as Wallpaper" button and media scanner to work on any website the user visits, including Pinterest, TikTok, Instagram, Reddit, and Wallhaven. |

## Privacy & Data Use

### Data Collection

**Does the extension collect user data?** No

Selected media URLs and playback commands are sent strictly to `http://127.0.0.1:24242` on the user's own Windows PC. No data is transmitted off-device.

| Data Type | Collected? | Transmitted Off-Device? | Purpose | Shared with Third Parties? |
|-----------|-----------|------------------------|---------|---------------------------|
| Personally identifiable info | No | No | Not collected | No |
| Health info | No | No | Not collected | No |
| Financial info | No | No | Not collected | No |
| Authentication info | No | No | Localhost session token stays on-device only | No |
| Personal communications | No | No | Not collected | No |
| Location | No | No | Not collected | No |
| Web history | No | No | Not collected | No |
| User activity | No | No | Not collected | No |
| Website content | No | No | Media URLs are scanned locally and sent only to `127.0.0.1:24242` on user action | No |

### Data Use Certification
- [x] Data is NOT sold to third parties
- [x] Data is NOT used for purposes unrelated to the extension's core functionality
- [x] Data is NOT used for creditworthiness or lending purposes

## Privacy Policy

**Privacy Policy URL**
https://hakimnouira.github.io/rust-wallpaper/privacy.html

## Distribution

**Visibility**: Public
**Regions**: All regions

## Developer Info

**Publisher Name**: Hakim Nouira
**Contact Email**: *(Enter your monitored contact email in the Chrome Web Store Developer Dashboard before submitting)*
**Support URL**: https://github.com/hakimnouira/rust-wallpaper/issues
**Homepage URL**: https://hakimnouira.github.io/rust-wallpaper/

## Version History

| Version | Date | Changes | Status |
|---------|------|---------|--------|
| 1.3.0 | 2026-12-09 | Added 1-click buttons & scanner support for MoeWalls, MyLiveWallpapers, MotionBGs, and Wallhaven, plus optional "Delete .zip after auto-import" toggle. | Ready |
| 1.2.0 | 2026-12-09 | Automatic wallpaper `.zip` download detection & extraction (DesktopHut & scene archives), `Set in RustWallpaper` DesktopHut button, ZIP import toggle | Draft |
| 1.1.0 | 2026-12-09 | Page Media Scanner, quick playback controls, per-site hover toggle, MV3 alarms/session storage overhaul, Option 3 UI | Draft |

## How to Publish to Chrome Web Store (5-Minute Checklist)

> Note: Once published to the Chrome Web Store, **Brave, Microsoft Edge, Opera, and Vivaldi** can all install the extension directly from the Chrome Web Store listing without separate store submissions.

1. **Build the clean CWS ZIP**: Run `powershell -ExecutionPolicy Bypass -File .\scripts\build-production.ps1` (or `python .\scripts\package-extension.py --cws-zip dist\RustWallpaper-ChromeWebStore-v1.3.0.zip`). Verify `manifest.json` inside the ZIP has no `"key"` field.
2. **Open the Developer Dashboard**: Sign in at [Chrome Web Store Developer Dashboard](https://chrome.google.com/webstore/devconsole) and click **New Item**.
3. **Upload & Fill Store Listing**: Upload `RustWallpaper-ChromeWebStore-v1.3.0.zip`, then copy **Extension Name**, **Short Description**, **Detailed Description**, **Category** (`Photos`), and **Primary Language** (`English`) from this file.
4. **Upload Graphics**: Upload `extensions/chrome/icons/icon-128.png` (128×128), the three `1280×800` screenshots, and `extensions/store-assets/promo-small-440x280.png` (440×280).
5. **Complete Privacy & Permissions**: Paste each justification from the **Permissions Justification** table, select **No** for off-device data collection, check all 3 Data Use certifications, enter `https://hakimnouira.github.io/rust-wallpaper/privacy.html` as the Privacy Policy URL, enter your monitored Contact Email, and click **Submit for Review**.
