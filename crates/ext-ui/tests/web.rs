#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    mac::a_package_page_cannot_fetch_https_and_round_trips_messages_through_the_worker();
    println!("test a_package_page_cannot_fetch_https_and_round_trips_messages_through_the_worker ... ok");
}

#[cfg(target_os = "macos")]
mod mac {
    use craft_ext_core::id::ExtensionId;
    use craft_ext_core::tier::Tier;
    use craft_ext_runtime::runtime::BUDGET;
    use craft_ext_runtime::testkit::{self, FakeApp, Harness};
    use craft_ext_runtime::web::Page;
    use craft_ext_store::state::Origin;
    use craft_ext_ui::web::{Placement, State, WebPanel};
    use objc2_foundation::{NSDate, NSRunLoop};
    use serde_json::{Value, json};
    use std::io::Write;
    use std::time::{Duration, Instant};

    const MANIFEST: &str = r#"schema = 2
id = "org.example.webpanel"
name = "Web panel"
version = "1.0.0"
license = "MIT"
source = "https://github.com/example/webpanel"
summary = "A ported HTML panel"
apps = ["photocraft"]

[[contribution]]
id = "run"
kind = "command"
contract = "app.session@1.0"
label = "Run"
module = "echo.wasm"

[[contribution]]
id = "panel"
kind = "panel"
contract = "app.session@1.0"
label = "Panel"
module = "web/index.html"
"#;

    const ECHO: [u8; 122] = [
        0, 97, 115, 109, 1, 0, 0, 0, 1, 17, 3, 96, 2, 127, 127, 1, 127, 96, 2, 127, 127, 0, 96, 1, 127, 1, 127, 2, 39, 2, 5, 99, 114, 97, 102, 116,
        10, 114, 101, 112, 108, 121, 95, 114, 101, 97, 100, 0, 0, 5, 99, 114, 97, 102, 116, 10, 115, 101, 116, 95, 111, 117, 116, 112, 117, 116, 0,
        1, 3, 2, 1, 2, 5, 3, 1, 0, 17, 7, 22, 2, 6, 109, 101, 109, 111, 114, 121, 2, 0, 9, 99, 114, 97, 102, 116, 95, 114, 117, 110, 0, 2, 10, 19, 1,
        17, 0, 65, 0, 32, 0, 16, 0, 26, 65, 0, 32, 0, 16, 1, 65, 0, 11,
    ];

    const HTML: &str = r#"<!doctype html><meta charset="utf-8"><script src="app.js"></script>"#;

    const SCRIPT: &str = r#"(async () => {
  let fetched;
  try {
    await fetch("https://example.com/", { mode: "no-cors" });
    fetched = "reached";
  } catch (error) {
    fetched = "blocked";
  }
  const reply = await window.craft.post({ fetched, from: location.protocol });
  let refused;
  try {
    await window.craft.post("x".repeat(1 << 20));
    refused = "sent";
  } catch (error) {
    refused = error.message;
  }
  await window.craft.post({ back: JSON.parse(reply.output).payload.fetched, refused });
})();
"#;

    fn archive() -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, bytes) in [
            ("craft-plugin.toml", MANIFEST.as_bytes()),
            ("echo.wasm", &ECHO[..]),
            ("web/index.html", HTML.as_bytes()),
            ("web/app.js", SCRIPT.as_bytes()),
        ] {
            writer.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn install(harness: &Harness) -> ExtensionId {
        let store = harness.store();
        let installed =
            store.install_bytes(&archive(), Tier::Community, Origin::Catalogue { vendor: "example".into(), repo: "webpanel".into() }).unwrap();
        let id = installed.manifest.id.clone();
        store.set_active(&testkit::app(), &id, installed.version).unwrap();
        store.set_enabled(&testkit::app(), &id, "panel", true).unwrap();
        id
    }

    pub fn a_package_page_cannot_fetch_https_and_round_trips_messages_through_the_worker() {
        let harness = Harness::new();
        let plugin = install(&harness);
        let mut runtime = harness.runtime(FakeApp::new());
        let page = Page::open(&runtime, &plugin, "panel").unwrap();
        assert_eq!(page.url(), "craft-web://org.example.webpanel/web/index.html");
        let mut panel = WebPanel::open(page, Placement::Window { title: "Web panel", size: egui::vec2(320.0, 240.0) }).unwrap();
        let start = Instant::now();
        let mut worker_saw = Vec::new();
        while worker_saw.len() < 2 && start.elapsed() < Duration::from_secs(30) {
            NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.01));
            runtime.pump(BUDGET);
            let mut outcomes = runtime.outcomes();
            for outcome in &outcomes {
                let output = outcome.result.as_ref().unwrap()["output"].as_str().unwrap().to_owned();
                worker_saw.push(serde_json::from_str::<Value>(&output).unwrap());
            }
            panel.pump(&mut runtime, &mut outcomes);
            assert!(outcomes.is_empty());
        }
        assert_eq!(panel.state(), &State::Live);
        assert_eq!(
            worker_saw,
            vec![
                json!({ "contribution": "panel", "kind": "ui", "payload": { "fetched": "blocked", "from": "craft-web:" } }),
                json!({ "contribution": "panel", "kind": "ui", "payload": { "back": "blocked", "refused": "a web message is limited to 1048576 bytes" } }),
            ]
        );
    }
}
