//! Internationalization (i18n) with 6 built-in locales (`en`, `fr`, `es`, `ar`, `zh`, `ja`)
//! and runtime auto-discovery of external `locales/*.json` files so developers can add
//! new languages without recompiling.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const BUILTIN_EN: &str = include_str!("../../../locales/en.json");
const BUILTIN_FR: &str = include_str!("../../../locales/fr.json");
const BUILTIN_ES: &str = include_str!("../../../locales/es.json");
const BUILTIN_AR: &str = include_str!("../../../locales/ar.json");
const BUILTIN_ZH: &str = include_str!("../../../locales/zh.json");
const BUILTIN_JA: &str = include_str!("../../../locales/ja.json");

/// Metadata describing a translation locale.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocaleMeta {
    pub code: String,
    pub name: String,
    pub native_name: String,
    #[serde(default)]
    pub rtl: bool,
}

/// On-disk JSON format for `locales/<code >.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocaleFile {
    pub meta: LocaleMeta,
    #[serde(default)]
    pub strings: BTreeMap<String, String>,
}

/// Runtime translator supporting built-in and external JSON translation packs.
#[derive(Debug, Clone)]
pub struct Translator {
    active_code: String,
    locales: BTreeMap<String, LocaleFile>,
    search_dirs: Vec<PathBuf>,
}

impl Default for Translator {
    fn default() -> Self {
        Self::new("en", Vec::new())
    }
}

impl Translator {
    /// Creates a translator with all 6 built-in locales, then loads any external
    /// `*.json` locale files found in `search_dirs`.
    pub fn new(initial_code: &str, search_dirs: Vec<PathBuf>) -> Self {
        let mut this = Self {
            active_code: "en".to_string(),
            locales: BTreeMap::new(),
            search_dirs,
        };
        this.load_builtins();
        this.reload_external();
        let _ = this.set_language(initial_code);
        this
    }

    fn load_builtins(&mut self) {
        for raw in [
            BUILTIN_EN, BUILTIN_FR, BUILTIN_ES, BUILTIN_AR, BUILTIN_ZH, BUILTIN_JA,
        ] {
            if let Ok(parsed) = serde_json::from_str::<LocaleFile>(raw) {
                let code = parsed.meta.code.trim().to_ascii_lowercase();
                if !code.is_empty() {
                    self.locales.insert(code, parsed);
                }
            }
        }
    }

    /// Re-scans configured `search_dirs` for `*.json` locale files.
    /// External files can override built-in locales or add brand-new languages at runtime.
    pub fn reload_external(&mut self) -> usize {
        self.locales.clear();
        self.load_builtins();
        let mut loaded_external = 0usize;
        for dir in &self.search_dirs {
            loaded_external += load_locales_from_dir(dir, &mut self.locales);
        }
        if !self.locales.contains_key(&self.active_code) {
            self.active_code = "en".to_string();
        }
        loaded_external
    }

    /// Returns all available locales (English first, then sorted by code).
    pub fn available_locales(&self) -> Vec<LocaleMeta> {
        let mut out: Vec<LocaleMeta> = self.locales.values().map(|l| l.meta.clone()).collect();
        out.sort_by(|a, b| {
            let a_en = a.code.eq_ignore_ascii_case("en");
            let b_en = b.code.eq_ignore_ascii_case("en");
            b_en.cmp(&a_en).then_with(|| a.code.cmp(&b.code))
        });
        out
    }

    /// Switches active language by code (case-insensitive). Returns `true` if found.
    pub fn set_language(&mut self, code: &str) -> bool {
        let norm = code.trim().to_ascii_lowercase();
        if self.locales.contains_key(&norm) {
            self.active_code = norm;
            true
        } else {
            false
        }
    }

    pub fn current_code(&self) -> &str {
        &self.active_code
    }

    pub fn current_meta(&self) -> Option<&LocaleMeta> {
        self.locales.get(&self.active_code).map(|l| &l.meta)
    }

    pub fn is_rtl(&self) -> bool {
        self.current_meta().is_some_and(|m| m.rtl)
    }

    /// Looks up `key` in the active locale, falling back to English (`en`), then `key`.
    pub fn t<'a>(&'a self, key: &'a str) -> &'a str {
        if let Some(val) = self
            .locales
            .get(&self.active_code)
            .and_then(|l| l.strings.get(key))
            .filter(|s| !s.is_empty())
        {
            return val.as_str();
        }
        if let Some(val) = self
            .locales
            .get("en")
            .and_then(|l| l.strings.get(key))
            .filter(|s| !s.is_empty())
        {
            return val.as_str();
        }
        key
    }

    /// Returns default runtime search directories for external `locales/*.json` files:
    /// `<exe_dir>/locales`, `./locales`, and `%LOCALAPPDATA%/RustWallpaper/locales`.
    pub fn default_search_dirs() -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            if let Some(parent) = exe.parent() {
                dirs.push(parent.join("locales"));
            }
        }
        dirs.push(PathBuf::from("locales"));
        if let Some(local) =
            std::env::var_os("LOCALAPPDATA").or_else(|| std::env::var_os("APPDATA"))
        {
            dirs.push(PathBuf::from(local).join("RustWallpaper").join("locales"));
        }
        dirs
    }
}

fn load_locales_from_dir(dir: &Path, locales: &mut BTreeMap<String, LocaleFile>) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut count = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let is_json = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("json"));
        if !is_json {
            continue;
        }
        // Guard against accidentally loading huge unrelated JSON files (max 2 MiB)
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > 2 * 1024 * 1024) {
            continue;
        }
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(parsed) = serde_json::from_str::<LocaleFile>(&raw) {
                let code = parsed.meta.code.trim().to_ascii_lowercase();
                if !code.is_empty() && !parsed.strings.is_empty() {
                    locales.insert(code, parsed);
                    count += 1;
                }
            }
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_six_builtin_locales_load_and_cover_all_english_keys() {
        let tr = Translator::new("en", Vec::new());
        let codes: Vec<String> = tr.available_locales().into_iter().map(|m| m.code).collect();
        for expected in ["en", "fr", "es", "ar", "zh", "ja"] {
            assert!(
                codes.iter().any(|c| c == expected),
                "missing built-in locale {expected}"
            );
        }
        let en_keys: Vec<String> = tr.locales["en"].strings.keys().cloned().collect();
        assert!(!en_keys.is_empty());
        for lang in ["fr", "es", "ar", "zh", "ja"] {
            let map = &tr.locales[lang].strings;
            for key in &en_keys {
                assert!(
                    map.get(key).is_some_and(|v| !v.trim().is_empty()),
                    "locale '{lang}' is missing key '{key}'"
                );
            }
        }
        assert!(tr.locales["ar"].meta.rtl);
        assert!(!tr.locales["en"].meta.rtl);
    }

    #[test]
    fn external_custom_locale_is_auto_discovered_and_falls_back_to_english() {
        let dir = std::env::temp_dir().join(format!("rw_i18n_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let de_json = r#"{
            "meta": { "code": "de", "name": "German", "native_name": "Deutsch", "rtl": false },
            "strings": { "nav.settings": "Einstellungen" }
        }"#;
        std::fs::write(dir.join("de.json"), de_json).unwrap();

        let mut tr = Translator::new("de", vec![dir.clone()]);
        assert_eq!(tr.current_code(), "de");
        assert_eq!(tr.t("nav.settings"), "Einstellungen");
        // Missing key falls back cleanly to English
        assert_eq!(tr.t("nav.library"), "Library");
        assert!(tr.set_language("fr"));
        assert_eq!(tr.t("nav.settings"), "Paramètres");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
