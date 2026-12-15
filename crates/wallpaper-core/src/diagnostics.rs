//! Sanitized diagnostics bundle exporter for bug reports and support logs.

use crate::wallpaper_pack::StreamingZipWriter;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const MAX_LOG_TAIL_BYTES: u64 = 2 * 1024 * 1024;

/// Structured diagnostics summary bundled alongside sanitized application logs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticsReport {
    #[serde(default)]
    pub generated_at_utc: String,
    #[serde(default)]
    pub app_version: String,
    #[serde(default)]
    pub os_info: String,
    #[serde(default)]
    pub profile: String,
    #[serde(default)]
    pub monitors: Vec<String>,
    #[serde(default)]
    pub active_wallpapers: Vec<String>,
    #[serde(default)]
    pub recent_errors: Vec<String>,
    #[serde(default)]
    pub extra: BTreeMap<String, String>,
}

impl DiagnosticsReport {
    fn sanitized(&self) -> Self {
        Self {
            generated_at_utc: sanitize_diagnostic_text(&self.generated_at_utc),
            app_version: sanitize_diagnostic_text(&self.app_version),
            os_info: sanitize_diagnostic_text(&self.os_info),
            profile: sanitize_diagnostic_text(&self.profile),
            monitors: self
                .monitors
                .iter()
                .map(|s| sanitize_diagnostic_text(s))
                .collect(),
            active_wallpapers: self
                .active_wallpapers
                .iter()
                .map(|s| sanitize_diagnostic_text(s))
                .collect(),
            recent_errors: self
                .recent_errors
                .iter()
                .map(|s| sanitize_diagnostic_text(s))
                .collect(),
            extra: self
                .extra
                .iter()
                .map(|(k, v)| {
                    let lower_k = k.to_ascii_lowercase();
                    let val = if lower_k.contains("token")
                        || lower_k.contains("secret")
                        || lower_k.contains("auth")
                        || lower_k.contains("pairing")
                        || lower_k.contains("api_key")
                        || lower_k.contains("password")
                    {
                        "<REDACTED>".to_string()
                    } else {
                        sanitize_diagnostic_text(v)
                    };
                    (sanitize_diagnostic_text(k), val)
                })
                .collect(),
        }
    }
}

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+' | b'/' | b'=' | b'~')
}

fn redact_windows_user_paths(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;

    while i < bytes.len() {
        // Match `<Drive>:\Users\<name>` or `<Drive>:/Users/<name>` (case-insensitive)
        if i + 9 <= bytes.len()
            && bytes[i].is_ascii_alphabetic()
            && bytes[i + 1] == b':'
            && (bytes[i + 2] == b'\\' || bytes[i + 2] == b'/')
            && bytes[i + 3..i + 8].eq_ignore_ascii_case(b"users")
            && (bytes[i + 8] == b'\\' || bytes[i + 8] == b'/')
        {
            out.push_str(&input[i..i + 9]);
            let mut j = i + 9;
            while j < bytes.len()
                && !matches!(
                    bytes[j],
                    b'\\'
                        | b'/'
                        | b' '
                        | b'\t'
                        | b'\r'
                        | b'\n'
                        | b'"'
                        | b'\''
                        | b','
                        | b';'
                        | b')'
                        | b']'
                )
            {
                j += 1;
            }
            if j > i + 9 {
                out.push_str("<REDACTED_USER>");
                i = j;
                continue;
            }
            i += 9;
            continue;
        }

        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_auth_headers(input: &str) -> String {
    const HEADERS: &[&str] = &[
        "authorization:",
        "proxy-authorization:",
        "x-auth-token:",
        "x-api-key:",
        "cookie:",
        "set-cookie:",
    ];

    let mut out = String::with_capacity(input.len());
    for (idx, line) in input.split('\n').enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let lower = line.to_ascii_lowercase();
        let mut matched = false;
        for &hdr in HEADERS {
            if let Some(pos) = lower.find(hdr) {
                let prefix_end = pos + hdr.len();
                out.push_str(&line[..prefix_end]);
                out.push_str(" <REDACTED>");
                if line.ends_with('\r') {
                    out.push('\r');
                }
                matched = true;
                break;
            }
        }
        if !matched {
            out.push_str(line);
        }
    }
    out
}

fn redact_bearer_tokens(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;

    while i < bytes.len() {
        if i + 7 <= bytes.len()
            && bytes[i..i + 6].eq_ignore_ascii_case(b"bearer")
            && (bytes[i + 6] == b' ' || bytes[i + 6] == b'\t')
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
        {
            let mut j = i + 6;
            while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
                j += 1;
            }
            let tok_start = j;
            while j < bytes.len() && is_token_char(bytes[j]) {
                j += 1;
            }
            if j > tok_start {
                out.push_str(&input[i..tok_start]);
                out.push_str("<REDACTED>");
                i = j;
                continue;
            }
        }

        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_key_value_secrets(input: &str) -> String {
    const KEYS: &[&str] = &[
        "pairing_code",
        "pairing-code",
        "pairing code",
        "pair_code",
        "pair-code",
        "auth_token",
        "access_token",
        "api_key",
    ];

    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;

    while i < bytes.len() {
        let mut matched_key_len = None;
        if i == 0 || !bytes[i - 1].is_ascii_alphanumeric() {
            for &key in KEYS {
                let klen = key.len();
                if i + klen <= bytes.len()
                    && bytes[i..i + klen].eq_ignore_ascii_case(key.as_bytes())
                {
                    matched_key_len = Some(klen);
                    break;
                }
            }
        }

        if let Some(klen) = matched_key_len {
            let mut j = i + klen;
            // Optional closing quote for JSON keys like `"pairing_code": "123456"`
            if j < bytes.len() && (bytes[j] == b'"' || bytes[j] == b'\'') {
                j += 1;
            }
            while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
                j += 1;
            }
            if j < bytes.len() && (bytes[j] == b'=' || bytes[j] == b':') {
                j += 1;
                while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
                    j += 1;
                }
                let quote = if j < bytes.len() && (bytes[j] == b'"' || bytes[j] == b'\'') {
                    let q = bytes[j];
                    j += 1;
                    Some(q)
                } else {
                    None
                };
                let val_start = j;
                while j < bytes.len() {
                    let b = bytes[j];
                    if let Some(q) = quote {
                        if b == q || b == b'\n' || b == b'\r' {
                            break;
                        }
                    } else if !is_token_char(b) {
                        break;
                    }
                    j += 1;
                }
                if j > val_start {
                    out.push_str(&input[i..val_start]);
                    out.push_str("<REDACTED>");
                    if let Some(q) = quote {
                        if j < bytes.len() && bytes[j] == q {
                            out.push(q as char);
                            j += 1;
                        }
                    }
                    i = j;
                    continue;
                }
            }
        }

        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Redacts local Windows usernames, bearer tokens, auth headers, and pairing codes from diagnostic text.
pub fn sanitize_diagnostic_text(raw: &str) -> String {
    let s1 = redact_windows_user_paths(raw);
    let s2 = redact_auth_headers(&s1);
    let s3 = redact_bearer_tokens(&s2);
    redact_key_value_secrets(&s3)
}

fn read_sanitized_log_tail(path: &Path) -> Result<String, String> {
    let mut file = File::open(path)
        .map_err(|e| format!("Failed to open log file '{}': {e}", path.display()))?;
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    if len > MAX_LOG_TAIL_BYTES {
        file.seek(SeekFrom::Start(len - MAX_LOG_TAIL_BYTES))
            .map_err(|e| e.to_string())?;
    }
    let mut buf = Vec::new();
    file.read_to_end(&mut buf).map_err(|e| e.to_string())?;
    let raw = String::from_utf8_lossy(&buf);
    Ok(sanitize_diagnostic_text(&raw))
}

/// Exports a compressed `.zip` diagnostics bundle containing `diagnostics_report.json` and sanitized copies of `log_files`.
pub fn export_diagnostics_bundle(
    dest_zip: &Path,
    report: &DiagnosticsReport,
    log_files: &[PathBuf],
) -> Result<u64, String> {
    if let Some(parent) = dest_zip.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create diagnostics export folder: {e}"))?;
    }

    let mut writer = StreamingZipWriter::create(dest_zip)?;

    let sanitized_report = report.sanitized();
    let report_json = serde_json::to_vec_pretty(&sanitized_report)
        .map_err(|e| format!("Failed to serialize diagnostics report: {e}"))?;
    writer.write_deflated_entry("diagnostics_report.json", report_json.as_slice())?;

    let mut used_names: BTreeMap<String, usize> = BTreeMap::new();
    for path in log_files {
        if !path.is_file() {
            continue;
        }
        let base_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("app.log")
            .to_string();
        let count = used_names.entry(base_name.clone()).or_insert(0);
        *count += 1;
        let entry_name = if *count == 1 {
            format!("logs/{base_name}")
        } else {
            format!("logs/{count}_{base_name}")
        };

        let sanitized_log = read_sanitized_log_tail(path)?;
        writer.write_deflated_entry(&entry_name, sanitized_log.as_bytes())?;
    }

    writer.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::read::DeflateDecoder;

    fn read_zip_entries_for_test(zip_path: &Path) -> BTreeMap<String, Vec<u8>> {
        let mut file = File::open(zip_path).unwrap();
        let len = file.metadata().unwrap().len();
        let tail_len = len.min(65_536) as usize;
        let mut tail = vec![0u8; tail_len];
        file.seek(SeekFrom::Start(len - tail_len as u64)).unwrap();
        file.read_exact(&mut tail).unwrap();

        let eocd = tail
            .windows(4)
            .rposition(|w| w == [0x50, 0x4b, 0x05, 0x06])
            .unwrap();
        let cd_size = u32::from_le_bytes(tail[eocd + 12..eocd + 16].try_into().unwrap()) as usize;
        let cd_offset = u32::from_le_bytes(tail[eocd + 16..eocd + 20].try_into().unwrap()) as u64;

        let mut cd = vec![0u8; cd_size];
        file.seek(SeekFrom::Start(cd_offset)).unwrap();
        file.read_exact(&mut cd).unwrap();

        let mut out = BTreeMap::new();
        let mut pos = 0usize;
        while pos + 46 <= cd.len() {
            if cd[pos..pos + 4] != [0x50, 0x4b, 0x01, 0x02] {
                break;
            }
            let method = u16::from_le_bytes(cd[pos + 10..pos + 12].try_into().unwrap());
            let comp_size = u32::from_le_bytes(cd[pos + 20..pos + 24].try_into().unwrap()) as usize;
            let name_len = u16::from_le_bytes(cd[pos + 28..pos + 30].try_into().unwrap()) as usize;
            let extra_len = u16::from_le_bytes(cd[pos + 30..pos + 32].try_into().unwrap()) as usize;
            let comment_len =
                u16::from_le_bytes(cd[pos + 32..pos + 34].try_into().unwrap()) as usize;
            let local_off = u32::from_le_bytes(cd[pos + 42..pos + 46].try_into().unwrap()) as u64;
            let name = String::from_utf8_lossy(&cd[pos + 46..pos + 46 + name_len]).to_string();

            let mut lh = [0u8; 30];
            file.seek(SeekFrom::Start(local_off)).unwrap();
            file.read_exact(&mut lh).unwrap();
            let lh_name_len = u16::from_le_bytes(lh[26..28].try_into().unwrap()) as u64;
            let lh_extra_len = u16::from_le_bytes(lh[28..30].try_into().unwrap()) as u64;
            file.seek(SeekFrom::Start(local_off + 30 + lh_name_len + lh_extra_len))
                .unwrap();
            let mut raw = vec![0u8; comp_size];
            file.read_exact(&mut raw).unwrap();

            let data = if method == 8 {
                let mut dec = DeflateDecoder::new(&raw[..]);
                let mut inflated = Vec::new();
                dec.read_to_end(&mut inflated).unwrap();
                inflated
            } else {
                raw
            };
            out.insert(name, data);
            pos += 46 + name_len + extra_len + comment_len;
        }
        out
    }

    #[test]
    fn sanitizes_usernames_tokens_headers_and_pairing_codes() {
        let raw = concat!(
            "Loaded C:\\Users\\AliceSmith\\Videos\\cyber.mp4 and d:/users/Bob/scene.pkg\n",
            "Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.secret\n",
            "X-Api-Key: super-secret-key-999\n",
            "Mobile remote connected with Bearer tok_abc123.xyz\n",
            "Generated pairing_code=849201 and {\"pairing_code\": \"777-888\"}\n",
            "Normal telemetry: 60fps 1920x1080\n"
        );

        let clean = sanitize_diagnostic_text(raw);
        assert!(!clean.contains("AliceSmith"), "leaked username: {clean}");
        assert!(
            !clean.contains("Bob"),
            "leaked forward-slash username: {clean}"
        );
        assert!(
            !clean.contains("eyJhbGciOiJIUzI1NiJ9"),
            "leaked auth header: {clean}"
        );
        assert!(
            !clean.contains("super-secret-key-999"),
            "leaked api key: {clean}"
        );
        assert!(
            !clean.contains("tok_abc123"),
            "leaked bearer token: {clean}"
        );
        assert!(!clean.contains("849201"), "leaked pairing code: {clean}");
        assert!(
            !clean.contains("777-888"),
            "leaked json pairing code: {clean}"
        );
        assert!(clean.contains(r"C:\Users\<REDACTED_USER>\Videos\cyber.mp4"));
        assert!(clean.contains("Normal telemetry: 60fps 1920x1080"));
    }

    #[test]
    fn exports_sanitized_compressed_diagnostics_zip() {
        let root = std::env::temp_dir().join(format!("rw_diag_test_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();

        let log_path = root.join("daemon.log");
        fs::write(
            &log_path,
            "INFO started C:\\Users\\SecretUser\\AppData\\Local\\rw.db\nAuthorization: Bearer my-jwt-token\npairing_code=112233\n",
        )
        .unwrap();

        let report = DiagnosticsReport {
            generated_at_utc: "2026-01-01T00:00:00Z".into(),
            app_version: "0.9.0".into(),
            os_info: "Windows 11".into(),
            profile: "Balanced".into(),
            monitors: vec!["DISPLAY1 2560x1440".into()],
            active_wallpapers: vec![r"C:\Users\SecretUser\Videos\clip.mp4".into()],
            recent_errors: vec!["Failed with Bearer secret_xyz".into()],
            extra: BTreeMap::from([("pairing_code".into(), "pairing_code=998877".into())]),
        };

        let dest_zip = root.join("diagnostics.zip");
        let bytes = export_diagnostics_bundle(&dest_zip, &report, &[log_path]).unwrap();
        assert!(bytes > 0);
        assert!(dest_zip.is_file());

        let entries = read_zip_entries_for_test(&dest_zip);
        assert!(entries.contains_key("diagnostics_report.json"));
        assert!(entries.contains_key("logs/daemon.log"));

        let report_str = String::from_utf8(entries["diagnostics_report.json"].clone()).unwrap();
        assert!(!report_str.contains("SecretUser"));
        assert!(!report_str.contains("secret_xyz"));
        assert!(!report_str.contains("998877"));
        let parsed: DiagnosticsReport = serde_json::from_str(&report_str).unwrap();
        assert_eq!(parsed.app_version, "0.9.0");

        let log_str = String::from_utf8(entries["logs/daemon.log"].clone()).unwrap();
        assert!(!log_str.contains("SecretUser"));
        assert!(!log_str.contains("my-jwt-token"));
        assert!(!log_str.contains("112233"));
        assert!(log_str.contains("<REDACTED_USER>"));

        let _ = fs::remove_dir_all(&root);
    }
}
