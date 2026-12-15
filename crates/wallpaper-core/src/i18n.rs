//! Internationalization (i18n) with 6 built-in locales (`en`, `fr`, `es`, `ar`, `zh`, `ja`),
//! runtime auto-discovery of external `locales/*.json` files, and pure-Rust Arabic contextual
//! shaping + BiDi visual reordering for LTR UI renderers like `egui`.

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

/// On-disk JSON format for `locales/<code>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocaleFile {
    pub meta: LocaleMeta,
    #[serde(default)]
    pub strings: BTreeMap<String, String>,
}

/// Arabic Presentation Forms-B table: `(isolated, final, initial, medial)`.
/// `None` for initial/medial means the letter only connects to the preceding (right) letter.
fn arabic_forms(ch: char) -> Option<(char, char, Option<char>, Option<char>)> {
    match ch {
        '\u{0621}' => Some(('\u{FE80}', '\u{FE80}', None, None)), // ء Hamza (non-joining)
        '\u{0622}' => Some(('\u{FE81}', '\u{FE82}', None, None)), // آ Alef Madda
        '\u{0623}' => Some(('\u{FE83}', '\u{FE84}', None, None)), // أ Alef Hamza Above
        '\u{0624}' => Some(('\u{FE85}', '\u{FE86}', None, None)), // ؤ Waw Hamza
        '\u{0625}' => Some(('\u{FE87}', '\u{FE88}', None, None)), // إ Alef Hamza Below
        '\u{0626}' => Some(('\u{FE89}', '\u{FE8A}', Some('\u{FE8B}'), Some('\u{FE8C}'))), // ئ Yeh Hamza
        '\u{0627}' => Some(('\u{FE8D}', '\u{FE8E}', None, None)),                         // ا Alef
        '\u{0628}' => Some(('\u{FE8F}', '\u{FE90}', Some('\u{FE91}'), Some('\u{FE92}'))), // ب Beh
        '\u{0629}' => Some(('\u{FE93}', '\u{FE94}', None, None)), // ة Teh Marbuta
        '\u{062A}' => Some(('\u{FE95}', '\u{FE96}', Some('\u{FE97}'), Some('\u{FE98}'))), // ت Teh
        '\u{062B}' => Some(('\u{FE99}', '\u{FE9A}', Some('\u{FE9B}'), Some('\u{FE9C}'))), // ث Theh
        '\u{062C}' => Some(('\u{FE9D}', '\u{FE9E}', Some('\u{FE9F}'), Some('\u{FEA0}'))), // ج Jeem
        '\u{062D}' => Some(('\u{FEA1}', '\u{FEA2}', Some('\u{FEA3}'), Some('\u{FEA4}'))), // ح Hah
        '\u{062E}' => Some(('\u{FEA5}', '\u{FEA6}', Some('\u{FEA7}'), Some('\u{FEA8}'))), // خ Khah
        '\u{062F}' => Some(('\u{FEA9}', '\u{FEAA}', None, None)), // د Dal
        '\u{0630}' => Some(('\u{FEAB}', '\u{FEAC}', None, None)), // ذ Thal
        '\u{0631}' => Some(('\u{FEAD}', '\u{FEAE}', None, None)), // ر Reh
        '\u{0632}' => Some(('\u{FEAF}', '\u{FEB0}', None, None)), // ز Zain
        '\u{0633}' => Some(('\u{FEB1}', '\u{FEB2}', Some('\u{FEB3}'), Some('\u{FEB4}'))), // س Seen
        '\u{0634}' => Some(('\u{FEB5}', '\u{FEB6}', Some('\u{FEB7}'), Some('\u{FEB8}'))), // ش Sheen
        '\u{0635}' => Some(('\u{FEB9}', '\u{FEBA}', Some('\u{FEBB}'), Some('\u{FEBC}'))), // ص Sad
        '\u{0636}' => Some(('\u{FEBD}', '\u{FEBE}', Some('\u{FEBF}'), Some('\u{FEC0}'))), // ض Dad
        '\u{0637}' => Some(('\u{FEC1}', '\u{FEC2}', Some('\u{FEC3}'), Some('\u{FEC4}'))), // ط Tah
        '\u{0638}' => Some(('\u{FEC5}', '\u{FEC6}', Some('\u{FEC7}'), Some('\u{FEC8}'))), // ظ Zah
        '\u{0639}' => Some(('\u{FEC9}', '\u{FECA}', Some('\u{FECB}'), Some('\u{FECC}'))), // ع Ain
        '\u{063A}' => Some(('\u{FECD}', '\u{FECE}', Some('\u{FECF}'), Some('\u{FED0}'))), // غ Ghain
        '\u{0640}' => Some(('\u{0640}', '\u{0640}', Some('\u{0640}'), Some('\u{0640}'))), // ـ Tatweel
        '\u{0641}' => Some(('\u{FED1}', '\u{FED2}', Some('\u{FED3}'), Some('\u{FED4}'))), // ف Feh
        '\u{0642}' => Some(('\u{FED5}', '\u{FED6}', Some('\u{FED7}'), Some('\u{FED8}'))), // ق Qaf
        '\u{0643}' => Some(('\u{FED9}', '\u{FEDA}', Some('\u{FEDB}'), Some('\u{FEDC}'))), // ك Kaf
        '\u{0644}' => Some(('\u{FEDD}', '\u{FEDE}', Some('\u{FEDF}'), Some('\u{FEE0}'))), // ل Lam
        '\u{0645}' => Some(('\u{FEE1}', '\u{FEE2}', Some('\u{FEE3}'), Some('\u{FEE4}'))), // م Meem
        '\u{0646}' => Some(('\u{FEE5}', '\u{FEE6}', Some('\u{FEE7}'), Some('\u{FEE8}'))), // ن Noon
        '\u{0647}' => Some(('\u{FEE9}', '\u{FEEA}', Some('\u{FEEB}'), Some('\u{FEEC}'))), // ه Heh
        '\u{0648}' => Some(('\u{FEED}', '\u{FEEE}', None, None)),                         // و Waw
        '\u{0649}' => Some(('\u{FEEF}', '\u{FEF0}', None, None)), // ى Alef Maksura
        '\u{064A}' => Some(('\u{FEF1}', '\u{FEF2}', Some('\u{FEF3}'), Some('\u{FEF4}'))), // ي Yeh
        _ => None,
    }
}

fn is_arabic_diacritic(ch: char) -> bool {
    matches!(ch, '\u{064B}'..='\u{065F}' | '\u{0670}')
}

fn is_arabic_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{0600}'..='\u{06FF}' | '\u{0750}'..='\u{077F}' | '\u{FB50}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}'
    )
}

fn lam_alef_ligature(alef: char, join_prev: bool) -> Option<char> {
    match (alef, join_prev) {
        ('\u{0622}', false) => Some('\u{FEF5}'),
        ('\u{0622}', true) => Some('\u{FEF6}'),
        ('\u{0623}', false) => Some('\u{FEF7}'),
        ('\u{0623}', true) => Some('\u{FEF8}'),
        ('\u{0625}', false) => Some('\u{FEF9}'),
        ('\u{0625}', true) => Some('\u{FEFA}'),
        ('\u{0627}', false) => Some('\u{FEFB}'),
        ('\u{0627}', true) => Some('\u{FEFC}'),
        _ => None,
    }
}

fn connects_left(ch: char) -> bool {
    arabic_forms(ch).is_some_and(|(_, _, init, _)| init.is_some())
}

fn connects_right(ch: char) -> bool {
    ch != '\u{0621}' && arabic_forms(ch).is_some()
}

fn mirror_bracket(ch: char) -> char {
    match ch {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        _ => ch,
    }
}

/// Applies Arabic contextual letter shaping (Presentation Forms-B + Lam-Alef ligatures)
/// and visual RTL reordering so an LTR renderer (`egui`) displays connected, properly
/// ordered Arabic while keeping embedded Latin/numeric runs readable left-to-right.
pub fn shape_arabic_for_ltr_renderer(input: &str) -> String {
    if !input.chars().any(is_arabic_char) {
        return input.to_string();
    }

    input
        .split('\n')
        .map(shape_arabic_line)
        .collect::<Vec<_>>()
        .join("\n")
}

fn shape_arabic_line(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut shaped: Vec<char> = Vec::with_capacity(chars.len());

    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        if is_arabic_diacritic(ch) {
            // Skip combining marks in LTR bitmap glyph renderers that don't anchor diacritics
            i += 1;
            continue;
        }

        // Find previous non-diacritic character
        let prev = {
            let mut p = i;
            let mut found = None;
            while p > 0 {
                p -= 1;
                if !is_arabic_diacritic(chars[p]) {
                    found = Some(chars[p]);
                    break;
                }
            }
            found
        };

        // Find next non-diacritic character index
        let next_idx = {
            let mut n = i + 1;
            while n < chars.len() && is_arabic_diacritic(chars[n]) {
                n += 1;
            }
            if n < chars.len() {
                Some(n)
            } else {
                None
            }
        };

        let join_prev = prev.is_some_and(connects_left);

        // Handle Lam + Alef ligature
        if ch == '\u{0644}' {
            if let Some(ni) = next_idx {
                if let Some(lig) = lam_alef_ligature(chars[ni], join_prev) {
                    shaped.push(lig);
                    i = ni + 1;
                    continue;
                }
            }
        }

        if let Some((iso, fin, init, med)) = arabic_forms(ch) {
            let join_next = next_idx.is_some_and(|ni| connects_right(chars[ni]));
            let glyph = match (join_prev, join_next) {
                (true, true) => med.unwrap_or(fin),
                (true, false) => fin,
                (false, true) => init.unwrap_or(iso),
                (false, false) => iso,
            };
            shaped.push(glyph);
        } else {
            shaped.push(ch);
        }
        i += 1;
    }

    // Visual RTL reordering for LTR renderer:
    // Segment into LTR tokens (ASCII letters/digits + internal '.', '-', '_', '+', '/', ':')
    // vs RTL/neutral tokens, then reverse overall order while preserving LTR token internals.
    let mut tokens: Vec<(bool, String)> = Vec::new(); // (is_ltr, text)
    let mut cur = String::new();
    let mut cur_ltr: Option<bool> = None;

    for ch in shaped {
        let is_ltr_char = ch.is_ascii_alphanumeric();
        let is_rtl_char = is_arabic_char(ch);
        let target_ltr = if is_ltr_char {
            true
        } else if is_rtl_char {
            false
        } else {
            matches!(ch, '.' | '_' | '/' | '-' | '+') && cur_ltr == Some(true)
        };

        if cur_ltr == Some(target_ltr) {
            cur.push(ch);
        } else {
            if !cur.is_empty() {
                tokens.push((cur_ltr.unwrap_or(false), std::mem::take(&mut cur)));
            }
            cur_ltr = Some(target_ltr);
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        tokens.push((cur_ltr.unwrap_or(false), cur));
    }

    // Merge adjacent LTR tokens separated only by single ASCII spaces (e.g. "Rust Wallpaper", "15 FPS")
    let mut merged: Vec<(bool, String)> = Vec::new();
    let mut idx = 0usize;
    while idx < tokens.len() {
        if tokens[idx].0
            && idx + 2 < tokens.len()
            && !tokens[idx + 1].0
            && tokens[idx + 1].1 == " "
            && tokens[idx + 2].0
        {
            let mut combined = tokens[idx].1.clone();
            while idx + 2 < tokens.len()
                && !tokens[idx + 1].0
                && tokens[idx + 1].1 == " "
                && tokens[idx + 2].0
            {
                combined.push(' ');
                combined.push_str(&tokens[idx + 2].1);
                idx += 2;
            }
            merged.push((true, combined));
            idx += 1;
        } else {
            merged.push(tokens[idx].clone());
            idx += 1;
        }
    }

    let mut out = String::with_capacity(line.len() * 2);
    for (is_ltr, tok) in merged.into_iter().rev() {
        if is_ltr {
            out.push_str(&tok);
        } else {
            for c in tok.chars().rev() {
                out.push(mirror_bracket(c));
            }
        }
    }
    out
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

    fn insert_locale(&mut self, mut parsed: LocaleFile) {
        let code = parsed.meta.code.trim().to_ascii_lowercase();
        if code.is_empty() {
            return;
        }
        if parsed.meta.rtl {
            parsed.meta.native_name = shape_arabic_for_ltr_renderer(&parsed.meta.native_name);
            for val in parsed.strings.values_mut() {
                *val = shape_arabic_for_ltr_renderer(val);
            }
        }
        self.locales.insert(code, parsed);
    }

    fn load_builtins(&mut self) {
        for raw in [
            BUILTIN_EN, BUILTIN_FR, BUILTIN_ES, BUILTIN_AR, BUILTIN_ZH, BUILTIN_JA,
        ] {
            if let Ok(parsed) = serde_json::from_str::<LocaleFile>(raw) {
                self.insert_locale(parsed);
            }
        }
    }

    /// Re-scans configured `search_dirs` for `*.json` locale files.
    /// External files can override built-in locales or add brand-new languages at runtime.
    pub fn reload_external(&mut self) -> usize {
        self.locales.clear();
        self.load_builtins();
        let mut loaded_external = 0usize;
        let dirs = self.search_dirs.clone();
        for dir in &dirs {
            for parsed in load_locales_from_dir(dir) {
                self.insert_locale(parsed);
                loaded_external += 1;
            }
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

fn load_locales_from_dir(dir: &Path) -> Vec<LocaleFile> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut loaded = Vec::new();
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
                    loaded.push(parsed);
                }
            }
        }
    }
    loaded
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
    fn arabic_shaper_connects_forms_and_preserves_embedded_ltr() {
        let shaped = shape_arabic_for_ltr_renderer("العربية");
        // Should contain presentation forms (U+FE70..=U+FEFC) and visual reversal (ends with Alef \u{FE8D})
        assert!(shaped.ends_with('\u{FE8D}'));
        assert!(shaped.starts_with('\u{FE94}')); // final Teh Marbuta on visual left

        let mixed = shape_arabic_for_ltr_renderer("حول Rust Wallpaper");
        assert!(mixed.contains("Rust Wallpaper"));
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
