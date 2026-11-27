//! The installed plugins and per-app consents.
//!
//! Every installed release is an immutable folder `<plugins>/<id>/<digest>/` named by its bundle digest,
//! published by one rename from `<plugins>/.tmp/`. Each app's consent names the digest it approved, so
//! nothing is ever swapped: an update is a new folder, and an app moves to it only under its state lock
//! after the new folder's own manifest is checked. Running apps hold a lease on every folder they load;
//! garbage collection skips leased, referenced and current folders.
//!
//! Invariants: an install enables nothing; approval is bound to the bundle digest; a version asking for
//! more permissions waits for consent again; a file never replaces a store install; a revoked plugin is
//! refused at install, enable and load.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use craft_plugin::{MANIFEST_FILE, Manifest, ManifestError, Permission, RunMode, native_target};

use craft_ext_core::catalogue::{Revocation, Severity, strongest};
use craft_ext_core::id::ExtensionId;
use craft_ext_core::version::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::package::{self, PackageError};

pub const PLUGINS_DIR: &str = "plugins";
pub const APPS_DIR: &str = "apps";
pub const GENERATION_FILE: &str = "generation";
/// `<suite>/downloads/`: every release archive the manager downloaded, kept for rollback.
pub const DOWNLOADS_DIR: &str = "downloads";
/// `<suite>/catalogue/`: the verified catalogue cache.
pub const CATALOGUE_DIR: &str = "catalogue";
const ORIGINS_DIR: &str = ".origins";
const ORIGIN_FILE: &str = ".origin.json";
const LEASES_DIR: &str = ".leases";
const CURRENT_FILE: &str = ".current";
const TMP_DIR: &str = ".tmp";
const CONVERTING_DIR: &str = ".convert-";
const STATE_FILE: &str = "state.json";
const STATE_LOCK: &str = "state.lock";
const RUNS_DIR: &str = ".runs";
const SNAPSHOTS_DIR: &str = ".snapshots";
const UNCLEAN_EXIT: &str = "the app closed unexpectedly while it ran unsandboxed";
const DATA_DIR: &str = ".data";
const UNPACKING_DIR: &str = ".unpacking";
const INSTALLING_DIR: &str = ".installing-";
const REPLACED_DIR: &str = ".replaced-";
const INSTALL_LOCK: &str = ".install.lock";
const DIGEST_LEN: usize = 64;

/// The plugins folder that owns `data_folder` (the parent of `.data`).
pub fn install_root(data_folder: &Path) -> Option<&Path> {
    data_folder.file_name().is_some_and(|name| name == DATA_DIR).then(|| data_folder.parent()).flatten()
}

#[derive(Debug, thiserror::Error)]
pub enum BundleError {
    #[error("{0}: {1}")]
    Io(PathBuf, std::io::Error),
    #[error(transparent)]
    Manifest(#[from] ManifestError),
    #[error("this plugin has no build for {0}")]
    NoBuildForThisMachine(String),
    #[error("plugin `{0}` is not installed")]
    NotInstalled(String),
    #[error(transparent)]
    Package(#[from] PackageError),
    #[error("plugin `{0}` has no build for this machine, so it cannot run unsandboxed")]
    NoNativeBuild(String),
    #[error("the plugin's entry file {0} is missing")]
    MissingEntry(PathBuf),
    #[error("the plugin lists the LUT file {0}, but it is missing")]
    MissingLut(PathBuf),
    #[error("{0}")]
    Rejected(String),
    #[error(
        "plugin `{0}` version {1} is already approved with different files; give this build a new version number or remove the installed one first"
    )]
    VersionReused(String, String),
    #[error("plugin `{0}` was installed from the store; remove it before installing it from a file")]
    WouldReplaceStorePackage(String),
    #[error("plugin `{0}` cannot be used: {1}")]
    Refused(String, Refusal),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("it has not been approved yet")]
    NotApproved,
    #[error("it is turned off")]
    Disabled,
    #[error("it was turned off because {0}")]
    Quarantined(String),
    #[error("it asks for more permissions than you approved")]
    Wider,
    #[error("its files changed since you approved them ({0})")]
    Changed(String),
    #[error("{}", revoked_text(*.0))]
    Revoked(Severity),
    #[error("its id `{0}` cannot be checked against the store's withdrawals")]
    Unchecked(String),
}

fn revoked_text(severity: Severity) -> &'static str {
    match severity {
        Severity::Advisory => "the store warns about it",
        Severity::BlockNew => "the store withdrew it, so it cannot be installed or turned on",
        Severity::Disable => "the store withdrew it and turned it off everywhere",
    }
}

/// Where an installed plugin came from, kept inside its digest folder (outside the digest) so the
/// bytes and their origin are published by one rename and read from the same folder.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Origin {
    pub source: Source,
    /// The sha256 of the downloaded `.craftplugin` file, for a store install.
    #[serde(default)]
    pub archive_sha256: Option<String>,
    /// The catalogue vendor login, for a store install.
    #[serde(default)]
    pub vendor: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    File,
    Store,
}

impl Origin {
    pub fn file() -> Origin {
        Origin { source: Source::File, archive_sha256: None, vendor: None }
    }

    /// A release downloaded from the catalogue with this archive sha256, from this vendor.
    pub fn store(archive_sha256: &str, vendor: &str) -> Origin {
        Origin { source: Source::Store, archive_sha256: Some(archive_sha256.to_ascii_lowercase()), vendor: Some(vendor.to_string()) }
    }
}

/// A running app's claim on one digest folder: a locked file under `<digest>/.leases/`. Garbage
/// collection never removes a folder while a lease on it is held. Released on drop.
#[derive(Debug)]
pub struct Lease {
    path: PathBuf,
    _file: File,
}

impl PartialEq for Lease {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Bundle {
    pub dir: PathBuf,
    pub manifest: Manifest,
    pub mode: RunMode,
    protected_paths: Option<Vec<PathBuf>>,
    roots: Option<Roots>,
    quarantine: Option<Quarantine>,
    lease: Option<Arc<Lease>>,
}

/// The folders a registry designates for a running bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Roots {
    /// The plugins folder: the one protected folder a plugin's digest folder and data folder may sit inside.
    pub plugins: PathBuf,
}

impl Bundle {
    pub fn open(dir: &Path) -> Result<Bundle, BundleError> {
        let file = dir.join(MANIFEST_FILE);
        let text = std::fs::read_to_string(&file).map_err(|e| BundleError::Io(file, e))?;
        let manifest = Manifest::parse(&text)?;
        Ok(Bundle::new(dir, manifest))
    }

    fn new(dir: &Path, manifest: Manifest) -> Bundle {
        let mode = manifest.mode(false);
        Bundle { dir: dir.to_path_buf(), manifest, mode, protected_paths: None, roots: None, quarantine: None, lease: None }
    }

    pub fn protected_paths(&self) -> Option<&[PathBuf]> {
        self.protected_paths.as_deref()
    }

    /// The registry-designated folders, for a bundle from [`Registry::running`].
    pub fn roots(&self) -> Option<&Roots> {
        self.roots.as_ref()
    }

    /// Whether this bundle carries a lease on its digest folder (from [`Registry::approved`]).
    pub fn leased(&self) -> bool {
        self.lease.is_some()
    }

    /// The digest this bundle's folder is named by, for a folder in a registry.
    pub fn folder_digest(&self) -> Option<String> {
        self.dir.file_name().and_then(|name| name.to_str()).filter(|name| is_digest(name)).map(str::to_string)
    }

    pub fn quarantine(&self, reason: &str) -> Result<(), BundleError> {
        let Some(approval) = &self.quarantine else { return Ok(()) };
        let mut registry = Registry::with_dirs(approval.root.clone(), approval.state.clone(), approval.generation.clone(), None);
        registry.update(|consents| {
            if let Some(consent) = consents.get_mut(&approval.id)
                && consent.approved.as_ref() == Some(&approval.bundle)
                && consent.quarantined.is_none()
            {
                consent.quarantined = Some(reason.to_owned());
            }
            Ok(())
        })
    }

    pub fn manifest_of(source: &Path) -> Result<Manifest, BundleError> {
        if source.is_file() {
            return Ok(Manifest::parse(&package::manifest_text(source)?)?);
        }
        Bundle::open(source).map(|bundle| bundle.manifest)
    }

    pub fn with_mode(mut self, mode: RunMode) -> Bundle {
        self.mode = mode;
        self
    }

    /// The bundle digest: sha256 of the sorted file table (path, size and bytes of every file).
    /// Consent is bound to it. Not the archive sha256 the catalogue pins.
    pub fn digest(&self) -> Result<String, BundleError> {
        read_files(&self.dir, None).map(|(digest, _)| digest)
    }

    pub fn read(dir: &Path) -> Result<(Bundle, String), BundleError> {
        let (digest, text) = read_files(dir, Some(MANIFEST_FILE))?;
        let text = text.ok_or_else(|| BundleError::Io(dir.join(MANIFEST_FILE), std::io::ErrorKind::NotFound.into()))?;
        let text =
            String::from_utf8(text).map_err(|e| BundleError::Io(dir.join(MANIFEST_FILE), std::io::Error::new(std::io::ErrorKind::InvalidData, e)))?;
        let manifest = Manifest::parse(&text)?;
        Ok((Bundle::new(dir, manifest), digest))
    }

    /// The entry file's bytes, only if the bundle still has the digest it was started with.
    pub fn entry_if_unchanged(&self, digest: &str) -> Result<Vec<u8>, String> {
        let entry = self.manifest.entry_file(self.mode).ok_or_else(|| BundleError::NoBuildForThisMachine(native_target()).to_string())?;
        match read_files(&self.dir, Some(entry)).map_err(|e| e.to_string())? {
            (found, Some(bytes)) if found == digest => Ok(bytes),
            (_, Some(_)) => Err("the plugin's files changed since it was started; turn it off and on again".into()),
            (_, None) => Err(format!("{}: the entry file is missing", self.dir.join(entry).display())),
        }
    }

    fn has_file(&self, relative: &str) -> bool {
        let mut files = Vec::new();
        list_files(&self.dir, "", &mut files).is_ok() && files.iter().any(|file| file == relative)
    }

    pub fn entry_path(&self) -> Result<PathBuf, BundleError> {
        self.manifest.entry_file(self.mode).map(|file| self.dir.join(file)).ok_or_else(|| BundleError::NoBuildForThisMachine(native_target()))
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Consent {
    pub enabled: bool,
    #[serde(default)]
    pub granted: BTreeSet<Permission>,
    #[serde(default)]
    pub unsandboxed: Option<String>,
    pub approved: Option<Approved>,
    pub quarantined: Option<String>,
}

impl Consent {
    /// Whether this consent already allows `manifest`: every permission granted, and full access chosen
    /// when the plugin has only a native build.
    pub fn covers(&self, manifest: &Manifest) -> bool {
        manifest.permissions.is_subset(&self.granted) && (!needs_native(manifest) || self.unsandboxed.is_some())
    }
}

fn needs_native(manifest: &Manifest) -> bool {
    !manifest.has_wasm() && !manifest.is_data_only()
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Approved {
    pub version: String,
    pub digest: String,
}

#[derive(Debug, Clone, PartialEq)]
struct Quarantine {
    root: PathBuf,
    state: PathBuf,
    generation: PathBuf,
    id: String,
    bundle: Approved,
}

pub struct ApprovedBundle {
    pub grants: BTreeSet<Permission>,
    pub digest: String,
    pub bundle: Bundle,
}

type Consents = BTreeMap<String, Consent>;

/// The installed plugins and one app's consents.
pub struct Registry {
    root: PathBuf,
    state: PathBuf,
    generation: PathBuf,
    apps: Option<PathBuf>,
    consents: Consents,
    revocations: Vec<Revocation>,
    run: Option<(PathBuf, File)>,
}

impl Registry {
    /// A single-app plugin folder: bundles and consents both in `root`.
    pub fn open(root: &Path) -> Registry {
        Registry::with_dirs(root.to_path_buf(), root.to_path_buf(), root.join(GENERATION_FILE), None)
    }

    /// The suite store as app `app_id`: bundles in `<suite>/plugins/<id>/<digest>/`, this app's consents in
    /// `<suite>/apps/<app_id>/state.json`, and `<suite>/generation` bumped on every change.
    pub fn for_app(suite_root: &Path, app_id: &str) -> Registry {
        let apps = suite_root.join(APPS_DIR);
        Registry::with_dirs(suite_root.join(PLUGINS_DIR), apps.join(app_id), suite_root.join(GENERATION_FILE), Some(apps))
    }

    fn with_dirs(root: PathBuf, state: PathBuf, generation: PathBuf, apps: Option<PathBuf>) -> Registry {
        let consents = read_state(&state);
        let registry = Registry { root, state, generation, apps, consents, revocations: Vec::new(), run: None };
        if registry.needs_tidy() {
            let _ = registry.lock_installs();
        }
        registry
    }

    fn needs_tidy(&self) -> bool {
        let Ok(entries) = std::fs::read_dir(&self.root) else { return false };
        entries.filter_map(|entry| entry.ok()).any(|entry| {
            let (name, path) = (entry.file_name().to_string_lossy().into_owned(), entry.path());
            if name == TMP_DIR {
                return std::fs::read_dir(&path).is_ok_and(|mut inside| inside.next().is_some());
            }
            name == ORIGINS_DIR
                || [CONVERTING_DIR, REPLACED_DIR, INSTALLING_DIR, UNPACKING_DIR].iter().any(|prefix| name.starts_with(prefix))
                || (!name.starts_with('.') && path.join(MANIFEST_FILE).is_file())
        })
    }

    /// The folder that holds the plugin bundles.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Grows on every install, uninstall and consent change by any app sharing the store.
    pub fn generation(&self) -> u64 {
        std::fs::read_to_string(&self.generation).ok().and_then(|text| text.trim().parse().ok()).unwrap_or(0)
    }

    fn bump_generation(&self) -> Result<(), BundleError> {
        let lock = self.generation.with_extension("lock");
        let parent = self.generation.parent().unwrap_or(Path::new("."));
        let held = std::fs::create_dir_all(parent)
            .and_then(|()| File::create(&lock))
            .and_then(|held| held.lock().map(|()| held))
            .map_err(|e| BundleError::Io(lock, e))?;
        let staging = self.generation.with_extension("new");
        let next = self.generation().saturating_add(1).to_string();
        std::fs::write(&staging, next)
            .and_then(|()| std::fs::rename(&staging, &self.generation))
            .map_err(|e| BundleError::Io(self.generation.clone(), e))?;
        drop(held);
        Ok(())
    }

    /// Files and folders a plugin must never reach as user files: the consents of every app, the
    /// suite's downloads and catalogue cache, the generation counter and the whole plugins folder, which
    /// holds every digest folder, origin record, lease, temporary folder and data folder, including ones
    /// created later. A plugin reaches its own data folder only through its data root, and a sandbox lets
    /// it through by skipping the protected folders that contain that data folder.
    pub fn protected_paths(&self, _id: &str) -> Vec<PathBuf> {
        let mut paths = match &self.apps {
            Some(apps) => {
                let suite = apps.parent().unwrap_or(apps);
                vec![apps.clone(), suite.join(DOWNLOADS_DIR), suite.join(CATALOGUE_DIR)]
            }
            None => [STATE_FILE, STATE_LOCK, RUNS_DIR].iter().map(|name| self.state.join(name)).collect(),
        };
        paths.push(self.generation.clone());
        paths.push(self.generation.with_extension("lock"));
        paths.push(self.generation.with_extension("new"));
        if self.apps.is_none() {
            paths.push(self.state.join(format!("{STATE_FILE}.new")));
        }
        paths.push(self.root.clone());
        paths.sort();
        paths.dedup();
        paths
    }

    /// The origin of the current version of `id`.
    pub fn origin(&self, id: &str) -> Option<Origin> {
        origin_in(&self.folder(id, &self.current_digest(id)?))
    }

    fn legacy_origin(&self, id: &str) -> PathBuf {
        self.root.join(ORIGINS_DIR).join(format!("{id}.json"))
    }

    /// Uses these revocations (from the verified catalogue cache) at install, enable and load.
    pub fn set_revocations(&mut self, revocations: Vec<Revocation>) {
        self.revocations = revocations;
    }

    /// The strongest revocation for this installed or incoming manifest, with the current version's origin.
    pub fn revocation(&self, manifest: &Manifest) -> Option<&Revocation> {
        self.revocation_with(manifest, &self.origin(&manifest.id).unwrap_or_else(Origin::file))
    }

    /// The strongest revocation for this installed bundle, with the origin kept in its own folder.
    pub fn revocation_of(&self, bundle: &Bundle) -> Option<&Revocation> {
        self.revocation_with(&bundle.manifest, &origin_in(&bundle.dir).unwrap_or_else(Origin::file))
    }

    /// A version that does not parse matches every version range.
    fn revocation_with(&self, manifest: &Manifest, origin: &Origin) -> Option<&Revocation> {
        let id = ExtensionId::new(&manifest.id).ok()?;
        let (sha, vendor) = (origin.archive_sha256.as_deref(), origin.vendor.as_deref());
        match Version::parse(&manifest.version) {
            Ok(version) => strongest(&self.revocations, &id, version, sha, vendor),
            Err(_) => self
                .revocations
                .iter()
                .filter(|r| Revocation { versions: None, ..(*r).clone() }.matches(&id, Version::new(0, 0, 0), sha, vendor))
                .max_by_key(|r| r.severity),
        }
    }

    fn refuse_revoked(&self, manifest: &Manifest, origin: &Origin, from: Severity) -> Result<(), Refusal> {
        if ExtensionId::new(&manifest.id).is_err() {
            return Err(Refusal::Unchecked(manifest.id.clone()));
        }
        match self.revocation_with(manifest, origin) {
            Some(r) if r.severity >= from => Err(Refusal::Revoked(r.severity)),
            _ => Ok(()),
        }
    }

    fn folder(&self, id: &str, digest: &str) -> PathBuf {
        self.root.join(id).join(digest)
    }

    fn current_digest(&self, id: &str) -> Option<String> {
        let text = std::fs::read_to_string(self.root.join(id).join(CURRENT_FILE)).ok()?;
        Some(text.trim().to_string()).filter(|digest| is_digest(digest))
    }

    fn digests(&self, id: &str) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(self.root.join(id)) else { return Vec::new() };
        let mut found: Vec<String> = entries
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| is_digest(name))
            .collect();
        found.sort();
        found
    }

    fn installed(&self, id: &str) -> bool {
        self.current_digest(id).is_some()
    }

    /// The installed ids, sorted: every plugin folder with a current version.
    fn ids(&self) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(&self.root) else { return Vec::new() };
        let mut ids: Vec<String> = entries
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|name| !name.starts_with('.') && self.installed(name))
            .collect();
        ids.sort();
        ids
    }

    /// The version of `id` the store offers: the one installed last, or the one a rollback chose.
    pub fn current(&self, id: &str) -> Option<Bundle> {
        Bundle::open(&self.folder(id, &self.current_digest(id)?)).ok()
    }

    /// Every installed version of `id`, oldest first.
    pub fn versions(&self, id: &str) -> Vec<Bundle> {
        let mut found: Vec<(Option<Version>, SystemTime, Bundle)> = self
            .digests(id)
            .iter()
            .filter_map(|digest| Bundle::open(&self.folder(id, digest)).ok())
            .map(|bundle| {
                let made = std::fs::metadata(&bundle.dir).and_then(|m| m.modified()).unwrap_or(UNIX_EPOCH);
                (Version::parse(&bundle.manifest.version).ok(), made, bundle)
            })
            .collect();
        found.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
        found.into_iter().map(|(_, _, bundle)| bundle).collect()
    }

    /// The installed version of `id` with this bundle digest.
    pub fn version(&self, id: &str, digest: &str) -> Result<Bundle, BundleError> {
        if !is_digest(digest) {
            return Err(BundleError::NotInstalled(id.to_string()));
        }
        Bundle::open(&self.folder(id, digest)).map_err(|_| BundleError::NotInstalled(id.to_string()))
    }

    /// The version of `id` this app loads: the one it approved while that is installed, otherwise the
    /// current one.
    pub fn bundle(&self, id: &str) -> Option<Bundle> {
        let approved = self.consents.get(id).and_then(|consent| consent.approved.as_ref()).map(|approved| self.folder(id, &approved.digest));
        approved.and_then(|dir| Bundle::open(&dir).ok()).or_else(|| self.current(id))
    }

    /// The current version of `id`, when this app approved another one and its consent does not cover the
    /// current one: an update waiting for this app's approval.
    pub fn pending(&self, id: &str) -> Option<Bundle> {
        let consent = self.consents.get(id)?;
        let approved = consent.approved.as_ref()?;
        let current = self.current(id)?;
        (current.folder_digest().as_deref() != Some(approved.digest.as_str()) && !consent.covers(&current.manifest)).then_some(current)
    }

    /// One bundle per installed plugin, the version this app loads (see [`Registry::bundle`]), sorted by id.
    pub fn bundles(&self) -> Vec<Result<Bundle, BundleError>> {
        self.ids()
            .iter()
            .map(|id| {
                let approved = self.consents.get(id).and_then(|consent| consent.approved.as_ref());
                let digest = approved.map(|a| a.digest.clone()).filter(|digest| is_digest(digest) && self.folder(id, digest).is_dir());
                let digest = digest.or_else(|| self.current_digest(id)).unwrap_or_default();
                Bundle::open(&self.folder(id, &digest))
            })
            .collect()
    }

    pub fn consent(&self, id: &str) -> Option<&Consent> {
        self.consents.get(id)
    }

    pub fn mode(&self, manifest: &Manifest) -> RunMode {
        let chosen = self.consents.get(&manifest.id).is_some_and(|consent| consent.unsandboxed.as_ref() == Some(&manifest.version));
        manifest.mode(chosen)
    }

    pub fn grants(&self, bundle: &Bundle) -> Result<BTreeSet<Permission>, Refusal> {
        self.approved(bundle).map(|approved| approved.grants)
    }

    /// The load check: approved in this app, enabled, not quarantined or revoked, and `bundle` is the
    /// digest folder this app approved with its files unchanged. The returned bundle holds a lease on
    /// that folder for as long as it or any clone lives.
    pub fn approved(&self, bundle: &Bundle) -> Result<ApprovedBundle, Refusal> {
        let id = &bundle.manifest.id;
        self.refuse_revoked(&bundle.manifest, &origin_in(&bundle.dir).unwrap_or_else(Origin::file), Severity::Disable)?;
        let consent = self.consents.get(id).ok_or(Refusal::NotApproved)?;
        if let Some(reason) = &consent.quarantined {
            return Err(Refusal::Quarantined(reason.clone()));
        }
        if !consent.enabled {
            return Err(Refusal::Disabled);
        }
        let approved = consent.approved.as_ref().ok_or_else(|| Refusal::Changed("approved before files were recorded".into()))?;
        let changed = |version: &str, found: &str| {
            Refusal::Changed(format!("approved {} {:.12}, found {version} {found:.12}", approved.version, approved.digest))
        };
        let dir = self.folder(id, &approved.digest);
        if !is_digest(&approved.digest) || bundle.dir != dir {
            let (other, found) = Bundle::read(&bundle.dir).map_err(|e| Refusal::Changed(e.to_string()))?;
            if !other.manifest.permissions.is_subset(&consent.granted) {
                return Err(Refusal::Wider);
            }
            return Err(changed(&other.manifest.version, &found));
        }
        let lease = self.lease(&dir).map_err(|e| Refusal::Changed(e.to_string()))?;
        let (bundle, found) = Bundle::read(&dir).map_err(|e| Refusal::Changed(e.to_string()))?;
        let manifest = &bundle.manifest;
        self.refuse_revoked(manifest, &origin_in(&dir).unwrap_or_else(Origin::file), Severity::Disable)?;
        if !manifest.permissions.is_subset(&consent.granted) {
            return Err(Refusal::Wider);
        }
        if self.mode(manifest) == RunMode::Unsandboxed && consent.unsandboxed.as_ref() != Some(&manifest.version) {
            return Err(Refusal::NotApproved);
        }
        if approved.digest != found {
            return Err(changed(&manifest.version, &found));
        }
        let mut running = self.running(&bundle);
        running.lease = Some(Arc::new(lease));
        running.quarantine = Some(Quarantine {
            root: self.root.clone(),
            state: self.state.clone(),
            generation: self.generation.clone(),
            id: manifest.id.clone(),
            bundle: approved.clone(),
        });
        Ok(ApprovedBundle { grants: manifest.permissions.clone(), digest: found, bundle: running })
    }

    pub fn running(&self, bundle: &Bundle) -> Bundle {
        let mut running = bundle.clone().with_mode(self.mode(&bundle.manifest));
        running.protected_paths = Some(self.protected_paths(&bundle.manifest.id));
        running.roots = Some(Roots { plugins: self.root.clone() });
        running
    }

    /// The plugin's own data folder, shared by all its versions.
    pub fn data_dir(&self, id: &str) -> PathBuf {
        self.root.join(DATA_DIR).join(id)
    }

    /// Installs a package file or bundle folder the person chose. Enables nothing.
    pub fn install(&mut self, source: &Path) -> Result<Bundle, BundleError> {
        self.install_checked(source, |_| Ok(()))
    }

    pub fn install_checked(&mut self, source: &Path, check: impl FnOnce(&Bundle) -> Result<(), String>) -> Result<Bundle, BundleError> {
        self.install_from(source, Origin::file(), check)
    }

    /// Installs a release archive downloaded from the catalogue, recording its archive sha256 and
    /// vendor so revocations by digest or vendor apply. Enables nothing.
    pub fn install_from_store(&mut self, archive: &Path, origin: Origin) -> Result<Bundle, BundleError> {
        self.install_from(archive, origin, |_| Ok(()))
    }

    fn install_lock(&self, shared: bool) -> Result<File, BundleError> {
        let lock = self.root.join(INSTALL_LOCK);
        std::fs::create_dir_all(&self.root)
            .and_then(|()| File::create(&lock))
            .and_then(|held| (if shared { held.lock_shared() } else { held.lock() }).map(|()| held))
            .map_err(|e| BundleError::Io(lock, e))
    }

    /// Holds the store's install lock, so one install, approval, collection or uninstall runs at a time
    /// across apps, after deleting `.tmp/` leftovers and converting the old one-folder-per-id layout.
    fn lock_installs(&self) -> Result<File, BundleError> {
        let held = self.install_lock(false)?;
        self.tidy();
        Ok(held)
    }

    fn entries(&self) -> Vec<(String, PathBuf)> {
        let Ok(entries) = std::fs::read_dir(&self.root) else { return Vec::new() };
        let mut found: Vec<(String, PathBuf)> = entries
            .filter_map(|entry| {
                let entry = entry.ok()?;
                Some((entry.file_name().into_string().ok()?, entry.path()))
            })
            .collect();
        found.sort();
        found
    }

    fn tidy(&self) {
        if let Ok(entries) = std::fs::read_dir(self.root.join(TMP_DIR)) {
            for path in entries.filter_map(|entry| Some(entry.ok()?.path())) {
                let _ = remove_any(&path);
            }
        }
        let _ = std::fs::remove_dir(self.root.join(TMP_DIR));
        let mut converted = false;
        for (name, path) in self.entries() {
            if [UNPACKING_DIR, INSTALLING_DIR].iter().any(|prefix| name.starts_with(prefix)) {
                let _ = remove_any(&path);
            } else if name.starts_with(REPLACED_DIR) {
                self.finish_swap(&path);
                converted = true;
            }
        }
        for (name, path) in self.entries() {
            if name.starts_with(CONVERTING_DIR) {
                self.finish_conversion(&path);
            } else if !name.starts_with('.') && path.join(MANIFEST_FILE).is_file() {
                self.convert(&path);
                converted = true;
            }
        }
        if converted || self.root.join(ORIGINS_DIR).exists() {
            let _ = std::fs::remove_dir_all(self.root.join(ORIGINS_DIR));
            for (_, state) in self.states() {
                let _ = std::fs::remove_dir_all(state.join(SNAPSHOTS_DIR));
            }
        }
    }

    /// An old-layout swap interrupted after the live folder was retired: the retired folder goes back
    /// when the live one is missing or unreadable, otherwise it is removed.
    fn finish_swap(&self, retired: &Path) {
        let id = Bundle::open(retired).ok().map(|bundle| bundle.manifest.id);
        let live = id.filter(|id| !self.installed(id) && self.digests(id).is_empty()).map(|id| self.root.join(id));
        match live.filter(|live| Bundle::open(live).is_err()) {
            Some(live) => {
                let _ = remove_any(&live);
                let _ = std::fs::rename(retired, &live);
            }
            None => {
                let _ = remove_any(retired);
            }
        }
    }

    /// Moves an old-layout bundle `<plugins>/<id>/` aside to `.convert-*`, from where
    /// [`Registry::finish_conversion`] publishes it as `<plugins>/<id>/<digest>/`.
    fn convert(&self, old: &Path) {
        let Ok(bundle) = Bundle::open(old) else {
            self.discard(old);
            return;
        };
        let record = old.join(ORIGIN_FILE);
        if !record.is_file()
            && let Ok(text) = std::fs::read(self.legacy_origin(&bundle.manifest.id))
        {
            let _ = std::fs::write(&record, text);
        }
        let moving = self.root.join(format!("{CONVERTING_DIR}{}", unique()));
        if std::fs::rename(old, &moving).is_ok() {
            self.finish_conversion(&moving);
        }
    }

    fn finish_conversion(&self, moving: &Path) {
        let Ok((bundle, digest)) = Bundle::read(moving) else {
            self.discard(moving);
            return;
        };
        let dir = self.root.join(&bundle.manifest.id);
        let target = dir.join(&digest);
        let _ = remove_any(&moving.join(LEASES_DIR));
        let published = std::fs::create_dir_all(&dir).and_then(|()| std::fs::create_dir(moving.join(LEASES_DIR)));
        if published.is_err() {
            return;
        }
        if target.exists() {
            self.discard(moving);
        } else if std::fs::rename(moving, &target).is_err() {
            return;
        }
        if !dir.join(CURRENT_FILE).is_file() {
            let _ = write_current(&dir, &digest);
        }
    }

    /// Moves `path` into `.tmp/` and deletes it there, so a half-deleted folder never keeps its name.
    fn discard(&self, path: &Path) {
        let tmp = self.root.join(TMP_DIR);
        let gone = tmp.join(unique());
        if std::fs::create_dir_all(&tmp).and_then(|()| std::fs::rename(path, &gone)).is_ok() {
            let _ = remove_any(&gone);
        }
        let _ = std::fs::remove_dir(&tmp);
    }

    fn lease(&self, dir: &Path) -> Result<Lease, BundleError> {
        let held = self.install_lock(true)?;
        let leases = dir.join(LEASES_DIR);
        let path = leases.join(unique());
        let io = |e| BundleError::Io(path.clone(), e);
        if !dir.join(MANIFEST_FILE).is_file() {
            return Err(io(std::io::ErrorKind::NotFound.into()));
        }
        match std::fs::create_dir(&leases) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(io(e)),
            _ => {}
        }
        let file = std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(io)?;
        file.try_lock().map_err(|e| io(e.into()))?;
        drop(held);
        Ok(Lease { path, _file: file })
    }

    /// Deletes every digest folder of `id` that no app's consent names, no running app leases and the
    /// store does not offer as current. Runs under the install lock, so no approval or lease lands
    /// between the check and the delete.
    fn collect(&self, id: &str) {
        let current = self.current_digest(id);
        let referenced: BTreeSet<String> =
            self.all_consents().iter().filter_map(|consents| Some(consents.get(id)?.approved.as_ref()?.digest.clone())).collect();
        for digest in self.digests(id) {
            let folder = self.folder(id, &digest);
            if current.as_ref() == Some(&digest) || referenced.contains(&digest) || leased(&folder) {
                continue;
            }
            self.discard(&folder);
        }
        if current.is_none() {
            let dir = self.root.join(id);
            let _ = std::fs::remove_file(dir.join(format!("{CURRENT_FILE}.new")));
            let _ = std::fs::remove_dir(&dir);
        }
    }

    /// Collects every uninstalled id whose folders a running app leased at uninstall.
    fn collect_removed(&self) {
        for (name, _) in self.entries() {
            if !name.starts_with('.') && !self.installed(&name) {
                self.collect(&name);
            }
        }
    }

    fn install_from(&mut self, source: &Path, origin: Origin, check: impl FnOnce(&Bundle) -> Result<(), String>) -> Result<Bundle, BundleError> {
        let held = self.lock_installs()?;
        let tmp = self.root.join(TMP_DIR);
        let staging = tmp.join(unique());
        let published = self.publish(source, &staging, &origin, check);
        if published.is_err() {
            let _ = remove_any(&staging);
        }
        let _ = std::fs::remove_dir(&tmp);
        let installed = published?;
        drop(held);
        self.bump_generation()?;
        Ok(installed)
    }

    /// Unpacks or copies `source` into `staging`, checks and hashes those bytes, and publishes them by one
    /// rename to `<id>/<digest>/`, which becomes current. Bytes already installed are not published twice.
    fn publish(
        &self,
        source: &Path,
        staging: &Path,
        origin: &Origin,
        check: impl FnOnce(&Bundle) -> Result<(), String>,
    ) -> Result<Bundle, BundleError> {
        let io = |path: &Path| {
            let path = path.to_path_buf();
            move |e| BundleError::Io(path, e)
        };
        let tmp = staging.parent().unwrap_or(&self.root);
        std::fs::create_dir_all(tmp).map_err(io(tmp))?;
        if source.is_file() {
            package::unpack(source, staging)?;
        } else {
            copy_dir(source, staging).map_err(io(staging))?;
        }
        for reserved in [LEASES_DIR, ORIGIN_FILE] {
            let path = staging.join(reserved);
            if path.symlink_metadata().is_ok() {
                remove_any(&path).map_err(io(&path))?;
            }
        }
        let (bundle, digest) = Bundle::read(staging)?;
        let manifest = &bundle.manifest;
        if manifest.is_data_only() {
            if let Some(lut) = manifest.contributes.luts.iter().map(|lut| bundle.dir.join(lut)).find(|lut| !lut.is_file()) {
                return Err(BundleError::MissingLut(lut));
            }
        } else {
            let entry = bundle.entry_path()?;
            if !manifest.entry_file(bundle.mode).is_some_and(|file| bundle.has_file(file)) {
                return Err(BundleError::MissingEntry(entry));
            }
        }
        self.refuse_revoked(manifest, origin, Severity::BlockNew).map_err(|r| BundleError::Refused(manifest.id.clone(), r))?;
        if origin.source == Source::File && self.origin(&manifest.id).is_some_and(|o| o.source == Source::Store) {
            return Err(BundleError::WouldReplaceStorePackage(manifest.id.clone()));
        }
        check(&bundle).map_err(BundleError::Rejected)?;
        let reused = self.all_consents().iter().any(|consents| {
            consents
                .get(&manifest.id)
                .and_then(|consent| consent.approved.as_ref())
                .is_some_and(|approved| approved.version == manifest.version && approved.digest != digest)
        });
        if reused {
            return Err(BundleError::VersionReused(manifest.id.clone(), manifest.version.clone()));
        }
        let record = staging.join(ORIGIN_FILE);
        std::fs::write(&record, serde_json::to_vec(origin).unwrap_or_default()).map_err(io(&record))?;
        std::fs::create_dir(staging.join(LEASES_DIR)).map_err(io(staging))?;
        let dir = self.root.join(&manifest.id);
        let target = dir.join(&digest);
        std::fs::create_dir_all(&dir).map_err(io(&dir))?;
        if target.exists() {
            let whole = Bundle::read(&target).is_ok_and(|(_, found)| found == digest);
            if whole {
                remove_any(staging).map_err(io(staging))?;
            } else if leased(&target) {
                return Err(BundleError::Refused(
                    manifest.id.clone(),
                    Refusal::Changed(format!("a running app still uses the damaged copy {digest:.12}")),
                ));
            } else {
                self.discard(&target);
            }
        }
        if staging.exists() {
            std::fs::rename(staging, &target).map_err(io(&target))?;
        }
        write_current(&dir, &digest).map_err(io(&dir))?;
        let _ = std::fs::remove_file(self.legacy_origin(&manifest.id));
        self.collect(&manifest.id);
        self.collect_removed();
        Bundle::open(&target)
    }

    /// The app ids that keep consents in this suite store, sorted. Empty for a single-app folder.
    pub fn app_ids(&self) -> Vec<String> {
        let Some(apps) = &self.apps else { return Vec::new() };
        let Ok(entries) = std::fs::read_dir(apps) else { return Vec::new() };
        let mut ids: Vec<String> = entries.filter_map(|e| e.ok()?.file_name().into_string().ok()).collect();
        ids.sort();
        ids
    }

    /// Every app's state folder, with its app id (empty for a single-app folder).
    fn states(&self) -> Vec<(String, PathBuf)> {
        match &self.apps {
            Some(apps) => self.app_ids().into_iter().map(|app| (app.clone(), apps.join(app))).filter(|(_, dir)| dir.is_dir()).collect(),
            None => vec![(String::new(), self.state.clone())],
        }
    }

    fn all_consents(&self) -> Vec<Consents> {
        self.states().iter().map(|(_, dir)| read_state(dir)).collect()
    }

    /// Removes `id`: clears every app's consent for it, then deletes each of its digest folders that no
    /// running app still leases. A leased folder stays until a later collection, invisible to every app.
    pub fn uninstall(&mut self, id: &str) -> Result<(), BundleError> {
        let held = self.lock_installs()?;
        if !self.installed(id) && self.digests(id).is_empty() {
            return Err(BundleError::NotInstalled(id.to_string()));
        }
        for (_, state) in self.states() {
            edit_state(&state, |consents| Ok((consents.remove(id).is_some(), ())))?;
        }
        self.consents = read_state(&self.state);
        let current = self.root.join(id).join(CURRENT_FILE);
        match std::fs::remove_file(&current) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(BundleError::Io(current, e)),
            _ => {}
        }
        let _ = std::fs::remove_file(self.legacy_origin(id));
        self.collect_removed();
        drop(held);
        self.bump_generation()
    }

    /// Enables `bundle` in this app with exactly the permissions it asks for, bound to its digest folder.
    pub fn approve(&mut self, bundle: &Bundle) -> Result<(), BundleError> {
        self.approve_expecting(bundle, None)
    }

    /// Like [`Registry::approve`], refused with [`Refusal::Changed`] unless the files on disk have
    /// `expected`, the bundle digest the person was shown.
    pub fn approve_digest(&mut self, bundle: &Bundle, expected: &str) -> Result<(), BundleError> {
        self.approve_expecting(bundle, Some(expected))
    }

    /// Reads a digest folder of this registry, refused unless its files hash to the name it was published under.
    fn verified(&self, dir: &Path) -> Result<(Bundle, String), BundleError> {
        let (bundle, digest) = Bundle::read(dir)?;
        if dir != self.folder(&bundle.manifest.id, &digest) {
            let found = dir.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
            let why = format!("installed as {found:.12}, found {digest:.12}");
            return Err(BundleError::Refused(bundle.manifest.id, Refusal::Changed(why)));
        }
        Ok((bundle, digest))
    }

    fn approve_expecting(&mut self, shown: &Bundle, expected: Option<&str>) -> Result<(), BundleError> {
        let held = self.lock_installs()?;
        let (bundle, digest) = self.verified(&shown.dir)?;
        let manifest = &bundle.manifest;
        if let Some(expected) = expected.filter(|expected| *expected != digest) {
            let why = format!("shown {expected:.12}, found {digest:.12}");
            return Err(BundleError::Refused(manifest.id.clone(), Refusal::Changed(why)));
        }
        if expected.is_none() && *manifest != shown.manifest {
            let why = format!("its plugin.json changed, found {digest:.12}");
            return Err(BundleError::Refused(manifest.id.clone(), Refusal::Changed(why)));
        }
        let origin = origin_in(&bundle.dir).unwrap_or_else(Origin::file);
        self.refuse_revoked(manifest, &origin, Severity::BlockNew).map_err(|r| BundleError::Refused(manifest.id.clone(), r))?;
        let approved = Some(Approved { version: manifest.version.clone(), digest });
        self.update(|consents| {
            let chosen = consents.get(&manifest.id).and_then(|consent| consent.unsandboxed.clone()).filter(|version| version == &manifest.version);
            let unsandboxed = if needs_native(manifest) { Some(manifest.version.clone()) } else { chosen };
            let consent = Consent { enabled: true, granted: manifest.permissions.clone(), unsandboxed, approved, quarantined: None };
            consents.insert(manifest.id.clone(), consent);
            Ok(())
        })?;
        self.collect(&manifest.id);
        drop(held);
        Ok(())
    }

    /// Moves every app whose enabled consent covers the current version of `id` onto it, checked against
    /// that version's own files under the install lock and each app's state lock. Apps it does not cover
    /// keep the version they approved; for them it is [`Registry::pending`]. Returns the apps that moved.
    pub fn rebind(&mut self, id: &str) -> Result<Vec<String>, BundleError> {
        let held = self.lock_installs()?;
        let digest = self.current_digest(id).ok_or_else(|| BundleError::NotInstalled(id.to_string()))?;
        let (bundle, digest) = self.verified(&self.folder(id, &digest))?;
        let manifest = &bundle.manifest;
        let origin = origin_in(&bundle.dir).unwrap_or_else(Origin::file);
        self.refuse_revoked(manifest, &origin, Severity::BlockNew).map_err(|r| BundleError::Refused(id.to_string(), r))?;
        let mut moved = Vec::new();
        for (app, state) in self.states() {
            let (_, changed) = edit_state(&state, |consents| {
                let Some(consent) = consents.get_mut(id) else { return Ok((false, false)) };
                let on = consent.approved.as_ref().is_some_and(|approved| approved.digest != digest);
                if !on || !consent.enabled || consent.quarantined.is_some() || !consent.covers(manifest) {
                    return Ok((false, false));
                }
                let full = needs_native(manifest) || (consent.unsandboxed.is_some() && manifest.can_choose_unsandboxed());
                consent.unsandboxed = full.then(|| manifest.version.clone());
                consent.approved = Some(Approved { version: manifest.version.clone(), digest: digest.clone() });
                Ok((true, true))
            })?;
            if changed {
                moved.push(app);
            }
        }
        self.consents = read_state(&self.state);
        self.collect(id);
        drop(held);
        if !moved.is_empty() {
            self.bump_generation()?;
        }
        Ok(moved)
    }

    /// Makes the installed version with `digest` the current one of `id` (a rollback), then collects.
    pub fn make_current(&mut self, id: &str, digest: &str) -> Result<Bundle, BundleError> {
        let held = self.lock_installs()?;
        let dir = self.version(id, digest)?.dir;
        let (bundle, found) = self.verified(&dir)?;
        let folder = self.root.join(id);
        write_current(&folder, &found).map_err(|e| BundleError::Io(folder, e))?;
        self.collect(id);
        drop(held);
        self.bump_generation()?;
        Ok(bundle)
    }

    pub fn set_unsandboxed(&mut self, manifest: &Manifest, unsandboxed: bool) -> Result<(), BundleError> {
        if unsandboxed && !manifest.can_choose_unsandboxed() {
            return Err(BundleError::NoNativeBuild(manifest.id.clone()));
        }
        if !manifest.has_wasm() {
            return Ok(());
        }
        let root = self.root.clone();
        self.update(|consents| {
            let consent = consents.entry(manifest.id.clone()).or_default();
            if let Some(approved) = &consent.approved {
                let folder = root.join(&manifest.id).join(&approved.digest);
                if Bundle::open(&folder).ok().map(|bundle| bundle.manifest).as_ref() != Some(manifest) {
                    let why = format!("the approved version is {} {:.12}", approved.version, approved.digest);
                    return Err(BundleError::Refused(manifest.id.clone(), Refusal::Changed(why)));
                }
            }
            consent.unsandboxed = unsandboxed.then(|| manifest.version.clone());
            Ok(())
        })
    }

    pub fn disable(&mut self, id: &str) -> Result<(), BundleError> {
        if !self.installed(id) && self.digests(id).is_empty() {
            return Err(BundleError::NotInstalled(id.to_string()));
        }
        self.update(|consents| {
            consents.entry(id.to_string()).or_default().enabled = false;
            Ok(())
        })
    }

    pub fn recover(&mut self) -> Result<Vec<String>, BundleError> {
        let Ok(entries) = std::fs::read_dir(self.state.join(RUNS_DIR)) else { return Ok(Vec::new()) };
        self.update(|consents| {
            let mut quarantined = Vec::new();
            for path in entries.filter_map(|entry| Some(entry.ok()?.path())) {
                let Ok(file) = File::open(&path) else { continue };
                if file.try_lock().is_err() {
                    continue;
                }
                let ids: Vec<String> = serde_json::from_reader(&file).unwrap_or_default();
                for id in ids {
                    if let Some(consent) = consents.get_mut(&id) {
                        consent.quarantined = Some(UNCLEAN_EXIT.into());
                        quarantined.push(id);
                    }
                }
                drop(file);
                std::fs::remove_file(&path).map_err(|e| BundleError::Io(path, e))?;
            }
            Ok(quarantined)
        })
    }

    pub fn mark_running(&mut self, unsandboxed: &BTreeSet<String>) -> Result<(), BundleError> {
        static RUNS: AtomicU64 = AtomicU64::new(0);
        if self.run.is_none() {
            let dir = self.state.join(RUNS_DIR);
            let path = dir.join(format!("{}-{}.json", std::process::id(), RUNS.fetch_add(1, Ordering::Relaxed)));
            let file = std::fs::create_dir_all(&dir).and_then(|()| File::create(&path)).map_err(|e| BundleError::Io(path.clone(), e))?;
            file.try_lock().map_err(|e| BundleError::Io(path.clone(), e.into()))?;
            self.run = Some((path, file));
        }
        let Some((path, file)) = &mut self.run else { return Ok(()) };
        let text = serde_json::to_vec(unsandboxed).unwrap_or_default();
        file.set_len(0).and_then(|()| file.rewind()).and_then(|()| file.write_all(&text)).map_err(|e| BundleError::Io(path.clone(), e))
    }

    pub fn end_run(&mut self) -> Result<(), BundleError> {
        let Some((path, file)) = self.run.take() else { return Ok(()) };
        drop(file);
        std::fs::remove_file(&path).map_err(|e| BundleError::Io(path, e))
    }

    fn update<T>(&mut self, change: impl FnOnce(&mut Consents) -> Result<T, BundleError>) -> Result<T, BundleError> {
        let (consents, changed) = edit_state(&self.state, |consents| change(consents).map(|changed| (true, changed)))?;
        self.consents = consents;
        self.bump_generation()?;
        Ok(changed)
    }
}

/// Changes one app's consents under its state lock; the file is rewritten only when `change` says so.
fn edit_state<T>(dir: &Path, change: impl FnOnce(&mut Consents) -> Result<(bool, T), BundleError>) -> Result<(Consents, T), BundleError> {
    let file = dir.join(STATE_FILE);
    let lock = dir.join(STATE_LOCK);
    let held = std::fs::create_dir_all(dir)
        .and_then(|()| File::create(&lock))
        .and_then(|held| held.lock().map(|()| held))
        .map_err(|e| BundleError::Io(lock, e))?;
    let mut consents = read_state(dir);
    let (write, changed) = change(&mut consents)?;
    if write {
        let staging = dir.join(format!("{STATE_FILE}.new"));
        let text = serde_json::to_string_pretty(&consents).unwrap_or_default();
        std::fs::write(&staging, text).and_then(|()| std::fs::rename(&staging, &file)).map_err(|e| BundleError::Io(file, e))?;
    }
    drop(held);
    Ok((consents, changed))
}

fn is_digest(name: &str) -> bool {
    name.len() == DIGEST_LEN && name.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn unique() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|since| since.subsec_nanos()).unwrap_or(0);
    format!("{}-{}-{nanos}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))
}

fn origin_in(dir: &Path) -> Option<Origin> {
    serde_json::from_str(&std::fs::read_to_string(dir.join(ORIGIN_FILE)).ok()?).ok()
}

fn write_current(dir: &Path, digest: &str) -> std::io::Result<()> {
    let staging = dir.join(format!("{CURRENT_FILE}.new"));
    std::fs::write(&staging, digest).and_then(|()| std::fs::rename(&staging, dir.join(CURRENT_FILE)))
}

/// Whether a running app holds a lease on this digest folder. Lease files whose holder is gone are removed.
fn leased(folder: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(folder.join(LEASES_DIR)) else { return false };
    let mut held = false;
    for path in entries.filter_map(|entry| Some(entry.ok()?.path())) {
        let Ok(file) = File::open(&path) else { continue };
        match file.try_lock() {
            Ok(()) => {
                drop(file);
                let _ = std::fs::remove_file(&path);
            }
            Err(_) => held = true,
        }
    }
    held
}

fn remove_any(path: &Path) -> std::io::Result<()> {
    if path.symlink_metadata()?.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) }
}

fn read_state(root: &Path) -> Consents {
    std::fs::read_to_string(root.join(STATE_FILE)).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

fn read_files(dir: &Path, kept: Option<&str>) -> Result<(String, Option<Vec<u8>>), BundleError> {
    let mut files = Vec::new();
    list_files(dir, "", &mut files).map_err(|e| BundleError::Io(dir.to_path_buf(), e))?;
    files.sort();
    let (mut hasher, mut found) = (Sha256::new(), None);
    for relative in files {
        let path = dir.join(&relative);
        let bytes = std::fs::read(&path).map_err(|e| BundleError::Io(path, e))?;
        hasher.update(relative.as_bytes());
        hasher.update([0]);
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(&bytes);
        if kept == Some(relative.as_str()) {
            found = Some(bytes);
        }
    }
    Ok((hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect(), found))
}

fn list_files(dir: &Path, prefix: &str, files: &mut Vec<String>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let relative = format!("{prefix}{}", entry.file_name().to_string_lossy());
        if relative == ORIGIN_FILE || relative == LEASES_DIR {
            continue;
        }
        if kind.is_dir() {
            list_files(&entry.path(), &format!("{relative}/"), files)?;
        } else if kind.is_file() {
            files.push(relative);
        }
    }
    Ok(())
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
