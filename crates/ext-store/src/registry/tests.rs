use super::*;
use craft_ext_core::version::VersionReq;
use std::path::Path;
use tempfile::TempDir;

const GLOW: &str = "io.github.alice.glow";

fn bundle(version: &str, permissions: &[&str]) -> TempDir {
    let dir = TempDir::new().unwrap();
    let manifest = serde_json::json!({
        "id": GLOW, "name": "Glow", "version": version, "entry": {"wasm": "glow.wasm"}, "permissions": permissions
    });
    std::fs::write(dir.path().join(MANIFEST_FILE), manifest.to_string()).unwrap();
    std::fs::write(dir.path().join("glow.wasm"), b"\0asm\x01\0\0\0").unwrap();
    dir
}

fn revocation(severity: Severity) -> Revocation {
    Revocation {
        id: Some(ExtensionId::new(GLOW).unwrap()),
        versions: Some(VersionReq::parse("^1").unwrap()),
        sha256: None,
        vendor: None,
        severity,
        reason: "Uploads documents".into(),
        date: "2026-11-27".into(),
    }
}

fn apps(suite: &Path) -> (Registry, Registry) {
    (Registry::for_app(suite, "effectcraft"), Registry::for_app(suite, "photocraft"))
}

#[test]
fn a_plugin_installs_once_and_each_app_enables_it_on_its_own() {
    let suite = TempDir::new().unwrap();
    let source = bundle("1.0.0", &["clipboard"]);
    let (mut ec, mut pc) = apps(suite.path());
    let before = ec.generation();
    let installed = ec.install(source.path()).unwrap();
    assert_eq!(installed.dir, suite.path().join("plugins").join(GLOW));
    assert!(ec.generation() > before);

    let seen: Vec<_> = pc.bundles().into_iter().flatten().map(|b| b.dir).collect();
    assert_eq!(seen, std::slice::from_ref(&installed.dir), "the other app sees the same install");
    assert_eq!(ec.grants(&installed), Err(Refusal::NotApproved), "an install enables nothing");
    assert_eq!(pc.grants(&installed), Err(Refusal::NotApproved));

    ec.approve(&installed).unwrap();
    assert_eq!(Registry::for_app(suite.path(), "effectcraft").grants(&installed), Ok(BTreeSet::from([Permission::Clipboard])));
    assert_eq!(Registry::for_app(suite.path(), "photocraft").grants(&installed), Err(Refusal::NotApproved));
    assert!(suite.path().join("apps/effectcraft/state.json").is_file());
    assert!(!suite.path().join("apps/photocraft/state.json").exists());

    pc.approve(&installed).unwrap();
    assert_eq!(pc.app_ids(), ["effectcraft", "photocraft"]);
    ec.disable(GLOW).unwrap();
    assert_eq!(Registry::for_app(suite.path(), "effectcraft").grants(&installed), Err(Refusal::Disabled));
    assert_eq!(Registry::for_app(suite.path(), "photocraft").grants(&installed), Ok(BTreeSet::from([Permission::Clipboard])));
}

#[test]
fn an_update_asking_for_more_waits_for_consent_in_every_app() {
    let suite = TempDir::new().unwrap();
    let (mut ec, mut pc) = apps(suite.path());
    let installed = ec.install(bundle("1.0.0", &[]).path()).unwrap();
    ec.approve(&installed).unwrap();
    pc.approve(&installed).unwrap();
    let wider = ec.install(bundle("1.1.0", &["files.read"]).path()).unwrap();
    assert!(matches!(ec.grants(&wider), Err(Refusal::Wider)));
    assert!(matches!(pc.grants(&wider), Err(Refusal::Wider)));
    ec.approve(&wider).unwrap();
    assert_eq!(ec.grants(&wider), Ok(BTreeSet::from([Permission::FilesRead])));
    assert!(matches!(pc.grants(&wider), Err(Refusal::Wider)));
}

fn loaded(suite: &Path, app: &str) -> (String, Result<BTreeSet<Permission>, Refusal>) {
    let registry = Registry::for_app(suite, app);
    let bundle = registry.bundles().pop().unwrap().unwrap();
    let grants = registry.approved(&bundle).map(|approved| approved.grants);
    (bundle.manifest.version, grants)
}

#[test]
fn each_app_keeps_the_version_it_approved_until_it_consents_to_a_wider_update() {
    let suite = TempDir::new().unwrap();
    let (mut ec, mut pc) = apps(suite.path());
    let installed = ec.install(bundle("1.0.0", &[]).path()).unwrap();
    ec.approve(&installed).unwrap();
    pc.approve(&installed).unwrap();
    let wider = ec.install(bundle("1.1.0", &["files.read"]).path()).unwrap();
    assert_ne!(wider.dir, installed.dir, "a wider update waits beside the live bundle");
    assert_eq!(Bundle::open(&installed.dir).unwrap().manifest.version, "1.0.0");
    assert_eq!(loaded(suite.path(), "effectcraft"), ("1.0.0".into(), Ok(BTreeSet::new())));
    assert_eq!(loaded(suite.path(), "photocraft"), ("1.0.0".into(), Ok(BTreeSet::new())));

    Registry::for_app(suite.path(), "effectcraft").approve(&wider).unwrap();
    assert_eq!(loaded(suite.path(), "effectcraft"), ("1.1.0".into(), Ok(BTreeSet::from([Permission::FilesRead]))));
    assert_eq!(loaded(suite.path(), "photocraft"), ("1.0.0".into(), Ok(BTreeSet::new())), "an app that did not consent stays on the old version");
    assert_eq!(Bundle::open(&installed.dir).unwrap().manifest.version, "1.0.0");

    let again = ec.install(bundle("1.2.0", &["files.read", "clipboard"]).path());
    assert!(matches!(again, Err(BundleError::UpdateWaiting(..))), "a third version never displaces one an app still runs");

    pc.disable(GLOW).unwrap();
    assert_eq!(Bundle::open(&installed.dir).unwrap().manifest.version, "1.1.0", "the update goes live once no app uses the old version");
    assert!(Registry::for_app(suite.path(), "photocraft").pending(GLOW).is_none());
    assert_eq!(loaded(suite.path(), "effectcraft"), ("1.1.0".into(), Ok(BTreeSet::from([Permission::FilesRead]))));
}

#[test]
fn an_interrupted_promotion_or_staging_recovers_to_whole_bundles_each_app_approved() {
    for crash in ["consented", "retired", "published", "restaging"] {
        let suite = TempDir::new().unwrap();
        let (mut ec, mut pc) = apps(suite.path());
        let installed = ec.install(bundle("1.0.0", &[]).path()).unwrap();
        ec.approve(&installed).unwrap();
        pc.approve(&installed).unwrap();
        let wider = ec.install(bundle("1.1.0", &["files.read"]).path()).unwrap();
        ec.approve(&wider).unwrap();
        let (live, staged) = (ec.root().join(GLOW), ec.staged_dir(GLOW));
        let expected = if crash == "restaging" {
            std::fs::rename(&staged, staged.with_file_name(format!("{REPLACED_DIR}{GLOW}-1-0"))).unwrap();
            copy_dir(bundle("1.1.1", &["files.read"]).path(), &ec.root().join(format!("{INSTALLING_DIR}{GLOW}-1-0"))).unwrap();
            [("effectcraft", "1.1.0", true), ("photocraft", "1.0.0", true)]
        } else {
            pc.update(|consents| {
                consents.get_mut(GLOW).unwrap().enabled = false;
                Ok(())
            })
            .unwrap();
            let retired = ec.root().join(format!("{REPLACED_DIR}{GLOW}-1-0"));
            if crash != "consented" {
                std::fs::rename(&live, &retired).unwrap();
            }
            if crash == "published" {
                std::fs::rename(&staged, &live).unwrap();
            }
            [("effectcraft", "1.1.0", true), ("photocraft", "1.1.0", false)]
        };
        for (app, version, runs) in expected {
            let (found, grants) = loaded(suite.path(), app);
            assert_eq!((found.as_str(), grants.is_ok()), (version, runs), "{crash} {app}");
        }
        let reopened = Registry::for_app(suite.path(), "effectcraft");
        assert_eq!(reopened.pending(GLOW).is_some(), crash == "restaging", "{crash}");
        let leftovers: Vec<_> = [reopened.root().to_path_buf(), reopened.root().join(STAGED_DIR)]
            .iter()
            .flat_map(|dir| std::fs::read_dir(dir).unwrap())
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|name| [UNPACKING_DIR, INSTALLING_DIR, REPLACED_DIR, REMOVING_DIR].iter().any(|prefix| name.starts_with(prefix)))
            .collect();
        assert_eq!(leftovers, Vec::<String>::new(), "{crash}");
    }
}

#[test]
fn uninstall_removes_a_staged_update_too() {
    let suite = TempDir::new().unwrap();
    let (mut ec, _) = apps(suite.path());
    let installed = ec.install(bundle("1.0.0", &[]).path()).unwrap();
    ec.approve(&installed).unwrap();
    let wider = ec.install(bundle("1.1.0", &["files.read"]).path()).unwrap();
    assert!(wider.dir.is_dir());
    ec.uninstall(GLOW).unwrap();
    assert!(!wider.dir.exists());
    assert!(ec.pending(GLOW).is_none());
    let fresh = ec.install(bundle("2.0.0", &["clipboard"]).path()).unwrap();
    assert_eq!(fresh.dir, installed.dir, "a later install goes live, not beside a stale copy");
}

#[test]
fn a_version_approved_in_another_app_cannot_be_reused_with_other_files() {
    let suite = TempDir::new().unwrap();
    let (mut ec, mut pc) = apps(suite.path());
    let installed = ec.install(bundle("1.0.0", &[]).path()).unwrap();
    ec.approve(&installed).unwrap();
    let other = bundle("1.0.0", &[]);
    std::fs::write(other.path().join("extra.txt"), b"more").unwrap();
    assert!(matches!(pc.install(other.path()), Err(BundleError::VersionReused(..))));
}

#[test]
fn revocations_refuse_install_enable_and_load_by_severity() {
    let suite = TempDir::new().unwrap();
    let (mut ec, _) = apps(suite.path());
    let source = bundle("1.0.0", &[]);

    ec.set_revocations(vec![revocation(Severity::BlockNew)]);
    assert!(matches!(ec.install(source.path()), Err(BundleError::Refused(_, Refusal::Revoked(Severity::BlockNew)))));

    ec.set_revocations(vec![revocation(Severity::Advisory)]);
    let installed = ec.install(source.path()).unwrap();
    assert_eq!(ec.revocation(&installed.manifest).unwrap().severity, Severity::Advisory);

    ec.set_revocations(vec![revocation(Severity::BlockNew)]);
    assert!(matches!(ec.approve(&installed), Err(BundleError::Refused(_, Refusal::Revoked(Severity::BlockNew)))));
    ec.set_revocations(Vec::new());
    ec.approve(&installed).unwrap();
    ec.set_revocations(vec![revocation(Severity::BlockNew)]);
    assert_eq!(ec.grants(&installed), Ok(BTreeSet::new()), "a blocked plugin already enabled keeps running");

    ec.set_revocations(vec![revocation(Severity::Disable)]);
    assert_eq!(ec.grants(&installed), Err(Refusal::Revoked(Severity::Disable)));
    assert!(matches!(ec.approve(&installed), Err(BundleError::Refused(_, Refusal::Revoked(Severity::Disable)))));
    assert_eq!(Refusal::Revoked(Severity::Disable).to_string(), "the store withdrew it and turned it off everywhere");

    let mut later = revocation(Severity::Disable);
    later.versions = Some(VersionReq::parse("^2").unwrap());
    ec.set_revocations(vec![later]);
    assert_eq!(ec.grants(&installed), Ok(BTreeSet::new()), "other versions are not affected");
}

#[test]
fn a_store_install_records_its_archive_digest_and_cannot_be_replaced_by_a_file() {
    let suite = TempDir::new().unwrap();
    let (mut ec, _) = apps(suite.path());
    let sha = "ab".repeat(32);
    let installed = ec.install_from_store(bundle("1.0.0", &[]).path(), Origin::store(&sha, "alice")).unwrap();
    ec.approve(&installed).unwrap();
    assert_eq!(ec.origin(GLOW), Some(Origin::store(&sha, "alice")));
    assert!(matches!(ec.install(bundle("1.1.0", &[]).path()), Err(BundleError::WouldReplaceStorePackage(_))));
    assert!(ec.install_from_store(bundle("1.1.0", &[]).path(), Origin::store(&"cd".repeat(32), "alice")).is_ok());

    let by_digest = Revocation { id: None, versions: None, sha256: Some("cd".repeat(32)), ..revocation(Severity::Disable) };
    ec.set_revocations(vec![by_digest]);
    assert_eq!(ec.grants(&Bundle::open(&installed.dir).unwrap()), Err(Refusal::Revoked(Severity::Disable)));
    let by_vendor = Revocation { id: None, versions: None, vendor: Some("alice".into()), ..revocation(Severity::Disable) };
    ec.set_revocations(vec![by_vendor]);
    assert_eq!(ec.revocation(&installed.manifest).map(|r| r.severity), Some(Severity::Disable));

    ec.uninstall(GLOW).unwrap();
    assert_eq!(ec.origin(GLOW), None);
    assert!(ec.install(bundle("1.0.0", &[]).path()).is_ok(), "after removal a file may use the id");
}

#[test]
fn protected_paths_cover_consents_generation_and_every_bundle_including_later_ones() {
    let suite = TempDir::new().unwrap();
    let (mut ec, _) = apps(suite.path());
    let installed = ec.install(bundle("1.0.0", &[]).path()).unwrap();
    ec.approve(&installed).unwrap();
    let protected = ec.protected_paths(GLOW);
    let later = ec.root().join(".installing-io.github.bob.other");
    let kept = suite.path().join("downloads").join(GLOW).join("0.9.0.craftplugin");
    let cache = suite.path().join("catalogue").join("index.signed");
    for must in
        [suite.path().join("apps"), suite.path().join("generation"), installed.dir.clone(), ec.data_dir("io.github.bob.other"), later, kept, cache]
    {
        assert!(protected.iter().any(|p| must.starts_with(p)), "{must:?} under {protected:?}");
    }

    let legacy = TempDir::new().unwrap();
    let single = Registry::open(legacy.path());
    let protected = single.protected_paths(GLOW);
    assert!(protected.contains(&legacy.path().join("state.json")));
}

#[test]
fn revocations_fail_closed_when_the_id_or_version_cannot_be_read() {
    let suite = TempDir::new().unwrap();
    let (mut ec, _) = apps(suite.path());
    ec.set_revocations(vec![revocation(Severity::BlockNew)]);
    let loose = bundle("build-7", &[]);
    assert!(matches!(ec.install(loose.path()), Err(BundleError::Refused(_, Refusal::Revoked(Severity::BlockNew)))));

    ec.set_revocations(Vec::new());
    let odd = bundle("1.0.0", &[]);
    let manifest = serde_json::json!({"id": "io.github.alice.glow-", "name": "Glow", "version": "1.0.0", "entry": {"wasm": "glow.wasm"}});
    std::fs::write(odd.path().join(MANIFEST_FILE), manifest.to_string()).unwrap();
    assert!(Manifest::parse(&manifest.to_string()).is_ok());
    assert!(matches!(ec.install(odd.path()), Err(BundleError::Refused(_, Refusal::Unchecked(_)))));
}

#[test]
fn installs_from_two_apps_at_once_both_finish_and_leave_no_staging_behind() {
    let suite = TempDir::new().unwrap();
    let source = bundle("1.0.0", &[]);
    std::thread::scope(|scope| {
        let runs: Vec<_> = ["effectcraft", "photocraft"]
            .map(|app| {
                let (suite, source) = (suite.path(), source.path());
                scope.spawn(move || (0..8).map(|_| Registry::for_app(suite, app).install(source).map(|_| ())).collect::<Result<Vec<_>, _>>())
            })
            .into_iter()
            .collect();
        for run in runs {
            run.join().unwrap().unwrap();
        }
    });
    let registry = Registry::for_app(suite.path(), "effectcraft");
    assert_eq!(registry.bundles().len(), 1);
    assert_eq!(registry.origin(GLOW), Some(Origin::file()));
    let leftovers: Vec<_> = std::fs::read_dir(registry.root())
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|name| [UNPACKING_DIR, INSTALLING_DIR, REPLACED_DIR].iter().any(|prefix| name.starts_with(prefix)))
        .collect();
    assert_eq!(leftovers, Vec::<String>::new());
}

#[test]
fn an_interrupted_swap_leaves_one_whole_bundle_with_its_own_origin() {
    let (old, new) = ("ab".repeat(32), "cd".repeat(32));
    for (crash, version, sha) in [("staged", "1.0.0", &old), ("retired", "1.0.0", &old), ("published", "1.1.0", &new)] {
        let suite = TempDir::new().unwrap();
        let mut ec = Registry::for_app(suite.path(), "effectcraft");
        let source = bundle("1.0.0", &[]);
        let installed = ec.install_from_store(source.path(), Origin::store(&old, "alice")).unwrap();
        assert_eq!(installed.digest().unwrap(), Bundle::open(source.path()).unwrap().digest().unwrap(), "the origin is outside the digest");
        let live = ec.root().join(GLOW);
        let staged = ec.root().join(format!("{INSTALLING_DIR}{GLOW}-1-0"));
        let retired = ec.root().join(format!("{REPLACED_DIR}{GLOW}-1-0"));
        copy_dir(bundle("1.1.0", &[]).path(), &staged).unwrap();
        write_origin(&staged.join(ORIGIN_FILE), &Origin::store(&new, "alice")).unwrap();
        if crash != "staged" {
            std::fs::rename(&live, &retired).unwrap();
        }
        if crash == "published" {
            std::fs::rename(&staged, &live).unwrap();
        }
        let reopened = Registry::for_app(suite.path(), "photocraft");
        let versions: Vec<String> = reopened.bundles().into_iter().flatten().map(|b| b.manifest.version).collect();
        assert_eq!(versions, [version], "{crash}");
        assert_eq!(reopened.origin(GLOW), Some(Origin::store(sha, "alice")), "{crash}");
        assert!(!retired.exists(), "{crash}");
        drop(reopened.lock_installs().unwrap());
        let leftovers: Vec<_> = std::fs::read_dir(reopened.root())
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|name| [UNPACKING_DIR, INSTALLING_DIR, REPLACED_DIR].iter().any(|prefix| name.starts_with(prefix)))
            .collect();
        assert_eq!(leftovers, Vec::<String>::new(), "{crash}");
    }
}

#[test]
fn approval_is_refused_when_plugin_json_changed_after_it_was_read() {
    let suite = TempDir::new().unwrap();
    let (mut ec, _) = apps(suite.path());
    let installed = ec.install(bundle("1.0.0", &[]).path()).unwrap();
    let manifest = installed.dir.join(MANIFEST_FILE);
    std::fs::write(&manifest, std::fs::read_to_string(&manifest).unwrap().replace("[]", "[\"clipboard\"]")).unwrap();
    assert!(matches!(ec.approve(&installed), Err(BundleError::Refused(_, Refusal::Changed(_)))));
    assert_eq!(ec.consent(GLOW), None);
}
