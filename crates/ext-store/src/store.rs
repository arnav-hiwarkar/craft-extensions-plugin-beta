use crate::{
    lock::StoreLock,
    reviewed::{Reviewed, admit},
    state::*,
    unpack::{Caps, unpack_into},
};
use craft_ext_core::{
    catalogue::{Revocation, Severity},
    contract::Provided,
    id::{AppId, ExtensionId},
    manifest::{Compat, MANIFEST_NAME, Manifest},
    permission::Permission,
    tier::Tier,
    version::{Version, VersionReq},
};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
#[derive(Debug)]
pub struct StoreError(pub String);
impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for StoreError {}
pub type Result<T> = std::result::Result<T, StoreError>;
pub(crate) fn error(e: impl std::fmt::Display) -> StoreError {
    StoreError(e.to_string())
}
pub fn digest(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}
pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}
pub fn folder_name(id: &ExtensionId) -> String {
    digest(id.as_str().to_ascii_lowercase().as_bytes())[..32].to_string()
}
pub const RELEASES_DIR: &str = "releases";
const STAGING_DIR: &str = "staging";

#[derive(Clone, Debug)]
pub struct Store {
    root: PathBuf,
}
#[derive(Clone, Debug)]
pub struct Installed {
    pub id: ExtensionId,
    pub version: Version,
    pub sha256: String,
    pub dir: PathBuf,
    pub manifest: Manifest,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Runnable {
    Runs,
    DoesNotRun(String),
    Damaged(String),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub id: ExtensionId,
    pub version: Version,
    pub sha256: String,
    pub state: Runnable,
}
impl Store {
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    fn state_path(&self) -> PathBuf {
        self.root.join(STATE_FILE)
    }
    pub fn state(&self) -> Result<StoreState> {
        StoreState::read(&self.state_path())
    }
    fn update<T>(&self, f: impl FnOnce(&mut StoreState) -> Result<T>) -> Result<T> {
        self.update_cleanup(|s| f(s).map(|out| (out, Vec::new())))
    }
    fn update_cleanup<T>(&self, f: impl FnOnce(&mut StoreState) -> Result<(T, Vec<PathBuf>)>) -> Result<T> {
        let _lock = StoreLock::acquire(&self.root)?;
        let mut s = self.state()?;
        let (out, remove) = f(&mut s)?;
        s.generation = s.generation.checked_add(1).ok_or_else(|| error("store generation exhausted"))?;
        let b = serde_json::to_vec(&s).map_err(error)?;
        if b.len() > MAX_STATE_BYTES {
            return Err(error("the store is too large"));
        }
        craft_atomic::atomic_write(&self.state_path(), &b).map_err(error)?;
        for dir in remove {
            if dir.exists() {
                fs::remove_dir_all(dir).map_err(error)?
            }
        }
        Ok(out)
    }
    pub fn package_dir(&self, id: &ExtensionId) -> PathBuf {
        self.root.join(RELEASES_DIR).join(folder_name(id))
    }
    pub fn release_dir(&self, id: &ExtensionId, sha: &str) -> PathBuf {
        self.package_dir(id).join(sha)
    }
    pub fn manifest(&self, s: &StoreState, id: &ExtensionId, v: Version) -> Result<Manifest> {
        let r = s.packages.get(id).and_then(|p| p.releases.get(&v)).ok_or_else(|| error("that release is not installed"))?;
        self.verify(id, v, &r.sha256).map_err(error)
    }
    fn verify(&self, id: &ExtensionId, v: Version, sha: &str) -> std::result::Result<Manifest, String> {
        let dir = self.release_dir(id, sha);
        let text = crate::state_read(dir.join(MANIFEST_NAME), craft_ext_core::manifest::MAX_MANIFEST_BYTES)
            .map_err(|_| format!("release {v} is missing from the store; reinstall it"))?;
        let m = Manifest::parse(&text).map_err(|e| format!("release {v} cannot be read: {e}"))?;
        if &m.id != id || m.version != v {
            return Err(format!("release {v} holds a different plugin; reinstall it"));
        }
        let required = m.contributions.iter().flat_map(|c| c.module.iter().chain(c.files.iter())).chain(m.native.iter().flat_map(|n| n.executables.values()));
        if let Some(missing) = required.into_iter().find(|p| !dir.join(p.as_str()).is_file()) {
            return Err(format!("release {v} is missing {missing}; reinstall it"));
        }
        Ok(m)
    }
    pub fn install_bytes(&self, b: &[u8], tier: Tier, origin: Origin) -> Result<Installed> {
        let reviewed = Reviewed::new(b.to_vec(), tier, origin)?;
        let sha = reviewed.sha256.clone();
        self.install_reviewed(reviewed, &sha)
    }
    pub fn install_reviewed(&self, reviewed: Reviewed, approved: &str) -> Result<Installed> {
        self.install_with(reviewed, approved, || Ok(()))
    }
    fn install_with(&self, reviewed: Reviewed, approved: &str, before_record: impl FnOnce() -> Result<()>) -> Result<Installed> {
        reviewed.check_sha256(approved)?;
        let Reviewed { bytes, sha256: sha, tier, origin, .. } = reviewed;
        let stage = self.root.join(STAGING_DIR).join(format!(
            "{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).map_err(error)?.as_nanos()
        ));
        let package = std::cell::OnceCell::new();
        let result = (|| {
            let m = unpack_into(&bytes, &stage, Caps::default()).map_err(error)?;
            admit(&m, tier, &origin, &sha)?;
            let dir = self.release_dir(&m.id, &sha);
            let _ = package.set(self.package_dir(&m.id));
            let mut moved = false;
            let result = self.update(|s| {
                if s.revocations.iter().any(|r| r.severity >= Severity::BlockNew && r.matches(&m.id, m.version, &sha, origin.vendor())) {
                    return Err(error("this release has been withdrawn"));
                }
                if let Some(p) = s.packages.get(&m.id) {
                    crate::source::check_replacement(&p.origin, &origin)?;
                    if p.origin != origin {
                        for apps in s.apps.values_mut() {
                            if let Some(a) = apps.get_mut(&m.id) {
                                a.grants.clear();
                                a.full_access = false;
                                a.enabled.clear();
                                a.active = None;
                                a.pending = None;
                                a.grant_generation += 1;
                            }
                        }
                    }
                    if let Some(r) = p.releases.get(&m.version) {
                        if r.sha256 != sha {
                            return Err(error("this version already has different bytes"));
                        }
                        if self.verify(&m.id, m.version, &sha).is_ok() {
                            let p = s.packages.get_mut(&m.id).ok_or_else(|| error("package record missing"))?;
                            let release = p.releases.get_mut(&m.version).ok_or_else(|| error("release record missing"))?;
                            release.origin = Some(origin.clone());
                            release.tier = tier;
                            p.origin = origin.clone();
                            return Ok(());
                        }
                    }
                }
                let parent = self.package_dir(&m.id);
                fs::create_dir_all(&parent).map_err(error)?;
                if dir.exists() {
                    fs::remove_dir_all(&dir).map_err(error)?;
                }
                fs::rename(&stage, &dir).map_err(error)?;
                moved = true;
                sync_dir(&parent)?;
                before_record()?;
                s.packages
                    .entry(m.id.clone())
                    .or_insert_with(|| PackageRec { origin: origin.clone(), releases: Default::default() })
                    .releases
                    .insert(m.version, ReleaseRec { sha256: sha.clone(), tier, installed: now(), origin: Some(origin.clone()) });
                if let Some(p) = s.packages.get_mut(&m.id) {
                    p.origin = origin.clone();
                }
                Ok(())
            });
            if result.is_err() && moved {
                let _ = fs::remove_dir_all(&dir);
            }
            result?;
            Ok(Installed { id: m.id.clone(), version: m.version, sha256: sha.clone(), dir, manifest: m })
        })();
        let _ = fs::remove_dir_all(&stage);
        if result.is_err()
            && let Some(package) = package.get()
        {
            let _ = fs::remove_dir(package);
        }
        result
    }
    pub fn list_for(&self, app: &AppId, provided: &Provided) -> Result<Vec<Listed>> {
        let s = self.state()?;
        Ok(s.packages
            .iter()
            .filter_map(|(id, p)| {
                let setup = s.apps.get(app).and_then(|a| a.get(id));
                let v = setup.and_then(|a| a.active).or_else(|| p.releases.keys().next_back().copied())?;
                let Some(r) = p.releases.get(&v) else {
                    return Some(Listed { id: id.clone(), version: v, sha256: String::new(), state: Runnable::Damaged(format!("release {v} is missing from the store; reinstall it")) });
                };
                let quarantine = setup.and_then(|a| a.quarantine.as_ref()).filter(|q| q.version == v);
                let state = match (self.verify(id, v, &r.sha256), quarantine) {
                    (Err(why), _) => Runnable::Damaged(why),
                    (Ok(_), _) if s.blocked(id, v, &r.sha256, Severity::Disable) => Runnable::DoesNotRun("this release has been withdrawn".into()),
                    (Ok(_), Some(q)) => Runnable::DoesNotRun(format!("stopped after a problem: {}", q.reason)),
                    (Ok(m), None) => match m.compat(app, provided) {
                        Compat::Incompatible { reasons } => Runnable::DoesNotRun(reasons.join("; ")),
                        _ => Runnable::Runs,
                    },
                };
                Some(Listed { id: id.clone(), version: v, sha256: r.sha256.clone(), state })
            })
            .collect())
    }
    pub fn private_dir(&self, app: &AppId, id: &ExtensionId) -> PathBuf {
        self.root.join("data").join(app.as_str()).join(folder_name(id))
    }
    pub fn set_active(&self, app: &AppId, id: &ExtensionId, v: Version) -> Result<()> {
        self.update(|s| {
            let m = self.manifest(s, id, v)?;
            let r = &s.packages[id].releases[&v];
            if s.blocked(id, v, &r.sha256, Severity::BlockNew) {
                return Err(error("this release has been withdrawn"));
            }
            if !m.apps.contains(app) {
                return Err(error("this plugin does not support this app"));
            }
            let p = &s.packages[id];
            let release_origin = p.releases[&v].origin.clone().unwrap_or_else(|| p.origin.clone());
            if p.origin != release_origin && !matches!((&p.origin, &release_origin), (Origin::Local { .. }, Origin::Local { .. })) {
                for apps in s.apps.values_mut() {
                    if let Some(a) = apps.get_mut(id) {
                        a.grants.clear(); a.full_access = false; a.enabled.clear(); a.active = None; a.pending = None; a.grant_generation += 1;
                    }
                }
            }
            if let Some(p) = s.packages.get_mut(id) {
                p.origin = release_origin;
            }
            let setup = s.apps.entry(app.clone()).or_default().entry(id.clone()).or_default();
            if m.is_native() && setup.active != Some(v) && setup.full_access {
                setup.full_access = false;
                setup.grant_generation += 1;
            }
            let widened = m.permissions_for(app, |c| setup.enabled.contains(c)).0.iter().any(|p| !setup.grants.iter().any(|g| g.covers(p)));
            let native_on = m.contributions.iter().any(|c| setup.enabled.contains(&c.id) && m.needs_native(c));
            if widened || (native_on && (setup.active != Some(v) || !setup.full_access)) {
                setup.pending = Some(v)
            } else {
                setup.active = Some(v);
                setup.pending = None;
            }
            Ok(())
        })
    }
    pub fn accept_pending(&self, app: &AppId, id: &ExtensionId) -> Result<()> {
        self.update(|s| {
            let a = s.apps.get(app).and_then(|a| a.get(id)).ok_or_else(|| error("there is no pending release"))?;
            let v = a.pending.ok_or_else(|| error("there is no pending release"))?;
            let m = self.manifest(s, id, v)?;
            if s.blocked(id, v, &s.packages[id].releases[&v].sha256, Severity::BlockNew) {
                return Err(error("this release has been withdrawn"));
            }
            let native_on = m.contributions.iter().any(|c| a.enabled.contains(&c.id) && m.needs_native(c));
            if (native_on && !a.full_access)
                || m.permissions_for(app, |c| a.enabled.contains(c)).0.iter().any(|p| !a.grants.iter().any(|g| g.covers(p)))
            {
                return Err(error("grant the required access before accepting this release"));
            }
            let a = s.apps.entry(app.clone()).or_default().entry(id.clone()).or_default();
            a.active = Some(v);
            a.pending = None;
            Ok(())
        })
    }

    pub fn set_pin(&self, app: &AppId, id: &ExtensionId, pin: Option<VersionReq>) -> Result<()> {
        self.setup(app, id, |a| {
            a.pin = pin;
            Ok(())
        })
    }
    fn setup(&self, app: &AppId, id: &ExtensionId, f: impl FnOnce(&mut AppSetup) -> Result<()>) -> Result<()> {
        self.update(|s| {
            if !s.packages.contains_key(id) {
                return Err(error("that plugin is not installed"));
            }
            f(s.apps.entry(app.clone()).or_default().entry(id.clone()).or_default())
        })
    }
    pub fn set_enabled(&self, app: &AppId, id: &ExtensionId, c: &str, on: bool) -> Result<()> {
        self.set_enabled_checked(app, id, c, on, None)
    }
    pub fn set_enabled_checked(&self, app: &AppId, id: &ExtensionId, c: &str, on: bool, context: Option<(&craft_ext_core::contract::Provided, &str)>) -> Result<()> {
        self.update(|s| {
            let a = s.apps.get(app).and_then(|a| a.get(id)).ok_or_else(|| error("choose an active release first"))?;
            let v = a.active.ok_or_else(|| error("choose an active release first"))?;
            let m = self.manifest(s, id, v)?;
            let contribution = m.contributions_for(app).find(|x| x.id == c).ok_or_else(|| error("this contribution is unavailable"))?;
            if on && let Some((provided, platform)) = context {
                if let Some((_, reason)) = provided.unsupported.iter().find(|(kind, _)| *kind == contribution.kind) {
                    return Err(error(reason));
                }
                if let Some(reason) = contribution.contract.check(provided) {
                    return Err(error(reason));
                }
                if let craft_ext_core::manifest::Compat::Incompatible { reasons } = m.compat(app, provided) {
                    return Err(error(reasons.join("; ")));
                }
                if m.native.as_ref().is_some_and(|n| !n.executables.contains_key(platform)) {
                    return Err(error("no native executable for this platform"));
                }
            }
            if on
                && (s.blocked(id, v, &s.packages[id].releases[&v].sha256, Severity::BlockNew)
                    || contribution.permissions.iter().any(|p| !a.grants.iter().any(|g| g.covers(p)))
                    || (m.needs_native(contribution) && !a.full_access))
            {
                return Err(error("grant the required access before enabling this contribution"));
            }
            let a = s.apps.entry(app.clone()).or_default().entry(id.clone()).or_default();
            if on {
                a.enabled.insert(c.into());
            } else if a.enabled.remove(c) {
                a.grant_generation += 1;
            }
            Ok(())
        })
    }
    pub fn grant(&self, app: &AppId, id: &ExtensionId, p: Permission) -> Result<()> {
        self.setup(app, id, |a| {
            a.grants.insert(p);
            a.grant_generation += 1;
            Ok(())
        })
    }
    pub fn revoke(&self, app: &AppId, id: &ExtensionId, p: &Permission) -> Result<()> {
        self.setup(app, id, |a| {
            a.grants.remove(p);
            a.grant_generation += 1;
            Ok(())
        })
    }
    pub fn set_full_access(&self, app: &AppId, id: &ExtensionId, on: bool) -> Result<()> {
        self.setup(app, id, |a| {
            a.full_access = on;
            a.grant_generation += 1;
            Ok(())
        })
    }
    pub fn restore_setup(&self, app: &AppId, id: &ExtensionId, setup: Option<crate::state::AppSetup>) -> Result<()> {
        self.update(|s| {
            let apps = s.apps.entry(app.clone()).or_default();
            let generation = apps.get(id).map_or(0, |a| a.grant_generation) + 1;
            match setup {
                Some(mut previous) => {
                    previous.grant_generation = previous.grant_generation.max(generation);
                    apps.insert(id.clone(), previous);
                }
                None => {
                    apps.remove(id);
                }
            }
            Ok(())
        })
    }
    pub fn quarantine(&self, app: &AppId, id: &ExtensionId, v: Version, reason: &str) -> Result<()> {
        self.setup(app, id, |a| {
            a.quarantine = Some(crate::state::Quarantine { version: v, reason: reason.chars().take(300).collect(), at: now() });
            a.grant_generation += 1;
            Ok(())
        })
    }
    pub fn clear_quarantine(&self, app: &AppId, id: &ExtensionId) -> Result<()> {
        self.setup(app, id, |a| {
            a.quarantine = None;
            a.grant_generation += 1;
            Ok(())
        })
    }
    fn run_marker(&self, app: &AppId, pid: u32) -> std::path::PathBuf {
        self.root().join(format!("running-{}-{pid}.json", app.as_str()))
    }
    pub fn begin_run(&self, app: &AppId, running: &[ExtensionId]) -> Option<Vec<ExtensionId>> {
        let me = std::process::id();
        let prefix = format!("running-{}-", app.as_str());
        let mut crashed: Vec<ExtensionId> = Vec::new();
        let mut found = false;
        for entry in std::fs::read_dir(self.root()).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(pid) = name.strip_prefix(&prefix).and_then(|r| r.strip_suffix(".json")).and_then(|p| p.parse::<u32>().ok()) else { continue };
            if pid == me || process_alive(pid) {
                continue;
            }
            found = true;
            let ids = std::fs::read(entry.path()).ok().and_then(|b| serde_json::from_slice::<Vec<ExtensionId>>(&b).ok()).unwrap_or_default();
            for id in ids {
                if !crashed.contains(&id) {
                    crashed.push(id);
                }
            }
            let _ = std::fs::remove_file(entry.path());
        }
        let _ = std::fs::create_dir_all(self.root());
        let _ = std::fs::write(self.run_marker(app, me), serde_json::to_vec(running).unwrap_or_default());
        found.then_some(crashed)
    }
    pub fn end_run(&self, app: &AppId) {
        let _ = std::fs::remove_file(self.run_marker(app, std::process::id()));
    }
    pub fn uninstall(&self, id: &ExtensionId) -> Result<()> {
        self.update_cleanup(|s| {
            s.packages.remove(id);
            let mut remove = vec![self.package_dir(id)];
            for (app, a) in &mut s.apps {
                a.remove(id);
                remove.push(self.private_dir(app, id));
            }
            let data = self.root.join("data");
            if data.exists() {
                for entry in fs::read_dir(data).map_err(error)? {
                    let entry = entry.map_err(error)?;
                    if entry.file_type().map_err(error)?.is_dir() {
                        remove.push(entry.path().join(folder_name(id)));
                    }
                }
            }
            Ok(((), remove))
        })
    }
    pub fn remove_unused_versions(&self) -> Result<()> {
        self.update_cleanup(|s| {
            let mut remove = vec![];
            for (id, p) in &mut s.packages {
                p.releases.retain(|v, r| {
                    let keep = s
                        .apps
                        .values()
                        .filter_map(|a| a.get(id))
                        .any(|a| a.active == Some(*v) || a.pending == Some(*v) || a.pin.is_some_and(|p| p.matches(*v)));
                    if !keep {
                        remove.push(self.release_dir(id, &r.sha256));
                    }
                    keep
                });
            }
            Ok(((), remove))
        })
    }
    pub fn apply_revocations(&self, list: Vec<Revocation>) -> Result<Vec<(ExtensionId, Version)>> {
        self.update(|s| {
            s.revocations = list;
            Ok(s.packages
                .iter()
                .flat_map(|(id, p)| {
                    p.releases.iter().filter(|(v, r)| s.blocked(id, **v, &r.sha256, Severity::BlockNew)).map(|(v, _)| (id.clone(), *v))
                })
                .collect())
        })
    }
    pub fn publish_catalogue(&self, serial: u64, now: u64, revocations: Vec<Revocation>) -> Result<()> {
        self.publish_catalogue_with(serial, now, revocations, || Ok(()))
    }
    pub fn publish_catalogue_with(&self, serial: u64, now: u64, revocations: Vec<Revocation>, write_cache: impl FnOnce() -> Result<()>) -> Result<()> {
        self.update(|s| {
            if serial < s.catalogue_serial { return Err(error("the catalogue is older than one already seen")); }
            write_cache()?;
            s.revocations = revocations;
            s.catalogue_serial = serial;
            s.last_refresh = now;
            Ok(())
        })
    }
    pub fn record_catalogue(&self, serial: u64, now: u64) -> Result<()> {
        self.update(|s| {
            if serial < s.catalogue_serial {
                return Err(error("the catalogue is older than one already seen"));
            }
            s.catalogue_serial = serial;
            s.last_refresh = now;
            Ok(())
        })
    }
}

#[cfg(unix)]
fn process_alive(pid: u32) -> bool {
    ["/bin/kill", "/usr/bin/kill"].into_iter().find(|k| std::path::Path::new(k).exists()).is_some_and(|kill| {
        std::process::Command::new(kill)
            .args(["-0", &pid.to_string()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

#[cfg(windows)]
fn process_alive(pid: u32) -> bool {
    std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH"])
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(&pid.to_string()))
}

#[cfg(not(any(unix, windows)))]
fn process_alive(_pid: u32) -> bool {
    true
}

fn sync_dir(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    craft_atomic::sync_file(&fs::File::open(dir).map_err(error)?).map_err(error)?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

#[cfg(test)]
mod crash_tests {
    #![allow(clippy::unwrap_used, clippy::panic)]
    use super::*;
    use crate::testutil::package;

    fn catalogue() -> Origin {
        Origin::Catalogue { vendor: "example".into(), repo: "test".into() }
    }

    fn review(version: &str) -> (Reviewed, String) {
        let r = Reviewed::new(package(version, "", b"wasm"), Tier::Community, catalogue()).unwrap();
        let sha = r.sha256.clone();
        (r, sha)
    }

    #[test]
    fn a_crash_during_an_update_keeps_the_old_install() {
        let t = tempfile::tempdir().unwrap();
        let store = Store::at(t.path());
        let app = AppId::new("photocraft").unwrap();
        let (v1, sha1) = review("1.0.0");
        let old = store.install_reviewed(v1, &sha1).unwrap();
        store.set_active(&app, &old.id, old.version).unwrap();
        let before = store.state().unwrap();

        let (v2, sha2) = review("2.0.0");
        let crashed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| store.install_with(v2.clone(), &sha2, || panic!("power cut"))));
        assert!(crashed.is_err());

        let after = store.state().unwrap();
        assert_eq!(after.generation, before.generation);
        assert_eq!(after.packages[&old.id].releases.keys().copied().collect::<Vec<_>>(), [Version::new(1, 0, 0)]);
        assert_eq!(after.apps[&app][&old.id].active, Some(Version::new(1, 0, 0)));
        assert_eq!(store.manifest(&after, &old.id, old.version).unwrap(), old.manifest);
        let provided = Provided::new(&[("app.session", 1, 0)]);
        assert_eq!(store.list_for(&app, &provided).unwrap()[0].state, Runnable::Runs);
        assert_eq!(store.list_for(&app, &provided).unwrap()[0].version, Version::new(1, 0, 0));

        let retried = store.install_reviewed(v2, &sha2).unwrap();
        assert_eq!(retried.version, Version::new(2, 0, 0));
        assert_eq!(fs::read(retried.dir.join("run.wasm")).unwrap(), b"wasm");
        assert_eq!(fs::read(old.dir.join("run.wasm")).unwrap(), b"wasm");
    }

    #[test]
    fn a_first_install_that_fails_after_writing_the_bundle_leaves_no_folder() {
        let t = tempfile::tempdir().unwrap();
        let store = Store::at(t.path());
        let (r, sha) = review("1.0.0");
        let id = r.manifest.id.clone();
        let e = store.install_with(r, &sha, || Err(error("disk full"))).unwrap_err();
        assert_eq!(e.to_string(), "disk full");
        assert!(!store.package_dir(&id).exists());
        assert!(store.state().unwrap().packages.is_empty());
        assert_eq!(fs::read_dir(t.path().join(STAGING_DIR)).unwrap().count(), 0);
    }
}
