//! The package manifest, `craft-plugin.toml`: one human-written file that is both the source manifest
//! and the manifest inside the package archive (`.craftplugin`, a zip).
//!
//! Invariants: the size is capped before parsing; unknown fields are refused (a typo must not silently
//! drop a permission); a package never states its own trust tier or catalogue status; every
//! contribution names a contract; every requested permission parses into the closed vocabulary; the
//! archive digest (recorded by the store and pinned by the catalogue) binds every byte, so the manifest
//! carries no file list.

use crate::contract::ContractRef;
use crate::id::{AppId, ExtensionId};
use crate::path::validate_path;
use crate::permission::Permission;
use crate::text::{Lines, validate_text};
use crate::version::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

pub const MANIFEST_NAME: &str = "craft-plugin.toml";
pub const PACKAGE_EXTENSION: &str = "craftplugin";
pub const MAX_MANIFEST_BYTES: usize = 128 * 1024;
pub const SCHEMA: u32 = 2;
pub const MAX_APPS: usize = 32;
pub const MAX_CONTRIBUTIONS: usize = 128;

/// What a contribution adds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ContributionKind {
    /// Pixel transform: an effect (EffectCraft), filter (PhotoCraft), image fill (FigCraft).
    Effect,
    /// A command in menus and command search; runs session code.
    Command,
    /// A dockable panel drawn by the host from a declarative tree.
    Panel,
    /// A pointer tool (begin, update, commit, cancel).
    Tool,
    /// Code that reacts to app events (needs `app.events`).
    EventHook,
    /// Data: no code runs.
    Preset,
    Lut,
    Font,
    Theme,
    Data,
}

impl ContributionKind {
    pub fn is_data(self) -> bool {
        matches!(self, Self::Preset | Self::Lut | Self::Font | Self::Theme | Self::Data)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Effect => "Effect",
            Self::Command => "Command",
            Self::Panel => "Panel",
            Self::Tool => "Tool",
            Self::EventHook => "Automation",
            Self::Preset => "Presets",
            Self::Lut => "LUTs",
            Self::Font => "Fonts",
            Self::Theme => "Theme",
            Self::Data => "Data",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contribution {
    pub id: String,
    pub kind: ContributionKind,
    pub contract: ContractRef,
    pub label: String,
    /// The wasm module (sandboxed) for code kinds; ignored for native packages.
    #[serde(default)]
    pub module: Option<String>,
    /// Data files for data kinds (relative paths inside the package).
    #[serde(default)]
    pub files: Vec<String>,
    /// Menu group / category, e.g. "Stylize".
    #[serde(default)]
    pub category: Option<String>,
    /// Restrict to these apps (default: every app listed under `[apps]` that provides the contract).
    #[serde(default)]
    pub apps: Vec<AppId>,
    /// Permissions this contribution cannot work without (granted before it can be enabled).
    #[serde(default)]
    pub permissions: Vec<Permission>,
    /// Permissions it can use when the person turns them on; off by default.
    #[serde(default)]
    pub optional_permissions: Vec<Permission>,
    /// Version of the state this contribution saves in projects; bump when the shape changes.
    #[serde(default)]
    pub state_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form: Option<crate::form::Form>,
}

impl Contribution {
    /// Whether this contribution affects rendered output (exports refuse while it is missing).
    pub fn renders(&self) -> bool {
        self.kind == ContributionKind::Effect
    }
}

/// How a native package starts its helper, per platform (`linux-x86_64`, `macos-aarch64`, `windows-x86_64` …).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Native {
    pub executables: BTreeMap<String, String>,
    #[serde(default)]
    pub mode: NativeMode,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NativeMode {
    #[default]
    Full,
    Restricted,
}

impl NativeMode {
    pub fn sentence(self) -> &'static str {
        match self {
            Self::Full => "Native: full access to your computer",
            Self::Restricted => "Native, restricted: runs its own code with no network and no access to your files outside its own folder",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Runtime<'a> {
    Data,
    Wasm(&'a str),
    Native(NativeMode),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u32,
    pub id: ExtensionId,
    pub name: String,
    pub version: Version,
    /// SPDX licence expression.
    pub license: String,
    /// Public source repository (https).
    pub source: String,
    pub summary: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Present = out-of-process native plugin with full access.
    #[serde(default)]
    pub native: Option<Native>,
    /// Apps this package supports. Each contribution's contract decides where it actually works.
    pub apps: Vec<AppId>,
    /// The author's reason for a permission, quoted under the host's own sentence. Keyed by permission text.
    #[serde(default)]
    pub why: BTreeMap<String, String>,
    /// Data packages this one needs (id -> version requirement).
    #[serde(default)]
    pub requires: BTreeMap<ExtensionId, VersionReq>,
    #[serde(default, rename = "contribution")]
    pub contributions: Vec<Contribution>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestError(pub String);

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ManifestError {}

fn err<T>(msg: impl Into<String>) -> Result<T, ManifestError> {
    Err(ManifestError(msg.into()))
}

fn local_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 48 && id.starts_with(|c: char| c.is_ascii_lowercase()) && id.chars().all(|c| matches!(c, 'a'..='z' | '0'..='9' | '-' | '_'))
}

fn invalid(e: toml::de::Error) -> ManifestError {
    ManifestError(format!("the package description is not valid: {}", e.message()))
}

fn manifest_text(bytes: &[u8]) -> Result<&str, ManifestError> {
    if bytes.len() > MAX_MANIFEST_BYTES {
        return err("the package description is too large");
    }
    std::str::from_utf8(bytes).map_err(|_| ManifestError("the package description is not text".into()))
}

fn schema_of(text: &str) -> Result<u32, ManifestError> {
    toml::from_str::<toml::Table>(text)
        .ok()
        .and_then(|t| t.get("schema").cloned())
        .and_then(|v| v.try_into().ok())
        .ok_or_else(|| ManifestError("the package description has no schema number".into()))
}

fn check_text(what: &str, s: &str, n: usize, l: Lines) -> Result<(), ManifestError> {
    validate_text(s, n, l).map_err(|e| ManifestError(format!("{what}: {e}")))
}

fn check_paths<'a>(id: &str, paths: impl Iterator<Item = &'a String>) -> Result<(), ManifestError> {
    for p in paths {
        validate_path(p).map_err(|e| ManifestError(format!("{id}: {e}")))?;
    }
    Ok(())
}

struct Header<'a> {
    name: &'a str,
    summary: &'a str,
    description: &'a str,
    license: &'a str,
    source: &'a str,
    apps: &'a [AppId],
    tags: usize,
    authors: usize,
    contributions: usize,
    native: Option<&'a Native>,
}

impl Header<'_> {
    fn validate(&self) -> Result<(), ManifestError> {
        check_text("name", self.name, 64, Lines::One)?;
        check_text("summary", self.summary, 140, Lines::One)?;
        if !self.description.is_empty() {
            check_text("description", self.description, 4000, Lines::Many)?;
        }
        if self.license.trim().is_empty() || self.license.len() > 128 {
            return err("the licence is missing");
        }
        if !self.source.starts_with("https://") || self.source.len() > 256 || self.source.contains(char::is_whitespace) {
            return err("the source must be an https link to the public repository");
        }
        if self.apps.is_empty() {
            return err("the package does not say which apps it is for");
        }
        if self.apps.len() > MAX_APPS || self.contributions > MAX_CONTRIBUTIONS || self.tags > 8 || self.authors > 16 {
            return err("the package lists too many items");
        }
        if self.contributions == 0 {
            return err("the package contributes nothing");
        }
        if self.native.is_some_and(|n| n.executables.is_empty()) {
            return err("a native package must name its helper executable");
        }
        for path in self.native.iter().flat_map(|n| n.executables.values()) {
            validate_path(path).map_err(|e| ManifestError(e.to_string()))?;
        }
        let mut apps = BTreeSet::new();
        if !self.apps.iter().all(|a| apps.insert(a)) {
            return err("an app is listed twice");
        }
        Ok(())
    }
}

fn check_contribution<'a>(
    id: &'a str,
    label: &str,
    apps: &[AppId],
    package_apps: &[AppId],
    seen: &mut BTreeSet<&'a str>,
    form: Option<&crate::form::Form>,
) -> Result<(), ManifestError> {
    if !local_id(id) || !seen.insert(id) {
        return err(format!("contribution id \"{id}\" is invalid or repeated"));
    }
    check_text("contribution label", label, 64, Lines::One)?;
    if let Some(app) = apps.iter().find(|a| !package_apps.contains(a)) {
        return err(format!("contribution {id} names app {app}, which is not under [apps]"));
    }
    if let Some(form) = form {
        form.validate().map_err(ManifestError)?;
    }
    Ok(())
}

fn check_why<'a>(why: &BTreeMap<String, String>, requested: impl Iterator<Item = &'a Permission> + Clone) -> Result<(), ManifestError> {
    for key in why.keys() {
        if !requested.clone().any(|p| p.to_string() == *key) {
            return err(format!("a reason is given for \"{key}\", which is not requested"));
        }
    }
    Ok(())
}

impl Manifest {
    /// Parses and validates untrusted manifest bytes.
    pub fn parse(bytes: &[u8]) -> Result<Self, ManifestError> {
        let text = manifest_text(bytes)?;
        let schema = schema_of(text)?;
        if schema != SCHEMA {
            return err(format!("the package uses format {schema}; this app understands format {SCHEMA}"));
        }
        let m: Manifest = toml::from_str(text).map_err(invalid)?;
        m.validate()?;
        Ok(m)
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
        let mut seen = BTreeSet::new();
        for c in &self.contributions {
            check_contribution(&c.id, &c.label, &c.apps, &self.apps, &mut seen, c.form.as_ref())?;
            let needs_code = !c.kind.is_data();
            match (needs_code, &c.module, self.native.is_some()) {
                (true, None, false) => return err(format!("contribution {} needs a module", c.id)),
                (false, Some(_), _) => return err(format!("data contribution {} cannot have code", c.id)),
                _ => {}
            }
            if c.kind == ContributionKind::Effect && c.module.is_none() {
                return err(format!("effect {} needs a sandboxed module; native helpers cannot render effects", c.id));
            }
            if c.kind.is_data() && c.files.is_empty() {
                return err(format!("data contribution {} lists no files", c.id));
            }
            check_paths(&c.id, c.module.iter().chain(c.files.iter()))?;
        }
        check_why(&self.why, self.contributions.iter().flat_map(|c| c.permissions.iter().chain(c.optional_permissions.iter())))
    }

    pub fn is_native(&self) -> bool {
        self.native.is_some()
    }

    pub fn needs_native(&self, c: &Contribution) -> bool {
        matches!(self.runtime(c), Runtime::Native(_))
    }

    pub fn native_mode(&self) -> Option<NativeMode> {
        self.native.as_ref().map(|n| n.mode)
    }

    pub fn runtime<'a>(&'a self, c: &'a Contribution) -> Runtime<'a> {
        match (&c.module, &self.native) {
            _ if c.kind.is_data() => Runtime::Data,
            (Some(module), _) => Runtime::Wasm(module),
            (None, Some(n)) => Runtime::Native(n.mode),
            (None, None) => Runtime::Data,
        }
    }

    pub fn contribution(&self, id: &str) -> Option<&Contribution> {
        self.contributions.iter().find(|c| c.id == id)
    }

    /// Contributions offered to `app` (before contract checks).
    pub fn contributions_for<'a>(&'a self, app: &'a AppId) -> impl Iterator<Item = &'a Contribution> + 'a {
        self.contributions.iter().filter(move |c| self.apps.contains(app) && (c.apps.is_empty() || c.apps.contains(app)))
    }

    /// Whether the package runs any code at all (sandboxed or native).
    pub fn has_code(&self) -> bool {
        self.native.is_some() || self.contributions.iter().any(|c| !c.kind.is_data())
    }

    /// Permissions (required, optional) for a set of enabled contributions in one app: the union.
    pub fn permissions_for(&self, app: &AppId, enabled: impl Fn(&str) -> bool) -> (Vec<Permission>, Vec<Permission>) {
        let mut req = BTreeSet::new();
        let mut opt = BTreeSet::new();
        for c in self.contributions_for(app).filter(|c| enabled(&c.id)) {
            req.extend(c.permissions.iter().cloned());
            opt.extend(c.optional_permissions.iter().cloned());
        }
        opt.retain(|p| !req.contains(p));
        (req.into_iter().collect(), opt.into_iter().collect())
    }

    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).unwrap_or_default()
    }
}

/// Per-app compatibility of one package release.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum Compat {
    Compatible,
    /// Some contributions work; the others are listed with the reason.
    Partly { unavailable: Vec<(String, String)> },
    Incompatible { reasons: Vec<String> },
}

impl Compat {
    pub fn usable(&self) -> bool {
        !matches!(self, Compat::Incompatible { .. })
    }
}

impl Manifest {
    /// Decides compatibility with one app from the contracts it provides, contribution by
    /// contribution. Never a silent half-load.
    pub fn compat(&self, app: &AppId, provided: &crate::contract::Provided) -> Compat {
        if !self.apps.contains(app) {
            return Compat::Incompatible { reasons: vec![format!("this plugin does not support {app}")] };
        }
        let mut ok = 0usize;
        let mut unavailable = Vec::new();
        for c in self.contributions_for(app) {
            if let Some((_, reason)) = provided.unsupported.iter().find(|(kind, _)| *kind == c.kind) {
                unavailable.push((c.id.clone(), reason.clone()));
                continue;
            }
            match c.contract.check(provided) {
                Some(u) => unavailable.push((c.id.clone(), u.to_string())),
                None => ok += 1,
            }
        }
        if ok == 0 {
            let mut reasons: Vec<String> = unavailable.into_iter().map(|(_, w)| w).collect();
            reasons.dedup();
            if reasons.is_empty() {
                reasons.push(format!("nothing in this plugin is for {app}"));
            }
            Compat::Incompatible { reasons }
        } else if unavailable.is_empty() {
            Compat::Compatible
        } else {
            Compat::Partly { unavailable }
        }
    }
}

pub mod v2;

#[cfg(test)]
pub(crate) mod tests;
