use std::collections::BTreeMap;
use std::path::Path;
use std::sync::RwLock;

use craft_plugin::Manifest;

static LOCALE: RwLock<String> = RwLock::new(String::new());

/// Sets the app's locale, such as `de` or `pt-BR`, for plugins loaded from now on. The default is `en`.
pub fn set_locale(locale: &str) {
    if let Ok(mut current) = LOCALE.write() {
        *current = locale.to_string();
    }
}

fn locale() -> String {
    LOCALE.read().map(|locale| locale.clone()).unwrap_or_default()
}

/// A plugin's string tables for the app's locale, then its language, then `en`.
#[derive(Default)]
pub(crate) struct Strings(Vec<BTreeMap<String, String>>);

impl Strings {
    /// The text for `key`, or `None` when no table has it; a `"@key"` label then shows the key itself.
    pub(crate) fn word(&self, key: &str) -> Option<&str> {
        self.0.iter().find_map(|table| table.get(key)).map(String::as_str)
    }
}

/// Reads the plugin's string tables. Returns a warning for each table that could not be read.
pub(crate) fn read(manifest: &Manifest, dir: &Path) -> (Strings, Vec<String>) {
    if manifest.strings.is_empty() {
        return (Strings::default(), Vec::new());
    }
    let locale = locale();
    let language = locale.split(['-', '_']).next().unwrap_or_default().to_string();
    let mut wanted: Vec<&str> = vec![&locale, &language, "en"];
    wanted.dedup();
    let mut warnings = Vec::new();
    let tables: Vec<BTreeMap<String, String>> = wanted
        .into_iter()
        .filter_map(|locale| manifest.strings.get(locale))
        .filter_map(|path| match read_table(&dir.join(path)) {
            Ok(table) => Some(table),
            Err(error) => {
                warnings.push(format!("string table `{path}` was not read: {error}; its labels show their keys"));
                None
            }
        })
        .collect();
    (Strings(tables), warnings)
}

fn read_table(path: &Path) -> Result<BTreeMap<String, String>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}
