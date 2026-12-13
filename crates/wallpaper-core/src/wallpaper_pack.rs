//! Shareable wallpaper packs (`.rwpack.zip`) bundling media, preview, settings, and metadata.

use crate::scene_pkg::SceneUserSettings;
use crate::{PlaybackConfig, Wallpaper, WallpaperKind};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub const WALLPAPER_PACK_SCHEMA_VERSION: u32 = 1;
pub const PACK_MANIFEST_FILENAME: &str = "rwpack.json";
const MAX_PACK_ENTRY_BYTES: usize = 512 * 1024 * 1024;

/// Metadata manifest stored inside a shareable `.rwpack.zip`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WallpaperPackManifest {
    pub schema_version: u32,
    pub title: String,
    pub kind: WallpaperKind,
    pub entry_file: String,
    #[serde(default)]
    pub preview_file: Option<String>,
    #[serde(default)]
    pub config: PlaybackConfig,
    #[serde(default)]
    pub scene_settings: Option<SceneUserSettings>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub collection: Option<String>,
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Writes a clean stored (method 0) ZIP archive from `(relative_name, bytes)` pairs.
fn write_stored_zip(dest_zip: &Path, entries: &[(String, Vec<u8>)]) -> Result<u64, String> {
    if let Some(parent) = dest_zip.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Failed to create export folder: {e}"))?;
    }
    let mut out = File::create(dest_zip).map_err(|e| format!("Failed to create pack: {e}"))?;
    let mut central_dir = Vec::new();
    let mut offset: u32 = 0;

    for (name, data) in entries {
        let name_bytes = name.as_bytes();
        let crc = crc32(data);
        let size = u32::try_from(data.len()).map_err(|_| "Pack entry exceeds 4 GiB".to_string())?;

        // Local file header (30 bytes + name)
        out.write_all(&0x0403_4B50u32.to_le_bytes()).map_err(|e| e.to_string())?;
        out.write_all(&20u16.to_le_bytes()).map_err(|e| e.to_string())?; // version needed
        out.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?; // flags
        out.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?; // method: stored
        out.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?; // mod time
        out.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?; // mod date
        out.write_all(&crc.to_le_bytes()).map_err(|e| e.to_string())?;
        out.write_all(&size.to_le_bytes()).map_err(|e| e.to_string())?;
        out.write_all(&size.to_le_bytes()).map_err(|e| e.to_string())?;
        out.write_all(&(name_bytes.len() as u16).to_le_bytes()).map_err(|e| e.to_string())?;
        out.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?; // extra len
        out.write_all(name_bytes).map_err(|e| e.to_string())?;
        out.write_all(data).map_err(|e| e.to_string())?;

        // Central directory header (46 bytes + name)
        central_dir.extend_from_slice(&0x0201_4B50u32.to_le_bytes());
        central_dir.extend_from_slice(&20u16.to_le_bytes()); // version made by
        central_dir.extend_from_slice(&20u16.to_le_bytes()); // version needed
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // flags
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // stored
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&crc.to_le_bytes());
        central_dir.extend_from_slice(&size.to_le_bytes());
        central_dir.extend_from_slice(&size.to_le_bytes());
        central_dir.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // extra len
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // comment len
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // disk start
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        central_dir.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        central_dir.extend_from_slice(&offset.to_le_bytes());
        central_dir.extend_from_slice(name_bytes);

        offset = offset
            .checked_add(30 + name_bytes.len() as u32 + size)
            .ok_or_else(|| "Pack exceeds 4 GiB ZIP limit".to_string())?;
    }

    let cd_size = central_dir.len() as u32;
    let count = entries.len() as u16;
    out.write_all(&central_dir).map_err(|e| e.to_string())?;
    // End of central directory (22 bytes)
    out.write_all(&0x0605_4B50u32.to_le_bytes()).map_err(|e| e.to_string())?;
    out.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?;
    out.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?;
    out.write_all(&count.to_le_bytes()).map_err(|e| e.to_string())?;
    out.write_all(&count.to_le_bytes()).map_err(|e| e.to_string())?;
    out.write_all(&cd_size.to_le_bytes()).map_err(|e| e.to_string())?;
    out.write_all(&offset.to_le_bytes()).map_err(|e| e.to_string())?;
    out.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?;

    let total_len = out.metadata().map(|m| m.len()).unwrap_or(0);
    Ok(total_len)
}

/// Exports `wallpaper` (media or scene folder), its thumbnail, settings, and metadata to a `.rwpack.zip`.
pub fn export_wallpaper_pack(
    wallpaper: &Wallpaper,
    scene_settings: Option<&SceneUserSettings>,
    dest_zip: &Path,
) -> Result<u64, String> {
    let source_path = Path::new(wallpaper.source());
    if !source_path.is_file() {
        return Err(format!("Source file missing: {}", source_path.display()));
    }

    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    let entry_name = source_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("wallpaper.bin")
        .to_string();

    if wallpaper.kind == WallpaperKind::Scene {
        if let Some(dir) = source_path.parent() {
            for item in fs::read_dir(dir).map_err(|e| e.to_string())? {
                let item = item.map_err(|e| e.to_string())?;
                let p = item.path();
                if p.is_file() {
                    if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                        let bytes = fs::read(&p).map_err(|e| e.to_string())?;
                        entries.push((name.to_string(), bytes));
                    }
                }
            }
        }
    } else {
        let bytes = fs::read(source_path).map_err(|e| format!("Failed to read media: {e}"))?;
        entries.push((entry_name.clone(), bytes));
    }

    let mut preview_file: Option<String> = None;
    if let Some(ref thumb_str) = wallpaper.metadata.thumbnail_path {
        let thumb_p = Path::new(thumb_str);
        if thumb_p.is_file() {
            let thumb_name = "preview_thumb.jpg".to_string();
            if !entries.iter().any(|(n, _)| n == &thumb_name) {
                if let Ok(bytes) = fs::read(thumb_p) {
                    entries.push((thumb_name.clone(), bytes));
                }
            }
            preview_file = Some(thumb_name);
        }
    }

    let manifest = WallpaperPackManifest {
        schema_version: WALLPAPER_PACK_SCHEMA_VERSION,
        title: wallpaper.title().to_string(),
        kind: wallpaper.kind,
        entry_file: entry_name,
        preview_file,
        config: wallpaper.config.clone(),
        scene_settings: scene_settings.cloned(),
        tags: wallpaper.metadata.tags.clone(),
        collection: wallpaper.metadata.collection.clone(),
    };
    let manifest_bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|e| format!("Failed to serialize pack manifest: {e}"))?;
    entries.push((PACK_MANIFEST_FILENAME.to_string(), manifest_bytes));

    write_stored_zip(dest_zip, &entries)
}

/// Reads `rwpack.json` from a ZIP file without extracting the archive.
pub fn read_pack_manifest_from_zip(zip_path: &Path) -> Option<WallpaperPackManifest> {
    let mut file = File::open(zip_path).ok()?;
    let len = file.metadata().ok()?.len();
    let tail_len = len.min(65_536) as usize;
    let mut tail = vec![0u8; tail_len];
    file.seek(SeekFrom::Start(len - tail_len as u64)).ok()?;
    file.read_exact(&mut tail).ok()?;

    let eocd_rel = tail
        .windows(4)
        .rposition(|w| w == [0x50, 0x4b, 0x05, 0x06])?;
    if eocd_rel + 22 > tail.len() {
        return None;
    }
    let cd_size = u32::from_le_bytes(tail[eocd_rel + 12..eocd_rel + 16].try_into().ok()?) as u64;
    let cd_offset = u32::from_le_bytes(tail[eocd_rel + 16..eocd_rel + 20].try_into().ok()?) as u64;
    if cd_offset + cd_size > len || cd_size > 4 * 1024 * 1024 {
        return None;
    }

    let mut cd = vec![0u8; cd_size as usize];
    file.seek(SeekFrom::Start(cd_offset)).ok()?;
    file.read_exact(&mut cd).ok()?;

    let mut pos = 0usize;
    while pos + 46 <= cd.len() {
        if cd[pos..pos + 4] != [0x50, 0x4b, 0x01, 0x02] {
            break;
        }
        let method = u16::from_le_bytes(cd[pos + 10..pos + 12].try_into().ok()?);
        let comp_size = u32::from_le_bytes(cd[pos + 20..pos + 24].try_into().ok()?) as usize;
        let uncomp_size = u32::from_le_bytes(cd[pos + 24..pos + 28].try_into().ok()?) as usize;
        let name_len = u16::from_le_bytes(cd[pos + 28..pos + 30].try_into().ok()?) as usize;
        let extra_len = u16::from_le_bytes(cd[pos + 30..pos + 32].try_into().ok()?) as usize;
        let comment_len = u16::from_le_bytes(cd[pos + 32..pos + 34].try_into().ok()?) as usize;
        let local_offset = u32::from_le_bytes(cd[pos + 42..pos + 46].try_into().ok()?) as u64;
        let name_end = pos + 46 + name_len;
        if name_end > cd.len() {
            break;
        }
        let name = String::from_utf8_lossy(&cd[pos + 46..name_end]);
        if name == PACK_MANIFEST_FILENAME && uncomp_size <= 1024 * 1024 {
            let mut lh = [0u8; 30];
            file.seek(SeekFrom::Start(local_offset)).ok()?;
            file.read_exact(&mut lh).ok()?;
            let lh_name_len = u16::from_le_bytes(lh[26..28].try_into().ok()?) as u64;
            let lh_extra_len = u16::from_le_bytes(lh[28..30].try_into().ok()?) as u64;
            file.seek(SeekFrom::Start(local_offset + 30 + lh_name_len + lh_extra_len))
                .ok()?;
            let mut raw = vec![0u8; comp_size.min(MAX_PACK_ENTRY_BYTES)];
            file.read_exact(&mut raw).ok()?;
            let json_bytes = if method == 0 {
                raw
            } else if method == 8 {
                let mut dec = flate2::read::DeflateDecoder::new(&raw[..]);
                let mut out = Vec::new();
                dec.by_ref().take(1024 * 1024).read_to_end(&mut out).ok()?;
                out
            } else {
                return None;
            };
            return serde_json::from_slice::<WallpaperPackManifest>(&json_bytes).ok();
        }
        pos = name_end + extra_len + comment_len;
    }
    None
}

/// Extracts a `.rwpack.zip` safely into `dest_dir` and returns `(entry_path, manifest)`.
pub fn extract_wallpaper_pack(
    zip_path: &Path,
    dest_dir: &Path,
) -> Result<(PathBuf, WallpaperPackManifest), String> {
    let manifest = read_pack_manifest_from_zip(zip_path)
        .ok_or_else(|| "Archive does not contain a valid rwpack.json manifest".to_string())?;
    let extracted = crate::zip_wallpaper::extract_wallpaper_from_zip(
        zip_path,
        dest_dir,
        Some(&manifest.title),
    )
    .map_err(|e| format!("Failed to extract pack: {e}"))?;

    // Prefer manifest.entry_file if present inside dest_dir and safe.
    if let Some(rel) = Path::new(&manifest.entry_file).file_name() {
        let candidate = dest_dir.join(rel);
        if candidate.is_file() {
            return Ok((candidate, manifest));
        }
    }
    Ok((extracted.media_path, manifest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_export_and_manifest_read_round_trip() {
        let root = std::env::temp_dir().join(format!("rw_pack_test_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let src = root.join("sample.mp4");
        fs::write(&src, b"fake-mp4-payload").unwrap();

        let mut wp = Wallpaper::new("Sample Pack", src.to_str().unwrap(), WallpaperKind::Video);
        wp.metadata.tags = vec!["ambient".into(), "4k".into()];
        wp.metadata.collection = Some("Chill".into());
        wp.config.volume = 42;
        wp.config.mute = false;
        wp.config.mute_on_battery = true;

        let pack_zip = root.join("sample.rwpack.zip");
        let bytes = export_wallpaper_pack(&wp, None, &pack_zip).unwrap();
        assert!(bytes > 0);

        let manifest = read_pack_manifest_from_zip(&pack_zip).unwrap();
        assert_eq!(manifest.title, "Sample Pack");
        assert_eq!(manifest.tags, vec!["ambient", "4k"]);
        assert_eq!(manifest.collection.as_deref(), Some("Chill"));
        assert_eq!(manifest.config.volume, 42);
        assert!(manifest.config.mute_on_battery);

        let _ = fs::remove_dir_all(&root);
    }
}
