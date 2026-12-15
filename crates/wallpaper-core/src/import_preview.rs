//! Pre-import inspection: wallpaper type, archive size, estimated disk usage, warnings, and duplicate detection.

use crate::zip_wallpaper::is_zip_file;
use crate::{Wallpaper, WallpaperId, WallpaperKind};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const LARGE_ARCHIVE_WARN_BYTES: u64 = 250 * 1024 * 1024;
const HIGH_EXPANSION_WARN_RATIO: u64 = 10;

/// Metadata, disk estimate, safety warnings, and duplicate status shown before importing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportPreview {
    pub path: String,
    pub title: String,
    pub detected_kind: WallpaperKind,
    pub file_size_bytes: u64,
    pub estimated_disk_bytes: u64,
    pub entry_count: usize,
    pub warnings: Vec<String>,
    pub duplicate_wallpaper_id: Option<WallpaperId>,
    pub duplicate_title: Option<String>,
}

fn normalize_for_cmp(p: &Path) -> String {
    let resolved = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let mut s = resolved.to_string_lossy().to_ascii_lowercase();
    if let Some(stripped) = s.strip_prefix(r"\\?\") {
        s = stripped.to_string();
    }
    s.replace('/', "\\")
}

fn detect_kind_from_path(path: &Path) -> WallpaperKind {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "bmp" | "webp" => WallpaperKind::Video,
        "html" | "htm" => WallpaperKind::Web,
        "pkg" => WallpaperKind::Scene,
        _ => WallpaperKind::Video,
    }
}

/// Quickly inspects a ZIP central directory to estimate uncompressed size, entry count, and kind.
fn inspect_zip_summary(path: &Path) -> (WallpaperKind, u64, usize, Vec<String>) {
    let mut warnings = Vec::new();
    let Ok(mut file) = File::open(path) else {
        return (
            WallpaperKind::Video,
            0,
            0,
            vec!["Could not open ZIP file".into()],
        );
    };
    let Ok(len) = file.seek(SeekFrom::End(0)) else {
        return (WallpaperKind::Video, 0, 0, Vec::new());
    };
    let tail_len = len.min(65536) as usize;
    if file.seek(SeekFrom::End(-(tail_len as i64))).is_err() {
        return (WallpaperKind::Video, 0, 0, Vec::new());
    }
    let mut tail = vec![0u8; tail_len];
    if file.read_exact(&mut tail).is_err() {
        return (WallpaperKind::Video, 0, 0, Vec::new());
    }
    let Some(eocd_rel) = tail.windows(4).rposition(|w| w == [0x50, 0x4b, 0x05, 0x06]) else {
        return (
            WallpaperKind::Video,
            len,
            0,
            vec!["ZIP End-of-Central-Directory header not found".into()],
        );
    };
    if eocd_rel + 22 > tail.len() {
        return (WallpaperKind::Video, len, 0, Vec::new());
    }
    let entry_count = u16::from_le_bytes([tail[eocd_rel + 10], tail[eocd_rel + 11]]) as usize;
    let cd_size = u32::from_le_bytes([
        tail[eocd_rel + 12],
        tail[eocd_rel + 13],
        tail[eocd_rel + 14],
        tail[eocd_rel + 15],
    ]) as u64;
    let cd_offset = u32::from_le_bytes([
        tail[eocd_rel + 16],
        tail[eocd_rel + 17],
        tail[eocd_rel + 18],
        tail[eocd_rel + 19],
    ]) as u64;

    if cd_offset + cd_size > len || cd_size > 16 * 1024 * 1024 {
        warnings.push(
            "Central directory size is unusual; extraction will enforce strict byte limits".into(),
        );
        return (WallpaperKind::Video, len, entry_count, warnings);
    }

    if file.seek(SeekFrom::Start(cd_offset)).is_err() {
        return (WallpaperKind::Video, len, entry_count, warnings);
    }
    let mut cd = vec![0u8; cd_size as usize];
    if file.read_exact(&mut cd).is_err() {
        return (WallpaperKind::Video, len, entry_count, warnings);
    }

    let mut pos = 0usize;
    let mut est_uncompressed: u64 = 0;
    let mut has_scene = false;
    let mut has_web = false;
    let mut has_video = false;
    let mut has_image = false;
    let mut has_traversal = false;

    while pos + 46 <= cd.len() {
        if cd[pos..pos + 4] != [0x50, 0x4b, 0x01, 0x02] {
            break;
        }
        let uncomp_size =
            u32::from_le_bytes([cd[pos + 24], cd[pos + 25], cd[pos + 26], cd[pos + 27]]) as u64;
        let name_len = u16::from_le_bytes([cd[pos + 28], cd[pos + 29]]) as usize;
        let extra_len = u16::from_le_bytes([cd[pos + 30], cd[pos + 31]]) as usize;
        let comment_len = u16::from_le_bytes([cd[pos + 32], cd[pos + 33]]) as usize;
        let header_end = pos + 46 + name_len + extra_len + comment_len;
        if header_end > cd.len() {
            break;
        }
        let name = String::from_utf8_lossy(&cd[pos + 46..pos + 46 + name_len]).to_ascii_lowercase();
        if name.contains("..") || name.starts_with('/') || name.starts_with('\\') {
            has_traversal = true;
        }
        if name.ends_with(".pkg") || name.ends_with("scene.json") {
            has_scene = true;
        } else if name.ends_with("index.html") || name.ends_with(".html") {
            has_web = true;
        } else if name.ends_with(".mp4")
            || name.ends_with(".webm")
            || name.ends_with(".mkv")
            || name.ends_with(".mov")
        {
            has_video = true;
        } else if name.ends_with(".png")
            || name.ends_with(".jpg")
            || name.ends_with(".jpeg")
            || name.ends_with(".webp")
        {
            has_image = true;
        }
        est_uncompressed = est_uncompressed.saturating_add(uncomp_size);
        pos = header_end;
    }

    if has_traversal {
        warnings.push("Archive contains unsafe path entries (will be rejected on extract)".into());
    }
    if len > 0 && est_uncompressed / len.max(1) >= HIGH_EXPANSION_WARN_RATIO {
        warnings.push("High compression ratio detected; streaming limits will be enforced".into());
    }
    let kind = if has_scene {
        WallpaperKind::Scene
    } else if has_video {
        WallpaperKind::Video
    } else if has_web {
        WallpaperKind::Web
    } else if has_image {
        WallpaperKind::Video
    } else {
        warnings.push("Archive does not appear to contain a recognized wallpaper".into());
        WallpaperKind::Video
    };

    (kind, est_uncompressed.max(len), entry_count, warnings)
}

/// Inspects a candidate file before importing into the library.
pub fn inspect_import_candidate(
    path: &Path,
    existing: &[Wallpaper],
) -> Result<ImportPreview, String> {
    if !path.is_file() {
        return Err(format!("File does not exist: {}", path.display()));
    }
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    let file_size_bytes = meta.len();
    let title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(crate::clean_wallpaper_zip_title)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Untitled Wallpaper".to_string());

    let (detected_kind, estimated_disk_bytes, entry_count, mut warnings, title_override) =
        if is_zip_file(path) {
            if let Some(pack) = crate::wallpaper_pack::read_pack_manifest_from_zip(path) {
                let (_, est_bytes, entries, mut w) = inspect_zip_summary(path);
                if !pack.tags.is_empty() {
                    w.push(format!(
                        "Shareable pack ({} tags included)",
                        pack.tags.len()
                    ));
                }
                (pack.kind, est_bytes, entries, w, Some(pack.title))
            } else {
                let (k, b, e, w) = inspect_zip_summary(path);
                (k, b, e, w, None)
            }
        } else {
            (
                detect_kind_from_path(path),
                file_size_bytes,
                1,
                Vec::new(),
                None,
            )
        };
    let title = title_override.unwrap_or(title);

    if estimated_disk_bytes > LARGE_ARCHIVE_WARN_BYTES {
        let mb = estimated_disk_bytes / (1024 * 1024);
        warnings.push(format!("Large wallpaper ({mb} MB estimated on disk)"));
    }

    // Duplicate detection: exact normalized path OR matching filename + file size.
    let cand_norm = normalize_for_cmp(path);
    let cand_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut duplicate = None;
    for wp in existing {
        let wp_path = Path::new(wp.source());
        if normalize_for_cmp(wp_path) == cand_norm {
            duplicate = Some((wp.id, wp.title().to_string()));
            break;
        }
        let wp_name = wp_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !cand_name.is_empty()
            && wp_name == cand_name
            && std::fs::metadata(wp_path).is_ok_and(|m| m.len() == file_size_bytes)
        {
            duplicate = Some((wp.id, wp.title().to_string()));
            break;
        }
    }

    Ok(ImportPreview {
        path: path.to_string_lossy().to_string(),
        title,
        detected_kind,
        file_size_bytes,
        estimated_disk_bytes,
        entry_count,
        warnings,
        duplicate_wallpaper_id: duplicate.as_ref().map(|(id, _)| *id),
        duplicate_title: duplicate.map(|(_, t)| t),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn inspects_media_and_detects_duplicates() {
        let dir = std::env::temp_dir().join(format!("rw_preview_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file_path = dir.join("ocean_waves.mp4");
        std::fs::write(&file_path, vec![0u8; 4096]).unwrap();

        let existing = Wallpaper::new(
            "Ocean Waves",
            &*file_path.to_string_lossy(),
            WallpaperKind::Video,
        );
        let preview =
            inspect_import_candidate(&file_path, std::slice::from_ref(&existing)).unwrap();
        assert_eq!(preview.detected_kind, WallpaperKind::Video);
        assert_eq!(preview.file_size_bytes, 4096);
        assert_eq!(preview.estimated_disk_bytes, 4096);
        assert_eq!(preview.duplicate_wallpaper_id, Some(existing.id));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn inspects_zip_archive_type_disk_estimate_and_warnings() {
        let dir = std::env::temp_dir().join(format!("rw_zip_prev_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let zip_path = dir.join("scene_pack.zip");
        // Build a minimal stored ZIP with scene.pkg
        let mut f = File::create(&zip_path).unwrap();
        let name = b"scene.pkg";
        let payload = b"PKGV0001";
        let cd_offset = (30 + name.len() + payload.len()) as u32;
        // Local file header
        f.write_all(&[0x50, 0x4b, 0x03, 0x04]).unwrap();
        f.write_all(&20u16.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&0u32.to_le_bytes()).unwrap();
        f.write_all(&(payload.len() as u32).to_le_bytes()).unwrap();
        f.write_all(&(payload.len() as u32).to_le_bytes()).unwrap();
        f.write_all(&(name.len() as u16).to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(name).unwrap();
        f.write_all(payload).unwrap();
        // Central directory header
        f.write_all(&[0x50, 0x4b, 0x01, 0x02]).unwrap();
        f.write_all(&20u16.to_le_bytes()).unwrap();
        f.write_all(&20u16.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&0u32.to_le_bytes()).unwrap();
        f.write_all(&(payload.len() as u32).to_le_bytes()).unwrap();
        f.write_all(&(payload.len() as u32).to_le_bytes()).unwrap();
        f.write_all(&(name.len() as u16).to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&0u32.to_le_bytes()).unwrap();
        f.write_all(&0u32.to_le_bytes()).unwrap();
        f.write_all(name).unwrap();
        let cd_size = (46 + name.len()) as u32;
        // EOCD
        f.write_all(&[0x50, 0x4b, 0x05, 0x06]).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&1u16.to_le_bytes()).unwrap();
        f.write_all(&1u16.to_le_bytes()).unwrap();
        f.write_all(&cd_size.to_le_bytes()).unwrap();
        f.write_all(&cd_offset.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        drop(f);

        let preview = inspect_import_candidate(&zip_path, &[]).unwrap();
        assert_eq!(preview.detected_kind, WallpaperKind::Scene);
        assert_eq!(preview.entry_count, 1);
        assert!(preview.duplicate_wallpaper_id.is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
