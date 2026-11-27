//! The installed plugins and per-app consents.
//!
//! Invariants: an install enables nothing; approval is bound to the bundle digest; a version asking for
//! more permissions waits for consent again; a file never replaces a store install; a revoked plugin is
//! refused at install, enable and load.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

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
const STAGED_DIR: &str = ".staged";
const REMOVING_DIR: &str = ".removing-";

fn unique() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!("{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))
}

fn needs_full_access(manifest: &Manifest) -> bool {
    !manifest.has_wasm() && !manifest.is_data_only()
}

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
    #[error("an earlier update of `{0}` ({1}) is still waiting for approval in an app that uses it; approve it or turn the plugin off there first")]
    UpdateWaiting(String, String),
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

/// Where an installed plugin came from, kept inside the bundle folder (outside its digest) so the
/// bundle and its origin are published by one rename.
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

#[derive(Debug, Clone, PartialEq)]
pub struct Bundle {
    pub dir: PathBuf,
    pub manifest: Manifest,
    pub mode: RunMode,
    protected_paths: Option<Vec<PathBuf>>,
    roots: Option<Roots>,
    quarantine: Option<Quarantine>,
}

/// The folders a registry designates for a running bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Roots {
    /// The plugins folder: the one protected folder a plugin's data folder may sit inside.
    pub plugins: PathBuf,
    /// This app's private, protected folder of verified copies that native helpers run from.
    pub snapshots: PathBuf,
}

impl Bundle {
    pub fn open(dir: &Path) -> Result<Bundle, BundleError> {
        let file = dir.join(MANIFEST_FILE);
        let text = std::fs::read_to_string(&file).map_err(|e| BundleError::Io(file, e))?;
        let manifest = Manifest::parse(&text)?;
        let mode = manifest.mode(false);
        Ok(Bundle { dir: dir.to_path_buf(), manifest, mode, protected_paths: None, roots: None, quarantine: None })
    }

    pub fn protected_paths(&self) -> Option<&[PathBuf]> {
        self.protected_paths.as_deref()
    }

    /// The registry-designated folders, for a bundle from [`Registry::running`].
    pub fn roots(&self) -> Option<&Roots> {
        self.roots.as_ref()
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
        let mode = manifest.mode(false);
        Ok((Bundle { dir: dir.to_path_buf(), manifest, mode, protected_paths: None, roots: None, quarantine: None }, digest))
    }

    /// Copies the bundle into the new private folder `into` and returns the copy, only if the copy has
    /// `digest`; otherwise the copy is removed.
    pub fn snapshot(&self, into: &Path, digest: &str) -> Result<Bundle, BundleError> {
        let io = |e| BundleError::Io(into.to_path_buf(), e);
        into.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| private_dir(into)).map_err(io)?;
        let copied = copy_dir(&self.dir, into).map_err(io).and_then(|()| Bundle::read(into));
        match copied {
            Ok((copy, found)) if found == digest => Ok(copy.with_mode(self.mode)),
            Ok((copy, found)) => {
                let _ = std::fs::remove_dir_all(into);
                let why = format!("approved {digest:.12}, found {} {found:.12}", copy.manifest.version);
                Err(BundleError::Refused(self.manifest.id.clone(), Refusal::Changed(why)))
            }
            Err(error) => {
                let _ = std::fs::remove_dir_all(into);
                Err(error)
            }
        }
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
    /// Whether this consent already allows `manifest`, so the app moves to it without being asked again.
    pub fn covers(&self, manifest: &Manifest) -> bool {
        manifest.permissions.is_subset(&self.granted) && !(needs_full_access(manifest) && self.unsandboxed.is_none())
    }

    fn uses(&self, version: &str) -> bool {
        self.enabled && self.quarantined.is_none() && self.approved.as_ref().is_some_and(|approved| approved.version == version)
    }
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

/// The installed plugins and one app's consents.
pub struct Registry {
    root: PathBuf,
    state: PathBuf,
    generation: PathBuf,
    apps: Option<PathBuf>,
    consents: BTreeMap<String, Consent>,
    revocations: Vec<Revocation>,
    run: Option<(PathBuf, File)>,
}

impl Registry {
    /// A single-app plugin folder: bundles and consents both in `root`.
    pub fn open(root: &Path) -> Registry {
        Registry::with_dirs(root.to_path_buf(), root.to_path_buf(), root.join(GENERATION_FILE), None)
    }

    /// The suite store as app `app_id`: bundles in `<suite>/plugins/<id>/`, this app's consents in
    /// `<suite>/apps/<app_id>/state.json`, and `<suite>/generation` bumped on every change.
    pub fn for_app(suite_root: &Path, app_id: &str) -> Registry {
        let apps = suite_root.join(APPS_DIR);
        Registry::with_dirs(suite_root.join(PLUGINS_DIR), apps.join(app_id), suite_root.join(GENERATION_FILE), Some(apps))
    }

    fn with_dirs(root: PathBuf, state: PathBuf, generation: PathBuf, apps: Option<PathBuf>) -> Registry {
        let consents = read_state(&state);
        let registry = Registry { root, state, generation, apps, consents, revocations: Vec::new(), run: None };
        if registry.interrupted() {
            let _ = registry.lock_installs();
        }
        registry
    }

    fn interrupted(&self) -> bool {
        let staged = std::fs::read_dir(self.root.join(STAGED_DIR)).is_ok_and(|mut entries| entries.next().is_some());
        let Ok(entries) = std::fs::read_dir(&self.root) else { return staged };
        staged || entries.filter_map(|entry| entry.ok()).any(|entry| entry.file_name().to_string_lossy().starts_with(REPLACED_DIR))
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
        let io = |path: &Path| {
            let path = path.to_path_buf();
            move |e| BundleError::Io(path, e)
        };
        let parent = self.generation.parent().unwrap_or(Path::new("."));
        let held =
            std::fs::create_dir_all(parent).and_then(|()| File::create(&lock)).and_then(|held| held.lock().map(|()| held)).map_err(io(&lock))?;
        let staging = self.generation.with_extension("new");
        let next = self.generation().saturating_add(1).to_string();
        std::fs::write(&staging, next).and_then(|()| std::fs::rename(&staging, &self.generation)).map_err(io(&self.generation))?;
        drop(held);
        Ok(())
    }

    /// Files and folders a plugin must never reach as user files: the consents of every app, the
    /// suite's downloads and catalogue cache, the generation counter and the whole plugins folder, which holds every bundle, origin record,
    /// staging folder and data folder, including ones created later. A plugin reaches its own data
    /// folder only through its data root, and a sandbox lets it through by skipping the protected
    /// folders that contain that data folder.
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

    pub fn origin(&self, id: &str) -> Option<Origin> {
        let bundle = self.root.join(id);
        let text = std::fs::read_to_string(bundle.join(ORIGIN_FILE))
            .or_else(|_| if bundle.is_dir() { std::fs::read_to_string(self.legacy_origin(id)) } else { Err(std::io::ErrorKind::NotFound.into()) })
            .ok()?;
        serde_json::from_str(&text).ok()
    }

    fn origin_in(&self, dir: &Path, id: &str) -> Origin {
        let origin = if dir == self.root.join(id) {
            self.origin(id)
        } else {
            std::fs::read_to_string(dir.join(ORIGIN_FILE)).ok().and_then(|text| serde_json::from_str(&text).ok())
        };
        origin.unwrap_or_else(Origin::file)
    }

    fn legacy_origin(&self, id: &str) -> PathBuf {
        self.root.join(ORIGINS_DIR).join(format!("{id}.json"))
    }

    /// Uses these revocations (from the verified catalogue cache) at install, enable and load.
    pub fn set_revocations(&mut self, revocations: Vec<Revocation>) {
        self.revocations = revocations;
    }

    /// The strongest revocation for this installed or incoming manifest.
    pub fn revocation(&self, manifest: &Manifest) -> Option<&Revocation> {
        self.revocation_with(manifest, &self.origin(&manifest.id).unwrap_or_else(Origin::file))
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

    /// The bundle this app loads for each installed plugin: the live one, or the staged update once this
    /// app approved its version.
    pub fn bundles(&self) -> Vec<Result<Bundle, BundleError>> {
        self.live_bundles().into_iter().map(|bundle| bundle.map(|live| self.chosen(live))).collect()
    }

    /// The bundle this app loads for `id`, as in [`Registry::bundles`].
    pub fn bundle(&self, id: &str) -> Option<Bundle> {
        self.live(id).map(|live| self.chosen(live))
    }

    /// The installed `<plugins>/<id>/` bundle, whatever this app loads.
    pub fn live(&self, id: &str) -> Option<Bundle> {
        Bundle::open(&self.root.join(id)).ok().filter(|bundle| bundle.manifest.id == id)
    }

    /// An update of `id` that asks for more than an app using the live version allowed. It waits in
    /// `<plugins>/.staged/<id>/`; each app that approves it loads it from there, and it replaces the live
    /// bundle once no app still uses the live version.
    pub fn pending(&self, id: &str) -> Option<Bundle> {
        Bundle::open(&self.staged_dir(id)).ok().filter(|bundle| bundle.manifest.id == id)
    }

    fn staged_dir(&self, id: &str) -> PathBuf {
        self.root.join(STAGED_DIR).join(id)
    }

    fn chosen(&self, live: Bundle) -> Bundle {
        let approved = self.consents.get(&live.manifest.id).and_then(|consent| consent.approved.as_ref());
        match self.pending(&live.manifest.id) {
            Some(pending) if approved.is_some_and(|approved| approved.version == pending.manifest.version) => pending,
            _ => live,
        }
    }

    fn live_bundles(&self) -> Vec<Result<Bundle, BundleError>> {
        let Ok(entries) = std::fs::read_dir(&self.root) else { return Vec::new() };
        let mut dirs: Vec<PathBuf> = entries
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| path.file_name().is_some_and(|name| !name.to_string_lossy().starts_with('.')))
            .filter(|path| path.join(MANIFEST_FILE).is_file())
            .collect();
        dirs.sort();
        dirs.iter().map(|dir| Bundle::open(dir)).collect()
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

    /// The load check: approved in this app, enabled, not quarantined or revoked, files unchanged.
    pub fn approved(&self, bundle: &Bundle) -> Result<ApprovedBundle, Refusal> {
        let origin = self.origin_in(&bundle.dir, &bundle.manifest.id);
        self.refuse_revoked(&bundle.manifest, &origin, Severity::Disable)?;
        let consent = self.consents.get(&bundle.manifest.id).ok_or(Refusal::NotApproved)?;
        if let Some(reason) = &consent.quarantined {
            return Err(Refusal::Quarantined(reason.clone()));
        }
        if !consent.enabled {
            return Err(Refusal::Disabled);
        }
        let (bundle, found) = Bundle::read(&bundle.dir).map_err(|e| Refusal::Changed(e.to_string()))?;
        let manifest = &bundle.manifest;
        self.refuse_revoked(manifest, &origin, Severity::Disable)?;
        if !manifest.permissions.is_subset(&consent.granted) {
            return Err(Refusal::Wider);
        }
        if self.mode(manifest) == RunMode::Unsandboxed && consent.unsandboxed.as_ref() != Some(&manifest.version) {
            return Err(Refusal::NotApproved);
        }
        let approved = consent.approved.as_ref().ok_or_else(|| Refusal::Changed("approved before files were recorded".into()))?;
        if approved.digest != found {
            return Err(Refusal::Changed(format!("approved {} {:.12}, found {} {found:.12}", approved.version, approved.digest, manifest.version)));
        }
        let mut running = self.running(&bundle);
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
        running.roots = Some(Roots { plugins: self.root.clone(), snapshots: self.state.join(SNAPSHOTS_DIR) });
        running
    }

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

    /// Holds the store's install lock, so one install or uninstall runs at a time across apps, and
    /// finishes what an interrupted install left behind: staging folders are removed, a retired
    /// bundle is put back when its live or staged folder is missing or unreadable, otherwise removed,
    /// and a staged update no app still needs the live version for replaces the live bundle.
    fn lock_installs(&self) -> Result<File, BundleError> {
        let lock = self.root.join(INSTALL_LOCK);
        let held = std::fs::create_dir_all(&self.root)
            .and_then(|()| File::create(&lock))
            .and_then(|held| held.lock().map(|()| held))
            .map_err(|e| BundleError::Io(lock, e))?;
        for dir in [self.root.clone(), self.root.join(STAGED_DIR)] {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            let mut paths: Vec<PathBuf> = entries.filter_map(|entry| Some(entry.ok()?.path())).filter(|path| path.is_dir()).collect();
            paths.sort();
            for path in paths {
                let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
                if name.starts_with(REPLACED_DIR) {
                    self.finish_swap(&path)?;
                } else if [UNPACKING_DIR, INSTALLING_DIR, REMOVING_DIR].iter().any(|prefix| name.starts_with(prefix)) {
                    std::fs::remove_dir_all(&path).map_err(|e| BundleError::Io(path, e))?;
                }
            }
        }
        self.settle()?;
        Ok(held)
    }

    fn in_use(&self, live: &Bundle) -> bool {
        let id = &live.manifest.id;
        self.all_consents().iter().any(|consents| consents.get(id).is_some_and(|consent| consent.uses(&live.manifest.version)))
    }

    fn settle(&self) -> Result<(), BundleError> {
        let Ok(entries) = std::fs::read_dir(self.root.join(STAGED_DIR)) else { return Ok(()) };
        let mut ids: Vec<String> = entries.filter_map(|e| e.ok()?.file_name().into_string().ok()).filter(|name| !name.starts_with('.')).collect();
        ids.sort();
        let mut promoted = false;
        for id in ids {
            let staged = self.staged_dir(&id);
            if self.pending(&id).is_none() {
                self.discard(&staged)?;
            } else if !self.live(&id).is_some_and(|live| self.in_use(&live)) {
                self.publish(&staged, &self.root.join(&id))?;
                promoted = true;
            }
        }
        if promoted {
            self.bump_generation()?;
        }
        Ok(())
    }

    /// Moves `staging` to `target` in one rename, retiring what was at `target` beside it first.
    /// Leaves `staging` in place when the move fails.
    fn publish(&self, staging: &Path, target: &Path) -> Result<(), BundleError> {
        let name = target.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let retired = target.with_file_name(format!("{REPLACED_DIR}{name}-{}", unique()));
        let replaces = target.exists();
        if replaces {
            std::fs::rename(target, &retired).map_err(|e| BundleError::Io(target.to_path_buf(), e))?;
        }
        if let Err(error) = std::fs::rename(staging, target) {
            if replaces {
                std::fs::rename(&retired, target).map_err(|e| BundleError::Io(target.to_path_buf(), e))?;
            }
            return Err(BundleError::Io(target.to_path_buf(), error));
        }
        if replaces {
            std::fs::remove_dir_all(&retired).map_err(|e| BundleError::Io(retired, e))?;
        }
        Ok(())
    }

    fn discard(&self, dir: &Path) -> Result<(), BundleError> {
        if !dir.exists() {
            return Ok(());
        }
        let name = dir.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let removing = self.root.join(format!("{REMOVING_DIR}{name}-{}", unique()));
        std::fs::rename(dir, &removing).map_err(|e| BundleError::Io(dir.to_path_buf(), e))?;
        std::fs::remove_dir_all(&removing).map_err(|e| BundleError::Io(removing, e))
    }

    /// Whether `incoming` goes to the staged slot: when an app using the live version has not allowed
    /// what it asks for. Refused when an app using the staged update has not allowed it either.
    fn stages(&self, incoming: &Manifest) -> Result<bool, BundleError> {
        let Some(live) = self.live(&incoming.id) else { return Ok(false) };
        let pending = self.pending(&incoming.id);
        let consents = self.all_consents();
        let covered = |version: &str| {
            consents.iter().filter_map(|consents| consents.get(&incoming.id)).filter(|consent| consent.uses(version)).all(|c| c.covers(incoming))
        };
        let staged_covered = pending.as_ref().is_none_or(|pending| covered(&pending.manifest.version));
        match (covered(&live.manifest.version), staged_covered) {
            (true, true) => Ok(false),
            (false, true) => Ok(true),
            _ => Err(BundleError::UpdateWaiting(incoming.id.clone(), pending.map(|p| p.manifest.version).unwrap_or_default())),
        }
    }

    fn finish_swap(&self, retired: &Path) -> Result<(), BundleError> {
        let io = |path: &Path| {
            let path = path.to_path_buf();
            move |e| BundleError::Io(path, e)
        };
        let live = Bundle::open(retired).ok().map(|bundle| retired.with_file_name(bundle.manifest.id)).filter(|live| Bundle::open(live).is_err());
        match live {
            Some(live) => {
                if live.exists() {
                    std::fs::remove_dir_all(&live).map_err(io(&live))?;
                }
                std::fs::rename(retired, &live).map_err(io(&live))
            }
            None => std::fs::remove_dir_all(retired).map_err(io(retired)),
        }
    }

    fn install_from(&mut self, source: &Path, origin: Origin, check: impl FnOnce(&Bundle) -> Result<(), String>) -> Result<Bundle, BundleError> {
        let io = |path: &Path| {
            let path = path.to_path_buf();
            move |e| BundleError::Io(path, e)
        };
        let held = self.lock_installs()?;
        let unique = unique();
        let unpacking = self.root.join(format!("{UNPACKING_DIR}-{unique}"));
        let from_file = source.is_file();
        let unpacked = if from_file {
            package::unpack(source, &unpacking).map_err(BundleError::from).and_then(|()| Bundle::open(&unpacking))
        } else {
            Bundle::open(source)
        };
        let (incoming, staged) = match unpacked.and_then(|bundle| {
            if bundle.manifest.is_data_only() {
                if let Some(lut) = bundle.manifest.contributes.luts.iter().map(|lut| bundle.dir.join(lut)).find(|lut| !lut.is_file()) {
                    return Err(BundleError::MissingLut(lut));
                }
            } else {
                let entry = bundle.entry_path()?;
                if !bundle.manifest.entry_file(bundle.mode).is_some_and(|file| bundle.has_file(file)) {
                    return Err(BundleError::MissingEntry(entry));
                }
            }
            self.refuse_revoked(&bundle.manifest, &origin, Severity::BlockNew).map_err(|r| BundleError::Refused(bundle.manifest.id.clone(), r))?;
            if origin.source == Source::File && self.origin(&bundle.manifest.id).is_some_and(|o| o.source == Source::Store) {
                return Err(BundleError::WouldReplaceStorePackage(bundle.manifest.id.clone()));
            }
            check(&bundle).map_err(BundleError::Rejected)?;
            let digest = bundle.digest()?;
            let reused = self.all_consents().iter().any(|consents| {
                consents
                    .get(&bundle.manifest.id)
                    .and_then(|consent| consent.approved.as_ref())
                    .is_some_and(|approved| approved.version == bundle.manifest.version && approved.digest != digest)
            });
            if reused {
                return Err(BundleError::VersionReused(bundle.manifest.id.clone(), bundle.manifest.version.clone()));
            }
            let staged = self.stages(&bundle.manifest)?;
            Ok((bundle, staged))
        }) {
            Ok(placed) => placed,
            Err(error) => {
                if from_file {
                    let _ = std::fs::remove_dir_all(&unpacking);
                }
                return Err(error);
            }
        };
        let id = incoming.manifest.id.clone();
        let target = if staged { self.staged_dir(&id) } else { self.root.join(&id) };
        let staging = self.root.join(format!("{INSTALLING_DIR}{id}-{unique}"));
        if from_file {
            std::fs::rename(&unpacking, &staging).map_err(io(&staging))?;
        } else {
            copy_dir(source, &staging).map_err(io(&staging))?;
        }
        let record = staging.join(ORIGIN_FILE);
        let prepared = write_origin(&record, &origin)
            .map_err(io(&record))
            .and_then(|()| target.parent().map_or(Ok(()), std::fs::create_dir_all).map_err(io(&target)))
            .and_then(|()| self.publish(&staging, &target));
        if let Err(error) = prepared {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(error);
        }
        if !staged {
            let _ = std::fs::remove_file(self.legacy_origin(&id));
            self.discard(&self.staged_dir(&id))?;
        }
        let installed = Bundle::open(&target);
        drop(held);
        self.bump_generation()?;
        installed
    }

    /// The app ids that keep consents in this suite store, sorted. Empty for a single-app folder.
    pub fn app_ids(&self) -> Vec<String> {
        let Some(apps) = &self.apps else { return Vec::new() };
        let Ok(entries) = std::fs::read_dir(apps) else { return Vec::new() };
        let mut ids: Vec<String> = entries.filter_map(|e| e.ok()?.file_name().into_string().ok()).collect();
        ids.sort();
        ids
    }

    fn all_consents(&self) -> Vec<BTreeMap<String, Consent>> {
        let Some(apps) = &self.apps else { return vec![read_state(&self.state)] };
        let Ok(entries) = std::fs::read_dir(apps) else { return Vec::new() };
        entries.filter_map(|e| Some(read_state(&e.ok()?.path()))).collect()
    }

    pub fn uninstall(&mut self, id: &str) -> Result<(), BundleError> {
        let held = self.lock_installs()?;
        let target = self.installed_dir(id)?;
        self.update(|consents| Ok(consents.remove(id)))?;
        let _ = std::fs::remove_file(self.legacy_origin(id));
        self.discard(&self.staged_dir(id))?;
        self.discard(&target)?;
        drop(held);
        self.bump_generation()
    }

    /// Enables `bundle` in this app with exactly the permissions it asks for, bound to its files.
    pub fn approve(&mut self, bundle: &Bundle) -> Result<(), BundleError> {
        self.approve_expecting(bundle, None)
    }

    /// Like [`Registry::approve`], refused with [`Refusal::Changed`] unless the files on disk have
    /// `expected`, the bundle digest the person was shown.
    pub fn approve_digest(&mut self, bundle: &Bundle, expected: &str) -> Result<(), BundleError> {
        self.approve_expecting(bundle, Some(expected))
    }

    fn approve_expecting(&mut self, shown: &Bundle, expected: Option<&str>) -> Result<(), BundleError> {
        let (bundle, digest) = Bundle::read(&shown.dir)?;
        let manifest = &bundle.manifest;
        if let Some(expected) = expected.filter(|expected| *expected != digest) {
            let why = format!("shown {expected:.12}, found {digest:.12}");
            return Err(BundleError::Refused(manifest.id.clone(), Refusal::Changed(why)));
        }
        if expected.is_none() && *manifest != shown.manifest {
            let why = format!("its plugin.json changed, found {digest:.12}");
            return Err(BundleError::Refused(manifest.id.clone(), Refusal::Changed(why)));
        }
        let origin = self.origin_in(&bundle.dir, &manifest.id);
        self.refuse_revoked(manifest, &origin, Severity::BlockNew).map_err(|r| BundleError::Refused(manifest.id.clone(), r))?;
        let approved = Some(Approved { version: manifest.version.clone(), digest });
        self.update(|consents| {
            let chosen = consents.get(&manifest.id).and_then(|consent| consent.unsandboxed.clone()).filter(|version| version == &manifest.version);
            let unsandboxed = if needs_full_access(manifest) { Some(manifest.version.clone()) } else { chosen };
            let consent = Consent { enabled: true, granted: manifest.permissions.clone(), unsandboxed, approved, quarantined: None };
            consents.insert(manifest.id.clone(), consent);
            Ok(())
        })?;
        self.settle_after(&manifest.id);
        Ok(())
    }

    fn settle_after(&self, id: &str) {
        if self.staged_dir(id).exists() {
            let _ = self.lock_installs();
        }
    }

    pub fn set_unsandboxed(&mut self, manifest: &Manifest, unsandboxed: bool) -> Result<(), BundleError> {
        if unsandboxed && !manifest.can_choose_unsandboxed() {
            return Err(BundleError::NoNativeBuild(manifest.id.clone()));
        }
        if !manifest.has_wasm() {
            return Ok(());
        }
        self.update(|consents| {
            consents.entry(manifest.id.clone()).or_default().unsandboxed = unsandboxed.then(|| manifest.version.clone());
            Ok(())
        })
    }

    pub fn disable(&mut self, id: &str) -> Result<(), BundleError> {
        self.installed_dir(id)?;
        self.update(|consents| {
            consents.entry(id.to_string()).or_default().enabled = false;
            Ok(())
        })?;
        self.settle_after(id);
        Ok(())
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

    fn installed_dir(&self, id: &str) -> Result<PathBuf, BundleError> {
        self.live_bundles()
            .into_iter()
            .flatten()
            .find(|bundle| bundle.manifest.id == id)
            .map(|bundle| bundle.dir)
            .ok_or_else(|| BundleError::NotInstalled(id.to_string()))
    }

    fn update<T>(&mut self, change: impl FnOnce(&mut BTreeMap<String, Consent>) -> Result<T, BundleError>) -> Result<T, BundleError> {
        let file = self.state.join(STATE_FILE);
        let lock = self.state.join(STATE_LOCK);
        let held = std::fs::create_dir_all(&self.state)
            .and_then(|()| File::create(&lock))
            .and_then(|held| held.lock().map(|()| held))
            .map_err(|e| BundleError::Io(lock, e))?;
        let mut consents = read_state(&self.state);
        let changed = change(&mut consents)?;
        let staging = self.state.join(format!("{STATE_FILE}.new"));
        let text = serde_json::to_string_pretty(&consents).unwrap_or_default();
        std::fs::write(&staging, text).and_then(|()| std::fs::rename(&staging, &file)).map_err(|e| BundleError::Io(file, e))?;
        drop(held);
        self.consents = consents;
        self.bump_generation()?;
        Ok(changed)
    }
}

fn write_origin(path: &Path, origin: &Origin) -> std::io::Result<()> {
    if path.is_dir() {
        std::fs::remove_dir_all(path)?;
    }
    std::fs::write(path, serde_json::to_vec(origin).unwrap_or_default())
}

fn read_state(root: &Path) -> BTreeMap<String, Consent> {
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
        if relative == ORIGIN_FILE {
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

fn private_dir(path: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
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
