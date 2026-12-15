//! SQLite persistence for wallpaper metadata and library management.

use crate::{
    HardwareAcceleration, PlaybackConfig, ProcessingStatus, ScheduleTimeSlot, Wallpaper,
    WallpaperId, WallpaperKind, WallpaperMetadata, WallpaperPlaylist, WallpaperScaleMode,
};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;
use std::sync::{Arc, Mutex};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum LibraryError {
    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("invalid wallpaper ID: {0}")]
    InvalidId(String),
    #[error("unsupported file format or extension: {0}")]
    UnsupportedFormat(String),
    #[error("file not found: {0}")]
    FileNotFound(String),
}

/// SQLite-backed persistent library for wallpapers.
#[derive(Clone)]
pub struct WallpaperLibrary {
    conn: Arc<Mutex<Connection>>,
}

impl WallpaperLibrary {
    /// Opens or creates a SQLite database at the specified path.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, LibraryError> {
        let conn = Connection::open(path)?;
        let library = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        library.init_schema()?;
        let _ = library.deduplicate_by_source();
        Ok(library)
    }

    /// Creates an in-memory SQLite database (useful for unit tests).
    pub fn in_memory() -> Result<Self, LibraryError> {
        let conn = Connection::open_in_memory()?;
        let library = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        library.init_schema()?;
        Ok(library)
    }

    fn init_schema(&self) -> Result<(), LibraryError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(
            r#"
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA mmap_size = 268435456;
            PRAGMA temp_store = MEMORY;

            CREATE TABLE IF NOT EXISTS wallpapers (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                source TEXT NOT NULL,
                kind TEXT NOT NULL,
                duration_secs REAL,
                width INTEGER,
                height INTEGER,
                aspect_ratio REAL,
                fps REAL,
                codec TEXT,
                file_size INTEGER,
                resolution_category TEXT,
                processing_state TEXT NOT NULL DEFAULT 'completed',
                processing_error TEXT,
                thumbnail_path TEXT,
                source_mtime INTEGER,
                loop_playback INTEGER NOT NULL DEFAULT 1,
                mute INTEGER NOT NULL DEFAULT 1,
                volume INTEGER NOT NULL DEFAULT 100,
                hwdec TEXT NOT NULL DEFAULT 'auto',
                peak_ram_mb INTEGER,
                peak_cpu_percent REAL,
                video_rotation INTEGER DEFAULT 0,
                is_favorite INTEGER NOT NULL DEFAULT 0,
                playback_speed_pct INTEGER NOT NULL DEFAULT 100,
                scale_mode TEXT NOT NULL DEFAULT 'fill',
                created_at TEXT NOT NULL DEFAULT (datetime('now'))
            );

            CREATE TABLE IF NOT EXISTS engine_settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL,
                updated_at TEXT NOT NULL DEFAULT (datetime('now'))
            );

            CREATE TABLE IF NOT EXISTS monitor_assignments (
                device_name TEXT PRIMARY KEY,
                wallpaper_id TEXT NOT NULL,
                assigned_at TEXT NOT NULL DEFAULT (datetime('now')),
                FOREIGN KEY(wallpaper_id) REFERENCES wallpapers(id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS playlists (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                wallpaper_ids_json TEXT NOT NULL,
                interval_secs INTEGER NOT NULL DEFAULT 1800,
                shuffle INTEGER NOT NULL DEFAULT 0,
                time_slot TEXT NOT NULL DEFAULT 'all_day',
                created_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            "#,
        )?;

        // Non-destructive schema migration for pre-existing databases
        let mut pragma_stmt = conn.prepare("PRAGMA table_info(wallpapers);")?;
        let columns: Vec<String> = pragma_stmt
            .query_map([], |row| row.get::<_, String>(1))?
            .filter_map(Result::ok)
            .collect();

        // Migrate playlists table if time_slot column is missing
        let mut pl_pragma = conn.prepare("PRAGMA table_info(playlists);")?;
        let pl_cols: Vec<String> = pl_pragma
            .query_map([], |row| row.get::<_, String>(1))?
            .filter_map(Result::ok)
            .collect();
        if !pl_cols.contains(&"time_slot".to_string()) {
            let _ = conn.execute(
                "ALTER TABLE playlists ADD COLUMN time_slot TEXT NOT NULL DEFAULT 'all_day';",
                [],
            );
        }

        let migrations = [
            ("aspect_ratio", "ALTER TABLE wallpapers ADD COLUMN aspect_ratio REAL;"),
            ("fps", "ALTER TABLE wallpapers ADD COLUMN fps REAL;"),
            ("codec", "ALTER TABLE wallpapers ADD COLUMN codec TEXT;"),
            ("file_size", "ALTER TABLE wallpapers ADD COLUMN file_size INTEGER;"),
            ("resolution_category", "ALTER TABLE wallpapers ADD COLUMN resolution_category TEXT;"),
            (
                "processing_state",
                "ALTER TABLE wallpapers ADD COLUMN processing_state TEXT NOT NULL DEFAULT 'completed';",
            ),
            ("processing_error", "ALTER TABLE wallpapers ADD COLUMN processing_error TEXT;"),
            ("source_mtime", "ALTER TABLE wallpapers ADD COLUMN source_mtime INTEGER;"),
            ("peak_ram_mb", "ALTER TABLE wallpapers ADD COLUMN peak_ram_mb INTEGER;"),
            ("peak_cpu_percent", "ALTER TABLE wallpapers ADD COLUMN peak_cpu_percent REAL;"),
            ("video_rotation", "ALTER TABLE wallpapers ADD COLUMN video_rotation INTEGER DEFAULT 0;"),
            ("is_favorite", "ALTER TABLE wallpapers ADD COLUMN is_favorite INTEGER NOT NULL DEFAULT 0;"),
            ("playback_speed_pct", "ALTER TABLE wallpapers ADD COLUMN playback_speed_pct INTEGER NOT NULL DEFAULT 100;"),
            ("scale_mode", "ALTER TABLE wallpapers ADD COLUMN scale_mode TEXT NOT NULL DEFAULT 'fill';"),
            ("tags_json", "ALTER TABLE wallpapers ADD COLUMN tags_json TEXT NOT NULL DEFAULT '[]';"),
            ("collection", "ALTER TABLE wallpapers ADD COLUMN collection TEXT;"),
            ("last_played_at", "ALTER TABLE wallpapers ADD COLUMN last_played_at INTEGER;"),
            ("mute_on_battery", "ALTER TABLE wallpapers ADD COLUMN mute_on_battery INTEGER NOT NULL DEFAULT 0;"),
            ("mute_when_apps_json", "ALTER TABLE wallpapers ADD COLUMN mute_when_apps_json TEXT NOT NULL DEFAULT '[]';"),
            ("dominant_color_rgb", "ALTER TABLE wallpapers ADD COLUMN dominant_color_rgb TEXT;"),
            ("brightness", "ALTER TABLE wallpapers ADD COLUMN brightness INTEGER NOT NULL DEFAULT 0;"),
            ("contrast", "ALTER TABLE wallpapers ADD COLUMN contrast INTEGER NOT NULL DEFAULT 0;"),
            ("saturation", "ALTER TABLE wallpapers ADD COLUMN saturation INTEGER NOT NULL DEFAULT 0;"),
            ("gamma", "ALTER TABLE wallpapers ADD COLUMN gamma INTEGER NOT NULL DEFAULT 0;"),
            ("ab_loop_a_secs", "ALTER TABLE wallpapers ADD COLUMN ab_loop_a_secs REAL;"),
            ("ab_loop_b_secs", "ALTER TABLE wallpapers ADD COLUMN ab_loop_b_secs REAL;"),
        ];

        for (col_name, sql) in migrations {
            if !columns.iter().any(|c| c.eq_ignore_ascii_case(col_name)) {
                conn.execute(sql, [])?;
            }
        }

        Ok(())
    }

    /// Sets a persistent configuration key-value pair.
    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), LibraryError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            r#"
            INSERT INTO engine_settings (key, value, updated_at)
            VALUES (?1, ?2, datetime('now'))
            ON CONFLICT(key) DO UPDATE SET
                value = excluded.value,
                updated_at = datetime('now')
            "#,
            params![key, value],
        )?;
        Ok(())
    }

    /// Retrieves a persistent configuration setting by key.
    pub fn get_setting(&self, key: &str) -> Result<Option<String>, LibraryError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT value FROM engine_settings WHERE key = ?1")?;
        let result = stmt.query_row(params![key], |row| row.get(0)).optional()?;
        Ok(result)
    }

    /// Assigns a wallpaper to a specific monitor display device.
    pub fn set_monitor_assignment(
        &self,
        device_name: &str,
        wallpaper_id: WallpaperId,
    ) -> Result<(), LibraryError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            r#"
            INSERT INTO monitor_assignments (device_name, wallpaper_id, assigned_at)
            VALUES (?1, ?2, datetime('now'))
            ON CONFLICT(device_name) DO UPDATE SET
                wallpaper_id = excluded.wallpaper_id,
                assigned_at = datetime('now')
            "#,
            params![device_name, wallpaper_id.to_string()],
        )?;
        Ok(())
    }

    /// Retrieves the wallpaper assigned to a specific monitor device.
    pub fn get_monitor_assignment(
        &self,
        device_name: &str,
    ) -> Result<Option<WallpaperId>, LibraryError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt =
            conn.prepare("SELECT wallpaper_id FROM monitor_assignments WHERE device_name = ?1")?;
        let result: Option<String> = stmt
            .query_row(params![device_name], |row| row.get(0))
            .optional()?;
        match result {
            Some(id_str) => {
                let id = id_str.parse::<WallpaperId>().map_err(|e| {
                    rusqlite::Error::FromSqlConversionFailure(
                        0,
                        rusqlite::types::Type::Text,
                        Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, e)),
                    )
                })?;
                Ok(Some(id))
            }
            None => Ok(None),
        }
    }

    /// Inserts or updates a wallpaper in the library.
    pub fn insert(&self, wp: &Wallpaper) -> Result<(), LibraryError> {
        let conn = self.conn.lock().unwrap();
        let hwdec_str = match wp.config.hardware_acceleration {
            HardwareAcceleration::Auto => "auto",
            HardwareAcceleration::D3d11va => "d3d11va",
            HardwareAcceleration::Dxva2 => "dxva2",
            HardwareAcceleration::Disabled => "no",
        };

        let state_str = match wp.metadata.processing_state {
            ProcessingStatus::Pending => "pending",
            ProcessingStatus::Processing => "processing",
            ProcessingStatus::Completed => "completed",
            ProcessingStatus::Failed => "failed",
        };

        let dominant_color_rgb = wp
            .metadata
            .dominant_color
            .map(|[r, g, b]| format!("{r},{g},{b}"));

        conn.execute(
            r#"
            INSERT INTO wallpapers (
                id, title, source, kind, duration_secs, width, height, aspect_ratio, fps, codec,
                file_size, resolution_category, processing_state, processing_error, thumbnail_path,
                source_mtime, loop_playback, mute, volume, hwdec, peak_ram_mb, peak_cpu_percent, video_rotation, is_favorite, playback_speed_pct, scale_mode,
                dominant_color_rgb, brightness, contrast, saturation, gamma, ab_loop_a_secs, ab_loop_b_secs
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30, ?31, ?32, ?33)
            ON CONFLICT(id) DO UPDATE SET
                title = excluded.title,
                source = excluded.source,
                kind = excluded.kind,
                duration_secs = excluded.duration_secs,
                width = excluded.width,
                height = excluded.height,
                aspect_ratio = excluded.aspect_ratio,
                fps = excluded.fps,
                codec = excluded.codec,
                file_size = excluded.file_size,
                resolution_category = excluded.resolution_category,
                processing_state = excluded.processing_state,
                processing_error = excluded.processing_error,
                thumbnail_path = excluded.thumbnail_path,
                source_mtime = excluded.source_mtime,
                loop_playback = excluded.loop_playback,
                mute = excluded.mute,
                volume = excluded.volume,
                hwdec = excluded.hwdec,
                peak_ram_mb = COALESCE(excluded.peak_ram_mb, wallpapers.peak_ram_mb),
                peak_cpu_percent = COALESCE(excluded.peak_cpu_percent, wallpapers.peak_cpu_percent),
                video_rotation = COALESCE(excluded.video_rotation, wallpapers.video_rotation),
                is_favorite = excluded.is_favorite,
                playback_speed_pct = excluded.playback_speed_pct,
                scale_mode = excluded.scale_mode,
                dominant_color_rgb = COALESCE(excluded.dominant_color_rgb, wallpapers.dominant_color_rgb),
                brightness = excluded.brightness,
                contrast = excluded.contrast,
                saturation = excluded.saturation,
                gamma = excluded.gamma,
                ab_loop_a_secs = excluded.ab_loop_a_secs,
                ab_loop_b_secs = excluded.ab_loop_b_secs;
            "#,
            params![
                wp.id.to_string(),
                wp.title(),
                wp.source(),
                match wp.kind {
                    WallpaperKind::Video => "video",
                    WallpaperKind::Web => "web",
                    WallpaperKind::Scene => "scene",
                },
                wp.metadata.duration_secs,
                wp.metadata.width,
                wp.metadata.height,
                wp.metadata.aspect_ratio,
                wp.metadata.fps,
                wp.metadata.codec,
                wp.metadata.file_size,
                wp.metadata.resolution_category,
                state_str,
                wp.metadata.processing_error,
                wp.metadata.thumbnail_path,
                wp.metadata.source_mtime,
                if wp.config.loop_playback { 1 } else { 0 },
                if wp.config.mute { 1 } else { 0 },
                wp.config.volume,
                hwdec_str,
                wp.metadata.peak_ram_mb,
                wp.metadata.peak_cpu_percent,
                wp.config.video_rotation,
                if wp.metadata.is_favorite { 1 } else { 0 },
                wp.config.playback_speed_pct.clamp(25, 200),
                wp.config.scale_mode.as_str(),
                dominant_color_rgb,
                wp.config.brightness.clamp(-100, 100),
                wp.config.contrast.clamp(-100, 100),
                wp.config.saturation.clamp(-100, 100),
                wp.config.gamma.clamp(-100, 100),
                wp.config.ab_loop_a_secs.filter(|v| v.is_finite() && *v >= 0.0),
                wp.config.ab_loop_b_secs.filter(|v| v.is_finite() && *v >= 0.0),
            ],
        )?;
        Ok(())
    }

    /// Retrieves a wallpaper by ID.
    pub fn get(&self, id: WallpaperId) -> Result<Option<Wallpaper>, LibraryError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, title, source, kind, duration_secs, width, height, aspect_ratio, fps, codec,
                   file_size, resolution_category, processing_state, processing_error, thumbnail_path,
                   source_mtime, loop_playback, mute, volume, hwdec, peak_ram_mb, peak_cpu_percent, video_rotation, is_favorite, playback_speed_pct, scale_mode, tags_json, collection, last_played_at, mute_on_battery, mute_when_apps_json, dominant_color_rgb, brightness, contrast, saturation, gamma, ab_loop_a_secs, ab_loop_b_secs
            FROM wallpapers WHERE id = ?1;
            "#,
        )?;

        let result = stmt
            .query_row(params![id.to_string()], Self::row_to_wallpaper)
            .optional()?;

        Ok(result)
    }

    /// Lists all wallpapers in the library.
    pub fn list(&self) -> Result<Vec<Wallpaper>, LibraryError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, title, source, kind, duration_secs, width, height, aspect_ratio, fps, codec,
                   file_size, resolution_category, processing_state, processing_error, thumbnail_path,
                   source_mtime, loop_playback, mute, volume, hwdec, peak_ram_mb, peak_cpu_percent, video_rotation, is_favorite, playback_speed_pct, scale_mode, tags_json, collection, last_played_at, mute_on_battery, mute_when_apps_json, dominant_color_rgb, brightness, contrast, saturation, gamma, ab_loop_a_secs, ab_loop_b_secs
            FROM wallpapers ORDER BY created_at DESC;
            "#,
        )?;

        let iter = stmt.query_map([], Self::row_to_wallpaper)?;
        let mut wallpapers = Vec::new();
        for item in iter {
            wallpapers.push(item?);
        }
        Ok(wallpapers)
    }

    /// Lists wallpapers that are currently in pending or processing state.
    pub fn list_pending_or_processing(&self) -> Result<Vec<Wallpaper>, LibraryError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, title, source, kind, duration_secs, width, height, aspect_ratio, fps, codec,
                   file_size, resolution_category, processing_state, processing_error, thumbnail_path,
                   source_mtime, loop_playback, mute, volume, hwdec, peak_ram_mb, peak_cpu_percent, video_rotation, is_favorite, playback_speed_pct, scale_mode, tags_json, collection, last_played_at, mute_on_battery, mute_when_apps_json, dominant_color_rgb, brightness, contrast, saturation, gamma, ab_loop_a_secs, ab_loop_b_secs
            FROM wallpapers
            WHERE processing_state IN ('pending', 'processing')
            ORDER BY created_at ASC;
            "#,
        )?;

        let iter = stmt.query_map([], Self::row_to_wallpaper)?;
        let mut wallpapers = Vec::new();
        for item in iter {
            wallpapers.push(item?);
        }
        Ok(wallpapers)
    }

    /// Updates metadata and processing state for a wallpaper.
    /// Returns `Ok(true)` if the wallpaper row was updated, or `Ok(false)` if the wallpaper
    /// was deleted concurrently.
    pub fn update_metadata(
        &self,
        id: WallpaperId,
        metadata: &WallpaperMetadata,
    ) -> Result<bool, LibraryError> {
        let conn = self.conn.lock().unwrap();
        let state_str = match metadata.processing_state {
            ProcessingStatus::Pending => "pending",
            ProcessingStatus::Processing => "processing",
            ProcessingStatus::Completed => "completed",
            ProcessingStatus::Failed => "failed",
        };

        let affected = conn.execute(
            r#"
            UPDATE wallpapers SET
                title = ?2,
                source = ?3,
                duration_secs = ?4,
                width = ?5,
                height = ?6,
                aspect_ratio = ?7,
                fps = ?8,
                codec = ?9,
                file_size = ?10,
                resolution_category = ?11,
                processing_state = ?12,
                processing_error = ?13,
                thumbnail_path = ?14,
                source_mtime = ?15
            WHERE id = ?1;
            "#,
            params![
                id.to_string(),
                metadata.title,
                metadata.source,
                metadata.duration_secs,
                metadata.width,
                metadata.height,
                metadata.aspect_ratio,
                metadata.fps,
                metadata.codec,
                metadata.file_size,
                metadata.resolution_category,
                state_str,
                metadata.processing_error,
                metadata.thumbnail_path,
                metadata.source_mtime,
            ],
        )?;
        Ok(affected > 0)
    }

    /// Updates only the processing state and optional error message.
    /// Returns `Ok(true)` if the wallpaper row was updated, or `Ok(false)` if the wallpaper was deleted.
    pub fn set_processing_state(
        &self,
        id: WallpaperId,
        state: ProcessingStatus,
        error: Option<&str>,
    ) -> Result<bool, LibraryError> {
        let conn = self.conn.lock().unwrap();
        let state_str = match state {
            ProcessingStatus::Pending => "pending",
            ProcessingStatus::Processing => "processing",
            ProcessingStatus::Completed => "completed",
            ProcessingStatus::Failed => "failed",
        };

        let affected = conn.execute(
            r#"
            UPDATE wallpapers SET
                processing_state = ?2,
                processing_error = ?3
            WHERE id = ?1;
            "#,
            params![id.to_string(), state_str, error],
        )?;
        Ok(affected > 0)
    }

    /// Deletes a wallpaper by ID.
    pub fn delete(&self, id: WallpaperId) -> Result<bool, LibraryError> {
        let conn = self.conn.lock().unwrap();
        let affected = conn.execute(
            "DELETE FROM wallpapers WHERE id = ?1;",
            params![id.to_string()],
        )?;
        Ok(affected > 0)
    }

    /// Finds an existing wallpaper whose normalized source path matches `path`.
    pub fn find_by_source(&self, path: &Path) -> Result<Option<Wallpaper>, LibraryError> {
        let target_key = normalize_source_key(&path.to_string_lossy());
        let list = self.list()?;
        Ok(list
            .into_iter()
            .find(|wp| normalize_source_key(wp.source()) == target_key))
    }

    /// Removes duplicate library rows pointing to the same source file, keeping the best
    /// metadata/title entry and migrating monitor assignments and playlists to it.
    pub fn deduplicate_by_source(&self) -> Result<usize, LibraryError> {
        use std::collections::HashMap;

        let all = self.list()?;
        if all.len() < 2 {
            return Ok(0);
        }

        let mut groups: HashMap<String, Vec<Wallpaper>> = HashMap::new();
        for wp in all {
            groups
                .entry(normalize_source_key(wp.source()))
                .or_default()
                .push(wp);
        }

        let mut removed = 0usize;
        let conn = self.conn.lock().unwrap();
        let mut playlists = {
            let mut stmt = conn.prepare("SELECT id, wallpaper_ids_json FROM playlists;")?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            let mut items = Vec::new();
            for r in rows {
                items.push(r?);
            }
            items
        };

        for (_key, mut group) in groups {
            if group.len() <= 1 {
                continue;
            }
            // Pick best keeper: favorite > completed+thumb > descriptive title
            group.sort_by_key(|wp| {
                let fav = wp.metadata.is_favorite as u8;
                let ready = (wp.metadata.processing_state == ProcessingStatus::Completed
                    && wp
                        .metadata
                        .thumbnail_path
                        .as_deref()
                        .is_some_and(|p| Path::new(p).is_file())) as u8;
                let descriptive = (!is_bare_stem_title(wp.title(), wp.source())) as u8;
                std::cmp::Reverse((fav, ready, descriptive))
            });
            let keeper = group.remove(0);
            let keep_id_str = keeper.id.to_string();

            for dup in group {
                let dup_id_str = dup.id.to_string();
                conn.execute(
                    "UPDATE monitor_assignments SET wallpaper_id = ?1 WHERE wallpaper_id = ?2;",
                    params![keep_id_str, dup_id_str],
                )?;

                for (pl_id, ids_json) in &mut playlists {
                    if let Ok(mut ids) = serde_json::from_str::<Vec<WallpaperId>>(ids_json) {
                        let mut changed = false;
                        for id in &mut ids {
                            if *id == dup.id {
                                *id = keeper.id;
                                changed = true;
                            }
                        }
                        if changed {
                            let mut seen = std::collections::HashSet::new();
                            ids.retain(|id| seen.insert(*id));
                            if let Ok(updated_json) = serde_json::to_string(&ids) {
                                *ids_json = updated_json.clone();
                                conn.execute(
                                    "UPDATE playlists SET wallpaper_ids_json = ?1 WHERE id = ?2;",
                                    params![updated_json, pl_id.as_str()],
                                )?;
                            }
                        }
                    }
                }

                let deleted =
                    conn.execute("DELETE FROM wallpapers WHERE id = ?1;", params![dup_id_str])?;
                removed += deleted;
            }
        }

        Ok(removed)
    }

    /// Imports a video file into the library with metadata, deduplicating by source path.
    pub fn import_video(
        &self,
        path: impl AsRef<Path>,
        custom_title: Option<&str>,
        config: Option<PlaybackConfig>,
    ) -> Result<Wallpaper, LibraryError> {
        let path_ref = path.as_ref();
        if !path_ref.exists() {
            return Err(LibraryError::FileNotFound(path_ref.display().to_string()));
        }

        let extension = path_ref
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();

        let is_web = matches!(extension.as_str(), "html" | "htm");
        if !is_web
            && !matches!(
                extension.as_str(),
                "mp4" | "webm" | "mkv" | "mov" | "gif" | "jpg" | "jpeg" | "png" | "webp" | "bmp"
            )
        {
            return Err(LibraryError::UnsupportedFormat(extension));
        }

        if let Some(mut existing) = self.find_by_source(path_ref)? {
            let mut changed = false;
            if let Some(new_title) = custom_title.map(str::trim).filter(|t| !t.is_empty()) {
                if is_bare_stem_title(existing.title(), existing.source())
                    && !is_bare_stem_title(new_title, existing.source())
                {
                    existing.metadata.title = new_title.to_string();
                    changed = true;
                }
            }
            if let Some(cfg) = config {
                existing.config = cfg;
                changed = true;
            }
            if let Ok(meta) = std::fs::metadata(path_ref) {
                let len = meta.len();
                if existing.metadata.file_size != Some(len) {
                    existing.metadata.file_size = Some(len);
                    changed = true;
                }
                if let Ok(mtime) = meta.modified() {
                    if let Ok(duration) = mtime.duration_since(std::time::UNIX_EPOCH) {
                        let secs = duration.as_secs();
                        if existing.metadata.source_mtime != Some(secs) {
                            existing.metadata.source_mtime = Some(secs);
                            changed = true;
                        }
                    }
                }
            }
            if changed {
                self.insert(&existing)?;
            }
            return Ok(existing);
        }

        let title = custom_title.map(|t| t.to_string()).unwrap_or_else(|| {
            path_ref
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Untitled Video")
                .to_string()
        });

        let source = path_ref.to_string_lossy().to_string();
        let kind = if is_web {
            if path_ref
                .parent()
                .is_some_and(|dir| dir.join("scene_meta.json").is_file())
            {
                WallpaperKind::Scene
            } else {
                WallpaperKind::Web
            }
        } else {
            WallpaperKind::Video
        };
        let mut wp = Wallpaper::new(title, source, kind);
        if let Ok(meta) = std::fs::metadata(path_ref) {
            wp.metadata.file_size = Some(meta.len());
            if let Ok(mtime) = meta.modified() {
                if let Ok(duration) = mtime.duration_since(std::time::UNIX_EPOCH) {
                    wp.metadata.source_mtime = Some(duration.as_secs());
                }
            }
        }
        if let Some(cfg) = config {
            wp.config = cfg;
        }

        self.insert(&wp)?;
        Ok(wp)
    }

    fn row_to_wallpaper(row: &rusqlite::Row) -> Result<Wallpaper, rusqlite::Error> {
        let id_str: String = row.get(0)?;
        let title: String = row.get(1)?;
        let source: String = row.get(2)?;
        let kind_str: String = row.get(3)?;
        let duration_secs: Option<f64> = row.get(4)?;
        let width: Option<u32> = row.get(5)?;
        let height: Option<u32> = row.get(6)?;
        let aspect_ratio: Option<f64> = row.get(7)?;
        let fps: Option<f64> = row.get(8)?;
        let codec: Option<String> = row.get(9)?;
        let file_size: Option<u64> = row.get(10)?;
        let resolution_category: Option<String> = row.get(11)?;
        let processing_state_str: Option<String> = row.get(12)?;
        let processing_error: Option<String> = row.get(13)?;
        let thumbnail_path: Option<String> = row.get(14)?;
        let source_mtime: Option<u64> = row.get(15)?;
        let loop_playback: i32 = row.get(16)?;
        let mute: i32 = row.get(17)?;
        let volume: u32 = row.get(18)?;
        let hwdec_str: String = row.get(19)?;
        let peak_ram_mb: Option<u32> = row.get(20).ok();
        let peak_cpu_percent: Option<f64> = row.get(21).ok();
        let video_rotation: Option<u32> = row.get(22).ok();
        let is_favorite: bool = row.get::<_, i32>(23).unwrap_or(0) != 0;
        let playback_speed_pct: u32 = row.get::<_, u32>(24).unwrap_or(100).clamp(25, 200);
        let scale_mode = row
            .get::<_, String>(25)
            .ok()
            .and_then(|s| WallpaperScaleMode::parse(&s))
            .unwrap_or_default();
        let tags: Vec<String> = row
            .get::<_, String>(26)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let collection: Option<String> = row.get(27).ok().flatten();
        let last_played_at: Option<i64> = row.get(28).ok().flatten();
        let mute_on_battery: i64 = row.get(29).unwrap_or(0);
        let mute_when_apps: Vec<String> = row
            .get::<_, String>(30)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let dominant_color: Option<[u8; 3]> = row
            .get::<_, Option<String>>(31)
            .ok()
            .flatten()
            .and_then(|s| parse_rgb_string(&s));
        let brightness: i32 = row.get::<_, i32>(32).unwrap_or(0).clamp(-100, 100);
        let contrast: i32 = row.get::<_, i32>(33).unwrap_or(0).clamp(-100, 100);
        let saturation: i32 = row.get::<_, i32>(34).unwrap_or(0).clamp(-100, 100);
        let gamma: i32 = row.get::<_, i32>(35).unwrap_or(0).clamp(-100, 100);
        let ab_loop_a_secs: Option<f64> = row.get::<_, Option<f64>>(36).ok().flatten();
        let ab_loop_b_secs: Option<f64> = row.get::<_, Option<f64>>(37).ok().flatten();

        let id = id_str.parse::<WallpaperId>().map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, e)),
            )
        })?;

        let kind = match kind_str.as_str() {
            "web" => WallpaperKind::Web,
            "scene" => WallpaperKind::Scene,
            _ => WallpaperKind::Video,
        };

        let processing_state = match processing_state_str.as_deref() {
            Some("pending") => ProcessingStatus::Pending,
            Some("processing") => ProcessingStatus::Processing,
            Some("failed") => ProcessingStatus::Failed,
            _ => ProcessingStatus::Completed,
        };

        let hwdec = match hwdec_str.as_str() {
            "d3d11va" => HardwareAcceleration::D3d11va,
            "dxva2" => HardwareAcceleration::Dxva2,
            "no" => HardwareAcceleration::Disabled,
            _ => HardwareAcceleration::Auto,
        };

        Ok(Wallpaper {
            id,
            kind,
            metadata: WallpaperMetadata {
                title,
                source,
                duration_secs,
                width,
                height,
                aspect_ratio,
                fps,
                codec,
                file_size,
                resolution_category,
                processing_state,
                processing_error,
                thumbnail_path,
                source_mtime,
                peak_ram_mb,
                peak_cpu_percent,
                is_favorite,
                tags,
                collection,
                last_played_at,
                dominant_color,
            },
            config: PlaybackConfig {
                loop_playback: loop_playback != 0,
                mute: mute != 0,
                volume,
                hardware_acceleration: hwdec,
                video_rotation,
                playback_speed_pct,
                scale_mode,
                mute_on_battery: mute_on_battery != 0,
                mute_when_apps,
                brightness,
                contrast,
                saturation,
                gamma,
                ab_loop_a_secs,
                ab_loop_b_secs,
                source_dimensions: width.zip(height),
                ..Default::default()
            },
        })
    }

    /// Updates user-assigned tags and collection for a wallpaper.
    pub fn update_organization(
        &self,
        id: WallpaperId,
        tags: &[String],
        collection: Option<&str>,
    ) -> Result<bool, LibraryError> {
        let cleaned_tags: Vec<String> = tags
            .iter()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect();
        let tags_json = serde_json::to_string(&cleaned_tags).unwrap_or_else(|_| "[]".to_string());
        let coll = collection.map(str::trim).filter(|s| !s.is_empty());
        let conn = self.conn.lock().unwrap();
        let affected = conn.execute(
            "UPDATE wallpapers SET tags_json = ?2, collection = ?3 WHERE id = ?1;",
            params![id.to_string(), tags_json, coll],
        )?;
        Ok(affected > 0)
    }

    /// Updates a wallpaper's source path and resets processing status to completed (for repair).
    pub fn update_source_path(
        &self,
        id: WallpaperId,
        new_source: &str,
    ) -> Result<bool, LibraryError> {
        let conn = self.conn.lock().unwrap();
        let affected = conn.execute(
            "UPDATE wallpapers SET source = ?2, processing_state = 'completed', processing_error = NULL WHERE id = ?1;",
            params![id.to_string(), new_source],
        )?;
        Ok(affected > 0)
    }

    /// Persists full playback configuration for a wallpaper.
    pub fn update_config(
        &self,
        id: WallpaperId,
        cfg: &PlaybackConfig,
    ) -> Result<bool, LibraryError> {
        let apps_json =
            serde_json::to_string(&cfg.mute_when_apps).unwrap_or_else(|_| "[]".to_string());
        let conn = self.conn.lock().unwrap();
        let affected = conn.execute(
            "UPDATE wallpapers SET loop_playback = ?2, mute = ?3, volume = ?4, playback_speed_pct = ?5, scale_mode = ?6, video_rotation = ?7, mute_on_battery = ?8, mute_when_apps_json = ?9, brightness = ?10, contrast = ?11, saturation = ?12, gamma = ?13, ab_loop_a_secs = ?14, ab_loop_b_secs = ?15 WHERE id = ?1;",
            params![
                id.to_string(),
                if cfg.loop_playback { 1i64 } else { 0i64 },
                if cfg.mute { 1i64 } else { 0i64 },
                cfg.volume.min(100),
                cfg.playback_speed_pct.clamp(25, 200),
                cfg.scale_mode.as_str(),
                cfg.video_rotation,
                if cfg.mute_on_battery { 1i64 } else { 0i64 },
                apps_json,
                cfg.brightness.clamp(-100, 100),
                cfg.contrast.clamp(-100, 100),
                cfg.saturation.clamp(-100, 100),
                cfg.gamma.clamp(-100, 100),
                cfg.ab_loop_a_secs.filter(|v| v.is_finite() && *v >= 0.0),
                cfg.ab_loop_b_secs.filter(|v| v.is_finite() && *v >= 0.0),
            ],
        )?;
        Ok(affected > 0)
    }

    /// Updates the extracted dominant RGB color for a wallpaper.
    pub fn update_dominant_color(
        &self,
        id: WallpaperId,
        rgb: impl Into<Option<[u8; 3]>>,
    ) -> Result<bool, LibraryError> {
        let encoded = rgb.into().map(|[r, g, b]| format!("{r},{g},{b}"));
        let conn = self.conn.lock().unwrap();
        let affected = conn.execute(
            "UPDATE wallpapers SET dominant_color_rgb = ?2 WHERE id = ?1;",
            params![id.to_string(), encoded],
        )?;
        Ok(affected > 0)
    }

    /// Updates video color grading (`brightness`, `contrast`, `saturation`, `gamma`) and A-B loop trim points.
    #[allow(clippy::too_many_arguments)]
    pub fn update_video_grading_and_trim(
        &self,
        id: WallpaperId,
        brightness: i32,
        contrast: i32,
        saturation: i32,
        gamma: i32,
        ab_loop_a_secs: Option<f64>,
        ab_loop_b_secs: Option<f64>,
    ) -> Result<bool, LibraryError> {
        let clean_a = ab_loop_a_secs.filter(|v| v.is_finite() && *v >= 0.0);
        let clean_b = ab_loop_b_secs.filter(|v| v.is_finite() && *v >= 0.0);
        let conn = self.conn.lock().unwrap();
        let affected = conn.execute(
            "UPDATE wallpapers SET brightness = ?2, contrast = ?3, saturation = ?4, gamma = ?5, ab_loop_a_secs = ?6, ab_loop_b_secs = ?7 WHERE id = ?1;",
            params![
                id.to_string(),
                brightness.clamp(-100, 100),
                contrast.clamp(-100, 100),
                saturation.clamp(-100, 100),
                gamma.clamp(-100, 100),
                clean_a,
                clean_b,
            ],
        )?;
        Ok(affected > 0)
    }

    /// Resets playback configuration for a wallpaper back to safe defaults.
    pub fn reset_config(&self, id: WallpaperId) -> Result<bool, LibraryError> {
        let mut wp = match self.get(id)? {
            Some(w) => w,
            None => return Ok(false),
        };
        wp.config = PlaybackConfig::default();
        self.update_config(id, &wp.config)
    }

    /// Updates per-wallpaper audio rules (`volume`, `mute`, `mute_on_battery`, `mute_when_apps`).
    pub fn update_audio_rules(
        &self,
        id: WallpaperId,
        volume: u32,
        mute: bool,
        mute_on_battery: bool,
        mute_when_apps: Vec<String>,
    ) -> Result<bool, LibraryError> {
        let mut wp = match self.get(id)? {
            Some(w) => w,
            None => return Ok(false),
        };
        wp.config.volume = volume.min(100);
        wp.config.mute = mute;
        wp.config.mute_on_battery = mute_on_battery;
        wp.config.mute_when_apps = mute_when_apps
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        self.update_config(id, &wp.config)
    }

    /// Records the last-played Unix timestamp for a wallpaper.
    pub fn record_played(&self, id: WallpaperId, unix_secs: i64) -> Result<(), LibraryError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE wallpapers SET last_played_at = ?2 WHERE id = ?1;",
            params![id.to_string(), unix_secs],
        )?;
        Ok(())
    }

    /// Records initial 10-second peak RAM and CPU benchmark metrics for a wallpaper.
    pub fn update_benchmark(
        &self,
        id: WallpaperId,
        peak_ram_mb: u32,
        peak_cpu_percent: f64,
    ) -> Result<bool, LibraryError> {
        let conn = self.conn.lock().unwrap();
        let affected = conn.execute(
            "UPDATE wallpapers SET peak_ram_mb = ?2, peak_cpu_percent = ?3 WHERE id = ?1;",
            params![id.to_string(), peak_ram_mb, peak_cpu_percent],
        )?;
        Ok(affected > 0)
    }

    /// Updates playback rotation (e.g. 0, 90, 180, 270) for a wallpaper.
    pub fn update_rotation(&self, id: WallpaperId, rotation: u32) -> Result<bool, LibraryError> {
        let conn = self.conn.lock().unwrap();
        let affected = conn.execute(
            "UPDATE wallpapers SET video_rotation = ?2 WHERE id = ?1;",
            params![id.to_string(), rotation],
        )?;
        Ok(affected > 0)
    }

    /// Marks or unmarks a wallpaper as a favorite.
    pub fn set_favorite(&self, id: WallpaperId, favorite: bool) -> Result<bool, LibraryError> {
        let conn = self.conn.lock().unwrap();
        let affected = conn.execute(
            "UPDATE wallpapers SET is_favorite = ?2 WHERE id = ?1;",
            params![id.to_string(), if favorite { 1 } else { 0 }],
        )?;
        Ok(affected > 0)
    }

    /// Updates per-wallpaper playback settings (speed, fit mode, volume, mute).
    pub fn update_playback_config(
        &self,
        id: WallpaperId,
        speed_pct: Option<u32>,
        scale_mode: Option<WallpaperScaleMode>,
        volume: Option<u32>,
        mute: Option<bool>,
    ) -> Result<bool, LibraryError> {
        let conn = self.conn.lock().unwrap();
        let id_str = id.to_string();
        let mut updated = false;
        if let Some(speed) = speed_pct {
            let affected = conn.execute(
                "UPDATE wallpapers SET playback_speed_pct = ?2 WHERE id = ?1;",
                params![id_str, speed.clamp(25, 200)],
            )?;
            updated |= affected > 0;
        }
        if let Some(mode) = scale_mode {
            let affected = conn.execute(
                "UPDATE wallpapers SET scale_mode = ?2 WHERE id = ?1;",
                params![id_str, mode.as_str()],
            )?;
            updated |= affected > 0;
        }
        if let Some(vol) = volume {
            let affected = conn.execute(
                "UPDATE wallpapers SET volume = ?2 WHERE id = ?1;",
                params![id_str, vol.min(100)],
            )?;
            updated |= affected > 0;
        }
        if let Some(m) = mute {
            let affected = conn.execute(
                "UPDATE wallpapers SET mute = ?2 WHERE id = ?1;",
                params![id_str, if m { 1 } else { 0 }],
            )?;
            updated |= affected > 0;
        }
        Ok(updated)
    }

    /// Creates or updates a saved wallpaper playlist.
    pub fn save_playlist(&self, pl: &WallpaperPlaylist) -> Result<(), LibraryError> {
        let conn = self.conn.lock().unwrap();
        let json_ids = serde_json::to_string(&pl.wallpaper_ids).unwrap_or_else(|_| "[]".into());
        let time_slot_str = match pl.time_slot {
            ScheduleTimeSlot::AllDay => "all_day",
            ScheduleTimeSlot::Daytime => "daytime",
            ScheduleTimeSlot::Sunset => "sunset",
            ScheduleTimeSlot::Nighttime => "nighttime",
        };
        conn.execute(
            r#"
            INSERT INTO playlists (id, name, wallpaper_ids_json, interval_secs, shuffle, time_slot, created_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, datetime('now'))
            ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                wallpaper_ids_json = excluded.wallpaper_ids_json,
                interval_secs = excluded.interval_secs,
                shuffle = excluded.shuffle,
                time_slot = excluded.time_slot;
            "#,
            params![
                pl.id,
                pl.name,
                json_ids,
                pl.interval_secs,
                if pl.shuffle { 1 } else { 0 },
                time_slot_str,
            ],
        )?;
        Ok(())
    }

    /// Retrieves all saved playlists in chronological order.
    pub fn list_playlists(&self) -> Result<Vec<WallpaperPlaylist>, LibraryError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, name, wallpaper_ids_json, interval_secs, shuffle, created_at, time_slot FROM playlists ORDER BY created_at ASC;",
        )?;
        let iter = stmt.query_map([], |row| {
            let id: String = row.get(0)?;
            let name: String = row.get(1)?;
            let json_ids: String = row.get(2)?;
            let interval_secs: u64 = row.get(3)?;
            let shuffle: i32 = row.get(4)?;
            let created_at: String = row.get(5)?;
            let time_slot_str: Option<String> = row.get(6).ok();
            let time_slot = match time_slot_str.as_deref() {
                Some("daytime") => ScheduleTimeSlot::Daytime,
                Some("sunset") => ScheduleTimeSlot::Sunset,
                Some("nighttime") => ScheduleTimeSlot::Nighttime,
                _ => ScheduleTimeSlot::AllDay,
            };
            let wallpaper_ids: Vec<WallpaperId> =
                serde_json::from_str(&json_ids).unwrap_or_default();
            Ok(WallpaperPlaylist {
                id,
                name,
                wallpaper_ids,
                interval_secs,
                shuffle: shuffle != 0,
                created_at,
                time_slot,
            })
        })?;
        let mut playlists = Vec::new();
        for pl in iter {
            playlists.push(pl?);
        }
        Ok(playlists)
    }

    /// Deletes a saved playlist by ID.
    pub fn delete_playlist(&self, id: &str) -> Result<bool, LibraryError> {
        let conn = self.conn.lock().unwrap();
        let affected = conn.execute("DELETE FROM playlists WHERE id = ?1;", params![id])?;
        Ok(affected > 0)
    }
}

fn parse_rgb_string(raw: &str) -> Option<[u8; 3]> {
    let trimmed = raw.trim();
    if trimmed.starts_with('[') {
        if let Ok(arr) = serde_json::from_str::<[u8; 3]>(trimmed) {
            return Some(arr);
        }
    }
    let mut parts = trimmed.split(',').map(|p| p.trim().parse::<u8>().ok());
    let r = parts.next()??;
    let g = parts.next()??;
    let b = parts.next()??;
    Some([r, g, b])
}

/// Normalizes a wallpaper source path into a canonical comparison key.
pub fn normalize_source_key(source: &str) -> String {
    let trimmed = source.trim();
    let canonical = std::fs::canonicalize(trimmed)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| trimmed.to_string());
    let without_verbatim = canonical.strip_prefix(r"\\?\").unwrap_or(&canonical);
    if cfg!(windows) {
        without_verbatim.replace('/', "\\").to_ascii_lowercase()
    } else {
        without_verbatim.replace('\\', "/")
    }
}

fn is_bare_stem_title(title: &str, source: &str) -> bool {
    let t = title.trim();
    if t.is_empty() || t.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    let stem = Path::new(source)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let norm = |s: &str| -> String {
        s.chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect()
    };
    !stem.is_empty() && norm(t) == norm(stem)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::categorize_resolution;

    #[test]
    fn library_crud_operations() {
        let library = WallpaperLibrary::in_memory().unwrap();
        let wp = Wallpaper::new("Nature Loop", "wallpapers/nature.mp4", WallpaperKind::Video);

        // Insert
        library.insert(&wp).unwrap();

        // Get
        let retrieved = library.get(wp.id).unwrap().expect("wallpaper must exist");
        assert_eq!(retrieved.title(), "Nature Loop");
        assert_eq!(retrieved.source(), "wallpapers/nature.mp4");
        assert_eq!(retrieved.kind, WallpaperKind::Video);
        assert!(retrieved.config.loop_playback);
        assert!(retrieved.config.mute);

        // List
        let list = library.list().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, wp.id);

        // Delete
        let deleted = library.delete(wp.id).unwrap();
        assert!(deleted);
        assert!(library.get(wp.id).unwrap().is_none());

        // Engine settings
        library
            .set_setting("performance_profile", "performance")
            .unwrap();
        let setting = library.get_setting("performance_profile").unwrap();
        assert_eq!(setting.as_deref(), Some("performance"));

        // Monitor assignment
        let wp2 = Wallpaper::new("Abstract", "wallpapers/abstract.webm", WallpaperKind::Video);
        library.insert(&wp2).unwrap();
        library
            .set_monitor_assignment(r"\\.\DISPLAY1", wp2.id)
            .unwrap();
        let assigned = library.get_monitor_assignment(r"\\.\DISPLAY1").unwrap();
        assert_eq!(assigned, Some(wp2.id));
    }

    #[test]
    fn test_open_existing_database_non_destructive_migration() {
        let temp_dir = std::env::temp_dir();
        let db_file = temp_dir.join(format!("test_wp_lib_{}.db", uuid::Uuid::new_v4()));

        // 1. Create v1 database with only the wallpapers table
        {
            let conn = rusqlite::Connection::open(&db_file).unwrap();
            conn.execute_batch(
                r#"
                CREATE TABLE wallpapers (
                    id TEXT PRIMARY KEY,
                    title TEXT NOT NULL,
                    source TEXT NOT NULL,
                    kind TEXT NOT NULL,
                    duration_secs REAL,
                    width INTEGER,
                    height INTEGER,
                    thumbnail_path TEXT,
                    loop_playback INTEGER NOT NULL DEFAULT 1,
                    mute INTEGER NOT NULL DEFAULT 1,
                    volume INTEGER NOT NULL DEFAULT 100,
                    hwdec TEXT NOT NULL DEFAULT 'auto',
                    created_at TEXT NOT NULL DEFAULT (datetime('now'))
                );
                INSERT INTO wallpapers (id, title, source, kind)
                VALUES ('f47ac10b-58cc-4372-a567-0e02b2c3d479', 'Existing V1 Wallpaper', 'video.mp4', 'video');
                "#,
            ).unwrap();
        }

        // 2. Open via WallpaperLibrary which executes IF NOT EXISTS migrations
        let lib = WallpaperLibrary::open(&db_file).unwrap();

        // 3. Verify original data was preserved
        let id = "f47ac10b-58cc-4372-a567-0e02b2c3d479"
            .parse::<WallpaperId>()
            .unwrap();
        let existing = lib.get(id).unwrap().expect("v1 data must be preserved");
        assert_eq!(existing.title(), "Existing V1 Wallpaper");

        // 4. Verify new tables are usable without conflicts
        lib.set_setting("migrated", "true").unwrap();
        assert_eq!(
            lib.get_setting("migrated").unwrap().as_deref(),
            Some("true")
        );

        lib.set_monitor_assignment(r"\\.\DISPLAY2", id).unwrap();
        assert_eq!(
            lib.get_monitor_assignment(r"\\.\DISPLAY2").unwrap(),
            Some(id)
        );

        // Cleanup
        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn test_metadata_updates_and_processing_states() {
        let library = WallpaperLibrary::in_memory().unwrap();
        let wp = Wallpaper::new("Metadata Test", "video.mp4", WallpaperKind::Video);
        library.insert(&wp).unwrap();

        // Initially Pending
        let pending = library.list_pending_or_processing().unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].id, wp.id);
        assert_eq!(
            pending[0].metadata.processing_state,
            ProcessingStatus::Pending
        );

        // Update to Processing
        library
            .set_processing_state(wp.id, ProcessingStatus::Processing, None)
            .unwrap();
        let processing = library.get(wp.id).unwrap().unwrap();
        assert_eq!(
            processing.metadata.processing_state,
            ProcessingStatus::Processing
        );

        // Update with full completed metadata
        let mut meta = processing.metadata.clone();
        meta.duration_secs = Some(15.5);
        meta.width = Some(3840);
        meta.height = Some(2160);
        meta.aspect_ratio = Some(16.0 / 9.0);
        meta.fps = Some(60.0);
        meta.codec = Some("hevc".into());
        meta.file_size = Some(1024 * 1024 * 25);
        meta.resolution_category = Some(categorize_resolution(3840, 2160).into());
        meta.thumbnail_path = Some("C:\\AppData\\thumbnails\\test.jpg".into());
        meta.processing_state = ProcessingStatus::Completed;

        let updated = library.update_metadata(wp.id, &meta).unwrap();
        assert!(
            updated,
            "update_metadata on existing wallpaper should return true"
        );

        let completed = library.get(wp.id).unwrap().unwrap();
        assert_eq!(
            completed.metadata.processing_state,
            ProcessingStatus::Completed
        );
        assert_eq!(completed.metadata.duration_secs, Some(15.5));
        assert_eq!(completed.metadata.width, Some(3840));
        assert_eq!(completed.metadata.height, Some(2160));
        assert_eq!(completed.metadata.fps, Some(60.0));
        assert_eq!(completed.metadata.codec.as_deref(), Some("hevc"));
        assert_eq!(
            completed.metadata.resolution_category.as_deref(),
            Some("4K UHD")
        );
        assert_eq!(
            completed.metadata.thumbnail_path.as_deref(),
            Some("C:\\AppData\\thumbnails\\test.jpg")
        );

        // list_pending_or_processing should now be empty
        let pending_after = library.list_pending_or_processing().unwrap();
        assert!(pending_after.is_empty());

        // Test failure state
        library
            .set_processing_state(
                wp.id,
                ProcessingStatus::Failed,
                Some("Corrupted file header"),
            )
            .unwrap();
        let failed = library.get(wp.id).unwrap().unwrap();
        assert_eq!(failed.metadata.processing_state, ProcessingStatus::Failed);
        assert_eq!(
            failed.metadata.processing_error.as_deref(),
            Some("Corrupted file header")
        );
    }

    #[test]
    fn test_categorize_resolution_helper() {
        assert_eq!(categorize_resolution(7680, 4320), "8K UHD");
        assert_eq!(categorize_resolution(3840, 2160), "4K UHD");
        assert_eq!(categorize_resolution(2560, 1440), "1440p QHD");
        assert_eq!(categorize_resolution(1920, 1080), "1080p FHD");
        assert_eq!(categorize_resolution(1280, 720), "720p HD");
        assert_eq!(categorize_resolution(854, 480), "480p SD");
        assert_eq!(categorize_resolution(640, 360), "SD");
    }

    #[test]
    fn test_set_favorite_persistence() {
        let library = WallpaperLibrary::in_memory().unwrap();
        let wp = Wallpaper::new("Favorite Loop", "fav.mp4", WallpaperKind::Video);
        library.insert(&wp).unwrap();

        let fetched = library.get(wp.id).unwrap().unwrap();
        assert!(!fetched.metadata.is_favorite);

        assert!(library.set_favorite(wp.id, true).unwrap());
        let fetched = library.get(wp.id).unwrap().unwrap();
        assert!(fetched.metadata.is_favorite);
        let listed = library.list().unwrap();
        assert!(listed[0].metadata.is_favorite);

        assert!(library.set_favorite(wp.id, false).unwrap());
        assert!(!library.get(wp.id).unwrap().unwrap().metadata.is_favorite);
    }

    #[test]
    fn import_video_deduplicates_same_source_path() {
        let tmp = std::env::temp_dir().join(format!(
            "rw-lib-dedup-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        let file = tmp.join("10621.mp4");
        std::fs::write(&file, b"mp4bytes").unwrap();

        let lib = WallpaperLibrary::in_memory().unwrap();
        let first = lib.import_video(&file, None, None).unwrap();
        let second = lib
            .import_video(&file, Some("Midnight Lady Carlotta"), None)
            .unwrap();

        assert_eq!(first.id, second.id);
        assert_eq!(second.title(), "Midnight Lady Carlotta");
        assert_eq!(lib.list().unwrap().len(), 1);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn deduplicate_by_source_cleans_legacy_duplicates_and_migrates_assignments() {
        let tmp = std::env::temp_dir().join(format!(
            "rw-lib-legacy-dedup-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        let file = tmp.join("wallhaven-d8vvlo.png");
        std::fs::write(&file, b"pngbytes").unwrap();

        let lib = WallpaperLibrary::in_memory().unwrap();
        let bare = Wallpaper::new(
            "wallhaven-d8vvlo",
            file.to_string_lossy().to_string(),
            WallpaperKind::Video,
        );
        let descriptive = Wallpaper::new(
            "Wallhaven Neon Skyline",
            file.to_string_lossy().to_string(),
            WallpaperKind::Video,
        );
        lib.insert(&bare).unwrap();
        lib.insert(&descriptive).unwrap();
        lib.set_monitor_assignment(r"\\.\DISPLAY1", bare.id)
            .unwrap();

        let removed = lib.deduplicate_by_source().unwrap();
        assert_eq!(removed, 1);
        let remaining = lib.list().unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, descriptive.id);
        assert_eq!(
            lib.get_monitor_assignment(r"\\.\DISPLAY1").unwrap(),
            Some(descriptive.id)
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn persists_dominant_color_and_video_grading_ab_loop() {
        let lib = WallpaperLibrary::in_memory().unwrap();
        let wp = Wallpaper::new("Graded Clip", "clip.mp4", WallpaperKind::Video);
        lib.insert(&wp).unwrap();

        assert!(lib.update_dominant_color(wp.id, [34, 128, 210]).unwrap());
        assert!(lib
            .update_video_grading_and_trim(wp.id, 15, -10, 25, 5, Some(2.5), Some(14.0))
            .unwrap());

        let loaded = lib.get(wp.id).unwrap().unwrap();
        assert_eq!(loaded.metadata.dominant_color, Some([34, 128, 210]));
        assert_eq!(loaded.config.brightness, 15);
        assert_eq!(loaded.config.contrast, -10);
        assert_eq!(loaded.config.saturation, 25);
        assert_eq!(loaded.config.gamma, 5);
        assert_eq!(loaded.config.ab_loop_a_secs, Some(2.5));
        assert_eq!(loaded.config.ab_loop_b_secs, Some(14.0));

        // Verify update_config persists changes too
        let mut updated_cfg = loaded.config.clone();
        updated_cfg.brightness = -20;
        updated_cfg.ab_loop_a_secs = None;
        updated_cfg.ab_loop_b_secs = None;
        assert!(lib.update_config(wp.id, &updated_cfg).unwrap());
        let reloaded = lib.get(wp.id).unwrap().unwrap();
        assert_eq!(reloaded.config.brightness, -20);
        assert_eq!(reloaded.config.ab_loop_a_secs, None);
        assert_eq!(reloaded.config.ab_loop_b_secs, None);
    }
}
