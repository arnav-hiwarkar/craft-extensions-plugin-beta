use super::{build, sign};
use crate::{Result, author::date};
use craft_ext_core::catalogue::Index;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

pub(super) const MIN_DAYS_AHEAD: u64 = 25;
const DAY: u64 = 86400;

pub(super) fn verify(dist: &Path, keys: &[&str], after_serial: Option<u64>, now: u64) -> Result<Index> {
    let body = read(&dist.join("index.json"))?;
    let signature = String::from_utf8(read(&dist.join("index.json.sig"))?).map_err(|_| "index.json.sig is not text")?;
    if !craft_ext_store::catalogue::verify_index(&body, &signature, keys) {
        return Err("index.json.sig does not match index.json under a trusted key".into());
    }
    let index = Index::parse(&body, now, 0).map_err(|e| e.to_string())?;
    if let Some(previous) = after_serial
        && index.serial <= previous
    {
        return Err(format!("serial {} is not above {previous}", index.serial).into());
    }
    if index.expires < now.saturating_add(MIN_DAYS_AHEAD * DAY) {
        return Err(format!("expires {} ({}), less than {MIN_DAYS_AHEAD} days ahead", date(index.expires), days_ahead(&index, now)).into());
    }
    Ok(index)
}

pub(super) fn describe(index: &Index, now: u64) -> String {
    format!("verified serial {}, issued {}, expires {} ({})", index.serial, date(index.issued), date(index.expires), days_ahead(index, now))
}

fn days_ahead(index: &Index, now: u64) -> String {
    format!("{:.1} days", (index.expires as f64 - now as f64) / DAY as f64)
}

pub(super) fn resign(repo: &Path, key: &Path, offline: bool, keys: &[&str]) -> Result<Index> {
    let dist = repo.join("dist");
    let previous = Index::parse_cached(&read(&dist.join("index.json"))?)?.serial;
    let snapshot = Snapshot::take(&dist)?;
    let outcome = build(repo, offline).and_then(|_| sign(repo, key)).and_then(|_| verify(&dist, keys, Some(previous), craft_ext_store::store::now()));
    if let Err(failure) = &outcome {
        snapshot.restore(&dist).map_err(|restore| format!("{failure}; restoring dist also failed: {restore}"))?;
    }
    outcome.map_err(|failure| format!("{failure}; dist restored to its previous bytes").into())
}

fn read(path: &Path) -> Result<Vec<u8>> {
    fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()).into())
}

struct Snapshot(BTreeMap<PathBuf, Vec<u8>>);

impl Snapshot {
    fn take(dist: &Path) -> Result<Self> {
        let mut files = BTreeMap::new();
        let mut pending = vec![dist.to_path_buf()];
        while let Some(dir) = pending.pop() {
            for entry in fs::read_dir(&dir)? {
                let path = entry?.path();
                if path.is_dir() {
                    pending.push(path);
                } else {
                    files.insert(path.strip_prefix(dist)?.to_path_buf(), fs::read(&path)?);
                }
            }
        }
        Ok(Self(files))
    }

    fn restore(&self, dist: &Path) -> Result<()> {
        fs::remove_dir_all(dist)?;
        for (relative, bytes) in &self.0 {
            let path = dist.join(relative);
            fs::create_dir_all(path.parent().ok_or("snapshot path has no folder")?)?;
            fs::write(path, bytes)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_ext_core::catalogue::SCHEMA;
    use ed25519_dalek::{Signer, SigningKey};

    fn throwaway_key() -> SigningKey {
        let mut seed = [0; 32];
        getrandom::fill(&mut seed).unwrap();
        SigningKey::from_bytes(&seed)
    }

    fn public(key: &SigningKey) -> String {
        hex::encode(key.verifying_key().as_bytes())
    }

    fn signed_dist(key: &SigningKey, serial: u64, expires_in_days: u64, now: u64) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let index = Index {
            schema: SCHEMA,
            serial,
            issued: now,
            expires: now + expires_in_days * DAY,
            vendors: vec![],
            packages: vec![],
            revocations: vec![],
            schema_minor: 0,
            featured: vec![],
        };
        let body = serde_json::to_vec_pretty(&index).unwrap();
        fs::write(dir.path().join("index.json"), &body).unwrap();
        fs::write(dir.path().join("index.json.sig"), hex::encode(key.sign(&body).to_bytes())).unwrap();
        dir
    }

    const NOW: u64 = 1_795_844_099;

    #[test]
    fn catalogue_verify_accepts_a_good_index() {
        let key = throwaway_key();
        let dist = signed_dist(&key, 3, 30, NOW);
        let index = verify(dist.path(), &[&public(&key)], Some(2), NOW).unwrap();
        assert_eq!(index.serial, 3);
        assert_eq!(describe(&index, NOW), "verified serial 3, issued 2026-11-28, expires 2026-12-28 (30.0 days)");
        assert_eq!(verify(dist.path(), &[&public(&key)], None, NOW).unwrap().serial, 3);
    }

    #[test]
    fn catalogue_verify_refuses_a_tampered_body() {
        let key = throwaway_key();
        let dist = signed_dist(&key, 3, 30, NOW);
        let path = dist.path().join("index.json");
        let tampered = String::from_utf8(fs::read(&path).unwrap()).unwrap().replace("\"serial\": 3", "\"serial\": 4");
        fs::write(&path, tampered).unwrap();
        let error = verify(dist.path(), &[&public(&key)], None, NOW).unwrap_err().to_string();
        assert_eq!(error, "index.json.sig does not match index.json under a trusted key");
    }

    #[test]
    fn catalogue_verify_refuses_an_untrusted_key() {
        let dist = signed_dist(&throwaway_key(), 3, 30, NOW);
        let error = verify(dist.path(), &[&public(&throwaway_key())], None, NOW).unwrap_err().to_string();
        assert_eq!(error, "index.json.sig does not match index.json under a trusted key");
        assert!(verify(dist.path(), craft_ext_core::catalogue::TRUSTED_KEYS, None, NOW).is_err());
    }

    #[test]
    fn catalogue_verify_refuses_a_serial_that_does_not_increase() {
        let key = throwaway_key();
        let dist = signed_dist(&key, 3, 30, NOW);
        assert_eq!(verify(dist.path(), &[&public(&key)], Some(3), NOW).unwrap_err().to_string(), "serial 3 is not above 3");
        assert_eq!(verify(dist.path(), &[&public(&key)], Some(7), NOW).unwrap_err().to_string(), "serial 3 is not above 7");
    }

    #[test]
    fn catalogue_verify_refuses_an_index_near_expiry() {
        let key = throwaway_key();
        let dist = signed_dist(&key, 3, 24, NOW);
        let error = verify(dist.path(), &[&public(&key)], None, NOW).unwrap_err().to_string();
        assert_eq!(error, "expires 2026-12-22 (24.0 days), less than 25 days ahead");
        let edge = signed_dist(&key, 3, MIN_DAYS_AHEAD, NOW);
        assert!(verify(edge.path(), &[&public(&key)], None, NOW).is_ok());
    }

    #[test]
    fn catalogue_verify_refuses_missing_files() {
        let key = throwaway_key();
        let dist = signed_dist(&key, 3, 30, NOW);
        fs::remove_file(dist.path().join("index.json.sig")).unwrap();
        assert!(verify(dist.path(), &[&public(&key)], None, NOW).unwrap_err().to_string().starts_with("cannot read "));
    }

    fn signed_repository(key: &SigningKey) -> (tempfile::TempDir, PathBuf) {
        let repo = super::super::listing_tests::repository("");
        let keyfile = repo.path().join("throwaway.key");
        fs::write(&keyfile, hex::encode(key.to_bytes())).unwrap();
        build(repo.path(), true).unwrap();
        sign(repo.path(), &keyfile).unwrap();
        (repo, keyfile)
    }

    fn dist_bytes(repo: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        Snapshot::take(&repo.join("dist")).unwrap().0
    }

    #[test]
    fn catalogue_resign_publishes_the_next_verified_serial() {
        let key = throwaway_key();
        let (repo, keyfile) = signed_repository(&key);
        let index = resign(repo.path(), &keyfile, true, &[&public(&key)]).unwrap();
        assert_eq!(index.serial, 2);
        let reread = verify(&repo.path().join("dist"), &[&public(&key)], Some(1), craft_ext_store::store::now()).unwrap();
        assert_eq!(reread.serial, 2);
    }

    #[test]
    fn catalogue_resign_restores_dist_when_verification_fails() {
        let key = throwaway_key();
        let (repo, keyfile) = signed_repository(&key);
        fs::write(repo.path().join("dist/stale.json"), b"kept").unwrap();
        let before = dist_bytes(repo.path());
        let error = resign(repo.path(), &keyfile, true, &[&public(&throwaway_key())]).unwrap_err().to_string();
        assert_eq!(error, "index.json.sig does not match index.json under a trusted key; dist restored to its previous bytes");
        assert_eq!(dist_bytes(repo.path()), before);
    }

    #[test]
    fn catalogue_resign_restores_dist_when_the_key_is_unreadable() {
        let key = throwaway_key();
        let (repo, _) = signed_repository(&key);
        let before = dist_bytes(repo.path());
        assert!(resign(repo.path(), &repo.path().join("missing.key"), true, &[&public(&key)]).is_err());
        assert_eq!(dist_bytes(repo.path()), before);
    }
}
