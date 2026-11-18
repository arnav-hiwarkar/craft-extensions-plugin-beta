#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use craft_ext_core::{tier::Tier, version::Version};
use craft_ext_store::{
    Reviewed, Store,
    fetch::{Fetch, Reply},
    github::{RepoRef, is_asset_url, parse_release, parse_repo_spec, parse_sha256sums, plan_download, review, valid_file_name, valid_tag},
    source::Source,
    state::Origin,
    store::{Result, StoreError, digest},
};
use serde_json::json;
use std::collections::HashMap;
use std::io::{Cursor, Write};

fn repo(spec: &str) -> RepoRef {
    parse_repo_spec(spec).unwrap()
}

#[test]
fn repository_specs() {
    assert_eq!(repo("example/palette-tools"), RepoRef { owner: "example".into(), name: "palette-tools".into(), tag: None });
    assert_eq!(repo(" example/palette-tools@v1.2.0 ").tag.as_deref(), Some("v1.2.0"));
    assert_eq!(repo("https://github.com/Example/palette-tools.git").slug(), "Example/palette-tools");
    assert_eq!(repo("HTTPS://github.com/example/tools/@1.0+build").tag.as_deref(), Some("1.0+build"));
    assert_eq!(repo("example/tools.git").name, "tools");
    for bad in [
        "",
        "example",
        "example/",
        "/tools",
        "a/b/c",
        "-a/b",
        "a b/c",
        "a/..",
        "a/.",
        "a/b@",
        "a/b@../x",
        "a/b@.hidden",
        "a/b@v1/2",
        "https://gitlab.com/a/b",
        "https://github.com/a/b/tree/main/x",
        "https://github.com/a/b?tab=1",
        "a/b\u{202e}",
        &"a/".repeat(300),
    ] {
        assert!(parse_repo_spec(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn api_urls() {
    assert_eq!(repo("a/b").releases_api_url(), "https://api.github.com/repos/a/b/releases/latest");
    assert_eq!(repo("a/b@v1.0+2").releases_api_url(), "https://api.github.com/repos/a/b/releases/tags/v1.0%2B2");
}

#[test]
fn names_and_links() {
    assert!(valid_tag("v1.2.0") && valid_tag("1.0+build") && !valid_tag(".x") && !valid_tag("a/b") && !valid_tag(&"1".repeat(65)));
    assert!(
        valid_file_name("x.craftplugin")
            && !valid_file_name("con.txt")
            && !valid_file_name("COM1")
            && !valid_file_name("a/b")
            && !valid_file_name("x.")
    );
    let r = repo("Example/Tools");
    assert!(is_asset_url("https://github.com/example/tools/releases/download/v1/x.craftplugin", &r, "v1", "x.craftplugin"));
    assert!(is_asset_url("https://github.com/Example/Tools/releases/download/v1%2B2/x.craftplugin", &r, "v1+2", "x.craftplugin"));
    for bad in [
        "https://github.com/other/tools/releases/download/v1/x.craftplugin",
        "https://github.com/example/tools/releases/download/v2/x.craftplugin",
        "https://github.com/example/tools/releases/download/v1/../../../evil/x.craftplugin",
        "https://github.com/example/tools/releases/download/v1/X.craftplugin",
        "http://github.com/example/tools/releases/download/v1/x.craftplugin",
        "https://evil.example/example/tools/releases/download/v1/x.craftplugin",
    ] {
        assert!(!is_asset_url(bad, &r, "v1", "x.craftplugin"), "{bad}");
    }
}

fn release_json(assets: serde_json::Value) -> String {
    json!({"tag_name": "v1.2.0", "name": "Palette tools 1.2", "draft": false, "prerelease": false, "assets": assets}).to_string()
}

fn asset(name: &str, digest: Option<&str>) -> serde_json::Value {
    let mut a =
        json!({"name": name, "size": 123, "browser_download_url": format!("https://github.com/example/tools/releases/download/v1.2.0/{name}")});
    if let Some(d) = digest {
        a["digest"] = json!(format!("sha256:{d}"));
    }
    a
}

#[test]
fn releases_keep_only_their_own_assets() {
    let mut forged = asset("evil.craftplugin", None);
    forged["browser_download_url"] = json!("https://github.com/attacker/x/releases/download/v1.2.0/evil.craftplugin");
    let json = release_json(json!([asset("tools.craftplugin", None), asset("SHA256SUMS", None), forged, asset("../x", None), {"name": 5}]));
    let r = parse_release(&json, &repo("example/tools")).unwrap();
    assert_eq!((r.tag.as_str(), r.name.as_str()), ("v1.2.0", "Palette tools 1.2"));
    let names: Vec<&str> = r.assets.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["tools.craftplugin", "SHA256SUMS"]);
    assert_eq!(r.package_asset().unwrap().size, 123);
    assert_eq!(r.sums_asset().unwrap().name, "SHA256SUMS");
}

#[test]
fn bad_answers_are_errors() {
    let r = repo("example/tools");
    let err = |json: &str, r: &RepoRef| parse_release(json, r).unwrap_err().to_string();
    assert_eq!(err(r#"{"message": "Not Found"}"#, &r), "example/tools has no such release (or is not a public repository)");
    assert_eq!(err(r#"{"message": "API rate limit exceeded"}"#, &r), "GitHub says: API rate limit exceeded");
    assert!(parse_release("[", &r).is_err());
    assert_eq!(err(r#"{"tag_name": "../x"}"#, &r), "GitHub's answer has no usable release tag");
    assert_eq!(err(r#"{"tag_name": "v1", "draft": true}"#, &r), "release v1 is a draft");
    assert_eq!(err(r#"{"tag_name": "v1"}"#, &r), "release v1 is a draft");
    assert_eq!(err(r#"{"tag_name": "v2", "draft": false}"#, &repo("example/tools@v1")), "GitHub answered with release v2, not v1");
    assert_eq!(err(&" ".repeat(5 << 20), &r), "GitHub's answer is larger than 4 MB");
    let none = parse_release(&release_json(json!([])), &r).unwrap();
    assert_eq!(none.package_asset().unwrap_err().to_string(), "release v1.2.0 has no .craftplugin file");
    let two = parse_release(&release_json(json!([asset("a.craftplugin", None), asset("b.craftplugin", None)])), &r).unwrap();
    assert_eq!(two.package_asset().unwrap_err().to_string(), "release v1.2.0 has several .craftplugin files");
}

#[test]
fn sha256sums_are_read_strictly() {
    let h1 = "a".repeat(64);
    let h2 = "B".repeat(64);
    let text = format!(
        "{h1}  tools.craftplugin\n{h2} *other.bin\nnot a line\n{h1}  ../escape\n{h1}  twice.bin\n{h2}  twice.bin\n{h1}  twice.bin\n{h1}  same.bin\n{h1}  same.bin\n"
    );
    let sums = parse_sha256sums(&text);
    assert_eq!(
        sums.into_iter().collect::<Vec<_>>(),
        [("other.bin".to_string(), "b".repeat(64)), ("same.bin".to_string(), h1.clone()), ("tools.craftplugin".to_string(), h1)]
    );
}

#[test]
fn a_download_needs_both_published_checksums_to_agree() {
    let r = repo("example/tools");
    let sha = "c".repeat(64);
    let sums = format!("{sha}  tools.craftplugin\n");
    let both =
        parse_release(&release_json(json!([asset("tools.craftplugin", Some(&sha.to_ascii_uppercase())), asset("SHA256SUMS", None)])), &r).unwrap();
    let plan = plan_download(&both, &sums).unwrap();
    assert_eq!(
        (plan.sha256.as_str(), plan.asset.as_str(), plan.tag.as_str(), plan.owner.as_str(), plan.name.as_str()),
        (sha.as_str(), "tools.craftplugin", "v1.2.0", "example", "tools")
    );
    assert_eq!(plan_download(&both, "nothing here").unwrap_err().to_string(), "release v1.2.0 lists no SHA-256 for tools.craftplugin in SHA256SUMS");
    let twice = format!("{sums}{}  tools.craftplugin\n", "d".repeat(64));
    assert_eq!(plan_download(&both, &twice).unwrap_err().to_string(), "release v1.2.0 lists no SHA-256 for tools.craftplugin in SHA256SUMS");
    let other = format!("{}  tools.craftplugin\n", "d".repeat(64));
    assert_eq!(
        plan_download(&both, &other).unwrap_err().to_string(),
        "SHA256SUMS lists a different SHA-256 for tools.craftplugin than GitHub computed"
    );
    let undigested = parse_release(&release_json(json!([asset("tools.craftplugin", None)])), &r).unwrap();
    assert_eq!(plan_download(&undigested, &sums).unwrap_err().to_string(), "GitHub reports no SHA-256 digest for tools.craftplugin");
    let mut huge = asset("tools.craftplugin", Some(&sha));
    huge["size"] = json!(1u64 << 40);
    let huge = parse_release(&release_json(json!([huge])), &r).unwrap();
    assert_eq!(plan_download(&huge, &sums).unwrap_err().to_string(), "tools.craftplugin is larger than 300 MB");
}

fn package(id: &str, version: &str, source: &str) -> Vec<u8> {
    let manifest = format!(
        r#"schema = 2
id = "{id}"
name = "Tools"
version = "{version}"
license = "MIT"
source = "{source}"
summary = "Palette tools"
apps = ["photocraft"]
[[contribution]]
id = "run"
kind = "command"
contract = "app.session@1.0"
label = "Run"
module = "run.wasm"
"#
    );
    let mut w = zip::ZipWriter::new(Cursor::new(vec![]));
    for (name, b) in [(craft_ext_core::manifest::MANIFEST_NAME, manifest.as_bytes()), ("run.wasm", b"wasm".as_slice())] {
        w.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        w.write_all(b).unwrap();
    }
    w.finish().unwrap().into_inner()
}

struct ReleaseServer(HashMap<String, Reply>);

impl ReleaseServer {
    fn new(owner: &str, tag: &str, served_tag: &str, bytes: &[u8]) -> ReleaseServer {
        let sha = digest(bytes);
        let base = format!("https://github.com/{owner}/tools/releases/download/{served_tag}");
        let api = json!({"tag_name": served_tag, "name": "Tools", "draft": false, "assets": [
            {"name": "tools.craftplugin", "size": bytes.len(), "digest": format!("sha256:{sha}"), "browser_download_url": format!("{base}/tools.craftplugin")},
            {"name": "SHA256SUMS", "size": 90, "browser_download_url": format!("{base}/SHA256SUMS")},
        ]});
        let cdn = "https://objects.githubusercontent.com/release/tools.craftplugin";
        ReleaseServer(HashMap::from([
            (format!("https://api.github.com/repos/{owner}/tools/releases/tags/{tag}"), Reply::Body(api.to_string().into_bytes())),
            (format!("{base}/SHA256SUMS"), Reply::Body(format!("{sha}  tools.craftplugin\n").into_bytes())),
            (format!("{base}/tools.craftplugin"), Reply::Redirect(cdn.into())),
            (cdn.into(), Reply::Body(bytes.to_vec())),
        ]))
    }
}

impl Fetch for ReleaseServer {
    fn get(&mut self, url: &str, _token: Option<&str>, _max: u64) -> Result<Reply> {
        self.0.get(url).cloned().ok_or_else(|| StoreError(format!("{url} not served")))
    }
}

#[test]
fn a_repository_release_is_reviewed_then_installed() {
    let bytes = package("io.github.example.tools", "1.2.0", "https://github.com/Example/tools");
    let review = review(&mut ReleaseServer::new("example", "v1.2.0", "v1.2.0", &bytes), &repo("example/tools@v1.2.0"), None).unwrap();
    assert_eq!(review.download.sha256, digest(&bytes));
    assert_eq!(review.reviewed.origin, Origin::Source(Source::Github { owner: "example".into(), name: "tools".into() }));
    assert_eq!(review.reviewed.tier, Tier::Local);
    assert!(review.notice().starts_with("This plugin is not in any catalogue"));
    let t = tempfile::tempdir().unwrap();
    let store = Store::at(t.path());
    let installed = store.install_reviewed(review.reviewed, &review.download.sha256).unwrap();
    assert_eq!((installed.id.as_str(), installed.version), ("io.github.example.tools", Version::new(1, 2, 0)));
    let state = store.state().unwrap();
    assert_eq!(state.packages[&installed.id].origin.vendor(), Some("example"));
}

#[test]
fn a_release_under_another_tag_is_refused() {
    let bytes = package("io.github.example.tools", "1.2.0", "https://github.com/example/tools");
    let e = review(&mut ReleaseServer::new("example", "v1.2.0", "v1.3.0", &bytes), &repo("example/tools@v1.2.0"), None).unwrap_err();
    assert_eq!(e.to_string(), "GitHub answered with release v1.3.0, not v1.2.0");
}

#[test]
fn a_package_naming_another_repository_is_refused() {
    let bytes = package("io.github.example.tools", "1.2.0", "https://github.com/someone/tools");
    let e = review(&mut ReleaseServer::new("example", "v1.2.0", "v1.2.0", &bytes), &repo("example/tools@v1.2.0"), None).unwrap_err();
    assert_eq!(e.to_string(), "the package says its source is https://github.com/someone/tools, not https://github.com/example/tools");
}

#[test]
fn another_publisher_may_not_replace_an_installed_id() {
    let t = tempfile::tempdir().unwrap();
    let store = Store::at(t.path());
    let first = package("io.github.example.tools", "1.2.0", "https://github.com/example/tools");
    let first = review(&mut ReleaseServer::new("example", "v1.2.0", "v1.2.0", &first), &repo("example/tools@v1.2.0"), None).unwrap();
    store.install_reviewed(first.reviewed, &first.download.sha256).unwrap();

    let squatter = package("io.github.example.tools", "1.3.0", "https://github.com/mallory/tools");
    let squatter = review(&mut ReleaseServer::new("mallory", "v1.3.0", "v1.3.0", &squatter), &repo("mallory/tools@v1.3.0"), None).unwrap();
    assert_eq!(
        store.install_reviewed(squatter.reviewed, &squatter.download.sha256).unwrap_err().to_string(),
        "this plugin id is already installed from github:example/tools; a package from github:mallory/tools may not replace it"
    );

    let update = package("io.github.example.tools", "1.3.0", "https://github.com/example/tools");
    let update = review(&mut ReleaseServer::new("example", "v1.3.0", "v1.3.0", &update), &repo("example/tools@v1.3.0"), None).unwrap();
    store.install_reviewed(update.reviewed, &update.download.sha256).unwrap();
    assert_eq!(store.state().unwrap().packages.values().next().unwrap().releases.len(), 2);

    let listed_elsewhere = package("io.github.example.tools", "1.4.0", "https://github.com/mallory/tools");
    let e = store
        .install_bytes(
            &listed_elsewhere,
            Tier::Community,
            Origin::Catalogue { vendor: "mallory".into(), repo: "https://github.com/mallory/tools".into() },
        )
        .unwrap_err();
    assert_eq!(
        e.to_string(),
        "this plugin id is already installed from github:example/tools; a package from github:mallory/tools may not replace it"
    );
    let e =
        store.install_bytes(&listed_elsewhere, Tier::Community, Origin::Catalogue { vendor: "mallory".into(), repo: "mallory".into() }).unwrap_err();
    assert_eq!(e.to_string(), "this plugin id is already installed from github:example/tools; a package from catalogue:mallory may not replace it");
    let same_repo = package("io.github.example.tools", "1.4.0", "https://github.com/example/tools");
    store
        .install_bytes(
            &same_repo,
            Tier::Community,
            Origin::Catalogue { vendor: "example".into(), repo: "https://github.com/Example/tools.git".into() },
        )
        .unwrap();
    let local = package("io.github.example.tools", "1.5.0", "https://github.com/mallory/tools");
    store.install_bytes(&local, Tier::Local, Origin::Local { sha256: digest(&local) }).unwrap();
    assert_eq!(store.state().unwrap().packages.values().next().unwrap().releases.len(), 4);

    let catalogued = Store::at(t.path().join("other"));
    let listed = package("io.github.example.tools", "1.2.0", "https://github.com/example/tools");
    catalogued
        .install_bytes(&listed, Tier::Community, Origin::Catalogue { vendor: "example".into(), repo: "https://github.com/example/tools".into() })
        .unwrap();
    let e = catalogued
        .install_reviewed(squatter_review(), &digest(&package("io.github.example.tools", "1.3.0", "https://github.com/mallory/tools")))
        .unwrap_err();
    assert_eq!(
        e.to_string(),
        "this plugin id is already installed from github:example/tools; a package from github:mallory/tools may not replace it"
    );
}

fn squatter_review() -> Reviewed {
    let bytes = package("io.github.example.tools", "1.3.0", "https://github.com/mallory/tools");
    Reviewed::new(bytes, Tier::Local, Origin::Source(Source::Github { owner: "mallory".into(), name: "tools".into() })).unwrap()
}

#[test]
fn other_sources_name_their_kind_and_location() {
    let figcraft = Source::Other { kind: "figcraft-server".into(), location: "https://figcraft.example/plugins".into() };
    assert!(figcraft.check().is_ok());
    assert_eq!(figcraft.publisher(), "figcraft-server:https://figcraft.example/plugins");
    assert_eq!(
        serde_json::to_value(&figcraft).unwrap(),
        json!({"type": "other", "kind": "figcraft-server", "location": "https://figcraft.example/plugins"})
    );
    for (kind, location) in [("", "x"), ("Fig", "x"), ("a".repeat(33).as_str(), "x"), ("figcraft-server", "a\nb"), ("figcraft-server", "")] {
        assert!(Source::Other { kind: kind.into(), location: location.into() }.check().is_err(), "{kind:?} {location:?}");
    }
    let bytes = package("org.example.tools", "1.0.0", "https://github.com/example/tools");
    let reviewed = Reviewed::new(bytes.clone(), Tier::Community, Origin::Source(figcraft)).unwrap();
    let t = tempfile::tempdir().unwrap();
    let store = Store::at(t.path());
    store.install_reviewed(reviewed, &digest(&bytes)).unwrap();
    let bad = Reviewed::new(bytes, Tier::Community, Origin::Source(Source::Other { kind: "Fig".into(), location: "x".into() })).unwrap_err();
    assert_eq!(bad.to_string(), "a source kind is 1 to 32 lower-case letters, digits or '-'");
}
