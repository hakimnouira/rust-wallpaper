//! Widget pack archive importer and storage manager.
//!
//! Supports Rainmeter `.rmskin` packages, Zebar `zpack.json` packs, plain
//! HTML/CSS/JS widget bundles, GitHub repository archives (single top-level
//! directory stripped automatically), and `.zip` files containing an embedded
//! `.rmskin` archive.
//!
//! Extraction uses pure-Rust `flate2` with strict Zip-Slip, symlink, file-count,
//! and extracted-byte caps. No external unzip binaries or extra dependencies
//! are required.

use flate2::read::DeflateDecoder;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

const MAX_ENTRIES: usize = 2_000;
const MAX_TOTAL_BYTES: u64 = 128 * 1024 * 1024;
const MAX_ENTRY_BYTES: u64 = 64 * 1024 * 1024;
const MAX_PATH_DEPTH: usize = 32;
const MAX_CENTRAL_DIRECTORY_BYTES: u64 = 16 * 1024 * 1024;
const STREAM_CHUNK_BYTES: usize = 64 * 1024;
const META_FILENAME: &str = "pack_meta.json";

const EOCD_SIGNATURE: [u8; 4] = [0x50, 0x4B, 0x05, 0x06];
const CENTRAL_SIGNATURE: [u8; 4] = [0x50, 0x4B, 0x01, 0x02];
const LOCAL_SIGNATURE: [u8; 4] = [0x50, 0x4B, 0x03, 0x04];

/// Detected format of an imported widget pack.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WidgetPackKind {
    RmSkin,
    ZebarZpack,
    HtmlBundle,
}

impl WidgetPackKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::RmSkin => "Rainmeter Skin (.rmskin)",
            Self::ZebarZpack => "Zebar Pack (zpack.json)",
            Self::HtmlBundle => "HTML Widget Bundle",
        }
    }
}

/// Persisted metadata for an imported widget pack stored in `pack_meta.json`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ImportedWidgetPack {
    pub id: String,
    pub name: String,
    pub kind: WidgetPackKind,
    pub source_url: Option<String>,
    pub root_dir: PathBuf,
    pub entry_file: Option<PathBuf>,
    pub files_count: usize,
    pub size_bytes: u64,
    pub imported_at: u64,
    pub skins: Vec<String>,
}

/// Root directory for imported widget packs: `%LOCALAPPDATA%\RustWallpaper\imported_widgets`.
pub fn imported_widgets_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    base.join("RustWallpaper").join("imported_widgets")
}

/// Returns `true` if `path` has a supported widget pack archive extension (`.rmskin`, `.zip`).
pub fn is_widget_pack_archive_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "rmskin" | "zip"))
}

#[derive(Debug, Clone)]
struct ZipEntryMeta {
    name: String,
    method: u16,
    compressed_size: u64,
    local_header_offset: u64,
}

#[derive(Debug, Deserialize, Default)]
struct ZpackManifest {
    name: Option<String>,
    #[serde(default)]
    widgets: Vec<ZpackWidget>,
}

#[derive(Debug, Deserialize, Default)]
struct ZpackWidget {
    #[serde(rename = "htmlPath")]
    html_path: Option<String>,
}

fn read_u16_le(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

fn read_u32_le(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

fn sanitize_entry_rel_path(raw: &str) -> Result<PathBuf, String> {
    if raw.contains('\0') {
        return Err(format!("Unsafe path inside archive (null byte): {raw}"));
    }
    let normalized = raw.replace('\\', "/");
    if normalized.starts_with('/') || normalized.contains(':') {
        return Err(format!("Unsafe path inside archive: {raw}"));
    }
    let mut rel = PathBuf::new();
    for part in normalized.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return Err(format!("Unsafe path traversal inside archive: {raw}"));
        }
        rel.push(part);
    }
    if rel.as_os_str().is_empty() || rel.components().count() > MAX_PATH_DEPTH {
        return Err(format!("Unsafe or overly deep path inside archive: {raw}"));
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
    (creator == 0 || creator == 10 || creator == 14) && (external_attrs & 0x0400) != 0
}

fn has_macosx_component(rel: &Path) -> bool {
    rel.components().any(|c| {
        c.as_os_str()
            .to_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("__macosx"))
    })
}

fn parse_zip_central_directory(
    file: &mut File,
    max_entries: usize,
) -> Result<Vec<ZipEntryMeta>, String> {
    let file_len = file
        .metadata()
        .map_err(|e| format!("Failed to stat archive: {e}"))?
        .len();
    if file_len < 22 {
        return Err("Invalid archive: file too small".to_string());
    }

    // Search tail for EOCD (also handles Rainmeter .rmskin files that append a 16-byte RMSKIN footer).
    let tail_len = file_len.min(65_557) as usize;
    let tail_start = file_len - tail_len as u64;
    file.seek(SeekFrom::Start(tail_start))
        .map_err(|e| format!("Failed to seek archive: {e}"))?;
    let mut tail = vec![0u8; tail_len];
    file.read_exact(&mut tail)
        .map_err(|e| format!("Failed to read archive trailer: {e}"))?;

    let eocd_pos = (0..=tail_len - 22)
        .rev()
        .find(|&i| tail[i..i + 4] == EOCD_SIGNATURE)
        .ok_or_else(|| "Invalid archive: missing End of Central Directory".to_string())?;

    let total_entries = read_u16_le(&tail, eocd_pos + 10) as usize;
    if total_entries > max_entries {
        return Err(format!(
            "Archive exceeds maximum allowed entry count ({total_entries} > {max_entries})"
        ));
    }

    let cd_size = read_u32_le(&tail, eocd_pos + 12) as u64;
    if cd_size > MAX_CENTRAL_DIRECTORY_BYTES {
        return Err(format!(
            "Archive Central Directory exceeds limit ({cd_size} bytes)"
        ));
    }
    let cd_offset = read_u32_le(&tail, eocd_pos + 16) as u64;

    if cd_offset.saturating_add(cd_size) > file_len {
        return Err("Invalid archive: Central Directory exceeds file bounds".to_string());
    }

    file.seek(SeekFrom::Start(cd_offset))
        .map_err(|e| format!("Failed to seek Central Directory: {e}"))?;
    let mut cd_buf = vec![0u8; cd_size as usize];
    file.read_exact(&mut cd_buf)
        .map_err(|e| format!("Failed to read Central Directory: {e}"))?;

    let mut entries = Vec::with_capacity(total_entries.min(512));
    let mut entry_count = 0usize;
    let mut pos = 0usize;
    while pos + 46 <= cd_buf.len() {
        if cd_buf[pos..pos + 4] != CENTRAL_SIGNATURE {
            return Err("Invalid archive: bad Central Directory signature".to_string());
        }

        let version_made_by = read_u16_le(&cd_buf, pos + 4);
        let method = read_u16_le(&cd_buf, pos + 10);
        let compressed_size = read_u32_le(&cd_buf, pos + 20) as u64;
        let name_len = read_u16_le(&cd_buf, pos + 28) as usize;
        let extra_len = read_u16_le(&cd_buf, pos + 30) as usize;
        let comment_len = read_u16_le(&cd_buf, pos + 32) as usize;
        let external_attrs = read_u32_le(&cd_buf, pos + 38);
        let local_header_offset = read_u32_le(&cd_buf, pos + 42) as u64;

        let name_start = pos + 46;
        let name_end = name_start + name_len;
        let next_pos = name_end + extra_len + comment_len;
        if next_pos > cd_buf.len() {
            return Err("Invalid archive: truncated Central Directory entry".to_string());
        }

        entry_count += 1;
        if entry_count > max_entries {
            return Err(format!(
                "Archive exceeds maximum allowed entry count ({entry_count} > {max_entries})"
            ));
        }

        let name = String::from_utf8_lossy(&cd_buf[name_start..name_end]).to_string();
        if is_unsafe_zip_attrs(version_made_by, external_attrs) {
            return Err(format!("Unsafe symlink or special file in archive: {name}"));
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
    max_bytes: u64,
) -> Result<u64, String> {
    if entry.compressed_size > MAX_ENTRY_BYTES {
        return Err(format!(
            "Archive entry '{}' exceeds maximum compressed size ({} bytes)",
            entry.name, entry.compressed_size
        ));
    }

    file.seek(SeekFrom::Start(entry.local_header_offset))
        .map_err(|e| format!("Failed to seek entry '{}': {e}", entry.name))?;
    let mut local_hdr = [0u8; 30];
    file.read_exact(&mut local_hdr)
        .map_err(|e| format!("Failed to read local header for '{}': {e}", entry.name))?;
    if local_hdr[0..4] != LOCAL_SIGNATURE {
        return Err(format!(
            "Invalid local file header for entry '{}'",
            entry.name
        ));
    }

    let name_len = read_u16_le(&local_hdr, 26) as u64;
    let extra_len = read_u16_le(&local_hdr, 28) as u64;
    file.seek(SeekFrom::Current((name_len + extra_len) as i64))
        .map_err(|e| format!("Failed to skip header for '{}': {e}", entry.name))?;

    if let Some(parent) = dest_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create directory '{}': {e}", parent.display()))?;
    }
    let mut out_file = File::create(dest_path)
        .map_err(|e| format!("Failed to create file '{}': {e}", dest_path.display()))?;
    let mut limited = file.take(entry.compressed_size);
    let mut buf = [0u8; STREAM_CHUNK_BYTES];
    let mut written: u64 = 0;

    let res: Result<u64, String> = match entry.method {
        0 => loop {
            let n = limited
                .read(&mut buf)
                .map_err(|e| format!("Read error extracting '{}': {e}", entry.name))?;
            if n == 0 {
                break Ok(written);
            }
            written = written.saturating_add(n as u64);
            if written > max_bytes {
                break Err(format!(
                    "Extracted archive exceeds maximum allowed size ({written} bytes)"
                ));
            }
            out_file
                .write_all(&buf[..n])
                .map_err(|e| format!("Write error extracting '{}': {e}", entry.name))?;
        },
        8 => {
            let mut decoder = DeflateDecoder::new(limited);
            loop {
                let n = decoder
                    .read(&mut buf)
                    .map_err(|e| format!("Deflate error extracting '{}': {e}", entry.name))?;
                if n == 0 {
                    break Ok(written);
                }
                written = written.saturating_add(n as u64);
                if written > max_bytes {
                    break Err(format!(
                        "Extracted archive exceeds maximum allowed size ({written} bytes)"
                    ));
                }
                out_file
                    .write_all(&buf[..n])
                    .map_err(|e| format!("Write error extracting '{}': {e}", entry.name))?;
            }
        }
        other => Err(format!(
            "Unsupported ZIP compression method {other} for '{}'",
            entry.name
        )),
    };

    match res {
        Ok(total) => {
            out_file
                .flush()
                .map_err(|e| format!("Flush error for '{}': {e}", entry.name))?;
            Ok(total)
        }
        Err(e) => {
            drop(out_file);
            let _ = fs::remove_file(dest_path);
            Err(e)
        }
    }
}

/// Detects if every entry (after filtering `__MACOSX`) shares a single top-level
/// directory that is not a standard Rainmeter root folder (`Skins`, `Layouts`,
/// `Plugins`, `Fonts`). Returns that prefix component if so.
fn detect_single_root_prefix(rels: &[PathBuf]) -> Option<std::ffi::OsString> {
    let mut candidate: Option<std::ffi::OsString> = None;
    for rel in rels {
        if has_macosx_component(rel) {
            continue;
        }
        let mut comps = rel.components();
        let first = comps.next()?;
        // Any file sitting directly at the archive root means there is no wrapper dir.
        comps.next()?;
        let first_os = first.as_os_str();
        let first_lower = first_os.to_string_lossy().to_ascii_lowercase();
        if matches!(
            first_lower.as_str(),
            "skins" | "layouts" | "plugins" | "fonts"
        ) {
            return None;
        }
        match &candidate {
            None => candidate = Some(first_os.to_os_string()),
            Some(prev) if prev == first_os => {}
            Some(_) => return None,
        }
    }
    candidate
}

fn extract_zip_safe(
    archive_path: &Path,
    dest_dir: &Path,
    max_entries: usize,
    max_total_bytes: u64,
    strip_single_root: bool,
) -> Result<(usize, u64), String> {
    let mut file = File::open(archive_path)
        .map_err(|e| format!("Failed to open archive '{}': {e}", archive_path.display()))?;
    let entries = parse_zip_central_directory(&mut file, max_entries)?;

    let mut sanitized = Vec::with_capacity(entries.len());
    for entry in &entries {
        sanitized.push(sanitize_entry_rel_path(&entry.name)?);
    }

    let strip_prefix = if strip_single_root {
        detect_single_root_prefix(&sanitized)
    } else {
        None
    };

    let mut files_count = 0usize;
    let mut total_bytes = 0u64;

    for (entry, rel) in entries.iter().zip(sanitized.iter()) {
        if has_macosx_component(rel) {
            continue;
        }
        let effective_rel = match &strip_prefix {
            Some(prefix) => rel.strip_prefix(prefix).unwrap_or(rel).to_path_buf(),
            None => rel.clone(),
        };
        if effective_rel.as_os_str().is_empty() {
            continue;
        }

        if files_count >= max_entries {
            return Err(format!(
                "Archive exceeds maximum allowed file count ({max_entries})"
            ));
        }
        let remaining = max_total_bytes.saturating_sub(total_bytes);
        if remaining == 0 {
            return Err(format!(
                "Extracted archive exceeds maximum allowed size ({max_total_bytes} bytes)"
            ));
        }

        let dest = dest_dir.join(&effective_rel);
        let written =
            stream_zip_entry_to_disk(&mut file, entry, &dest, remaining.min(MAX_ENTRY_BYTES))?;
        files_count += 1;
        total_bytes = total_bytes.saturating_add(written);
    }

    Ok((files_count, total_bytes))
}

fn collect_files_recursive(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries =
        fs::read_dir(dir).map_err(|e| format!("Failed to read '{}': {e}", dir.display()))?;
    let mut paths: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_files_recursive(root, &path, out)?;
        } else if path.is_file() {
            if let Ok(rel) = path.strip_prefix(root) {
                if !rel
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case(META_FILENAME))
                {
                    out.push(rel.to_path_buf());
                }
            }
        }
    }
    Ok(())
}

fn to_posix_rel(rel: &Path) -> String {
    rel.to_string_lossy().replace('\\', "/")
}

fn path_depth(rel: &Path) -> usize {
    rel.components().count()
}

fn find_best_by_filename<'a>(files: &'a [PathBuf], target_lower: &str) -> Option<&'a PathBuf> {
    files
        .iter()
        .filter(|rel| {
            rel.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.to_ascii_lowercase() == target_lower)
        })
        .min_by_key(|rel| (path_depth(rel), to_posix_rel(rel).to_ascii_lowercase()))
}

fn parse_rmskin_ini_name(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    // Handle UTF-8 (with optional BOM) and UTF-16LE (common in Windows .ini files).
    let text = if bytes.starts_with(&[0xFF, 0xFE]) && bytes.len() >= 2 {
        let u16s: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&u16s)
    } else {
        let stripped = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
        String::from_utf8_lossy(stripped).into_owned()
    };

    let mut in_rmskin_section = false;
    let mut saw_any_section = false;
    let mut fallback_name: Option<String> = None;

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            saw_any_section = true;
            let section = line[1..line.len() - 1].trim();
            in_rmskin_section = section.eq_ignore_ascii_case("rmskin");
            continue;
        }
        if let Some((key, val)) = line.split_once('=') {
            if key.trim().eq_ignore_ascii_case("name") {
                let value = val.trim().trim_matches('"').trim();
                if !value.is_empty() {
                    if in_rmskin_section {
                        return Some(value.to_string());
                    }
                    if fallback_name.is_none() && !saw_any_section {
                        fallback_name = Some(value.to_string());
                    }
                }
            }
        }
    }

    fallback_name
}

fn collect_rmskin_skins(files: &[PathBuf]) -> Vec<String> {
    let mut skins: Vec<String> = files
        .iter()
        .filter(|rel| {
            let is_ini = rel
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("ini"));
            let is_manifest = rel
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("rmskin.ini"));
            is_ini && !is_manifest
        })
        .map(|rel| to_posix_rel(rel))
        .collect();
    skins.sort_by_key(|s| s.to_ascii_lowercase());
    skins
}

fn parse_zpack_manifest(path: &Path) -> Option<ZpackManifest> {
    let bytes = fs::read(path).ok()?;
    serde_json::from_slice::<ZpackManifest>(&bytes).ok()
}

fn clean_pack_name(
    archive_path: &Path,
    title_hint: Option<&str>,
    manifest_name: Option<String>,
) -> String {
    if let Some(t) = title_hint.map(str::trim).filter(|s| !s.is_empty()) {
        return t.to_string();
    }
    if let Some(m) = manifest_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return m.to_string();
    }
    let stem = archive_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Widget Pack");
    let cleaned = stem
        .replace(['_', '-'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if cleaned.is_empty() {
        "Widget Pack".to_string()
    } else {
        cleaned
    }
}

fn unix_timestamp_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn is_valid_pack_id(id: &str) -> bool {
    !id.is_empty()
        && !id.starts_with('.')
        && !id.contains('/')
        && !id.contains('\\')
        && !id.contains("..")
        && !id.contains(':')
        && !id.contains('\0')
}

/// Imports a `.rmskin` or `.zip` widget pack archive into
/// `%LOCALAPPDATA%\RustWallpaper\imported_widgets\<id>\` and writes `pack_meta.json`.
pub fn import_widget_pack_archive(
    archive_path: &Path,
    title: Option<&str>,
    source_url: Option<&str>,
) -> Result<ImportedWidgetPack, String> {
    import_widget_pack_archive_in_dir(&imported_widgets_dir(), archive_path, title, source_url)
}

pub(crate) fn import_widget_pack_archive_in_dir(
    root_base: &Path,
    archive_path: &Path,
    title: Option<&str>,
    source_url: Option<&str>,
) -> Result<ImportedWidgetPack, String> {
    let ext = archive_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if !matches!(ext.as_str(), "rmskin" | "zip") {
        return Err(format!("Unsupported widget pack archive extension: .{ext}"));
    }

    fs::create_dir_all(root_base)
        .map_err(|e| format!("Failed to create widgets directory: {e}"))?;

    let id = Uuid::new_v4().to_string();
    let staging_dir = root_base.join(format!(".staging_{id}"));
    let pack_dir = root_base.join(&id);
    fs::create_dir_all(&staging_dir)
        .map_err(|e| format!("Failed to create staging directory: {e}"))?;
    let _staging_guard = crate::storage_cleanup::ActivePathGuard::global(&staging_dir);

    let result = (|| -> Result<ImportedWidgetPack, String> {
        let is_rmskin_ext = ext == "rmskin";
        let (mut files_count, mut size_bytes) = extract_zip_safe(
            archive_path,
            &staging_dir,
            MAX_ENTRIES,
            MAX_TOTAL_BYTES,
            !is_rmskin_ext,
        )?;

        let mut files = Vec::new();
        collect_files_recursive(&staging_dir, &staging_dir, &mut files)?;
        if files.is_empty() {
            return Err("Archive does not contain any files".to_string());
        }

        let rmskin_ini = find_best_by_filename(&files, "rmskin.ini").cloned();
        let zpack_json = find_best_by_filename(&files, "zpack.json").cloned();
        let embedded_rmskin = if !is_rmskin_ext && rmskin_ini.is_none() && zpack_json.is_none() {
            files
                .iter()
                .filter(|rel| {
                    rel.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("rmskin"))
                })
                .min_by_key(|rel| (path_depth(rel), to_posix_rel(rel).to_ascii_lowercase()))
                .cloned()
        } else {
            None
        };

        let (kind, manifest_name, entry_rel, skins) = if is_rmskin_ext || rmskin_ini.is_some() {
            let parsed_name = rmskin_ini
                .as_ref()
                .and_then(|rel| parse_rmskin_ini_name(&staging_dir.join(rel)));
            let skins = collect_rmskin_skins(&files);
            let entry = rmskin_ini.or_else(|| skins.first().map(PathBuf::from));
            (WidgetPackKind::RmSkin, parsed_name, entry, skins)
        } else if let Some(zpack_rel) = zpack_json {
            let manifest = parse_zpack_manifest(&staging_dir.join(&zpack_rel));
            let parsed_name = manifest.as_ref().and_then(|m| m.name.clone());
            let zpack_parent = zpack_rel.parent().unwrap_or_else(|| Path::new(""));

            let widget_html = manifest.as_ref().and_then(|m| {
                m.widgets.iter().find_map(|w| {
                    let raw = w.html_path.as_deref()?;
                    let clean = sanitize_entry_rel_path(raw).ok()?;
                    let candidate = zpack_parent.join(clean);
                    if staging_dir.join(&candidate).is_file() {
                        Some(candidate)
                    } else {
                        None
                    }
                })
            });

            let entry = widget_html
                .or_else(|| {
                    let local_index = zpack_parent.join("index.html");
                    staging_dir
                        .join(&local_index)
                        .is_file()
                        .then_some(local_index)
                })
                .or_else(|| find_best_by_filename(&files, "index.html").cloned())
                .or(Some(zpack_rel));

            (WidgetPackKind::ZebarZpack, parsed_name, entry, Vec::new())
        } else if let Some(embedded_rel) = embedded_rmskin {
            let embedded_abs = staging_dir.join(&embedded_rel);
            let extract_sub = staging_dir.join("rmskin");
            let remaining_entries = MAX_ENTRIES.saturating_sub(files_count);
            let remaining_bytes = MAX_TOTAL_BYTES.saturating_sub(size_bytes);
            if remaining_entries > 0 && remaining_bytes > 0 {
                let (inner_count, inner_bytes) = extract_zip_safe(
                    &embedded_abs,
                    &extract_sub,
                    remaining_entries,
                    remaining_bytes,
                    false,
                )?;
                files_count += inner_count;
                size_bytes = size_bytes.saturating_add(inner_bytes);
            }

            let mut all_files = Vec::new();
            collect_files_recursive(&staging_dir, &staging_dir, &mut all_files)?;
            let inner_rmskin_ini = find_best_by_filename(&all_files, "rmskin.ini").cloned();
            let parsed_name = inner_rmskin_ini
                .as_ref()
                .and_then(|rel| parse_rmskin_ini_name(&staging_dir.join(rel)));
            let skins = collect_rmskin_skins(&all_files);
            let entry = inner_rmskin_ini
                .or_else(|| skins.first().map(PathBuf::from))
                .or(Some(embedded_rel));

            (WidgetPackKind::RmSkin, parsed_name, entry, skins)
        } else if let Some(index_rel) = find_best_by_filename(&files, "index.html").cloned() {
            (
                WidgetPackKind::HtmlBundle,
                None,
                Some(index_rel),
                Vec::new(),
            )
        } else {
            let skins = collect_rmskin_skins(&files);
            if !skins.is_empty() {
                let entry = skins.first().map(PathBuf::from);
                (WidgetPackKind::RmSkin, None, entry, skins)
            } else {
                return Err(
                    "Archive does not contain a supported widget pack (RMSKIN.ini, zpack.json, index.html, or .rmskin)"
                        .to_string(),
                );
            }
        };

        let pack = ImportedWidgetPack {
            id: id.clone(),
            name: clean_pack_name(archive_path, title, manifest_name),
            kind,
            source_url: source_url
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            root_dir: pack_dir.clone(),
            entry_file: entry_rel.map(|rel| pack_dir.join(rel)),
            files_count,
            size_bytes,
            imported_at: unix_timestamp_secs(),
            skins,
        };

        let meta_bytes = serde_json::to_vec_pretty(&pack)
            .map_err(|e| format!("Failed to serialize pack metadata: {e}"))?;
        fs::write(staging_dir.join(META_FILENAME), meta_bytes)
            .map_err(|e| format!("Failed to write {META_FILENAME}: {e}"))?;

        fs::rename(&staging_dir, &pack_dir)
            .map_err(|e| format!("Failed to finalize imported widget pack: {e}"))?;

        Ok(pack)
    })();

    if result.is_err() {
        let _ = fs::remove_dir_all(&staging_dir);
    }
    result
}

/// Lists all imported widget packs from `%LOCALAPPDATA%\RustWallpaper\imported_widgets`.
pub fn list_imported_widget_packs() -> Vec<ImportedWidgetPack> {
    list_imported_widget_packs_in_dir(&imported_widgets_dir())
}

pub(crate) fn list_imported_widget_packs_in_dir(root_base: &Path) -> Vec<ImportedWidgetPack> {
    let Ok(entries) = fs::read_dir(root_base) else {
        return Vec::new();
    };
    let mut packs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with('.'))
        {
            continue;
        }
        let meta_path = path.join(META_FILENAME);
        if let Ok(bytes) = fs::read(&meta_path) {
            if let Ok(pack) = serde_json::from_slice::<ImportedWidgetPack>(&bytes) {
                packs.push(pack);
            }
        }
    }
    packs.sort_by(|a, b| {
        b.imported_at.cmp(&a.imported_at).then_with(|| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
        })
    });
    packs
}

/// Deletes an imported widget pack by `id`, validating `id` contains no path separators or `..`.
pub fn delete_imported_widget_pack(id: &str) -> Result<(), String> {
    delete_imported_widget_pack_in_dir(&imported_widgets_dir(), id)
}

pub(crate) fn delete_imported_widget_pack_in_dir(root_base: &Path, id: &str) -> Result<(), String> {
    if !is_valid_pack_id(id) {
        return Err(format!("Invalid widget pack id: {id}"));
    }
    let dir = root_base.join(id);
    let meta =
        fs::symlink_metadata(&dir).map_err(|_| format!("Imported widget pack not found: {id}"))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(format!("Invalid widget pack directory: {id}"));
    }
    let canon_root =
        fs::canonicalize(root_base).map_err(|e| format!("Failed to resolve widgets root: {e}"))?;
    let canon_dir = fs::canonicalize(&dir)
        .map_err(|e| format!("Failed to resolve widget pack directory: {e}"))?;
    if !canon_dir.starts_with(&canon_root) || canon_dir == canon_root {
        return Err(format!("Widget pack path escapes root directory: {id}"));
    }
    fs::remove_dir_all(&canon_dir)
        .map_err(|e| format!("Failed to delete widget pack '{id}': {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::DeflateEncoder;
    use flate2::Compression;

    fn temp_test_dir(label: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("rw_widget_packs_test_{}_{}", label, Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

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
            central.extend_from_slice(&20u16.to_le_bytes());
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
            central.extend_from_slice(&0u32.to_le_bytes());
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
    fn checks_supported_extensions() {
        assert!(is_widget_pack_archive_ext(Path::new("mond.rmskin")));
        assert!(is_widget_pack_archive_ext(Path::new("MOND.RMSKIN")));
        assert!(is_widget_pack_archive_ext(Path::new("zebar-pack.zip")));
        assert!(is_widget_pack_archive_ext(Path::new("BUNDLE.ZIP")));
        assert!(!is_widget_pack_archive_ext(Path::new("icons.rar")));
        assert!(!is_widget_pack_archive_ext(Path::new("icons.7z")));
        assert!(!is_widget_pack_archive_ext(Path::new("video.mp4")));
        assert!(!is_widget_pack_archive_ext(Path::new("noext")));
    }

    #[test]
    fn widget_pack_kind_serde_and_labels() {
        for (kind, expected_json) in [
            (WidgetPackKind::RmSkin, "\"rm_skin\""),
            (WidgetPackKind::ZebarZpack, "\"zebar_zpack\""),
            (WidgetPackKind::HtmlBundle, "\"html_bundle\""),
        ] {
            let json = serde_json::to_string(&kind).unwrap();
            assert_eq!(json, expected_json);
            let back: WidgetPackKind = serde_json::from_str(&json).unwrap();
            assert_eq!(back, kind);
            assert!(!kind.label().is_empty());
        }
    }

    #[test]
    fn imports_rmskin_with_footer_and_collects_skins() {
        let temp = temp_test_dir("rmskin");
        let store = temp.join("store");
        let archive = temp.join("mond_v1.rmskin");

        let mut bytes = build_test_zip(&[
            (
                "RMSKIN.ini",
                b"[rmskin]\r\nName=Mond Clock\r\nAuthor=ApexXx\r\n",
                false,
            ),
            ("Skins/Mond/Clock/Clock.ini", b"[Rainmeter]\r\n", true),
            ("Skins/Mond/Weather/Weather.ini", b"[Rainmeter]\r\n", true),
            ("Skins/Mond/@Resources/note.txt", b"hello", false),
        ]);
        // Append Rainmeter RMSKIN 16-byte footer after EOCD
        bytes.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        bytes.push(0);
        bytes.extend_from_slice(b"RMSKIN\0");
        fs::write(&archive, bytes).unwrap();

        let pack = import_widget_pack_archive_in_dir(
            &store,
            &archive,
            None,
            Some("https://example.com/mond.rmskin"),
        )
        .unwrap();

        assert_eq!(pack.kind, WidgetPackKind::RmSkin);
        assert_eq!(pack.name, "Mond Clock");
        assert_eq!(
            pack.source_url.as_deref(),
            Some("https://example.com/mond.rmskin")
        );
        assert_eq!(pack.files_count, 4);
        assert!(pack.size_bytes > 0);
        assert_eq!(
            pack.skins,
            vec![
                "Skins/Mond/Clock/Clock.ini".to_string(),
                "Skins/Mond/Weather/Weather.ini".to_string(),
            ]
        );
        assert_eq!(pack.entry_file, Some(pack.root_dir.join("RMSKIN.ini")));
        assert!(pack.root_dir.join("pack_meta.json").is_file());
        assert!(pack.root_dir.join("Skins/Mond/Clock/Clock.ini").is_file());

        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn imports_zebar_zpack_and_strips_github_single_root() {
        let temp = temp_test_dir("zebar");
        let store = temp.join("store");
        let archive = temp.join("my-zebar-main.zip");

        let bytes = build_test_zip(&[
            (
                "my-zebar-main/zpack.json",
                br#"{"name":"Glaze Bar","widgets":[{"name":"top","htmlPath":"index.html"}]}"#,
                true,
            ),
            (
                "my-zebar-main/index.html",
                b"<!doctype html><html><body>bar</body></html>",
                true,
            ),
            ("my-zebar-main/style.css", b"body { margin: 0; }", false),
        ]);
        fs::write(&archive, bytes).unwrap();

        let pack = import_widget_pack_archive_in_dir(&store, &archive, None, None).unwrap();

        assert_eq!(pack.kind, WidgetPackKind::ZebarZpack);
        assert_eq!(pack.name, "Glaze Bar");
        assert_eq!(pack.files_count, 3);
        assert_eq!(pack.entry_file, Some(pack.root_dir.join("index.html")));
        assert!(pack.root_dir.join("zpack.json").is_file());
        assert!(pack.root_dir.join("index.html").is_file());
        assert!(pack.root_dir.join("style.css").is_file());
        assert!(!pack.root_dir.join("my-zebar-main").exists());

        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn imports_plain_html_bundle() {
        let temp = temp_test_dir("html");
        let store = temp.join("store");
        let archive = temp.join("clock-widget.zip");

        let bytes = build_test_zip(&[
            (
                "index.html",
                b"<!doctype html><html><script src='app.js'></script></html>",
                true,
            ),
            ("app.js", b"console.log('tick');", true),
        ]);
        fs::write(&archive, bytes).unwrap();

        let pack = import_widget_pack_archive_in_dir(&store, &archive, Some("Custom Clock"), None)
            .unwrap();

        assert_eq!(pack.kind, WidgetPackKind::HtmlBundle);
        assert_eq!(pack.name, "Custom Clock");
        assert_eq!(pack.files_count, 2);
        assert_eq!(pack.entry_file, Some(pack.root_dir.join("index.html")));
        assert_eq!(
            fs::read_to_string(pack.root_dir.join("app.js")).unwrap(),
            "console.log('tick');"
        );

        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn imports_zip_with_embedded_rmskin() {
        let temp = temp_test_dir("embedded_rmskin");
        let store = temp.join("store");
        let archive = temp.join("release.zip");

        let inner_rmskin = build_test_zip(&[
            ("RMSKIN.ini", b"[rmskin]\nName=Inner Skin\n", false),
            ("Skins/Inner/Bar.ini", b"[Rainmeter]\n", true),
        ]);
        let outer_zip = build_test_zip(&[
            ("repo-v1/README.md", b"# Release", false),
            ("repo-v1/InnerSkin.rmskin", &inner_rmskin, false),
        ]);
        fs::write(&archive, outer_zip).unwrap();

        let pack = import_widget_pack_archive_in_dir(&store, &archive, None, None).unwrap();

        assert_eq!(pack.kind, WidgetPackKind::RmSkin);
        assert_eq!(pack.name, "Inner Skin");
        assert_eq!(pack.skins, vec!["rmskin/Skins/Inner/Bar.ini".to_string()]);
        assert_eq!(
            pack.entry_file,
            Some(pack.root_dir.join("rmskin/RMSKIN.ini"))
        );
        assert!(pack.root_dir.join("InnerSkin.rmskin").is_file());

        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn rejects_zip_slip_paths() {
        let temp = temp_test_dir("zipslip");
        let store = temp.join("store");

        for bad_path in [
            "../evil.ini",
            "sub/../../escape.ini",
            "/etc/passwd",
            "C:/Windows/evil.ini",
            "C:\\Windows\\evil.ini",
            "foo:bar.ini",
            "dir/..\\evil.ini",
        ] {
            let archive = temp.join("bad.zip");
            let bytes = build_test_zip(&[(bad_path, b"pwn", false)]);
            fs::write(&archive, bytes).unwrap();
            let err = import_widget_pack_archive_in_dir(&store, &archive, None, None);
            assert!(
                err.is_err(),
                "Expected zip-slip rejection for path: {bad_path}"
            );
        }

        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn rejects_excessive_entries_and_bytes() {
        let temp = temp_test_dir("limits");
        let archive_many = temp.join("many.zip");
        let names: Vec<String> = (0..(MAX_ENTRIES + 1))
            .map(|i| format!("f{i}.txt"))
            .collect();
        let entries: Vec<(&str, &[u8], bool)> = names
            .iter()
            .map(|n| (n.as_str(), b"x".as_slice(), false))
            .collect();
        fs::write(&archive_many, build_test_zip(&entries)).unwrap();

        let err = extract_zip_safe(
            &archive_many,
            &temp.join("out1"),
            MAX_ENTRIES,
            MAX_TOTAL_BYTES,
            false,
        );
        assert!(err.is_err());

        // Deflate bomb test with tight max_total_bytes cap
        let archive_big = temp.join("big.zip");
        let payload = vec![b'A'; 4096];
        fs::write(
            &archive_big,
            build_test_zip(&[("index.html", &payload, true)]),
        )
        .unwrap();
        let err = extract_zip_safe(&archive_big, &temp.join("out2"), MAX_ENTRIES, 512, false);
        assert!(err.is_err());

        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn list_and_delete_roundtrip_and_validates_id() {
        let temp = temp_test_dir("roundtrip");
        let store = temp.join("store");

        let zip_a = temp.join("alpha.zip");
        fs::write(
            &zip_a,
            build_test_zip(&[("index.html", b"<h1>A</h1>", false)]),
        )
        .unwrap();
        let zip_b = temp.join("beta.rmskin");
        fs::write(
            &zip_b,
            build_test_zip(&[
                ("RMSKIN.ini", b"[rmskin]\nName=Beta\n", false),
                ("Skins/Beta/Main.ini", b"[Rainmeter]\n", false),
            ]),
        )
        .unwrap();

        let pack_a = import_widget_pack_archive_in_dir(&store, &zip_a, None, None).unwrap();
        let pack_b = import_widget_pack_archive_in_dir(&store, &zip_b, None, None).unwrap();

        let listed = list_imported_widget_packs_in_dir(&store);
        assert_eq!(listed.len(), 2);
        assert!(listed.iter().any(|p| p.id == pack_a.id));
        assert!(listed.iter().any(|p| p.id == pack_b.id));

        for bad_id in ["", "..", "../x", "a/b", "a\\b", "C:foo", ".staging_123"] {
            assert!(
                delete_imported_widget_pack_in_dir(&store, bad_id).is_err(),
                "Expected rejection for bad id: {bad_id}"
            );
        }
        assert!(delete_imported_widget_pack_in_dir(&store, "nonexistent-id").is_err());

        delete_imported_widget_pack_in_dir(&store, &pack_a.id).unwrap();
        assert!(!pack_a.root_dir.exists());

        let after = list_imported_widget_packs_in_dir(&store);
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].id, pack_b.id);

        let _ = fs::remove_dir_all(&temp);
    }
}
