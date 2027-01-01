//! Local user assets referenced by widget scenes (profile avatar, custom images).
//!
//! The avatar is resolved from the standard Windows account-picture locations:
//! the public pictures folder (`C:\Users\Public\AccountPictures`, where the
//! user chooses a picture from Settings > Accounts > Your info), the hidden
//! per-user cache (`%APPDATA%\Microsoft\Windows\AccountPictures`) and, as a last
//! resort, `%USERPROFILE%\.accountpictures`. An explicit override path (chosen
//! in the widget editor) always wins.
//!
//! Results are cached by path + modification time so scenes never re-read the
//! file on every redraw; the cache is only touched when the renderer requests
//! an image (which happens on change or on a low-frequency refresh).

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use image::{DynamicImage, RgbaImage};

const MAX_AVATAR_PX: u32 = 256;

struct CacheEntry {
    path: PathBuf,
    modified: Option<SystemTime>,
    image: Option<DynamicImage>,
}

static CACHE: Mutex<Option<CacheEntry>> = Mutex::new(None);
static OVERRIDE: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Sets (or clears) an explicit avatar image path override.
pub fn set_avatar_override(path: Option<PathBuf>) {
    let mut guard = OVERRIDE.lock().unwrap_or_else(|e| e.into_inner());
    *guard = path.filter(|p| !p.as_os_str().is_empty());
}

/// Returns the current avatar override, if any.
pub fn avatar_override() -> Option<PathBuf> {
    OVERRIDE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn env_path(var: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// Candidate avatar files, most specific first.
fn candidate_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(profile) = env_path("USERPROFILE") {
        let parent = profile.parent().map(Path::to_path_buf);
        if let Some(parent) = parent {
            dirs.push(parent.join("Public").join("AccountPictures"));
        }
        dirs.push(profile.join(".accountpictures"));
    }
    if let Some(appdata) = env_path("APPDATA") {
        dirs.push(
            appdata
                .join("Microsoft")
                .join("Windows")
                .join("AccountPictures"),
        );
    }
    if let Some(public) = env_path("PUBLIC") {
        dirs.push(public.join("AccountPictures"));
    }
    dirs
}

fn is_image_ext(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(
            e.to_ascii_lowercase().as_str(),
            "png" | "jpg" | "jpeg" | "bmp" | "webp"
        )
    })
}

fn newest_image_in(dir: &Path) -> Option<PathBuf> {
    let mut best: Option<(SystemTime, PathBuf)> = None;
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if !is_image_ext(&path) {
            continue;
        }
        let modified = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        // AccountPictures folders hold several sizes of the same picture;
        // prefer the newest file and, on ties, the larger one.
        if best.as_ref().is_none_or(|(t, _)| modified >= *t) {
            best = Some((modified, path));
        }
    }
    best.map(|(_, p)| p)
}

/// Locates the avatar image file (override first, then Windows account pictures).
pub fn locate_avatar() -> Option<PathBuf> {
    if let Some(path) = avatar_override().filter(|p| p.is_file()) {
        return Some(path);
    }
    for dir in candidate_dirs() {
        if dir.is_dir() {
            if let Some(found) = newest_image_in(&dir) {
                return Some(found);
            }
        }
    }
    None
}

fn downscale(img: DynamicImage) -> DynamicImage {
    if img.width() > MAX_AVATAR_PX || img.height() > MAX_AVATAR_PX {
        img.thumbnail(MAX_AVATAR_PX, MAX_AVATAR_PX)
    } else {
        img
    }
}

/// Returns the user's avatar image, or `None` when no account picture exists.
/// Cached by path + mtime; cheap to call from redraw paths.
pub fn load_avatar() -> Option<DynamicImage> {
    let path = locate_avatar()?;
    let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    {
        let guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = guard.as_ref() {
            if entry.path == path && entry.modified == modified {
                return entry.image.clone();
            }
        }
    }
    let image = image::open(&path).ok().map(downscale);
    if image.is_none() {
        tracing::debug!(path = %path.display(), "avatar image could not be decoded");
    }
    let mut guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some(CacheEntry {
        path,
        modified,
        image: image.clone(),
    });
    image
}

/// Returns the avatar as raw straight-alpha RGBA + size,
/// which is what the layered-window renderers want.
pub fn load_avatar_rgba() -> Option<(u32, u32, Vec<u8>)> {
    let img = load_avatar()?;
    let rgba: RgbaImage = img.to_rgba8();
    Some((rgba.width(), rgba.height(), rgba.into_raw()))
}

/// Returns the avatar as encoded PNG bytes (used by the HTML/CSS exporter as
/// a `data:` URI so exported widgets stay self-contained).
pub fn load_avatar_bytes() -> Option<Vec<u8>> {
    let img = load_avatar()?;
    let mut buf = std::io::Cursor::new(Vec::new());
    img.write_to(&mut buf, image::ImageFormat::Png).ok()?;
    Some(buf.into_inner())
}

/// Loads an arbitrary image file (scene `Image` node with a path), downscaled.
pub fn load_image_file(path: &Path) -> Option<DynamicImage> {
    if !path.is_file() {
        return None;
    }
    image::open(path).ok().map(downscale)
}

/// Clears the avatar cache (used by tests and after the user picks a new picture).
pub fn invalidate_avatar_cache() {
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_image_prefers_recent_files_and_ignores_others() {
        let dir = std::env::temp_dir().join(format!("rw_avatar_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("notes.txt"), b"x").unwrap();
        assert!(newest_image_in(&dir).is_none());
        let img = RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255]));
        img.save(dir.join("AccountPicture-{1B1}.png")).unwrap();
        assert!(newest_image_in(&dir).is_some_and(|p| p.ends_with("AccountPicture-{1B1}.png")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn override_takes_priority_and_missing_files_are_ignored() {
        let dir = std::env::temp_dir().join(format!("rw_avatar_ovr_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("me.png");
        RgbaImage::from_pixel(300, 120, image::Rgba([10, 20, 30, 255]))
            .save(&path)
            .unwrap();
        set_avatar_override(Some(path.clone()));
        assert_eq!(locate_avatar(), Some(path));
        invalidate_avatar_cache();
        let (w, h, _) = load_avatar_rgba().expect("override avatar loads");
        assert!(w <= MAX_AVATAR_PX && h <= MAX_AVATAR_PX);
        set_avatar_override(Some(dir.join("missing.png")));
        assert_ne!(locate_avatar(), Some(dir.join("missing.png")));
        set_avatar_override(None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
