use crate::{Result, Usage};
use craft_ext_store::{Manager, fetch::Fetch, github};
use serde_json::{Value, json};

pub fn is_repo_spec(arg: &str) -> bool {
    arg.contains('/')
}

pub fn install(m: &Manager, client: &mut dyn Fetch, spec: &str, approved: Option<&str>) -> Result<Value> {
    let repo = github::parse_repo_spec(spec).map_err(|e| Usage(e.to_string()))?;
    let token = std::env::var("GITHUB_TOKEN").ok().filter(|t| !t.is_empty());
    let review = github::review(client, &repo, token.as_deref())?;
    let d = &review.download;
    let sheet = json!({
        "id": review.reviewed.manifest.id,
        "version": review.reviewed.manifest.version,
        "source": format!("https://github.com/{}/{}", d.owner, d.name),
        "tag": d.tag,
        "asset": d.asset,
        "sha256": d.sha256,
        "notice": review.notice(),
        "permissions": crate::sheet(&review.reviewed.manifest),
    });
    let Some(approved) = approved else {
        return Ok(
            json!({"review": sheet, "message": format!("Nothing installed yet. Read the sheet, then: plugin install {}/{}@{} --approve {}", d.owner, d.name, d.tag, d.sha256)}),
        );
    };
    let installed = m.store.install_reviewed(review.reviewed, approved)?;
    Ok(json!({"id": installed.id, "version": installed.version, "review": sheet, "message": "Installed; nothing is enabled until plugin setup"}))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use craft_ext_core::{contract::Provided, id::AppId, manifest::MANIFEST_NAME};
    use craft_ext_store::{
        Manager, Store,
        fetch::{Fetch, Reply},
        store::{StoreError, digest},
    };
    use serde_json::{Value, json};
    use std::collections::HashMap;
    use std::io::{Cursor, Write};

    fn package() -> Vec<u8> {
        let manifest = r#"schema = 2
id = "io.github.example.tools"
name = "Tools"
version = "1.2.0"
license = "MIT"
source = "https://github.com/example/tools"
summary = "Palette tools"
apps = ["photocraft"]
[[contribution]]
id = "run"
kind = "command"
contract = "app.session@1.0"
label = "Run"
module = "run.wasm"
permissions = ["clipboard.read"]
"#;
        let mut w = zip::ZipWriter::new(Cursor::new(vec![]));
        for (name, b) in [(MANIFEST_NAME, manifest.as_bytes()), ("run.wasm", b"wasm".as_slice())] {
            w.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(b).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    struct ReleaseServer(HashMap<String, Reply>, Vec<String>);

    impl Fetch for ReleaseServer {
        fn get(&mut self, url: &str, _token: Option<&str>, _max: u64) -> craft_ext_store::store::Result<Reply> {
            self.1.push(url.to_string());
            self.0.get(url).cloned().ok_or_else(|| StoreError(format!("{url} not served")))
        }
    }

    fn server(bytes: &[u8]) -> ReleaseServer {
        let sha = digest(bytes);
        let base = "https://github.com/example/tools/releases/download/v1.2.0";
        let api = json!({"tag_name": "v1.2.0", "name": "Tools", "draft": false, "assets": [
            {"name": "tools.craftplugin", "size": bytes.len(), "digest": format!("sha256:{sha}"), "browser_download_url": format!("{base}/tools.craftplugin")},
            {"name": "SHA256SUMS", "size": 90, "browser_download_url": format!("{base}/SHA256SUMS")},
        ]});
        ReleaseServer(
            HashMap::from([
                ("https://api.github.com/repos/example/tools/releases/tags/v1.2.0".into(), Reply::Body(api.to_string().into_bytes())),
                (format!("{base}/SHA256SUMS"), Reply::Body(format!("{sha}  tools.craftplugin\n").into_bytes())),
                (format!("{base}/tools.craftplugin"), Reply::Redirect("https://objects.githubusercontent.com/r/tools".into())),
                ("https://objects.githubusercontent.com/r/tools".into(), Reply::Body(bytes.to_vec())),
            ]),
            vec![],
        )
    }

    fn run(m: &Manager, client: &mut ReleaseServer, args: &[&str]) -> (i32, Value) {
        let (mut out, mut err) = (vec![], vec![]);
        let args: Vec<String> = args.iter().map(|s| s.to_string()).chain(["--json".to_string()]).collect();
        let code = crate::run_plugin_with(m, client, &args, &mut out, &mut err);
        let text = if code == 0 { out } else { err };
        (code, serde_json::from_slice(&text).unwrap())
    }

    #[test]
    fn craft_ext_install_owner_repo_at_tag_reviews_then_installs() {
        let t = tempfile::tempdir().unwrap();
        let m = Manager::new(Store::at(t.path()), Some(AppId::new("photocraft").unwrap()), Provided::default(), "macos-aarch64".into());
        let bytes = package();
        let sha = digest(&bytes);
        let mut client = server(&bytes);

        let (code, sheet) = run(&m, &mut client, &["install", "example/tools@v1.2.0"]);
        assert_eq!(code, 0, "{sheet}");
        assert_eq!(sheet["review"]["id"], "io.github.example.tools");
        assert_eq!(sheet["review"]["source"], "https://github.com/example/tools");
        assert_eq!(sheet["review"]["sha256"], sha.as_str());
        assert!(sheet["review"]["notice"].as_str().unwrap().starts_with("This plugin is not in any catalogue"));
        assert_eq!(sheet["review"]["permissions"]["required"][0]["permission"], "clipboard.read");
        assert_eq!(sheet["message"], format!("Nothing installed yet. Read the sheet, then: plugin install example/tools@v1.2.0 --approve {sha}"));
        assert!(m.store.state().unwrap().packages.is_empty());
        assert_eq!(
            client.1,
            [
                "https://api.github.com/repos/example/tools/releases/tags/v1.2.0",
                "https://github.com/example/tools/releases/download/v1.2.0/SHA256SUMS",
                "https://github.com/example/tools/releases/download/v1.2.0/tools.craftplugin",
                "https://objects.githubusercontent.com/r/tools",
            ]
        );

        let (code, wrong) = run(&m, &mut client, &["install", "example/tools@v1.2.0", "--approve", &digest(b"other")]);
        assert_eq!(code, 1);
        assert!(wrong["error"].as_str().unwrap().ends_with("review it again"), "{wrong}");

        let (code, done) = run(&m, &mut client, &["install", "example/tools@v1.2.0", "--approve", &sha]);
        assert_eq!(code, 0, "{done}");
        assert_eq!((done["id"].as_str(), done["version"].as_str()), (Some("io.github.example.tools"), Some("1.2.0")));
        let state = m.store.state().unwrap();
        let id = craft_ext_core::id::ExtensionId::new("io.github.example.tools").unwrap();
        assert_eq!(state.packages[&id].releases.values().next().unwrap().sha256, sha);
        assert!(state.apps.values().flat_map(|a| a.values()).all(|s| s.enabled.is_empty() && s.grants.is_empty()));

        let (code, usage) = run(&m, &mut client, &["install", "example/tools@v1.2.0", "--version", "1"]);
        assert_eq!((code, usage["error"].as_str()), (2, Some("--version, --with-deps and --no-deps are for catalogue installs")));
        let (code, _) = run(&m, &mut client, &["install", "io.github.example.tools", "--approve", &sha]);
        assert_eq!(code, 2);
    }
}
