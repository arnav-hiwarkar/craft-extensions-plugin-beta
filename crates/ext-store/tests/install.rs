#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use craft_ext_core::{
    catalogue::{Revocation, Severity},
    contract::Provided,
    id::{AppId, ExtensionId},
    manifest::MANIFEST_NAME,
    path::PathError,
    tier::Tier,
    version::Version,
};
use craft_ext_store::{
    Reviewed, Store,
    state::Origin,
    store::{Listed, RELEASES_DIR, Runnable, digest, folder_name},
    unpack::{Caps, MAX_ENTRIES, UnpackError, check, unpack_into},
};
use std::io::{Cursor, Write};

fn zip_with(entries: &[(&str, &[u8])], comment: &str) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(Cursor::new(vec![]));
    for (name, b) in entries {
        if let Some(dir) = name.strip_suffix('/') {
            w.add_directory(dir, zip::write::SimpleFileOptions::default()).unwrap();
        } else {
            w.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(b).unwrap();
        }
    }
    w.set_comment(comment).unwrap();
    w.finish().unwrap().into_inner()
}

fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    zip_with(entries, "")
}

fn manifest(id: &str, version: &str, session: &str) -> String {
    format!(
        r#"schema = 2
id = "{id}"
name = "Test"
version = "{version}"
license = "MIT"
source = "https://github.com/example/test"
summary = "Test package"
apps = ["photocraft"]
[[contribution]]
id = "run"
kind = "command"
contract = "app.session@{session}"
label = "Run"
module = "run.wasm"
"#
    )
}

fn package_with(id: &str, version: &str, session: &str, extra: &[(&str, &[u8])]) -> Vec<u8> {
    let text = manifest(id, version, session);
    let mut entries: Vec<(&str, &[u8])> = vec![(MANIFEST_NAME, text.as_bytes()), ("run.wasm", b"wasm")];
    entries.extend_from_slice(extra);
    zip_of(&entries)
}

fn package(version: &str) -> Vec<u8> {
    package_with("org.example.test", version, "1.0", &[])
}

fn catalogue() -> Origin {
    Origin::Catalogue { vendor: "example".into(), repo: "test".into() }
}

fn photocraft() -> AppId {
    AppId::new("photocraft").unwrap()
}

fn id() -> ExtensionId {
    ExtensionId::new("org.example.test").unwrap()
}

fn provides(minor: u32) -> Provided {
    Provided::new(&[("app.session", 1, minor)])
}

fn unpack_err(bytes: &[u8]) -> UnpackError {
    check(bytes, Caps::default()).unwrap_err()
}

fn store_root_entries(store: &Store, dir: &str) -> Vec<String> {
    std::fs::read_dir(store.root().join(dir)).map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default()
}

#[test]
fn a_package_round_trips_through_check_and_unpack() {
    let bytes = package("1.2.0");
    let checked = check(&bytes, Caps::default()).unwrap();
    assert_eq!((checked.id.as_str(), checked.version.to_string()), ("org.example.test", "1.2.0".to_string()));
    let t = tempfile::tempdir().unwrap();
    let unpacked = unpack_into(&bytes, &t.path().join("out"), Caps::default()).unwrap();
    assert_eq!(unpacked, checked);
    assert_eq!(std::fs::read(t.path().join("out/run.wasm")).unwrap(), b"wasm");
    assert_eq!(digest(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
}

#[test]
fn trailing_bytes_comments_and_leading_junk_are_refused() {
    let bytes = package("1.0.0");
    let mut extra = bytes.clone();
    extra.extend_from_slice(b"x");
    assert_eq!(unpack_err(&extra), UnpackError::TrailingBytes);
    let commented = zip_with(&[(MANIFEST_NAME, manifest("org.example.test", "1.0.0", "1.0").as_bytes()), ("run.wasm", b"wasm")], "hello");
    assert_eq!(unpack_err(&commented), UnpackError::TrailingBytes);
    let mut junk = b"junk".to_vec();
    junk.extend_from_slice(&bytes);
    assert_eq!(unpack_err(&junk), UnpackError::NotAnArchive);
    for n in [0, 3, 21, bytes.len() / 2, bytes.len() - 1] {
        assert!(check(&bytes[..n], Caps::default()).is_err(), "cut at {n}");
    }
}

#[test]
fn a_forged_entry_count_is_refused_before_anything_is_allocated() {
    let bytes = package("1.0.0");
    let end = bytes.len() - 22;
    let forge = |count: u16| {
        let mut b = bytes.clone();
        b[end + 8..end + 10].copy_from_slice(&count.to_le_bytes());
        b[end + 10..end + 12].copy_from_slice(&count.to_le_bytes());
        b
    };
    assert_eq!(unpack_err(&forge(u16::MAX)), UnpackError::TooManyEntries);
    assert_eq!(unpack_err(&forge(500)), UnpackError::NotAnArchive);
    let names: Vec<String> = (0..MAX_ENTRIES).map(|i| format!("f{i}")).collect();
    let text = manifest("org.example.test", "1.0.0", "1.0");
    let mut entries: Vec<(&str, &[u8])> = vec![(MANIFEST_NAME, text.as_bytes()), ("run.wasm", b"wasm")];
    entries.extend(names.iter().map(|n| (n.as_str(), b"" as &[u8])));
    assert_eq!(unpack_err(&zip_of(&entries)), UnpackError::TooManyEntries);
}

#[test]
fn names_that_collide_by_case_or_are_device_names_are_refused() {
    let case = |extra: &[(&str, &[u8])]| unpack_err(&package_with("org.example.test", "1.0.0", "1.0", extra));
    assert_eq!(case(&[("RUN.wasm", b"x")]), UnpackError::BadName(PathError::CaseCollision));
    assert_eq!(case(&[("Lib/a.js", b"x"), ("lib/b.js", b"x")]), UnpackError::BadName(PathError::CaseCollision));
    assert_eq!(case(&[("Lib/", b""), ("lib/b.js", b"x")]), UnpackError::BadName(PathError::CaseCollision));
    assert_eq!(case(&[("Run.wasm/", b"")]), UnpackError::BadName(PathError::CaseCollision));
    for name in ["CON", "nul.txt", "lib/com1.js", "aux", "LPT9.png", "prn/"] {
        assert_eq!(case(&[(name, b"x")]), UnpackError::BadName(PathError::ReservedName), "{name}");
    }
    for name in ["console.png", "com10.txt", "LICENSE", "lib/", "lib/a.js"] {
        assert!(check(&package_with("org.example.test", "1.0.0", "1.0", &[(name, b"x")]), Caps::default()).is_ok(), "{name}");
    }
}

#[test]
fn a_reviewed_package_is_plain_data_keyed_by_its_sha256() {
    fn sendable<T: Send + Sync + 'static>() {}
    sendable::<Reviewed>();
    let bytes = package("1.0.0");
    let sha = digest(&bytes);
    let reviewed = Reviewed::new(bytes, Tier::Community, catalogue()).unwrap();
    assert_eq!(reviewed.sha256, sha);
    assert_eq!(reviewed.manifest.id.as_str(), "org.example.test");
    assert_eq!(reviewed.origin, catalogue());
    assert!(reviewed.check_sha256(&sha).is_ok());
    assert!(reviewed.check_sha256(&sha.to_ascii_uppercase()).is_ok());
    assert_eq!(reviewed.check_sha256("abc").unwrap_err().to_string(), "the approved SHA-256 is not 64 hex digits");
    let other = digest(b"other");
    assert_eq!(
        reviewed.check_sha256(&other).unwrap_err().to_string(),
        format!("the package has SHA-256 {sha}, not the approved {other}: review it again")
    );
}

#[test]
fn reviewing_refuses_what_installing_would() {
    assert_eq!(Reviewed::new(b"not a package".to_vec(), Tier::Community, catalogue()).unwrap_err().to_string(), "this is not a package file");
    let first_party = package_with("org.storytold.tone", "1.0.0", "1.0", &[]);
    assert!(Reviewed::new(first_party, Tier::Community, catalogue()).is_err());
    let bytes = package("1.0.0");
    assert_eq!(
        Reviewed::new(bytes, Tier::Local, Origin::Local { sha256: digest(b"else") }).unwrap_err().to_string(),
        "local origin digest does not match"
    );
}

#[test]
fn bytes_changed_after_approval_are_refused() {
    let t = tempfile::tempdir().unwrap();
    let store = Store::at(t.path().join("store"));
    let reviewed = Reviewed::new(package("1.0.0"), Tier::Community, catalogue()).unwrap();
    let approved = reviewed.sha256.clone();

    let mut tampered = reviewed.clone();
    tampered.bytes = package("1.0.1");
    let e = store.install_reviewed(tampered.clone(), &approved).unwrap_err().to_string();
    assert!(e.ends_with("review it again"), "{e}");

    let new_sha = digest(&tampered.bytes);
    assert!(store.install_reviewed(tampered, &new_sha).is_err(), "the reviewed sha256 must match too");
    assert!(store.install_reviewed(reviewed.clone(), &digest(b"other")).is_err());
    assert!(!store.root().exists(), "nothing written");

    let installed = store.install_reviewed(reviewed, &approved).unwrap();
    assert_eq!(installed.sha256, approved);
    assert_eq!(store.state().unwrap().packages[&id()].releases[&Version::new(1, 0, 0)].sha256, approved);
}

#[test]
fn folders_and_release_names_are_hashes() {
    let t = tempfile::tempdir().unwrap();
    let store = Store::at(t.path());
    assert_eq!(folder_name(&id()).len(), 32);
    assert!(folder_name(&id()).bytes().all(|b| b.is_ascii_hexdigit()));
    assert_ne!(folder_name(&id()), folder_name(&ExtensionId::new("org.example.other").unwrap()));
    let installed = store.install_bytes(&package("1.0.0"), Tier::Community, catalogue()).unwrap();
    assert_eq!(installed.dir, t.path().join(RELEASES_DIR).join(folder_name(&id())).join(&installed.sha256));
    assert_eq!(store_root_entries(&store, RELEASES_DIR), [folder_name(&id())]);
    assert!(!installed.dir.to_string_lossy().contains("org.example"));
    assert!(!installed.dir.to_string_lossy().contains("1.0.0"));
}

#[test]
fn an_update_keeps_the_old_release_and_a_failed_first_install_leaves_no_folder() {
    let t = tempfile::tempdir().unwrap();
    let store = Store::at(t.path().join("store"));
    assert!(store.install_bytes(&package_with("org.example.test", "1.0.0", "1.0", &[("CON", b"")]), Tier::Community, catalogue()).is_err());
    assert!(!store.root().exists(), "a bad package writes nothing");

    let other = ExtensionId::new("org.example.withdrawn").unwrap();
    store
        .apply_revocations(vec![Revocation {
            id: Some(other.clone()),
            versions: None,
            sha256: None,
            vendor: None,
            severity: Severity::BlockNew,
            reason: "withdrawn".into(),
            date: "2026-11-19".into(),
        }])
        .unwrap();
    let e = store.install_bytes(&package_with("org.example.withdrawn", "1.0.0", "1.0", &[]), Tier::Community, catalogue()).unwrap_err();
    assert_eq!(e.to_string(), "this release has been withdrawn");
    assert!(store_root_entries(&store, RELEASES_DIR).is_empty());
    assert!(store_root_entries(&store, "staging").is_empty());

    let v1 = store.install_bytes(&package("1.0.0"), Tier::Community, catalogue()).unwrap();
    let v2 = store.install_bytes(&package("1.1.0"), Tier::Community, catalogue()).unwrap();
    assert_ne!(v1.dir, v2.dir);
    assert_eq!(std::fs::read(v1.dir.join("run.wasm")).unwrap(), b"wasm");
    assert_eq!(store.state().unwrap().packages[&id()].releases.len(), 2);
    let e = store.install_bytes(&package_with("org.example.test", "1.1.0", "1.0", &[("more", b"x")]), Tier::Community, catalogue()).unwrap_err();
    assert_eq!(e.to_string(), "this version already has different bytes");
    assert!(v2.dir.join("run.wasm").is_file());
}

#[test]
fn list_for_reports_runs_does_not_run_and_damaged() {
    let t = tempfile::tempdir().unwrap();
    let store = Store::at(t.path());
    let app = photocraft();
    assert_eq!(store.list_for(&app, &provides(2)).unwrap(), []);
    let installed = store.install_bytes(&package_with("org.example.test", "1.0.0", "1.2", &[]), Tier::Community, catalogue()).unwrap();
    let listed = |state| vec![Listed { id: id(), version: Version::new(1, 0, 0), sha256: installed.sha256.clone(), state }];

    assert_eq!(store.list_for(&app, &provides(2)).unwrap(), listed(Runnable::Runs));
    assert_eq!(
        store.list_for(&app, &provides(0)).unwrap(),
        listed(Runnable::DoesNotRun("needs app.session 1.2, this app has 1.0 — update the app".into())),
        "after a downgrade it stays installed but does not run"
    );
    assert!(store.state().unwrap().packages.contains_key(&id()));
    let effectcraft = AppId::new("effectcraft").unwrap();
    assert_eq!(store.list_for(&effectcraft, &provides(2)).unwrap()[0].state, Runnable::DoesNotRun("this plugin does not support effectcraft".into()));

    std::fs::remove_file(installed.dir.join("run.wasm")).unwrap();
    assert_eq!(store.list_for(&app, &provides(2)).unwrap(), listed(Runnable::Damaged("release 1.0.0 is missing run.wasm; reinstall it".into())));
    std::fs::write(installed.dir.join(MANIFEST_NAME), manifest("org.example.other", "1.0.0", "1.2")).unwrap();
    assert_eq!(store.list_for(&app, &provides(2)).unwrap(), listed(Runnable::Damaged("release 1.0.0 holds a different plugin; reinstall it".into())));
    std::fs::write(installed.dir.join(MANIFEST_NAME), b"{").unwrap();
    assert!(
        matches!(&store.list_for(&app, &provides(2)).unwrap()[0].state, Runnable::Damaged(why) if why.starts_with("release 1.0.0 cannot be read: "))
    );
    std::fs::remove_dir_all(&installed.dir).unwrap();
    assert_eq!(
        store.list_for(&app, &provides(2)).unwrap(),
        listed(Runnable::Damaged("release 1.0.0 is missing from the store; reinstall it".into()))
    );
}

#[test]
fn reinstalling_the_same_bytes_repairs_a_damaged_release() {
    let t = tempfile::tempdir().unwrap();
    let store = Store::at(t.path());
    let app = photocraft();
    let bytes = package_with("org.example.test", "1.0.0", "1.2", &[]);
    let installed = store.install_bytes(&bytes, Tier::Community, catalogue()).unwrap();
    std::fs::remove_dir_all(&installed.dir).unwrap();

    let again = store.install_bytes(&bytes, Tier::Community, catalogue()).unwrap();

    assert_eq!(again.dir, installed.dir);
    assert!(again.dir.join("run.wasm").is_file());
    assert_eq!(
        store.list_for(&app, &provides(2)).unwrap(),
        vec![Listed { id: id(), version: Version::new(1, 0, 0), sha256: installed.sha256.clone(), state: Runnable::Runs }]
    );
    std::fs::remove_file(again.dir.join("run.wasm")).unwrap();
    store.install_bytes(&bytes, Tier::Community, catalogue()).unwrap();
    assert_eq!(store.list_for(&app, &provides(2)).unwrap()[0].state, Runnable::Runs);
}

#[test]
fn list_for_follows_the_active_release_and_the_kill_list() {
    let t = tempfile::tempdir().unwrap();
    let store = Store::at(t.path());
    let app = photocraft();
    let v1 = store.install_bytes(&package("1.0.0"), Tier::Community, catalogue()).unwrap();
    store.install_bytes(&package("1.1.0"), Tier::Community, catalogue()).unwrap();
    assert_eq!(store.list_for(&app, &provides(0)).unwrap()[0].version, Version::new(1, 1, 0));
    store.set_active(&app, &id(), v1.version).unwrap();
    assert_eq!(store.list_for(&app, &provides(0)).unwrap()[0].version, Version::new(1, 0, 0));
    store
        .apply_revocations(vec![Revocation {
            id: Some(id()),
            versions: None,
            sha256: Some(v1.sha256.clone()),
            vendor: None,
            severity: Severity::Disable,
            reason: "withdrawn".into(),
            date: "2026-11-19".into(),
        }])
        .unwrap();
    assert_eq!(store.list_for(&app, &provides(0)).unwrap()[0].state, Runnable::DoesNotRun("this release has been withdrawn".into()));
}

#[test]
fn the_store_lock_serialises_writers() {
    let t = tempfile::tempdir().unwrap();
    let writers: Vec<_> = (1..=8u64)
        .map(|at| {
            let store = Store::at(t.path());
            std::thread::spawn(move || store.record_catalogue(0, at).unwrap())
        })
        .collect();
    writers.into_iter().for_each(|w| w.join().unwrap());
    assert_eq!(Store::at(t.path()).state().unwrap().generation, 8);
}
