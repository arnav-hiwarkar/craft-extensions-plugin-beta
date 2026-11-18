use craft_ext_store::fetch::{Fetch, Location, MAX_REDIRECTS, Reply, check_url, fetch, read_local_file};
use craft_ext_store::store::Result;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const CATALOGUE: &str = "https://raw.githubusercontent.com/arnav-hiwarkar/craft-plugins/main/dist/index.json";
const ASSET: &str = "https://github.com/example/tools/releases/download/v1.0.0/tools.craftplugin";
const API: &str = "https://api.github.com/repos/example/tools/releases/latest";

#[derive(Default)]
struct Fake {
    hops: HashMap<String, Reply>,
    asked: Vec<(String, Option<String>)>,
    local: Vec<PathBuf>,
    root: Option<PathBuf>,
}

impl Fake {
    fn with(hops: &[(&str, Reply)]) -> Fake {
        Fake { hops: hops.iter().map(|(u, r)| (u.to_string(), r.clone())).collect(), ..Fake::default() }
    }
}

impl Fetch for Fake {
    fn get(&mut self, url: &str, token: Option<&str>, _max: u64) -> Result<Reply> {
        self.asked.push((url.to_string(), token.map(str::to_string)));
        self.hops.get(url).cloned().ok_or_else(|| craft_ext_store::store::StoreError(format!("{url} not served")))
    }
    fn read_local(&mut self, path: &Path, max: u64) -> Result<Vec<u8>> {
        self.local.push(path.to_path_buf());
        if self.root.as_ref().is_some_and(|r| !path.starts_with(r)) {
            return Err(craft_ext_store::store::StoreError(format!("{} is outside the allowed folder", path.display())));
        }
        read_local_file(path, max)
    }
}

fn body(b: &[u8]) -> Reply {
    Reply::Body(b.to_vec())
}

fn to(url: &str) -> Reply {
    Reply::Redirect(url.to_string())
}

#[test]
fn url_rules() {
    assert_eq!(check_url(CATALOGUE).unwrap(), Location::Https(CATALOGUE.into()));
    assert_eq!(check_url(ASSET).unwrap(), Location::Https(ASSET.into()));
    assert!(check_url("https://release-assets.githubusercontent.com/x?X-Amz-Credential=a%2Fb&sig=1").is_ok());
    for bad in [
        "http://raw.githubusercontent.com/x",
        "https://example.com/index.json",
        "https://github.com.evil.example/x",
        "https://evil.example/github.com/x",
        "https://user@github.com/x",
        "https://user:pw@github.com/x",
        "https://github.com:8443/x",
        "https://github.com:/x",
        "https://GitHub.com/x",
        "HTTPS://github.com/x",
        "https://github.com./x",
        "ftp://github.com/x",
        "https://github.com/a b",
        "https://github.com/a\tb",
        "https://github.com/a\nb",
        "https://github.com/a\u{7f}b",
        "https://github.com/a\\b",
        "https://github.com\\@evil.example/x",
        "https://github.com/a/../b",
        "https://github.com/a/./b",
        "https://github.com/a/%2e%2e/b",
        "https://github.com/a/%2E%2E/b",
        "https://github.com/a%2fb",
        "https://github.com/a%2Fb",
        "https://github.com/a%5cb",
        "https://github.com/a#x",
        "https://gіthub.com/x",
        "",
        "github.com/x",
    ] {
        assert!(check_url(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn file_urls_stay_local() {
    assert_eq!(check_url("file:///home/dev/index.json").unwrap(), Location::File(PathBuf::from("/home/dev/index.json")));
    assert_eq!(check_url("file:///home/a%20b/x.json").unwrap(), Location::File(PathBuf::from("/home/a b/x.json")));
    assert_eq!(check_url("file:///home/my plugins/a.craftplugin").unwrap(), Location::File(PathBuf::from("/home/my plugins/a.craftplugin")));
    for bad in [
        "file://server/share/x",
        "file:////server/share/x",
        "file://localhost/x",
        "file:///a%2fb",
        "file:///a%2Fb",
        "file:///a%5cb",
        "file:///a%2e%2e/b",
        "file:///a\\b",
        "file:///a/../b",
        "file:///a/./b",
        "file:///a//b",
        "file:///a%zz",
        "file:///a%",
        "file:///a%00b",
        "file:///a\nb",
        "file:///a\tb",
        "file:///a?x",
        "file:///a#x",
        "file:",
        "file:///",
    ] {
        assert!(check_url(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn redirects_are_checked_hop_by_hop() {
    let end = "https://release-assets.githubusercontent.com/github-production-release-asset/1?sig=x";
    let mut fake = Fake::with(&[(ASSET, to(end)), (end, body(b"bundle"))]);
    assert_eq!(fetch(&mut fake, ASSET, 100, None).unwrap(), b"bundle");
    assert_eq!(fake.asked, [(ASSET.to_string(), None), (end.to_string(), None)]);

    let rel = "https://github.com/a/b/releases/download/v1/rel";
    let mut fake = Fake::with(&[
        (rel, to("/a/b/releases/download/v1/abs")),
        ("https://github.com/a/b/releases/download/v1/abs", to("//objects.githubusercontent.com/x/y")),
        ("https://objects.githubusercontent.com/x/y", to("z")),
        ("https://objects.githubusercontent.com/x/z", body(b"ok")),
    ]);
    assert_eq!(fetch(&mut fake, rel, 100, None).unwrap(), b"ok");
    assert_eq!(fake.asked.last().unwrap().0, "https://objects.githubusercontent.com/x/z");

    for location in [
        "https://evil.example/x",
        "http://objects.githubusercontent.com/x",
        "https://user@github.com/x",
        "https://github.com:444/x",
        "../../../../x",
        "/a/%2e%2e/x",
        "//evil.example/x",
        "https://api.github.com/repos/a/b",
        "",
    ] {
        let mut fake = Fake::with(&[(ASSET, to(location))]);
        assert!(fetch(&mut fake, ASSET, 100, None).is_err(), "{location:?}");
        assert_eq!(fake.asked.len(), 1, "{location:?} was followed");
    }

    let mut fake = Fake::with(&[(ASSET, to(ASSET))]);
    let e = fetch(&mut fake, ASSET, 100, None).unwrap_err();
    assert!(e.0.contains("redirected more than 10 times"), "{e}");
    assert_eq!(fake.asked.len(), MAX_REDIRECTS + 1);

    let mut fake = Fake::default();
    assert!(fetch(&mut fake, "https://example.com/x", 100, None).is_err());
    assert!(fake.asked.is_empty(), "the start is checked before anything is asked");
}

#[test]
fn a_redirect_to_a_local_file_is_refused() {
    let t = tempfile::tempdir().unwrap();
    let secret = t.path().join("secret");
    std::fs::write(&secret, b"secret").unwrap();
    for location in [format!("file://{}", secret.display()), "file:///etc/passwd".to_string(), "FILE:///etc/passwd".to_string()] {
        let mut fake = Fake::with(&[(CATALOGUE, to(&location))]);
        let e = fetch(&mut fake, CATALOGUE, 100, None).unwrap_err();
        assert!(fake.local.is_empty(), "{location}: {e}");
        assert_eq!(fake.asked.len(), 1, "{location}");
    }
}

#[test]
fn a_token_goes_only_to_the_api_and_never_across_a_redirect() {
    let moved = "https://api.github.com/repositories/42/releases/latest";
    let mut fake = Fake::with(&[(API, to(moved)), (moved, body(b"{}"))]);
    assert_eq!(fetch(&mut fake, API, 100, Some("t0k")).unwrap(), b"{}");
    assert_eq!(fake.asked, [(API.to_string(), Some("t0k".to_string())), (moved.to_string(), None)]);

    let mut fake = Fake::with(&[(ASSET, body(b"x")), (CATALOGUE, body(b"y"))]);
    fetch(&mut fake, ASSET, 100, Some("t0k")).unwrap();
    fetch(&mut fake, CATALOGUE, 100, Some("t0k")).unwrap();
    assert_eq!(fake.asked, [(ASSET.to_string(), None), (CATALOGUE.to_string(), None)]);

    let mut fake = Fake::with(&[(API, to("https://objects.githubusercontent.com/x"))]);
    assert!(fetch(&mut fake, API, 100, Some("t0k")).is_err());
    assert_eq!(fake.asked.len(), 1);
}

#[test]
fn bodies_are_bounded() {
    let mut fake = Fake::with(&[(ASSET, body(b"12345"))]);
    assert_eq!(fetch(&mut fake, ASSET, 5, None).unwrap(), b"12345");
    assert!(fetch(&mut fake, ASSET, 4, None).is_err());
}

#[test]
fn local_catalogues_are_read_through_the_hook_and_bounded() {
    let inside = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let index = inside.path().join("index.json");
    std::fs::write(&index, b"{\"x\":1}").unwrap();
    std::fs::write(outside.path().join("index.json"), b"{}").unwrap();
    let url = |p: &Path| format!("file://{}", p.display());

    let mut fake = Fake { root: Some(inside.path().to_path_buf()), ..Fake::default() };
    assert_eq!(fetch(&mut fake, &url(&index), 100, None).unwrap(), b"{\"x\":1}");
    let e = fetch(&mut fake, &url(&outside.path().join("index.json")), 100, None).unwrap_err();
    assert!(e.0.contains("outside the allowed folder"), "{e}");
    assert_eq!(fake.local, [index.clone(), outside.path().join("index.json")]);
    assert!(fake.asked.is_empty());

    let e = fetch(&mut fake, &url(&index), 6, None).unwrap_err();
    assert!(e.0.contains("too large"), "{e}");
}

#[cfg(unix)]
#[test]
fn an_oversized_local_catalogue_is_refused_by_a_bounded_read() {
    let e = read_local_file(Path::new("/dev/zero"), 1024).unwrap_err();
    assert!(e.0.contains("too large"), "{e}");
    let mut fake = Fake::default();
    assert!(fetch(&mut fake, "file:///dev/zero", 1 << 20, None).unwrap_err().0.contains("too large"));
}
