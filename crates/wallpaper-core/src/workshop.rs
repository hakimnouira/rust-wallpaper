//! Steam Workshop and Wallpaper Engine local content scanner.
//!
//! Scans local Steam libraries for subscribed and created Wallpaper Engine items,
//! parsing their `project.json` descriptors and identifying video wallpapers
//! compatible with the native MPV engine.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

/// App ID for Wallpaper Engine on Steam.
pub const WALLPAPER_ENGINE_APP_ID: u32 = 431960;

/// Status of Steam and Wallpaper Engine detection on the local system.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteamEngineStatus {
    /// Whether Steam installation was found in the registry or default directories.
    pub steam_installed: bool,
    /// Detected path to the primary Steam installation directory.
    pub steam_path: Option<PathBuf>,
    /// Whether Wallpaper Engine is detected in any Steam library folder.
    pub wallpaper_engine_installed: bool,
    /// Path to the Wallpaper Engine installation directory if found.
    pub wallpaper_engine_dir: Option<PathBuf>,
    /// Path to the Steam Workshop items content folder if found.
    pub workshop_dir: Option<PathBuf>,
}

/// Detects Steam and Wallpaper Engine installation status across local drives.
pub fn detect_steam_and_wallpaper_engine() -> SteamEngineStatus {
    let steam_installs = find_steam_installations();
    let steam_installed = !steam_installs.is_empty();
    let steam_path = steam_installs.first().cloned();

    let mut we_installed = false;
    let mut we_dir = None;
    let mut ws_dir = None;

    for steam_dir in &steam_installs {
        for lib in find_steam_library_folders(steam_dir) {
            let we_candidate = lib
                .join("steamapps")
                .join("common")
                .join("wallpaper_engine");
            if we_candidate.is_dir() {
                we_installed = true;
                if we_dir.is_none() {
                    we_dir = Some(we_candidate);
                }
            }
            let ws_candidate = lib
                .join("steamapps")
                .join("workshop")
                .join("content")
                .join(WALLPAPER_ENGINE_APP_ID.to_string());
            if ws_candidate.is_dir() && ws_dir.is_none() {
                ws_dir = Some(ws_candidate);
            }
        }
    }

    SteamEngineStatus {
        steam_installed,
        steam_path,
        wallpaper_engine_installed: we_installed,
        wallpaper_engine_dir: we_dir,
        workshop_dir: ws_dir,
    }
}

/// Represents a locally detected Steam Workshop or Wallpaper Engine item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkshopItem {
    /// Unique item ID (folder name or Steam Workshop publication ID).
    pub id: String,
    /// Human-readable title from `project.json`.
    pub title: String,
    /// Description from `project.json` if available.
    pub description: Option<String>,
    /// Content type specified in `project.json` (e.g., "video", "scene", "web").
    pub item_type: String,
    /// Full path to the main file (e.g., video file or scene file).
    pub file_path: PathBuf,
    /// Full path to the preview thumbnail image/gif if present.
    pub preview_path: Option<PathBuf>,
    /// Whether the file is a standard video format playable directly by MPV.
    pub is_compatible_video: bool,
    /// Content tags if defined in `project.json`.
    pub tags: Vec<String>,
    /// Content rating (e.g., "Everyone").
    pub content_rating: Option<String>,
    /// File size in bytes of the target media file.
    pub file_size_bytes: Option<u64>,
    /// Folder containing the workshop item files.
    pub folder_path: PathBuf,
}

/// Represents an online Wallpaper Engine item listed on the Steam Community Workshop.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteamWorkshopOnlineItem {
    pub id: String,
    pub title: String,
    pub thumbnail_url: String,
    pub steam_url: String,
    pub web_url: String,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub item_type: Option<String>,
}

fn unescape_html_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#x27;", "'")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
}

#[derive(Debug, Deserialize)]
struct PublishedFileDetailsEnvelope {
    response: Option<PublishedFileDetailsResponse>,
}

#[derive(Debug, Deserialize)]
struct PublishedFileDetailsResponse {
    publishedfiledetails: Option<Vec<PublishedFileDetailRaw>>,
}

#[derive(Debug, Deserialize)]
struct PublishedFileDetailRaw {
    publishedfileid: Option<String>,
    result: Option<u32>,
    title: Option<String>,
    preview_url: Option<String>,
    creator: Option<String>,
    tags: Option<Vec<PublishedFileTagRaw>>,
}

#[derive(Debug, Deserialize)]
struct PublishedFileTagRaw {
    tag: Option<String>,
}

#[derive(Debug, Clone)]
struct PublishedFileDetail {
    title: Option<String>,
    thumbnail_url: Option<String>,
    author: Option<String>,
    item_type: Option<String>,
}

fn infer_type_from_tags(tags: &[PublishedFileTagRaw]) -> Option<String> {
    for t in tags {
        if let Some(ref name) = t.tag {
            let lower = name.trim().to_lowercase();
            match lower.as_str() {
                "video" | "scene" | "web" | "application" => return Some(lower),
                _ => {}
            }
        }
    }
    None
}

fn fetch_published_file_details(
    agent: &ureq::Agent,
    ids: &[String],
) -> HashMap<String, PublishedFileDetail> {
    let mut map = HashMap::new();
    if ids.is_empty() {
        return map;
    }

    let capped: Vec<&String> = ids.iter().take(30).collect();
    let mut form_pairs: Vec<(String, String)> = Vec::with_capacity(capped.len() + 1);
    form_pairs.push(("itemcount".to_string(), capped.len().to_string()));
    for (idx, id) in capped.iter().enumerate() {
        form_pairs.push((format!("publishedfileids[{idx}]"), (*id).clone()));
    }

    let form_refs: Vec<(&str, &str)> = form_pairs
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();

    let resp = match agent
        .post("https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/")
        .send_form(&form_refs)
    {
        Ok(r) => r,
        Err(_) => return map,
    };

    let parsed: PublishedFileDetailsEnvelope = match resp.into_json() {
        Ok(p) => p,
        Err(_) => return map,
    };

    let details = parsed
        .response
        .and_then(|r| r.publishedfiledetails)
        .unwrap_or_default();

    for d in details {
        if d.result != Some(1) {
            continue;
        }
        let Some(id) = d.publishedfileid.filter(|s| !s.is_empty()) else {
            continue;
        };
        let title = d
            .title
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());
        let thumbnail_url = d
            .preview_url
            .map(|u| u.trim().to_string())
            .filter(|u| u.starts_with("http"))
            .map(|u| {
                if u.contains('?') {
                    u
                } else {
                    format!("{u}?imw=322&imh=322")
                }
            });
        let item_type = d.tags.as_deref().and_then(infer_type_from_tags);
        let author = d.creator.filter(|c| !c.trim().is_empty());
        map.insert(
            id,
            PublishedFileDetail {
                title,
                thumbnail_url,
                author,
                item_type,
            },
        );
    }

    map
}

fn extract_attr_value(tag_or_slice: &str, attr: &str) -> Option<String> {
    for quote in ['"', '\''] {
        let needle = format!("{attr}={quote}");
        if let Some(pos) = tag_or_slice.find(&needle) {
            let start = pos + needle.len();
            if let Some(end) = tag_or_slice[start..].find(quote) {
                return Some(unescape_html_entities(&tag_or_slice[start..start + end]));
            }
        }
    }
    None
}

fn extract_class_text(slice: &str, class_marker: &str) -> Option<String> {
    let pos = slice.find(class_marker)?;
    let after_class = &slice[pos..];
    let tag_end = after_class.find('>')?;
    let inner = &after_class[tag_end + 1..];
    // Handle nested <a>...</a> (e.g. workshopItemAuthorName: `by <a ...>Author</a>`)
    let raw_text = if let Some(a_pos) = inner.find("<a ") {
        let div_end = inner.find("</div>").unwrap_or(inner.len());
        if a_pos < div_end {
            let after_a = &inner[a_pos..div_end];
            if let Some(a_gt) = after_a.find('>') {
                let text_start = &after_a[a_gt + 1..];
                let text_end = text_start.find('<').unwrap_or(text_start.len());
                text_start[..text_end].trim()
            } else {
                ""
            }
        } else {
            let end = inner.find('<').unwrap_or(inner.len());
            inner[..end].trim()
        }
    } else {
        let end = inner.find('<').unwrap_or(inner.len());
        inner[..end].trim()
    };

    let cleaned = unescape_html_entities(raw_text);
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Parses Steam Community Workshop browse HTML (both classic `workshopItem` layout
/// and modern React/UGC layout) into `SteamWorkshopOnlineItem` entries.
pub fn parse_steam_workshop_html(html: &str) -> Vec<SteamWorkshopOnlineItem> {
    let mut items = Vec::new();
    let mut seen_ids = HashSet::new();

    let marker = "sharedfiles/filedetails/?id=";
    let mut search_from = 0;

    while let Some(pos) = html[search_from..].find(marker) {
        let link_start = search_from + pos + marker.len();
        let id_len = html[link_start..]
            .bytes()
            .take_while(|b| b.is_ascii_digit())
            .count();
        let link_end = link_start + id_len;
        let id_part = &html[link_start..link_end];

        if !id_part.is_empty() {
            let id = id_part.to_string();
            let max_end = html.len().min(link_end + 3500);
            let mut block_end = max_end;

            // Stop before the next distinct workshop item block so we never cross into another item
            if let Some(next_item) = html[link_end..max_end].find("class=\"workshopItem\"") {
                block_end = block_end.min(link_end + next_item);
            }
            let mut scan = link_end;
            while let Some(next_marker) = html[scan..block_end].find(marker) {
                let next_id_start = scan + next_marker + marker.len();
                let next_id_len = html[next_id_start..]
                    .bytes()
                    .take_while(|b| b.is_ascii_digit())
                    .count();
                let next_id = &html[next_id_start..next_id_start + next_id_len];
                if !next_id.is_empty() && next_id != id_part {
                    block_end = block_end.min(scan + next_marker);
                    break;
                }
                scan = next_id_start + next_id_len;
            }

            let look_ahead = &html[link_end..block_end];

            // Find preview <img> (prefer workshopItemPreviewImage or ugc/steamusercontent URL)
            let mut best_thumb: Option<String> = None;
            let mut best_alt: Option<String> = None;
            let mut img_search = 0;
            while let Some(img_pos) = look_ahead[img_search..].find("<img ") {
                let tag_start = img_search + img_pos;
                let tag_end = look_ahead[tag_start..]
                    .find('>')
                    .map(|e| tag_start + e + 1)
                    .unwrap_or(look_ahead.len());
                let img_tag = &look_ahead[tag_start..tag_end];

                let src = extract_attr_value(img_tag, "src")
                    .or_else(|| extract_attr_value(img_tag, "data-src"));
                if let Some(src_url) = src.filter(|u| u.starts_with("http")) {
                    let is_preview = img_tag.contains("workshopItemPreviewImage")
                        || src_url.contains("steamusercontent.com")
                        || src_url.contains("/ugc/");
                    if is_preview || best_thumb.is_none() {
                        best_thumb = Some(src_url);
                        if let Some(alt) = extract_attr_value(img_tag, "alt") {
                            if !alt.trim().is_empty() {
                                best_alt = Some(alt.trim().to_string());
                            }
                        }
                        if is_preview {
                            break;
                        }
                    }
                }
                img_search = tag_end;
            }

            if let Some(thumbnail_url) = best_thumb {
                if seen_ids.insert(id.clone()) {
                    let title = extract_class_text(look_ahead, "workshopItemTitle")
                        .or(best_alt)
                        .unwrap_or_else(|| "Wallpaper Engine Workshop Item".to_string());

                    let author = extract_class_text(look_ahead, "workshopItemAuthorName")
                        .map(|a| a.strip_prefix("by ").unwrap_or(&a).trim().to_string())
                        .filter(|a| !a.is_empty());

                    items.push(SteamWorkshopOnlineItem {
                        id: id.clone(),
                        title,
                        thumbnail_url,
                        steam_url: format!("steam://url/CommunityFilePage/{id}"),
                        web_url: format!(
                            "https://steamcommunity.com/sharedfiles/filedetails/?id={id}"
                        ),
                        author,
                        item_type: None,
                    });
                }
            }
        }
        search_from = link_end.max(search_from + marker.len());
    }

    items
}

/// Queries the public Steam Community Workshop for Wallpaper Engine items,
/// enriching metadata via `ISteamRemoteStorage/GetPublishedFileDetails/v1/`
/// and falling back to verified curated items if offline or blocked.
pub fn fetch_steam_workshop_items(
    query: &str,
    sort: &str,
) -> Result<Vec<SteamWorkshopOnlineItem>, String> {
    let sort_param = match sort.to_lowercase().as_str() {
        "recent" | "mostrecent" => "mostrecent",
        "popular" | "totaluniquesubscribers" => "totaluniquesubscribers",
        "toprated" => "toprated",
        _ => "trend",
    };

    let mut url = format!(
        "https://steamcommunity.com/workshop/browse/?appid=431960&browsesort={sort_param}&section=readytouseitems"
    );

    if !query.trim().is_empty() {
        let encoded = crate::online::urlencoding(query.trim());
        url.push_str(&format!("&searchtext={encoded}"));
    }

    let agent = ureq::builder()
        .timeout(std::time::Duration::from_secs(12))
        .redirects(5)
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36")
        .build();

    let mut items = match agent.get(&url).call() {
        Ok(response) => match response.into_string() {
            Ok(html) => parse_steam_workshop_html(&html),
            Err(_) => Vec::new(),
        },
        Err(_) => Vec::new(),
    };

    if items.is_empty() {
        let mut fallback = get_curated_steam_workshop_items();
        let fallback_ids: Vec<String> = fallback.iter().map(|i| i.id.clone()).collect();
        let details = fetch_published_file_details(&agent, &fallback_ids);
        for item in &mut fallback {
            if let Some(d) = details.get(&item.id) {
                if let Some(ref t) = d.title {
                    item.title = t.clone();
                }
                if let Some(ref thumb) = d.thumbnail_url {
                    item.thumbnail_url = thumb.clone();
                }
                if item.author.is_none() {
                    item.author = d.author.clone();
                }
                if item.item_type.is_none() {
                    item.item_type = d.item_type.clone();
                }
            }
        }
        return Ok(fallback);
    }

    // Enrich missing titles, thumbnails, or item_type via Steam Web API
    let needs_enrichment = items.iter().any(|i| {
        i.title == "Wallpaper Engine Workshop Item"
            || i.thumbnail_url.is_empty()
            || i.item_type.is_none()
    });
    if needs_enrichment {
        let ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
        let details = fetch_published_file_details(&agent, &ids);
        for item in &mut items {
            if let Some(d) = details.get(&item.id) {
                if item.title == "Wallpaper Engine Workshop Item" {
                    if let Some(ref t) = d.title {
                        item.title = t.clone();
                    }
                }
                if item.thumbnail_url.is_empty() {
                    if let Some(ref thumb) = d.thumbnail_url {
                        item.thumbnail_url = thumb.clone();
                    }
                }
                if item.author.is_none() {
                    item.author = d.author.clone();
                }
                if item.item_type.is_none() {
                    item.item_type = d.item_type.clone();
                }
            }
        }
    }

    Ok(items)
}

/// Fallback / curated top Steam Workshop items for Wallpaper Engine.
pub fn get_curated_steam_workshop_items() -> Vec<SteamWorkshopOnlineItem> {
    vec![
        SteamWorkshopOnlineItem {
            id: "3840297439".to_string(),
            title: "MEMORIES by VISUALDON - 4K Ultra HD".to_string(),
            thumbnail_url: "https://images.steamusercontent.com/ugc/14363317062840539231/8C8BD0CC872AC37053673D3FDC8822696D209F64/?imw=322&imh=322".to_string(),
            steam_url: "steam://url/CommunityFilePage/3840297439".to_string(),
            web_url: "https://steamcommunity.com/sharedfiles/filedetails/?id=3840297439".to_string(),
            author: Some("VISUALDON".to_string()),
            item_type: Some("video".to_string()),
        },
        SteamWorkshopOnlineItem {
            id: "3836835109".to_string(),
            title: "Cyberpunk: Edgerunners — Weak Kingsley".to_string(),
            thumbnail_url: "https://images.steamusercontent.com/ugc/12029503426841588107/55D3C512ABC08C98A8C4789F0361EC97375CF4E2/?imw=322&imh=322".to_string(),
            steam_url: "steam://url/CommunityFilePage/3836835109".to_string(),
            web_url: "https://steamcommunity.com/sharedfiles/filedetails/?id=3836835109".to_string(),
            author: None,
            item_type: Some("scene".to_string()),
        },
        SteamWorkshopOnlineItem {
            id: "3828824382".to_string(),
            title: "Cyberpunk: Edgerunners 3D — Interactive Wallpaper".to_string(),
            thumbnail_url: "https://images.steamusercontent.com/ugc/15674011536591943272/1B8C021A30FB0DB760DAC5D159053730CCC779F9/?imw=322&imh=322".to_string(),
            steam_url: "steam://url/CommunityFilePage/3828824382".to_string(),
            web_url: "https://steamcommunity.com/sharedfiles/filedetails/?id=3828824382".to_string(),
            author: None,
            item_type: Some("scene".to_string()),
        },
        SteamWorkshopOnlineItem {
            id: "3825047385".to_string(),
            title: "Cyberpunk Edgerunners [4K] - David and Lucy (Enhanced)".to_string(),
            thumbnail_url: "https://images.steamusercontent.com/ugc/18217745455842189969/C103387C72B11F512AB32CB5F16F4BFC0DF6A15E/?imw=322&imh=322".to_string(),
            steam_url: "steam://url/CommunityFilePage/3825047385".to_string(),
            web_url: "https://steamcommunity.com/sharedfiles/filedetails/?id=3825047385".to_string(),
            author: None,
            item_type: Some("video".to_string()),
        },
        SteamWorkshopOnlineItem {
            id: "3839953231".to_string(),
            title: "Cyberpunk 2077 | 4K Wallpaper | Audio Visualizer".to_string(),
            thumbnail_url: "https://images.steamusercontent.com/ugc/9429931869422287845/ACB85BD29B12ADE7DEB817302DBBD75DA3F87C49/?imw=322&imh=322".to_string(),
            steam_url: "steam://url/CommunityFilePage/3839953231".to_string(),
            web_url: "https://steamcommunity.com/sharedfiles/filedetails/?id=3839953231".to_string(),
            author: None,
            item_type: Some("scene".to_string()),
        },
        SteamWorkshopOnlineItem {
            id: "3840126735".to_string(),
            title: "Ribs主晏 - Live Anime Artwork".to_string(),
            thumbnail_url: "https://images.steamusercontent.com/ugc/15494973745534577405/3A3B38EDCBB361C393EBD37793792E298B07D669/?imw=322&imh=322".to_string(),
            steam_url: "steam://url/CommunityFilePage/3840126735".to_string(),
            web_url: "https://steamcommunity.com/sharedfiles/filedetails/?id=3840126735".to_string(),
            author: None,
            item_type: Some("scene".to_string()),
        },
    ]
}

#[derive(Debug, Deserialize)]
struct ProjectJsonRaw {
    title: Option<String>,
    description: Option<String>,
    file: Option<String>,
    #[serde(rename = "type")]
    item_type: Option<String>,
    preview: Option<String>,
    tags: Option<Vec<String>>,
    contentrating: Option<String>,
}

/// Discovers Steam install directories on Windows via Registry and `C:\`..`Z:\` drive paths.
pub fn find_steam_installations() -> Vec<PathBuf> {
    let mut paths = Vec::new();

    #[cfg(windows)]
    {
        use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

        let reg_sources = [
            (HKEY_CURRENT_USER, "Software\\Valve\\Steam", "SteamPath"),
            (
                HKEY_LOCAL_MACHINE,
                "SOFTWARE\\WOW6432Node\\Valve\\Steam",
                "InstallPath",
            ),
            (HKEY_LOCAL_MACHINE, "SOFTWARE\\Valve\\Steam", "InstallPath"),
        ];

        for (root, key, val) in reg_sources {
            if let Ok(reg_path) = read_registry_string(root, key, val) {
                let p = PathBuf::from(reg_path.replace('/', "\\"));
                if p.is_dir() && !paths.contains(&p) {
                    paths.push(p);
                }
            }
        }
    }

    // Scan standard Steam locations across all drive letters C:\ through Z:\
    for drive in b'C'..=b'Z' {
        let letter = drive as char;
        let candidates = [
            format!("{letter}:\\Program Files (x86)\\Steam"),
            format!("{letter}:\\Program Files\\Steam"),
            format!("{letter}:\\Steam"),
        ];
        for candidate in candidates {
            let p = PathBuf::from(candidate);
            if p.is_dir() && !paths.contains(&p) {
                paths.push(p);
            }
        }
    }

    paths
}

/// Parses `<steam_path>/steamapps/libraryfolders.vdf` (and `config/libraryfolders.vdf`)
/// to find all Steam library drives.
pub fn find_steam_library_folders(steam_dir: &Path) -> Vec<PathBuf> {
    let mut libraries = Vec::new();
    if steam_dir.is_dir() {
        libraries.push(steam_dir.to_path_buf());
    }

    let vdf_candidates = [
        steam_dir.join("steamapps").join("libraryfolders.vdf"),
        steam_dir.join("config").join("libraryfolders.vdf"),
    ];

    for vdf_path in vdf_candidates {
        if let Ok(content) = fs::read_to_string(&vdf_path) {
            for line in content.lines() {
                let trimmed = line.trim();
                // Look for "path" "D:\\SteamLibrary"
                if trimmed.starts_with("\"path\"") {
                    let rest = trimmed.trim_start_matches("\"path\"").trim();
                    let clean_path = rest.trim_matches('"').replace("\\\\", "\\");
                    if !clean_path.is_empty() {
                        let pb = PathBuf::from(clean_path);
                        if pb.is_dir() && !libraries.contains(&pb) {
                            libraries.push(pb);
                        }
                    }
                }
            }
        }
    }

    libraries
}

/// Scans local Steam libraries and optional custom directories for Wallpaper Engine items.
pub fn scan_wallpaper_engine_items(custom_dirs: &[PathBuf]) -> Vec<WorkshopItem> {
    let mut items = Vec::new();
    let mut seen_ids = HashSet::new();

    // 1. Gather all library roots
    let mut roots = Vec::new();
    for steam_dir in find_steam_installations() {
        for lib in find_steam_library_folders(&steam_dir) {
            if !roots.contains(&lib) {
                roots.push(lib);
            }
        }
    }

    // 2. Scan standard Wallpaper Engine locations across all Steam libraries
    for root in &roots {
        let targets = [
            root.join("steamapps")
                .join("workshop")
                .join("content")
                .join(WALLPAPER_ENGINE_APP_ID.to_string()),
            root.join("steamapps")
                .join("common")
                .join("wallpaper_engine")
                .join("projects")
                .join("myprojects"),
            root.join("steamapps")
                .join("common")
                .join("wallpaper_engine")
                .join("projects")
                .join("defaultprojects"),
        ];

        for target in &targets {
            if target.is_dir() {
                scan_directory_for_items(target, &mut items, &mut seen_ids);
            }
        }
    }

    // 3. Scan custom directories provided by user
    for custom in custom_dirs {
        if custom.is_dir() {
            scan_directory_for_items(custom, &mut items, &mut seen_ids);
        }
    }

    // Sort items by title alphabetically
    items.sort_by_key(|a| a.title.to_lowercase());
    items
}

fn scan_directory_for_items(
    dir: &Path,
    items: &mut Vec<WorkshopItem>,
    seen_ids: &mut HashSet<String>,
) {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(item) = parse_workshop_directory(&path) {
                if !seen_ids.contains(&item.id) {
                    seen_ids.insert(item.id.clone());
                    items.push(item);
                }
            }
        } else if path.is_file() {
            let detected = if is_video_file(&path) {
                Some(("video", true))
            } else if is_image_file(&path) {
                Some(("image", false))
            } else if is_web_file(&path) {
                Some(("web", false))
            } else {
                None
            };

            if let Some((item_type, is_compatible_video)) = detected {
                let id = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(item_type)
                    .to_string();
                if !seen_ids.contains(&id) {
                    seen_ids.insert(id.clone());
                    let title = id.clone();
                    let file_size_bytes = fs::metadata(&path).ok().map(|m| m.len());
                    let preview_path = if item_type == "image" {
                        Some(path.clone())
                    } else {
                        None
                    };
                    items.push(WorkshopItem {
                        id,
                        title,
                        description: None,
                        item_type: item_type.to_string(),
                        file_path: path.clone(),
                        preview_path,
                        is_compatible_video,
                        tags: Vec::new(),
                        content_rating: None,
                        file_size_bytes,
                        folder_path: dir.to_path_buf(),
                    });
                }
            }
        }
    }
}

const MAX_PROJECT_JSON_BYTES: u64 = 1024 * 1024; // 1 MB security limit

fn normalize_canonical_path(path: PathBuf) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(stripped) = s.strip_prefix(r"\\?\") {
        PathBuf::from(stripped)
    } else {
        path
    }
}

/// Safely resolves a relative path from within an item directory.
/// Strictly enforces that the target file exists and its canonicalized path
/// resides strictly within the item directory (preventing directory traversal attacks like `../`).
pub fn resolve_safe_item_file(item_dir: &Path, rel_path: &str) -> Option<PathBuf> {
    let rel = Path::new(rel_path);
    if rel.is_absolute() || rel_path.trim().is_empty() {
        return None;
    }

    // Reject obvious traversal components
    for component in rel.components() {
        if let std::path::Component::ParentDir = component {
            return None;
        }
    }

    let candidate = item_dir.join(rel);
    let canonical_dir = std::fs::canonicalize(item_dir).ok()?;
    let canonical_target = std::fs::canonicalize(&candidate).ok()?;

    // Must be inside item_dir
    if !canonical_target.starts_with(&canonical_dir) {
        return None;
    }

    // Inspect symlinks to ensure they do not escape item_dir
    if let Ok(sym_meta) = std::fs::symlink_metadata(&candidate) {
        if sym_meta.file_type().is_symlink() {
            let link_target = std::fs::read_link(&candidate).ok()?;
            let resolved_sym = if link_target.is_absolute() {
                std::fs::canonicalize(link_target).ok()?
            } else {
                std::fs::canonicalize(item_dir.join(link_target)).ok()?
            };
            if !resolved_sym.starts_with(&canonical_dir) {
                return None;
            }
        }
    }

    if canonical_target.is_file() {
        Some(normalize_canonical_path(canonical_target))
    } else {
        None
    }
}

/// Imports any local Workshop folder (with `project.json` or a standalone video/image/html wallpaper)
/// even when Steam or Wallpaper Engine is not installed.
pub fn import_workshop_folder(folder: &Path) -> Result<WorkshopItem, String> {
    if !folder.exists() {
        return Err(format!("Folder does not exist: {}", folder.display()));
    }
    if !folder.is_dir() {
        return Err(format!("Path is not a directory: {}", folder.display()));
    }
    parse_workshop_directory(folder).ok_or_else(|| {
        format!(
            "No project.json or supported wallpaper (video, image, or index.html) found in {}",
            folder.display()
        )
    })
}

/// Parses a directory containing a `project.json` file or supported media files.
pub fn parse_workshop_directory(dir: &Path) -> Option<WorkshopItem> {
    let project_json_path = dir.join("project.json");
    if !project_json_path.is_file() {
        // If no project.json, check if there's a standalone video, web, or image wallpaper in the folder
        return parse_unstructured_directory(dir);
    }

    // Security check: limit project.json file size
    if let Ok(meta) = fs::metadata(&project_json_path) {
        if meta.len() > MAX_PROJECT_JSON_BYTES {
            tracing::warn!(
                path = %project_json_path.display(),
                size = meta.len(),
                "Rejecting oversized project.json (> 1MB)"
            );
            return None;
        }
    } else {
        return None;
    }

    let content = fs::read_to_string(&project_json_path).ok()?;
    let raw: ProjectJsonRaw = serde_json::from_str(&content).ok()?;

    let id = dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("unknown")
        .to_string();

    let title = raw
        .title
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| id.clone());

    let mut item_type = raw.item_type.unwrap_or_else(|| "unknown".to_string());

    // Resolve main file safely (supports video, image, web, scene, etc.)
    let (file_path, is_compatible) = if let Some(ref rel_file) = raw.file {
        if let Some(target) = resolve_safe_item_file(dir, rel_file) {
            let compatible = is_video_file(&target);
            if item_type == "unknown" {
                item_type = infer_item_type(&target);
            }
            (target, compatible)
        } else {
            // Unsafe or missing relative file: attempt finding fallback media
            find_fallback_media(dir).unwrap_or_else(|| (project_json_path.clone(), false))
        }
    } else {
        find_fallback_media(dir).unwrap_or_else(|| (project_json_path.clone(), false))
    };

    // Resolve preview thumbnail safely
    let preview_path = if let Some(ref rel_prev) = raw.preview {
        if let Some(prev_path) = resolve_safe_item_file(dir, rel_prev) {
            Some(prev_path)
        } else {
            find_first_preview(dir).or_else(|| {
                if is_image_file(&file_path) {
                    Some(file_path.clone())
                } else {
                    None
                }
            })
        }
    } else {
        find_first_preview(dir).or_else(|| {
            if is_image_file(&file_path) {
                Some(file_path.clone())
            } else {
                None
            }
        })
    };

    let file_size_bytes = fs::metadata(&file_path).ok().map(|m| m.len());

    Some(WorkshopItem {
        id,
        title,
        description: raw.description,
        item_type,
        file_path,
        preview_path,
        is_compatible_video: is_compatible,
        tags: raw.tags.unwrap_or_default(),
        content_rating: raw.contentrating,
        file_size_bytes,
        folder_path: dir.to_path_buf(),
    })
}

fn find_fallback_media(dir: &Path) -> Option<(PathBuf, bool)> {
    if let Some(v) = find_first_video(dir) {
        return Some((v, true));
    }
    if let Some(w) = find_first_web_entry(dir) {
        return Some((w, false));
    }
    if let Some(i) = find_first_image(dir) {
        return Some((i, false));
    }
    None
}

fn parse_unstructured_directory(dir: &Path) -> Option<WorkshopItem> {
    let (file_path, item_type, is_compatible_video) = if let Some(v) = find_first_video(dir) {
        (v, "video".to_string(), true)
    } else if let Some(w) = find_first_web_entry(dir) {
        (w, "web".to_string(), false)
    } else if let Some(i) = find_first_image(dir) {
        (i, "image".to_string(), false)
    } else {
        return None;
    };

    let id = dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("unknown")
        .to_string();
    let title = if item_type == "web" {
        id.clone()
    } else {
        file_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&id)
            .to_string()
    };
    let preview_path = find_first_preview(dir).or_else(|| {
        if item_type == "image" {
            Some(file_path.clone())
        } else {
            None
        }
    });
    let file_size_bytes = fs::metadata(&file_path).ok().map(|m| m.len());

    Some(WorkshopItem {
        id,
        title,
        description: None,
        item_type,
        file_path,
        preview_path,
        is_compatible_video,
        tags: Vec::new(),
        content_rating: None,
        file_size_bytes,
        folder_path: dir.to_path_buf(),
    })
}

fn has_extension(path: &Path, exts: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            let lower = e.to_lowercase();
            exts.iter().any(|&x| x == lower)
        })
        .unwrap_or(false)
}

fn is_video_file(path: &Path) -> bool {
    has_extension(path, &["mp4", "webm", "mkv", "mov", "avi", "m4v"])
}

fn is_image_file(path: &Path) -> bool {
    has_extension(path, &["png", "jpg", "jpeg", "webp", "gif", "bmp"])
}

fn is_web_file(path: &Path) -> bool {
    has_extension(path, &["html", "htm"])
}

fn infer_item_type(path: &Path) -> String {
    if is_video_file(path) {
        "video".to_string()
    } else if is_image_file(path) {
        "image".to_string()
    } else if is_web_file(path) {
        "web".to_string()
    } else {
        "unknown".to_string()
    }
}

fn find_first_video(dir: &Path) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && is_video_file(&path) {
            return Some(path);
        }
    }
    None
}

fn find_first_web_entry(dir: &Path) -> Option<PathBuf> {
    for name in ["index.html", "index.htm"] {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && is_web_file(&path) {
            return Some(path);
        }
    }
    None
}

fn find_first_image(dir: &Path) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    let mut preview_fallback = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && is_image_file(&path) {
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_lowercase();
            if stem == "preview" || stem == "thumbnail" {
                if preview_fallback.is_none() {
                    preview_fallback = Some(path);
                }
            } else {
                return Some(path);
            }
        }
    }
    preview_fallback
}

fn find_first_preview(dir: &Path) -> Option<PathBuf> {
    let candidates = [
        "preview.jpg",
        "preview.gif",
        "preview.png",
        "preview.webp",
        "thumbnail.jpg",
        "thumbnail.png",
    ];
    for name in &candidates {
        let p = dir.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

#[cfg(windows)]
fn read_registry_string(
    root_hkey: windows::Win32::System::Registry::HKEY,
    sub_key: &str,
    value_name: &str,
) -> std::io::Result<String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, KEY_READ, REG_EXPAND_SZ, REG_SZ,
    };

    let wide_key: Vec<u16> = std::ffi::OsStr::new(sub_key)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let wide_val: Vec<u16> = std::ffi::OsStr::new(value_name)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let mut hkey = HKEY::default();
    unsafe {
        if RegOpenKeyExW(root_hkey, PCWSTR(wide_key.as_ptr()), 0, KEY_READ, &mut hkey).is_err() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "Registry key not found",
            ));
        }

        let mut buf = [0u16; 512];
        let mut buf_len = (buf.len() * 2) as u32;
        let mut val_type = REG_SZ;

        let status = RegQueryValueExW(
            hkey,
            PCWSTR(wide_val.as_ptr()),
            None,
            Some(&mut val_type),
            Some(buf.as_mut_ptr() as *mut u8),
            Some(&mut buf_len),
        );

        let _ = RegCloseKey(hkey);

        if status.is_ok() && (val_type == REG_SZ || val_type == REG_EXPAND_SZ) {
            let str_len = (buf_len / 2) as usize;
            let slice = if str_len > 0 && buf[str_len - 1] == 0 {
                &buf[..str_len - 1]
            } else {
                &buf[..str_len]
            };
            Ok(String::from_utf16_lossy(slice))
        } else {
            Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "Registry value query failed",
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_project_json_video() {
        let json = r#"{
            "title": "Neon Sunset",
            "description": "Chill synthwave vibes",
            "file": "neon.mp4",
            "preview": "preview.gif",
            "type": "video",
            "tags": ["Anime", "Synthwave"],
            "contentrating": "Everyone"
        }"#;

        let temp_dir = std::env::temp_dir().join("test_wp_video_parse");
        let _ = fs::create_dir_all(&temp_dir);
        let project_json = temp_dir.join("project.json");
        fs::write(&project_json, json).unwrap();
        let video_file = temp_dir.join("neon.mp4");
        fs::write(&video_file, b"dummy video bytes").unwrap();
        let prev_file = temp_dir.join("preview.gif");
        fs::write(&prev_file, b"dummy gif bytes").unwrap();

        let item = parse_workshop_directory(&temp_dir).expect("Should parse video project");
        assert_eq!(item.title, "Neon Sunset");
        assert_eq!(item.item_type, "video");
        assert!(item.is_compatible_video);
        assert_eq!(item.tags, vec!["Anime", "Synthwave"]);
        assert_eq!(
            item.file_path,
            normalize_canonical_path(std::fs::canonicalize(&video_file).unwrap())
        );
        assert_eq!(
            item.preview_path,
            Some(normalize_canonical_path(
                std::fs::canonicalize(&prev_file).unwrap()
            ))
        );

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_parse_project_json_scene_not_compatible_video() {
        let json = r#"{
            "title": "3D Shading Room",
            "file": "scene.pkg",
            "preview": "preview.jpg",
            "type": "scene"
        }"#;

        let temp_dir = std::env::temp_dir().join("test_wp_scene_parse");
        let _ = fs::create_dir_all(&temp_dir);
        let project_json = temp_dir.join("project.json");
        fs::write(&project_json, json).unwrap();

        let item = parse_workshop_directory(&temp_dir).expect("Should parse scene project");
        assert_eq!(item.title, "3D Shading Room");
        assert_eq!(item.item_type, "scene");
        assert!(!item.is_compatible_video);

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_parse_vdf_library_folders() {
        let vdf = r#"
"libraryfolders"
{
    "0"
    {
        "path" "C:\\Program Files (x86)\\Steam"
    }
    "1"
    {
        "path" "D:\\SteamLibrary"
    }
}
        "#;
        let temp_dir = std::env::temp_dir().join("test_steam_vdf");
        let _ = fs::create_dir_all(temp_dir.join("steamapps"));
        fs::write(temp_dir.join("steamapps").join("libraryfolders.vdf"), vdf).unwrap();

        let folders = find_steam_library_folders(&temp_dir);
        assert!(folders.contains(&temp_dir));
        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_oversized_project_json_rejected() {
        let temp_dir =
            std::env::temp_dir().join(format!("test_wp_oversized_{}", uuid::Uuid::new_v4()));
        let _ = fs::create_dir_all(&temp_dir);
        let project_json = temp_dir.join("project.json");
        // Create 1.5MB file
        let big_content = vec![b' '; 1_500_000];
        fs::write(&project_json, big_content).unwrap();

        let item = parse_workshop_directory(&temp_dir);
        assert!(item.is_none(), "Oversized project.json must be rejected");

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_path_traversal_rejected() {
        let temp_dir =
            std::env::temp_dir().join(format!("test_wp_traversal_{}", uuid::Uuid::new_v4()));
        let item_dir = temp_dir.join("item_123");
        let _ = fs::create_dir_all(&item_dir);

        // Put an outside file
        let outside_secret = temp_dir.join("secret.mp4");
        fs::write(&outside_secret, b"secret video").unwrap();

        // Craft malicious project.json targeting outside file
        let malicious_json = r#"{
            "title": "Malicious Traversal",
            "file": "../secret.mp4",
            "preview": "../secret.mp4",
            "type": "video"
        }"#;
        fs::write(item_dir.join("project.json"), malicious_json).unwrap();

        let resolved = resolve_safe_item_file(&item_dir, "../secret.mp4");
        assert!(resolved.is_none(), "Path traversal must be rejected");

        let item = parse_workshop_directory(&item_dir).unwrap();
        // Since the traversal file was rejected and no video is inside item_dir,
        // it must not resolve to the outside secret file!
        assert_ne!(item.file_path, outside_secret);
        assert!(!item.is_compatible_video);

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_scan_directory_with_loose_videos() {
        let temp_dir = std::env::temp_dir().join(format!("test_wp_loose_{}", uuid::Uuid::new_v4()));
        let _ = fs::create_dir_all(&temp_dir);

        let video1 = temp_dir.join("beach_sunset.mp4");
        let video2 = temp_dir.join("matrix_rain.webm");
        let text_file = temp_dir.join("notes.txt");

        fs::write(&video1, b"dummy video 1").unwrap();
        fs::write(&video2, b"dummy video 2").unwrap();
        fs::write(&text_file, b"ignore me").unwrap();

        let mut items = Vec::new();
        let mut seen = HashSet::new();
        scan_directory_for_items(&temp_dir, &mut items, &mut seen);
        assert_eq!(items.len(), 2);
        assert!(items
            .iter()
            .any(|i| i.title == "beach_sunset" && i.is_compatible_video));
        assert!(items
            .iter()
            .any(|i| i.title == "matrix_rain" && i.is_compatible_video));

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_parse_steam_workshop_classic_html_with_searchtext_and_author() {
        let html = r#"
        <div class="workshopItem">
            <a href="https://steamcommunity.com/sharedfiles/filedetails/?id=3840297439&amp;searchtext=neon">
                <div class="workshopItemPreviewHolder aspectratio_16x9">
                    <img class="workshopItemPreviewImage " src="https://images.steamusercontent.com/ugc/14363317062840539231/8C8BD0CC872AC37053673D3FDC8822696D209F64/?imw=200&amp;imh=112" />
                </div>
            </a>
            <a href="https://steamcommunity.com/sharedfiles/filedetails/?id=3840297439&amp;searchtext=neon">
                <div class="workshopItemTitle ellipsis">MEMORIES &amp; Neon</div>
            </a>
            <div class="workshopItemAuthorName ellipsis">by <a href="https://steamcommunity.com/id/visualdon">VISUALDON</a></div>
        </div>
        <div class="workshopItem">
            <a href="https://steamcommunity.com/sharedfiles/filedetails/?id=3836835109&amp;searchtext=neon">
                <div class="workshopItemPreviewHolder">
                    <img class="workshopItemPreviewImage" src="https://images.steamusercontent.com/ugc/12029503426841588107/55D3C512ABC08C98A8C4789F0361EC97375CF4E2/?imw=200&amp;imh=112" />
                </div>
            </a>
            <div class="workshopItemTitle">Edgerunners</div>
            <div class="workshopItemAuthorName">by <a href="https://steamcommunity.com/id/kingsley">Kingsley</a></div>
        </div>
        "#;

        let items = parse_steam_workshop_html(html);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].id, "3840297439");
        assert_eq!(items[0].title, "MEMORIES & Neon");
        assert_eq!(items[0].author.as_deref(), Some("VISUALDON"));
        assert!(items[0]
            .thumbnail_url
            .contains("8C8BD0CC872AC37053673D3FDC8822696D209F64"));
        assert_eq!(items[1].id, "3836835109");
        assert_eq!(items[1].title, "Edgerunners");
        assert_eq!(items[1].author.as_deref(), Some("Kingsley"));
    }

    #[test]
    fn test_parse_steam_workshop_modern_react_html() {
        let html = r#"
        <div class="JnRpQcV2qgY- Panel">
            <div class="UNowfeldbNg- Panel">
                <a href="https://steamcommunity.com/sharedfiles/filedetails/?id=3851678152" class="SxMdVrGe9aY-">
                    <img src="https://images.steamusercontent.com/ugc/9779063386713605983/69F7795BBEBC8BD659B24865733AA7864019A43D/?ima=fit&amp;imw=322&amp;imh=322" alt="Talia Yang [Cyberpunk] | 4K" loading="lazy" class=""/>
                </a>
            </div>
        </div>
        "#;

        let items = parse_steam_workshop_html(html);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "3851678152");
        assert_eq!(items[0].title, "Talia Yang [Cyberpunk] | 4K");
        assert!(items[0]
            .thumbnail_url
            .contains("69F7795BBEBC8BD659B24865733AA7864019A43D"));
    }

    #[test]
    fn test_curated_items_have_unique_verified_ugc_thumbnails() {
        let items = get_curated_steam_workshop_items();
        assert!(items.len() >= 6);
        let hashes: HashSet<&str> = items
            .iter()
            .filter_map(|i| i.thumbnail_url.split('/').nth(5))
            .collect();
        assert_eq!(
            hashes.len(),
            items.len(),
            "Each curated item must have its own distinct UGC hash"
        );
    }

    #[test]
    fn test_parse_project_json_image_and_web() {
        let temp_dir =
            std::env::temp_dir().join(format!("test_wp_img_web_{}", uuid::Uuid::new_v4()));

        // Image project
        let img_dir = temp_dir.join("img_item");
        fs::create_dir_all(&img_dir).unwrap();
        fs::write(
            img_dir.join("project.json"),
            r#"{"title": "Mountain Peak", "file": "peak.png", "type": "image"}"#,
        )
        .unwrap();
        fs::write(img_dir.join("peak.png"), b"png bytes").unwrap();

        let img_item = parse_workshop_directory(&img_dir).expect("Should parse image project");
        assert_eq!(img_item.item_type, "image");
        assert!(!img_item.is_compatible_video);
        assert!(img_item.preview_path.is_some());
        assert!(img_item.file_path.ends_with("peak.png"));

        // Web project
        let web_dir = temp_dir.join("web_item");
        fs::create_dir_all(&web_dir).unwrap();
        fs::write(
            web_dir.join("project.json"),
            r#"{"title": "Shader Clock", "file": "index.html", "type": "web", "preview": "preview.jpg"}"#,
        )
        .unwrap();
        fs::write(web_dir.join("index.html"), b"<html></html>").unwrap();
        fs::write(web_dir.join("preview.jpg"), b"jpg bytes").unwrap();

        let web_item = parse_workshop_directory(&web_dir).expect("Should parse web project");
        assert_eq!(web_item.item_type, "web");
        assert!(!web_item.is_compatible_video);
        assert!(web_item.file_path.ends_with("index.html"));
        assert!(web_item.preview_path.is_some());

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_import_workshop_folder_unstructured_and_errors() {
        let temp_dir =
            std::env::temp_dir().join(format!("test_wp_import_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&temp_dir).unwrap();

        // Missing folder
        assert!(import_workshop_folder(&temp_dir.join("does_not_exist")).is_err());

        // Empty folder
        let empty_dir = temp_dir.join("empty");
        fs::create_dir_all(&empty_dir).unwrap();
        assert!(import_workshop_folder(&empty_dir).is_err());

        // Unstructured web folder (index.html only)
        let web_dir = temp_dir.join("my_web_wp");
        fs::create_dir_all(&web_dir).unwrap();
        fs::write(web_dir.join("index.html"), b"<html><body>hi</body></html>").unwrap();
        let web_item = import_workshop_folder(&web_dir).expect("Should import unstructured web");
        assert_eq!(web_item.item_type, "web");
        assert!(web_item.file_path.ends_with("index.html"));

        // Unstructured image folder
        let img_dir = temp_dir.join("my_img_wp");
        fs::create_dir_all(&img_dir).unwrap();
        fs::write(img_dir.join("aurora.webp"), b"webp").unwrap();
        let img_item = import_workshop_folder(&img_dir).expect("Should import unstructured image");
        assert_eq!(img_item.item_type, "image");
        assert_eq!(img_item.title, "aurora");
        assert!(img_item.preview_path.is_some());

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_scan_directory_with_loose_images_and_web() {
        let temp_dir =
            std::env::temp_dir().join(format!("test_wp_loose_all_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&temp_dir).unwrap();

        fs::write(temp_dir.join("sunset.mp4"), b"v").unwrap();
        fs::write(temp_dir.join("nebula.png"), b"i").unwrap();
        fs::write(temp_dir.join("clock.html"), b"w").unwrap();
        fs::write(temp_dir.join("readme.txt"), b"x").unwrap();

        let mut items = Vec::new();
        let mut seen = HashSet::new();
        scan_directory_for_items(&temp_dir, &mut items, &mut seen);
        assert_eq!(items.len(), 3);
        assert!(items
            .iter()
            .any(|i| i.title == "sunset" && i.item_type == "video" && i.is_compatible_video));
        assert!(items
            .iter()
            .any(|i| i.title == "nebula" && i.item_type == "image" && !i.is_compatible_video));
        assert!(items
            .iter()
            .any(|i| i.title == "clock" && i.item_type == "web" && !i.is_compatible_video));

        let _ = fs::remove_dir_all(&temp_dir);
    }
}
