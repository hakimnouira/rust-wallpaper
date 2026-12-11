//! Safe storage audit and cleanup for `%LOCALAPPDATA%\RustWallpaper`.
//!
//! Removes orphaned thumbnails, unreferenced downloads/extracted ZIP folders,
//! unreferenced scenes, stale stream HTML wrappers, and rotated logs older than
//! 7 days while strictly protecting every file referenced by `library.db` or
//! active monitor playback.

use crate::WallpaperLibrary;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, SystemTime};

const RECENT_FILE_GRACE: Duration = Duration::from_secs(60);
const OLD_LOG_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageCleanupReport {
    pub files_removed: u64,
    pub dirs_removed: u64,
    pub bytes_freed: u64,
}

fn normalize_path_key(path: &Path) -> String {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut s = canonical.to_string_lossy().to_ascii_lowercase();
    if let Some(stripped) = s.strip_prefix(r"\\?\") {
        s = stripped.to_string();
    }
    s.replace('/', "\\")
}

fn dir_size_and_count(dir: &Path) -> (u64, u64) {
    let mut bytes = 0u64;
    let mut files = 0u64;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (0, 0);
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            let (b, f) = dir_size_and_count(&p);
            bytes = bytes.saturating_add(b);
            files = files.saturating_add(f);
        } else if let Ok(meta) = entry.metadata() {
            bytes = bytes.saturating_add(meta.len());
            files = files.saturating_add(1);
        }
    }
    (bytes, files)
}

fn is_modified_recently(path: &Path, grace: Duration) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    let Ok(modified) = meta.modified() else {
        return false;
    };
    SystemTime::now()
        .duration_since(modified)
        .is_ok_and(|age| age < grace)
}

fn is_older_than(path: &Path, min_age: Duration) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    let Ok(modified) = meta.modified() else {
        return false;
    };
    SystemTime::now()
        .duration_since(modified)
        .is_ok_and(|age| age >= min_age)
}

fn protect_path_and_subfolders(
    protected_files: &mut HashSet<String>,
    protected_dirs: &mut HashSet<String>,
    raw_path: &str,
    downloads_dir: &Path,
    scenes_dir: &Path,
) {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return;
    }
    let p = Path::new(trimmed);
    protected_files.insert(normalize_path_key(p));

    // If a wallpaper source sits inside `downloads/zip_*` or `scenes/scene_*`,
    // protect that entire parent folder (it holds shaders, textures, audio, etc.).
    let downloads_norm = normalize_path_key(downloads_dir);
    let scenes_norm = normalize_path_key(scenes_dir);
    let mut cur = p.parent();
    while let Some(parent) = cur {
        let parent_norm = normalize_path_key(parent);
        if parent_norm == downloads_norm || parent_norm == scenes_norm {
            break;
        }
        if parent.parent().is_some_and(|gp| {
            let gp_norm = normalize_path_key(gp);
            gp_norm == downloads_norm || gp_norm == scenes_norm
        }) {
            protected_dirs.insert(parent_norm);
            break;
        }
        cur = parent.parent();
    }
}

/// Audits and (when `dry_run == false`) safely removes unreferenced temporary and
/// orphaned files inside `app_data_dir`.
pub fn inspect_and_clean_storage(
    library: &WallpaperLibrary,
    app_data_dir: &Path,
    active_sources: &[String],
    dry_run: bool,
) -> StorageCleanupReport {
    inspect_and_clean_storage_with_grace(
        library,
        app_data_dir,
        active_sources,
        dry_run,
        RECENT_FILE_GRACE,
    )
}

fn inspect_and_clean_storage_with_grace(
    library: &WallpaperLibrary,
    app_data_dir: &Path,
    active_sources: &[String],
    dry_run: bool,
    recent_grace: Duration,
) -> StorageCleanupReport {
    let mut report = StorageCleanupReport::default();

    let downloads_dir = app_data_dir.join("downloads");
    let scenes_dir = app_data_dir.join("scenes");
    let thumbnails_dir = app_data_dir.join("thumbnails");
    let streams_dir = app_data_dir.join("streams");
    let logs_dir = app_data_dir.join("logs");

    let mut protected_files: HashSet<String> = HashSet::new();
    let mut protected_dirs: HashSet<String> = HashSet::new();
    let mut known_ids: HashSet<String> = HashSet::new();

    if let Ok(wallpapers) = library.list() {
        for wp in wallpapers {
            known_ids.insert(wp.id.to_string().to_ascii_lowercase());
            protect_path_and_subfolders(
                &mut protected_files,
                &mut protected_dirs,
                wp.source(),
                &downloads_dir,
                &scenes_dir,
            );
            if let Some(ref thumb) = wp.metadata.thumbnail_path {
                protected_files.insert(normalize_path_key(Path::new(thumb)));
            }
        }
    }

    for src in active_sources {
        protect_path_and_subfolders(
            &mut protected_files,
            &mut protected_dirs,
            src,
            &downloads_dir,
            &scenes_dir,
        );
    }

    // 1. Clean unreferenced files, temp `.download`/`.tmp`/`.part` files, and stale `zip_*` dirs in `downloads/`
    if let Ok(entries) = std::fs::read_dir(&downloads_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let norm = normalize_path_key(&path);
            if path.is_dir() {
                if !protected_dirs.contains(&norm) && !is_modified_recently(&path, recent_grace) {
                    let (bytes, files) = dir_size_and_count(&path);
                    if dry_run || std::fs::remove_dir_all(&path).is_ok() {
                        report.dirs_removed += 1;
                        report.files_removed += files;
                        report.bytes_freed += bytes;
                    }
                }
            } else if path.is_file() {
                let is_temp_dl = path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                    matches!(
                        e.to_ascii_lowercase().as_str(),
                        "download" | "tmp" | "part" | "crdownload"
                    )
                });
                let unreferenced = !protected_files.contains(&norm);
                if (is_temp_dl || unreferenced) && !is_modified_recently(&path, recent_grace) {
                    let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
                    if dry_run || std::fs::remove_file(&path).is_ok() {
                        report.files_removed += 1;
                        report.bytes_freed += len;
                    }
                }
            }
        }
    }

    // 2. Clean unreferenced `scene_*` folders in `scenes/`
    if let Ok(entries) = std::fs::read_dir(&scenes_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let norm = normalize_path_key(&path);
            if path.is_dir()
                && !protected_dirs.contains(&norm)
                && !is_modified_recently(&path, recent_grace)
            {
                let (bytes, files) = dir_size_and_count(&path);
                if dry_run || std::fs::remove_dir_all(&path).is_ok() {
                    report.dirs_removed += 1;
                    report.files_removed += files;
                    report.bytes_freed += bytes;
                }
            }
        }
    }

    // 3. Clean orphaned thumbnails (including unreferenced `online_*.jpg`) in `thumbnails/`
    if let Ok(entries) = std::fs::read_dir(&thumbnails_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let norm = normalize_path_key(&path);
            if protected_files.contains(&norm) {
                continue;
            }
            let is_active_static_cache = path
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.to_ascii_lowercase().starts_with("static_"));
            let stem_known = path
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|s| known_ids.contains(&s.to_ascii_lowercase()));
            if !is_active_static_cache && !stem_known && !is_modified_recently(&path, recent_grace)
            {
                let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
                if dry_run || std::fs::remove_file(&path).is_ok() {
                    report.files_removed += 1;
                    report.bytes_freed += len;
                }
            }
        }
    }

    // 4. Clean unreferenced stream HTML wrappers in `streams/`
    if let Ok(entries) = std::fs::read_dir(&streams_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let norm = normalize_path_key(&path);
            if !protected_files.contains(&norm) && !is_modified_recently(&path, recent_grace) {
                let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
                if dry_run || std::fs::remove_file(&path).is_ok() {
                    report.files_removed += 1;
                    report.bytes_freed += len;
                }
            }
        }
    }

    // 5. Clean rotated logs older than 7 days in `logs/`
    if let Ok(entries) = std::fs::read_dir(&logs_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() && is_older_than(&path, OLD_LOG_AGE) {
                let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
                if dry_run || std::fs::remove_file(&path).is_ok() {
                    report.files_removed += 1;
                    report.bytes_freed += len;
                }
            }
        }
    }

    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_root(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("rw-storage-cleanup-{tag}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn preserves_library_assets_and_cleans_orphans() {
        let root = make_temp_root("basic");
        let db_path = root.join("library.db");
        let downloads = root.join("downloads");
        let scenes = root.join("scenes");
        let thumbs = root.join("thumbnails");
        let streams = root.join("streams");
        for d in [&downloads, &scenes, &thumbs, &streams] {
            std::fs::create_dir_all(d).unwrap();
        }

        let library = WallpaperLibrary::open(&db_path).unwrap();

        let active_vid = downloads.join("active-wallpaper.mp4");
        std::fs::write(&active_vid, b"mp4data").unwrap();
        let wp = library
            .import_video(&active_vid, Some("Active"), None)
            .unwrap();
        let active_thumb = thumbs.join(format!("{}.jpg", wp.id));
        std::fs::write(&active_thumb, b"thumbdata").unwrap();
        let static_cache = thumbs.join("static_display1.png");
        std::fs::write(&static_cache, b"staticpng").unwrap();

        let active_scene_dir = scenes.join("scene_active");
        std::fs::create_dir_all(&active_scene_dir).unwrap();
        let active_scene_index = active_scene_dir.join("index.html");
        std::fs::write(&active_scene_index, b"<html></html>").unwrap();
        std::fs::write(active_scene_dir.join("shader.glsl"), b"void main(){}").unwrap();
        library
            .import_video(&active_scene_index, Some("Active Scene"), None)
            .unwrap();

        // Create orphaned junk
        let orphan_thumb = thumbs.join("online_999999.jpg");
        std::fs::write(&orphan_thumb, vec![1u8; 1024]).unwrap();
        let orphan_stream = streams.join("stream-old.html");
        std::fs::write(&orphan_stream, vec![2u8; 512]).unwrap();
        let orphan_zip_dir = downloads.join("zip_orphan");
        std::fs::create_dir_all(&orphan_zip_dir).unwrap();
        std::fs::write(orphan_zip_dir.join("junk.txt"), vec![3u8; 256]).unwrap();

        // 1) With 60s grace, freshly created orphans are untouched
        let grace_report = inspect_and_clean_storage(&library, &root, &[], false);
        assert_eq!(grace_report.files_removed, 0);

        // 2) With zero grace, orphans are removed while active assets stay intact
        let report =
            inspect_and_clean_storage_with_grace(&library, &root, &[], false, Duration::ZERO);
        assert!(active_vid.is_file());
        assert!(active_thumb.is_file());
        assert!(static_cache.is_file());
        assert!(active_scene_index.is_file());
        assert!(active_scene_dir.join("shader.glsl").is_file());
        assert!(!orphan_thumb.exists());
        assert!(!orphan_stream.exists());
        assert!(!orphan_zip_dir.exists());
        assert_eq!(report.dirs_removed, 1);
        assert_eq!(report.files_removed, 3);
        assert_eq!(report.bytes_freed, 1024 + 512 + 256);

        let _ = std::fs::remove_dir_all(&root);
    }
}
