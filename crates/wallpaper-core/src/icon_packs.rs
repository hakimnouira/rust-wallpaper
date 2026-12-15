//! Icon pack archive importer, storage manager, and smart icon matcher.
//!
//! Supports `.zip` archives via pure-Rust `flate2` extraction (with Zip-Slip
//! and Zip-Bomb protections) as well as `.rar` and `.7z` archives via Windows
//! built-in `tar.exe` into an isolated staging directory.

use flate2::read::DeflateDecoder;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use thiserror::Error;
use uuid::Uuid;

const MAX_ENTRY_BYTES: u64 = 32 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 256 * 1024 * 1024;
const MAX_ENTRIES: usize = 10_000;
const MAX_PATH_DEPTH: usize = 32;
const MAX_CENTRAL_DIRECTORY_BYTES: u64 = 32 * 1024 * 1024;
const STREAM_CHUNK_BYTES: usize = 64 * 1024;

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
    if rel.as_os_str().is_empty() || rel.components().count() > MAX_PATH_DEPTH {
        return Err(IconPackImportError::UnsafePath(raw.to_string()));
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
    if (creator == 0 || creator == 10 || creator == 14) && (external_attrs & 0x0400) != 0 {
        return true;
    }
    false
}

#[derive(Debug, Clone)]
struct ZipEntryMeta {
    name: String,
    method: u16,
    compressed_size: u64,
    #[allow(dead_code)]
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
    if cd_size > MAX_CENTRAL_DIRECTORY_BYTES {
        return Err(IconPackImportError::ArchiveTooLarge(cd_size));
    }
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
    let mut entry_count = 0usize;
    let mut pos = 0usize;
    while pos + 46 <= cd_buf.len() {
        if cd_buf[pos..pos + 4] != CENTRAL_SIGNATURE {
            return Err(IconPackImportError::InvalidArchive(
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
            return Err(IconPackImportError::InvalidArchive(
                "Truncated Central Directory entry".into(),
            ));
        }

        entry_count += 1;
        if entry_count > MAX_ENTRIES {
            return Err(IconPackImportError::InvalidArchive(
                "ZIP contains too many entries".into(),
            ));
        }

        let name = String::from_utf8_lossy(&cd_buf[name_start..name_end]).to_string();
        if is_unsafe_zip_attrs(version_made_by, external_attrs) {
            return Err(IconPackImportError::UnsafePath(name));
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

fn stream_zip_entry_to_disk(
    file: &mut File,
    entry: &ZipEntryMeta,
    dest_path: &Path,
    max_entry_bytes: u64,
) -> Result<u64, IconPackImportError> {
    if entry.compressed_size > MAX_ENTRY_BYTES {
        return Err(IconPackImportError::ArchiveTooLarge(entry.compressed_size));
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

    if let Some(parent) = dest_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut out_file = File::create(dest_path)?;
    let mut limited = file.take(entry.compressed_size);
    let mut buf = [0u8; STREAM_CHUNK_BYTES];
    let mut written: u64 = 0;

    let res: Result<u64, IconPackImportError> = match entry.method {
        0 => loop {
            let n = limited.read(&mut buf)?;
            if n == 0 {
                break Ok(written);
            }
            written = written.saturating_add(n as u64);
            if written > max_entry_bytes {
                break Err(IconPackImportError::ArchiveTooLarge(written));
            }
            out_file.write_all(&buf[..n])?;
        },
        8 => {
            let mut decoder = DeflateDecoder::new(limited);
            loop {
                let n = decoder.read(&mut buf)?;
                if n == 0 {
                    break Ok(written);
                }
                written = written.saturating_add(n as u64);
                if written > max_entry_bytes {
                    break Err(IconPackImportError::ArchiveTooLarge(written));
                }
                out_file.write_all(&buf[..n])?;
            }
        }
        other => Err(IconPackImportError::UnsupportedCompression(other)),
    };

    match res {
        Ok(total) => {
            out_file.flush()?;
            Ok(total)
        }
        Err(e) => {
            drop(out_file);
            let _ = fs::remove_file(dest_path);
            Err(e)
        }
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
        let remaining = MAX_TOTAL_BYTES.saturating_sub(total_bytes);
        if remaining == 0 {
            return Err(IconPackImportError::ArchiveTooLarge(total_bytes));
        }
        let dest = staging_dir.join(&rel);
        let written =
            stream_zip_entry_to_disk(&mut file, entry, &dest, remaining.min(MAX_ENTRY_BYTES))?;
        total_bytes = total_bytes.saturating_add(written);
    }
    Ok(())
}

fn validate_tar_listing_output(listing: &str) -> Result<(), IconPackImportError> {
    let mut entry_count = 0usize;
    let mut total_bytes: u64 = 0;

    for raw_line in listing.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        entry_count += 1;
        if entry_count > MAX_ENTRIES {
            return Err(IconPackImportError::InvalidArchive(
                "Archive contains too many entries".into(),
            ));
        }

        let first_char = line.chars().next().unwrap_or(' ');
        if !matches!(first_char, '-' | 'd') {
            return Err(IconPackImportError::UnsafePath(line.to_string()));
        }

        // Locate date/time boundary to extract size and path reliably even when paths contain spaces.
        let mut tokens_with_idx: Vec<(usize, &str)> = Vec::new();
        let mut in_token = false;
        let mut start = 0usize;
        for (idx, ch) in line.char_indices() {
            if ch.is_whitespace() {
                if in_token {
                    tokens_with_idx.push((start, &line[start..idx]));
                    in_token = false;
                }
            } else if !in_token {
                start = idx;
                in_token = true;
            }
        }
        if in_token {
            tokens_with_idx.push((start, &line[start..]));
        }

        let is_month = |t: &str| {
            matches!(
                t,
                "Jan"
                    | "Feb"
                    | "Mar"
                    | "Apr"
                    | "May"
                    | "Jun"
                    | "Jul"
                    | "Aug"
                    | "Sep"
                    | "Oct"
                    | "Nov"
                    | "Dec"
            )
        };
        let is_iso_date = |t: &str| {
            t.len() == 10
                && t.as_bytes()[4] == b'-'
                && t.as_bytes()[7] == b'-'
                && t.bytes()
                    .enumerate()
                    .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
        };

        let (size_opt, path_start_opt) = if let Some(m) = tokens_with_idx
            .iter()
            .position(|(_, t)| is_month(t))
            .filter(|&m| m >= 1 && m + 3 < tokens_with_idx.len())
        {
            (
                tokens_with_idx[m - 1].1.parse::<u64>().ok(),
                Some(tokens_with_idx[m + 3].0),
            )
        } else if let Some(m) = tokens_with_idx
            .iter()
            .position(|(_, t)| is_iso_date(t))
            .filter(|&m| m >= 1 && m + 2 < tokens_with_idx.len())
        {
            (
                tokens_with_idx[m - 1].1.parse::<u64>().ok(),
                Some(tokens_with_idx[m + 2].0),
            )
        } else {
            (None, tokens_with_idx.last().map(|(idx, _)| *idx))
        };

        let size = size_opt.ok_or_else(|| {
            IconPackImportError::InvalidArchive(format!(
                "Unrecognized archive listing line: {line}"
            ))
        })?;
        if size > MAX_ENTRY_BYTES {
            return Err(IconPackImportError::ArchiveTooLarge(size));
        }
        total_bytes = total_bytes.saturating_add(size);
        if total_bytes > MAX_TOTAL_BYTES {
            return Err(IconPackImportError::ArchiveTooLarge(total_bytes));
        }

        let path_raw = path_start_opt.map(|idx| line[idx..].trim()).unwrap_or("");
        let trimmed = path_raw.trim_end_matches(['/', '\\']);
        if !trimmed.is_empty() {
            sanitize_entry_rel_path(trimmed)?;
        }
    }

    Ok(())
}

const TAR_LIST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);
const TAR_EXTRACT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
const MAX_TAR_LISTING_BYTES: usize = 8 * 1024 * 1024;
const MAX_TAR_STDERR_BYTES: usize = 256 * 1024;
const EXTRACTION_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(20);

struct ExtractionLimits {
    timeout: std::time::Duration,
    max_entry_bytes: u64,
    max_total_bytes: u64,
    max_entries: usize,
}

impl Default for ExtractionLimits {
    fn default() -> Self {
        Self {
            timeout: TAR_EXTRACT_TIMEOUT,
            max_entry_bytes: MAX_ENTRY_BYTES,
            max_total_bytes: MAX_TOTAL_BYTES,
            max_entries: MAX_ENTRIES,
        }
    }
}

fn read_bounded_stream<R: Read + Send + 'static>(
    mut reader: R,
    max_bytes: usize,
    overflow_flag: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let remaining = max_bytes.saturating_sub(out.len());
                    if remaining == 0 {
                        overflow_flag.store(true, std::sync::atomic::Ordering::Release);
                        break;
                    }
                    let take = n.min(remaining);
                    out.extend_from_slice(&buf[..take]);
                    if n > take {
                        overflow_flag.store(true, std::sync::atomic::Ordering::Release);
                        break;
                    }
                }
            }
        }
        out
    })
}

fn run_bounded_listing_command(
    mut cmd: std::process::Command,
    timeout: std::time::Duration,
    max_stdout_bytes: usize,
    max_stderr_bytes: usize,
) -> Result<String, IconPackImportError> {
    use std::process::Stdio;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| IconPackImportError::ExtractorFailed(e.to_string()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| IconPackImportError::ExtractorFailed("Missing stdout pipe".into()))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| IconPackImportError::ExtractorFailed("Missing stderr pipe".into()))?;

    let stdout_overflow = Arc::new(AtomicBool::new(false));
    let stderr_overflow = Arc::new(AtomicBool::new(false));
    let stdout_handle = read_bounded_stream(stdout, max_stdout_bytes, Arc::clone(&stdout_overflow));
    let stderr_handle = read_bounded_stream(stderr, max_stderr_bytes, Arc::clone(&stderr_overflow));

    let started = std::time::Instant::now();
    let status = loop {
        if stdout_overflow.load(Ordering::Acquire) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = stdout_handle.join();
            let _ = stderr_handle.join();
            return Err(IconPackImportError::ArchiveTooLarge(
                max_stdout_bytes as u64,
            ));
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if started.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_handle.join();
                    let _ = stderr_handle.join();
                    return Err(IconPackImportError::ExtractorFailed(format!(
                        "Archive listing timed out after {}s",
                        timeout.as_secs()
                    )));
                }
                std::thread::sleep(EXTRACTION_POLL_INTERVAL);
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(IconPackImportError::ExtractorFailed(e.to_string()));
            }
        }
    };

    let stdout_bytes = stdout_handle.join().unwrap_or_default();
    let stderr_bytes = stderr_handle.join().unwrap_or_default();
    if stdout_overflow.load(Ordering::Acquire) {
        return Err(IconPackImportError::ArchiveTooLarge(
            max_stdout_bytes as u64,
        ));
    }
    if !status.success() {
        let stderr = String::from_utf8_lossy(&stderr_bytes).trim().to_string();
        return Err(IconPackImportError::ExtractorFailed(if stderr.is_empty() {
            format!("Archive listing exited with {status}")
        } else {
            stderr
        }));
    }
    Ok(String::from_utf8_lossy(&stdout_bytes).into_owned())
}

fn validate_staging_tree_with_limits(
    root: &Path,
    dir: &Path,
    total_bytes: &mut u64,
    entry_count: &mut usize,
    limits: &ExtractionLimits,
    allow_transient_not_found: bool,
) -> Result<(), IconPackImportError> {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if allow_transient_not_found && e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(());
        }
        Err(e) => return Err(e.into()),
    };
    for entry in entries {
        let entry = match entry {
            Ok(e) => e,
            Err(e) if allow_transient_not_found && e.kind() == std::io::ErrorKind::NotFound => {
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        let path = entry.path();
        *entry_count += 1;
        if *entry_count > limits.max_entries {
            return Err(IconPackImportError::InvalidArchive(
                "Archive contains too many entries".into(),
            ));
        }
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) if allow_transient_not_found && e.kind() == std::io::ErrorKind::NotFound => {
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        if meta.file_type().is_symlink() {
            return Err(IconPackImportError::UnsafePath(
                path.to_string_lossy().to_string(),
            ));
        }
        match fs::canonicalize(&path) {
            Ok(canon) => {
                if !canon.starts_with(root) {
                    return Err(IconPackImportError::UnsafePath(
                        path.to_string_lossy().to_string(),
                    ));
                }
            }
            Err(e) if allow_transient_not_found && e.kind() == std::io::ErrorKind::NotFound => {
                continue;
            }
            Err(e) => return Err(e.into()),
        }
        if meta.is_dir() {
            validate_staging_tree_with_limits(
                root,
                &path,
                total_bytes,
                entry_count,
                limits,
                allow_transient_not_found,
            )?;
        } else if meta.is_file() {
            if meta.len() > limits.max_entry_bytes {
                return Err(IconPackImportError::ArchiveTooLarge(meta.len()));
            }
            *total_bytes = total_bytes.saturating_add(meta.len());
            if *total_bytes > limits.max_total_bytes {
                return Err(IconPackImportError::ArchiveTooLarge(*total_bytes));
            }
        } else {
            return Err(IconPackImportError::UnsafePath(
                path.to_string_lossy().to_string(),
            ));
        }
    }
    Ok(())
}

fn run_monitored_extraction_command(
    mut cmd: std::process::Command,
    staging_dir: &Path,
    limits: &ExtractionLimits,
) -> Result<(), IconPackImportError> {
    use std::process::Stdio;
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    let canonical_root = fs::canonicalize(staging_dir)?;
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| IconPackImportError::ExtractorFailed(e.to_string()))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| IconPackImportError::ExtractorFailed("Missing stderr pipe".into()))?;
    let stderr_overflow = Arc::new(AtomicBool::new(false));
    let stderr_handle =
        read_bounded_stream(stderr, MAX_TAR_STDERR_BYTES, Arc::clone(&stderr_overflow));

    let started = std::time::Instant::now();
    let status = loop {
        let mut total_bytes = 0u64;
        let mut entry_count = 0usize;
        if let Err(err) = validate_staging_tree_with_limits(
            &canonical_root,
            &canonical_root,
            &mut total_bytes,
            &mut entry_count,
            limits,
            true,
        ) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = stderr_handle.join();
            return Err(err);
        }

        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if started.elapsed() >= limits.timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stderr_handle.join();
                    return Err(IconPackImportError::ExtractorFailed(format!(
                        "Archive extraction timed out after {}s",
                        limits.timeout.as_secs()
                    )));
                }
                std::thread::sleep(EXTRACTION_POLL_INTERVAL);
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stderr_handle.join();
                return Err(IconPackImportError::ExtractorFailed(e.to_string()));
            }
        }
    };

    let stderr_bytes = stderr_handle.join().unwrap_or_default();
    if !status.success() {
        let stderr = String::from_utf8_lossy(&stderr_bytes).trim().to_string();
        return Err(IconPackImportError::ExtractorFailed(if stderr.is_empty() {
            format!("Archive extractor exited with {status}")
        } else {
            stderr
        }));
    }

    // Final post-extraction validation (non-transient) as defense in depth.
    let mut total_bytes = 0u64;
    let mut entry_count = 0usize;
    validate_staging_tree_with_limits(
        &canonical_root,
        &canonical_root,
        &mut total_bytes,
        &mut entry_count,
        limits,
        false,
    )?;
    Ok(())
}

fn extract_with_tar_to_staging(
    archive_path: &Path,
    staging_dir: &Path,
) -> Result<(), IconPackImportError> {
    let tar_bin = if cfg!(windows) { "tar.exe" } else { "tar" };
    let mut list_cmd = std::process::Command::new(tar_bin);
    list_cmd.arg("-tvf").arg(archive_path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        list_cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let listing = run_bounded_listing_command(
        list_cmd,
        TAR_LIST_TIMEOUT,
        MAX_TAR_LISTING_BYTES,
        MAX_TAR_STDERR_BYTES,
    )?;
    validate_tar_listing_output(&listing)?;

    let mut extract_cmd = std::process::Command::new(tar_bin);
    extract_cmd
        .arg("-xf")
        .arg(archive_path)
        .arg("-C")
        .arg(staging_dir);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        extract_cmd.creation_flags(CREATE_NO_WINDOW);
    }
    run_monitored_extraction_command(extract_cmd, staging_dir, &ExtractionLimits::default())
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
    let _staging_guard = crate::storage_cleanup::ActivePathGuard::global(&staging_dir);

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

    type CustomZipEntry<'a> = (&'a str, &'a [u8], bool, Option<u32>, u16, u32);

    fn build_custom_zip(entries: &[CustomZipEntry<'_>]) -> Vec<u8> {
        use flate2::write::DeflateEncoder;
        use flate2::Compression;

        let mut out = Vec::new();
        let mut central = Vec::new();

        for (name, data, deflate, spoofed_uncomp, version_made_by, ext_attrs) in entries {
            let local_offset = out.len() as u32;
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

            out.extend_from_slice(&LOCAL_SIGNATURE);
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&comp_len.to_le_bytes());
            out.extend_from_slice(&uncomp_len.to_le_bytes());
            out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(&compressed);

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

        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        out.extend_from_slice(&central);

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
    fn rejects_zip_symlinks_deep_paths_and_excessive_entries() {
        let temp_base = std::env::temp_dir().join(format!("rw_zip_sec_test_{}", Uuid::new_v4()));
        fs::create_dir_all(&temp_base).unwrap();
        let root_dir = temp_base.join("imported");

        // Symlink entry
        let symlink_zip = temp_base.join("symlink.zip");
        fs::write(
            &symlink_zip,
            build_custom_zip(&[(
                "link.ico",
                b"/etc/passwd",
                false,
                None,
                (3u16 << 8) | 20,
                0o120777u32 << 16,
            )]),
        )
        .unwrap();
        let err = import_icon_pack_archive_in_dir(&root_dir, &symlink_zip, None, None, false)
            .expect_err("symlink must fail");
        assert!(matches!(err, IconPackImportError::UnsafePath(_)));

        // Excessive nesting depth (> 32)
        let deep_name = format!("{}/icon.ico", vec!["sub"; 35].join("/"));
        let deep_zip = temp_base.join("deep.zip");
        fs::write(&deep_zip, build_test_zip(&[(&deep_name, b"ico")])).unwrap();
        let err_deep = import_icon_pack_archive_in_dir(&root_dir, &deep_zip, None, None, false)
            .expect_err("deep path must fail");
        assert!(matches!(err_deep, IconPackImportError::UnsafePath(_)));

        // Excessive entry count (> 10_000)
        let names: Vec<String> = (0..10_005).map(|i| format!("i{i}.ico")).collect();
        let entries: Vec<(&str, &[u8])> =
            names.iter().map(|n| (n.as_str(), b"x" as &[u8])).collect();
        let many_zip = temp_base.join("many.zip");
        fs::write(&many_zip, build_test_zip(&entries)).unwrap();
        let err_many = import_icon_pack_archive_in_dir(&root_dir, &many_zip, None, None, false)
            .expect_err("too many entries must fail");
        assert!(matches!(err_many, IconPackImportError::InvalidArchive(_)));

        let _ = fs::remove_dir_all(&temp_base);
    }

    #[test]
    fn rejects_misleading_zip_central_directory_size() {
        let temp_base = std::env::temp_dir().join(format!("rw_zip_bomb_test_{}", Uuid::new_v4()));
        fs::create_dir_all(&temp_base).unwrap();
        let zip_path = temp_base.join("bomb.zip");
        let dest_path = temp_base.join("out.ico");

        let payload = vec![b'Z'; 4096];
        fs::write(
            &zip_path,
            build_custom_zip(&[("bomb.ico", &payload, true, Some(8), 20, 0)]),
        )
        .unwrap();

        let mut file = File::open(&zip_path).unwrap();
        let entries = parse_zip_central_directory(&mut file).unwrap();
        assert_eq!(entries[0].uncompressed_size, 8);

        let err = stream_zip_entry_to_disk(&mut file, &entries[0], &dest_path, 1024)
            .expect_err("oversized expansion must fail");
        assert!(matches!(err, IconPackImportError::ArchiveTooLarge(_)));
        assert!(!dest_path.exists());

        let _ = fs::remove_dir_all(&temp_base);
    }

    #[test]
    fn tar_listing_inspector_rejects_symlinks_hardlinks_traversal_and_bombs() {
        // Valid listing with spaces
        let valid = "\
drwxr-xr-x  0 0      0           0 Dec 12 09:00 icons/
-rw-r--r--  0 0      0        2048 Dec 12 09:00 icons/Visual Studio Code.ico
";
        assert!(validate_tar_listing_output(valid).is_ok());

        // Symlink
        let symlink = "lrwxr-xr-x  0 0      0           0 Dec 12 09:00 evil.ico -> /etc/passwd\n";
        assert!(matches!(
            validate_tar_listing_output(symlink),
            Err(IconPackImportError::UnsafePath(_))
        ));

        // Hardlink
        let hardlink = "hrw-r--r--  0 0      0           0 Dec 12 09:00 evil.ico link to target\n";
        assert!(matches!(
            validate_tar_listing_output(hardlink),
            Err(IconPackImportError::UnsafePath(_))
        ));

        // Path traversal
        let traversal = "-rw-r--r--  0 0      0         128 Dec 12 09:00 ../../evil.ico\n";
        assert!(matches!(
            validate_tar_listing_output(traversal),
            Err(IconPackImportError::UnsafePath(_))
        ));

        // Oversized entry (> 32 MiB)
        let oversized = "-rw-r--r--  0 0      0    67108864 Dec 12 09:00 huge.ico\n";
        assert!(matches!(
            validate_tar_listing_output(oversized),
            Err(IconPackImportError::ArchiveTooLarge(_))
        ));

        // Excessive entry count (> 10_000)
        let mut many = String::new();
        for i in 0..10_002 {
            many.push_str(&format!(
                "-rw-r--r--  0 0      0          10 Dec 12 09:00 f{i}.ico\n"
            ));
        }
        assert!(matches!(
            validate_tar_listing_output(&many),
            Err(IconPackImportError::InvalidArchive(_))
        ));
    }

    #[cfg(windows)]
    #[test]
    fn monitored_extraction_kills_process_exceeding_byte_limit_mid_flight() {
        let temp_base = std::env::temp_dir().join(format!("rw_tar_limit_{}", Uuid::new_v4()));
        fs::create_dir_all(&temp_base).unwrap();
        let done_marker = temp_base.join("completed.txt");

        let mut cmd = std::process::Command::new("powershell");
        cmd.args([
            "-NoProfile",
            "-Command",
            &format!(
                "[IO.File]::WriteAllBytes('{}', (New-Object byte[] 4096)); Start-Sleep -Seconds 30; Set-Content -Path '{}' -Value 'done'",
                temp_base.join("big.bin").display(),
                done_marker.display()
            ),
        ]);
        let limits = ExtractionLimits {
            timeout: std::time::Duration::from_secs(30),
            max_entry_bytes: 1024,
            max_total_bytes: 2048,
            max_entries: 100,
        };
        let started = std::time::Instant::now();
        let err = run_monitored_extraction_command(cmd, &temp_base, &limits).unwrap_err();
        assert!(
            matches!(err, IconPackImportError::ArchiveTooLarge(_)),
            "{err:?}"
        );
        assert!(started.elapsed() < std::time::Duration::from_secs(15));
        assert!(
            !done_marker.exists(),
            "process was not killed before completion"
        );

        let _ = fs::remove_dir_all(&temp_base);
    }

    #[cfg(windows)]
    #[test]
    fn monitored_extraction_kills_process_exceeding_timeout() {
        let temp_base = std::env::temp_dir().join(format!("rw_tar_timeout_{}", Uuid::new_v4()));
        fs::create_dir_all(&temp_base).unwrap();

        let mut cmd = std::process::Command::new("powershell");
        cmd.args(["-NoProfile", "-Command", "Start-Sleep -Seconds 10"]);
        let limits = ExtractionLimits {
            timeout: std::time::Duration::from_millis(250),
            max_entry_bytes: 1024 * 1024,
            max_total_bytes: 1024 * 1024,
            max_entries: 100,
        };
        let started = std::time::Instant::now();
        let err = run_monitored_extraction_command(cmd, &temp_base, &limits).unwrap_err();
        assert!(
            matches!(err, IconPackImportError::ExtractorFailed(_)),
            "{err:?}"
        );
        assert!(started.elapsed() < std::time::Duration::from_secs(3));

        let _ = fs::remove_dir_all(&temp_base);
    }

    #[cfg(windows)]
    #[test]
    fn bounded_listing_kills_process_exceeding_output_limit() {
        let mut cmd = std::process::Command::new("powershell");
        cmd.args([
            "-NoProfile",
            "-Command",
            "1..5000 | ForEach-Object { Write-Output ('line_' + $_) }",
        ]);
        let err = run_bounded_listing_command(cmd, std::time::Duration::from_secs(10), 512, 1024)
            .unwrap_err();
        assert!(
            matches!(err, IconPackImportError::ArchiveTooLarge(512)),
            "{err:?}"
        );
    }
}
