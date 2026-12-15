# RustWallpaper Translations (`locales/`)

RustWallpaper ships with 6 built-in languages (`en`, `fr`, `es`, `ar`, `zh`, `ja`) and automatically discovers external translation files at runtime — **no recompilation required**.

## How to Add a New Language

1. Copy [`en.json`](en.json) to `<lang-code>.json` (for example `de.json`, `pt-BR.json`, `ko.json`).
2. Update the `"meta"` block:
   ```json
   "meta": {
     "code": "de",
     "name": "German",
     "native_name": "Deutsch",
     "rtl": false
   }
   ```
3. Translate the values under `"strings"`. Any omitted keys automatically fall back to English (`en.json`).
4. Test it immediately without rebuilding:
   - Drop `<lang-code>.json` into `<install-dir>\locales\` or `%LOCALAPPDATA%\RustWallpaper\locales\`,
   - Open **Settings → Language & Translations**, click **Reload Locales**, and select your new language.
5. To contribute it upstream, open a PR adding `locales/<lang-code>.json`.
