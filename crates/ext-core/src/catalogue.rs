//! The signed catalogue in the `craft-plugins` format.
//!
//! `dist/index.json` lists vendors, one summary row per package and the revocations; it is signed by
//! `dist/index.json.sig`. Each row pins `dist/packages/<id>.json` by `file_sha256` and `file_size`; that
//! file lists the releases, and each release pins its `.craftplugin` assets by url, `sha256` (the
//! archive sha256) and size.
//!
//! Invariants: sizes are capped before parsing; lists are bounded; a lower serial than the last
//! accepted one, an index issued more than [`CLOCK_SKEW`] after `now` and an expired index are refused (the clock and the last
//! serial are passed in, this crate has neither).

use crate::id::{AppId, ExtensionId};
use crate::text::is_sha256_hex;
use crate::tier::{Tier, VendorTier};
use crate::version::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

pub const SCHEMA: u32 = 1;
/// How far the computer's clock may run behind the catalogue's `issued` time.
pub const CLOCK_SKEW: u64 = 60 * 60;
pub const MAX_INDEX_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_PACKAGES: usize = 20_000;
pub const MAX_PACKAGE_FILE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_RELEASES: usize = 2_000;
pub const MAX_REVOCATIONS: usize = 10_000;

/// Public keys (hex ed25519) that may sign the catalogue.
pub const TRUSTED_KEYS: &[&str] = &["d49ebfdf63910eafaaba1cf72ee2dd43f1e82b4cf8cea8c5a0ce93021c99323a"];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Vendor {
    pub login: String,
    pub github_id: u64,
    pub name: String,
    pub tier: VendorTier,
    #[serde(default)]
    pub url: Option<String>,
}

/// One package row of the index. The full release list is in the package file it pins.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PackageSummary {
    pub id: ExtensionId,
    pub name: String,
    pub summary: String,
    /// The vendor's login.
    pub vendor: String,
    pub repo: String,
    #[serde(default)]
    pub stars: u32,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub kinds: Vec<String>,
    pub apps: Vec<AppId>,
    pub native: bool,
    pub license: String,
    pub latest: Version,
    pub updated: String,
    pub file_sha256: String,
    pub file_size: u64,
    #[serde(default)]
    pub stars_date: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
}

/// What a revocation does, from mildest to strongest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "kebab-case")]
pub enum Severity {
    /// Shown to the person; nothing is refused.
    Advisory,
    /// No new installs or enables.
    BlockNew,
    /// Turned off in every app and never loaded.
    Disable,
}

/// A kill-list entry. It targets an id (optionally a version range), an archive digest, or a vendor;
/// every target given must match.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Revocation {
    #[serde(default)]
    pub id: Option<ExtensionId>,
    #[serde(default)]
    pub versions: Option<VersionReq>,
    /// The archive sha256 of a release.
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub vendor: Option<String>,
    pub severity: Severity,
    pub reason: String,
    pub date: String,
}

impl Revocation {
    /// `archive_sha256` and `vendor` are matched only when the entry names them; pass `None` when
    /// they are unknown (a file install has no vendor).
    pub fn matches(&self, id: &ExtensionId, version: Version, archive_sha256: Option<&str>, vendor: Option<&str>) -> bool {
        let id_ok = self.id.as_ref().is_none_or(|r| r == id);
        let ver_ok = self.versions.is_none_or(|r| r.matches(version));
        let dig_ok = self.sha256.as_deref().is_none_or(|d| archive_sha256.is_some_and(|a| d.eq_ignore_ascii_case(a)));
        let ven_ok = self.vendor.as_deref().is_none_or(|v| Some(v) == vendor);
        let targeted = self.id.is_some() || self.sha256.is_some() || self.vendor.is_some();
        targeted && id_ok && ver_ok && dig_ok && ven_ok
    }
}

/// The strongest revocation in `list` that matches.
pub fn strongest<'a>(
    list: &'a [Revocation],
    id: &ExtensionId,
    version: Version,
    archive_sha256: Option<&str>,
    vendor: Option<&str>,
) -> Option<&'a Revocation> {
    list.iter().filter(|r| r.matches(id, version, archive_sha256, vendor)).max_by_key(|r| r.severity)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Index {
    pub schema: u32,
    pub serial: u64,
    pub issued: u64,
    pub expires: u64,
    pub vendors: Vec<Vendor>,
    pub packages: Vec<PackageSummary>,
    #[serde(default)]
    pub revocations: Vec<Revocation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub featured: Vec<ExtensionId>,
}

/// One downloadable file of a release. `platform` is absent for a file that runs everywhere.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asset {
    #[serde(default)]
    pub platform: Option<String>,
    pub url: String,
    /// The archive sha256.
    pub sha256: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Release {
    pub version: Version,
    pub tag: String,
    pub commit: String,
    pub published: String,
    pub assets: Vec<Asset>,
    /// Plugin API level the release was built for; 0 means 1.
    #[serde(default)]
    pub api: u32,
    /// App id to version range. Empty means any app.
    #[serde(default)]
    pub apps: BTreeMap<AppId, VersionReq>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub changelog: String,
    /// The release's manifest as the catalogue recorded it, for display.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest: Option<serde_json::Value>,
}

impl Release {
    pub fn asset_for(&self, platform: &str) -> Option<&Asset> {
        self.assets.iter().find(|a| a.platform.as_deref().is_none_or(|p| p == platform))
    }

    pub fn api_level(&self) -> u32 {
        self.api.max(1)
    }

    /// Whether this release is for `app` at `app_version`.
    pub fn supports(&self, app: &AppId, app_version: Version) -> bool {
        self.apps.is_empty() || self.apps.get(app).is_some_and(|req| req.matches(app_version))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PackageFile {
    pub schema: u32,
    pub id: ExtensionId,
    pub vendor: String,
    pub releases: Vec<Release>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CatalogueError {
    TooLarge,
    NotReadable(String),
    Newer(u32),
    Expired,
    FromTheFuture,
    Rollback { serial: u64, accepted: u64 },
    TooMany,
    WrongPackage,
}

impl fmt::Display for CatalogueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => f.write_str("the catalogue is larger than allowed"),
            Self::NotReadable(e) => write!(f, "the catalogue cannot be read: {e}"),
            Self::Newer(n) => write!(f, "the catalogue uses format {n}; update the app"),
            Self::Expired => f.write_str("the catalogue is out of date and cannot authorise installs"),
            Self::FromTheFuture => f.write_str("the clock is earlier than the catalogue; check the date and time"),
            Self::Rollback { serial, accepted } => {
                write!(f, "the catalogue (serial {serial}) is older than one already seen (serial {accepted})")
            }
            Self::TooMany => f.write_str("the catalogue lists more entries than allowed"),
            Self::WrongPackage => f.write_str("the catalogue file is for a different package"),
        }
    }
}

impl std::error::Error for CatalogueError {}

impl Index {
    /// Reads a freshly fetched index. `now` is unix seconds; `accepted` the highest serial accepted.
    pub fn parse(bytes: &[u8], now: u64, accepted: u64) -> Result<Self, CatalogueError> {
        let i = Self::parse_cached(bytes)?;
        if i.serial < accepted {
            return Err(CatalogueError::Rollback { serial: i.serial, accepted });
        }
        if now >= i.expires {
            return Err(CatalogueError::Expired);
        }
        if now.saturating_add(CLOCK_SKEW) < i.issued {
            return Err(CatalogueError::FromTheFuture);
        }
        Ok(i)
    }

    /// Reads an index accepted before, ignoring the clock and serial: the offline view.
    pub fn parse_cached(bytes: &[u8]) -> Result<Self, CatalogueError> {
        if bytes.len() > MAX_INDEX_BYTES {
            return Err(CatalogueError::TooLarge);
        }
        let i: Index = serde_json::from_slice(bytes).map_err(|e| CatalogueError::NotReadable(e.to_string()))?;
        if i.schema != SCHEMA {
            return Err(CatalogueError::Newer(i.schema));
        }
        if i.packages.len() > MAX_PACKAGES || i.revocations.len() > MAX_REVOCATIONS || i.vendors.len() > MAX_PACKAGES {
            return Err(CatalogueError::TooMany);
        }
        if i.packages.iter().any(|p| !is_sha256_hex(&p.file_sha256)) {
            return Err(CatalogueError::NotReadable("a package file digest is not a sha256".into()));
        }
        Ok(i)
    }

    pub fn is_expired(&self, now: u64) -> bool {
        now >= self.expires
    }

    pub fn vendor(&self, login: &str) -> Option<&Vendor> {
        self.vendors.iter().find(|v| v.login == login)
    }

    pub fn package(&self, id: &ExtensionId) -> Option<&PackageSummary> {
        self.packages.iter().find(|p| &p.id == id)
    }

    /// The strongest revocation for this release. Pass the archive sha256 when it is known.
    pub fn revocation(&self, id: &ExtensionId, version: Version, archive_sha256: Option<&str>) -> Option<&Revocation> {
        let vendor = self.package(id).map(|p| p.vendor.as_str());
        strongest(&self.revocations, id, version, archive_sha256, vendor)
    }

    /// The tier of a package's vendor, or `Local` when the catalogue does not list it.
    pub fn tier_of(&self, id: &ExtensionId) -> Tier {
        self.package(id).and_then(|p| self.vendor(&p.vendor)).map(|v| v.tier.into()).unwrap_or(Tier::Local)
    }
}

impl PackageFile {
    pub fn parse(bytes: &[u8], expected: &ExtensionId) -> Result<Self, CatalogueError> {
        if bytes.len() > MAX_PACKAGE_FILE_BYTES {
            return Err(CatalogueError::TooLarge);
        }
        let p: PackageFile = serde_json::from_slice(bytes).map_err(|e| CatalogueError::NotReadable(e.to_string()))?;
        if p.schema != SCHEMA {
            return Err(CatalogueError::Newer(p.schema));
        }
        if &p.id != expected {
            return Err(CatalogueError::WrongPackage);
        }
        if p.releases.len() > MAX_RELEASES {
            return Err(CatalogueError::TooMany);
        }
        let mut seen = std::collections::BTreeSet::new();
        let pinned = p.releases.iter().all(|r| r.assets.iter().all(|a| is_sha256_hex(&a.sha256)));
        if !pinned || !p.releases.iter().all(|r| seen.insert(r.version)) {
            return Err(CatalogueError::WrongPackage);
        }
        Ok(p)
    }

    /// The newest release for `app` at `app_version` that is not blocked by a revocation.
    pub fn newest_for(&self, app: &AppId, app_version: Version, revoked: impl Fn(&Release) -> Option<Severity>) -> Option<&Release> {
        self.releases
            .iter()
            .filter(|r| r.supports(app, app_version))
            .filter(|r| revoked(r).is_none_or(|s| s < Severity::BlockNew))
            .max_by_key(|r| r.version)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Query<'a> {
    pub text: &'a str,
    pub app: Option<&'a AppId>,
    pub kind: Option<&'a str>,
    pub include_native: bool,
}

/// Packages matching `q`, best first: exact name, prefix, tag or word, then anywhere; ties by tier,
/// stars and id. Disabled packages are never listed.
pub fn search<'a>(index: &'a Index, q: &Query<'_>) -> Vec<&'a PackageSummary> {
    let needle = q.text.trim().to_lowercase();
    let mut hits: Vec<(u8, VendorTier, u32, &PackageSummary)> = index
        .packages
        .iter()
        .filter(|p| q.app.is_none_or(|a| p.apps.contains(a)))
        .filter(|p| q.kind.is_none_or(|k| p.kinds.iter().any(|have| have == k)))
        .filter(|p| q.include_native || !p.native)
        .filter(|p| index.revocation(&p.id, p.latest, None).is_none_or(|r| r.severity != Severity::Disable))
        .filter_map(|p| {
            let name = p.name.to_lowercase();
            let id = p.id.as_str();
            let rank = if needle.is_empty() {
                3
            } else if name == needle || id == needle {
                0
            } else if name.starts_with(&needle) || id.rsplit('.').next().is_some_and(|s| s.starts_with(&needle)) {
                1
            } else if p.tags.iter().any(|t| t.to_lowercase() == needle) || name.split_whitespace().any(|w| w.starts_with(&needle)) {
                2
            } else if p.summary.to_lowercase().contains(&needle) || id.contains(&needle) {
                3
            } else {
                return None;
            };
            let tier = index.vendor(&p.vendor).map(|v| v.tier).unwrap_or(VendorTier::Community);
            Some((rank, tier, p.stars, p))
        })
        .collect();
    hits.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(b.2.cmp(&a.2)).then(a.3.id.cmp(&b.3.id)));
    hits.into_iter().map(|h| h.3).collect()
}

#[cfg(test)]
mod tests;
