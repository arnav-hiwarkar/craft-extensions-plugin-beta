use super::{
    ContributionKind as V1Kind, Header, ManifestError, Native, check_contribution, check_paths, check_why, err, invalid, manifest_text, schema_of,
};
use crate::contract::ContractRef;
use crate::id::{AppId, ExtensionId};
use crate::permission::Permission;
use crate::risk::{Risk, risk};
use crate::version::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const SCHEMA: u32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    Wasm,
    Js,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Runtime {
    pub kind: Engine,
    pub entry: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Command,
    Panel,
    Window,
    Overlay,
    Tool,
    Menu,
    Hook,
    Effect,
    Filter,
    Brush,
    Script,
    HostPlugin,
    Native,
    Preset,
    Lut,
    Font,
    Theme,
    Data,
}

impl Kind {
    pub fn is_data(self) -> bool {
        matches!(self, Self::Preset | Self::Lut | Self::Font | Self::Theme | Self::Data)
    }

    fn fields(self) -> &'static [&'static str] {
        match self {
            Self::Effect => &["cpu", "wgsl"],
            Self::Filter => &["entry", "smart"],
            Self::Script => &["entry", "dialect"],
            Self::HostPlugin => &["entry", "host"],
            Self::Native | Self::Preset | Self::Lut | Self::Font | Self::Theme | Self::Data => &[],
            Self::Command | Self::Panel | Self::Window | Self::Overlay | Self::Tool | Self::Menu | Self::Hook | Self::Brush => &["entry"],
        }
    }
}

impl From<V1Kind> for Kind {
    fn from(k: V1Kind) -> Self {
        match k {
            V1Kind::Effect => Self::Effect,
            V1Kind::Command => Self::Command,
            V1Kind::Panel => Self::Panel,
            V1Kind::Tool => Self::Tool,
            V1Kind::EventHook => Self::Hook,
            V1Kind::Preset => Self::Preset,
            V1Kind::Lut => Self::Lut,
            V1Kind::Font => Self::Font,
            V1Kind::Theme => Self::Theme,
            V1Kind::Data => Self::Data,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ScriptDialect {
    ExtendscriptAe,
    ExtendscriptPs,
    Uxp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum HostFormat {
    #[serde(rename = "8bf")]
    EightBf,
    #[serde(rename = "ae")]
    Ae,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contribution {
    pub id: String,
    pub kind: Kind,
    pub contract: ContractRef,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wgsl: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub smart: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dialect: Option<ScriptDialect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<HostFormat>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub apps: Vec<AppId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub permissions: Vec<Permission>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub optional_permissions: Vec<Permission>,
    #[serde(default)]
    pub state_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form: Option<crate::form::Form>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u32,
    pub id: ExtensionId,
    pub name: String,
    pub version: Version,
    pub license: String,
    pub source: String,
    pub summary: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<Runtime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native: Option<Native>,
    pub apps: Vec<AppId>,
    #[serde(default)]
    pub why: BTreeMap<String, String>,
    #[serde(default)]
    pub requires: BTreeMap<ExtensionId, VersionReq>,
    #[serde(default, rename = "contribution")]
    pub contributions: Vec<Contribution>,
}

impl Manifest {
    pub fn parse(bytes: &[u8]) -> Result<Self, ManifestError> {
        let text = manifest_text(bytes)?;
        match schema_of(text)? {
            SCHEMA => {
                let m: Manifest = toml::from_str(text).map_err(invalid)?;
                m.validate()?;
                Ok(m)
            }
            super::SCHEMA => super::Manifest::parse(bytes).map(Self::from),
            n => err(format!("the package uses format {n}; this app understands formats {} and {SCHEMA}", super::SCHEMA)),
        }
    }

    pub fn validate(&self) -> Result<(), ManifestError> {
        Header {
            name: &self.name,
            summary: &self.summary,
            description: &self.description,
            license: &self.license,
            source: &self.source,
            apps: &self.apps,
            tags: self.tags.len(),
            authors: self.authors.len(),
            contributions: self.contributions.len(),
            native: self.native.as_ref(),
        }
        .validate()?;
        if let Some(r) = &self.runtime {
            check_paths("runtime", std::iter::once(&r.entry))?;
        }
        let mut seen = BTreeSet::new();
        for c in &self.contributions {
            check_contribution(&c.id, &c.label, &c.apps, &self.apps, &mut seen, c.form.as_ref())?;
            self.check_kind(c)?;
            check_paths(&c.id, c.entry.iter().chain(c.cpu.iter()).chain(c.wgsl.iter()).chain(c.files.iter()))?;
        }
        check_why(&self.why, self.permissions())
    }

    fn check_kind(&self, c: &Contribution) -> Result<(), ManifestError> {
        let set = [
            ("entry", c.entry.is_some()),
            ("cpu", c.cpu.is_some()),
            ("wgsl", !c.wgsl.is_empty()),
            ("smart", c.smart),
            ("dialect", c.dialect.is_some()),
            ("host", c.host.is_some()),
        ];
        if let Some((field, _)) = set.iter().find(|(field, on)| *on && !c.kind.fields().contains(field)) {
            return err(format!("contribution {} cannot set {field}", c.id));
        }
        let missing = match c.kind {
            Kind::Effect if c.cpu.is_none() && c.wgsl.is_empty() => Some("a cpu module or wgsl shaders"),
            Kind::Script if c.dialect.is_none() || c.entry.is_none() => Some("a dialect and an entry script"),
            Kind::HostPlugin if c.host.is_none() || c.entry.is_none() => Some("a host format and an entry binary"),
            Kind::Native if self.native.is_none() => Some("a [native] helper"),
            k if k.is_data() && c.files.is_empty() => Some("files"),
            Kind::Command | Kind::Panel | Kind::Window | Kind::Overlay | Kind::Tool | Kind::Menu | Kind::Hook | Kind::Brush | Kind::Filter => {
                (c.entry.is_none() && self.runtime.is_none() && self.native.is_none()).then_some("an entry or a package runtime")
            }
            _ => None,
        };
        match missing {
            Some(what) => err(format!("contribution {} needs {what}", c.id)),
            None => Ok(()),
        }
    }

    pub fn permissions(&self) -> impl Iterator<Item = &Permission> + Clone {
        self.contributions.iter().flat_map(|c| c.permissions.iter().chain(c.optional_permissions.iter()))
    }

    pub fn kinds(&self) -> Vec<Kind> {
        let mut kinds: Vec<Kind> = self.contributions.iter().map(|c| c.kind).collect();
        if self.native.is_some() {
            kinds.push(Kind::Native);
        }
        kinds.sort();
        kinds.dedup();
        kinds
    }

    pub fn risk(&self) -> Risk {
        let permissions: Vec<Permission> = self.permissions().cloned().collect();
        risk(&permissions, &self.kinds())
    }

    pub fn contribution(&self, id: &str) -> Option<&Contribution> {
        self.contributions.iter().find(|c| c.id == id)
    }

    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).unwrap_or_default()
    }
}

impl From<super::Manifest> for Manifest {
    fn from(m: super::Manifest) -> Self {
        let runtime = m.contributions.iter().find_map(|c| c.module.clone()).map(|entry| Runtime { kind: Engine::Wasm, entry });
        let contributions = m
            .contributions
            .into_iter()
            .map(|c| {
                let kind = Kind::from(c.kind);
                let (entry, cpu) = if kind == Kind::Effect { (None, c.module) } else { (c.module, None) };
                Contribution {
                    id: c.id,
                    kind,
                    contract: c.contract,
                    label: c.label,
                    entry,
                    cpu,
                    wgsl: Vec::new(),
                    smart: false,
                    dialect: None,
                    host: None,
                    files: c.files,
                    category: c.category,
                    apps: c.apps,
                    permissions: c.permissions,
                    optional_permissions: c.optional_permissions,
                    state_version: c.state_version,
                    form: c.form,
                }
            })
            .collect();
        Self {
            schema: SCHEMA,
            id: m.id,
            name: m.name,
            version: m.version,
            license: m.license,
            source: m.source,
            summary: m.summary,
            description: m.description,
            authors: m.authors,
            tags: m.tags,
            runtime,
            native: m.native,
            apps: m.apps,
            why: m.why,
            requires: m.requires,
            contributions,
        }
    }
}
