use std::fmt;

/// What a project saves for each plugin effect, panel, tool or data blob it uses.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PluginRef {
    pub plugin: String,
    pub item: String,
    pub version: String,
}

/// A saved plugin reference as read back from a project: understood, or kept exactly as it was written.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Saved {
    Ref(PluginRef),
    Raw(String),
}

/// The kind of thing a [`PluginRef`] names, which decides what the app does when its plugin is missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ItemKind {
    Effect,
    Panel,
    Tool,
    Data,
}

/// What the app does with a saved item whose plugin is not installed. Projects always open and save without loss.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MissingPolicy {
    PassThrough,
    Hidden,
    Keep,
}

impl ItemKind {
    pub fn missing_policy(self) -> MissingPolicy {
        match self {
            ItemKind::Effect => MissingPolicy::PassThrough,
            ItemKind::Panel | ItemKind::Tool => MissingPolicy::Hidden,
            ItemKind::Data => MissingPolicy::Keep,
        }
    }
}

impl PluginRef {
    pub fn new(plugin: &str, item: &str, version: &str) -> Self {
        PluginRef { plugin: plugin.into(), item: item.into(), version: version.into() }
    }

    /// The saved form `plugin/item@version`, or `plugin/item` when the version is not known.
    pub fn to_saved(&self) -> String {
        match self.version.as_str() {
            "" => format!("{}/{}", self.plugin, self.item),
            version => format!("{}/{}@{version}", self.plugin, self.item),
        }
    }

    /// Reads a saved reference. The form written by [`PluginRef::to_saved`] always parses. An older
    /// `"{plugin}.{item}"` string is split at the longest installed plugin id it starts with; with no such id it
    /// stays [`Saved::Raw`], so it is kept and written back unchanged.
    pub fn parse_saved<'a>(saved: &str, installed: impl IntoIterator<Item = &'a str>) -> Saved {
        if let Some(found) = Self::parse_current(saved) {
            return Saved::Ref(found);
        }
        installed
            .into_iter()
            .filter(|id| saved.strip_prefix(id).and_then(|rest| rest.strip_prefix('.')).is_some_and(plain))
            .max_by_key(|id| id.len())
            .map_or_else(|| Saved::Raw(saved.into()), |id| Saved::Ref(PluginRef::new(id, &saved[id.len() + 1..], "")))
    }

    fn parse_current(saved: &str) -> Option<PluginRef> {
        let (plugin, rest) = saved.split_once('/')?;
        let (item, version) = match rest.split_once('@') {
            Some((item, version)) => (item, Some(version)),
            None => (rest, None),
        };
        (plain(plugin) && plain(item) && version.is_none_or(plain)).then(|| PluginRef::new(plugin, item, version.unwrap_or_default()))
    }
}

fn plain(part: &str) -> bool {
    !part.is_empty() && !part.contains(['/', '@'])
}

impl Saved {
    pub fn to_saved(&self) -> String {
        match self {
            Saved::Ref(found) => found.to_saved(),
            Saved::Raw(raw) => raw.clone(),
        }
    }
}

impl fmt::Display for PluginRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_saved())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INSTALLED: [&str; 3] = ["org.craftkit.glow", "org.craftkit.glow.pro", "org.craftkit.retro"];

    fn parse(saved: &str) -> Saved {
        PluginRef::parse_saved(saved, INSTALLED)
    }

    #[test]
    fn a_reference_round_trips_through_its_saved_form() {
        let glow = PluginRef::new("org.craftkit.glow", "bloom", "1.2.0");
        assert_eq!(glow.to_saved(), "org.craftkit.glow/bloom@1.2.0");
        assert_eq!(parse(&glow.to_saved()), Saved::Ref(glow));
        let unversioned = PluginRef::new("io.github.alice.tint", "warm-tint", "");
        assert_eq!(unversioned.to_saved(), "io.github.alice.tint/warm-tint");
        assert_eq!(parse("io.github.alice.tint/warm-tint"), Saved::Ref(unversioned));
    }

    #[test]
    fn a_legacy_string_splits_at_the_longest_installed_plugin_id() {
        assert_eq!(parse("org.craftkit.glow.pro.streak"), Saved::Ref(PluginRef::new("org.craftkit.glow.pro", "streak", "")));
        assert_eq!(parse("org.craftkit.glow.bloom"), Saved::Ref(PluginRef::new("org.craftkit.glow", "bloom", "")));
        assert_eq!(parse("org.craftkit.retro.crt"), Saved::Ref(PluginRef::new("org.craftkit.retro", "crt", "")));
    }

    #[test]
    fn an_unknown_or_malformed_string_is_kept_exactly() {
        for kept in ["com.gone.plugin.fx", "org.craftkit.glow.", "org.craftkit.glowing.x", "ec.blur", "/x", "a/b@", "a/b/c"] {
            let saved = parse(kept);
            assert_eq!(saved, Saved::Raw(kept.into()), "{kept}");
            assert_eq!(saved.to_saved(), kept);
        }
    }

    #[test]
    fn every_short_string_reads_back_the_same_after_saving_and_raw_ones_save_unchanged() {
        let alphabet = ['a', '.', '/', '@'];
        let installed = ["a", "a.a"];
        let mut strings = vec![String::new()];
        for _ in 0..6 {
            let longer: Vec<String> = strings.iter().flat_map(|s| alphabet.iter().map(move |c| format!("{s}{c}"))).collect();
            strings.extend(longer);
        }
        strings.sort();
        strings.dedup();
        for text in &strings {
            let saved = PluginRef::parse_saved(text, installed);
            assert_eq!(PluginRef::parse_saved(&saved.to_saved(), installed), saved, "{text}");
            if matches!(saved, Saved::Raw(_)) || text.contains('/') {
                assert_eq!(&saved.to_saved(), text);
            }
        }
    }

    #[test]
    fn each_kind_has_its_missing_policy() {
        assert_eq!(ItemKind::Effect.missing_policy(), MissingPolicy::PassThrough);
        assert_eq!(ItemKind::Panel.missing_policy(), MissingPolicy::Hidden);
        assert_eq!(ItemKind::Tool.missing_policy(), MissingPolicy::Hidden);
        assert_eq!(ItemKind::Data.missing_policy(), MissingPolicy::Keep);
    }
}
