//! User presets shared by every app in the suite:
//! `<suite>/presets/<plugin-id>/<effect-id>/<name>.json`, each a JSON map of param id to value.
//!
//! Invariants: every path segment is checked before it touches the disk, so a name cannot leave its
//! folder; a save is atomic; bundled presets (from the manifest) are read-only and listed first.

use craft_plugin::{ContributedPreset, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const PRESETS_DIR: &str = "presets";
const MAX_NAME_CHARS: usize = 64;
const MAX_PRESET_BYTES: u64 = 1024 * 1024;

pub type Values = BTreeMap<String, Value>;

#[derive(Debug, thiserror::Error)]
pub enum PresetError {
    #[error("`{0}` cannot be used as a preset, plugin or effect name")]
    BadName(String),
    #[error("the preset `{0}` comes with the plugin and cannot be changed")]
    Bundled(String),
    #[error("there is no preset named `{0}`")]
    NotFound(String),
    #[error("the preset file {0} cannot be read: {1}")]
    Unreadable(PathBuf, String),
    #[error("{0}: {1}")]
    Io(PathBuf, std::io::Error),
}

/// One preset, bundled with the plugin or saved by the user.
#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    pub name: String,
    pub values: Values,
    pub bundled: bool,
}

/// The suite's user presets.
#[derive(Clone, Debug)]
pub struct Presets {
    root: PathBuf,
}

impl Presets {
    pub fn open(suite_root: &Path) -> Presets {
        Presets { root: suite_root.join(PRESETS_DIR) }
    }

    /// Bundled presets for `effect` first, in manifest order, then the user's, sorted by name.
    pub fn list(&self, plugin: &str, effect: &str, bundled: &[ContributedPreset]) -> Result<Vec<Preset>, PresetError> {
        let mut out: Vec<Preset> =
            bundled.iter().filter(|p| p.effect == effect).map(|p| Preset { name: p.name.clone(), values: p.values.clone(), bundled: true }).collect();
        out.extend(self.user(plugin, effect)?);
        Ok(out)
    }

    /// Only the user's saved presets for `effect`, sorted by name.
    pub fn user(&self, plugin: &str, effect: &str) -> Result<Vec<Preset>, PresetError> {
        let dir = self.dir(plugin, effect)?;
        let mut names: Vec<String> = match std::fs::read_dir(&dir) {
            Ok(entries) => entries
                .filter_map(|e| e.ok()?.file_name().to_str()?.strip_suffix(".json").map(str::to_string))
                .filter(|name| check(name).is_ok())
                .collect(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(PresetError::Io(dir, e)),
        };
        names.sort();
        let mut out = Vec::new();
        for name in names {
            let values = self.load(plugin, effect, &name)?;
            out.push(Preset { name, values, bundled: false });
        }
        Ok(out)
    }

    pub fn load(&self, plugin: &str, effect: &str, name: &str) -> Result<Values, PresetError> {
        let path = self.path(plugin, effect, name)?;
        let file = std::fs::File::open(&path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => PresetError::NotFound(name.to_string()),
            _ => PresetError::Io(path.clone(), e),
        })?;
        serde_json::from_reader(std::io::Read::take(file, MAX_PRESET_BYTES)).map_err(|e| PresetError::Unreadable(path, e.to_string()))
    }

    /// Saves or replaces a user preset. Refuses a name used by a bundled preset of the same effect.
    pub fn save(&self, plugin: &str, effect: &str, name: &str, values: &Values, bundled: &[ContributedPreset]) -> Result<(), PresetError> {
        if bundled.iter().any(|p| p.effect == effect && p.name == name) {
            return Err(PresetError::Bundled(name.to_string()));
        }
        let path = self.path(plugin, effect, name)?;
        let dir = self.dir(plugin, effect)?;
        let io = |e| PresetError::Io(path.clone(), e);
        std::fs::create_dir_all(&dir).map_err(io)?;
        let text = serde_json::to_vec_pretty(values).map_err(|e| PresetError::Unreadable(path.clone(), e.to_string()))?;
        let staging = dir.join(format!(".{name}.json.new"));
        std::fs::write(&staging, text).and_then(|()| std::fs::rename(&staging, &path)).map_err(io)
    }

    pub fn delete(&self, plugin: &str, effect: &str, name: &str) -> Result<(), PresetError> {
        let path = self.path(plugin, effect, name)?;
        std::fs::remove_file(&path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => PresetError::NotFound(name.to_string()),
            _ => PresetError::Io(path.clone(), e),
        })
    }

    fn dir(&self, plugin: &str, effect: &str) -> Result<PathBuf, PresetError> {
        check(plugin)?;
        check(effect)?;
        Ok(self.root.join(plugin).join(effect))
    }

    fn path(&self, plugin: &str, effect: &str, name: &str) -> Result<PathBuf, PresetError> {
        check(name)?;
        Ok(self.dir(plugin, effect)?.join(format!("{name}.json")))
    }
}

fn check(segment: &str) -> Result<(), PresetError> {
    let ok = !segment.is_empty()
        && segment.trim() == segment
        && segment.chars().count() <= MAX_NAME_CHARS
        && !segment.starts_with('.')
        && !segment.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'));
    if ok { Ok(()) } else { Err(PresetError::BadName(segment.to_string())) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preset(effect: &str, name: &str, amount: f64) -> ContributedPreset {
        ContributedPreset { effect: effect.into(), name: name.into(), values: BTreeMap::from([("amount".into(), Value::Number(amount))]) }
    }

    #[test]
    fn presets_round_trip_and_bundled_ones_come_first() {
        let suite = tempfile::tempdir().unwrap();
        let presets = Presets::open(suite.path());
        let bundled = [preset("glow", "Soft", 0.2), preset("blur", "Wide", 9.0)];
        let warm = BTreeMap::from([("amount".to_string(), Value::Number(0.7)), ("tint".to_string(), Value::Text("amber".into()))]);
        presets.save("io.github.alice.glow", "glow", "Warm", &warm, &bundled).unwrap();
        presets.save("io.github.alice.glow", "glow", "Bright", &BTreeMap::new(), &bundled).unwrap();
        assert!(suite.path().join("presets/io.github.alice.glow/glow/Warm.json").is_file());

        let listed = Presets::open(suite.path()).list("io.github.alice.glow", "glow", &bundled).unwrap();
        let names: Vec<(&str, bool)> = listed.iter().map(|p| (p.name.as_str(), p.bundled)).collect();
        assert_eq!(names, [("Soft", true), ("Bright", false), ("Warm", false)]);
        assert_eq!(presets.load("io.github.alice.glow", "glow", "Warm").unwrap(), warm);

        presets.delete("io.github.alice.glow", "glow", "Warm").unwrap();
        assert!(matches!(presets.load("io.github.alice.glow", "glow", "Warm"), Err(PresetError::NotFound(_))));
        assert_eq!(presets.list("io.github.alice.glow", "glow", &[]).unwrap().len(), 1);
        let only: Vec<String> = presets.user("io.github.alice.glow", "glow").unwrap().into_iter().map(|p| p.name).collect();
        assert_eq!(only, ["Bright"]);
    }

    #[test]
    fn bundled_names_are_read_only_and_names_cannot_escape() {
        let suite = tempfile::tempdir().unwrap();
        let presets = Presets::open(suite.path());
        let bundled = [preset("glow", "Soft", 0.2)];
        assert!(matches!(presets.save("a.b", "glow", "Soft", &BTreeMap::new(), &bundled), Err(PresetError::Bundled(_))));
        for bad in ["", "../x", "a/b", ".hidden", "c:x", " pad", "a\nb"] {
            assert!(matches!(presets.save("a.b", "glow", bad, &BTreeMap::new(), &[]), Err(PresetError::BadName(_))), "{bad:?}");
            assert!(matches!(presets.save(bad, "glow", "x", &BTreeMap::new(), &[]), Err(PresetError::BadName(_))), "{bad:?}");
        }
        assert!(matches!(presets.delete("a.b", "glow", "missing"), Err(PresetError::NotFound(_))));
    }
}
