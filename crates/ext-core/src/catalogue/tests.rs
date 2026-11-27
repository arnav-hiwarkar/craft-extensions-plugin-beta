use super::*;
use crate::signature::{SecretKey, SignatureError, SignedIndexError, open_index};
use serde_json::{Value, json};

const NOW: u64 = 1_800_000_000;
const HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn glow() -> ExtensionId {
    ExtensionId::new("io.github.alice.glow").unwrap()
}

fn row(id: &str, name: &str, vendor: &str) -> Value {
    json!({
        "id": id, "name": name, "summary": "Soft glow", "vendor": vendor, "repo": "https://github.com/alice/glow",
        "stars": 3, "tags": ["light"], "kinds": ["effect"], "apps": ["effectcraft"], "native": false,
        "license": "MIT", "latest": "1.2.0", "updated": "2026-11-20", "file_sha256": HASH, "file_size": 100
    })
}

fn index(serial: u64) -> Value {
    json!({
        "schema": 1, "serial": serial, "issued": NOW - 60, "expires": NOW + 3600,
        "vendors": [{"login": "alice", "github_id": 42, "name": "Alice", "tier": "verified"}],
        "packages": [row("io.github.alice.glow", "Glow", "alice"), row("io.github.bob.grain", "Grain", "bob")],
        "revocations": [
            {"id": "io.github.alice.glow", "versions": "=1.0.0", "severity": "disable", "reason": "Crashes", "date": "2026-11-20"}
        ]
    })
}

fn bytes(v: &Value) -> Vec<u8> {
    serde_json::to_vec_pretty(v).unwrap()
}

#[test]
fn the_published_index_and_package_file_parse() {
    let i = Index::parse(include_bytes!("../../tests/fixtures/index.json"), 1_794_600_000, 0).unwrap();
    let row = &i.packages[0];
    assert_eq!(i.vendor(&row.vendor).unwrap().github_id, 127_113_054);
    assert_eq!(i.tier_of(&row.id), Tier::Official);
    let file = PackageFile::parse(include_bytes!("../../tests/fixtures/io.github.arnav-hiwarkar.film-looks.json"), &row.id).unwrap();
    assert_eq!(file.releases.len(), 2);
    assert_eq!(file.releases[0].api_level(), 1, "releases without `api` are level 1");
    assert!(file.releases[0].apps.is_empty() && file.releases[0].manifest.is_some());
    let other = ExtensionId::new("io.github.someone.else").unwrap();
    assert_eq!(
        PackageFile::parse(include_bytes!("../../tests/fixtures/io.github.arnav-hiwarkar.film-looks.json"), &other),
        Err(CatalogueError::WrongPackage)
    );
}

#[test]
fn a_signed_index_is_refused_when_tampered_replayed_expired_or_from_the_future() {
    let key = SecretKey::from_seed([3; 32]);
    let keys = [key.public()];
    let data = bytes(&index(7));
    let sig = key.sign(&data);
    assert_eq!(open_index(&data, sig.as_bytes(), &keys, NOW, 7).unwrap().serial, 7);
    for at in [0, data.len() / 2, data.len() - 1] {
        let mut tampered = data.clone();
        tampered[at] ^= 1;
        assert_eq!(open_index(&tampered, sig.as_bytes(), &keys, NOW, 0), Err(SignedIndexError::Signature(SignatureError::Mismatch)), "byte {at}");
    }
    assert_eq!(open_index(&data, sig.as_bytes(), &keys, NOW, 8), Err(SignedIndexError::Index(CatalogueError::Rollback { serial: 7, accepted: 8 })));
    assert_eq!(open_index(&data, sig.as_bytes(), &keys, NOW + 3600, 0), Err(SignedIndexError::Index(CatalogueError::Expired)));
    assert_eq!(open_index(&data, sig.as_bytes(), &keys, NOW - 61 - CLOCK_SKEW, 0), Err(SignedIndexError::Index(CatalogueError::FromTheFuture)));
    assert!(open_index(&data, sig.as_bytes(), &keys, NOW - 61, 0).is_ok(), "a clock a little behind the catalogue is allowed");
    let stranger = SecretKey::from_seed([4; 32]).sign(&data);
    assert_eq!(open_index(&data, stranger.as_bytes(), &keys, NOW, 0), Err(SignedIndexError::Signature(SignatureError::Mismatch)));
}

#[test]
fn schema_size_and_digests_are_checked() {
    assert_eq!(Index::parse_cached(&vec![b' '; MAX_INDEX_BYTES + 1]), Err(CatalogueError::TooLarge));
    let mut v = index(1);
    v["schema"] = json!(2);
    assert_eq!(Index::parse_cached(&bytes(&v)), Err(CatalogueError::Newer(2)));
    let mut v = index(1);
    v["packages"][0]["file_sha256"] = json!("ABC");
    assert!(matches!(Index::parse_cached(&bytes(&v)), Err(CatalogueError::NotReadable(_))));
}

#[test]
fn the_strongest_matching_revocation_wins_and_an_untargeted_one_matches_nothing() {
    let mut v = index(1);
    v["revocations"].as_array_mut().unwrap().push(json!({"id": "io.github.alice.glow", "severity": "advisory", "reason": "Old", "date": "d"}));
    let i = Index::parse(&bytes(&v), NOW, 0).unwrap();
    assert_eq!(i.revocation(&glow(), Version::new(1, 0, 0), None).unwrap().severity, Severity::Disable);
    assert_eq!(i.revocation(&glow(), Version::new(1, 2, 0), None).unwrap().severity, Severity::Advisory);
    let digest = Revocation {
        id: None,
        versions: None,
        sha256: Some(HASH.into()),
        vendor: None,
        severity: Severity::BlockNew,
        reason: "x".into(),
        date: "d".into(),
    };
    assert!(digest.matches(&glow(), Version::new(9, 0, 0), Some(&HASH.to_uppercase()), None));
    assert!(!digest.matches(&glow(), Version::new(9, 0, 0), None, None), "an unknown digest never matches a digest entry");
    let empty = Revocation { sha256: None, ..digest };
    assert!(!empty.matches(&glow(), Version::new(1, 0, 0), Some(HASH), None));
}

#[test]
fn search_ranks_name_matches_first_and_hides_disabled_packages() {
    let mut v = index(1);
    v["revocations"] = json!([{"id": "io.github.bob.grain", "severity": "disable", "reason": "Bad", "date": "d"}]);
    let i = Index::parse(&bytes(&v), NOW, 0).unwrap();
    let ids = |q: &Query<'_>| search(&i, q).iter().map(|p| p.id.to_string()).collect::<Vec<_>>();
    assert_eq!(ids(&Query { text: "", ..Query::default() }), ["io.github.alice.glow"]);
    assert_eq!(ids(&Query { text: "gl", ..Query::default() }), ["io.github.alice.glow"]);
    assert!(ids(&Query { text: "zzz", ..Query::default() }).is_empty());
    let photo = AppId::new("photocraft").unwrap();
    assert!(ids(&Query { app: Some(&photo), ..Query::default() }).is_empty());
}

#[test]
fn releases_resolve_by_app_range_and_revocation() {
    let release = |v: &str, apps: Value| -> Release {
        serde_json::from_value(json!({"version": v, "tag": format!("v{v}"), "commit": "0", "published": "d",
            "assets": [{"url": "https://github.com/alice/glow/releases/download/v1/glow.craftplugin", "sha256": HASH, "size": 1}],
            "api": 2, "apps": apps}))
        .unwrap()
    };
    let file = PackageFile {
        schema: 1,
        id: glow(),
        vendor: "alice".into(),
        releases: vec![release("1.0.0", json!({})), release("2.0.0", json!({"effectcraft": ">=0.9"}))],
    };
    let ec = AppId::new("effectcraft").unwrap();
    assert_eq!(file.newest_for(&ec, Version::new(0, 9, 1), |_| None).unwrap().version, Version::new(2, 0, 0));
    assert_eq!(file.newest_for(&ec, Version::new(0, 8, 0), |_| None).unwrap().version, Version::new(1, 0, 0));
    let blocked = |r: &Release| (r.version.major == 2).then_some(Severity::BlockNew);
    assert_eq!(file.newest_for(&ec, Version::new(0, 9, 1), blocked).unwrap().version, Version::new(1, 0, 0));
}
