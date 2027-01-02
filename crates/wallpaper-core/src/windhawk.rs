//! Official Windhawk mod catalog client & metadata parser (`mods.windhawk.net/catalog.json`).
//!
//! Fetches and caches metadata on demand only (zero background RAM/CPU when unused).
//! Does NOT execute or inject any code—actual installation is delegated to the
//! official Windhawk CLI (`windhawk-cli.exe`).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

pub const WINDHAWK_CATALOG_URL: &str = "https://mods.windhawk.net/catalog.json";
pub const WINDHAWK_MODS_RAW_BASE: &str =
    "https://raw.githubusercontent.com/ramensoftware/windhawk-mods/main/mods";
pub const WINDHAWK_HOME_URL: &str = "https://windhawk.net/";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WindhawkSort {
    /// Same default ranking as windhawk.net (`defaultSorting` = downloads × rating).
    #[default]
    WindhawkRank,
    /// Pure download/user count descending.
    Downloads,
    /// Star rating descending (tie-broken by vote count, then downloads).
    TopRated,
    Trending,
    Recent,
    Name,
}

impl WindhawkSort {
    pub const ALL: [Self; 6] = [
        Self::WindhawkRank,
        Self::Downloads,
        Self::TopRated,
        Self::Trending,
        Self::Recent,
        Self::Name,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::WindhawkRank => "Windhawk Rank (Downloads × ★)",
            Self::Downloads => "Most Downloaded",
            Self::TopRated => "Top Rated (★)",
            Self::Trending => "Trending",
            Self::Recent => "Recently Updated",
            Self::Name => "Name (A–Z)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WindhawkCategory {
    #[default]
    All,
    Taskbar,
    StartMenu,
    Explorer,
    Visual,
    Window,
    Other,
}

impl WindhawkCategory {
    pub const ALL: [Self; 7] = [
        Self::All,
        Self::Taskbar,
        Self::StartMenu,
        Self::Explorer,
        Self::Visual,
        Self::Window,
        Self::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Taskbar => "Taskbar",
            Self::StartMenu => "Start Menu",
            Self::Explorer => "Explorer",
            Self::Visual => "Visual / Blur",
            Self::Window => "Windows",
            Self::Other => "Other",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindhawkMod {
    pub id: String,
    pub name: String,
    pub author: String,
    pub version: String,
    pub description: String,
    pub github: Option<String>,
    pub include: Vec<String>,
    pub architecture: Vec<String>,
    pub users: u64,
    pub rating: Option<f32>,
    pub rating_users: u64,
    pub default_sorting: i64,
    pub trending_sorting: f64,
    pub updated_ms: u64,
}

#[derive(Debug, Deserialize)]
struct RawCatalog {
    #[serde(default)]
    mods: HashMap<String, RawCatalogEntry>,
}

#[derive(Debug, Deserialize)]
struct RawCatalogEntry {
    #[serde(default)]
    details: RawModDetails,
    #[serde(default)]
    metadata: RawModMetadata,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawModDetails {
    #[serde(default)]
    default_sorting: i64,
    #[serde(default)]
    trending_sorting: f64,
    #[serde(default)]
    updated: u64,
    #[serde(default)]
    users: u64,
    #[serde(default)]
    rating: Option<f32>,
    #[serde(default)]
    rating_users: u64,
}

#[derive(Debug, Default, Deserialize)]
struct RawModMetadata {
    #[serde(default)]
    name: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    github: Option<String>,
    #[serde(default)]
    include: Vec<String>,
    #[serde(default)]
    architecture: Vec<String>,
}

/// Validates a Windhawk mod ID (`[a-z0-9-]+`, non-empty, <= 96 chars) to prevent
/// command-line or path injection.
pub fn is_valid_mod_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 96
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Public mod page URL on `windhawk.net`.
pub fn mod_page_url(id: &str) -> String {
    format!("https://windhawk.net/mods/{id}")
}

/// Official raw `.wh.cpp` source URL in `ramensoftware/windhawk-mods`.
pub fn mod_source_url(id: &str) -> String {
    format!("{WINDHAWK_MODS_RAW_BASE}/{id}.wh.cpp")
}

/// Classifies a mod into a UI filter category based on its metadata.
pub fn categorize_mod(m: &WindhawkMod) -> WindhawkCategory {
    let hay = format!(
        "{} {} {} {}",
        m.id,
        m.name,
        m.description,
        m.include.join(" ")
    )
    .to_ascii_lowercase();
    if hay.contains("taskbar") || hay.contains("tray") || hay.contains("clock") {
        WindhawkCategory::Taskbar
    } else if hay.contains("start menu")
        || hay.contains("startmenu")
        || hay.contains("notification")
        || hay.contains("action center")
        || hay.contains("control center")
    {
        WindhawkCategory::StartMenu
    } else if hay.contains("blur")
        || hay.contains("acrylic")
        || hay.contains("mica")
        || hay.contains("translucen")
        || hay.contains("transparen")
        || hay.contains("accent")
        || hay.contains("dark mode")
        || hay.contains("theme")
        || hay.contains("rounded")
    {
        WindhawkCategory::Visual
    } else if hay.contains("explorer")
        || hay.contains("file ")
        || hay.contains("context menu")
        || hay.contains("ribbon")
    {
        WindhawkCategory::Explorer
    } else if hay.contains("window") || hay.contains("alt+tab") || hay.contains("dwm") {
        WindhawkCategory::Window
    } else {
        WindhawkCategory::Other
    }
}

/// Parses the JSON payload from `https://mods.windhawk.net/catalog.json`.
pub fn parse_catalog_json(raw: &str) -> Result<Vec<WindhawkMod>, String> {
    let parsed: RawCatalog =
        serde_json::from_str(raw).map_err(|e| format!("Invalid Windhawk catalog JSON: {e}"))?;
    let mut mods: Vec<WindhawkMod> = parsed
        .mods
        .into_iter()
        .filter(|(id, _)| is_valid_mod_id(id))
        .map(|(id, entry)| WindhawkMod {
            name: if entry.metadata.name.trim().is_empty() {
                id.clone()
            } else {
                entry.metadata.name.trim().to_string()
            },
            id,
            author: entry.metadata.author.trim().to_string(),
            version: entry.metadata.version.trim().to_string(),
            description: entry.metadata.description.trim().to_string(),
            github: entry.metadata.github.filter(|s| !s.trim().is_empty()),
            include: entry.metadata.include,
            architecture: entry.metadata.architecture,
            users: entry.details.users,
            rating: entry.details.rating,
            rating_users: entry.details.rating_users,
            default_sorting: entry.details.default_sorting,
            trending_sorting: entry.details.trending_sorting,
            updated_ms: entry.details.updated,
        })
        .collect();
    sort_mods(&mut mods, WindhawkSort::WindhawkRank);
    Ok(mods)
}

/// Sorts mods in place according to the selected sort mode.
pub fn sort_mods(mods: &mut [WindhawkMod], sort: WindhawkSort) {
    match sort {
        WindhawkSort::WindhawkRank => {
            mods.sort_by(|a, b| {
                b.default_sorting
                    .cmp(&a.default_sorting)
                    .then_with(|| b.users.cmp(&a.users))
                    .then_with(|| a.name.cmp(&b.name))
            });
        }
        WindhawkSort::Downloads => {
            mods.sort_by(|a, b| b.users.cmp(&a.users).then_with(|| a.name.cmp(&b.name)));
        }
        WindhawkSort::TopRated => {
            mods.sort_by(|a, b| {
                let ra = a.rating.unwrap_or(0.0);
                let rb = b.rating.unwrap_or(0.0);
                rb.partial_cmp(&ra)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| b.rating_users.cmp(&a.rating_users))
                    .then_with(|| b.users.cmp(&a.users))
            });
        }
        WindhawkSort::Trending => {
            mods.sort_by(|a, b| {
                b.trending_sorting
                    .partial_cmp(&a.trending_sorting)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| b.users.cmp(&a.users))
            });
        }
        WindhawkSort::Recent => {
            mods.sort_by(|a, b| {
                b.updated_ms
                    .cmp(&a.updated_ms)
                    .then_with(|| a.name.cmp(&b.name))
            });
        }
        WindhawkSort::Name => {
            mods.sort_by_key(|a| a.name.to_ascii_lowercase());
        }
    }
}

/// Parsed README block from a mod's `// ==WindhawkModReadme==` section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModReadmeBlock {
    Heading { level: u8, text: String },
    Paragraph(String),
    Bullet(String),
    Image { alt: String, url: String },
    Code(String),
}

/// Structured README preview content for a Windhawk mod.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModReadme {
    pub blocks: Vec<ModReadmeBlock>,
    /// Deduplicated `https://` preview image URLs found in the README.
    pub image_urls: Vec<String>,
}

/// Extracts the raw markdown inside `// ==WindhawkModReadme== /* ... */ // ==/WindhawkModReadme==`.
pub fn extract_readme_from_source(source: &str) -> Option<String> {
    let start_tag = "// ==WindhawkModReadme==";
    let end_tag = "// ==/WindhawkModReadme==";
    let s = source.find(start_tag)? + start_tag.len();
    let rest = &source[s..];
    let e = rest.find(end_tag)?;
    let mut section = rest[..e].trim();
    if let Some(after) = section.strip_prefix("/*") {
        section = after.trim_start();
    }
    if let Some(before) = section.strip_suffix("*/") {
        section = before.trim_end();
    }
    Some(section.replace("\r\n", "\n"))
}

/// Validates that a remote preview image URL uses HTTPS and has no whitespace/control chars.
pub fn is_safe_https_url(url: &str) -> bool {
    url.starts_with("https://") && url.len() <= 512 && !url.bytes().any(|b| b <= b' ' || b == 0x7F)
}

/// Parses Windhawk README Markdown into lightweight blocks + deduplicated screenshot URLs.
/// Handles multi-line `[![alt](img_url)](link_url)` theme galleries used by Windhawk stylers.
pub fn parse_readme_markdown(md: &str) -> ModReadme {
    let mut blocks = Vec::new();
    let mut image_urls = Vec::new();

    // First extract all inline images `![alt](https://...)` (including multiline alt text)
    // and replace them with a sentinel line so blocks stay clean and ordered.
    let normalized = md.replace("\r\n", "\n");
    let mut rewritten = String::with_capacity(normalized.len());
    let mut idx = 0;
    while idx < normalized.len() {
        let slice = &normalized[idx..];
        if let Some(rel_bang) = slice.find("![") {
            rewritten.push_str(&slice[..rel_bang]);
            let after_bang = &slice[rel_bang + 2..];
            if let Some(close_bracket) = after_bang.find("](") {
                let raw_alt = &after_bang[..close_bracket];
                let after_open = &after_bang[close_bracket + 2..];
                if let Some(close_paren) = after_open.find(')') {
                    let img_url = after_open[..close_paren].trim();
                    let alt = raw_alt
                        .lines()
                        .map(|l| l.trim().trim_end_matches('\\').trim())
                        .filter(|l| !l.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ");
                    let consumed_to = rel_bang + 2 + close_bracket + 2 + close_paren + 1;
                    // Also swallow outer link wrapper `](https://...)` if this came from `[![...](...)](...)`
                    let mut final_advance = consumed_to;
                    if rewritten.ends_with('[') && slice[consumed_to..].starts_with("](") {
                        rewritten.pop();
                        let outer_rest = &slice[consumed_to + 2..];
                        if let Some(end_outer) = outer_rest.find(')') {
                            final_advance = consumed_to + 2 + end_outer + 1;
                        }
                    } else if rewritten.ends_with('[') {
                        // Multiline `[![img](url)\nLabel](link)`
                        let tail = &slice[consumed_to..];
                        if let Some(end_link_idx) = tail.find("](") {
                            let between = &tail[..end_link_idx];
                            if between.len() < 80 {
                                let outer_after = &tail[end_link_idx + 2..];
                                if let Some(end_outer) = outer_after.find(')') {
                                    rewritten.pop();
                                    final_advance = consumed_to + end_link_idx + 2 + end_outer + 1;
                                }
                            }
                        }
                    }
                    if is_safe_https_url(img_url) {
                        if !image_urls.iter().any(|u| u == img_url) {
                            image_urls.push(img_url.to_string());
                        }
                        rewritten.push_str(&format!("\n@@IMG@@{alt}\t{img_url}\n"));
                    } else if !alt.is_empty() {
                        rewritten.push_str(&alt);
                    }
                    idx += final_advance;
                    continue;
                }
            }
            rewritten.push_str("![");
            idx += rel_bang + 2;
        } else {
            rewritten.push_str(slice);
            break;
        }
    }

    let mut in_code = false;
    let mut code_buf: Vec<String> = Vec::new();
    let mut para_buf: Vec<String> = Vec::new();

    let flush_para = |buf: &mut Vec<String>, out: &mut Vec<ModReadmeBlock>| {
        if !buf.is_empty() {
            let joined = clean_inline_md(&buf.join(" "));
            if !joined.trim().is_empty() {
                out.push(ModReadmeBlock::Paragraph(joined));
            }
            buf.clear();
        }
    };

    for raw_line in rewritten.lines() {
        let line = raw_line.trim();
        if line.starts_with("```") {
            flush_para(&mut para_buf, &mut blocks);
            if in_code {
                if !code_buf.is_empty() {
                    blocks.push(ModReadmeBlock::Code(code_buf.join("\n")));
                    code_buf.clear();
                }
                in_code = false;
            } else {
                in_code = true;
            }
            continue;
        }
        if in_code {
            code_buf.push(raw_line.to_string());
            continue;
        }
        if let Some(rest) = line.strip_prefix("@@IMG@@") {
            flush_para(&mut para_buf, &mut blocks);
            if let Some((alt, url)) = rest.split_once('\t') {
                blocks.push(ModReadmeBlock::Image {
                    alt: alt.to_string(),
                    url: url.to_string(),
                });
            }
            continue;
        }
        if line.is_empty() || line == "\\" || line == "---" {
            flush_para(&mut para_buf, &mut blocks);
            continue;
        }
        if let Some(h) = line.strip_prefix("### ") {
            flush_para(&mut para_buf, &mut blocks);
            blocks.push(ModReadmeBlock::Heading {
                level: 3,
                text: clean_inline_md(h),
            });
        } else if let Some(h) = line.strip_prefix("## ") {
            flush_para(&mut para_buf, &mut blocks);
            blocks.push(ModReadmeBlock::Heading {
                level: 2,
                text: clean_inline_md(h),
            });
        } else if let Some(h) = line.strip_prefix("# ") {
            flush_para(&mut para_buf, &mut blocks);
            blocks.push(ModReadmeBlock::Heading {
                level: 1,
                text: clean_inline_md(h),
            });
        } else if let Some(b) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            flush_para(&mut para_buf, &mut blocks);
            let txt = clean_inline_md(b);
            if !txt.is_empty() {
                blocks.push(ModReadmeBlock::Bullet(txt));
            }
        } else {
            // Skip stray HTML comment lines or raw tags like `<br>`
            let stripped = line.replace("<br>", " ").replace("<br/>", " ");
            let trimmed = stripped.trim();
            if !trimmed.is_empty() && !trimmed.starts_with("<!--") {
                para_buf.push(trimmed.to_string());
            }
        }
    }
    flush_para(&mut para_buf, &mut blocks);
    if !code_buf.is_empty() {
        blocks.push(ModReadmeBlock::Code(code_buf.join("\n")));
    }

    ModReadme { blocks, image_urls }
}

fn clean_inline_md(input: &str) -> String {
    // Strip `[label](url)` -> `label`, plus basic `**`/`__` emphasis markers.
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        if let Some(mid) = after.find("](") {
            let label = &after[..mid];
            let url_part = &after[mid + 2..];
            if let Some(close) = url_part.find(')') {
                out.push_str(label);
                rest = &url_part[close + 1..];
                continue;
            }
        }
        out.push('[');
        rest = after;
    }
    out.push_str(rest);
    out.replace("**", "").replace('`', "").trim().to_string()
}

/// Formats a Unix millisecond timestamp as `YYYY-MM-DD` without extra dependencies.
pub fn format_updated_date(updated_ms: u64) -> String {
    if updated_ms == 0 {
        return "—".into();
    }
    let days = (updated_ms / 86_400_000) as i64;
    // Howard Hinnant's civil_from_days algorithm.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}-{d:02}")
}

/// Downloads a mod's `.wh.cpp` source via `curl.exe` and extracts/parses its README preview.
pub fn fetch_mod_readme(mod_id: &str) -> Result<ModReadme, String> {
    if !is_valid_mod_id(mod_id) {
        return Err("Invalid Windhawk mod id".into());
    }
    let url = mod_source_url(mod_id);
    let bytes = curl_fetch_bytes(&url, 15, 2 * 1024 * 1024)?;
    let source = String::from_utf8_lossy(&bytes);
    let md = extract_readme_from_source(&source)
        .unwrap_or_else(|| "No README preview was provided for this mod.".to_string());
    Ok(parse_readme_markdown(&md))
}

/// Downloads a preview image from an `https://` URL (max 2 MB).
pub fn fetch_preview_image_bytes(url: &str) -> Result<Vec<u8>, String> {
    if !is_safe_https_url(url) {
        return Err("Blocked non-HTTPS preview image URL".into());
    }
    curl_fetch_bytes(url, 12, 2 * 1024 * 1024)
}

fn curl_fetch_bytes(url: &str, timeout_secs: u64, max_bytes: usize) -> Result<Vec<u8>, String> {
    let max_str = timeout_secs.to_string();
    let max_sz = max_bytes.to_string();
    #[cfg(windows)]
    let output = {
        use std::os::windows::process::CommandExt;
        std::process::Command::new(crate::system_tool("curl.exe"))
            .args([
                "-fsSL",
                "--max-time",
                &max_str,
                "--max-filesize",
                &max_sz,
                "-H",
                "User-Agent: RustWallpaper/2.1",
                url,
            ])
            .creation_flags(0x0800_0000)
            .output()
            .map_err(|e| format!("Failed to invoke curl.exe: {e}"))?
    };
    #[cfg(not(windows))]
    let output = std::process::Command::new(crate::system_tool("curl"))
        .args([
            "-fsSL",
            "--max-time",
            &max_str,
            "--max-filesize",
            &max_sz,
            url,
        ])
        .output()
        .map_err(|e| format!("Failed to invoke curl: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "Download failed ({}): {}",
            output.status,
            stderr.trim()
        ));
    }
    if output.stdout.len() > max_bytes {
        return Err("Downloaded file exceeded safety size limit.".into());
    }
    Ok(output.stdout)
}

/// Returns `%LOCALAPPDATA%\RustWallpaper\windhawk_catalog.json`.
pub fn catalog_cache_path() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    base.join("RustWallpaper").join("windhawk_catalog.json")
}

/// Loads the cached Windhawk catalog from disk if present.
pub fn load_cached_catalog() -> Option<Vec<WindhawkMod>> {
    let raw = fs::read_to_string(catalog_cache_path()).ok()?;
    parse_catalog_json(&raw).ok()
}

/// Downloads the official catalog JSON using `curl.exe` (zero extra Rust HTTP deps),
/// caches it to `%LOCALAPPDATA%\RustWallpaper\windhawk_catalog.json`, and returns parsed mods.
pub fn fetch_catalog() -> Result<Vec<WindhawkMod>, String> {
    #[cfg(windows)]
    let output = {
        use std::os::windows::process::CommandExt;
        std::process::Command::new(crate::system_tool("curl.exe"))
            .args([
                "-fsSL",
                "--max-time",
                "15",
                "-H",
                "User-Agent: RustWallpaper/2.1",
                WINDHAWK_CATALOG_URL,
            ])
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .output()
            .map_err(|e| format!("Failed to invoke curl.exe: {e}"))?
    };
    #[cfg(not(windows))]
    let output = std::process::Command::new(crate::system_tool("curl"))
        .args(["-fsSL", "--max-time", "15", WINDHAWK_CATALOG_URL])
        .output()
        .map_err(|e| format!("Failed to invoke curl: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "Failed to download Windhawk catalog ({}): {}",
            output.status,
            stderr.trim()
        ));
    }
    let raw = String::from_utf8(output.stdout)
        .map_err(|e| format!("Windhawk catalog is not valid UTF-8: {e}"))?;
    let mods = parse_catalog_json(&raw)?;
    let cache = catalog_cache_path();
    if let Some(parent) = cache.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(&cache, raw.as_bytes());
    Ok(mods)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
        "app": { "version": "1.6" },
        "mods": {
            "windows-11-taskbar-styler": {
                "details": { "users": 250000, "rating": 9.0, "ratingUsers": 300, "defaultSorting": 2250000, "updated": 1750000000000, "trendingSorting": 2.5 },
                "metadata": {
                    "name": "Windows 11 Taskbar Styler",
                    "author": "m417z",
                    "version": "1.3.11",
                    "description": "Customize the Windows 11 taskbar with themes.",
                    "include": ["explorer.exe"],
                    "architecture": ["x86-64"]
                }
            },
            "translucent-windows": {
                "details": { "users": 120000, "rating": 10.0, "ratingUsers": 110, "defaultSorting": 1200000, "updated": 1760000000000, "trendingSorting": 5.0 },
                "metadata": {
                    "name": "Translucent Windows",
                    "author": "Undisputed00x",
                    "version": "1.5",
                    "description": "Enables acrylic/mica blur on Win32 windows.",
                    "include": ["*"]
                }
            },
            "../evil-id": {
                "metadata": { "name": "Bad" }
            }
        }
    }"#;

    #[test]
    fn parses_filters_invalid_ids_and_sorts() {
        let mut mods = parse_catalog_json(SAMPLE).expect("parse catalog");
        assert_eq!(mods.len(), 2);
        assert_eq!(mods[0].id, "windows-11-taskbar-styler");
        assert_eq!(categorize_mod(&mods[0]), WindhawkCategory::Taskbar);
        assert_eq!(categorize_mod(&mods[1]), WindhawkCategory::Visual);

        sort_mods(&mut mods, WindhawkSort::Downloads);
        assert_eq!(mods[0].id, "windows-11-taskbar-styler");

        sort_mods(&mut mods, WindhawkSort::TopRated);
        assert_eq!(mods[0].id, "translucent-windows");

        sort_mods(&mut mods, WindhawkSort::Trending);
        assert_eq!(mods[0].id, "translucent-windows");

        sort_mods(&mut mods, WindhawkSort::Recent);
        assert_eq!(mods[0].id, "translucent-windows");

        sort_mods(&mut mods, WindhawkSort::Name);
        assert_eq!(mods[0].id, "translucent-windows");
    }

    #[test]
    fn extracts_and_parses_mod_readme_with_images() {
        let src = r#"
// ==WindhawkModReadme==
/*
# Taskbar Styler

Customize with **themes**.

## Themes

[![DockLike](https://raw.githubusercontent.com/ramensoftware/demo/dock.png)
\
DockLike](https://github.com/ramensoftware/demo/README.md)

- Fast
- Clean

```json
{"a": 1}
```
*/
// ==/WindhawkModReadme==
"#;
        let md = extract_readme_from_source(src).expect("extract readme");
        let parsed = parse_readme_markdown(&md);
        assert_eq!(parsed.image_urls.len(), 1);
        assert_eq!(
            parsed.image_urls[0],
            "https://raw.githubusercontent.com/ramensoftware/demo/dock.png"
        );
        assert!(matches!(
            parsed.blocks.first(),
            Some(ModReadmeBlock::Heading { level: 1, text }) if text == "Taskbar Styler"
        ));
        assert!(parsed
            .blocks
            .iter()
            .any(|b| matches!(b, ModReadmeBlock::Image { alt, .. } if alt == "DockLike")));
        assert!(parsed
            .blocks
            .iter()
            .any(|b| matches!(b, ModReadmeBlock::Bullet(t) if t == "Fast")));
    }

    #[test]
    fn formats_updated_dates_correctly() {
        assert_eq!(format_updated_date(0), "—");
        assert_eq!(format_updated_date(1_765_238_400_000), "2025-12-09");
    }

    #[test]
    fn validates_mod_ids_strictly() {
        assert!(is_valid_mod_id("windows-11-taskbar-styler"));
        assert!(is_valid_mod_id("mod123"));
        assert!(!is_valid_mod_id(""));
        assert!(!is_valid_mod_id("../bad"));
        assert!(!is_valid_mod_id("Mod_Upper"));
        assert!(!is_valid_mod_id("foo;whoami"));
    }
}
