//! Safe storage audit and cleanup for `%LOCALAPPDATA%\RustWallpaper`.
//!
//! Removes orphaned thumbnails, unreferenced downloads/extracted ZIP folders,
//! unreferenced scenes, stale stream HTML wrappers, and rotated logs older than
//! 7 days while strictly protecting every file referenced by `library.db` or
//! active monitor playback.

use crate::WallpaperLibrary;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

const RECENT_FILE_GRACE: Duration = Duration::from_secs(60);
const OLD_LOG_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// Thread-safe, reference-counted registry of active paths (in-flight downloads,
/// ZIP extractions, imports, and active playback inputs) that must never be
/// deleted by storage cleanup regardless of the 60-second grace period.
#[derive(Debug, Clone, Default)]
pub struct ActivePathRegistry {
    inner: Arc<Mutex<HashMap<String, (PathBuf, usize)>>>,
}

/// RAII guard keeping a path protected in [`ActivePathRegistry`] until dropped.
#[derive(Debug)]
pub struct ActivePathGuard {
    inner: Arc<Mutex<HashMap<String, (PathBuf, usize)>>>,
    key: String,
}

impl Drop for ActivePathGuard {
    fn drop(&mut self) {
        if let Ok(mut map) = self.inner.lock() {
            if let Some((_, count)) = map.get_mut(&self.key) {
                if *count <= 1 {
                    map.remove(&self.key);
                } else {
                    *count -= 1;
                }
            }
        }
    }
}

impl ActivePathGuard {
    /// Registers `path` in the process-wide [`ActivePathRegistry`] until this guard is dropped.
    pub fn global(path: impl AsRef<Path>) -> Self {
        ActivePathRegistry::global().acquire(path)
    }
}

impl ActivePathRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the process-wide shared registry consulted by [`inspect_and_clean_storage`].
    pub fn global() -> &'static Self {
        static GLOBAL: OnceLock<ActivePathRegistry> = OnceLock::new();
        GLOBAL.get_or_init(ActivePathRegistry::new)
    }

    /// Protects `path` (and its parent `downloads/zip_*` or `scenes/scene_*` folder,
    /// or its children if `path` is a staging directory) until the returned guard is dropped.
    pub fn acquire(&self, path: impl AsRef<Path>) -> ActivePathGuard {
        let path_buf = path.as_ref().to_path_buf();
        let key = normalize_path_key(&path_buf);
        if let Ok(mut map) = self.inner.lock() {
            map.entry(key.clone())
                .and_modify(|(_, count)| *count += 1)
                .or_insert((path_buf, 1));
        }
        ActivePathGuard {
            inner: Arc::clone(&self.inner),
            key,
        }
    }

    /// Returns a point-in-time snapshot of all currently protected paths.
    pub fn snapshot(&self) -> Vec<PathBuf> {
        self.inner
            .lock()
            .map(|map| map.values().map(|(p, _)| p.clone()).collect())
            .unwrap_or_default()
    }

    /// Returns `true` if `path` (or an ancestor/descendant folder) is currently protected.
    pub fn is_protected(&self, path: &Path, downloads_dir: &Path, scenes_dir: &Path) -> bool {
        let Ok(map) = self.inner.lock() else {
            // Fail closed if the lock is poisoned so we never delete an active file.
            return true;
        };
        is_path_protected_locked(&map, path, downloads_dir, scenes_dir)
    }

    fn try_remove_file(
        &self,
        path: &Path,
        downloads_dir: &Path,
        scenes_dir: &Path,
        dry_run: bool,
    ) -> bool {
        let Ok(map) = self.inner.lock() else {
            return false;
        };
        if is_path_protected_locked(&map, path, downloads_dir, scenes_dir) {
            return false;
        }
        dry_run || std::fs::remove_file(path).is_ok()
    }

    fn try_remove_dir_all(
        &self,
        path: &Path,
        downloads_dir: &Path,
        scenes_dir: &Path,
        dry_run: bool,
    ) -> bool {
        let Ok(map) = self.inner.lock() else {
            return false;
        };
        if is_path_protected_locked(&map, path, downloads_dir, scenes_dir) {
            return false;
        }
        dry_run || std::fs::remove_dir_all(path).is_ok()
    }
}

fn is_path_protected_locked(
    map: &HashMap<String, (PathBuf, usize)>,
    candidate: &Path,
    downloads_dir: &Path,
    scenes_dir: &Path,
) -> bool {
    if map.is_empty() {
        return false;
    }
    let cand_norm = normalize_path_key(candidate);
    if map.contains_key(&cand_norm) {
        return true;
    }
    let cand_prefix = format!("{cand_norm}\\");
    let downloads_norm = normalize_path_key(downloads_dir);
    let scenes_norm = normalize_path_key(scenes_dir);

    for (reg_norm, (reg_path, _)) in map {
        // Registered staging directory is an ancestor of `candidate`
        let reg_prefix = format!("{reg_norm}\\");
        if cand_norm.starts_with(&reg_prefix) {
            return true;
        }
        // `candidate` is a directory containing a registered file/subdir
        if reg_norm.starts_with(&cand_prefix) {
            return true;
        }
        // Check if `candidate` is the `downloads/zip_*` or `scenes/scene_*` parent of `reg_path`
        let mut pfiles = HashSet::new();
        let mut pdirs = HashSet::new();
        protect_path_and_subfolders(
            &mut pfiles,
            &mut pdirs,
            &reg_path.to_string_lossy(),
            downloads_dir,
            scenes_dir,
        );
        if pfiles.contains(&cand_norm) || pdirs.contains(&cand_norm) {
            return true;
        }
        // Protect temporary `.part` download files belonging to a registered destination
        // (e.g., `.<name>.<uuid>.part` or `<name>.part` in the same directory).
        if is_part_file_for_registered(candidate, reg_path) {
            return true;
        }
        let _ = (&downloads_norm, &scenes_norm);
    }
    false
}

fn is_part_file_for_registered(candidate: &Path, registered: &Path) -> bool {
    let Some(cand_name) = candidate.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let Some(reg_name) = registered.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let cand_lower = cand_name.to_ascii_lowercase();
    let reg_lower = reg_name.to_ascii_lowercase();
    if !cand_lower.ends_with(".part") {
        return false;
    }
    let same_parent = match (candidate.parent(), registered.parent()) {
        (Some(cp), Some(rp)) => normalize_path_key(cp) == normalize_path_key(rp),
        _ => false,
    };
    if !same_parent {
        return false;
    }
    cand_lower == format!("{reg_lower}.part") || cand_lower.starts_with(&format!(".{reg_lower}."))
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageCleanupReport {
    pub files_removed: u64,
    pub dirs_removed: u64,
    pub bytes_freed: u64,
}

fn normalize_path_key(path: &Path) -> String {
    let resolved = if let Ok(c) = std::fs::canonicalize(path) {
        c
    } else if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
        if let Ok(cp) = std::fs::canonicalize(parent) {
            cp.join(name)
        } else {
            path.to_path_buf()
        }
    } else {
        path.to_path_buf()
    };
    let mut s = resolved.to_string_lossy().to_ascii_lowercase();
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
    inspect_and_clean_storage_with_registry(
        library,
        app_data_dir,
        active_sources,
        dry_run,
        RECENT_FILE_GRACE,
        ActivePathRegistry::global(),
    )
}

#[doc(hidden)]
pub fn inspect_and_clean_storage_with_grace(
    library: &WallpaperLibrary,
    app_data_dir: &Path,
    active_sources: &[String],
    dry_run: bool,
    recent_grace: Duration,
) -> StorageCleanupReport {
    inspect_and_clean_storage_with_registry(
        library,
        app_data_dir,
        active_sources,
        dry_run,
        recent_grace,
        ActivePathRegistry::global(),
    )
}

/// Audits and cleans storage while coordinating with an explicit [`ActivePathRegistry`].
pub fn inspect_and_clean_storage_with_registry(
    library: &WallpaperLibrary,
    app_data_dir: &Path,
    active_sources: &[String],
    dry_run: bool,
    recent_grace: Duration,
    registry: &ActivePathRegistry,
) -> StorageCleanupReport {
    let mut report = StorageCleanupReport::default();

    let downloads_dir = app_data_dir.join("downloads");
    let default_data_dir = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .map(|b| b.join("RustWallpaper"));
    let scenes_dir = if default_data_dir
        .as_deref()
        .is_some_and(|d| normalize_path_key(d) == normalize_path_key(app_data_dir))
    {
        crate::default_scenes_dir()
    } else {
        app_data_dir.join("scenes")
    };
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

    for reg_path in registry.snapshot() {
        if reg_path.is_dir() {
            protected_dirs.insert(normalize_path_key(&reg_path));
        }
        protect_path_and_subfolders(
            &mut protected_files,
            &mut protected_dirs,
            &reg_path.to_string_lossy(),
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
                    if registry.try_remove_dir_all(&path, &downloads_dir, &scenes_dir, dry_run) {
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
                    if registry.try_remove_file(&path, &downloads_dir, &scenes_dir, dry_run) {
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
                if registry.try_remove_dir_all(&path, &downloads_dir, &scenes_dir, dry_run) {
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
                if registry.try_remove_file(&path, &downloads_dir, &scenes_dir, dry_run) {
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
                if registry.try_remove_file(&path, &downloads_dir, &scenes_dir, dry_run) {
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
                if registry.try_remove_file(&path, &downloads_dir, &scenes_dir, dry_run) {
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

    #[test]
    fn active_path_guard_protects_slow_download_and_extraction_concurrently() {
        use std::sync::Barrier;

        let root = make_temp_root("concurrent-guard");
        let db_path = root.join("library.db");
        let downloads = root.join("downloads");
        let scenes = root.join("scenes");
        std::fs::create_dir_all(&downloads).unwrap();
        std::fs::create_dir_all(&scenes).unwrap();

        let library = WallpaperLibrary::open(&db_path).unwrap();
        let registry = ActivePathRegistry::new();

        // Pre-existing orphan that SHOULD be cleaned
        let orphan = downloads.join("stale.tmp");
        std::fs::write(&orphan, b"stale").unwrap();

        // Active slow download (`.download` file) and active staging dir (`zip_slow`)
        let active_dl = downloads.join("slow_video.mp4.download");
        let staging_dir = downloads.join("zip_slow");
        let staging_media = staging_dir.join("scene.mp4");

        let dl_guard = registry.acquire(&active_dl);
        let dir_guard = registry.acquire(&staging_dir);

        std::fs::write(&active_dl, b"partial").unwrap();
        std::fs::create_dir_all(&staging_dir).unwrap();
        std::fs::write(&staging_media, b"extracting").unwrap();

        // Simulate concurrent cleanup running while slow download/extraction is in flight
        let barrier = Arc::new(Barrier::new(2));
        let b2 = Arc::clone(&barrier);
        let reg2 = registry.clone();
        let root2 = root.clone();
        let db2 = db_path.clone();

        let cleaner = std::thread::spawn(move || {
            let lib2 = WallpaperLibrary::open(&db2).unwrap();
            b2.wait();
            inspect_and_clean_storage_with_registry(
                &lib2,
                &root2,
                &[],
                false,
                Duration::ZERO,
                &reg2,
            )
        });

        barrier.wait();
        // Keep guards alive while cleanup runs
        let report = cleaner.join().unwrap();

        assert!(
            active_dl.is_file(),
            "in-flight .download file must survive cleanup"
        );
        assert!(
            staging_media.is_file(),
            "in-flight staging directory must survive cleanup"
        );
        assert!(!orphan.exists(), "unprotected orphan should be removed");
        assert_eq!(report.files_removed, 1);

        // Once guards are dropped, a subsequent cleanup removes the now-abandoned temp files
        drop(dl_guard);
        drop(dir_guard);
        let report_after = inspect_and_clean_storage_with_registry(
            &library,
            &root,
            &[],
            false,
            Duration::ZERO,
            &registry,
        );
        assert!(!active_dl.exists());
        assert!(!staging_dir.exists());
        assert_eq!(report_after.dirs_removed, 1);
        assert_eq!(report_after.files_removed, 2);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn refcounted_guards_keep_path_protected_until_last_drop() {
        let root = make_temp_root("refcount");
        let db_path = root.join("library.db");
        let downloads = root.join("downloads");
        std::fs::create_dir_all(&downloads).unwrap();
        let library = WallpaperLibrary::open(&db_path).unwrap();
        let registry = ActivePathRegistry::new();

        let target = downloads.join("shared.mp4");
        std::fs::write(&target, b"video").unwrap();

        let g1 = registry.acquire(&target);
        let g2 = registry.acquire(&target);
        drop(g1);

        let r1 = inspect_and_clean_storage_with_registry(
            &library,
            &root,
            &[],
            false,
            Duration::ZERO,
            &registry,
        );
        assert!(target.is_file(), "g2 still protects target");
        assert_eq!(r1.files_removed, 0);

        drop(g2);
        let r2 = inspect_and_clean_storage_with_registry(
            &library,
            &root,
            &[],
            false,
            Duration::ZERO,
            &registry,
        );
        assert!(!target.exists(), "target removed once last guard drops");
        assert_eq!(r2.files_removed, 1);

        let _ = std::fs::remove_dir_all(&root);
    }
}
