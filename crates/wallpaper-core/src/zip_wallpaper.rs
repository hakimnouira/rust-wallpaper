//! Pure-Rust ZIP wallpaper extractor for DesktopHut, Wallpaper Engine scenes,
//! Lively Wallpaper packages, and general wallpaper archives.
//!
//! Supports Stored (method 0) and Deflate (method 8) ZIP entries with Zip Slip
//! and Zip Bomb protections, without requiring external unzip binaries.

use flate2::read::DeflateDecoder;
use serde::Deserialize;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use thiserror::Error;

const MAX_ENTRY_BYTES: u64 = 256 * 1024 * 1024;
const MAX_EXTRACT_BYTES: u64 = 512 * 1024 * 1024;
const MAX_IN_MEMORY_BYTES: u64 = 128 * 1024 * 1024;
const MAX_ENTRIES: usize = 10_000;
const MAX_PATH_DEPTH: usize = 32;
const MAX_CENTRAL_DIRECTORY_BYTES: u64 = 32 * 1024 * 1024;
const STREAM_CHUNK_BYTES: usize = 64 * 1024;
const EOCD_SIGNATURE: [u8; 4] = [0x50, 0x4B, 0x05, 0x06];
const CENTRAL_SIGNATURE: [u8; 4] = [0x50, 0x4B, 0x01, 0x02];
const LOCAL_SIGNATURE: [u8; 4] = [0x50, 0x4B, 0x03, 0x04];

#[derive(Debug, Error)]
pub enum ZipExtractError {
    #[error("I/O error while reading ZIP archive: {0}")]
    Io(#[from] std::io::Error),
    #[error("Invalid ZIP archive: {0}")]
    InvalidArchive(String),
    #[error("Unsupported ZIP compression method: {0}")]
    UnsupportedCompression(u16),
    #[error("Unsafe path inside ZIP archive: {0}")]
    UnsafePath(String),
    #[error("ZIP entry exceeds maximum allowed size ({0} bytes)")]
    EntryTooLarge(u64),
    #[error("ZIP archive does not contain a supported video, web, or image wallpaper")]
    NoSupportedMedia,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedZipWallpaper {
    pub media_path: PathBuf,
    pub title: String,
    pub kind: &'static str,
    pub entry_name: String,
}

#[derive(Debug, Clone)]
struct ZipEntryMeta {
    name: String,
    method: u16,
    compressed_size: u64,
    uncompressed_size: u64,
    local_header_offset: u64,
}

#[derive(Debug, Deserialize, Default)]
struct ProjectManifestJson {
    title: Option<String>,
    file: Option<String>,
    #[serde(rename = "type")]
    wp_type: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
struct LivelyInfoJson {
    #[serde(rename = "Title")]
    title: Option<String>,
    #[serde(rename = "FileName")]
    file_name: Option<String>,
    #[serde(rename = "Type")]
    wp_type: Option<String>,
}

/// Returns `true` if `path` has a `.zip` extension or starts with the `PK\x03\x04` ZIP magic header.
pub fn is_zip_file(path: &Path) -> bool {
    if path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
    {
        return true;
    }

    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 4];
    file.read_exact(&mut magic).is_ok() && magic == LOCAL_SIGNATURE
}

/// Cleans a ZIP filename or stem into a readable wallpaper title.
///
/// Strips `.zip`, removes DesktopHut's random 8–12 alphanumeric ID prefix (`u3KdQZN4zW-`),
/// replaces `-` / `_` with spaces, and title-cases ASCII words.
pub fn clean_wallpaper_zip_title(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    if s.to_ascii_lowercase().ends_with(".zip") {
        s.truncate(s.len() - 4);
    }

    if let Some((prefix, rest)) = s.split_once('-') {
        let len = prefix.len();
        let is_id_prefix = (8..=12).contains(&len)
            && prefix.chars().all(|c| c.is_ascii_alphanumeric())
            && prefix.chars().any(|c| c.is_ascii_digit())
            && !rest.trim().is_empty();
        if is_id_prefix {
            s = rest.to_string();
        }
    }

    let normalized = s.replace(['-', '_'], " ");
    let words: Vec<String> = normalized.split_whitespace().map(title_case_word).collect();
    if words.is_empty() {
        "Web Wallpaper".to_string()
    } else {
        words.join(" ")
    }
}

fn title_case_word(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() => {
            let mut out = String::with_capacity(word.len());
            out.push(first.to_ascii_uppercase());
            out.push_str(&chars.as_str().to_ascii_lowercase());
            out
        }
        Some(_) => word.to_string(),
        None => String::new(),
    }
}

fn read_u16_le(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

fn read_u32_le(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

fn sanitize_entry_rel_path(raw: &str) -> Result<PathBuf, ZipExtractError> {
    if raw.contains('\0') {
        return Err(ZipExtractError::UnsafePath(raw.to_string()));
    }
    let normalized = raw.replace('\\', "/");
    if normalized.starts_with('/') || normalized.contains(':') {
        return Err(ZipExtractError::UnsafePath(raw.to_string()));
    }
    let mut rel = PathBuf::new();
    for part in normalized.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return Err(ZipExtractError::UnsafePath(raw.to_string()));
        }
        rel.push(part);
    }
    if rel.as_os_str().is_empty() || rel.components().count() > MAX_PATH_DEPTH {
        return Err(ZipExtractError::UnsafePath(raw.to_string()));
    }
    Ok(rel)
}

fn is_unsafe_zip_attrs(version_made_by: u16, external_attrs: u32) -> bool {
    let creator = version_made_by >> 8;
    if creator == 3 || creator == 19 {
        let mode = (external_attrs >> 16) as u16;
        let file_type = mode & 0o170000;
        if file_type != 0 && file_type != 0o100000 && file_type != 0o040000 {
            return true;
        }
    }
    if creator == 0 || creator == 10 || creator == 14 {
        // FILE_ATTRIBUTE_REPARSE_POINT (symlink / junction)
        if (external_attrs & 0x0400) != 0 {
            return true;
        }
    }
    false
}

fn parse_central_directory(file: &mut File) -> Result<Vec<ZipEntryMeta>, ZipExtractError> {
    let file_len = file.metadata()?.len();
    if file_len < 22 {
        return Err(ZipExtractError::InvalidArchive("File too small".into()));
    }

    let tail_len = file_len.min(65_557) as usize;
    let tail_start = file_len - tail_len as u64;
    file.seek(SeekFrom::Start(tail_start))?;
    let mut tail = vec![0u8; tail_len];
    file.read_exact(&mut tail)?;

    let eocd_pos = (0..=tail_len - 22)
        .rev()
        .find(|&i| tail[i..i + 4] == EOCD_SIGNATURE)
        .ok_or_else(|| {
            ZipExtractError::InvalidArchive("Missing End of Central Directory".into())
        })?;

    let total_entries = read_u16_le(&tail, eocd_pos + 10) as usize;
    if total_entries > MAX_ENTRIES {
        return Err(ZipExtractError::InvalidArchive(
            "ZIP contains too many entries".into(),
        ));
    }
    let cd_size = read_u32_le(&tail, eocd_pos + 12) as u64;
    if cd_size > MAX_CENTRAL_DIRECTORY_BYTES {
        return Err(ZipExtractError::InvalidArchive(
            "ZIP Central Directory exceeds maximum allowed size".into(),
        ));
    }
    let cd_offset = read_u32_le(&tail, eocd_pos + 16) as u64;

    if cd_offset + cd_size > file_len {
        return Err(ZipExtractError::InvalidArchive(
            "Central Directory exceeds file bounds".into(),
        ));
    }

    file.seek(SeekFrom::Start(cd_offset))?;
    let mut cd_buf = vec![0u8; cd_size as usize];
    file.read_exact(&mut cd_buf)?;

    let mut entries = Vec::with_capacity(total_entries.min(1024));
    let mut entry_count = 0usize;
    let mut pos = 0usize;
    while pos + 46 <= cd_buf.len() {
        if cd_buf[pos..pos + 4] != CENTRAL_SIGNATURE {
            return Err(ZipExtractError::InvalidArchive(
                "Invalid Central Directory header signature".into(),
            ));
        }

        let version_made_by = read_u16_le(&cd_buf, pos + 4);
        let method = read_u16_le(&cd_buf, pos + 10);
        let compressed_size = read_u32_le(&cd_buf, pos + 20) as u64;
        let uncompressed_size = read_u32_le(&cd_buf, pos + 24) as u64;
        let name_len = read_u16_le(&cd_buf, pos + 28) as usize;
        let extra_len = read_u16_le(&cd_buf, pos + 30) as usize;
        let comment_len = read_u16_le(&cd_buf, pos + 32) as usize;
        let external_attrs = read_u32_le(&cd_buf, pos + 38);
        let local_header_offset = read_u32_le(&cd_buf, pos + 42) as u64;

        let name_start = pos + 46;
        let name_end = name_start + name_len;
        let next_pos = name_end + extra_len + comment_len;
        if next_pos > cd_buf.len() {
            return Err(ZipExtractError::InvalidArchive(
                "Truncated Central Directory entry".into(),
            ));
        }

        entry_count += 1;
        if entry_count > MAX_ENTRIES {
            return Err(ZipExtractError::InvalidArchive(
                "ZIP contains too many entries".into(),
            ));
        }

        let name = String::from_utf8_lossy(&cd_buf[name_start..name_end]).to_string();
        if is_unsafe_zip_attrs(version_made_by, external_attrs) {
            return Err(ZipExtractError::UnsafePath(name));
        }

        if name.ends_with('/') || name.ends_with('\\') {
            let trimmed = name.trim_end_matches(['/', '\\']);
            if !trimmed.is_empty() {
                sanitize_entry_rel_path(trimmed)?;
            }
        } else {
            sanitize_entry_rel_path(&name)?;
            entries.push(ZipEntryMeta {
                name,
                method,
                compressed_size,
                uncompressed_size,
                local_header_offset,
            });
        }

        pos = next_pos;
    }

    Ok(entries)
}

fn stream_entry_to_writer<W: Write>(
    file: &mut File,
    entry: &ZipEntryMeta,
    writer: &mut W,
    max_bytes: u64,
) -> Result<u64, ZipExtractError> {
    if entry.compressed_size > MAX_ENTRY_BYTES {
        return Err(ZipExtractError::EntryTooLarge(entry.compressed_size));
    }

    file.seek(SeekFrom::Start(entry.local_header_offset))?;
    let mut local_hdr = [0u8; 30];
    file.read_exact(&mut local_hdr)?;
    if local_hdr[0..4] != LOCAL_SIGNATURE {
        return Err(ZipExtractError::InvalidArchive(format!(
            "Invalid local file header for '{}'",
            entry.name
        )));
    }

    let name_len = read_u16_le(&local_hdr, 26) as u64;
    let extra_len = read_u16_le(&local_hdr, 28) as u64;
    let data_offset = entry.local_header_offset + 30 + name_len + extra_len;
    file.seek(SeekFrom::Start(data_offset))?;

    let mut limited = file.take(entry.compressed_size);
    let mut buf = [0u8; STREAM_CHUNK_BYTES];
    let mut written: u64 = 0;

    match entry.method {
        0 => loop {
            let n = limited.read(&mut buf)?;
            if n == 0 {
                break;
            }
            written = written.saturating_add(n as u64);
            if written > max_bytes {
                return Err(ZipExtractError::EntryTooLarge(written));
            }
            writer.write_all(&buf[..n])?;
        },
        8 => {
            let mut decoder = DeflateDecoder::new(limited);
            loop {
                let n = decoder.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                written = written.saturating_add(n as u64);
                if written > max_bytes {
                    return Err(ZipExtractError::EntryTooLarge(written));
                }
                writer.write_all(&buf[..n])?;
            }
        }
        other => return Err(ZipExtractError::UnsupportedCompression(other)),
    }

    Ok(written)
}

fn read_entry_bytes_capped(
    file: &mut File,
    entry: &ZipEntryMeta,
    max_bytes: u64,
) -> Result<Vec<u8>, ZipExtractError> {
    let mut out = Vec::new();
    stream_entry_to_writer(file, entry, &mut out, max_bytes)?;
    Ok(out)
}

fn write_entry_to_disk(
    file: &mut File,
    entry: &ZipEntryMeta,
    dest_path: &Path,
    max_bytes: u64,
) -> Result<u64, ZipExtractError> {
    if let Some(parent) = dest_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut out_file = File::create(dest_path)?;
    match stream_entry_to_writer(file, entry, &mut out_file, max_bytes) {
        Ok(written) => {
            out_file.flush()?;
            Ok(written)
        }
        Err(e) => {
            drop(out_file);
            let _ = fs::remove_file(dest_path);
            Err(e)
        }
    }
}

fn entry_ext_lower(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default()
}

fn entry_basename_lower(name: &str) -> String {
    name.replace('\\', "/")
        .rsplit('/')
        .next()
        .unwrap_or(name)
        .to_ascii_lowercase()
}

fn is_video_ext(ext: &str) -> bool {
    matches!(ext, "mp4" | "webm" | "mkv" | "mov")
}

fn is_image_ext(ext: &str) -> bool {
    matches!(ext, "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp")
}

fn fnv1a_8hex(input: &str) -> String {
    let mut hash: u32 = 0x811c9dc5;
    for byte in input.as_bytes() {
        hash ^= *byte as u32;
        hash = hash.wrapping_mul(0x01000193);
    }
    format!("{hash:08x}")
}

fn safe_folder_stem(zip_path: &Path) -> String {
    let stem = zip_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("wallpaper");
    let safe: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if safe.is_empty() {
        "wallpaper".to_string()
    } else {
        safe.chars().take(48).collect()
    }
}

fn is_generic_title(title: &str) -> bool {
    let lower = title.trim().to_ascii_lowercase();
    lower.is_empty() || lower == "web wallpaper" || lower == "web video wallpaper"
}

fn is_descriptive_ascii_title(title: &str) -> bool {
    let trimmed = title.trim();
    trimmed.len() >= 4 && trimmed.chars().filter(|c| c.is_ascii_alphabetic()).count() >= 3
}

/// Extracts a supported wallpaper (video, web bundle, or image) from `zip_path` into
/// a deterministic folder under `output_root` (with compiled scenes placed under
/// `output_root/scenes`, or `<parent>/scenes` when `output_root` is named `downloads`).
pub fn extract_wallpaper_from_zip(
    zip_path: &Path,
    output_root: &Path,
    title_hint: Option<&str>,
) -> Result<ExtractedZipWallpaper, ZipExtractError> {
    extract_wallpaper_from_zip_impl(zip_path, output_root, None, title_hint)
}

/// Same as [`extract_wallpaper_from_zip`], except compiled 4K `scene.pkg` bundles are
/// extracted directly into `scenes_root` (e.g. `<project>/scenes`).
pub fn extract_wallpaper_from_zip_to_scenes(
    zip_path: &Path,
    output_root: &Path,
    scenes_root: &Path,
    title_hint: Option<&str>,
) -> Result<ExtractedZipWallpaper, ZipExtractError> {
    extract_wallpaper_from_zip_impl(zip_path, output_root, Some(scenes_root), title_hint)
}

fn extract_wallpaper_from_zip_impl(
    zip_path: &Path,
    output_root: &Path,
    explicit_scenes_root: Option<&Path>,
    title_hint: Option<&str>,
) -> Result<ExtractedZipWallpaper, ZipExtractError> {
    let mut file = File::open(zip_path)?;
    let safe_entries = parse_central_directory(&mut file)?;

    if safe_entries.is_empty() {
        return Err(ZipExtractError::NoSupportedMedia);
    }

    // Read optional metadata manifests (`project.json`, `info.json`, `LivelyInfo.json`)
    let mut manifest_file_ref: Option<String> = None;
    let mut manifest_type: Option<String> = None;
    let mut manifest_title: Option<String> = None;

    for meta_name in ["info.json", "project.json", "livelyinfo.json"] {
        if let Some(meta_entry) = safe_entries
            .iter()
            .find(|e| entry_basename_lower(&e.name) == meta_name && e.uncompressed_size <= 512_000)
        {
            if let Ok(bytes) = read_entry_bytes_capped(&mut file, meta_entry, 512 * 1024) {
                if meta_name == "livelyinfo.json" {
                    if let Ok(parsed) = serde_json::from_slice::<LivelyInfoJson>(&bytes) {
                        if manifest_title.is_none() {
                            manifest_title = parsed.title.filter(|t| !t.trim().is_empty());
                        }
                        if manifest_file_ref.is_none() {
                            manifest_file_ref = parsed.file_name.filter(|f| !f.trim().is_empty());
                        }
                        if manifest_type.is_none() {
                            manifest_type = parsed.wp_type.filter(|t| !t.trim().is_empty());
                        }
                    }
                } else if let Ok(parsed) = serde_json::from_slice::<ProjectManifestJson>(&bytes) {
                    if manifest_title.is_none() {
                        manifest_title = parsed.title.filter(|t| !t.trim().is_empty());
                    }
                    if manifest_file_ref.is_none() {
                        manifest_file_ref = parsed.file.filter(|f| !f.trim().is_empty());
                    }
                    if manifest_type.is_none() {
                        manifest_type = parsed.wp_type.filter(|t| !t.trim().is_empty());
                    }
                }
            }
        }
    }

    let zip_stem_title = zip_path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(clean_wallpaper_zip_title)
        .unwrap_or_else(|| "Web Wallpaper".to_string());

    let resolved_title = title_hint
        .map(str::trim)
        .filter(|t| !is_generic_title(t))
        .map(ToString::to_string)
        .or_else(|| {
            if is_descriptive_ascii_title(&zip_stem_title) {
                Some(zip_stem_title.clone())
            } else {
                None
            }
        })
        .or(manifest_title)
        .unwrap_or(zip_stem_title);

    let dest_dir = output_root.join(format!(
        "zip_{}_{}",
        safe_folder_stem(zip_path),
        fnv1a_8hex(&zip_path.to_string_lossy())
    ));

    // 0. Wallpaper Engine `scene.pkg` (full 4K layered scene + live scripts + shaders)
    if let Some(pkg_entry) = safe_entries
        .iter()
        .find(|e| entry_basename_lower(&e.name) == "scene.pkg" && e.uncompressed_size > 0)
    {
        if let Ok(pkg_bytes) = read_entry_bytes_capped(&mut file, pkg_entry, MAX_IN_MEMORY_BYTES) {
            let preview_bytes = [
                "original-preview.jpg",
                "original-preview.png",
                "preview.jpg",
                "thumbnail.jpg",
            ]
            .iter()
            .find_map(|name| {
                safe_entries
                    .iter()
                    .find(|e| entry_basename_lower(&e.name) == *name)
                    .and_then(|e| read_entry_bytes_capped(&mut file, e, 16 * 1024 * 1024).ok())
            });
            let scenes_root = if let Some(explicit) = explicit_scenes_root {
                explicit.to_path_buf()
            } else if output_root
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case("downloads"))
            {
                output_root.parent().unwrap_or(output_root).join("scenes")
            } else {
                output_root.join("scenes")
            };
            let scene_dir = scenes_root.join(format!(
                "scene_{}_{}",
                safe_folder_stem(zip_path),
                fnv1a_8hex(&zip_path.to_string_lossy())
            ));
            if let Ok(compiled) = crate::scene_pkg::compile_scene_pkg(
                &pkg_bytes,
                &scene_dir,
                Some(&resolved_title),
                preview_bytes.as_deref(),
            ) {
                return Ok(ExtractedZipWallpaper {
                    media_path: compiled.index_html,
                    title: compiled.title,
                    kind: "scene",
                    entry_name: pkg_entry.name.clone(),
                });
            }
        }
    }

    // 1. Video explicitly referenced by project.json / LivelyInfo.json
    if let Some(ref_file) = manifest_file_ref.as_deref() {
        let ref_lower = ref_file.replace('\\', "/").to_ascii_lowercase();
        if is_video_ext(&entry_ext_lower(&ref_lower)) {
            if let Some(entry) = safe_entries
                .iter()
                .find(|e| e.name.replace('\\', "/").eq_ignore_ascii_case(&ref_lower))
            {
                let rel = sanitize_entry_rel_path(&entry.name)?;
                let out_path = dest_dir.join(rel);
                write_entry_to_disk(&mut file, entry, &out_path, MAX_ENTRY_BYTES)?;
                return Ok(ExtractedZipWallpaper {
                    media_path: out_path,
                    title: resolved_title,
                    kind: "video",
                    entry_name: entry.name.clone(),
                });
            }
        }
    }

    // 2. Largest non-preview video, else 3. Largest preview video (e.g. DesktopHut Scene ZIP)
    let mut video_entries: Vec<&ZipEntryMeta> = safe_entries
        .iter()
        .filter(|e| is_video_ext(&entry_ext_lower(&e.name)) && e.uncompressed_size > 0)
        .collect();
    if !video_entries.is_empty() {
        video_entries.sort_by(|a, b| {
            let a_is_preview = entry_basename_lower(&a.name).starts_with("preview");
            let b_is_preview = entry_basename_lower(&b.name).starts_with("preview");
            a_is_preview
                .cmp(&b_is_preview)
                .then_with(|| b.uncompressed_size.cmp(&a.uncompressed_size))
        });
        let chosen = video_entries[0];
        let rel = sanitize_entry_rel_path(&chosen.name)?;
        let out_path = dest_dir.join(rel);
        write_entry_to_disk(&mut file, chosen, &out_path, MAX_ENTRY_BYTES)?;
        return Ok(ExtractedZipWallpaper {
            media_path: out_path,
            title: resolved_title,
            kind: "video",
            entry_name: chosen.name.clone(),
        });
    }

    // 4. Web wallpaper bundle (`type: web` or `index.html`)
    let web_entry_name = manifest_file_ref
        .as_deref()
        .filter(|f| {
            let ext = entry_ext_lower(f);
            ext == "html" || ext == "htm"
        })
        .and_then(|f| {
            let target = f.replace('\\', "/");
            safe_entries
                .iter()
                .find(|e| e.name.replace('\\', "/").eq_ignore_ascii_case(&target))
                .map(|e| e.name.clone())
        })
        .or_else(|| {
            safe_entries
                .iter()
                .find(|e| entry_basename_lower(&e.name) == "index.html")
                .map(|e| e.name.clone())
        })
        .or_else(|| {
            if manifest_type
                .as_deref()
                .is_some_and(|t| t.eq_ignore_ascii_case("web"))
            {
                safe_entries
                    .iter()
                    .find(|e| {
                        let ext = entry_ext_lower(&e.name);
                        ext == "html" || ext == "htm"
                    })
                    .map(|e| e.name.clone())
            } else {
                None
            }
        });

    if let Some(entry_html) = web_entry_name {
        let mut total_written = 0u64;
        for entry in &safe_entries {
            let remaining = MAX_EXTRACT_BYTES.saturating_sub(total_written);
            if remaining == 0 {
                let _ = fs::remove_dir_all(&dest_dir);
                return Err(ZipExtractError::EntryTooLarge(total_written));
            }
            let rel = sanitize_entry_rel_path(&entry.name)?;
            let written = match write_entry_to_disk(
                &mut file,
                entry,
                &dest_dir.join(rel),
                remaining.min(MAX_ENTRY_BYTES),
            ) {
                Ok(n) => n,
                Err(e) => {
                    let _ = fs::remove_dir_all(&dest_dir);
                    return Err(e);
                }
            };
            total_written = total_written.saturating_add(written);
        }
        let html_rel = sanitize_entry_rel_path(&entry_html)?;
        return Ok(ExtractedZipWallpaper {
            media_path: dest_dir.join(html_rel),
            title: resolved_title,
            kind: "web",
            entry_name: entry_html,
        });
    }

    // 5. Best static image (prefer non-thumbnail, original-preview, largest file)
    let mut image_entries: Vec<&ZipEntryMeta> = safe_entries
        .iter()
        .filter(|e| is_image_ext(&entry_ext_lower(&e.name)) && e.uncompressed_size > 0)
        .collect();
    if !image_entries.is_empty() {
        image_entries.sort_by(|a, b| {
            let score = |e: &ZipEntryMeta| -> (u8, u64) {
                let base = entry_basename_lower(&e.name);
                let tier =
                    if base.contains("thumb") || base.contains("small") || base.contains("icon") {
                        0
                    } else if base.starts_with("original") {
                        2
                    } else {
                        1
                    };
                (tier, e.uncompressed_size)
            };
            score(b).cmp(&score(a))
        });
        let chosen = image_entries[0];
        let rel = sanitize_entry_rel_path(&chosen.name)?;
        let out_path = dest_dir.join(rel);
        write_entry_to_disk(&mut file, chosen, &out_path, MAX_ENTRY_BYTES)?;
        return Ok(ExtractedZipWallpaper {
            media_path: out_path,
            title: resolved_title,
            kind: "image",
            entry_name: chosen.name.clone(),
        });
    }

    Err(ZipExtractError::NoSupportedMedia)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::DeflateEncoder;
    use flate2::Compression;
    use std::io::Write;

    fn build_test_zip(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
        let mut archive = Vec::new();
        let mut central = Vec::new();

        for (name, data, deflate) in entries {
            let local_offset = archive.len() as u32;
            let (method, compressed): (u16, Vec<u8>) = if *deflate {
                let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
                enc.write_all(data).unwrap();
                (8, enc.finish().unwrap())
            } else {
                (0, data.to_vec())
            };

            let name_bytes = name.as_bytes();
            let comp_len = compressed.len() as u32;
            let uncomp_len = data.len() as u32;

            // Local file header
            archive.extend_from_slice(&LOCAL_SIGNATURE);
            archive.extend_from_slice(&20u16.to_le_bytes()); // version needed
            archive.extend_from_slice(&0u16.to_le_bytes()); // flags
            archive.extend_from_slice(&method.to_le_bytes());
            archive.extend_from_slice(&0u16.to_le_bytes()); // time
            archive.extend_from_slice(&0u16.to_le_bytes()); // date
            archive.extend_from_slice(&0u32.to_le_bytes()); // crc32 (unused by reader)
            archive.extend_from_slice(&comp_len.to_le_bytes());
            archive.extend_from_slice(&uncomp_len.to_le_bytes());
            archive.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            archive.extend_from_slice(&0u16.to_le_bytes()); // extra len
            archive.extend_from_slice(name_bytes);
            archive.extend_from_slice(&compressed);

            // Central directory header
            central.extend_from_slice(&CENTRAL_SIGNATURE);
            central.extend_from_slice(&20u16.to_le_bytes()); // version made by
            central.extend_from_slice(&20u16.to_le_bytes()); // version needed
            central.extend_from_slice(&0u16.to_le_bytes()); // flags
            central.extend_from_slice(&method.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&comp_len.to_le_bytes());
            central.extend_from_slice(&uncomp_len.to_le_bytes());
            central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&local_offset.to_le_bytes());
            central.extend_from_slice(name_bytes);
        }

        let cd_offset = archive.len() as u32;
        let cd_size = central.len() as u32;
        let count = entries.len() as u16;
        archive.extend_from_slice(&central);

        // End of central directory
        archive.extend_from_slice(&EOCD_SIGNATURE);
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(&count.to_le_bytes());
        archive.extend_from_slice(&count.to_le_bytes());
        archive.extend_from_slice(&cd_size.to_le_bytes());
        archive.extend_from_slice(&cd_offset.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive
    }

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rw-zip-test-{label}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn clean_title_strips_desktophut_prefix() {
        assert_eq!(
            clean_wallpaper_zip_title("u3KdQZN4zW-porsche-on-sunny-beach-live-wallpaper.zip"),
            "Porsche On Sunny Beach Live Wallpaper"
        );
        assert_eq!(
            clean_wallpaper_zip_title("cyberpunk_rain_city"),
            "Cyberpunk Rain City"
        );
    }

    #[test]
    fn extracts_desktophut_scene_zip_preview_mp4() {
        let root = temp_dir("desktophut");
        let zip_path = root.join("u3KdQZN4zW-porsche-on-sunny-beach-live-wallpaper.zip");
        let out_root = root.join("out");

        let bytes = build_test_zip(&[
            ("scene.pkg", b"PKG001", false),
            (
                "project.json",
                br#"{"title":"Scene","file":"scene.json","type":"scene"}"#,
                true,
            ),
            ("info.json", br#"{"title":"Scene","type":"scene"}"#, true),
            ("original-preview.jpg", b"\xFF\xD8\xFFjpgdata", false),
            ("thumbnail.jpg", b"\xFF\xD8\xFFthumb", false),
            ("preview.mp4", b"\x00\x00\x00\x18ftypmp42videodata", false),
        ]);
        fs::write(&zip_path, bytes).unwrap();

        let extracted = extract_wallpaper_from_zip(&zip_path, &out_root, None).unwrap();
        assert_eq!(extracted.kind, "video");
        assert_eq!(extracted.entry_name, "preview.mp4");
        assert_eq!(extracted.title, "Porsche On Sunny Beach Live Wallpaper");
        assert!(extracted.media_path.is_file());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn prefers_non_preview_video_over_preview_mp4() {
        let root = temp_dir("prefer-main");
        let zip_path = root.join("my_wallpaper.zip");
        let out_root = root.join("out");

        let bytes = build_test_zip(&[
            ("preview.mp4", b"smallpreview", false),
            ("main_4k.mp4", b"full4kvideo", true),
        ]);
        fs::write(&zip_path, bytes).unwrap();

        let extracted = extract_wallpaper_from_zip(&zip_path, &out_root, None).unwrap();
        assert_eq!(extracted.kind, "video");
        assert_eq!(extracted.entry_name, "main_4k.mp4");
        assert_eq!(fs::read(&extracted.media_path).unwrap(), b"full4kvideo");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn extracts_deflated_web_wallpaper_bundle() {
        let root = temp_dir("web-bundle");
        let zip_path = root.join("neon_clock.zip");
        let out_root = root.join("out");

        let bytes = build_test_zip(&[
            (
                "project.json",
                br#"{"title":"Neon Clock","file":"index.html","type":"web"}"#,
                true,
            ),
            (
                "index.html",
                b"<!doctype html><html><link rel='stylesheet' href='style.css'></html>",
                true,
            ),
            ("style.css", b"body { background: #0A0B0E; }", true),
        ]);
        fs::write(&zip_path, bytes).unwrap();

        let extracted = extract_wallpaper_from_zip(&zip_path, &out_root, None).unwrap();
        assert_eq!(extracted.kind, "web");
        assert_eq!(extracted.entry_name, "index.html");
        assert!(extracted.media_path.is_file());
        assert!(extracted
            .media_path
            .parent()
            .unwrap()
            .join("style.css")
            .is_file());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_non_wallpaper_zip_and_zip_slip_entries() {
        let root = temp_dir("non-wp");
        let zip_path = root.join("source_code.zip");
        let out_root = root.join("out");

        let bytes = build_test_zip(&[
            ("src/main.rs", b"fn main() {}", true),
            ("README.md", b"# Hello", true),
        ]);
        fs::write(&zip_path, bytes).unwrap();

        let res = extract_wallpaper_from_zip(&zip_path, &out_root, None);
        assert!(matches!(res, Err(ZipExtractError::NoSupportedMedia)));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn prefers_valid_scene_pkg_over_preview_mp4() {
        let root = temp_dir("valid-scene-pkg");
        let zip_path = root.join("u3KdQZN4zW-porsche-on-sunny-beach-live-wallpaper.zip");
        let out_root = root.join("downloads");

        // Build minimal valid PKGV0024 scene.pkg
        let scene_json =
            br#"{"general":{"orthogonalprojection":{"width":3840,"height":2160}},"objects":[]}"#;
        let mut pkg = Vec::new();
        let ver = b"PKGV0024";
        pkg.extend_from_slice(&(ver.len() as u32).to_le_bytes());
        pkg.extend_from_slice(ver);
        pkg.extend_from_slice(&1u32.to_le_bytes());
        let name = b"scene.json";
        pkg.extend_from_slice(&(name.len() as u32).to_le_bytes());
        pkg.extend_from_slice(name);
        pkg.extend_from_slice(&0u32.to_le_bytes());
        pkg.extend_from_slice(&(scene_json.len() as u32).to_le_bytes());
        pkg.extend_from_slice(scene_json);

        let bytes = build_test_zip(&[
            ("scene.pkg", &pkg, false),
            ("preview.mp4", b"720ppreview", false),
        ]);
        fs::write(&zip_path, bytes).unwrap();

        let extracted = extract_wallpaper_from_zip(&zip_path, &out_root, None).unwrap();
        assert_eq!(extracted.kind, "scene");
        assert_eq!(extracted.entry_name, "scene.pkg");
        assert_eq!(extracted.title, "Porsche On Sunny Beach Live Wallpaper");
        assert!(extracted.media_path.ends_with("index.html"));
        assert!(extracted.media_path.is_file());

        let _ = fs::remove_dir_all(&root);
    }

    type CustomZipEntry<'a> = (&'a str, &'a [u8], bool, Option<u32>, u16, u32);

    fn build_custom_zip(entries: &[CustomZipEntry<'_>]) -> Vec<u8> {
        let mut archive = Vec::new();
        let mut central = Vec::new();

        for (name, data, deflate, spoofed_uncomp, version_made_by, ext_attrs) in entries {
            let local_offset = archive.len() as u32;
            let (method, compressed): (u16, Vec<u8>) = if *deflate {
                let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
                enc.write_all(data).unwrap();
                (8, enc.finish().unwrap())
            } else {
                (0, data.to_vec())
            };

            let name_bytes = name.as_bytes();
            let comp_len = compressed.len() as u32;
            let uncomp_len = spoofed_uncomp.unwrap_or(data.len() as u32);

            archive.extend_from_slice(&LOCAL_SIGNATURE);
            archive.extend_from_slice(&20u16.to_le_bytes());
            archive.extend_from_slice(&0u16.to_le_bytes());
            archive.extend_from_slice(&method.to_le_bytes());
            archive.extend_from_slice(&0u16.to_le_bytes());
            archive.extend_from_slice(&0u16.to_le_bytes());
            archive.extend_from_slice(&0u32.to_le_bytes());
            archive.extend_from_slice(&comp_len.to_le_bytes());
            archive.extend_from_slice(&uncomp_len.to_le_bytes());
            archive.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            archive.extend_from_slice(&0u16.to_le_bytes());
            archive.extend_from_slice(name_bytes);
            archive.extend_from_slice(&compressed);

            central.extend_from_slice(&CENTRAL_SIGNATURE);
            central.extend_from_slice(&version_made_by.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&method.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&comp_len.to_le_bytes());
            central.extend_from_slice(&uncomp_len.to_le_bytes());
            central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&ext_attrs.to_le_bytes());
            central.extend_from_slice(&local_offset.to_le_bytes());
            central.extend_from_slice(name_bytes);
        }

        let cd_offset = archive.len() as u32;
        let cd_size = central.len() as u32;
        let count = entries.len() as u16;
        archive.extend_from_slice(&central);

        archive.extend_from_slice(&EOCD_SIGNATURE);
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(&count.to_le_bytes());
        archive.extend_from_slice(&count.to_le_bytes());
        archive.extend_from_slice(&cd_size.to_le_bytes());
        archive.extend_from_slice(&cd_offset.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive
    }

    #[test]
    fn rejects_path_traversal_before_extraction() {
        let root = temp_dir("traversal");
        let zip_path = root.join("evil.zip");
        let out_root = root.join("out");

        let bytes = build_test_zip(&[
            ("good.mp4", b"video", false),
            ("../evil.mp4", b"bad", false),
        ]);
        fs::write(&zip_path, bytes).unwrap();

        let res = extract_wallpaper_from_zip(&zip_path, &out_root, None);
        assert!(matches!(res, Err(ZipExtractError::UnsafePath(_))));
        assert!(!out_root.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_symlink_and_special_file_entries() {
        let root = temp_dir("symlink");
        let zip_path = root.join("symlink.zip");
        let out_root = root.join("out");

        // Unix symlink: version_made_by = 3 << 8 | 20, external_attrs = (0o120777 << 16)
        let bytes = build_custom_zip(&[(
            "evil_link.mp4",
            b"/etc/passwd",
            false,
            None,
            (3u16 << 8) | 20,
            0o120777u32 << 16,
        )]);
        fs::write(&zip_path, bytes).unwrap();

        let res = extract_wallpaper_from_zip(&zip_path, &out_root, None);
        assert!(matches!(res, Err(ZipExtractError::UnsafePath(_))));

        // Windows reparse point (0x0400)
        let bytes_win = build_custom_zip(&[("win_link.mp4", b"target", false, None, 20, 0x0400)]);
        fs::write(&zip_path, bytes_win).unwrap();
        let res_win = extract_wallpaper_from_zip(&zip_path, &out_root, None);
        assert!(matches!(res_win, Err(ZipExtractError::UnsafePath(_))));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_excessive_nesting_depth_and_entry_count() {
        let root = temp_dir("limits");
        let out_root = root.join("out");

        // Excessive nesting depth (> MAX_PATH_DEPTH = 32)
        let deep_path = format!("{}/video.mp4", vec!["d"; 35].join("/"));
        let zip_deep = root.join("deep.zip");
        fs::write(&zip_deep, build_test_zip(&[(&deep_path, b"123", false)])).unwrap();
        let res_deep = extract_wallpaper_from_zip(&zip_deep, &out_root, None);
        assert!(matches!(res_deep, Err(ZipExtractError::UnsafePath(_))));

        // Excessive entry count (> MAX_ENTRIES = 10_000)
        let names: Vec<String> = (0..10_005).map(|i| format!("f{i}.txt")).collect();
        let entries: Vec<(&str, &[u8], bool)> = names
            .iter()
            .map(|n| (n.as_str(), b"a" as &[u8], false))
            .collect();
        let zip_many = root.join("many.zip");
        fs::write(&zip_many, build_test_zip(&entries)).unwrap();
        let res_many = extract_wallpaper_from_zip(&zip_many, &out_root, None);
        assert!(matches!(res_many, Err(ZipExtractError::InvalidArchive(_))));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_misleading_central_directory_size_zip_bomb() {
        let root = temp_dir("zipbomb");
        let zip_path = root.join("bomb.zip");

        // Claim uncompressed_size = 10 bytes in Central Directory, actual deflated payload = 4096 bytes
        let payload = vec![b'A'; 4096];
        let bytes = build_custom_zip(&[("bomb.mp4", &payload, true, Some(10), 20, 0)]);
        fs::write(&zip_path, bytes).unwrap();

        let mut file = File::open(&zip_path).unwrap();
        let entries = parse_central_directory(&mut file).unwrap();
        assert_eq!(entries[0].uncompressed_size, 10);

        let mut sink = Vec::new();
        let res = stream_entry_to_writer(&mut file, &entries[0], &mut sink, 1024);
        assert!(matches!(res, Err(ZipExtractError::EntryTooLarge(_))));

        let _ = fs::remove_dir_all(&root);
    }
}
