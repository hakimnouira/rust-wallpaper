//! GitHub Releases self-updater support for RustWallpaper.

use minisign_verify::{PublicKey, Signature};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;
use url::Url;

/// Default GitHub repository (`owner/repo`) used for update checks.
pub const DEFAULT_GITHUB_REPO: &str = "hakimnouira/rust-wallpaper";

/// Maximum allowed update asset size (512 MiB).
const MAX_UPDATE_ASSET_BYTES: u64 = 512 * 1024 * 1024;

/// Streaming read buffer size (64 KiB).
const DOWNLOAD_CHUNK_BYTES: usize = 64 * 1024;

/// Connect timeout for GitHub API and asset download requests.
const CONNECT_TIMEOUT_SECS: u64 = 15;

/// Per-read idle timeout for GitHub API and large update asset downloads.
const READ_TIMEOUT_SECS: u64 = 60;

/// Maximum number of HTTP redirects followed when downloading an update asset.
const MAX_REDIRECTS: usize = 5;

/// Minisign public key that release installers must be signed with, set at build time.
const UPDATE_PUBLIC_KEY: Option<&str> = option_env!("RUSTWALLPAPER_UPDATE_PUBKEY");

/// Page shown to users when this build cannot verify updates itself.
pub const RELEASES_PAGE_URL: &str = "https://github.com/hakimnouira/rust-wallpaper/releases/latest";

/// Largest accepted detached signature file.
const MAX_SIGNATURE_BYTES: u64 = 16 * 1024;

/// True when this build carries a signing key and may install updates itself.
pub fn in_app_updates_enabled() -> bool {
    UPDATE_PUBLIC_KEY.is_some_and(|key| PublicKey::from_base64(key.trim()).is_ok())
}

/// Checks a detached minisign signature and that it was made for a newer version.
///
/// The version comes from the signed trusted comment (`rustwallpaper <version>`),
/// so an old, correctly signed installer cannot be replayed as an update.
fn verify_signature(
    data: &[u8],
    signature: &str,
    public_key: &str,
    current_version: &str,
) -> Result<(), String> {
    let key = PublicKey::from_base64(public_key.trim())
        .map_err(|e| format!("Invalid update public key: {e}"))?;
    let signature =
        Signature::decode(signature).map_err(|e| format!("Invalid update signature: {e}"))?;
    key.verify(data, &signature, false)
        .map_err(|e| format!("Update signature verification failed: {e}"))?;
    let signed_version = signature
        .trusted_comment()
        .strip_prefix("rustwallpaper ")
        .ok_or_else(|| "Update signature does not name a version".to_string())?;
    if !is_newer_version(current_version, signed_version) {
        return Err(format!(
            "Signed update {signed_version} is not newer than {current_version}"
        ));
    }
    Ok(())
}

/// Metadata for a GitHub release and its downloadable Windows assets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseInfo {
    pub version: String,
    pub tag_name: String,
    pub html_url: String,
    pub release_notes: String,
    pub setup_asset_url: Option<String>,
    pub zip_asset_url: Option<String>,
}

/// Result of comparing the running application version against the latest GitHub release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest: ReleaseInfo,
    pub update_available: bool,
}

#[derive(Debug, Deserialize)]
struct GitHubReleasePayload {
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    assets: Vec<GitHubAssetPayload>,
}

#[derive(Debug, Deserialize)]
struct GitHubAssetPayload {
    name: String,
    browser_download_url: String,
}

fn parse_semver_triplet(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?.trim();
    if core.is_empty() {
        return None;
    }

    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = match parts.next() {
        Some(p) => p.parse::<u64>().ok()?,
        None => 0,
    };
    let patch = match parts.next() {
        Some(p) => p.parse::<u64>().ok()?,
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }

    Some((major, minor, patch))
}

/// Returns `true` when `latest` represents a strictly newer semver version than `current`.
///
/// Accepts optional `v`/`V` prefixes and strips pre-release (`-...`) or build (`+...`) suffixes.
pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (parse_semver_triplet(current), parse_semver_triplet(latest)) {
        (Some(cur), Some(lat)) => lat > cur,
        _ => false,
    }
}

/// Validates that `url` is an HTTPS URL pointing to an allowlisted GitHub host.
pub fn is_allowed_update_url(url: &str) -> bool {
    let Ok(parsed) = Url::parse(url.trim()) else {
        return false;
    };

    if parsed.scheme() != "https" {
        return false;
    }

    if !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }

    let Some(host) = parsed.host_str() else {
        return false;
    };
    let host = host.to_ascii_lowercase();

    matches!(
        host.as_str(),
        "github.com"
            | "api.github.com"
            | "objects.githubusercontent.com"
            | "release-assets.githubusercontent.com"
            | "github-releases.githubusercontent.com"
    ) || (host.ends_with(".githubusercontent.com") && host.len() > ".githubusercontent.com".len())
}

/// Parses a GitHub `/releases/latest` JSON payload and compares it against `current_version`.
pub fn parse_github_release_json(
    json: &str,
    current_version: &str,
) -> Result<UpdateCheckResult, String> {
    let payload: GitHubReleasePayload = serde_json::from_str(json)
        .map_err(|e| format!("Failed to parse GitHub release JSON: {e}"))?;

    let tag_name = payload.tag_name.trim().to_string();
    if tag_name.is_empty() {
        return Err("GitHub release payload is missing tag_name".to_string());
    }

    let version = tag_name.trim_start_matches(['v', 'V']).to_string();
    let mut setup_asset_url: Option<String> = None;
    let mut fallback_setup_url: Option<String> = None;
    let mut zip_asset_url: Option<String> = None;

    for asset in payload.assets {
        let download_url = asset.browser_download_url.trim();
        if !is_allowed_update_url(download_url) {
            continue;
        }

        let name_lower = asset.name.trim().to_ascii_lowercase();
        if name_lower == "rustwallpaper-setup.exe" {
            setup_asset_url = Some(download_url.to_string());
        } else if fallback_setup_url.is_none()
            && name_lower.contains("setup")
            && name_lower.ends_with(".exe")
        {
            fallback_setup_url = Some(download_url.to_string());
        } else if zip_asset_url.is_none() && name_lower.ends_with(".zip") {
            zip_asset_url = Some(download_url.to_string());
        }
    }

    let setup_asset_url = setup_asset_url.or(fallback_setup_url);
    let update_available = is_newer_version(current_version, &version);

    Ok(UpdateCheckResult {
        current_version: current_version.to_string(),
        latest: ReleaseInfo {
            version,
            tag_name,
            html_url: payload.html_url,
            release_notes: payload.body.unwrap_or_default(),
            setup_asset_url,
            zip_asset_url,
        },
        update_available,
    })
}

fn validate_github_repo(repo: &str) -> Result<&str, String> {
    let trimmed = repo.trim();
    let mut parts = trimmed.split('/');
    let owner = parts.next().unwrap_or_default();
    let name = parts.next().unwrap_or_default();
    if owner.is_empty()
        || name.is_empty()
        || parts.next().is_some()
        || trimmed.contains(char::is_whitespace)
        || trimmed.contains('?')
        || trimmed.contains('#')
        || trimmed.contains("..")
    {
        return Err(format!("Invalid GitHub repository slug: {repo}"));
    }
    Ok(trimmed)
}

/// Queries GitHub Releases API for the latest release of `repo` (`owner/repo`).
pub fn check_github_release(
    repo: &str,
    current_version: &str,
) -> Result<UpdateCheckResult, String> {
    let repo = validate_github_repo(repo)?;
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    if !is_allowed_update_url(&url) {
        return Err(format!("Disallowed GitHub release URL: {url}"));
    }

    let user_agent = format!("RustWallpaper/{}", current_version.trim());
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(CONNECT_TIMEOUT_SECS))
        .timeout_read(Duration::from_secs(READ_TIMEOUT_SECS))
        .build();

    let response = agent
        .get(&url)
        .set("User-Agent", &user_agent)
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|err| match err {
            ureq::Error::Status(code, resp) => {
                format!("GitHub API returned HTTP {code}: {}", resp.status_text())
            }
            ureq::Error::Transport(t) => format!("GitHub API request failed: {t}"),
        })?;

    let body = response
        .into_string()
        .map_err(|e| format!("Failed to read GitHub API response: {e}"))?;

    parse_github_release_json(&body, current_version)
}

fn part_path_for(dest_path: &Path) -> PathBuf {
    let mut os: OsString = dest_path.as_os_str().to_os_string();
    os.push(".part");
    PathBuf::from(os)
}

/// Opens an allowlisted update URL, following only allowlisted redirects.
fn open_update_url(url: &str) -> Result<ureq::Response, String> {
    if !is_allowed_update_url(url) {
        return Err(format!(
            "Refusing update download from disallowed URL: {url}"
        ));
    }

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(CONNECT_TIMEOUT_SECS))
        .timeout_read(Duration::from_secs(READ_TIMEOUT_SECS))
        .redirects(0)
        .build();

    let mut current_url = url.trim().to_string();
    let mut response = None;

    for _ in 0..=MAX_REDIRECTS {
        if !is_allowed_update_url(&current_url) {
            return Err(format!(
                "Refusing update redirect to disallowed URL: {current_url}"
            ));
        }

        let resp = agent
            .get(&current_url)
            .set("User-Agent", "RustWallpaper-Updater")
            .call()
            .map_err(|err| match err {
                ureq::Error::Status(code, r) => {
                    format!("Update download returned HTTP {code}: {}", r.status_text())
                }
                ureq::Error::Transport(t) => format!("Update download request failed: {t}"),
            })?;

        if (300..400).contains(&resp.status()) {
            let location = resp
                .header("Location")
                .ok_or_else(|| "Redirect response missing Location header".to_string())?;
            let next = Url::parse(&current_url)
                .and_then(|base| base.join(location))
                .map_err(|e| format!("Invalid redirect URL '{location}': {e}"))?;
            current_url = next.to_string();
            continue;
        }

        response = Some(resp);
        break;
    }

    let resp = response.ok_or_else(|| "Too many redirects downloading update asset".to_string())?;

    Ok(resp)
}

fn fetch_signature(asset_url: &str) -> Result<String, String> {
    let mut text = String::new();
    open_update_url(&format!("{}.minisig", asset_url.trim()))?
        .into_reader()
        .take(MAX_SIGNATURE_BYTES)
        .read_to_string(&mut text)
        .map_err(|e| format!("Failed to read update signature: {e}"))?;
    Ok(text)
}

/// Downloads an update asset from an allowlisted GitHub URL to `dest_path`.
///
/// The installer is kept only if `<url>.minisig` verifies against the built-in key.
/// Streams in 64 KiB chunks, enforces a 512 MiB cap, and writes via a `.part` temporary file
/// before atomically renaming to `dest_path`.
pub fn download_update_asset(url: &str, dest_path: &Path) -> Result<u64, String> {
    let public_key = UPDATE_PUBLIC_KEY
        .ok_or_else(|| "This build has no update signing key; install manually".to_string())?;
    if !is_allowed_update_url(url) {
        return Err(format!(
            "Refusing update download from disallowed URL: {url}"
        ));
    }

    let resp = open_update_url(url)?;

    if let Some(len_str) = resp.header("Content-Length") {
        if let Ok(len) = len_str.trim().parse::<u64>() {
            if len > MAX_UPDATE_ASSET_BYTES {
                return Err(format!(
                    "Update asset exceeds maximum allowed size ({len} bytes > {MAX_UPDATE_ASSET_BYTES} bytes)"
                ));
            }
        }
    }

    if let Some(parent) = dest_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create destination directory: {e}"))?;
        }
    }

    let part_path = part_path_for(dest_path);
    let file = File::create(&part_path)
        .map_err(|e| format!("Failed to create temporary update file: {e}"))?;
    let mut writer = BufWriter::new(file);
    let mut reader = resp.into_reader();
    let mut buf = [0u8; DOWNLOAD_CHUNK_BYTES];
    let mut total_bytes: u64 = 0;

    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) => {
                drop(writer);
                let _ = fs::remove_file(&part_path);
                return Err(format!("Failed while reading update stream: {e}"));
            }
        };

        total_bytes = total_bytes.saturating_add(n as u64);
        if total_bytes > MAX_UPDATE_ASSET_BYTES {
            drop(writer);
            let _ = fs::remove_file(&part_path);
            return Err(format!(
                "Update asset exceeded maximum allowed size ({MAX_UPDATE_ASSET_BYTES} bytes)"
            ));
        }

        if let Err(e) = writer.write_all(&buf[..n]) {
            drop(writer);
            let _ = fs::remove_file(&part_path);
            return Err(format!("Failed while writing update file: {e}"));
        }
    }

    if let Err(e) = writer.flush() {
        drop(writer);
        let _ = fs::remove_file(&part_path);
        return Err(format!("Failed to flush update file: {e}"));
    }
    drop(writer);

    let verified = fetch_signature(url).and_then(|signature| {
        let data = fs::read(&part_path).map_err(|e| format!("Failed to read update: {e}"))?;
        verify_signature(&data, &signature, public_key, env!("CARGO_PKG_VERSION"))
    });
    if let Err(e) = verified {
        let _ = fs::remove_file(&part_path);
        return Err(e);
    }

    if let Err(e) = fs::rename(&part_path, dest_path) {
        let _ = fs::remove_file(&part_path);
        return Err(format!("Failed to finalize update file: {e}"));
    }

    Ok(total_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Throwaway key pair generated for this test only.
    const TEST_KEY: &str = "RWRzF2Y2Dyiehfm0FPYsfeQopHLQO2kwWduvVm/e60MNPI144+KFVKiq";
    const TEST_SIGNATURE: &str = "untrusted comment: signature from minisign secret key\nRURzF2Y2DyiehR8Rj6jQeib7Rfaf87UDeo1f9vgAJrIWPGdM+Adr+LfLK+UXr/hcmAmQ5MHk6waKrW4yEaBFgPPI9LbzEqwH/Qc=\ntrusted comment: rustwallpaper 9.9.9\ngzB6Klu5mgL6VWtWwofeNjUWvQ5lwcLRUSKXi97D+20YdAIVPMd5XASW9VpVYetlj7Ourps9oVkym8Q4Zf3UAQ==\n";

    #[test]
    fn signature_must_match_data_and_be_newer() {
        let check =
            |data: &[u8], current| verify_signature(data, TEST_SIGNATURE, TEST_KEY, current);
        assert_eq!(check(b"test payload", "2.1.0"), Ok(()));
        assert!(check(b"tampered payload", "2.1.0").is_err());
        assert!(check(b"test payload", "9.9.9").is_err());
    }

    #[test]
    fn semver_comparison_handles_prefixes_and_prereleases() {
        assert!(is_newer_version("1.0.0", "1.0.1"));
        assert!(is_newer_version("1.0.0", "v1.1.0"));
        assert!(is_newer_version("v1.2.3", "V2.0.0"));
        assert!(is_newer_version("1.2.3-beta.1", "1.2.4"));
        assert!(is_newer_version("1.2.3", "v1.2.4-rc.1+build42"));
        assert!(is_newer_version("1.2", "1.2.1"));

        assert!(!is_newer_version("1.0.0", "1.0.0"));
        assert!(!is_newer_version("v1.2.3", "1.2.3"));
        assert!(!is_newer_version("1.2.3", "1.2.3-rc.1"));
        assert!(!is_newer_version("2.0.0", "1.9.9"));
        assert!(!is_newer_version("invalid", "1.0.0"));
        assert!(!is_newer_version("1.0.0", "not-a-version"));
    }

    #[test]
    fn url_allowlist_accepts_github_https_and_rejects_others() {
        assert!(is_allowed_update_url(
            "https://github.com/hakimnouira/rust-wallpaper/releases/download/v1.2.0/RustWallpaper-Setup.exe"
        ));
        assert!(is_allowed_update_url(
            "https://api.github.com/repos/hakimnouira/rust-wallpaper/releases/latest"
        ));
        assert!(is_allowed_update_url(
            "https://objects.githubusercontent.com/github-production-release-asset-2e65be/abc"
        ));
        assert!(is_allowed_update_url(
            "https://release-assets.githubusercontent.com/some/asset"
        ));
        assert!(is_allowed_update_url(
            "https://github-releases.githubusercontent.com/some/asset"
        ));
        assert!(is_allowed_update_url(
            "https://custom-cdn.githubusercontent.com/asset.zip"
        ));

        // Reject HTTP, non-GitHub hosts, lookalikes, and credentialed URLs.
        assert!(!is_allowed_update_url(
            "http://github.com/hakimnouira/rust-wallpaper/releases/latest"
        ));
        assert!(!is_allowed_update_url(
            "https://evil.com/RustWallpaper-Setup.exe"
        ));
        assert!(!is_allowed_update_url("https://evil-github.com/asset.exe"));
        assert!(!is_allowed_update_url(
            "https://github.com.evil.com/asset.exe"
        ));
        assert!(!is_allowed_update_url(
            "https://evilgithubusercontent.com/asset.exe"
        ));
        assert!(!is_allowed_update_url(
            "https://githubusercontent.com/asset.exe"
        ));
        assert!(!is_allowed_update_url(
            "https://github.com@evil.com/asset.exe"
        ));
        assert!(!is_allowed_update_url("file:///C:/temp/setup.exe"));
        assert!(!is_allowed_update_url("not a url"));
    }

    #[test]
    fn parse_github_release_json_extracts_assets_and_update_flag() {
        let json = r#"{
            "tag_name": "v1.4.0",
            "html_url": "https://github.com/hakimnouira/rust-wallpaper/releases/tag/v1.4.0",
            "body": "Bug fixes and performance improvements.",
            "assets": [
                {
                    "name": "RustWallpaper-Portable.zip",
                    "browser_download_url": "https://github.com/hakimnouira/rust-wallpaper/releases/download/v1.4.0/RustWallpaper-Portable.zip"
                },
                {
                    "name": "RustWallpaper-Setup.exe",
                    "browser_download_url": "https://github.com/hakimnouira/rust-wallpaper/releases/download/v1.4.0/RustWallpaper-Setup.exe"
                },
                {
                    "name": "Malicious-Setup.exe",
                    "browser_download_url": "https://evil.example.com/Malicious-Setup.exe"
                }
            ]
        }"#;

        let res = parse_github_release_json(json, "1.3.0").expect("should parse valid release");
        assert!(res.update_available);
        assert_eq!(res.current_version, "1.3.0");
        assert_eq!(res.latest.version, "1.4.0");
        assert_eq!(res.latest.tag_name, "v1.4.0");
        assert_eq!(
            res.latest.html_url,
            "https://github.com/hakimnouira/rust-wallpaper/releases/tag/v1.4.0"
        );
        assert_eq!(
            res.latest.release_notes,
            "Bug fixes and performance improvements."
        );
        assert_eq!(
            res.latest.setup_asset_url.as_deref(),
            Some("https://github.com/hakimnouira/rust-wallpaper/releases/download/v1.4.0/RustWallpaper-Setup.exe")
        );
        assert_eq!(
            res.latest.zip_asset_url.as_deref(),
            Some("https://github.com/hakimnouira/rust-wallpaper/releases/download/v1.4.0/RustWallpaper-Portable.zip")
        );

        let same = parse_github_release_json(json, "1.4.0").expect("should parse same version");
        assert!(!same.update_available);
    }

    #[test]
    fn parse_github_release_json_falls_back_to_generic_setup_exe() {
        let json = r#"{
            "tag_name": "v2.0.0",
            "html_url": "https://github.com/hakimnouira/rust-wallpaper/releases/tag/v2.0.0",
            "assets": [
                {
                    "name": "MyApp-Setup-x64.exe",
                    "browser_download_url": "https://objects.githubusercontent.com/assets/MyApp-Setup-x64.exe"
                }
            ]
        }"#;

        let res = parse_github_release_json(json, "1.9.0").expect("should parse fallback setup");
        assert_eq!(
            res.latest.setup_asset_url.as_deref(),
            Some("https://objects.githubusercontent.com/assets/MyApp-Setup-x64.exe")
        );
        assert_eq!(res.latest.zip_asset_url, None);
    }
}
