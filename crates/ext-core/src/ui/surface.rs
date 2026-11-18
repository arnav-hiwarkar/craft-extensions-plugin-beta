use super::menu::{Keymap, Shortcut, Target};
use super::tree::{Cursor, Node, UiError, icon_name, id, label, limits::MAX_CANVAS_SIDE};
use serde::{Deserialize, Serialize};

pub const MAX_DOCKS: usize = 16;
pub const MAX_WINDOWS: usize = 8;
pub const MAX_OVERLAYS: usize = 8;
pub const MAX_TOOLS: usize = 16;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DockSide {
    Left,
    #[default]
    Right,
    Bottom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WindowHost {
    #[default]
    CraftWindow,
    Viewport,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WindowKind {
    #[default]
    Floating,
    Palette,
    Modal,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "surface", rename_all = "kebab-case", deny_unknown_fields)]
pub enum SurfaceSpec {
    Dock {
        key: String,
        title: String,
        #[serde(default)]
        side: DockSide,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab_with: Option<String>,
    },
    Window {
        key: String,
        title: String,
        #[serde(default)]
        host: WindowHost,
        #[serde(default)]
        kind: WindowKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<[f32; 2]>,
    },
    Overlay {
        key: String,
        target: String,
    },
    Tool {
        key: String,
        label: String,
        icon: String,
        #[serde(default)]
        cursor: Cursor,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        shortcut: Option<Shortcut>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        options: Option<Box<Node>>,
    },
}

impl SurfaceSpec {
    pub fn key(&self) -> &str {
        match self {
            Self::Dock { key, .. } | Self::Window { key, .. } | Self::Overlay { key, .. } | Self::Tool { key, .. } => key,
        }
    }

    fn shortcut(&self) -> Option<&Shortcut> {
        match self {
            Self::Tool { shortcut, .. } => shortcut.as_ref(),
            Self::Dock { .. } | Self::Window { .. } | Self::Overlay { .. } => None,
        }
    }

    fn kind(&self) -> (&'static str, usize) {
        match self {
            Self::Dock { .. } => ("docked panels", MAX_DOCKS),
            Self::Window { .. } => ("windows", MAX_WINDOWS),
            Self::Overlay { .. } => ("overlays", MAX_OVERLAYS),
            Self::Tool { .. } => ("tools", MAX_TOOLS),
        }
    }

    pub fn check(&self) -> Result<(), UiError> {
        id(self.key(), "surface key")?;
        match self {
            Self::Dock { title, tab_with, .. } => {
                label(title, self.key())?;
                tab_with.as_deref().map_or(Ok(()), |t| id(t, "dock tab group"))
            }
            Self::Window { title, size, .. } => {
                label(title, self.key())?;
                if size.is_some_and(|s| !s.iter().all(|v| v.is_finite() && *v >= 64.0 && *v <= MAX_CANVAS_SIDE)) {
                    return Err(UiError(format!("window \"{}\" has an invalid size", self.key())));
                }
                Ok(())
            }
            Self::Overlay { target, .. } => id(target, "overlay target"),
            Self::Tool { label: l, icon, options, .. } => {
                label(l, self.key())?;
                icon_name(Some(icon))?;
                options.as_deref().map_or(Ok(()), Node::validate)
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PluginSurfaces {
    owner: String,
    specs: Vec<SurfaceSpec>,
}

impl PluginSurfaces {
    pub fn new(owner: &str) -> Self {
        Self { owner: owner.to_string(), specs: Vec::new() }
    }

    pub fn open(&mut self, spec: SurfaceSpec, keys: &mut Keymap) -> Result<(), UiError> {
        spec.check()?;
        let at = self.specs.iter().position(|s| s.key() == spec.key());
        match at {
            Some(i) if std::mem::discriminant(&self.specs[i]) != std::mem::discriminant(&spec) => {
                return Err(UiError(format!("surface \"{}\" is already open as another kind", spec.key())));
            }
            Some(_) => {}
            None => {
                let (what, max) = spec.kind();
                if self.specs.iter().filter(|s| std::mem::discriminant(*s) == std::mem::discriminant(&spec)).count() >= max {
                    return Err(UiError(format!("a plugin can have at most {max} {what} open")));
                }
            }
        }
        if let SurfaceSpec::Tool { key, .. } = &spec {
            keys.rebind(spec.shortcut(), &self.owner, Target::Tool(key.clone()))?;
        }
        match at {
            Some(i) => self.specs[i] = spec,
            None => self.specs.push(spec),
        }
        Ok(())
    }

    pub fn close(&mut self, key: &str, keys: &mut Keymap) -> bool {
        let Some(i) = self.specs.iter().position(|s| s.key() == key) else { return false };
        if let SurfaceSpec::Tool { key, .. } = self.specs.remove(i) {
            keys.unbind(&self.owner, &Target::Tool(key));
        }
        true
    }

    pub fn get(&self, key: &str) -> Option<&SurfaceSpec> {
        self.specs.iter().find(|s| s.key() == key)
    }

    pub fn all(&self) -> &[SurfaceSpec] {
        &self.specs
    }

    pub fn dock_tabs(&self, side: DockSide) -> Vec<Vec<&str>> {
        let mut groups: Vec<Vec<&str>> = Vec::new();
        for s in &self.specs {
            if let SurfaceSpec::Dock { key, side: sd, tab_with, .. } = s
                && *sd == side
            {
                match tab_with.as_deref().and_then(|g| groups.iter_mut().find(|keys| keys.contains(&g))) {
                    Some(keys) => keys.push(key),
                    None => groups.push(vec![key.as_str()]),
                }
            }
        }
        groups
    }
}
