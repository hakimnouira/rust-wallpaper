//! Icon pack archive importer, storage manager, and smart icon matcher.
//!
//! Supports `.zip` archives via pure-Rust `flate2` extraction (with Zip-Slip
//! and Zip-Bomb protections) as well as `.rar` and `.7z` archives via Windows
//! built-in `tar.exe` into an isolated staging directory.

use flate2::read::DeflateDecoder;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use thiserror::Error;
use uuid::Uuid;

const MAX_ENTRY_BYTES: u64 = 32 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 256 * 1024 * 1024;
const MAX_ENTRIES: usize = 10_000;

const EOCD_SIGNATURE: [u8; 4] = [0x50, 0x4B, 0x05, 0x06];
const CENTRAL_SIGNATURE: [u8; 4] = [0x50, 0x4B, 0x01, 0x02];
const LOCAL_SIGNATURE: [u8; 4] = [0x50, 0x4B, 0x03, 0x04];

#[derive(Debug, Error)]
pub enum IconPackImportError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Invalid archive: {0}")]
    InvalidArchive(String),
    #[error("Unsupported archive format: {0}")]
    UnsupportedFormat(String),
    #[error("Unsupported ZIP compression method: {0}")]
    UnsupportedCompression(u16),
    #[error("Unsafe path inside archive: {0}")]
    UnsafePath(String),
    #[error("Archive exceeds maximum allowed size ({0} bytes)")]
    ArchiveTooLarge(u64),
    #[error("External extractor failed: {0}")]
    ExtractorFailed(String),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Icon pack not found: {0}")]
    NotFound(String),
    #[error("Invalid icon pack id: {0}")]
    InvalidPackId(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportedIconEntry {
    pub name: String,
    pub normalized_key: String,
    pub file_path: String,
    pub is_ico: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportedIconPack {
    pub id: String,
    pub name: String,
    pub source_url: Option<String>,
    pub dir_path: String,
    pub icon_count: usize,
    pub icons: Vec<ImportedIconEntry>,
}

/// Returns `true` if `path` has a supported icon pack archive extension (`.zip`, `.rar`, `.7z`).
pub fn is_icon_pack_archive_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "zip" | "rar" | "7z"))
}

/// Root directory for imported icon packs: `%LOCALAPPDATA%\RustWallpaper\icon_packs\imported`.
pub fn imported_icon_packs_root() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    base.join("RustWallpaper")
        .join("icon_packs")
        .join("imported")
}

/// Normalizes an icon or shortcut name into lowercase space-separated alphanumeric tokens.
pub fn normalize_icon_key(raw: &str) -> String {
    let mut words = Vec::new();
    let mut cur = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            cur.push(ch.to_ascii_lowercase());
        } else if !cur.is_empty() {
            words.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words.join(" ")
}

fn is_supported_icon_ext(path: &Path) -> Option<bool> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "ico" => Some(true),
        "png" | "webp" => Some(false),
        _ => None,
    }
}

fn is_ignored_preview_stem(stem: &str) -> bool {
    let lower = stem.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "preview" | "banner" | "cover" | "thumb" | "thumbnail" | "screenshot"
    )
}

fn has_macosx_component(rel: &Path) -> bool {
    rel.components().any(|c| {
        c.as_os_str()
            .to_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("__macosx"))
    })
}

fn read_u16_le(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

fn read_u32_le(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

fn sanitize_entry_rel_path(raw: &str) -> Result<PathBuf, IconPackImportError> {
    if raw.contains('\0') {
        return Err(IconPackImportError::UnsafePath(raw.to_string()));
    }
    let normalized = raw.replace('\\', "/");
    if normalized.starts_with('/') || normalized.contains(':') {
        return Err(IconPackImportError::UnsafePath(raw.to_string()));
    }
    let mut rel = PathBuf::new();
    for part in normalized.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return Err(IconPackImportError::UnsafePath(raw.to_string()));
        }
        rel.push(part);
    }
    if rel.as_os_str().is_empty() {
        return Err(IconPackImportError::UnsafePath(raw.to_string()));
    }
    Ok(rel)
}

#[derive(Debug, Clone)]
struct ZipEntryMeta {
    name: String,
    method: u16,
    compressed_size: u64,
    uncompressed_size: u64,
    local_header_offset: u64,
}

fn parse_zip_central_directory(file: &mut File) -> Result<Vec<ZipEntryMeta>, IconPackImportError> {
    let file_len = file.metadata()?.len();
    if file_len < 22 {
        return Err(IconPackImportError::InvalidArchive(
            "ZIP file too small".into(),
        ));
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
            IconPackImportError::InvalidArchive("Missing End of Central Directory".into())
        })?;

    let total_entries = read_u16_le(&tail, eocd_pos + 10) as usize;
    if total_entries > MAX_ENTRIES {
        return Err(IconPackImportError::InvalidArchive(
            "ZIP contains too many entries".into(),
        ));
    }
    let cd_size = read_u32_le(&tail, eocd_pos + 12) as u64;
    let cd_offset = read_u32_le(&tail, eocd_pos + 16) as u64;

    if cd_offset + cd_size > file_len {
        return Err(IconPackImportError::InvalidArchive(
            "Central Directory exceeds file bounds".into(),
        ));
    }

    file.seek(SeekFrom::Start(cd_offset))?;
    let mut cd_buf = vec![0u8; cd_size as usize];
    file.read_exact(&mut cd_buf)?;

    let mut entries = Vec::with_capacity(total_entries.min(1024));
    let mut pos = 0usize;
    while pos + 46 <= cd_buf.len() {
        if cd_buf[pos..pos + 4] != CENTRAL_SIGNATURE {
            return Err(IconPackImportError::InvalidArchive(
                "Invalid Central Directory header signature".into(),
            ));
        }

        let method = read_u16_le(&cd_buf, pos + 10);
        let compressed_size = read_u32_le(&cd_buf, pos + 20) as u64;
        let uncompressed_size = read_u32_le(&cd_buf, pos + 24) as u64;
        let name_len = read_u16_le(&cd_buf, pos + 28) as usize;
        let extra_len = read_u16_le(&cd_buf, pos + 30) as usize;
        let comment_len = read_u16_le(&cd_buf, pos + 32) as usize;
        let local_header_offset = read_u32_le(&cd_buf, pos + 42) as u64;

        let name_start = pos + 46;
        let name_end = name_start + name_len;
        let next_pos = name_end + extra_len + comment_len;
        if next_pos > cd_buf.len() {
            return Err(IconPackImportError::InvalidArchive(
                "Truncated Central Directory entry".into(),
            ));
        }

        let name = String::from_utf8_lossy(&cd_buf[name_start..name_end]).to_string();
        if !name.ends_with('/') && !name.ends_with('\\') {
            entries.push(ZipEntryMeta {
                name,
                method,
                compressed_size,
                uncompressed_size,
                local_header_offset,
            });
            if entries.len() > MAX_ENTRIES {
                return Err(IconPackImportError::InvalidArchive(
                    "ZIP contains too many entries".into(),
                ));
            }
        }

        pos = next_pos;
    }

    Ok(entries)
}

fn read_zip_entry_bytes(
    file: &mut File,
    entry: &ZipEntryMeta,
) -> Result<Vec<u8>, IconPackImportError> {
    if entry.uncompressed_size > MAX_ENTRY_BYTES || entry.compressed_size > MAX_ENTRY_BYTES {
        return Err(IconPackImportError::ArchiveTooLarge(
            entry.uncompressed_size.max(entry.compressed_size),
        ));
    }

    file.seek(SeekFrom::Start(entry.local_header_offset))?;
    let mut local_hdr = [0u8; 30];
    file.read_exact(&mut local_hdr)?;
    if local_hdr[0..4] != LOCAL_SIGNATURE {
        return Err(IconPackImportError::InvalidArchive(format!(
            "Invalid local header for '{}'",
            entry.name
        )));
    }

    let name_len = read_u16_le(&local_hdr, 26) as u64;
    let extra_len = read_u16_le(&local_hdr, 28) as u64;
    file.seek(SeekFrom::Current((name_len + extra_len) as i64))?;

    let mut compressed = vec![0u8; entry.compressed_size as usize];
    file.read_exact(&mut compressed)?;

    match entry.method {
        0 => Ok(compressed),
        8 => {
            let decoder = DeflateDecoder::new(compressed.as_slice());
            let mut out = Vec::with_capacity(entry.uncompressed_size.min(1024 * 1024) as usize);
            decoder.take(MAX_ENTRY_BYTES + 1).read_to_end(&mut out)?;
            if out.len() as u64 > MAX_ENTRY_BYTES {
                return Err(IconPackImportError::ArchiveTooLarge(out.len() as u64));
            }
            Ok(out)
        }
        other => Err(IconPackImportError::UnsupportedCompression(other)),
    }
}

fn extract_zip_to_staging(
    archive_path: &Path,
    staging_dir: &Path,
) -> Result<(), IconPackImportError> {
    let mut file = File::open(archive_path)?;
    let entries = parse_zip_central_directory(&mut file)?;
    let mut total_bytes: u64 = 0;

    for entry in &entries {
        let rel = sanitize_entry_rel_path(&entry.name)?;
        if has_macosx_component(&rel) || is_supported_icon_ext(&rel).is_none() {
            continue;
        }
        let bytes = read_zip_entry_bytes(&mut file, entry)?;
        total_bytes = total_bytes.saturating_add(bytes.len() as u64);
        if total_bytes > MAX_TOTAL_BYTES {
            return Err(IconPackImportError::ArchiveTooLarge(total_bytes));
        }
        let dest = staging_dir.join(&rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&dest, &bytes)?;
    }
    Ok(())
}

fn extract_with_tar_to_staging(
    archive_path: &Path,
    staging_dir: &Path,
) -> Result<(), IconPackImportError> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let out = std::process::Command::new("tar.exe")
            .arg("-xf")
            .arg(archive_path)
            .arg("-C")
            .arg(staging_dir)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| IconPackImportError::ExtractorFailed(e.to_string()))?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(IconPackImportError::ExtractorFailed(if stderr.is_empty() {
                format!("tar.exe exited with {}", out.status)
            } else {
                stderr
            }));
        }
    }
    #[cfg(not(windows))]
    {
        let out = std::process::Command::new("tar")
            .arg("-xf")
            .arg(archive_path)
            .arg("-C")
            .arg(staging_dir)
            .output()
            .map_err(|e| IconPackImportError::ExtractorFailed(e.to_string()))?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(IconPackImportError::ExtractorFailed(stderr));
        }
    }

    // Validate extracted tree: reject symlinks and path traversal
    let canonical_root = fs::canonicalize(staging_dir)?;
    let mut total_bytes: u64 = 0;
    validate_staging_tree(&canonical_root, &canonical_root, &mut total_bytes)?;
    Ok(())
}

fn validate_staging_tree(
    root: &Path,
    dir: &Path,
    total_bytes: &mut u64,
) -> Result<(), IconPackImportError> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            return Err(IconPackImportError::UnsafePath(
                path.to_string_lossy().to_string(),
            ));
        }
        let canon = fs::canonicalize(&path)?;
        if !canon.starts_with(root) {
            return Err(IconPackImportError::UnsafePath(
                path.to_string_lossy().to_string(),
            ));
        }
        if meta.is_dir() {
            validate_staging_tree(root, &path, total_bytes)?;
        } else if meta.is_file() {
            *total_bytes = total_bytes.saturating_add(meta.len());
            if *total_bytes > MAX_TOTAL_BYTES {
                return Err(IconPackImportError::ArchiveTooLarge(*total_bytes));
            }
        }
    }
    Ok(())
}

struct StagedIcon {
    rel_path: PathBuf,
    abs_path: PathBuf,
    name: String,
    normalized_key: String,
    is_ico: bool,
    is_preview: bool,
}

fn collect_staged_icons(
    root: &Path,
    dir: &Path,
    out: &mut Vec<StagedIcon>,
) -> Result<(), IconPackImportError> {
    let mut entries: Vec<_> = fs::read_dir(dir)?.filter_map(Result::ok).collect();
    entries.sort_by_key(|e| e.path());
    for entry in entries {
        let path = entry.path();
        let rel = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
        if has_macosx_component(&rel) {
            continue;
        }
        if path.is_dir() {
            collect_staged_icons(root, &path, out)?;
        } else if path.is_file() {
            if let Some(is_ico) = is_supported_icon_ext(&path) {
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("icon")
                    .to_string();
                let normalized_key = normalize_icon_key(&stem);
                if normalized_key.is_empty() {
                    continue;
                }
                let is_preview = is_ignored_preview_stem(&stem);
                out.push(StagedIcon {
                    rel_path: rel,
                    abs_path: path,
                    name: stem,
                    normalized_key,
                    is_ico,
                    is_preview,
                });
            }
        }
    }
    Ok(())
}

fn clean_pack_name(archive_path: &Path, name_opt: Option<&str>) -> String {
    if let Some(n) = name_opt.map(str::trim).filter(|s| !s.is_empty()) {
        return n.to_string();
    }
    let stem = archive_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Icon Pack");
    let cleaned = stem.replace(['_', '-'], " ");
    let trimmed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if trimmed.is_empty() {
        "Icon Pack".to_string()
    } else {
        trimmed
    }
}

/// Imports an icon pack archive (`.zip`, `.rar`, `.7z`) into
/// `%LOCALAPPDATA%\RustWallpaper\icon_packs\imported\<pack_id>\`.
///
/// Returns `Ok(None)` if the archive does not meet the icon count threshold
/// (`>= 2` when `only_if_icon_pack` is true, else `>= 1`).
pub fn import_icon_pack_archive(
    archive_path: &Path,
    name_opt: Option<&str>,
    source_url_opt: Option<&str>,
    only_if_icon_pack: bool,
) -> Result<Option<ImportedIconPack>, IconPackImportError> {
    import_icon_pack_archive_in_dir(
        &imported_icon_packs_root(),
        archive_path,
        name_opt,
        source_url_opt,
        only_if_icon_pack,
    )
}

pub(crate) fn import_icon_pack_archive_in_dir(
    root_dir: &Path,
    archive_path: &Path,
    name_opt: Option<&str>,
    source_url_opt: Option<&str>,
    only_if_icon_pack: bool,
) -> Result<Option<ImportedIconPack>, IconPackImportError> {
    let ext = archive_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    if !matches!(ext.as_str(), "zip" | "rar" | "7z") {
        return Err(IconPackImportError::UnsupportedFormat(ext));
    }

    fs::create_dir_all(root_dir)?;
    let pack_id = Uuid::new_v4().to_string();
    let staging_dir = root_dir.join(format!(".staging_{pack_id}"));
    fs::create_dir_all(&staging_dir)?;

    let extract_res = if ext == "zip" {
        extract_zip_to_staging(archive_path, &staging_dir)
    } else {
        extract_with_tar_to_staging(archive_path, &staging_dir)
    };
    if let Err(e) = extract_res {
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(e);
    }

    let mut staged = Vec::new();
    if let Err(e) = collect_staged_icons(&staging_dir, &staging_dir, &mut staged) {
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(e);
    }

    let has_non_preview = staged.iter().any(|i| !i.is_preview);
    // Use non-preview icons unless no other icons exist
    let candidates: Vec<StagedIcon> = if has_non_preview {
        staged.into_iter().filter(|i| !i.is_preview).collect()
    } else {
        staged
    };

    let min_required = if only_if_icon_pack { 2 } else { 1 };
    if candidates.len() < min_required {
        let _ = fs::remove_dir_all(&staging_dir);
        return Ok(None);
    }

    // Deduplicate by normalized_key, preferring .ico over .png/.webp
    let mut best_by_key: HashMap<String, StagedIcon> = HashMap::new();
    for icon in candidates {
        match best_by_key.get(&icon.normalized_key) {
            Some(existing) if existing.is_ico && !icon.is_ico => {}
            Some(existing) if existing.is_ico == icon.is_ico => {}
            _ => {
                best_by_key.insert(icon.normalized_key.clone(), icon);
            }
        }
    }

    let pack_dir = root_dir.join(&pack_id);
    fs::create_dir_all(&pack_dir)?;

    let mut icons = Vec::with_capacity(best_by_key.len());
    for (_, item) in best_by_key {
        let dest = pack_dir.join(&item.rel_path);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(&item.abs_path, &dest)?;
        icons.push(ImportedIconEntry {
            name: item.name,
            normalized_key: item.normalized_key,
            file_path: dest.to_string_lossy().to_string(),
            is_ico: item.is_ico,
        });
    }
    let _ = fs::remove_dir_all(&staging_dir);

    icons.sort_by(|a, b| a.normalized_key.cmp(&b.normalized_key));
    let pack = ImportedIconPack {
        id: pack_id,
        name: clean_pack_name(archive_path, name_opt),
        source_url: source_url_opt
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        dir_path: pack_dir.to_string_lossy().to_string(),
        icon_count: icons.len(),
        icons,
    };

    let manifest_bytes = serde_json::to_vec_pretty(&pack)?;
    fs::write(pack_dir.join("pack.json"), manifest_bytes)?;
    Ok(Some(pack))
}

/// Lists all imported icon packs from `%LOCALAPPDATA%\RustWallpaper\icon_packs\imported\`.
pub fn list_imported_icon_packs() -> Vec<ImportedIconPack> {
    list_imported_icon_packs_in_dir(&imported_icon_packs_root())
}

pub(crate) fn list_imported_icon_packs_in_dir(root_dir: &Path) -> Vec<ImportedIconPack> {
    let Ok(entries) = fs::read_dir(root_dir) else {
        return Vec::new();
    };
    let mut packs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let manifest = path.join("pack.json");
        if let Ok(bytes) = fs::read(&manifest) {
            if let Ok(pack) = serde_json::from_slice::<ImportedIconPack>(&bytes) {
                packs.push(pack);
            }
        }
    }
    packs.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
    });
    packs
}

/// Deletes an imported icon pack directory by `pack_id`.
pub fn delete_imported_icon_pack(pack_id: &str) -> Result<(), IconPackImportError> {
    delete_imported_icon_pack_in_dir(&imported_icon_packs_root(), pack_id)
}

pub(crate) fn delete_imported_icon_pack_in_dir(
    root_dir: &Path,
    pack_id: &str,
) -> Result<(), IconPackImportError> {
    if pack_id.is_empty()
        || pack_id.contains('/')
        || pack_id.contains('\\')
        || pack_id.contains("..")
    {
        return Err(IconPackImportError::InvalidPackId(pack_id.to_string()));
    }
    let dir = root_dir.join(pack_id);
    if !dir.exists() {
        return Err(IconPackImportError::NotFound(pack_id.to_string()));
    }
    fs::remove_dir_all(&dir)?;
    Ok(())
}

const ALIAS_GROUPS: &[&[&str]] = &[
    &["this pc", "my computer", "computer", "pc"],
    &[
        "recycle bin full",
        "trash full",
        "recycle full",
        "full trash",
        "full recycle bin",
    ],
    &[
        "recycle bin empty",
        "trash empty",
        "recycle empty",
        "empty trash",
        "empty recycle bin",
    ],
    &["recycle bin", "trash", "bin"],
    &["user", "users", "home", "user folder", "profile"],
    &[
        "explorer",
        "file explorer",
        "finder",
        "finder explorer",
        "files",
    ],
    &[
        "cmd",
        "terminal",
        "powershell",
        "windows terminal",
        "command prompt",
        "console",
        "wt",
    ],
    &["chrome", "google chrome"],
    &["brave", "brave browser"],
    &["edge", "microsoft edge", "msedge"],
    &["firefox", "mozilla firefox"],
    &["discord"],
    &["steam"],
    &["spotify"],
    &["vscode", "visual studio code", "vs code", "code"],
    &["notepad", "textedit", "notes"],
    &["calc", "calculator"],
    &[
        "settings",
        "windows settings",
        "system settings",
        "system preferences",
        "control panel",
    ],
    &["documents", "my documents"],
    &["downloads"],
    &["music"],
    &["pictures", "photos"],
    &["videos", "movies"],
    &["vlc", "vlc media player"],
    &["obs", "obs studio"],
    &["telegram"],
    &["whatsapp"],
    &["slack"],
    &["notion"],
    &["github", "git"],
];

fn strip_spaces(s: &str) -> String {
    s.chars().filter(|c| !c.is_ascii_whitespace()).collect()
}

/// Smartly matches an icon inside `pack` for a given `target_name` (shortcut name,
/// system icon label, or dock/app group item name).
pub fn match_icon_for_name<'a>(
    pack: &'a ImportedIconPack,
    target_name: &str,
) -> Option<&'a ImportedIconEntry> {
    let target_key = normalize_icon_key(target_name);
    if target_key.is_empty() || pack.icons.is_empty() {
        return None;
    }
    let target_compact = strip_spaces(&target_key);

    // 1. Exact match (with or without spaces)
    if let Some(found) = pack.icons.iter().find(|i| {
        i.normalized_key == target_key || strip_spaces(&i.normalized_key) == target_compact
    }) {
        return Some(found);
    }

    // 2. Alias group matching
    for group in ALIAS_GROUPS {
        let target_in_group = group
            .iter()
            .any(|&alias| alias == target_key || strip_spaces(alias) == target_compact);
        if target_in_group {
            for &alias in *group {
                let alias_compact = strip_spaces(alias);
                if let Some(found) = pack.icons.iter().find(|i| {
                    i.normalized_key == alias || strip_spaces(&i.normalized_key) == alias_compact
                }) {
                    return Some(found);
                }
            }
        }
    }

    // Special fallback: if target was "recycle bin empty", allow generic "recycle bin" / "trash"
    if target_key.contains("recycle") && target_key.contains("empty") {
        for &alias in &["recycle bin", "trash", "bin"] {
            if let Some(found) = pack.icons.iter().find(|i| i.normalized_key == alias) {
                return Some(found);
            }
        }
    }

    // 3. Substring / token match for keys >= 3 chars (prefer .ico, then shortest key)
    if target_compact.len() >= 3 {
        let mut best: Option<&ImportedIconEntry> = None;
        for icon in &pack.icons {
            let icon_compact = strip_spaces(&icon.normalized_key);
            if icon_compact.len() < 3 {
                continue;
            }
            if icon_compact.contains(&target_compact) || target_compact.contains(&icon_compact) {
                let replace = match best {
                    None => true,
                    Some(cur) => {
                        (!cur.is_ico && icon.is_ico)
                            || (cur.is_ico == icon.is_ico
                                && icon.normalized_key.len() < cur.normalized_key.len())
                    }
                };
                if replace {
                    best = Some(icon);
                }
            }
        }
        if best.is_some() {
            return best;
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_test_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();

        for (name, data) in entries {
            let local_offset = out.len() as u32;
            let name_bytes = name.as_bytes();
            let size = data.len() as u32;

            // Local file header
            out.extend_from_slice(&LOCAL_SIGNATURE);
            out.extend_from_slice(&20u16.to_le_bytes()); // version
            out.extend_from_slice(&0u16.to_le_bytes()); // flags
            out.extend_from_slice(&0u16.to_le_bytes()); // method = stored
            out.extend_from_slice(&0u16.to_le_bytes()); // mod time
            out.extend_from_slice(&0u16.to_le_bytes()); // mod date
            out.extend_from_slice(&0u32.to_le_bytes()); // crc32 (not checked by parser)
            out.extend_from_slice(&size.to_le_bytes()); // compressed size
            out.extend_from_slice(&size.to_le_bytes()); // uncompressed size
            out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // extra len
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(data);

            // Central directory header
            central.extend_from_slice(&CENTRAL_SIGNATURE);
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&size.to_le_bytes());
            central.extend_from_slice(&size.to_le_bytes());
            central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&local_offset.to_le_bytes());
            central.extend_from_slice(name_bytes);
        }

        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        out.extend_from_slice(&central);

        // End of Central Directory
        out.extend_from_slice(&EOCD_SIGNATURE);
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());

        out
    }

    #[test]
    fn checks_supported_archive_extensions() {
        assert!(is_icon_pack_archive_ext(Path::new("icons.zip")));
        assert!(is_icon_pack_archive_ext(Path::new("icons.RAR")));
        assert!(is_icon_pack_archive_ext(Path::new("icons.7z")));
        assert!(!is_icon_pack_archive_ext(Path::new("wallpaper.mp4")));
        assert!(!is_icon_pack_archive_ext(Path::new("image.png")));
    }

    #[test]
    fn imports_matches_lists_and_deletes_zip_icon_pack() {
        let temp_base = std::env::temp_dir().join(format!("rw_icon_pack_test_{}", Uuid::new_v4()));
        fs::create_dir_all(&temp_base).unwrap();
        let zip_path = temp_base.join("macos_icons.zip");
        let root_dir = temp_base.join("imported");

        let zip_bytes = build_test_zip(&[
            ("__MACOSX/._Finder.png", b"junk"),
            ("preview.png", b"preview"),
            ("icons/Finder.ico", b"ico-finder"),
            ("icons/Finder.png", b"png-finder"),
            ("icons/My_Computer.png", b"png-pc"),
            ("icons/Visual Studio Code.ico", b"ico-vscode"),
            ("icons/Trash_Full.png", b"png-trash-full"),
        ]);
        fs::write(&zip_path, zip_bytes).unwrap();

        let pack = import_icon_pack_archive_in_dir(
            &root_dir,
            &zip_path,
            Some("macOS Icons"),
            Some("https://example.com/icons.zip"),
            true,
        )
        .expect("import succeeds")
        .expect("pack created");

        assert_eq!(pack.name, "macOS Icons");
        assert_eq!(pack.icon_count, 4);

        // .ico preferred over .png for Finder
        let finder = match_icon_for_name(&pack, "File Explorer").expect("matches explorer->finder");
        assert!(finder.is_ico);
        assert_eq!(finder.normalized_key, "finder");

        let pc = match_icon_for_name(&pack, "This PC").expect("matches this pc->my computer");
        assert_eq!(pc.normalized_key, "my computer");

        let vscode = match_icon_for_name(&pack, "VSCode").expect("matches vscode");
        assert!(vscode.is_ico);

        let trash_full =
            match_icon_for_name(&pack, "Recycle Bin (Full)").expect("matches trash full");
        assert_eq!(trash_full.normalized_key, "trash full");

        let listed = list_imported_icon_packs_in_dir(&root_dir);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, pack.id);

        delete_imported_icon_pack_in_dir(&root_dir, &pack.id).expect("delete succeeds");
        assert!(list_imported_icon_packs_in_dir(&root_dir).is_empty());

        let _ = fs::remove_dir_all(&temp_base);
    }

    #[test]
    fn rejects_zip_slip_path_traversal() {
        let temp_base = std::env::temp_dir().join(format!("rw_zip_slip_test_{}", Uuid::new_v4()));
        fs::create_dir_all(&temp_base).unwrap();
        let zip_path = temp_base.join("evil.zip");
        let root_dir = temp_base.join("imported");

        let zip_bytes = build_test_zip(&[("../../evil.ico", b"bad")]);
        fs::write(&zip_path, zip_bytes).unwrap();

        let err = import_icon_pack_archive_in_dir(&root_dir, &zip_path, None, None, false)
            .expect_err("zip slip must fail");
        assert!(matches!(err, IconPackImportError::UnsafePath(_)));

        let _ = fs::remove_dir_all(&temp_base);
    }
}
